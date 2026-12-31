//! An ordered gesture is sent only to a previously validated recipient.
//! Cancellation aborts the original recipient without issuing a blind release.
use super::{Fault, Point, PointerAction, PointerKind, StepResult};
use std::time::Duration;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
    WM_RBUTTONUP,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Message {
    pub code: u32,
    pub flags: i32,
    pub point: Point,
}

pub(crate) fn pack(point: Point) -> StepResult<isize> {
    if !point.in_range() {
        return Err(Fault::new("Interaction.Target"));
    }
    Ok(((point.x & 0xffff) | (point.y << 16)) as isize)
}

pub(crate) trait Recipient {
    fn pause(&mut self, duration: Duration) -> StepResult<()>;
    fn send(&mut self, message: Message) -> StepResult<()>;
    fn recheck(&mut self, point: Point) -> StepResult<()>;
    fn abort(&mut self);
}

pub(crate) fn dispatch(
    action: &PointerAction,
    start: Point,
    end: Point,
    target: &mut impl Recipient,
) -> StepResult<()> {
    if action.kind == PointerKind::Wheel {
        return target.send(Message {
            code: WM_MOUSEWHEEL,
            flags: action.wheel_delta << 16,
            point: start,
        });
    }
    // Even a timed-out press may have reached the application.
    let mut pressed = true;
    let result = (|| {
        let right = action.kind == PointerKind::RightClick;
        target.send(Message {
            code: if right {
                WM_RBUTTONDOWN
            } else {
                WM_LBUTTONDOWN
            },
            flags: if right { 2 } else { 1 },
            point: start,
        })?;
        if action.kind == PointerKind::Drag {
            let duration = action.duration_ms.clamp(60, 30_000);
            let frames = (duration / 24).clamp(3, 400);
            for i in 1..=frames {
                let ms = duration * i / frames - duration * (i - 1) / frames;
                target.pause(Duration::from_millis(ms as u64))?;
                let lerp = |a, b| {
                    (f64::from(a)
                        + (f64::from(b) - f64::from(a)) * f64::from(i) / f64::from(frames))
                    .round_ties_even() as i32
                };
                let point = Point {
                    x: lerp(start.x, end.x),
                    y: lerp(start.y, end.y),
                };
                target.send(Message {
                    code: WM_MOUSEMOVE,
                    flags: 1,
                    point,
                })?;
            }
            target.recheck(end)?;
            target.send(Message {
                code: WM_LBUTTONUP,
                flags: 0,
                point: end,
            })?;
        } else {
            target.send(Message {
                code: if right { WM_RBUTTONUP } else { WM_LBUTTONUP },
                flags: 0,
                point: start,
            })?;
            if action.kind == PointerKind::DoubleClick {
                pressed = false;
                target.pause(Duration::from_millis(45))?;
                target.recheck(start)?;
                pressed = true;
                target.send(Message {
                    code: WM_LBUTTONDBLCLK,
                    flags: 1,
                    point: start,
                })?;
                target.send(Message {
                    code: WM_LBUTTONUP,
                    flags: 0,
                    point: start,
                })?;
            }
        }
        pressed = false;
        Ok(())
    })();
    if pressed {
        target.abort();
    }
    result
}
