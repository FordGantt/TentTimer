//! Only observed resumes are evidence. Requested RTC times, armed timers and
//! matching wall-clock times cannot establish *which* task woke the machine.
use std::time::Duration;

use anyhow::{Result, anyhow};
use chrono::{DateTime, Datelike, NaiveDateTime, TimeDelta};
use roxmltree::Document;
use uuid::Uuid;

use crate::{
    Instant, LATE_LIMIT, RESUME_GRACE, SleepInterval, TimerEvidence, WakeCheck, WakeSlot, task_name,
};

const EARLY_WAKE: TimeDelta = TimeDelta::seconds(30);
const LOOKBACK: TimeDelta = TimeDelta::minutes(10);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ResumeEvidence {
    pub interval: SleepInterval,
    pub state: i32,
    pub source_type: i32,
    pub requested_ac: Option<Instant>,
    pub requested_dc: Option<Instant>,
}

impl ResumeEvidence {
    pub fn relation(self, due: Instant) -> &'static str {
        if due < self.interval.entered || due > self.interval.resumed {
            return "outside-last-sleep";
        }
        if [self.requested_ac, self.requested_dc]
            .into_iter()
            .flatten()
            .any(|t| t <= due && due - t <= TimeDelta::minutes(1))
        {
            "asleep-at-due,timer-near-due"
        } else {
            "asleep-at-due"
        }
    }
}

// Deliberately omit Debug and Serialize. The source and localized description
// can contain unrelated process paths and may never be written to disk.
#[derive(Clone, Default)]
pub(crate) struct Observation {
    pub facts: Option<ResumeEvidence>,
    pub created: Option<Instant>,
    pub wake: Option<Instant>,
    source: String,
    timer_context: String,
    unknown_source: bool,
    description: Option<String>,
}

fn parse_date(s: &str) -> Option<Instant> {
    DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|x| x.and_utc().fixed_offset())
        })
        .filter(|t| t.year() > 1900 && t.year() <= 9999)
}

fn field<'a>(xml: &'a Document<'_>, name: &str) -> Option<&'a str> {
    xml.descendants()
        .find(|n| n.has_tag_name("Data") && n.attribute("Name") == Some(name))?
        .text()
}

fn modern(xml: &Document<'_>, resumed: Instant) -> Option<ResumeEvidence> {
    if !field(xml, "SleepEntered")?
        .trim()
        .eq_ignore_ascii_case("true")
    {
        return None;
    }
    let micros: i64 = field(xml, "SleepDurationInUs")?.trim().parse().ok()?;
    let total = field(xml, "DurationInUs").and_then(|x| x.trim().parse::<i64>().ok());
    if micros <= 0 || total.is_some_and(|total| micros > total) {
        return None;
    }
    let entered = resumed.checked_sub_signed(TimeDelta::microseconds(micros))?;
    if entered.year() < 1 || entered.naive_utc().year() < 1 {
        return None;
    }
    Some(ResumeEvidence {
        interval: SleepInterval { entered, resumed },
        state: 1,
        source_type: 0,
        requested_ac: None,
        requested_dc: None,
    })
}

impl Observation {
    pub(crate) fn parse(
        xml: &str,
        kernel: Option<&str>,
        created: Option<Instant>,
        description: Option<String>,
    ) -> Self {
        let mut sample = Self {
            created,
            description,
            ..Self::default()
        };
        let Ok(doc) = Document::parse(xml) else {
            return sample;
        };
        sample.timer_context = field(&doc, "WakeTimerContext")
            .unwrap_or_default()
            .trim()
            .to_owned();
        sample.source = field(&doc, "WakeSourceText")
            .unwrap_or_default()
            .trim()
            .to_owned();
        sample.unknown_source = field(&doc, "WakeSourceType") == Some("0");
        sample.wake = field(&doc, "WakeTime").and_then(parse_date);
        if let (Some(entered), Some(resumed)) =
            (field(&doc, "SleepTime").and_then(parse_date), sample.wake)
            && entered < resumed
        {
            let kernel = kernel
                .and_then(|k| Document::parse(k).ok())
                .filter(|k| field(&doc, "EffectiveState") == field(k, "WakeFromState"));
            let programmed = |name| {
                kernel
                    .as_ref()
                    .and_then(|k| field(k, name))
                    .and_then(parse_date)
            };
            let number = |name| field(&doc, name).and_then(|v| v.parse().ok()).unwrap_or(0);
            sample.facts = Some(ResumeEvidence {
                interval: SleepInterval { entered, resumed },
                state: number("EffectiveState"),
                source_type: number("WakeSourceType"),
                requested_ac: programmed("ProgrammedWakeTimeAc"),
                requested_dc: programmed("ProgrammedWakeTimeDc"),
            });
        }
        sample
    }

    pub(crate) fn classify(&self, slot: WakeSlot) -> WakeCheck {
        let Some(at) = self.wake.or(self.created) else {
            return WakeCheck::Unknown;
        };
        if self
            .facts
            .is_some_and(|facts| facts.interval.missed(slot.due))
        {
            return WakeCheck::ResumedLate;
        }
        if at < slot.due - EARLY_WAKE {
            return WakeCheck::AlreadyAwake;
        }
        if at - slot.due > LATE_LIMIT || self.facts.is_some_and(|facts| facts.state == 1) {
            return WakeCheck::Unknown;
        }

        let identify = |text: &str| {
            if task_matches(text, slot.id) {
                WakeCheck::WokeOnSchedule
            } else {
                WakeCheck::OtherWakeSource
            }
        };
        if self
            .timer_context
            .eq_ignore_ascii_case("SystemEventsBroker")
        {
            return if self.source.is_empty() {
                WakeCheck::Unknown
            } else {
                identify(&self.source)
            };
        }
        if !self.timer_context.is_empty() {
            return identify(&self.timer_context);
        }
        if !self.source.is_empty() && task_matches(&self.source, slot.id) {
            return WakeCheck::WokeOnSchedule;
        }
        if self.unknown_source && self.source.is_empty() {
            return WakeCheck::Unknown;
        }
        if let Some(text) = self.description.as_deref().filter(|s| !s.trim().is_empty()) {
            return identify(text);
        }
        if self.source.is_empty() {
            WakeCheck::Unknown
        } else {
            WakeCheck::OtherWakeSource
        }
    }

    /// The 1271 follow-up request has a stricter time window than a normal
    /// wake callback and must be backed by the current sign-in and a real
    /// non-S0 interval. All predecessors use this one immutable observation.
    pub(crate) fn prior_wake(&self, slot: WakeSlot, sign_in: Option<Instant>) -> WakeCheck {
        let Some(facts) = self.facts else {
            return WakeCheck::Unknown;
        };
        if sign_in.is_none_or(|at| at > slot.due) || facts.state == 1 {
            return WakeCheck::Unknown;
        }
        if facts.interval.missed(slot.due) {
            return WakeCheck::ResumedLate;
        }
        if facts.interval.resumed < slot.due - EARLY_WAKE {
            return WakeCheck::AlreadyAwake;
        }
        if facts.interval.resumed > slot.due + RESUME_GRACE {
            return WakeCheck::Unknown;
        }
        self.classify(slot)
    }
}

pub(crate) struct PowerEvent {
    pub id: u16,
    pub created: Option<Instant>,
    xml: String,
    pub description: Option<String>,
}

impl PowerEvent {
    pub fn read(xml: String) -> Result<Self> {
        let doc = Document::parse(&xml)?;
        let system = doc
            .descendants()
            .find(|n| n.has_tag_name("System"))
            .ok_or_else(|| anyhow!("missing event metadata"))?;
        let id = system
            .children()
            .find(|n| n.has_tag_name("EventID"))
            .and_then(|n| n.text())
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| anyhow!("missing event number"))?;
        let created = system
            .children()
            .find(|n| n.has_tag_name("TimeCreated"))
            .and_then(|n| n.attribute("SystemTime"))
            .and_then(parse_date);
        Ok(Self {
            id,
            created,
            xml,
            description: None,
        })
    }

    fn modern(&self) -> Option<ResumeEvidence> {
        modern(&Document::parse(&self.xml).ok()?, self.created?)
    }
}

/// Records arrive newest-first in event-log order. Event 107 can carry the
/// pre-suspend timestamp. Never sort these events or search past a new resume.
pub(crate) fn latest(
    mut read: impl FnMut() -> Result<Option<PowerEvent>>,
) -> Result<Option<Observation>> {
    for _ in 0..12 {
        let Some(event) = read()? else {
            break;
        };
        match event.id {
            107 => break, // Event 1 has not arrived yet.
            507 => {
                if let Some(facts) = event.modern() {
                    return Ok(Some(Observation {
                        facts: Some(facts),
                        created: event.created,
                        wake: event.created,
                        ..Observation::default()
                    }));
                }
                continue; // Display-off transition only.
            }
            1 => {
                let mut kernel = None;
                for _ in 0..8 {
                    let Some(prior) = read()? else {
                        break;
                    };
                    match prior.id {
                        107 => {
                            kernel = Some(prior.xml);
                            break;
                        }
                        507 if prior.modern().is_none() => (),
                        _ => break,
                    }
                }
                return Ok(Some(Observation::parse(
                    &event.xml,
                    kernel.as_deref(),
                    event.created,
                    event.description,
                )));
            }
            _ => break,
        }
    }
    Ok(None)
}

pub(crate) fn observe(
    slot: WakeSlot,
    now: Instant,
    mut read: impl FnMut() -> Result<Option<Observation>>,
    mut wait: impl FnMut(Duration),
) -> Result<WakeCheck> {
    let delayed = now - slot.due > RESUME_GRACE;
    for attempt in 0..=3 {
        if let Some(sample) = read()?
            && let Some(seen) = sample.facts.map(|f| f.interval.resumed).or(sample.created)
            && now - seen <= LOOKBACK
            && seen <= now + TimeDelta::seconds(5)
            && (!delayed || seen >= slot.due - EARLY_WAKE)
        {
            return Ok(sample.classify(slot));
        }
        if !delayed || attempt == 3 {
            break;
        }
        wait(Duration::from_millis(350 * (attempt + 1)));
    }
    Ok(WakeCheck::Unknown)
}

pub(crate) fn task_matches(text: &str, id: Uuid) -> bool {
    // Reject prefixes, suffixes and names in subfolders. A root task is often
    // rendered as either "\Name" or "NT TASK\Name" in localized output.
    let task = task_name(id).to_ascii_lowercase();
    let lower = text.to_ascii_lowercase();
    let Some(start) = lower.find(&task) else {
        return false;
    };
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    let prefix = &lower[..start];
    if prefix.ends_with('/') || prefix.ends_with(part) {
        return false;
    }
    if let Some(folder) = prefix.strip_suffix('\\')
        && (folder.ends_with(part) || folder.ends_with(['/', '\\']))
        && !folder
            .strip_suffix("nt task")
            .is_some_and(|p| !p.ends_with(part) && !p.ends_with(['/', '\\']))
    {
        return false;
    }
    let end = &lower[start + task.len()..];
    !end.starts_with(part) && !end.starts_with(['/', '\\'])
}

pub(crate) fn classify_timer(id: Uuid, exit: i32, text: &str) -> TimerEvidence {
    let text = text.replace('\0', "");
    if exit != 0 || text.trim().is_empty() {
        TimerEvidence::Unavailable
    } else if task_matches(&text, id) {
        TimerEvidence::Listed
    } else {
        TimerEvidence::NotListed
    }
}
