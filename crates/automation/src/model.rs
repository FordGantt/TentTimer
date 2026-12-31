use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

pub const STEP_LIMIT: usize = 200;
pub const PRESET_LIMIT: usize = 64;
#[cfg(test)]
mod tests;

macro_rules! options {
    ($name:ident { $first:ident $(,$rest:ident)* }) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
        pub enum $name {
            #[default]
            $first, $($rest),*
        }
        impl $name {
            pub const ALL: &'static [Self] = &[Self::$first, $(Self::$rest),*];
            pub fn as_str(self) -> &'static str {
                match self {
                    Self::$first => stringify!($first),
                    $(Self::$rest => stringify!($rest)),*
                }
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                #[derive(Deserialize)]
                #[serde(untagged)]
                enum Value { Number(usize), Text(String) }
                let item = match Value::deserialize(d)? {
                    Value::Number(n) => Self::ALL.get(n),
                    Value::Text(value) => Self::ALL.iter().find(|v| v.as_str().eq_ignore_ascii_case(value.trim())),
                };
                item.copied().ok_or_else(|| serde::de::Error::custom("invalid automation enum"))
            }
        }
    };
}

options!(StepKind {
    Launch,
    OpenFile,
    OpenFolder,
    Website,
    Delay,
    WaitForWindow,
    Focus,
    Pointer
});
options!(OnFailure {
    Stop,
    Continue,
    RetryOnce
});
options!(WhenLocked { Wait, Skip, Stop });
options!(RunMode {
    Scheduled,
    Test,
    Play,
    Preview
});
options!(RunStatus {
    Running,
    Completed,
    Partial,
    Failed,
    Cancelled,
    Simulated,
    Skipped,
    TimedOut,
    Interrupted
});
options!(PointerKind {
    LeftClick,
    RightClick,
    DoubleClick,
    Drag,
    Wheel
});
options!(SessionRequirement {
    Background,
    Interactive,
    PermissionMissing
});
options!(RecorderState {
    Waiting,
    Recording,
    Paused,
    Complete,
    Failed
});

fn one() -> i32 {
    1
}

fn fits(value: &str, max: usize) -> bool {
    value.encode_utf16().count() <= max && !value.chars().any(char::is_control)
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LaunchIdentity {
    #[serde(default = "one")]
    pub version: i32,
    pub canonical_path: String,
    pub volume_serial_number: u32,
    pub file_id: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_access_hash: Option<String>,
}

impl LaunchIdentity {
    pub fn is_valid(&self) -> bool {
        self.version == 1
            && self.file_id != 0
            && fits(&self.canonical_path, 2048)
            && local(&self.canonical_path)
            && self.canonical_path.as_bytes()[2] == b'\\'
            && digest(&self.sha256)
            && self.shared_access_hash.as_deref().is_none_or(digest)
    }

    pub(crate) fn same_file(&self, other: &Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.file_id == other.file_id
            && self.volume_serial_number == other.volume_serial_number
            && self.shared_access_hash == other.shared_access_hash
            && path_eq(&self.canonical_path, &other.canonical_path)
            && self.sha256.eq_ignore_ascii_case(&other.sha256)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AutomationOptions {
    pub wake_enabled: bool,
    pub allow_launch: bool,
    pub record_enabled: bool,
    pub auto_replay: bool,
    pub when_already_awake: bool,
    pub wake_authentication: bool,
    pub unlock_timeout_seconds: i32,
}

impl Default for AutomationOptions {
    fn default() -> Self {
        Self {
            wake_enabled: false,
            allow_launch: false,
            record_enabled: false,
            auto_replay: false,
            when_already_awake: false,
            wake_authentication: false,
            unlock_timeout_seconds: 300,
        }
    }
}

impl AutomationOptions {
    /// Switching the parent back on cannot revive a revoked grant.
    pub fn normalize(&self) -> Self {
        Self {
            unlock_timeout_seconds: self.unlock_timeout_seconds.clamp(15, 1200),
            ..if self.wake_enabled {
                *self
            } else {
                Self::default()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RecordedPoint {
    pub x: i32,
    pub y: i32,
}

impl RecordedPoint {
    pub fn in_range(self) -> bool {
        i16::try_from(self.x).is_ok() && i16::try_from(self.y).is_ok()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PointerAction {
    pub kind: PointerKind,
    pub x: f64,
    pub y: f64,
    pub end_x: f64,
    pub end_y: f64,
    pub wheel_delta: i32,
    pub duration_ms: i32,
    pub automation_id: String,
    pub control_type: i32,
    pub end_automation_id: String,
    pub end_control_type: i32,
    pub window_class: String,
    pub original_point: Option<RecordedPoint>,
    pub original_end: Option<RecordedPoint>,
}

impl PointerAction {
    /// Legacy drags without an end control remain editable. Playback checks both ends.
    pub fn is_valid(&self) -> bool {
        [self.x, self.y, self.end_x, self.end_y]
            .into_iter()
            .all(|x| (0.0..=1.0).contains(&x))
            && (0..=30_000).contains(&self.duration_ms)
            && (-12_000..=12_000).contains(&self.wheel_delta)
            && (self.wheel_delta != 0) == (self.kind == PointerKind::Wheel)
            && (50_000..=50_049).contains(&self.control_type)
            && !self.window_class.is_empty()
            && fits(&self.window_class, 256)
            && fits(&self.automation_id, 96)
            && self
                .original_point
                .is_none_or(|p| p.in_range() && !self.automation_id.is_empty())
            && self.original_end.is_none_or(|p| {
                p.in_range() && !self.end_automation_id.is_empty() && self.kind == PointerKind::Drag
            })
            && if self.end_control_type == 0 {
                self.end_automation_id.is_empty()
            } else {
                self.kind == PointerKind::Drag
                    && (50_000..=50_049).contains(&self.end_control_type)
                    && fits(&self.end_automation_id, 96)
            }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AutomationStep {
    pub kind: StepKind,
    pub target: String,
    pub arguments: String,
    pub enabled: bool,
    pub delay_ms: i32,
    pub timeout_seconds: i32,
    pub when_locked: WhenLocked,
    pub on_failure: OnFailure,
    pub pointer: Option<PointerAction>,
    pub run_in_background: bool,
    pub launch_identity: Option<LaunchIdentity>,
}

impl Default for AutomationStep {
    fn default() -> Self {
        Self {
            kind: StepKind::Launch,
            target: String::new(),
            arguments: String::new(),
            enabled: true,
            delay_ms: 2000,
            timeout_seconds: 30,
            when_locked: WhenLocked::Wait,
            on_failure: OnFailure::Stop,
            pointer: None,
            run_in_background: false,
            launch_identity: None,
        }
    }
}

impl AutomationStep {
    pub fn opens_target(&self) -> bool {
        matches!(
            self.kind,
            StepKind::Launch | StepKind::OpenFile | StepKind::OpenFolder | StepKind::Website
        )
    }

    pub fn requires_desktop(&self) -> bool {
        !(self.kind == StepKind::Delay || self.kind == StepKind::Launch && self.run_in_background)
    }

    pub fn classify(&self, options: &AutomationOptions) -> SessionRequirement {
        if !options.wake_enabled
            || self.opens_target() && !options.allow_launch
            || self.kind == StepKind::Pointer && !options.auto_replay
        {
            SessionRequirement::PermissionMissing
        } else if self.kind == StepKind::Delay
            || options.wake_authentication && !self.requires_desktop()
        {
            SessionRequirement::Background
        } else {
            SessionRequirement::Interactive
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=300).contains(&self.timeout_seconds)
                && (0..=300_000).contains(&self.delay_ms)
                && (self.kind != StepKind::Delay || self.delay_ms > 0)
                && (!self.run_in_background || self.kind == StepKind::Launch),
            "InvalidStep"
        );
        ensure!(
            fits(&self.arguments, 2048)
                && (self.kind == StepKind::Launch || self.arguments.is_empty()),
            "InvalidArgs"
        );
        ensure!(
            fits(&self.target, 2048) && self.target == self.target.trim(),
            "BadTarget"
        );
        ensure!(
            match &self.pointer {
                Some(p) => self.kind == StepKind::Pointer && p.is_valid(),
                None => self.kind != StepKind::Pointer,
            },
            "InvalidGesture"
        );
        if let Some(id) = &self.launch_identity {
            ensure!(
                self.kind == StepKind::Launch && id.is_valid(),
                "InvalidStep"
            );
        }
        let value = self.target.as_str();
        match self.kind {
            StepKind::Delay => ensure!(value.is_empty(), "BadTarget"),
            StepKind::Website => ensure!(web_address(value), "BadUrl"),
            StepKind::OpenFolder => ensure!(local(value), "BadPath"),
            StepKind::OpenFile => {
                let extension = base_name(value)
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase());
                ensure!(
                    local(value) && extension.is_some_and(|s| DOCUMENTS.contains(&s.as_str())),
                    "BadDocument"
                );
            }
            _ => ensure!(program(value), "BadProgram"),
        }
        Ok(())
    }
}

fn web_address(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !host.is_empty()
        && !host.contains('@')
        && !value.contains(['\\', ' '])
        && url::Url::parse(value).is_ok_and(|url| {
            url.has_host() && url.username().is_empty() && url.password().is_none()
        })
}

pub(crate) fn base_name(value: &str) -> &str {
    value.rsplit(['\\', '/']).next().unwrap_or_default()
}

/// .NET's invariant casing uses one scalar at a time. In particular the
/// German sharp s must not be expanded, and dotless i is not ASCII I.
pub(crate) fn ordinal_upper(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            let mut mapping = c.to_uppercase();
            let first = mapping.next().unwrap_or(c);
            if c == 'ı' || mapping.next().is_some() {
                c
            } else {
                first
            }
        })
        .collect()
}

pub(crate) fn path_eq(left: &str, right: &str) -> bool {
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
        let a: Vec<u16> = left.encode_utf16().collect();
        let b: Vec<u16> = right.encode_utf16().collect();
        // Windows performs ordinal case matching without expanding Unicode characters.
        unsafe {
            CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1)
                == CSTR_EQUAL
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn device(component: &str) -> bool {
    let name = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) || (name.starts_with("lpt") || name.starts_with("com"))
        && name.chars().count() == 4
        && name.ends_with(['1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³'])
}

fn local(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
        && !value[2..].contains([':', '*', '?', '"', '<', '>', '|'])
        && !value[3..]
            .split(['\\', '/'])
            .any(|p| p.ends_with([' ', '.']) || device(p))
}

pub(crate) fn program(value: &str) -> bool {
    let name = base_name(value).to_ascii_lowercase();
    fits(value, 2048)
        && local(value)
        && name.ends_with(".exe")
        && !BLOCKED_PROGRAMS.contains(&name.as_str())
}

const DOCUMENTS: &[&str] = &[
    "txt", "md", "pdf", "rtf", "csv", "doc", "docx", "xlsx", "xls", "ppt", "pptx", "odt", "ods",
    "odp", "jpeg", "jpg", "png", "webp", "gif", "bmp", "tif", "tiff", "heic", "avif", "mp3", "wav",
    "flac", "mp4", "m4a", "mov", "avi", "mkv", "webm", "ogg", "srt", "blend", "psd", "kra", "dwg",
    "json", "log",
];

const BLOCKED_PROGRAMS: &[&str] = &[
    "tenttimer.exe",
    "nappilot.exe",
    "shutdown.exe",
    "cmd.exe",
    "powershell.exe",
    "powershell_ise.exe",
    "pwsh.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "rundll32.exe",
    "regsvr32.exe",
    "schtasks.exe",
    "msiexec.exe",
    "conhost.exe",
    "wt.exe",
    "wsl.exe",
    "explorer.exe",
    "reg.exe",
    "taskkill.exe",
    "logoff.exe",
    "tsdiscon.exe",
    "runas.exe",
];

fn unchecked(value: &bool) -> bool {
    !value
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WakePreset {
    pub id: Uuid,
    pub name: String,
    pub steps: Vec<AutomationStep>,
    #[serde(default, skip_serializing_if = "unchecked")]
    pub requires_review: bool,
}

impl Default for WakePreset {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            steps: Vec::new(),
            requires_review: false,
        }
    }
}

impl WakePreset {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_nil() && !self.name.trim().is_empty() && fits(&self.name, 80),
            "BadName"
        );
        ensure!((1..=STEP_LIMIT).contains(&self.steps.len()), "BadCount");
        self.steps.iter().try_for_each(AutomationStep::validate)
    }

    pub fn move_step(&mut self, from: usize, to: usize) -> Result<()> {
        ensure!(
            from < self.steps.len() && to < self.steps.len(),
            "InvalidStep"
        );
        if from != to {
            let step = self.steps.remove(from);
            self.steps.insert(to, step);
        }
        Ok(())
    }

    pub fn duplicate_step(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.steps.len(), "InvalidStep");
        ensure!(self.steps.len() < STEP_LIMIT, "BadCount");
        self.steps.insert(index + 1, self.steps[index].clone());
        Ok(())
    }

    pub fn append_steps(&mut self, steps: Vec<AutomationStep>) -> Result<()> {
        ensure!(self.steps.len() + steps.len() <= STEP_LIMIT, "BadCount");
        steps.iter().try_for_each(AutomationStep::validate)?;
        self.steps.extend(steps);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AutomationConfig {
    pub version: i32,
    pub revision: Uuid,
    pub options: AutomationOptions,
    pub presets: Vec<WakePreset>,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            version: 1,
            revision: Uuid::nil(),
            options: AutomationOptions::default(),
            presets: vec![],
        }
    }
}

impl AutomationConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.presets.len() <= PRESET_LIMIT,
            "ConfigInvalid"
        );
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for p in &self.presets {
            ensure!(ids.insert(p.id), "ConfigInvalid");
            p.validate()?;
            ensure!(names.insert(ordinal_upper(p.name.trim())), "DuplicateName");
        }
        Ok(())
    }

    /// Called only when the user explicitly saves this individual preset.
    /// Saving global options or importing a file leaves every review flag intact.
    pub fn upsert(&mut self, mut preset: WakePreset) -> Result<()> {
        preset.name = preset.name.trim().to_owned();
        preset.validate()?;
        ensure!(
            !preset
                .steps
                .iter()
                .any(|s| s.enabled && s.kind == StepKind::Launch && s.launch_identity.is_none()),
            "LaunchReview"
        );
        let mut next = self.clone();
        preset.requires_review = false;
        if let Some(item) = next.presets.iter_mut().find(|item| item.id == preset.id) {
            *item = preset;
        } else {
            ensure!(next.presets.len() < PRESET_LIMIT, "TooMany");
            next.presets.push(preset);
        }
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub fn delete(&mut self, id: Uuid, linked_count: usize) -> Result<()> {
        ensure!(linked_count == 0, "Adv.Bound");
        let Some(index) = self.presets.iter().position(|item| item.id == id) else {
            bail!("Adv.Missing");
        };
        self.presets.remove(index);
        Ok(())
    }
}

/// Validate an editor change, preserving only the original control identity on
/// a recorded action. An executable requiring review is re-opened on both clicks.
pub fn prepare_step(
    original: Option<&AutomationStep>,
    edited: &mut AutomationStep,
    reviewed: &mut Option<LaunchIdentity>,
) -> Result<()> {
    prepare_with(original, edited, reviewed, crate::authorize_launch)
}

fn prepare_with(
    original: Option<&AutomationStep>,
    edited: &mut AutomationStep,
    reviewed: &mut Option<LaunchIdentity>,
    authorize: impl FnOnce(&str) -> Result<LaunchIdentity>,
) -> Result<()> {
    edited.launch_identity = None;
    if edited.kind != StepKind::Launch {
        edited.arguments.clear();
        edited.run_in_background = false;
        *reviewed = None;
    }
    if edited.kind == StepKind::Delay {
        edited.target.clear();
    }
    edited.target = edited.target.trim().to_owned();
    edited.arguments = edited.arguments.trim().to_owned();
    if let Some(old) = original.filter(|s| s.kind == StepKind::Pointer) {
        ensure!(
            edited.kind == StepKind::Pointer && old.target == edited.target,
            "InvalidGesture"
        );
        let (Some(previous), Some(candidate)) = (&old.pointer, &mut edited.pointer) else {
            bail!("InvalidGesture");
        };
        let mut next = previous.clone();
        if previous.x != candidate.x || previous.y != candidate.y {
            next.original_point = None;
        }
        if previous.end_x != candidate.end_x || previous.end_y != candidate.end_y {
            next.original_end = None;
        }
        next.x = candidate.x;
        next.y = candidate.y;
        next.end_x = candidate.end_x;
        next.end_y = candidate.end_y;
        next.duration_ms = candidate.duration_ms;
        next.wheel_delta = candidate.wheel_delta;
        *candidate = next;
    } else {
        ensure!(edited.kind != StepKind::Pointer, "InvalidGesture");
    }
    edited.validate()?;
    if edited.kind != StepKind::Launch {
        return Ok(());
    }
    let identity = authorize(&edited.target)?;
    let prior = original.filter(|s| s.kind == StepKind::Launch && !s.target.is_empty());
    let shared = identity.shared_access_hash.is_some();
    if (prior.is_some() || shared)
        && prior.and_then(|s| s.launch_identity.as_ref()) != Some(&identity)
        && reviewed.as_ref() != Some(&identity)
    {
        if prior.is_some_and(|s| path_eq(&s.target, &edited.target)) {
            edited.run_in_background = false;
        }
        *reviewed = Some(identity);
        if shared {
            bail!("SharedLaunchWarning");
        }
        bail!("LaunchReview");
    }
    *reviewed = None;
    edited.launch_identity = Some(identity);
    Ok(())
}
