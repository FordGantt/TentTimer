use super::{ControlKey, Point, RecorderApplication, TargetWindow};
use crate::{AutomationStep, LaunchIdentity, PointerAction, PointerKind, StepKind};
use std::collections::HashSet;

pub(crate) const MAX_ACTIONS: usize = 90;

pub(crate) struct Gesture {
    pub control: ControlKey,
    pub destination: Option<ControlKey>,
    pub start: Point,
    pub end: Point,
    pub down: i32,
    pub up: i32,
    pub kind: PointerKind,
    pub wheel: i32,
}

pub(crate) struct Sequence {
    double_click_ms: i32,
    drag_width: u32,
    drag_height: u32,
    seen: HashSet<String>,
    foreground: Option<(isize, RecorderApplication)>,
    last_time: i32,
    actions: usize,
    step_limit: usize,
    pub steps: Vec<AutomationStep>,
}

impl Sequence {
    pub fn new(double_click_ms: i32, drag_width: i32, drag_height: i32) -> Self {
        Self {
            double_click_ms,
            drag_width: drag_width.max(3) as u32,
            drag_height: drag_height.max(3) as u32,
            seen: HashSet::new(),
            foreground: None,
            last_time: 0,
            actions: 0,
            step_limit: crate::STEP_LIMIT,
            steps: vec![],
        }
    }

    pub fn count(&self) -> usize {
        self.actions
    }
    pub fn discard(&mut self) {
        self.steps.clear();
        self.actions = 0;
        self.step_limit = 0;
    }
    pub fn full(&self) -> bool {
        self.actions >= MAX_ACTIONS || self.steps.len() >= self.step_limit
    }
    pub fn with_step_limit(mut self, available: usize) -> Self {
        self.step_limit = available.min(crate::STEP_LIMIT);
        self
    }

    /// Never split a delay from its gesture or a wait from its initial focus.
    /// If the draft is nearly full, keep all previous, complete gestures.
    fn fits(&mut self, at: i32, actions: usize) -> bool {
        let needed = actions + usize::from(at > self.last_time);
        if self.actions + actions > MAX_ACTIONS || self.steps.len() + needed > self.step_limit {
            self.step_limit = self.steps.len();
            return false;
        }
        true
    }

    pub fn launch(&mut self, app: &RecorderApplication, identity: LaunchIdentity) {
        self.add(
            0,
            AutomationStep {
                kind: StepKind::Launch,
                target: app.path.clone(),
                launch_identity: Some(identity),
                ..Default::default()
            },
        );
    }

    pub fn focus(&mut self, app: &RecorderApplication, hwnd: isize, at: i32) {
        if self.full()
            || self
                .foreground
                .as_ref()
                .is_some_and(|(id, old)| *id == hwnd && old.same(app))
        {
            return;
        }
        let first = self.seen.insert(crate::model::ordinal_upper(&app.path));
        if !self.fits(at, 1 + usize::from(first)) {
            return;
        }
        if first {
            self.add(
                at,
                AutomationStep {
                    kind: StepKind::WaitForWindow,
                    target: app.path.clone(),
                    ..Default::default()
                },
            );
        }
        self.add(
            at,
            AutomationStep {
                kind: StepKind::Focus,
                target: app.path.clone(),
                ..Default::default()
            },
        );
        self.foreground = Some((hwnd, app.clone()));
    }

    pub fn end_focus(&mut self) {
        self.foreground = None;
    }

    pub fn is_drag(&self, start: Point, end: Point) -> bool {
        start.x.abs_diff(end.x) >= self.drag_width || start.y.abs_diff(end.y) >= self.drag_height
    }

    fn add(&mut self, time: i32, step: AutomationStep) {
        if self.full() {
            return;
        }
        let delay = (time - self.last_time).clamp(0, 300_000);
        if delay > 0 {
            self.steps.push(AutomationStep {
                kind: StepKind::Delay,
                delay_ms: delay,
                ..Default::default()
            });
        }
        self.steps.push(step);
        self.actions += 1;
        self.last_time = time;
    }

    pub fn record(&mut self, window: &TargetWindow, gesture: Gesture) -> bool {
        let Gesture {
            control,
            destination,
            start,
            end,
            down,
            up,
            mut kind,
            wheel,
        } = gesture;
        let bounds = window.bounds;
        if self.full()
            || !self
                .foreground
                .as_ref()
                .is_some_and(|(id, app)| *id == window.foreground && app.same(&window.app))
            || !bounds.valid()
            || !bounds.contains(start)
            || !bounds.contains(end)
            || down < 0
            || up < down
            || up - down > 30_000
            || !control.valid(kind == PointerKind::Wheel)
        {
            return false;
        }
        if self.is_drag(start, end) {
            if kind != PointerKind::LeftClick
                || !destination.as_ref().is_some_and(|key| key.valid(false))
            {
                return false;
            }
            kind = PointerKind::Drag;
        } else if destination.is_some()
            || !matches!(
                kind,
                PointerKind::LeftClick | PointerKind::RightClick | PointerKind::Wheel
            )
        {
            return false;
        }
        let pointer = PointerAction {
            kind,
            x: bounds.x(start),
            y: bounds.y(start),
            end_x: bounds.x(end),
            end_y: bounds.y(end),
            wheel_delta: wheel,
            duration_ms: up - down,
            window_class: window.class.clone(),
            original_point: (!control.id.is_empty()).then_some(start),
            original_end: destination
                .as_ref()
                .is_some_and(|key| !key.id.is_empty())
                .then_some(end),
            automation_id: control.id,
            control_type: control.kind,
            end_control_type: destination.as_ref().map_or(0, |key| key.kind),
            end_automation_id: destination.map_or_else(String::new, |key| key.id),
        };
        if !pointer.can_play() {
            return false;
        }
        if let Some(step) = self.steps.last()
            && step.target == window.app.path
            && let Some(previous) = &step.pointer
            && previous.kind == kind
            && previous.control_type == pointer.control_type
            && previous.automation_id == pointer.automation_id
            && previous.window_class == pointer.window_class
            && !self.is_drag(bounds.point(previous.x, previous.y), start)
            && down >= self.last_time
        {
            let mut merged = previous.clone();
            if kind == PointerKind::LeftClick
                && down - self.last_time + previous.duration_ms <= self.double_click_ms
            {
                merged.kind = PointerKind::DoubleClick;
            } else if kind == PointerKind::Wheel
                && down - self.last_time < 150
                && wheel.signum() == previous.wheel_delta.signum()
                && (previous.wheel_delta + wheel).abs() <= 12_000
            {
                merged.wheel_delta += wheel;
            }
            if merged != *previous {
                if let Some(last) = self.steps.last_mut() {
                    last.pointer = Some(merged);
                }
                self.last_time = up;
                return true;
            }
        }
        if !self.fits(down, 1) {
            return false;
        }
        self.add(
            down,
            AutomationStep {
                kind: StepKind::Pointer,
                target: window.app.path.clone(),
                timeout_seconds: if pointer.duration_ms > 20_000 { 60 } else { 30 },
                pointer: Some(pointer),
                ..Default::default()
            },
        );
        self.last_time = up;
        true
    }
}
