//! Bounded visible-window inspection. No window titles, process memory,
//! document names, input events or shell handlers are needed.
use crate::{icon, model::*};
use anyhow::{Result, anyhow};
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_TIMEOUT, GetLastError, HWND, LPARAM, SetLastError},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    Storage::FileSystem::GetDriveTypeW,
    System::{
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        WindowsProgramming::DRIVE_FIXED,
    },
    UI::WindowsAndMessaging::*,
};

const BUDGET: Duration = Duration::from_secs(2);
const BACKGROUND: &[&str] = &[
    "TentTimer.exe",
    "NapPilot.exe",
    "PowerPlan.exe",
    "ApplicationFrameHost.exe",
    "ShellExperienceHost.exe",
    "ShellHost.exe",
    "StartMenuExperienceHost.exe",
    "TextInputHost.exe",
    "SearchHost.exe",
    "LockApp.exe",
    "LogonUI.exe",
    "RuntimeBroker.exe",
    "SystemSettingsBroker.exe",
    "Widgets.exe",
    "sihost.exe",
    "svchost.exe",
    "dwm.exe",
    "csrss.exe",
    "winlogon.exe",
];

fn include(name: &str, ignored: &HashSet<String>) -> bool {
    !name.is_empty()
        && !BACKGROUND.iter().any(|s| s.eq_ignore_ascii_case(name))
        && !ignored.contains(&name.to_lowercase())
}

fn eligible(style: u32, owned: bool) -> bool {
    style & WS_EX_TOOLWINDOW == 0 && (!owned || style & WS_EX_APPWINDOW != 0)
}

struct Enumeration {
    start: Instant,
    windows: Vec<HWND>,
}

// EnumWindows invokes the callback synchronously with the caller's mutable
// state. Handles are borrowed and rechecked before any probe is sent.
unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
    unsafe {
        let state = &mut *(data as *mut Enumeration);
        if IsWindowVisible(hwnd) != 0
            && eligible(
                GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
                !GetWindow(hwnd, GW_OWNER).is_null(),
            )
        {
            state.windows.push(hwnd);
        }
        (state.windows.len() < 2048 && state.start.elapsed() < BUDGET) as i32
    }
}

fn class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn pid(hwnd: HWND) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut id) };
    id
}

unsafe extern "system" fn core_window(child: HWND, data: LPARAM) -> i32 {
    if class(child) == "Windows.UI.Core.CoreWindow" {
        let owner = unsafe { &mut *(data as *mut u32) };
        let app = pid(child);
        if app != 0 && app != *owner {
            *owner = app;
            return 0;
        }
    }
    1
}

fn session(id: u32) -> Option<u32> {
    let mut value = 0;
    (unsafe { ProcessIdToSessionId(id, &mut value) } != 0).then_some(value)
}

fn image_path(id: u32) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if handle.is_null() {
            return None;
        }
        let read = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        read
    };
    if ok == 0 || size == 0 {
        return None;
    }
    String::from_utf16(buf.get(..size as usize)?).ok()
}

/// WM_NULL is a bounded liveness probe. A denied or disappearing window is
/// distinct from one whose message loop timed out.
fn status(hwnd: HWND, budget: Duration) -> ApplicationStatus {
    let limit = budget.as_millis().min(200) as u32;
    if limit == 0 {
        return ApplicationStatus::Unknown;
    }
    let mut reply = 0;
    unsafe {
        SetLastError(0);
        if SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            limit,
            &mut reply,
        ) == 0
        {
            if GetLastError() == ERROR_TIMEOUT {
                ApplicationStatus::Unresponsive
            } else {
                ApplicationStatus::Unknown
            }
        } else if IsIconic(hwnd) != 0 {
            ApplicationStatus::Minimized
        } else {
            ApplicationStatus::Running
        }
    }
}

fn executable(file: &str, process: &str) -> bool {
    let bytes = file.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && file[3..].split('\\').all(|s| {
            !s.is_empty()
                && !matches!(s, "." | "..")
                && !s.ends_with([' ', '.'])
                && !s.chars().any(|c| c.is_control() || "/:*?\"<>|".contains(c))
        })
        && file
            .rsplit('\\')
            .next()
            .is_some_and(|s| s.to_lowercase() == process.to_lowercase())
}

fn resources(file: &str, process: &str) -> bool {
    if !executable(file, process) {
        return false;
    }
    let root = [u16::from(file.as_bytes()[0]), ':' as u16, '\\' as u16, 0];
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return false;
    }
    // Visit ancestors from the drive down, stopping before a junction can
    // lead metadata requests to a remote path.
    let path = Path::new(file);
    let mut parent = std::path::PathBuf::new();
    for component in path.components() {
        parent.push(component);
        if parent.has_root() && tt_store::check_plain(&parent).is_err() {
            return false;
        }
    }
    path.is_file()
}

fn inspect(
    hwnd: HWND,
    current_session: u32,
    start: Instant,
    ignored: &HashSet<String>,
    seen: &mut HashSet<String>,
) -> Result<Option<RunningApplication>> {
    let mut cloaked = 0i32;
    if unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<i32>() as u32,
        )
    } == 0
        && cloaked != 0
    {
        return Ok(None);
    }
    let kind = class(hwnd);
    if matches!(
        kind.as_str(),
        "" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return Ok(None);
    }
    let owner = pid(hwnd);
    let mut id = owner;
    if kind == "ApplicationFrameWindow" {
        // For packaged applications the child owns the useful process identity.
        unsafe { EnumChildWindows(hwnd, Some(core_window), (&raw mut id) as LPARAM) };
    }
    if id == 0 || id == std::process::id() {
        return Ok(None);
    }
    if session(id).ok_or_else(|| anyhow!("Session unavailable"))? != current_session {
        return Ok(None);
    }
    let file = image_path(id).ok_or_else(|| anyhow!("Application unavailable"))?;
    let Some(process) = process_name(&file) else {
        return Ok(None);
    };
    if !include(&process, ignored) || !seen.insert(process.to_lowercase()) {
        return Ok(None);
    }
    if pid(hwnd) != owner || unsafe { IsWindowVisible(hwnd) } == 0 {
        return Err(anyhow!("Window closed"));
    }
    let status = status(hwnd, BUDGET.saturating_sub(start.elapsed()));
    let mut name = process.strip_suffix(".exe").unwrap_or(&process).to_owned();
    let mut icon_png = None;
    if start.elapsed() < BUDGET && resources(&file, &process) {
        if let Some(value) = tt_scheduler::version_description(Path::new(&file)) {
            name = value.trim().to_owned();
        }
        if start.elapsed() < BUDGET {
            icon_png = icon::extract(&file);
        }
    }
    Ok(Some(RunningApplication {
        name,
        process,
        status,
        icon_png,
    }))
}

pub(crate) fn capture(ignored: &HashSet<String>) -> Result<ApplicationSnapshot> {
    let mut state = Enumeration {
        start: Instant::now(),
        windows: Vec::new(),
    };
    let ok = unsafe { EnumWindows(Some(collect), (&raw mut state) as LPARAM) };
    let current_session =
        session(std::process::id()).ok_or_else(|| anyhow!("Session unavailable"))?;
    let mut result = ApplicationSnapshot {
        incomplete: ok == 0,
        ..ApplicationSnapshot::default()
    };
    let mut seen = HashSet::new();
    // Prefer an unminimized instance when an app has multiple windows.
    state
        .windows
        .sort_by_cached_key(|&window| unsafe { IsIconic(window) != 0 });
    for window in state.windows {
        if state.start.elapsed() >= BUDGET || result.applications.len() == MAX_APPLICATIONS {
            result.incomplete = true;
            break;
        }
        match inspect(window, current_session, state.start, ignored, &mut seen) {
            Ok(Some(app)) => result.applications.push(app),
            Ok(None) => {}
            Err(_) => result.incomplete = true,
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_tools_background_apps_and_ignored_names_do_not_enter_logs() {
        let ignored = HashSet::from(["editor.exe".to_string()]);
        for name in BACKGROUND.iter().copied().chain(["", "EDITOR.exe"]) {
            assert!(!include(name, &ignored));
        }
        assert!(include("browser.exe", &ignored));
        assert!(eligible(0, false));
        assert!(!eligible(0, true));
        assert!(eligible(WS_EX_APPWINDOW, true));
        assert!(!eligible(WS_EX_APPWINDOW | WS_EX_TOOLWINDOW, false));
    }

    #[test]
    fn metadata_requires_the_exact_local_executable_name_before_any_file_read() {
        assert!(executable(r"C:\工具\Editor.EXE", "editor.exe"));
        for text in [
            r"\\server\app\editor.exe",
            r"D:\a\..\editor.exe",
            r"D:editor.exe",
            r"C:\app.exe",
            r"C:\foo:bar\editor.exe",
            r"C:/editor.exe",
            r"\\?\C:\editor.exe",
            r"C:\app.exe\.\editor.exe",
        ] {
            assert!(!executable(text, "editor.exe"));
        }
    }
}
