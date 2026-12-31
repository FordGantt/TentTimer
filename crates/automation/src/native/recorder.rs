//! A fresh explicit selection and visible, own-process toolbar are required
//! for each recording. Mouse-only registration lasts only for a verified
//! foreground application. The subclass never consumes the original message.
use super::{
    locator::{Probe, Query, check_surface},
    security::OpenedLaunch,
    window::{
        foreground, hwnd, identity, identity_with_handle, message_point, physical_hit, pid,
        root_of, toolbar_visible, try_window,
    },
};
use crate::{
    AutomationStep, AutomationStore, DesktopState, LaunchIdentity, PointerKind,
    RecordedPoint as Point, RecorderApplication, RecorderState,
    interaction::{
        Located, TargetWindow, allowed_path,
        control::ControlKey,
        sequence::{Gesture, Sequence},
    },
    model::{base_name, path_eq},
    storage::LiveGrant,
};
use anyhow::{Result, anyhow, bail, ensure};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ptr::{addr_of_mut, null_mut},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};
use tt_scheduler::desktop_state;
use tt_store::Settings;
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::HWND,
    System::{SystemInformation::GetTickCount, Threading::GetCurrentThreadId},
    UI::{
        Input::{
            GetRawInputData, GetRegisteredRawInputDevices, HRAWINPUT,
            KeyboardAndMouse::GetDoubleClickTime, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
            RID_HEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEMOUSE,
            RegisterRawInputDevices,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetMessageTime, GetSystemMetrics, GetWindowThreadProcessId, RI_MOUSE_LEFT_BUTTON_DOWN,
            RI_MOUSE_LEFT_BUTTON_UP, RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP,
            RI_MOUSE_WHEEL, SM_CXDRAG, SM_CYDRAG, WM_INPUT, WM_NCDESTROY,
        },
    },
};

const SUBCLASS: usize = 0x5454_4D52;
const MAX_PENDING: usize = 16;
const PULSE_LIMIT: Duration = Duration::from_millis(400);
const DEVICE_SIZE: u32 = size_of::<RAWINPUTDEVICE>() as u32;
const HEADER_SIZE: u32 = size_of::<RAWINPUTHEADER>() as u32;

thread_local! {
    // Native callbacks store no raw Rust pointer. A late message after the
    // owning toolbar drops can only observe an expired weak reference.
    static ACTIVE: RefCell<Weak<RefCell<Session>>> = const { RefCell::new(Weak::new()) };
}

#[derive(Clone, Debug)]
pub struct RecorderStatus {
    pub state: RecorderState,
    pub remaining: Duration,
    pub application_name: Option<String>,
    pub count: usize,
    pub skipped: usize,
    pub error: Option<String>,
}

pub struct Recorder {
    session: Rc<RefCell<Session>>,
}

impl Recorder {
    /// Call from a 100ms toolbar timer. Losing the foreground ends the current
    /// subscription. Covering, minimizing or hiding the indicator pauses it.
    pub fn pulse(&mut self) -> RecorderStatus {
        let mut session = self.session.borrow_mut();
        session.pulse();
        session.status()
    }

    pub fn pause(&mut self) {
        self.session.borrow_mut().pause();
    }

    pub fn resume(&mut self) {
        let mut session = self.session.borrow_mut();
        if session.state == RecorderState::Paused {
            session.state = RecorderState::Waiting;
            session.pulse();
        }
    }

    pub fn finish(self) -> Result<Vec<AutomationStep>> {
        let mut session = self.session.borrow_mut();
        session.release();
        ensure!(session.authorized(false), "Changed");
        Ok(std::mem::take(&mut session.sequence.steps))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let mut session = self.session.borrow_mut();
        session.release();
        // This call is always made by the toolbar's owning thread (Rc is !Send).
        if session.attached {
            unsafe {
                RemoveWindowSubclass(hwnd(session.toolbar), Some(toolbar_proc), SUBCLASS);
            }
            session.attached = false;
        }
        ACTIVE.with(|current| *current.borrow_mut() = Weak::new());
    }
}

unsafe extern "system" fn toolbar_proc(
    handle: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    if matches!(message, WM_INPUT | WM_NCDESTROY) {
        let _ = ACTIVE.try_with(|cell| {
            let Some(recording) = cell.try_borrow().ok().and_then(|weak| weak.upgrade()) else {
                return;
            };
            let Ok(mut session) = recording.try_borrow_mut() else {
                return;
            };
            if session.toolbar != handle as isize || !session.attached {
                return;
            }
            if message == WM_INPUT {
                session.mouse(lparam as HRAWINPUT);
            } else {
                session.release();
                session.attached = false;
                session.state = RecorderState::Complete;
                // The original HWND is still valid during WM_NCDESTROY.
                unsafe {
                    RemoveWindowSubclass(handle, Some(toolbar_proc), SUBCLASS);
                }
            }
        });
    }
    // In particular DefWindowProc must receive WM_INPUT for cleanup.
    unsafe { DefSubclassProc(handle, message, wparam, lparam) }
}

impl AutomationStore {
    /// Start only after the user has seen the selection and explicitly pressed
    /// Start. A supplied launch must be the exact executable approved in the picker.
    pub fn start_recording(
        &self,
        revision: Uuid,
        toolbar_hwnd: isize,
        selected: Vec<RecorderApplication>,
        minutes: u32,
        launch: Option<LaunchIdentity>,
        available_steps: usize,
    ) -> Result<Recorder> {
        ensure!(
            !crate::isolated_profile() && !revision.is_nil(),
            "Interaction.Unavailable"
        );
        ensure!(matches!(minutes, 1 | 2 | 5), "Interaction.Invalid");
        ensure!(
            (2 + usize::from(launch.is_some())..=crate::STEP_LIMIT).contains(&available_steps),
            "BadCount"
        );
        ensure!(
            ACTIVE.with(|slot| slot.borrow().upgrade().is_none()),
            "Interaction.Busy"
        );
        ensure!(
            desktop_state() == DesktopState::Ready && toolbar_visible(toolbar_hwnd),
            "Interaction.Unavailable"
        );
        let owner_thread = unsafe { GetWindowThreadProcessId(hwnd(toolbar_hwnd), null_mut()) };
        ensure!(
            owner_thread == unsafe { GetCurrentThreadId() },
            "Interaction.Unavailable"
        );
        let selected = selected
            .into_iter()
            .filter(|app| identity(app.process_id).is_some_and(|current| app.same(&current)))
            .map(|app| (app.process_id, app))
            .collect();
        let sequence = unsafe {
            Sequence::new(
                GetDoubleClickTime() as i32,
                GetSystemMetrics(SM_CXDRAG),
                GetSystemMetrics(SM_CYDRAG),
            )
        }
        .with_step_limit(available_steps);
        let grant = self.grant(revision, |config| {
            config.options.wake_enabled
                && config.options.record_enabled
                && (launch.is_none() || config.options.allow_launch)
        })?;
        let mut session = Session {
            store: self.clone(),
            grant,
            toolbar: toolbar_hwnd,
            selected,
            sequence,
            start: Instant::now(),
            limit: Duration::from_secs(u64::from(minutes) * 60),
            elapsed_ms: 0,
            active: None,
            surface: None,
            retry_at: Instant::now(),
            state: RecorderState::Waiting,
            error: None,
            skipped: 0,
            press: None,
            pending: VecDeque::new(),
            attached: false,
            subscribed: false,
            last_pulse: Instant::now(),
        };
        ensure!(session.authorized(launch.is_some()), "Changed");
        if let Some(approval) = launch {
            ensure!(
                allowed_path(&approval.canonical_path),
                "Interaction.Invalid"
            );
            let approved = OpenedLaunch::open(&approval.canonical_path, Some(&approval))?;
            ensure!(
                session.authorized(true)
                    && desktop_state() == DesktopState::Ready
                    && toolbar_visible(toolbar_hwnd),
                "Changed"
            );
            let (id, _process) = approved.start("", false)?;
            let app = identity(id)
                .filter(|app| path_eq(&app.path, &approval.canonical_path))
                .ok_or_else(|| anyhow!("Interaction.LaunchError"))?;
            session.sequence.launch(&app, approval);
            session.selected.insert(id, app);
        }
        ensure!(!session.selected.is_empty(), "Interaction.Select");
        let recorder = Recorder {
            session: Rc::new(RefCell::new(session)),
        };
        ACTIVE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&recorder.session));
        // Only the caller's verified UI-thread toolbar is subclassed.
        if unsafe { SetWindowSubclass(hwnd(toolbar_hwnd), Some(toolbar_proc), SUBCLASS, 0) } == 0 {
            bail!("Interaction.Unavailable");
        }
        recorder.session.borrow_mut().attached = true;
        Ok(recorder)
    }
}

struct Active {
    front: isize,
    app: RecorderApplication,
    // Retain the verified process object for the entire subscription. Even
    // between pulses the PID cannot be recycled into another application.
    _owner: std::os::windows::io::OwnedHandle,
    start_tick: u32,
}

/// WM_INPUT may have waited behind UI work. Measure the gesture from queue
/// time, excluding packets from a previous subscription. Both clocks are
/// 32-bit system ticks, whereas a subscription lasts at most five minutes.
fn packet_elapsed(start_tick: u32, posted: u32, now: u32) -> Option<u32> {
    let age = now.wrapping_sub(posted);
    (age <= now.wrapping_sub(start_tick) && age <= PULSE_LIMIT.as_millis() as u32)
        .then_some(posted.wrapping_sub(start_tick))
}

struct Session {
    store: AutomationStore,
    grant: LiveGrant,
    toolbar: isize,
    selected: HashMap<u32, RecorderApplication>,
    sequence: Sequence,
    start: Instant,
    limit: Duration,
    elapsed_ms: u32,
    active: Option<Active>,
    surface: Option<(TargetWindow, Probe<()>)>,
    retry_at: Instant,
    state: RecorderState,
    error: Option<String>,
    skipped: usize,
    press: Option<Press>,
    pending: VecDeque<Pending>,
    attached: bool,
    subscribed: bool,
    last_pulse: Instant,
}

impl Session {
    fn status(&self) -> RecorderStatus {
        RecorderStatus {
            state: self.state,
            remaining: self.limit.saturating_sub(self.start.elapsed()),
            application_name: self
                .active
                .as_ref()
                .map(|a| base_name(&a.app.path).to_owned()),
            count: self.sequence.count(),
            skipped: self.skipped,
            error: self.error.clone(),
        }
    }

    fn authorized(&self, launch: bool) -> bool {
        !crate::isolated_profile()
            && (!launch || Settings::load(&self.store.dir).is_ok_and(|s| !s.dry_run))
            && self.store.verify(&self.grant)
    }

    fn fail(&mut self, code: &str) {
        self.state = RecorderState::Failed;
        self.error = Some(code.to_owned());
    }

    fn pause(&mut self) {
        if matches!(
            self.state,
            RecorderState::Waiting | RecorderState::Recording
        ) {
            self.release();
            if self.state != RecorderState::Failed {
                self.state = RecorderState::Paused;
            }
        }
    }

    fn pulse(&mut self) {
        if matches!(self.state, RecorderState::Failed | RecorderState::Complete) {
            return;
        }
        self.drain();
        if self.start.elapsed() >= self.limit || self.sequence.full() {
            self.release();
            if self.state != RecorderState::Failed {
                self.state = RecorderState::Complete;
            }
            return;
        }
        if self.state == RecorderState::Paused {
            return;
        }
        if !self.authorized(false) {
            self.release();
            self.sequence.discard();
            self.fail("Changed");
            return;
        }
        self.last_pulse = Instant::now();
        if !toolbar_visible(self.toolbar) || desktop_state() != DesktopState::Ready {
            self.pause();
            return;
        }
        let front = foreground();
        let Some(app) = self
            .selected
            .get(&pid(front))
            .cloned()
            .filter(|app| identity(app.process_id).is_some_and(|current| app.same(&current)))
        else {
            self.release();
            return;
        };
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.front == front && a.app.same(&app))
        {
            return;
        }
        if self.active.is_some() {
            self.release();
        }
        if self.state == RecorderState::Failed || Instant::now() < self.retry_at {
            return;
        }
        let Some(window) = try_window(&app, front, front) else {
            self.release();
            return;
        };
        if !self.surface.as_ref().is_some_and(|(old, _)| *old == window) {
            self.surface = check_surface(window.clone())
                .ok()
                .map(|check| (window, check));
            return;
        }
        let Some(result) = self.surface.as_ref().and_then(|(_, probe)| probe.poll()) else {
            return;
        };
        self.surface = None;
        if result.is_err() || !window.current() {
            self.retry_at = Instant::now() + Duration::from_millis(500);
            return;
        }
        let Some((_, owner)) =
            identity_with_handle(app.process_id).filter(|(current, _)| app.same(current))
        else {
            self.release();
            return;
        };
        if foreground() != front || !toolbar_visible(self.toolbar) {
            self.release();
            return;
        }
        if !register(self.toolbar, true) {
            self.fail("Interaction.Registration");
            return;
        }
        self.subscribed = true;
        self.sequence.focus(&app, front, self.elapsed_ms as i32);
        self.active = Some(Active {
            front,
            app,
            _owner: owner,
            start_tick: unsafe { GetTickCount() },
        });
        self.state = RecorderState::Recording;
    }

    fn release(&mut self) {
        self.surface = None;
        if self.subscribed {
            if register(self.toolbar, false) {
                self.subscribed = false;
            } else {
                self.fail("Interaction.Registration");
            }
        }
        if let Some(active) = self.active.take() {
            let span = unsafe { GetTickCount() }.wrapping_sub(active.start_tick);
            self.elapsed_ms = self.elapsed_ms.saturating_add(span).min(300_000);
        }
        self.drain();
        self.skipped += self.pending.len() + usize::from(self.press.is_some());
        self.pending.clear();
        self.press = None;
        self.sequence.end_focus();
        if self.state == RecorderState::Recording {
            self.state = RecorderState::Waiting;
        }
    }

    fn mouse(&mut self, input: HRAWINPUT) {
        if self.state != RecorderState::Recording || !self.subscribed {
            return;
        }
        let Some(active) = &self.active else {
            return;
        };
        let (posted, now) = unsafe { (GetMessageTime() as u32, GetTickCount()) };
        // Verify selection, visibility and freshness before querying a packet.
        if active.front != foreground()
            || pid(active.front) != active.app.process_id
            || self.start.elapsed() >= self.limit
            || self.last_pulse.elapsed() > PULSE_LIMIT
            || self.sequence.full()
            || !toolbar_visible(self.toolbar)
        {
            self.release();
            return;
        }
        let Some(since_focus) = packet_elapsed(active.start_tick, posted, now) else {
            self.press = None;
            return;
        };
        let at = self.elapsed_ms.saturating_add(since_focus).min(300_000) as i32;
        let Some(point) = message_point(self.toolbar) else {
            self.press = None;
            return;
        };
        let hit = physical_hit(point);
        if pid(hit) != active.app.process_id {
            self.press = None;
            return;
        }
        let Some((buttons, delta)) = buttons(input) else {
            return;
        };
        let Some(window) = try_window(&active.app, active.front, root_of(hit))
            .filter(|window| window.current() && window.owns(point) == Some(hit))
        else {
            self.skipped += usize::from(self.press.take().is_some());
            if desktop_state() != DesktopState::Ready {
                self.pause();
            }
            return;
        };
        self.drain();
        if self.pending.len() >= MAX_PENDING || self.sequence.full() {
            self.skipped += 1;
            self.press = None;
            return;
        }
        if buttons & RI_MOUSE_WHEEL != 0 && delta != 0 {
            let down = Press::new(&window, point, hit, at, PointerKind::Wheel);
            self.pending.push_back(Pending {
                down,
                point,
                at,
                wheel: delta,
                drop: None,
            });
        }
        if buttons & (RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN) != 0 {
            self.skipped += usize::from(self.press.is_some());
            let kind = if buttons & RI_MOUSE_LEFT_BUTTON_DOWN != 0 {
                PointerKind::LeftClick
            } else {
                PointerKind::RightClick
            };
            self.press = Some(Press::new(&window, point, hit, at, kind));
        }
        if buttons & (RI_MOUSE_LEFT_BUTTON_UP | RI_MOUSE_RIGHT_BUTTON_UP) != 0 {
            let Some(down) = self.press.take() else {
                return;
            };
            if down.window != window
                || (buttons & RI_MOUSE_LEFT_BUTTON_UP != 0) != (down.kind == PointerKind::LeftClick)
                || self.pending.len() >= MAX_PENDING
            {
                self.skipped += 1;
                return;
            }
            let drop = self
                .sequence
                .is_drag(down.point, point)
                .then(|| Inspection::new(&window, point, hit, false));
            self.pending.push_back(Pending {
                down,
                point,
                at,
                wheel: 0,
                drop,
            });
        }
    }

    fn drain(&mut self) {
        while let Some(next) = self.pending.front_mut() {
            if !next.down.inspection.ready()
                || next.drop.as_mut().is_some_and(|probe| !probe.ready())
            {
                break;
            }
            let Some(item) = self.pending.pop_front() else {
                break;
            };
            let Some(control) = item.down.inspection.key else {
                self.skipped += 1;
                continue;
            };
            let destination = if let Some(end) = item.drop {
                let Some(key) = end.key else {
                    self.skipped += 1;
                    continue;
                };
                Some(key)
            } else {
                None
            };
            if !self.sequence.record(
                &item.down.window,
                Gesture {
                    control,
                    destination,
                    start: item.down.point,
                    end: item.point,
                    down: item.down.at,
                    up: item.at,
                    kind: item.down.kind,
                    wheel: item.wheel,
                },
            ) {
                self.skipped += 1;
            }
        }
    }
}

#[test]
fn recording_ignores_stale_packets_even_when_system_ticks_wrap() {
    assert_eq!(packet_elapsed(900, 950, 990), Some(50));
    assert_eq!(packet_elapsed(900, 899, 990), None);
    assert_eq!(packet_elapsed(900, 950, 1351), None);
    assert_eq!(packet_elapsed(900, 991, 990), None);
    assert_eq!(packet_elapsed(u32::MAX - 15, u32::MAX - 2, 12), Some(13));
    assert_eq!(packet_elapsed(7, u32::MAX, 20), None);
}

struct Press {
    window: TargetWindow,
    point: Point,
    at: i32,
    kind: PointerKind,
    inspection: Inspection,
}

impl Press {
    fn new(window: &TargetWindow, point: Point, hit: isize, at: i32, kind: PointerKind) -> Self {
        Self {
            window: window.clone(),
            point,
            at,
            kind,
            inspection: Inspection::new(window, point, hit, kind == PointerKind::Wheel),
        }
    }
}

struct Pending {
    down: Press,
    point: Point,
    at: i32,
    wheel: i32,
    drop: Option<Inspection>,
}

struct Inspection {
    hit: isize,
    probe: Option<Probe<Located>>,
    key: Option<ControlKey>,
}

impl Inspection {
    fn new(window: &TargetWindow, point: Point, hit: isize, wheel: bool) -> Self {
        let query = Query {
            window: window.clone(),
            point,
            expected: None,
            wheel,
            relocate: false,
            allow_invoke: false,
        };
        Self {
            hit,
            probe: query.start().ok(),
            key: None,
        }
    }

    fn ready(&mut self) -> bool {
        let Some(probe) = &self.probe else {
            return true;
        };
        let Some(result) = probe.poll_captured() else {
            return false;
        };
        self.key = result
            .ok()
            .filter(|found| found.child == self.hit)
            .map(|found| found.key);
        self.probe = None;
        true
    }
}

/// The mouse is registered only for our visible toolbar and only while the
/// selected application owns the foreground. Never take a different component's
/// registration, and never remove one that was replaced by another owner.
fn register(toolbar: isize, enable: bool) -> bool {
    let mut count = 0;
    unsafe {
        if GetRegisteredRawInputDevices(null_mut(), &mut count, DEVICE_SIZE) == u32::MAX
            || count > 128
        {
            return false;
        }
        if count > 0 {
            let mut entries = vec![RAWINPUTDEVICE::default(); count as usize];
            let n = GetRegisteredRawInputDevices(entries.as_mut_ptr(), &mut count, DEVICE_SIZE);
            if n as usize > entries.len() {
                return false;
            }
            let owner = entries[..n as usize]
                .iter()
                .find(|d| d.usUsagePage == 1 && d.usUsage == 2);
            if enable && owner.is_some() {
                return false;
            }
            if !enable && owner.is_none_or(|d| d.hwndTarget != hwnd(toolbar)) {
                return true;
            }
        } else if !enable {
            return true;
        }
        let device = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2, // Generic Desktop / Mouse
            dwFlags: if enable {
                RIDEV_INPUTSINK
            } else {
                RIDEV_REMOVE
            },
            hwndTarget: if enable { hwnd(toolbar) } else { null_mut() },
        };
        RegisterRawInputDevices(&device, 1, DEVICE_SIZE) != 0
    }
}

fn buttons(input: HRAWINPUT) -> Option<(u32, i32)> {
    let mut header = RAWINPUTHEADER::default();
    let mut size = HEADER_SIZE;
    // Inspect only a mouse packet. Motion deltas are never retained.
    unsafe {
        if GetRawInputData(
            input,
            RID_HEADER,
            addr_of_mut!(header).cast(),
            &mut size,
            HEADER_SIZE,
        ) != HEADER_SIZE
            || header.dwType != RIM_TYPEMOUSE
        {
            return None;
        }
        let mut data = RAWINPUT::default();
        size = size_of::<RAWINPUT>() as u32;
        if GetRawInputData(
            input,
            RID_INPUT,
            addr_of_mut!(data).cast(),
            &mut size,
            HEADER_SIZE,
        ) != size_of::<RAWINPUT>() as u32
            || data.header.dwType != RIM_TYPEMOUSE
        {
            return None;
        }
        let info = data.data.mouse.Anonymous.Anonymous;
        let flags = u32::from(info.usButtonFlags) & 0x040F;
        (flags != 0).then_some((flags, i32::from(info.usButtonData as i16)))
    }
}
