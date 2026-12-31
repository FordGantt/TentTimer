use chrono::{DateTime, Datelike, Days, Local, NaiveDateTime, TimeDelta, TimeZone, Timelike, Utc};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Instant, PowerAction, Schedule};

pub const EARLY_LIMIT: TimeDelta = TimeDelta::seconds(2);
pub const LATE_LIMIT: TimeDelta = TimeDelta::minutes(5);
pub const RESUME_GRACE: TimeDelta = TimeDelta::minutes(1);

/// A clock supplies the current instant and a wall-clock calendar. Relative
/// deferrals retain their original instant when the user changes time zones.
pub(crate) trait Clock: Send + Sync {
    fn now(&self) -> Instant {
        let now = Utc::now();
        now.with_nanosecond(now.nanosecond() / 100 * 100)
            .unwrap_or(now)
            .fixed_offset()
    }
    fn local(&self, at: Instant) -> Instant;
    fn resolve(&self, local: NaiveDateTime) -> Option<Instant>;
}

pub(crate) struct WallClock<Z>(pub Z);

impl<Z: TimeZone + Send + Sync> Clock for WallClock<Z> {
    fn local(&self, at: Instant) -> Instant {
        at.with_timezone(&self.0).fixed_offset()
    }

    fn resolve(&self, local: NaiveDateTime) -> Option<Instant> {
        // Prefer the first occurrence of a repeated local time. For a gap,
        // calculate the instant with the pre-jump offset (01:30 -> 02:30).
        if let Some(at) = self.0.from_local_datetime(&local).earliest() {
            return Some(at.fixed_offset());
        }
        let prior = local.checked_sub_signed(TimeDelta::hours(12))?;
        let old = self
            .0
            .from_local_datetime(&prior)
            .earliest()?
            .fixed_offset();
        let at = old.offset().from_local_datetime(&local).single()?;
        let adjusted = self.local(at);
        (adjusted.naive_local() > local).then_some(adjusted)
    }
}

pub(crate) fn next(plan: &Schedule, after: Instant, clock: &dyn Clock) -> Option<Instant> {
    if !plan.enabled {
        return None;
    }
    if let Some(date) = plan.recurrence.date {
        return clock
            .resolve(date.and_time(plan.time))
            .filter(|&at| at > after);
    }
    weekly(plan, after, clock, false)
}

fn weekly(plan: &Schedule, boundary: Instant, clock: &dyn Clock, latest: bool) -> Option<Instant> {
    if !plan.enabled || plan.recurrence.is_once() {
        return None;
    }
    let today = clock.local(boundary).date_naive();
    for offset in 0..=7 {
        let distance = Days::new(offset);
        let day = if latest {
            today.checked_sub_days(distance)
        } else {
            today.checked_add_days(distance)
        }?;
        if plan
            .recurrence
            .days
            .contains(&(day.weekday().num_days_from_sunday() as u8))
        {
            let at = clock.resolve(day.and_time(plan.time))?;
            if (at <= boundary) == latest {
                return Some(at);
            }
        }
    }
    None
}

pub(crate) fn occurs_at(plan: &Schedule, at: Instant, clock: &dyn Clock) -> bool {
    next(plan, at - TimeDelta::seconds(1), clock)
        .is_some_and(|due| due.timestamp() == at.timestamp())
}

pub fn next_occurrence(schedule: &Schedule, after: Instant) -> Option<Instant> {
    next(schedule, after, &WallClock(Local))
}

/// Authorizes the scheduled *time* only. The automation layer must also check
/// the current profile, preset revision and wake-source policy before acting.
pub fn is_due(schedule: &Schedule, due: Option<Instant>, now: Instant) -> bool {
    schedule.action == PowerAction::Wake
        && schedule.wake_preset_id.is_some()
        && due.is_some_and(|at| {
            at <= now + EARLY_LIMIT
                && at >= now - LATE_LIMIT
                && next_occurrence(schedule, at - TimeDelta::seconds(1)) == Some(at)
        })
}

pub(crate) fn from_unix(seconds: i64) -> Option<Instant> {
    DateTime::from_timestamp(seconds, 0).map(|at| at.fixed_offset())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduleTrigger {
    pub schedule_id: Uuid,
    pub due: Instant,
    pub plan: String,
    pub weekly: bool,
}

impl ScheduleTrigger {
    pub fn new(schedule: &Schedule, at: Instant, weekly: bool) -> Self {
        Self {
            schedule_id: schedule.id,
            due: from_unix(at.timestamp()).unwrap_or(at),
            plan: Self::stamp(schedule, at, weekly),
            weekly,
        }
    }

    pub fn arguments(schedule: &Schedule, at: Instant, weekly: bool) -> String {
        let suffix = if weekly { " --weekly" } else { "" };
        format!(
            "--run {} --at {} --plan {}{suffix}",
            schedule.id,
            at.timestamp(),
            Self::stamp(schedule, at, weekly)
        )
    }

    /// This digest detects stale registrations. It is not a permission or a
    /// secret. In particular, it never replaces checking the persisted retry.
    pub fn stamp(schedule: &Schedule, at: Instant, weekly: bool) -> String {
        digest(
            schedule,
            at.timestamp(),
            weekly,
            schedule.allows_locked_retry(),
        )
    }

    pub fn matches(&self, schedule: &Schedule) -> bool {
        self.schedule_id == schedule.id
            && (!self.weekly || !schedule.recurrence.is_once())
            && self
                .plan
                .eq_ignore_ascii_case(&Self::stamp(schedule, self.due, self.weekly))
    }

    pub fn parse(args: &[String]) -> Option<Self> {
        let words = args.iter().map(String::as_str).collect::<Vec<_>>();
        Self::parse_words(&words)
    }

    pub(crate) fn parse_words(words: &[&str]) -> Option<Self> {
        let ["--run", raw, "--at", at, "--plan", plan, rest @ ..] = words else {
            return None;
        };
        if !matches!(rest, [] | ["--weekly"])
            || plan.len() != 64
            || !plan.as_bytes().iter().all(u8::is_ascii_hexdigit)
        {
            return None;
        }
        Some(Self {
            schedule_id: parse_id(raw)?,
            due: parse_seconds(at)?,
            plan: (*plan).to_owned(),
            weekly: !rest.is_empty(),
        })
    }

    pub(crate) fn latest(
        &self,
        schedule: &Schedule,
        through: Instant,
        clock: &dyn Clock,
    ) -> Option<Instant> {
        if !self.matches(schedule) || self.due > through {
            return None;
        }
        if !self.weekly {
            return Some(self.due);
        }
        Some(
            weekly(schedule, through, clock, true)
                .unwrap_or(self.due)
                .max(self.due),
        )
    }
}

fn parse_id(text: &str) -> Option<Uuid> {
    Uuid::parse_str(text).ok().filter(|id| !id.is_nil())
}

fn parse_seconds(text: &str) -> Option<Instant> {
    if !text.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n: i64 = text.parse().ok()?;
    (n <= 253_402_300_799).then(|| from_unix(n)).flatten()
}

/// Old registrations may be inspected and migrated. They cannot be parsed as
/// runnable CLI invocations.
pub(crate) fn legacy_registration(words: &[&str], id: Uuid) -> bool {
    match words {
        ["--run", raw] => parse_id(raw) == Some(id),
        ["--run", raw, "--at", seconds] => {
            parse_id(raw) == Some(id) && parse_seconds(seconds).is_some()
        }
        _ => false,
    }
}

pub(crate) fn calendar_stamp(schedule: &Schedule) -> String {
    digest(schedule, 0, false, false)
}

fn digest(schedule: &Schedule, seconds: i64, weekly: bool, locked: bool) -> String {
    let ticks = i64::from(schedule.time.num_seconds_from_midnight()) * 10_000_000
        + i64::from(schedule.time.nanosecond() / 100);
    let day_number = schedule
        .recurrence
        .date
        .map(|d| (d.num_days_from_ce() - 1).to_string())
        .unwrap_or_default();
    let days = schedule
        .recurrence
        .days
        .iter()
        .filter(|&&day| day < 7)
        .fold(0u8, |mask, &day| mask | (1 << day));
    let preset = schedule
        .wake_preset_id
        .map(|id| id.simple().to_string())
        .unwrap_or_default();
    let prefix = if weekly { "weekly|" } else { "" };
    let suffix = if locked { "|locked-retry" } else { "" };
    let data = format!(
        "{prefix}v1|{}|{}|{ticks}|{day_number}|{days}|{preset}|{seconds}{suffix}",
        schedule.id.simple(),
        schedule.action as u8
    );
    format!("{:X}", Sha256::digest(data.as_bytes()))
}
