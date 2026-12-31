//! A hidden top-level window receives clock and session broadcasts. Power
//! callbacks enqueue lightweight notifications and never read a profile, wait
//! for Task Scheduler, display UI or call SetSuspendState on the system thread.
use std::{
    cell::RefCell,
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use anyhow::{Result, ensure};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW, Power::*, RemoteDesktop::*,
        SystemServices::GUID_CONSOLE_DISPLAY_STATE, Threading::GetCurrentThreadId,
    },
    UI::WindowsAndMessaging::*,
};

use crate::platform::{Notify, Signal};

thread_local! { static WINDOW: RefCell<Option<Notify>> = const { RefCell::new(None) }; }

// Opaque callback tokens, never raw Rust references passed through Windows.
// Late callbacks after deregistration simply find no target.
static CALLBACKS: Mutex<Vec<(usize, Notify)>> = Mutex::new(Vec::new());
static SERIAL: AtomicUsize = AtomicUsize::new(1);

fn display_signal(
    id: windows_sys::core::GUID,
    len: u32,
    value: impl FnOnce() -> u32,
) -> Option<Signal> {
    let display = GUID_CONSOLE_DISPLAY_STATE;
    if len != 4
        || id.data1 != display.data1
        || id.data2 != display.data2
        || id.data3 != display.data3
        || id.data4 != display.data4
    {
        return None;
    }
    match value() {
        0 => Some(Signal::Sleeping),
        1 => Some(Signal::Awake),
        _ => None,
    }
}

unsafe extern "system" fn power_event(token: *const c_void, kind: u32, data: *const c_void) -> u32 {
    let which = match kind {
        PBT_APMSUSPEND => Signal::Sleeping,
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL => Signal::Resume,
        PBT_POWERSETTINGCHANGE if !data.is_null() => {
            // SAFETY: this is the kernel-registered display-state callback,
            // not an arbitrary window-message lParam. Validate the data size
            // before reading its variable-length unaligned DWORD.
            unsafe {
                let setting = data.cast::<POWERBROADCAST_SETTING>();
                let Some(signal) = display_signal(
                    std::ptr::addr_of!((*setting).PowerSetting).read_unaligned(),
                    std::ptr::addr_of!((*setting).DataLength).read_unaligned(),
                    || {
                        std::ptr::addr_of!((*setting).Data)
                            .cast::<u32>()
                            .read_unaligned()
                    },
                ) else {
                    return 0;
                };
                signal
            }
        }
        _ => return 0,
    };
    let notify = CALLBACKS.lock().ok().and_then(|listeners| {
        listeners
            .iter()
            .find(|(id, _)| *id == token as usize)
            .map(|(_, f)| f.clone())
    });
    if let Some(f) = notify {
        f(which);
    }
    0
}

// At sign-in the Remote Desktop Services dependencies can still be starting.
// Only a failed registration arms a timer. The normal path stays asleep.
const RETRY_SESSION: usize = 0x5454;
const RETRY_DELAYS_MS: [u32; 4] = [1_000, 4_000, 15_000, 60_000];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionRegistration {
    Active,
    Pending,
    Unavailable,
}

fn subscribe(
    delays: &mut impl Iterator<Item = u32>,
    register: impl FnOnce() -> bool,
    arm: impl FnOnce(u32) -> bool,
) -> SessionRegistration {
    if register() {
        SessionRegistration::Active
    } else if delays.next().is_some_and(arm) {
        SessionRegistration::Pending
    } else {
        SessionRegistration::Unavailable
    }
}

fn notify_window(reason: Signal) {
    WINDOW.with(|window| {
        let notify = window.borrow().clone();
        if let Some(f) = notify {
            f(reason);
        }
    });
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let reason = match msg {
        WM_TIMECHANGE => Some(Signal::Clock),
        WM_POWERBROADCAST if w as u32 == PBT_APMPOWERSTATUSCHANGE => Some(Signal::Power),
        WM_WTSSESSION_CHANGE
            if matches!(
                w as u32,
                WTS_SESSION_UNLOCK | WTS_SESSION_LOGON | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT
            ) =>
        {
            Some(Signal::Session)
        }
        WM_CLOSE => return 0,
        _ => None,
    };
    if let Some(reason) = reason {
        notify_window(reason);
    }
    // SAFETY: pass through the unmodified ordinary window message.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

pub(super) struct Listener {
    id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub fn create(notify: Notify, display: bool) -> Result<Self> {
        let (send, receive) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("TentTimer notifications".into())
            .spawn(move || {
                if let Err(error) = listen(notify, display, &send) {
                    let _ = send.send(Err(error));
                }
            })?;
        let id = receive.recv()??;
        Ok(Self {
            id,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take()
            && !thread.is_finished()
        {
            // SAFETY: this is our own message-pump thread. It releases all
            // registrations and destroys its window before returning.
            if unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) } != 0
                && thread.thread().id() != thread::current().id()
            {
                let _ = thread.join();
            }
        }
    }
}

fn listen(notify: Notify, display: bool, tx: &mpsc::SyncSender<Result<u32>>) -> Result<()> {
    let token = SERIAL.fetch_add(1, Ordering::Relaxed);
    let name: Vec<u16> = format!("TentTimer.PowerListener.{token}")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: all desktop resources live on this thread, the window is never
    // shown, and callback parameters live until both registrations are gone.
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            ..WNDCLASSW::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            name.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            let error = io::Error::last_os_error();
            UnregisterClassW(name.as_ptr(), instance);
            return Err(error.into());
        }
        WINDOW.with(|slot| *slot.borrow_mut() = Some(notify.clone()));
        CALLBACKS.lock().unwrap().push((token, notify));
        let mut callbacks = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_event),
            Context: token as *mut c_void,
        };
        let recipient = std::ptr::addr_of_mut!(callbacks).cast();
        let mut power = null_mut();
        let mut monitor = null_mut();
        let power_code =
            PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, recipient, &mut power);
        if display && power_code == 0 {
            PowerSettingRegisterNotification(
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_CALLBACK,
                recipient,
                &mut monitor,
            );
        }
        let mut delays = RETRY_DELAYS_MS.into_iter();
        let mut register = || {
            subscribe(
                &mut delays,
                || WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) != 0,
                |ms| SetTimer(hwnd, RETRY_SESSION, ms, None) != 0,
            )
        };
        let mut wts = register();
        if power_code == 0 && tx.send(Ok(GetCurrentThreadId())).is_ok() {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam == RETRY_SESSION {
                    if wts == SessionRegistration::Pending {
                        KillTimer(hwnd, RETRY_SESSION);
                        wts = register();
                        if !display && wts == SessionRegistration::Active {
                            // An unlock might have occurred before registration. Ask the
                            // reminder worker to query the desktop, never fake a resume.
                            notify_window(Signal::Session);
                        }
                    }
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if wts == SessionRegistration::Active {
            WTSUnRegisterSessionNotification(hwnd);
        } else if wts == SessionRegistration::Pending {
            KillTimer(hwnd, RETRY_SESSION);
        }
        if !monitor.is_null() {
            PowerSettingUnregisterNotification(monitor as HPOWERNOTIFY);
        }
        if !power.is_null() {
            PowerUnregisterSuspendResumeNotification(power as HPOWERNOTIFY);
        }
        CALLBACKS.lock().unwrap().retain(|(id, _)| *id != token);
        WINDOW.with(|slot| slot.borrow_mut().take());
        DestroyWindow(hwnd);
        UnregisterClassW(name.as_ptr(), instance);
        ensure!(
            power_code == 0,
            "power notifications unavailable ({power_code})"
        );
    }
    Ok(())
}

/// Session observer for opt-in UI reminders. It has no scheduling or power
/// authority and does not subscribe to display-off notifications.
#[must_use]
pub struct SessionWatch {
    _listener: Listener,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionEvent {
    Resume,
    DesktopAvailable,
}

pub fn watch_session(
    on_event: impl Fn(SessionEvent) + Send + Sync + 'static,
) -> Result<SessionWatch> {
    let signal = Arc::new(move |event| match event {
        Signal::Session => on_event(SessionEvent::DesktopAvailable),
        Signal::Resume => on_event(SessionEvent::Resume),
        _ => (),
    });
    Ok(SessionWatch {
        _listener: Listener::create(signal, false)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_registration_recovers_from_delayed_service_without_permanent_polling() {
        use SessionRegistration::*;
        let mut delays = RETRY_DELAYS_MS.into_iter();
        assert_eq!(subscribe(&mut delays, || true, |_| unreachable!()), Active);
        assert_eq!(delays.len(), RETRY_DELAYS_MS.len());
        let mut queued = vec![];
        for _ in RETRY_DELAYS_MS {
            assert_eq!(
                subscribe(
                    &mut delays,
                    || false,
                    |ms| {
                        queued.push(ms);
                        true
                    }
                ),
                Pending
            );
        }
        assert_eq!(queued, RETRY_DELAYS_MS);
        assert_eq!(
            subscribe(&mut delays, || false, |_| unreachable!()),
            Unavailable
        );
        assert_eq!(subscribe(&mut delays, || true, |_| unreachable!()), Active);
        let mut delays = RETRY_DELAYS_MS.into_iter();
        assert_eq!(subscribe(&mut delays, || false, |_| false), Unavailable);
    }

    #[test]
    fn only_console_display_state_accepts_a_four_byte_display_change() {
        let display = GUID_CONSOLE_DISPLAY_STATE;
        let mut other = display;
        other.data4[7] ^= 1;
        assert_eq!(display_signal(other, 4, || unreachable!()), None);
        assert_eq!(display_signal(display, 3, || unreachable!()), None);
        assert_eq!(display_signal(display, 4, || 0), Some(Signal::Sleeping));
        assert_eq!(display_signal(display, 4, || 1), Some(Signal::Awake));
        assert_eq!(display_signal(display, 4, || 2), None);
    }
}
