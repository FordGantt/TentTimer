//! Narrow native window scope. Process identity is checked by user, logon,
//! elevation, creation time, path and PID, including immediately before input.
use super::security::{current_user, drive_type, process_user};
use crate::{
    DesktopState, RecordedPoint as Point, RecorderApplication,
    engine::{Fault, StepResult},
    interaction::{Bounds, TargetWindow, allowed_path},
    model::{base_name, path_eq},
};
use std::{
    collections::HashSet,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::{addr_of_mut, null_mut},
};
use tt_scheduler::desktop_state;
use windows_sys::Win32::{
    Foundation::{FILETIME, GetLastError, HWND, POINT, RECT, SetLastError},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Gdi::MapWindowPoints,
    },
    System::{
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
    },
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

pub(super) fn hwnd(id: isize) -> HWND {
    id as HWND
}

pub(super) fn pid(id: isize) -> u32 {
    if id == 0 {
        return 0;
    }
    let mut process = 0;
    // The handle is never dereferenced by us; stale windows return PID zero.
    unsafe {
        GetWindowThreadProcessId(hwnd(id), &mut process);
    }
    process
}

pub(super) fn foreground() -> isize {
    unsafe { GetForegroundWindow() as isize }
}
pub(super) fn root_of(id: isize) -> isize {
    unsafe { GetAncestor(hwnd(id), GA_ROOT) as isize }
}
pub(super) fn physical_hit(p: Point) -> isize {
    unsafe { WindowFromPhysicalPoint(POINT { x: p.x, y: p.y }) as isize }
}

pub(super) fn visible_main(id: isize) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        IsWindowVisible(hwnd(id)) != 0
            && GetWindow(hwnd(id), GW_OWNER).is_null()
            && DwmGetWindowAttribute(
                hwnd(id),
                DWMWA_CLOAKED as u32,
                addr_of_mut!(cloaked).cast(),
                4,
            ) == 0
            && cloaked == 0
    }
}

pub(super) fn windows() -> Vec<isize> {
    unsafe extern "system" fn collect(window: HWND, data: isize) -> i32 {
        // EnumWindows calls synchronously on this thread with our live vector.
        unsafe {
            (&mut *(data as *mut Vec<isize>)).push(window as isize);
        }
        1
    }
    let mut result = Vec::<isize>::new();
    if unsafe { EnumWindows(Some(collect), addr_of_mut!(result) as isize) } == 0 {
        result.clear();
    }
    result
}

pub(super) fn identity(id: u32) -> Option<RecorderApplication> {
    identity_with_handle(id).map(|(app, _)| app)
}

pub(super) fn identity_with_handle(id: u32) -> Option<(RecorderApplication, OwnedHandle)> {
    if id == 0 || id == std::process::id() {
        return None;
    }
    let (mut theirs, mut ours) = (0, 0);
    // Query-only handle. No process memory, titles or command lines are read.
    unsafe {
        if ProcessIdToSessionId(id, &mut theirs) == 0
            || ProcessIdToSessionId(std::process::id(), &mut ours) == 0
            || theirs != ours
        {
            return None;
        }
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if raw.is_null() {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let mut exit_code = 0;
        if GetProcessTimes(raw, &mut created, &mut exited, &mut kernel, &mut user) == 0
            || GetExitCodeProcess(raw, &mut exit_code) == 0 || exit_code != 259 // STILL_ACTIVE
            || process_user(raw, true).ok()? != current_user().ok()?
        {
            return None;
        }
        let mut value = [0u16; 2049];
        let mut len = value.len() as u32;
        if QueryFullProcessImageNameW(raw, 0, value.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        let path = String::from_utf16(value.get(..len as usize)?).ok()?;
        if !allowed_path(&path) || !matches!(drive_type(&path), 2 | 3) {
            return None;
        }
        let creation = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        Some((
            RecorderApplication {
                path,
                process_id: id,
                creation,
            },
            handle,
        ))
    }
}

pub fn recorder_applications() -> Vec<RecorderApplication> {
    if crate::isolated_profile() || desktop_state() != DesktopState::Ready {
        return vec![];
    }
    let mut seen = HashSet::new();
    let mut candidates = vec![];
    for id in windows() {
        let mut r = RECT::default();
        if visible_main(id)
            && unsafe { GetClientRect(hwnd(id), &mut r) } != 0
            && r.right > 20
            && r.bottom > 20
            && seen.insert(pid(id))
            && let Some(app) = identity(pid(id))
        {
            candidates.push(app);
        }
    }
    candidates.sort_by_cached_key(|app| (base_name(&app.path).to_lowercase(), app.process_id));
    candidates
}

pub(super) fn toolbar_visible(id: isize) -> bool {
    if id == 0 || pid(id) != std::process::id() {
        return false;
    }
    let mut area = RECT::default();
    unsafe {
        if IsWindowVisible(hwnd(id)) == 0
            || IsIconic(hwnd(id)) != 0
            || GetClientRect(hwnd(id), &mut area) == 0
            || area.right <= area.left
            || area.bottom <= area.top
        {
            return false;
        }
        let mut corners = [
            POINT {
                x: area.left,
                y: area.top,
            },
            POINT {
                x: area.right,
                y: area.bottom,
            },
        ];
        SetLastError(0);
        if MapWindowPoints(hwnd(id), null_mut(), corners.as_mut_ptr(), 2) == 0
            && GetLastError() != 0
        {
            return false;
        }
        area = RECT {
            left: corners[0].x,
            top: corners[0].y,
            right: corners[1].x,
            bottom: corners[1].y,
        };
    }
    // The status indicator and the controls must be unobscured and on screen.
    [
        (0.11, 0.25),
        (0.5, 0.25),
        (0.89, 0.25),
        (0.16, 0.8),
        (0.5, 0.8),
        (0.84, 0.8),
    ]
    .into_iter()
    .all(|(x, y)| {
        let p = POINT {
            x: area.left + (f64::from(area.right - area.left) * x) as i32,
            y: area.top + (f64::from(area.bottom - area.top) * y) as i32,
        };
        root_of(unsafe { WindowFromPoint(p) } as isize) == id
    })
}

struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    fn enter(id: isize) -> Option<(Self, bool)> {
        unsafe {
            let context = GetWindowDpiAwarenessContext(hwnd(id));
            if context.is_null() {
                return None;
            }
            let previous = SetThreadDpiAwarenessContext(context);
            if previous.is_null() {
                return None;
            }
            Some((
                Self(previous),
                GetAwarenessFromDpiAwarenessContext(context) == DPI_AWARENESS_PER_MONITOR_AWARE,
            ))
        }
    }
}
impl Drop for DpiScope {
    fn drop(&mut self) {
        // This guard never leaves the thread whose context it owns.
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

pub(super) fn client_bounds(id: isize) -> Option<Bounds> {
    let (_scope, physical) = DpiScope::enter(id)?;
    let mut r = RECT::default();
    // Map both corners as a rectangle in the target DPI context, including RTL.
    unsafe {
        if GetClientRect(hwnd(id), &mut r) == 0 {
            return None;
        }
        let mut corners = [
            POINT {
                x: r.left,
                y: r.top,
            },
            POINT {
                x: r.right,
                y: r.bottom,
            },
        ];
        SetLastError(0);
        if MapWindowPoints(hwnd(id), null_mut(), corners.as_mut_ptr(), 2) == 0
            && GetLastError() != 0
        {
            return None;
        }
        let [mut a, mut b] = corners;
        b.x = b.x.checked_sub(1)?;
        b.y = b.y.checked_sub(1)?;
        if !physical
            && (LogicalToPhysicalPointForPerMonitorDPI(hwnd(id), &mut a) == 0
                || LogicalToPhysicalPointForPerMonitorDPI(hwnd(id), &mut b) == 0)
        {
            return None;
        }
        let bounds = Bounds {
            left: a.x,
            top: a.y,
            right: b.x.checked_add(1)?,
            bottom: b.y.checked_add(1)?,
        };
        bounds.valid().then_some(bounds)
    }
}

pub(super) fn message_point(toolbar: isize) -> Option<Point> {
    unsafe {
        let pos = GetMessagePos();
        let mut point = POINT {
            x: i32::from(pos as i16),
            y: i32::from((pos >> 16) as i16),
        };
        let context = GetWindowDpiAwarenessContext(hwnd(toolbar));
        if context.is_null()
            || GetAwarenessFromDpiAwarenessContext(context) != DPI_AWARENESS_PER_MONITOR_AWARE
                && LogicalToPhysicalPointForPerMonitorDPI(hwnd(toolbar), &mut point) == 0
        {
            return None;
        }
        Some(Point {
            x: point.x,
            y: point.y,
        })
    }
}

pub(super) fn receiver_point(child: isize, p: Point, wheel: bool) -> Option<Point> {
    let (_scope, physical) = DpiScope::enter(child)?;
    let mut point = POINT { x: p.x, y: p.y };
    unsafe {
        if !physical && PhysicalToLogicalPointForPerMonitorDPI(hwnd(child), &mut point) == 0 {
            return None;
        }
        // Wheels use screen coordinates, buttons and moves use client coordinates.
        SetLastError(0);
        if !wheel
            && MapWindowPoints(null_mut(), hwnd(child), &mut point, 1) == 0
            && GetLastError() != 0
        {
            return None;
        }
    }
    Some(Point {
        x: point.x,
        y: point.y,
    })
}

fn class_name(raw: &str) -> Option<String> {
    let class = if raw.starts_with("HwndWrapper[") {
        "HwndWrapper"
    } else if raw.starts_with("WindowsForms10.") {
        raw.split(".app.").next()?
    } else {
        raw
    };
    if class.is_empty()
        || matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd")
        || !class
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "#._:+-$".contains(c))
    {
        return None;
    }
    Some(class.to_owned())
}

pub(super) fn try_window(
    app: &RecorderApplication,
    front: isize,
    root: isize,
) -> Option<TargetWindow> {
    if root == 0
        || pid(root) != app.process_id
        || foreground() != front
        || pid(front) != app.process_id
    {
        return None;
    }
    let bounds = client_bounds(root)?;
    let mut name = [0u16; 257];
    // Only the Win32 class is read. A separate menu root is allowed only if
    // its owner and GUI thread belong to this same active application.
    unsafe {
        if IsWindowVisible(hwnd(root)) == 0 || IsIconic(hwnd(root)) != 0 {
            return None;
        }
        let len = GetClassNameW(hwnd(root), name.as_mut_ptr(), name.len() as i32);
        if len <= 0 {
            return None;
        }
        let class = class_name(&String::from_utf16(&name[..len as usize]).ok()?)?;
        if front != root {
            let parent = GetAncestor(hwnd(front), GA_ROOTOWNER);
            if parent.is_null() || parent != GetAncestor(hwnd(root), GA_ROOTOWNER) {
                let thread = GetWindowThreadProcessId(hwnd(front), null_mut());
                let mut info = GUITHREADINFO {
                    cbSize: size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                if class != "#32768"
                    || thread == 0
                    || GetWindowThreadProcessId(hwnd(root), null_mut()) != thread
                    || GetGUIThreadInfo(thread, &mut info) == 0
                    || info.hwndMenuOwner.is_null()
                    || root_of(info.hwndMenuOwner as isize) != front
                {
                    return None;
                }
            }
        }
        Some(TargetWindow {
            app: app.clone(),
            foreground: front,
            root,
            class,
            bounds,
        })
    }
}

impl TargetWindow {
    pub(super) fn current(&self) -> bool {
        desktop_state() == DesktopState::Ready
            && foreground() == self.foreground
            && identity(pid(self.foreground)).is_some_and(|app| self.app.same(&app))
            && try_window(&self.app, self.foreground, self.root).as_ref() == Some(self)
    }

    pub(super) fn owns(&self, point: Point) -> Option<isize> {
        let hit = physical_hit(point);
        (self.bounds.contains(point)
            && hit != 0
            && root_of(hit) == self.root
            && pid(hit) == self.app.process_id)
            .then_some(hit)
    }
}

pub(super) fn resolve(path: &str, class: &str) -> StepResult<TargetWindow> {
    if !allowed_path(path) {
        return Err(Fault::new("Interaction.Invalid"));
    }
    if desktop_state() != DesktopState::Ready {
        return Err(Fault::new("Interaction.Unavailable"));
    }
    let front = foreground();
    let app = identity(pid(front))
        .filter(|app| path_eq(path, &app.path))
        .ok_or_else(|| Fault::new("Interaction.Target"))?;
    let mut matches = windows()
        .into_iter()
        .filter(|&id| pid(id) == app.process_id)
        .filter_map(|id| try_window(&app, front, id))
        .filter(|w| w.class == class);
    let found = matches
        .next()
        .ok_or_else(|| Fault::new("Interaction.Target"))?;
    if matches.next().is_some() {
        return Err(Fault::new("Interaction.Ambiguous"));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_names_are_structural_and_session_independent() {
        assert_eq!(
            class_name("HwndWrapper[ABC.exe;;{guid}]").unwrap(),
            "HwndWrapper"
        );
        assert_eq!(
            class_name("WindowsForms10.Window.8.app.0.123").unwrap(),
            "WindowsForms10.Window.8"
        );
        assert_eq!(class_name("#32768").unwrap(), "#32768");
        for bad in [
            "",
            "Progman",
            "Shell_TrayWnd",
            "WorkerW",
            "Title: private",
            "foo/bar",
        ] {
            assert!(class_name(bad).is_none());
        }
    }
}
