use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{Local, NaiveDate, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::collections::HashSet;
use tt_scheduler::{Instant, PowerAction};
use uuid::Uuid;

pub const MAX_IGNORED: usize = 200;
pub const MAX_RETENTION_DAYS: u32 = 365;
pub(crate) const MAX_APPLICATIONS: usize = 128;
pub(crate) const MAX_ICON_BYTES: usize = 12 * 1024;
pub(crate) const MAX_TICKS: i64 = 3_155_378_975_999_999_999;
const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
const SECOND: i64 = 10_000_000;

/// File names and the notification watermark use .NET DateTimeOffset.UtcTicks.
pub(crate) fn ticks(instant: Instant) -> i64 {
    instant
        .timestamp()
        .saturating_mul(SECOND)
        .saturating_add(i64::from(instant.timestamp_subsec_nanos() / 100))
        .saturating_add(UNIX_EPOCH_TICKS)
}

pub(crate) fn local_day(number: i64) -> Option<NaiveDate> {
    let t = number.checked_sub(UNIX_EPOCH_TICKS)?;
    let dt = chrono::DateTime::<Utc>::from_timestamp(
        t.div_euclid(SECOND),
        u32::try_from(t.rem_euclid(SECOND) * 100).ok()?,
    )?;
    Some(dt.with_timezone(&Local).date_naive())
}

pub(crate) fn process_name(value: &str) -> Option<String> {
    let leaf = value
        .trim()
        .trim_matches('"')
        .rsplit(['/', '\\'])
        .next()?
        .trim();
    let stem = match leaf.split_at_checked(leaf.len().saturating_sub(4)) {
        Some((name, ext)) if ext.eq_ignore_ascii_case(".exe") => name.trim(),
        _ => leaf,
    };
    if stem.is_empty()
        || matches!(stem, "." | "..")
        || stem.encode_utf16().count() > 251
        || stem
            .chars()
            .any(|c| c.is_control() || "*?<>|\":".contains(c))
    {
        return None;
    }
    Some(format!("{stem}.exe"))
}

pub(crate) fn caption(value: &str) -> String {
    let mut units = 0;
    value
        .chars()
        .filter(|c| !c.is_control())
        .take_while(|c| {
            units += c.len_utf16();
            units <= 256
        })
        .collect()
}

fn retention<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(i32::deserialize(d)?.clamp(1, MAX_RETENTION_DAYS as i32) as u32)
}

fn ignore_entries<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<Option<String>>>::deserialize(d)?
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect())
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ShutdownAuditOptions {
    pub detect: bool,
    pub remind_at_sign_in: bool,
    pub remind_after_resume: bool,
    #[serde(deserialize_with = "retention")]
    pub retention_days: u32,
    #[serde(deserialize_with = "ignore_entries")]
    pub ignore: Vec<String>,
}

impl Default for ShutdownAuditOptions {
    fn default() -> Self {
        Self {
            detect: false,
            remind_at_sign_in: false,
            remind_after_resume: false,
            retention_days: 30,
            ignore: Vec::new(),
        }
    }
}

impl ShutdownAuditOptions {
    pub const MAX_IGNORED: usize = MAX_IGNORED;
    pub const MAX_RETENTION_DAYS: u32 = MAX_RETENTION_DAYS;

    pub fn parse_ignore(text: &str) -> Result<Vec<String>> {
        let mut unique = HashSet::new();
        let mut names = Vec::new();
        for part in text
            .split([',', ';', '，', '；', '\r', '\n'])
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let name =
                process_name(part).ok_or_else(|| anyhow::anyhow!("Invalid executable name"))?;
            if unique.insert(name.to_lowercase()) {
                ensure!(names.len() < MAX_IGNORED, "Too many ignored apps");
                names.push(name);
            }
        }
        Ok(names)
    }

    pub fn normalize(mut self) -> Self {
        let mut unique = HashSet::new();
        self.remind_at_sign_in &= self.detect;
        self.remind_after_resume &= self.detect;
        self.retention_days = self.retention_days.clamp(1, MAX_RETENTION_DAYS);
        self.ignore = self
            .ignore
            .iter()
            .filter_map(|s| process_name(s))
            .filter(|s| unique.insert(s.to_lowercase()))
            .take(MAX_IGNORED)
            .collect();
        self
    }

    pub(crate) fn ignored(&self) -> HashSet<String> {
        self.ignore.iter().map(|s| s.to_lowercase()).collect()
    }

    pub(crate) fn allows(&self, trigger: Trigger) -> bool {
        self.detect
            && match trigger {
                Trigger::SignIn => self.remind_at_sign_in,
                Trigger::Resume => self.remind_after_resume,
            }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LegacyValue {
    Name(String),
    Ordinal(u8),
}

macro_rules! persisted {
    ($name:ident { $($value:ident),+ }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
        pub(crate) enum $name { $($value),+ }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                match LegacyValue::deserialize(d)? {
                    LegacyValue::Name(text) => {
                        $(if text.trim().eq_ignore_ascii_case(stringify!($value)) { return Ok(Self::$value); })+
                    }
                    LegacyValue::Ordinal(i) => {
                        if let Some(value) = [$(Self::$value),+].get(usize::from(i)) { return Ok(*value); }
                    }
                }
                Err(D::Error::custom("Unknown shutdown history value"))
            }
        }
    };
}

persisted! { ApplicationStatus { Running, Minimized, Unresponsive, Unknown } }
persisted! { ShutdownRequest { Started, Accepted, Failed, Simulated } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Trigger {
    SignIn,
    Resume,
}

fn read_icon<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
    let Some(encoded) = Option::<String>::deserialize(d)? else {
        return Ok(None);
    };
    if encoded.len() > MAX_ICON_BYTES.div_ceil(3) * 4 {
        return Err(D::Error::custom("Oversized icon"));
    }
    STANDARD.decode(encoded).map(Some).map_err(D::Error::custom)
}

fn write_icon<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
    match bytes {
        Some(bytes) => s.serialize_str(&STANDARD.encode(bytes)),
        None => s.serialize_none(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RunningApplication {
    pub name: String,
    pub process: String,
    pub status: ApplicationStatus,
    #[serde(default, deserialize_with = "read_icon", serialize_with = "write_icon")]
    pub icon_png: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ApplicationSnapshot {
    pub applications: Vec<RunningApplication>,
    #[serde(default)]
    pub incomplete: bool,
}

impl ApplicationSnapshot {
    pub(crate) fn sanitized(self, ignored: &HashSet<String>) -> Self {
        let mut result = Self {
            incomplete: self.incomplete,
            ..Self::default()
        };
        let mut seen = HashSet::new();
        for app in self.applications {
            let Some(process) = process_name(&app.process) else {
                continue;
            };
            let key = process.to_lowercase();
            if ignored.contains(&key) || !seen.insert(key) {
                continue;
            }
            if result.applications.len() == MAX_APPLICATIONS {
                result.incomplete = true;
                break;
            }
            result.applications.push(RunningApplication {
                name: caption(&app.name),
                process,
                status: app.status,
                icon_png: app
                    .icon_png
                    .filter(|v| !v.is_empty() && v.len() <= MAX_ICON_BYTES),
            });
        }
        result
            .applications
            .sort_by_cached_key(|app| app.name.to_lowercase());
        result
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ShutdownLog {
    pub id: Uuid,
    pub schedule_id: Uuid,
    pub task_name: String,
    pub action: PowerAction,
    pub scheduled_for: Option<Instant>,
    pub detected_at: Instant,
    pub result: ShutdownRequest,
    pub snapshot: ApplicationSnapshot,
}

impl ShutdownLog {
    pub(crate) fn valid(&self, id: Uuid, number: i64) -> bool {
        self.id == id
            && self.action.is_shutdown_or_restart()
            && ticks(self.detected_at) == number
            && self.task_name.encode_utf16().count() <= 256
            && self.snapshot.applications.len() <= MAX_APPLICATIONS
            && self.snapshot.applications.iter().all(|app| {
                app.name.encode_utf16().count() <= 256
                    && app.process.encode_utf16().count() <= 255
                    && app
                        .icon_png
                        .as_ref()
                        .is_none_or(|icon| icon.len() <= MAX_ICON_BYTES)
            })
    }

    pub(crate) fn matches(&self, date: Option<NaiveDate>, query: &str) -> bool {
        if date.is_some_and(|date| self.detected_at.with_timezone(&Local).date_naive() != date) {
            return false;
        }
        let term = query.trim().to_lowercase();
        term.is_empty()
            || self.snapshot.applications.iter().any(|app| {
                app.name.to_lowercase().contains(&term)
                    || app.process.to_lowercase().contains(&term)
            })
    }
}
