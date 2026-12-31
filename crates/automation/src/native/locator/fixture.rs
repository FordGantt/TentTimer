//! Optional end-to-end check for the native launch boundary and UIA metadata.
//! No foreground changes, enumeration, mouse registration or input dispatch.
//! Only the three hidden HWNDs created by this test child are queried.
use super::*;
use crate::{
    fixtures::Fixture,
    native::{
        security::OpenedLaunch,
        wide,
        window::{client_bounds, receiver_point},
    },
};
use std::{
    fs,
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{GetExitCodeProcess, WaitForSingleObject},
    UI::{
        HiDpi::{
            DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            DPI_AWARENESS_CONTEXT_UNAWARE, SetThreadDpiAwarenessContext,
        },
        WindowsAndMessaging::*,
    },
};

const CHILD: &str = "TTAutomationProbe.exe";
const TEST: &str = "--exact native::locator::fixture::only_own_test_window --test-threads=1";

#[test]
fn only_own_test_window() {
    let this = std::env::current_exe().unwrap();
    if this.file_name().unwrap() == CHILD {
        inert_child(this.parent().unwrap());
        return;
    }
    for unaware in [false, true] {
        check_window(&this, unaware);
    }
}

fn check_window(this: &Path, unaware: bool) {
    let root = Fixture::private_temp();
    if unaware {
        fs::write(root.0.join("unaware"), b"").unwrap();
    }
    let file = root.0.join(CHILD);
    fs::copy(this, &file).unwrap();
    let path = file.to_str().unwrap();
    let approved = crate::authorize_launch(path).unwrap();
    let opened = OpenedLaunch::open(path, Some(&approved)).unwrap();
    let (id, process) = opened.start(TEST, true).unwrap();
    let mut child = Child {
        process,
        dir: root.0.clone(),
        ended: false,
    };
    let [parent, button, edit] = child.ready();
    let app = identity(id).expect("the child must be ordinary, same-user, and eligible");
    assert_eq!(app.path, path);
    assert!(app.same(&identity(id).unwrap()));
    assert!(app.creation > 0);
    assert!(!super::super::window::visible_main(parent));
    {
        let _dpi = TestDpi::enter(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _apartment = Apartment::init().unwrap();
        let automation = automation().unwrap();
        let guard = ProbeGuard {
            cancelled: StopToken::default(),
            deadline: Instant::now() + TIMEOUT,
        };
        for handle in [parent, button, edit] {
            assert_eq!(pid(handle), id);
            assert!(!child.exited());
            let node = unsafe { automation.ElementFromHandle(HWND(hwnd(handle))).unwrap() };
            assert_eq!(unsafe { node.CurrentProcessId().unwrap() } as u32, id);
            if handle == parent {
                assert!(!restricted(&node).unwrap());
                let controls = inspect(&automation, &node, &guard).unwrap();
                assert!(controls.keys.len() <= 2);
            } else {
                let kind = unsafe { node.CurrentControlType().unwrap() }.0;
                let class = string(unsafe { node.CurrentClassName().unwrap() }).unwrap();
                if handle == button {
                    assert_eq!(kind, 50000);
                    assert!(supported(kind, false));
                    assert!(!sensitive(kind, false, "", &class));
                } else {
                    assert_eq!(kind, 50004);
                    assert!(sensitive(kind, false, "", &class));
                }
            }
            assert_eq!(pid(handle), id);
        }
        verify_moved_geometry(&automation, &child, parent, button);
    }
    child.finish();
    assert!(child.exited());
    let mut code = u32::MAX;
    assert_ne!(
        unsafe { GetExitCodeProcess(child.process.as_raw_handle(), &mut code) },
        0
    );
    assert_eq!(code, 0);
    drop(child);
    drop(opened);
    fs::remove_file(&file).unwrap();
}

/// Never call ElementFromPoint or send input. All the queried controls are
/// hidden, and belong to this copy of the test process.
fn verify_moved_geometry(uia: &IUIAutomation, child: &Child, parent: isize, button: isize) {
    let control = unsafe { uia.ElementFromHandle(HWND(hwnd(button))).unwrap() };
    let view = client_bounds(parent).unwrap();
    let original = unsafe { control.CurrentBoundingRectangle().unwrap() };
    eprintln!("Hidden button {:?}, bounds {:?}", original, view);
    let recorded = inside_control(Point { x: -1, y: -1 }, original).unwrap();
    let (x, y) = (view.x(recorded), view.y(recorded));
    let offset = receiver_point(button, recorded, false).unwrap();
    // A virtualized edge may round to the adjacent physical pixel.
    let near = |a: Point, b: Point| a.x.abs_diff(b.x) <= 1 && a.y.abs_diff(b.y) <= 1;
    assert!(near(offset, Point { x: 80, y: 15 }));
    fs::write(child.dir.join("move"), b"").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !child.dir.join("moved").exists() {
        assert!(!child.exited() && Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(unsafe { IsWindowVisible(hwnd(parent)) }, 0);
    let moved = client_bounds(parent).unwrap();
    assert_ne!(view, moved);
    let relative = moved.point(x, y);
    let area = unsafe { control.CurrentBoundingRectangle().unwrap() };
    assert_ne!(original, area);
    assert!(!moved.contains(recorded));
    assert!(near(inside_control(recorded, area).unwrap(), relative));
    assert_eq!(inside_control(relative, area).unwrap(), relative);
    assert!(near(
        receiver_point(button, relative, false).unwrap(),
        offset
    ));
    let wheel = receiver_point(button, relative, true).unwrap();
    eprintln!(
        "Moved hidden button {:?}, expected {:?}, wheel {:?}",
        area, relative, wheel
    );
    assert!(near(
        wheel,
        Point {
            x: 338 + 80,
            y: 194 + 15
        }
    ));
}

struct Child {
    process: OwnedHandle,
    dir: PathBuf,
    ended: bool,
}
impl Child {
    fn exited(&self) -> bool {
        let result = unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) };
        assert!(matches!(result, WAIT_OBJECT_0 | WAIT_TIMEOUT));
        result == WAIT_OBJECT_0
    }
    fn ready(&self) -> [isize; 3] {
        let ready = self.dir.join("ready");
        let deadline = Instant::now() + Duration::from_secs(8);
        while !ready.exists() {
            assert!(!self.exited(), "fixture child quit early");
            assert!(Instant::now() < deadline, "fixture not ready");
            thread::sleep(Duration::from_millis(10));
        }
        fs::read_to_string(ready)
            .unwrap()
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }
    fn finish(&mut self) {
        if self.ended {
            return;
        }
        let _ = fs::write(self.dir.join("finish"), b"done");
        self.ended =
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), 16000) } == WAIT_OBJECT_0;
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        self.finish();
    }
}

// cargo test does not embed TentTimer.exe's PerMonitorV2 manifest. Match
// the application on the client and query both new and legacy providers.
struct TestDpi(DPI_AWARENESS_CONTEXT);
impl TestDpi {
    fn enter(context: DPI_AWARENESS_CONTEXT) -> Self {
        let previous = unsafe { SetThreadDpiAwarenessContext(context) };
        assert!(!previous.is_null());
        Self(previous)
    }
}
impl Drop for TestDpi {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

fn inert_child(dir: &Path) {
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("TT-Rust-Automation-")
    );
    // All windows remain hidden throughout the test. Never set a text value.
    unsafe {
        let _dpi = TestDpi::enter(if dir.join("unaware").exists() {
            DPI_AWARENESS_CONTEXT_UNAWARE
        } else {
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
        });
        let parent = CreateWindowExW(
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
        assert!(!parent.is_null());
        let button = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            null(),
            WS_CHILD,
            0,
            0,
            160,
            30,
            parent,
            null_mut(),
            null_mut(),
            null(),
        );
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_CHILD,
            0,
            40,
            160,
            30,
            parent,
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!button.is_null() && !edit.is_null());
        let handles = format!("{} {} {}", parent as isize, button as isize, edit as isize);
        fs::write(dir.join("creating"), handles).unwrap();
        fs::rename(dir.join("creating"), dir.join("ready")).unwrap();
        let mut message = MSG::default();
        let finish = dir.join("finish");
        let relocate = dir.join("move");
        let mut moved = false;
        let deadline = Instant::now() + Duration::from_secs(14);
        while Instant::now() < deadline && !finish.exists() {
            if !moved && relocate.exists() {
                assert_ne!(
                    SetWindowPos(
                        parent,
                        null_mut(),
                        338,
                        194,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE
                    ),
                    0
                );
                fs::write(dir.join("moved"), b"").unwrap();
                moved = true;
            }
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
            thread::sleep(Duration::from_millis(5));
        }
        DestroyWindow(parent);
    }
}
