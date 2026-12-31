//! Shell dialogs run on the foreground STA and obtain only paths explicitly
//! selected by the user. The UI never passes user input to a command shell.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::*,
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
    core::{HSTRING, PCWSTR},
};
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Application,
    Document,
    Folder,
    Wallpaper,
    Any,
}
pub fn pick_file(owner: isize, kind: FileKind) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut opts = dialog.GetOptions().ok()?
            | FOS_FORCEFILESYSTEM
            | FOS_DONTADDTORECENT
            | FOS_PATHMUSTEXIST
            | FOS_NOCHANGEDIR;
        if kind == FileKind::Folder {
            opts |= FOS_PICKFOLDERS;
        } else {
            opts |= FOS_FILEMUSTEXIST;
            let filter = match kind {
                FileKind::Application => "*.exe",
                FileKind::Wallpaper => "*.png;*.jpg;*.jpeg;*.webp",
                _ => "*.*",
            };
            let value = HSTRING::from(filter);
            let ptr = PCWSTR(value.as_ptr());
            dialog
                .SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: ptr,
                    pszSpec: ptr,
                }])
                .ok()?;
        }
        dialog.SetOptions(opts).ok()?;
        dialog.Show(Some(HWND(owner as _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0.cast()));
        Some(path)
    }
}

pub fn system_dark() -> bool {
    let mut light = 1u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            windows_sys::w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        ) == ERROR_SUCCESS
            && light == 0
    }
}

pub fn open_link(owner: isize, target: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(
            target,
            "https://github.com/FordGantt/TentTimer"
                | "https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml"
                | "https://github.com/FordGantt/TentTimer/issues/new/choose"
                | "https://github.com/FordGantt/TentTimer/issues/new"
                | "https://github.com/FordGantt/TentTimer/releases/latest"
                | "https://github.com/FordGantt/TentTimer/blob/main/LICENSE"
                | "https://github.com/FordGantt/TentTimer/blob/main/NOTICE"
                | "ms-settings:powersleep"
                | "ms-settings:startupapps"
        ),
        "Invalid application link"
    );
    shell_open(owner, Path::new(target))
}
pub fn open_document(owner: isize, path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        path.is_absolute()
            && (path.is_dir()
                || path.extension().is_some_and(
                    |v| v.eq_ignore_ascii_case("txt") || v.eq_ignore_ascii_case("log")
                )),
        "Invalid document"
    );
    shell_open(owner, path)
}
fn shell_open(owner: isize, target: &Path) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let arg: Vec<_> = target.as_os_str().encode_wide().chain([0]).collect();
    anyhow::ensure!(!arg[..arg.len() - 1].contains(&0), "Invalid path");
    let status = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            owner as _,
            windows_sys::w!("open"),
            arg.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    anyhow::ensure!(status as isize > 32, "Windows: {}", status as isize);
    Ok(())
}
