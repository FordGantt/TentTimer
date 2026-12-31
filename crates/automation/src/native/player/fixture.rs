//! Opt-in native boundary check. The hidden child consumes only its own
//! messages. No desktop activation, physical hit testing, or input subscription.
use super::*;
use crate::{
    RecorderApplication,
    interaction::{
        control::{ControlKey, sensitive, stable_id},
        sequence::{Gesture, Sequence},
    },
    native::{wide, window::client_bounds},
};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    thread,
    time::Instant,
};
use windows::Win32::{
    Foundation::HWND as AutomationHwnd,
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::{CUIAutomation, IUIAutomation},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

thread_local! {
    static RECEIVED: RefCell<Vec<(u32, usize, isize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn collect(
    button: HWND,
    message: u32,
    flags: usize,
    point: isize,
    _: usize,
    _: usize,
) -> isize {
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK
        | WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_CANCELMODE => {
            let _ = RECEIVED.try_with(|log| {
                if let Ok(mut log) = log.try_borrow_mut() {
                    log.push((message, flags, point));
                }
            });
            0 // Do not let the button request focus, capture or activation.
        }
        _ => unsafe { DefSubclassProc(button, message, flags, point) },
    }
}

fn assert_private(thread_id: u32, name: &str) {
    // UOI_IO is true only for a desktop receiving physical input.
    let mut active = 1_i32;
    let mut actual = [0_u16; 128];
    unsafe {
        let desktop = GetThreadDesktop(thread_id);
        assert!(!desktop.is_null());
        assert_ne!(
            GetUserObjectInformationW(
                desktop,
                UOI_IO,
                (&raw mut active).cast(),
                size_of_val(&active) as u32,
                null_mut()
            ),
            0
        );
        assert_eq!(active, 0);
        assert_ne!(
            GetUserObjectInformationW(
                desktop,
                UOI_NAME,
                actual.as_mut_ptr().cast(),
                size_of_val(&actual) as u32,
                null_mut()
            ),
            0
        );
    }
    assert!(actual.starts_with(&wide(name)));
}

fn attach(handle: usize, name: &str) {
    unsafe {
        assert_ne!(SetThreadDesktop(handle as HDESK), 0);
        assert_private(GetCurrentThreadId(), name);
        assert!(
            !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null()
        );
    }
}

// Production WindowRecipient requires the real user's visible, foreground,
// authorized application. A test-only recipient instead insists on the exact
// pair of invisible handles created here on the inactive desktop.
struct Sink {
    desktop: String,
    owner: u32,
    parent: isize,
    button: isize,
    cancel: bool,
}

impl Sink {
    fn check(&self) {
        unsafe {
            assert_private(GetCurrentThreadId(), &self.desktop);
            assert_private(self.owner, &self.desktop);
            for id in [self.parent, self.button] {
                assert_eq!(GetWindowThreadProcessId(hwnd(id), null_mut()), self.owner);
                assert_eq!(pid(id), std::process::id());
                assert_eq!(IsWindowVisible(hwnd(id)), 0);
            }
            assert_eq!(GetParent(hwnd(self.button)), hwnd(self.parent));
        }
    }

    fn button_key(&self, uia: &IUIAutomation) -> ControlKey {
        self.check();
        unsafe {
            let button = uia
                .ElementFromHandle(AutomationHwnd(hwnd(self.button)))
                .unwrap();
            assert_eq!(
                button.CurrentProcessId().unwrap() as u32,
                std::process::id()
            );
            assert_eq!(
                button.CurrentNativeWindowHandle().unwrap().0,
                hwnd(self.button)
            );
            let kind = button.CurrentControlType().unwrap().0;
            let id = button.CurrentAutomationId().unwrap().to_string();
            let class = button.CurrentClassName().unwrap().to_string();
            assert_eq!(kind, 50000);
            assert!(!sensitive(
                kind,
                button.CurrentIsPassword().unwrap().as_bool(),
                &id,
                &class
            ));
            let area = button.CurrentBoundingRectangle().unwrap();
            let bounds = client_bounds(self.button).unwrap();
            assert_eq!(
                (area.left, area.top, area.right, area.bottom),
                (bounds.left, bounds.top, bounds.right, bounds.bottom)
            );
            ControlKey {
                kind,
                id: stable_id(&id).to_owned(),
            }
        }
    }

    fn record(&self, key: &ControlKey) -> Sequence {
        use PointerKind::*;
        let target = TargetWindow {
            app: RecorderApplication {
                path: r"C:\Fixture\OnlyThisTest.exe".into(),
                process_id: std::process::id(),
                creation: 1,
            },
            foreground: self.parent,
            root: self.parent,
            class: "Static".into(),
            bounds: client_bounds(self.parent).unwrap(),
        };
        let mut seq = Sequence::new(500, 4, 4);
        seq.focus(&target.app, target.foreground, 0);
        let start = Point { x: 80, y: 15 };
        for (kind, at, drag) in [
            (LeftClick, 100, false),
            (RightClick, 500, false),
            (LeftClick, 1000, false),
            (LeftClick, 1090, false),
            (LeftClick, 1500, true),
            (Wheel, 2000, false),
        ] {
            assert!(seq.record(
                &target,
                Gesture {
                    control: key.clone(),
                    destination: drag.then(|| key.clone()),
                    start,
                    end: if drag {
                        Point { x: 96, ..start }
                    } else {
                        start
                    },
                    down: at,
                    up: at + if drag { 96 } else { 0 },
                    kind,
                    wheel: if kind == Wheel { 120 } else { 0 },
                }
            ));
        }
        seq
    }

    fn verify(mut self, uia: &IUIAutomation) {
        use PointerKind::*;
        let key = self.button_key(uia);
        let seq = self.record(&key);
        let delays = seq
            .steps
            .iter()
            .filter(|step| step.kind == crate::StepKind::Delay)
            .map(|s| s.delay_ms)
            .collect::<Vec<_>>();
        assert_eq!(delays, [100, 400, 500, 410, 404]);
        let moves: Vec<_> = seq
            .steps
            .iter()
            .filter_map(|s| s.pointer.as_ref())
            .collect();
        assert_eq!(
            moves.iter().map(|action| action.kind).collect::<Vec<_>>(),
            [LeftClick, RightClick, DoubleClick, Drag, Wheel]
        );
        self.check();
        let start = client_bounds(self.parent)
            .unwrap()
            .point(moves[0].x, moves[0].y);
        unsafe {
            assert_ne!(
                SetWindowPos(
                    hwnd(self.parent),
                    null_mut(),
                    338,
                    194,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER
                ),
                0
            );
        }
        let bounds = client_bounds(self.parent).unwrap();
        assert!(!bounds.contains(start));
        assert_eq!(self.button_key(uia), key);
        let replay = |sink: &mut Self, action: &PointerAction| {
            let from = bounds.point(action.x, action.y);
            let to = bounds.point(action.end_x, action.end_y);
            assert_eq!(action.start_key(), key);
            dispatch(action, from, to, sink)
        };
        for action in &moves {
            replay(&mut self, action).unwrap();
        }
        // Interrupt a second drag immediately after the initial press.
        self.cancel = true;
        assert_eq!(replay(&mut self, moves[3]), Err(Fault::new("UserStop")));
    }
}

impl Recipient for Sink {
    fn pause(&mut self, duration: Duration) -> StepResult<()> {
        if self.cancel {
            return Err(Fault::new("UserStop"));
        }
        thread::sleep(duration);
        Ok(())
    }
    fn recheck(&mut self, point: Point) -> StepResult<()> {
        self.check();
        assert!(client_bounds(self.button).unwrap().contains(point));
        Ok(())
    }
    fn send(&mut self, msg: Message) -> StepResult<()> {
        self.recheck(msg.point)?;
        let point = receiver_point(self.button, msg.point, msg.code == WM_MOUSEWHEEL).unwrap();
        assert!(send_to_child(
            self.button,
            msg.code,
            msg.flags,
            pack(point)?
        ));
        Ok(())
    }
    fn abort(&mut self) {
        self.check();
        assert!(send_to_child(self.button, WM_CANCELMODE, 0, 0));
    }
}

fn receiver(desktop: String, handle: usize) {
    attach(handle, &desktop);
    unsafe {
        let frame = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            180,
            90,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!frame.is_null());
        let child = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            null(),
            WS_CHILD,
            0,
            0,
            160,
            30,
            frame,
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!child.is_null());
        assert_ne!(SetWindowSubclass(child, Some(collect), 1, 0), 0);
        let target = Sink {
            desktop,
            owner: GetCurrentThreadId(),
            parent: frame as isize,
            button: child as isize,
            cancel: false,
        };
        let worker = thread::spawn(move || {
            attach(handle, &target.desktop);
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            target.verify(&automation);
            drop(automation);
            CoUninitialize();
        });
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut msg = MSG::default();
        while !worker.is_finished() {
            assert!(Instant::now() < deadline);
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert_ne!(RemoveWindowSubclass(child, Some(collect), 1), 0);
        assert_ne!(DestroyWindow(frame), 0);
        worker.join().unwrap();
    }
    assert_messages();
}

fn assert_messages() {
    let messages = RECEIVED.take();
    let p = |x: isize, y: isize| x | (y << 16);
    let press = (WM_LBUTTONDOWN, 1, p(80, 15));
    let release = (WM_LBUTTONUP, 0, p(80, 15));
    assert_eq!(
        messages,
        [
            press,
            release,
            (WM_RBUTTONDOWN, 2, p(80, 15)),
            (WM_RBUTTONUP, 0, p(80, 15)),
            press,
            release,
            (WM_LBUTTONDBLCLK, 1, p(80, 15)),
            release,
            press,
            (WM_MOUSEMOVE, 1, p(84, 15)),
            (WM_MOUSEMOVE, 1, p(88, 15)),
            (WM_MOUSEMOVE, 1, p(92, 15)),
            (WM_MOUSEMOVE, 1, p(96, 15)),
            (WM_LBUTTONUP, 0, p(96, 15)),
            (WM_MOUSEWHEEL, 120 << 16, p(418, 209)),
            press,
            (WM_CANCELMODE, 0, 0)
        ]
    );
    eprintln!(
        "Inactive desktop: UIA Button matched before/after move. 6 gestures -> 5 steps, 15 targeted messages + 2 on cancellation, all matched."
    );
}

#[test]
fn private_gestures() {
    let name = format!("TentTimer-fixture-{}", uuid::Uuid::new_v4().simple());
    let title = wide(&name);
    // Keep all desktop bindings on short-lived test threads.
    let desktop = thread::spawn(move || unsafe {
        CreateDesktopW(
            title.as_ptr(),
            null(),
            null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            null(),
        ) as usize
    })
    .join()
    .unwrap();
    assert_ne!(desktop, 0);
    let result = thread::spawn(move || receiver(name, desktop)).join();
    assert_ne!(unsafe { CloseDesktop(desktop as HDESK) }, 0);
    result.unwrap();
}
