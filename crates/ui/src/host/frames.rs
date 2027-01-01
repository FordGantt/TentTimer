//! Only foreground transitions need display-rate frames. Low-rate stars,
//! tooltips, application timers and an idle tray keep the normal message loop.
use super::*;
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};

fn period(hz: f64) -> f64 {
    1. / if (24.0..=1000.0).contains(&hz) {
        hz.min(240.)
    } else {
        60.
    }
}

fn display_period(hwnd: HWND) -> f64 {
    // Read the rate of the monitor containing this window, including when a
    // laptop panel and an external display use different refresh rates.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of_val(&info) as _;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as _,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, std::ptr::from_mut(&mut info).cast()) != 0
            && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0
        {
            return period(f64::from(mode.dmDisplayFrequency));
        }
    }
    period(60.)
}

#[derive(Default)]
pub(super) struct Cadence {
    interval: f64,
    next: f64,
}

impl Cadence {
    /// Use the time sampled for rendering, not the time EndDraw returned.
    /// Extra mouse paints cannot postpone an already scheduled frame.
    pub fn schedule(&mut self, start: f64, interval: impl FnOnce() -> f64) -> f64 {
        if self.interval == 0. {
            self.interval = interval();
            self.next = start + self.interval;
        } else if self.next <= start {
            // Preserve phase across small timing jitter. Skip missed refreshes
            // after a stall instead of producing a burst of catch-up paints.
            let missed = ((start - self.next) / self.interval).floor();
            self.next += (missed + 1.) * self.interval;
            if self.next - start < self.interval * 0.25 {
                self.next = start + self.interval;
            }
        }
        self.next
    }
}

impl Window {
    pub(super) fn schedule_frame(&self, state: &mut State, start: f64, animate: bool) {
        let next = if animate {
            Some(state.cadence.schedule(start, || display_period(self.hwnd)))
        } else {
            state.cadence = Cadence::default();
            None
        };
        self.next_frame.set(next);
    }
}

/// At most one one-shot timer for the UI thread. No worker thread, periodic
/// timer, system timer resolution change, or permission to wake the computer.
#[derive(Default)]
pub(super) struct Pump(HANDLE);

impl Pump {
    fn wait(&mut self, seconds: f64) -> Result<()> {
        unsafe {
            if self.0.is_null() {
                self.0 = CreateWaitableTimerExW(
                    null(),
                    null(),
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS,
                );
            }
            let ticks = -(seconds * 10_000_000.).ceil().max(1.) as i64;
            let armed =
                !self.0.is_null() && SetWaitableTimer(self.0, &ticks, 0, None, null(), 0) != 0;
            let result = if armed {
                MsgWaitForMultipleObjectsEx(1, &self.0, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            } else {
                let ms = (seconds * 1000.).ceil().max(1.) as u32;
                MsgWaitForMultipleObjectsEx(0, null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            };
            if result == WAIT_FAILED {
                return Err(Error::last_os_error().into());
            }
        }
        Ok(())
    }

    pub fn next(&mut self, msg: &mut MSG) -> Result<bool> {
        loop {
            let now = time();
            let mut main_due = false;
            let deadline = WINDOWS.with_borrow(|windows| {
                windows
                    .values()
                    .filter_map(|w| {
                        let due = w.next_frame.get()?;
                        if due > now {
                            Some(due)
                        } else {
                            main_due |= w.spec.tray;
                            w.next_frame.set(None);
                            w.repaint();
                            None
                        }
                    })
                    .min_by(f64::total_cmp)
            });
            unsafe {
                // If drawing takes a whole refresh interval, there can be a
                // WM_PAINT ready on every turn. Windows normally delivers it
                // before WM_TIMER. On a main-window frame, first service the
                // non-paint queue, including expired timers. Preserve priority
                // for input and posted messages. Independent power prompts
                // always keep the ordinary Windows dispatch order.
                let non_paint = PM_QS_SENDMESSAGE | PM_QS_INPUT | PM_QS_POSTMESSAGE;
                if main_due && PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE | non_paint) != 0 {
                    return Ok(msg.message != WM_QUIT);
                }
                let Some(at) = deadline else {
                    let status = GetMessageW(msg, null_mut(), 0, 0);
                    if status < 0 {
                        return Err(Error::last_os_error().into());
                    }
                    return Ok(status != 0);
                };
                if PeekMessageW(msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    return Ok(msg.message != WM_QUIT);
                }
                let remaining = at - time();
                if remaining > 0. {
                    self.wait(remaining)?;
                }
            }
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cadence_accounts_for_drawing_and_does_not_drift_or_build_up_a_backlog() {
        for hz in [60., 120., 144., 165., 240.] {
            let mut clock = Cadence::default();
            let step = period(hz);
            let first = clock.schedule(0., || step);
            assert_eq!(first, step);
            assert_eq!(clock.schedule(step * 0.65, || unreachable!()), first);
            let second = clock.schedule(step * 1.1, || unreachable!());
            assert!((second - 2. * step).abs() < 1e-8);
            let resumed = clock.schedule(30.001, || unreachable!());
            assert!(resumed > 30.001 && resumed <= 30.001 + step + 1e-8);
        }
        assert_eq!(period(0.), period(60.));
        assert_eq!(period(1.), period(60.));
    }
}
