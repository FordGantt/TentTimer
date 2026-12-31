//! Playback addresses only the verified child window or named UIA command.
//! Never move the system cursor or synthesize desktop-wide input.
use super::{
    locator::{Query, invocation_pending, invoke_once},
    window::{hwnd, identity, pid, receiver_point, resolve, root_of},
};
use crate::{
    DesktopState, PointerAction, PointerKind, RecordedPoint as Point,
    engine::{Fault, StepGuard, StepResult},
    interaction::{
        Located, TargetWindow,
        dispatch::{Message, Recipient, dispatch, pack},
        locate_before_dispatch,
    },
};
use std::time::Duration;
use tt_scheduler::desktop_state;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, SendMessageTimeoutW, WM_CANCELMODE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

const TARGET: Fault = Fault {
    code: "Interaction.Target",
    uncertain: false,
};

pub(super) fn play(path: &str, action: &PointerAction, guard: &StepGuard) -> StepResult<()> {
    guard.check()?;
    if !action.can_play() {
        return Err(Fault::new("Interaction.Invalid"));
    }
    if invocation_pending() {
        return Err(Fault::uncertain("Interaction.Busy"));
    }
    let window = resolve(path, &action.window_class)?;
    let bounds = window.bounds;
    let relative = bounds.point(action.x, action.y);
    let mut end = bounds.point(action.end_x, action.end_y);
    if action.kind == PointerKind::Drag {
        let key = action.end_key();
        end = locate_before_dispatch(bounds, end, action.original_end, &key, |point, relocate| {
            guard.check()?;
            Query {
                window: window.clone(),
                point,
                expected: Some(key.clone()),
                wheel: false,
                relocate,
                allow_invoke: false,
            }
            .start()?
            .wait(guard)
        })?
        .point;
    }
    let key = action.start_key();
    let query = |point, relocate| Query {
        window: window.clone(),
        point,
        expected: Some(key.clone()),
        wheel: action.kind == PointerKind::Wheel,
        relocate,
        allow_invoke: action.kind == PointerKind::LeftClick,
    };
    let located = locate_before_dispatch(
        bounds,
        relative,
        action.original_point,
        &key,
        |point, relocate| {
            guard.check()?;
            query(point, relocate).start()?.wait(guard)
        },
    )?;
    if located.can_invoke {
        // The second probe must match the original point and command exactly.
        return invoke_once(query(located.point, false), located, guard);
    }
    let mut target = WindowRecipient {
        guard,
        window: &window,
        found: &located,
        action,
        attempted: false,
    };
    match dispatch(action, located.point, end, &mut target) {
        Err(error) if target.attempted => Err(Fault::uncertain(error.code)),
        result => result,
    }
}

fn send_to_child(child: isize, code: u32, flags: i32, packed: isize) -> bool {
    let mut ignored = 0;
    unsafe {
        SendMessageTimeoutW(
            hwnd(child),
            code,
            flags as usize,
            packed,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            500,
            &mut ignored,
        ) != 0
    }
}

struct WindowRecipient<'a> {
    guard: &'a StepGuard,
    window: &'a TargetWindow,
    found: &'a Located,
    action: &'a PointerAction,
    attempted: bool,
}

impl Recipient for WindowRecipient<'_> {
    fn pause(&mut self, duration: Duration) -> StepResult<()> {
        self.guard.pause(duration)
    }

    fn send(&mut self, msg: Message) -> StepResult<()> {
        // A separate worker monitors a drag for permission changes every
        // 250ms. Fully reread the policy at press/release and wheel boundaries.
        if msg.code == WM_MOUSEMOVE {
            self.guard.check()?;
        } else {
            self.guard.verify()?;
        }
        let child = self.found.child;
        if !self.window.current()
            || root_of(child) != self.window.root
            || pid(child) != self.window.app.process_id
        {
            return Err(TARGET);
        }
        let hit = self.window.owns(msg.point).ok_or(TARGET)?;
        if msg.point == self.found.point && hit != child {
            return Err(TARGET);
        }
        let client = receiver_point(child, msg.point, msg.code == WM_MOUSEWHEEL).ok_or(TARGET)?;
        let data = pack(client)?;
        self.guard.check()?;
        self.attempted = true;
        if !send_to_child(child, msg.code, msg.flags, data) {
            return Err(Fault::uncertain("Interaction.Busy"));
        }
        Ok(())
    }

    fn recheck(&mut self, point: Point) -> StepResult<()> {
        let drag = self.action.kind == PointerKind::Drag;
        let key = if drag {
            self.action.end_key()
        } else {
            self.action.start_key()
        };
        // An in-progress gesture cannot relocate to another point, even if
        // the first click changed the page layout.
        let current = Query {
            window: self.window.clone(),
            point,
            expected: Some(key),
            wheel: false,
            relocate: false,
            allow_invoke: false,
        }
        .start()?
        .wait(self.guard)?;
        if !drag && current.child != self.found.child {
            return Err(TARGET);
        }
        Ok(())
    }

    fn abort(&mut self) {
        let child = self.found.child;
        if self.attempted
            && desktop_state() == DesktopState::Ready
            && identity(pid(child)).is_some_and(|app| self.window.app.same(&app))
            && root_of(child) == self.window.root
            && pid(self.window.root) == self.window.app.process_id
        {
            send_to_child(child, WM_CANCELMODE, 0, 0);
        }
    }
}

#[cfg(all(test, feature = "native-fixture-test"))]
mod fixture;
