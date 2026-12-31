//! Files shared with the .NET builds use PascalCase properties, .NET weekday
//! names (Sunday = 0), and DateTimeOffset values with at most seven decimals.
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error, ser::SerializeStruct};
use uuid::Uuid;

pub type Instant = DateTime<FixedOffset>;

pub(crate) const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

#[derive(Deserialize)]
#[serde(untagged)]
enum OldValue {
    Ordinal(u8),
    Text(String),
}

impl OldValue {
    fn index<E: Error>(self, names: &[&str]) -> Result<u8, E> {
        match self {
            Self::Ordinal(n) if usize::from(n) < names.len() => Ok(n),
            Self::Text(name) => names
                .iter()
                .position(|x| x.eq_ignore_ascii_case(name.trim()))
                .map(|n| n as u8)
                .ok_or_else(|| E::custom("unknown enum name")),
            _ => Err(E::custom("invalid enum ordinal")),
        }
    }
}

// Read both formats that JsonStringEnumConverter accepts. Never guess a power
// action when presented with a damaged value or a future schema.
macro_rules! persisted_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize)]
        #[repr(u8)]
        pub enum $name { $($variant),+ }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let index = OldValue::deserialize(d)?.index::<D::Error>(&[$(stringify!($variant)),+])?;
                Ok([$(Self::$variant),+][usize::from(index)])
            }
        }
    }
}

persisted_enum! { PowerAction { Shutdown, Restart, Sleep, Wake } }
persisted_enum! {
    RunOutcome { Done, DryRun, SkippedLate, Postponed, CancelledForToday, Failed, WakeUnconfirmed }
}

impl PowerAction {
    pub const fn is_shutdown_or_restart(self) -> bool {
        matches!(self, Self::Shutdown | Self::Restart)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Recurrence {
    pub date: Option<NaiveDate>,
    #[serde(default, deserialize_with = "read_days")]
    pub days: Vec<u8>,
}

fn read_days<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    Vec::<OldValue>::deserialize(d)?
        .into_iter()
        .map(|v| v.index(&DAYS))
        .collect()
}

impl Serialize for Recurrence {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error;
        let days = self
            .days
            .iter()
            .map(|&n| {
                DAYS.get(usize::from(n))
                    .ok_or_else(|| S::Error::custom("invalid weekday"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = s.serialize_struct("Recurrence", 3)?;
        out.serialize_field("Date", &self.date)?;
        out.serialize_field("Days", &days)?;
        out.serialize_field("IsOnce", &self.is_once())?;
        out.end()
    }
}

impl Recurrence {
    pub fn once(date: NaiveDate) -> Self {
        Self {
            date: Some(date),
            days: Vec::new(),
        }
    }

    pub fn weekly(days: impl IntoIterator<Item = u8>) -> Self {
        let mut days: Vec<u8> = days.into_iter().collect();
        days.sort_unstable();
        days.dedup();
        Self { date: None, days }
    }

    pub fn daily() -> Self {
        Self::weekly(0..7)
    }
    pub fn weekdays() -> Self {
        Self::weekly(1..=5)
    }
    pub fn weekends() -> Self {
        Self::weekly([0, 6])
    }
    pub fn is_once(&self) -> bool {
        self.date.is_some()
    }
}

fn enabled() -> bool {
    true
}

fn write_time<S: Serializer>(time: &NaiveTime, s: S) -> Result<S::Ok, S::Error> {
    let text = time.format("%H:%M:%S.%9f").to_string();
    s.serialize_str(text[..16].trim_end_matches('0').trim_end_matches('.'))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Schedule {
    pub id: Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub use_action_name: bool,
    pub action: PowerAction,
    #[serde(serialize_with = "write_time")]
    pub time: NaiveTime,
    #[serde(default = "Recurrence::daily")]
    pub recurrence: Recurrence,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_preset_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_retry_for: Option<PowerAction>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            use_action_name: false,
            action: PowerAction::Shutdown,
            time: NaiveTime::default(),
            recurrence: Recurrence::daily(),
            enabled: true,
            wake_preset_id: None,
            locked_retry_for: None,
        }
    }
}

impl Schedule {
    pub fn allows_locked_retry(&self) -> bool {
        self.action.is_shutdown_or_restart() && self.locked_retry_for == Some(self.action)
    }

    pub(crate) fn with_enabled(&self, enabled: bool) -> Self {
        Self {
            enabled,
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RunRecord {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub schedule_id: Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub use_action_name: bool,
    pub action: PowerAction,
    pub scheduled_for: Option<Instant>,
    pub ran_at: Instant,
    pub outcome: RunOutcome,
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_wake_detail: Option<String>,
}

impl RunRecord {
    pub(crate) fn new(plan: &Schedule, due: Instant, ran_at: Instant) -> Self {
        Self {
            id: Uuid::new_v4(),
            schedule_id: plan.id,
            name: plan.name.clone(),
            use_action_name: plan.use_action_name,
            action: plan.action,
            scheduled_for: Some(due),
            ran_at,
            outcome: RunOutcome::Done,
            detail: None,
            initial_wake_detail: None,
        }
    }

    pub fn when(&self) -> Instant {
        if self.outcome == RunOutcome::SkippedLate {
            self.scheduled_for.unwrap_or(self.ran_at)
        } else {
            self.ran_at
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EntryKind {
    Upcoming,
    Paused,
    Past,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ScheduleEntry {
    pub kind: EntryKind,
    pub name: String,
    pub action: PowerAction,
    pub when: Option<Instant>,
    pub schedule: Option<Schedule>,
    pub run: Option<RunRecord>,
    pub is_postponed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DesktopState {
    Unavailable,
    LoggedOut,
    Locked,
    Ready,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WakeCheck {
    WokeOnSchedule,
    AlreadyAwake,
    OtherWakeSource,
    Unknown,
    ResumedLate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PostponeChoice {
    Proceed,
    Postpone,
    CancelledForToday,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DecisionSource {
    User,
    Timeout,
    DurationTimeout,
    Dismissed,
    PromptFailure,
    SessionUnavailable,
    Unlocked,
    InputResumed,
    IdleUnavailable,
    AutomaticLimit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostponeDecision {
    pub choice: PostponeChoice,
    pub postpone_by: Option<Duration>,
    pub source: DecisionSource,
}

pub const DEFAULT_POSTPONE: Duration = Duration::from_secs(600);
pub const MAX_AUTOMATIC_POSTPONEMENTS: u32 = 3;
pub const AUTOMATIC_LIMIT_DETAIL: &str = "AutomaticPostponeLimit";
pub const ACTIVITY_CHANGED_DETAIL: &str = "PowerActivityChanged";
/// Shared with the localized history formatter for both power actions.
pub const LOCKED_REQUEST_DETAIL: &str = "Windows rejected the power request (1271)";

impl PostponeDecision {
    pub fn defer(reason: DecisionSource) -> Self {
        Self {
            choice: PostponeChoice::Postpone,
            postpone_by: Some(DEFAULT_POSTPONE),
            source: reason,
        }
    }

    pub fn user(choice: PostponeChoice, postpone_by: Option<Duration>) -> Self {
        Self {
            choice,
            postpone_by,
            source: DecisionSource::User,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PowerReminder {
    pub duration: Duration,
    pub active_use: bool,
    pub at_automatic_limit: bool,
    /// Mode used for this occurrence. The prompt must not advertise
    /// simulation based on a second, potentially transient settings read.
    pub dry_run: bool,
}

impl PowerReminder {
    pub const MAX_SECONDS: u32 = 600;

    pub fn for_action(action: PowerAction, active_use: bool, seconds: u32) -> Option<Self> {
        let duration = if action == PowerAction::Wake {
            return None;
        } else if action.is_shutdown_or_restart() && seconds > 0 {
            Duration::from_secs(u64::from(seconds.min(Self::MAX_SECONDS)))
        } else if active_use {
            Duration::from_secs(120)
        } else {
            return None;
        };
        Some(Self {
            duration,
            active_use,
            at_automatic_limit: false,
            dry_run: false,
        })
    }

    pub fn on_timeout(self, choosing_duration: bool) -> PostponeDecision {
        if choosing_duration {
            PostponeDecision::defer(DecisionSource::DurationTimeout)
        } else if self.active_use {
            PostponeDecision::defer(DecisionSource::Timeout)
        } else {
            PostponeDecision {
                choice: PostponeChoice::Proceed,
                postpone_by: None,
                source: DecisionSource::Timeout,
            }
        }
    }
}

pub type PowerCompletion = Box<dyn FnOnce(bool)>;

/// Implemented by the CLI process. No scheduler lock is held during any of
/// these callbacks. Only a directly authenticated schedule may reach them.
pub trait Effects {
    fn ask(
        &self,
        _schedule: &Schedule,
        _due: Instant,
        _reminder: PowerReminder,
    ) -> Result<PostponeDecision> {
        Ok(PostponeDecision::defer(DecisionSource::PromptFailure))
    }

    fn before_power(
        &self,
        _schedule: &Schedule,
        _record: &RunRecord,
    ) -> Result<Option<PowerCompletion>> {
        Ok(None)
    }

    fn wait_for_wake_evidence(&self, _schedule: &Schedule, _record: &RunRecord) -> Result<bool> {
        Ok(false)
    }

    fn after_wake(
        &self,
        _schedule: &Schedule,
        _record: &RunRecord,
        _check: WakeCheck,
    ) -> Result<()> {
        Ok(())
    }
}

impl Effects for () {}
