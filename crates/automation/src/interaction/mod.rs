//! Only verified structural control metadata and deliberate gestures become steps.
//! No window titles, editable values, keyboard data or screen images are collected.
pub(crate) mod control;
pub(crate) mod dispatch;
pub(crate) mod sequence;
#[cfg(test)]
mod tests;
use crate::{
    PointerAction, PointerKind, RecordedPoint as Point,
    engine::{Fault, StepResult},
    model::{base_name, path_eq, program},
};
use control::ControlKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecorderApplication {
    pub path: String,
    pub process_id: u32,
    pub(crate) creation: u64,
}

impl RecorderApplication {
    #[cfg(feature = "test-tools")]
    pub fn sample(path: impl Into<String>, process_id: u32) -> Self {
        Self {
            path: path.into(),
            process_id,
            creation: 0,
        }
    }

    pub(crate) fn same(&self, candidate: &Self) -> bool {
        self.creation != 0
            && self.process_id == candidate.process_id
            && self.creation == candidate.creation
            && path_eq(&self.path, &candidate.path)
    }
}

pub(crate) fn allowed_path(value: &str) -> bool {
    const EXCLUDED: &[&str] = &[
        "tenttimer",
        "nappilot",
        "logonui",
        "credentialuibroker",
        "consent",
        "lsass",
        "winlogon",
        "lockapp",
        "securityhealthsystray",
        "sechealthui",
        "systemsettings",
        "useraccountbroker",
        "applicationframehost",
        "shellexperiencehost",
        "textinputhost",
        "microsoft.aad.brokerplugin",
        "keepass",
        "keepassxc",
        "bitwarden",
        "1password",
        "lastpass",
        "dashlane",
        "nordpass",
        "passwordsafe",
        "enpass",
        "mstsc",
        "msrdc",
        "cmd",
        "pwsh",
        "powershell",
        "regedit",
        "wscript",
        "cscript",
        "mshta",
        "rundll32",
        "msiexec",
        "mmc",
        "taskmgr",
        "conhost",
        "windowsterminal",
        "shutdown",
        "reg",
        "schtasks",
        "runas",
        "taskkill",
        "net",
        "control",
    ];
    if !program(value) || value.contains('/') || value.contains(r"\\") {
        return false;
    }
    let file = base_name(value).to_ascii_lowercase();
    file.strip_suffix(".exe")
        .is_some_and(|name| !name.is_empty() && !EXCLUDED.contains(&name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Bounds {
    pub fn valid(self) -> bool {
        self.right.checked_sub(self.left).is_some_and(|v| v >= 2)
            && self.bottom.checked_sub(self.top).is_some_and(|v| v >= 2)
    }
    pub fn contains(self, point: Point) -> bool {
        (self.left..self.right).contains(&point.x) && (self.top..self.bottom).contains(&point.y)
    }
    pub fn point(self, x: f64, y: f64) -> Point {
        Point {
            x: self.left + (f64::from(self.right - self.left - 1) * x).round_ties_even() as i32,
            y: self.top + (f64::from(self.bottom - self.top - 1) * y).round_ties_even() as i32,
        }
    }
    pub fn x(self, point: Point) -> f64 {
        f64::from(point.x - self.left) / f64::from(self.right - self.left - 1)
    }
    pub fn y(self, point: Point) -> f64 {
        f64::from(point.y - self.top) / f64::from(self.bottom - self.top - 1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetWindow {
    pub app: RecorderApplication,
    pub foreground: isize,
    pub root: isize,
    pub class: String,
    pub bounds: Bounds,
}

impl PointerAction {
    pub(crate) fn start_key(&self) -> ControlKey {
        ControlKey {
            kind: self.control_type,
            id: self.automation_id.clone(),
        }
    }
    pub(crate) fn end_key(&self) -> ControlKey {
        ControlKey {
            kind: self.end_control_type,
            id: self.end_automation_id.clone(),
        }
    }
    pub fn can_play(&self) -> bool {
        self.is_valid()
            && self.start_key().valid(self.kind == PointerKind::Wheel)
            && (self.kind != PointerKind::Drag || self.end_key().valid(false))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Located {
    pub key: ControlKey,
    pub point: Point,
    pub child: isize,
    pub can_invoke: bool,
}

/// A named control may be found by relocation, relative location, then the
/// recorded physical point. Only a plain control miss may advance this search.
pub(crate) fn locate_before_dispatch(
    bounds: Bounds,
    relative: Point,
    original: Option<Point>,
    key: &ControlKey,
    mut probe: impl FnMut(Point, bool) -> StepResult<Located>,
) -> StepResult<Located> {
    let mut check = |point: Point, relocate: bool| {
        let found = probe(point, relocate)?;
        if &found.key != key || !bounds.contains(found.point) {
            return Err(Fault::new("Interaction.Target"));
        }
        Ok(found)
    };
    if key.id.is_empty() {
        return check(relative, false);
    }
    match check(relative, true) {
        Err(e) if e == Fault::new("Interaction.Control") => (),
        other => return other,
    }
    match check(relative, false) {
        Err(e) if e == Fault::new("Interaction.Control") => {
            if let Some(point) = original
                && point.in_range()
                && point != relative
                && bounds.contains(point)
            {
                return check(point, false);
            }
            Err(e)
        }
        other => other,
    }
}
