mod events;
mod install;
mod listener;
mod power;
mod session;
mod tasks;
mod timers;

use std::{io, time::Duration};

use anyhow::Result;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

use crate::{
    DesktopState, Instant,
    platform::{Platform, Tasks},
};
use crate::{PowerCapabilities, Schedule, evidence::Observation};
use crate::{ResumeRequest, TimerEvidence, WakeSlot, platform::Notify};
pub use install::{is_legacy_host, is_portable_host, version_description};
pub use listener::{SessionEvent, SessionWatch, watch_session};
pub use session::{desktop_state, last_sign_in};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only valid, owned kernel handles enter this wrapper.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn check(success: i32) -> io::Result<()> {
    if success == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Windows {
    alarm: std::sync::Mutex<Option<timers::Alarm>>,
}

impl Platform for Windows {
    fn tasks(&self) -> Result<Box<dyn Tasks + '_>> {
        Ok(Box::new(tasks::Connection::open()?))
    }
    fn desktop(&self) -> DesktopState {
        desktop_state()
    }
    fn sign_in(&self) -> Option<Instant> {
        last_sign_in()
    }
    fn idle(&self) -> Option<Duration> {
        session::idle()
    }
    fn capabilities(&self) -> PowerCapabilities {
        power::probe()
    }
    fn latest_resume(&self, source: bool) -> Result<Option<Observation>> {
        events::read(source)
    }
    fn submit_wake(&self, exe: &std::path::Path, plan: &Schedule, at: Instant) -> Result<()> {
        power::wake_helper(exe, plan, at)
    }
    fn power(&self, restart: bool) -> Result<i32> {
        power::request(restart)
    }
    fn retry_locked(&self, restart: bool) -> Result<i32> {
        power::locked(restart)
    }
    fn suspend(&self, hibernate: bool) -> Result<()> {
        power::suspend(hibernate)
    }
    fn display(&self) -> Result<bool> {
        Ok(power::display())
    }
    fn listen(&self, signal: Notify) -> Result<Box<dyn Send>> {
        Ok(Box::new(listener::Listener::create(signal, true)?))
    }
    fn inspect_timer(&self, id: uuid::Uuid) -> TimerEvidence {
        timers::inspect(id).unwrap_or(TimerEvidence::Unavailable)
    }
    fn backup(&self, slot: Option<WakeSlot>, signal: Notify) -> ResumeRequest {
        timers::Alarm::replace(&mut self.alarm.lock().unwrap(), slot, signal)
            .unwrap_or(ResumeRequest::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_power_arguments_and_retry_flags_do_not_force_other_sessions() {
        assert_eq!(power::request_args(false), ["/s", "/t", "0"]);
        assert_eq!(power::request_args(true), ["/r", "/t", "0"]);
        assert_eq!(power::locked_flags(false), 0x0a);
        assert_eq!(power::locked_flags(true), 0x06);
    }

    #[test]
    fn power_capability_fields_are_distinct_from_timer_acceptance() {
        assert_eq!(power::setting(0, 0), Some(0));
        assert_eq!(power::setting(0, 1), Some(1));
        assert_eq!(power::setting(0, 2), Some(2));
        assert_eq!(power::setting(0, 3), None);
        assert_eq!(power::setting(5, 1), None);
        assert_eq!(power::rtc(true, 5, false), Some(true));
        assert_eq!(power::rtc(true, 4, false), Some(false));
        assert_eq!(power::rtc(true, 4, true), None);
        assert_eq!(power::rtc(false, 5, false), None);
        assert_eq!(timers::interpret(true, 50), ResumeRequest::Unsupported);
        assert_eq!(timers::interpret(false, 5), ResumeRequest::Failed);
        assert_eq!(timers::interpret(true, 0), ResumeRequest::Accepted);
    }

    #[test]
    fn invalid_legacy_layouts_fail_before_the_host_is_opened() {
        for invalid in [
            r"\\server\share\TentTimer.exe",
            r"C:\..\TentTimer.exe",
            r"C:\folder\..\TentTimer.exe",
            r"C:\x\Nephew.exe",
            r"%LOCALAPPDATA%\TentTimer.exe",
            r"C:\x.\TentTimer.exe",
            r"C:\temp\file:stream\TentTimer.exe",
        ] {
            assert!(
                !crate::migration::executable(invalid, "TentTimer"),
                "{invalid}"
            );
        }
    }
}
