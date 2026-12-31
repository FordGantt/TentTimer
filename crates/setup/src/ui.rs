//! Win32 wizard. Only the UI thread owns controls. Changes are executed on a
//! separate STA and progress is passed back through a bounded set of events.
mod pages;
mod paint;
#[cfg(test)]
mod preview;
use anyhow::{Result, ensure};
use std::{
    cell::RefCell,
    path::PathBuf,
    ptr,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

use crate::{
    engine::{Choices, Operation, Outcome, Request, Snapshot},
    files::{Directory, same, wide},
    package::Package,
    registry::Registry,
    session,
};
use paint::{Font, INK, Theme};

const WIDTH: i32 = 826;
const HEIGHT: i32 = 546;
const LEFT: i32 = 242;
const CONTENT: i32 = WIDTH - LEFT - 34;
const FOOTER: i32 = HEIGHT - 79;

const NEXT: u32 = 1;
const CANCEL: u32 = 2;
const BACK: u32 = 3;
const BROWSE: u32 = 4;
const FOLDER: u32 = 5;
const ACCEPT: u32 = 6;
const NOTICE: u32 = 7;
const DESKTOP: u32 = 8;
const START: u32 = 9;
const LOGIN: u32 = 10;
const LAUNCH: u32 = 11;
const IMPORT: u32 = 12;
const KEEP: u32 = 13;
const PURGE: u32 = 14;
const SPACE: u32 = 15;
const PERCENT: u32 = 16;
const PROGRESS: u32 = 17;
const TIMER_JOB: usize = 1;
const TIMER_PATH: usize = 2;

const PURGE_TITLE: &str = "彻底卸载 TentTimer";
const PURGE_WARNING: &str = "此操作将删除 TentTimer 及其全部用户数据，包括已创建的计划、唤醒预设、自动化操作、个性化设置及历史记录。删除后将无法恢复，是否继续？";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Welcome,
    License,
    Path,
    Options,
    Remove,
    Confirm,
    Progress,
    Done,
}

struct Control {
    window: HWND,
    color: COLORREF,
}
enum Event {
    Progress(u8, &'static str),
    Finish(Result<Outcome>),
}

struct Wizard {
    theme: Theme,
    controls: Vec<Control>,
    state: Arc<Snapshot>,
    package: Arc<Package>,
    options: Choices,
    page: Page,
    folder: String,
    removing: bool,
    purge: bool,
    accepted: bool,
    notice: bool,
    receiver: Option<Receiver<Event>>,
    #[cfg(test)]
    test_driver: Option<preview::Driver>,
    percent: u8,
    status: String,
    warnings: Vec<String>,
}
impl Wizard {
    fn new(theme: Theme, state: Arc<Snapshot>, package: Arc<Package>, removing: bool) -> Self {
        let options = state.defaults();
        let folder = state.root().to_string_lossy().into_owned();
        Self {
            theme,
            state,
            package,
            options,
            folder,
            removing,
            page: if removing {
                Page::Remove
            } else {
                Page::Welcome
            },
            purge: false,
            accepted: false,
            notice: false,
            controls: vec![],
            receiver: None,
            percent: 0,
            status: String::new(),
            warnings: vec![],
            #[cfg(test)]
            test_driver: None,
        }
    }
    fn steps(&self) -> &'static [&'static str] {
        if self.removing {
            &["卸载方式", "确认卸载", "卸载进度", "完成"]
        } else {
            &[
                "欢迎",
                "许可与信息",
                "安装位置",
                "安装选项",
                "确认安装",
                "安装进度",
                "完成",
            ]
        }
    }
    fn sequence(&self) -> &'static [Page] {
        use Page::*;
        if self.removing {
            &[Remove, Confirm, Progress, Done]
        } else {
            &[Welcome, License, Path, Options, Confirm, Progress, Done]
        }
    }
    fn index(&self) -> usize {
        self.sequence()
            .iter()
            .position(|&page| page == self.page)
            .unwrap_or(0)
    }
    fn destructive(&self) -> bool {
        self.removing && self.purge && self.page != Page::Done
    }
    fn root(&self) -> PathBuf {
        let mut text = self.folder.as_str();
        if text.len() > 3 && text.ends_with('\\') {
            text = &text[..text.len() - 1];
        }
        PathBuf::from(text)
    }
    fn action(&self) -> Operation {
        if !self.removing {
            Operation::Install(self.options)
        } else if self.purge {
            Operation::Purge
        } else {
            Operation::Keep
        }
    }
    fn command(&mut self, window: HWND, id: u32, notification: u32) -> Result<()> {
        if self.page == Page::Progress {
            return Ok(());
        }
        if id == FOLDER && notification == EN_CHANGE && self.page == Page::Path {
            self.folder = control_text(control(window, FOLDER)?);
            unsafe {
                SetTimer(Some(window), TIMER_PATH, 260, None);
            }
            return Ok(());
        }
        if notification != BN_CLICKED {
            return Ok(());
        }
        match id {
            CANCEL => unsafe {
                DestroyWindow(window)?;
            },
            BACK if self.index() > 0 && self.page != Page::Done => {
                self.page = self.sequence()[self.index() - 1];
                self.render(window)?;
            }
            NEXT => self.next(window)?,
            BROWSE if self.page == Page::Path && self.state.installed.is_none() => {
                self.browse(window)?
            }
            ACCEPT => {
                self.accepted = checked(window, id)?;
                unsafe {
                    let _ = EnableWindow(control(window, NEXT)?, self.accepted);
                }
            }
            NOTICE => {
                self.notice = !self.notice;
                self.render(window)?;
            }
            DESKTOP => self.options.desktop = checked(window, id)?,
            START => self.options.start = checked(window, id)?,
            LOGIN => self.options.login = checked(window, id)?,
            LAUNCH => self.options.launch = checked(window, id)?,
            IMPORT if self.state.profile.previous_version => {
                self.options.import = checked(window, id)?
            }
            KEEP | PURGE if self.page == Page::Remove => {
                self.purge = id == PURGE;
                unsafe {
                    let _ = InvalidateRect(Some(window), None, false);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn next(&mut self, window: HWND) -> Result<()> {
        match self.page {
            Page::License if !self.accepted => return Ok(()),
            Page::Path => {
                self.state
                    .probe(&self.root(), self.package.needed(), true)?;
                self.folder = self.root().to_string_lossy().into_owned();
            }
            Page::Confirm => {
                if self.destructive() {
                    #[cfg(test)]
                    if let Some(driver) = &self.test_driver {
                        if !driver.allow_purge {
                            return Ok(());
                        }
                    } else if !confirm_purge(window) {
                        return Ok(());
                    }
                    #[cfg(not(test))]
                    if !confirm_purge(window) {
                        return Ok(());
                    }
                }
                if let Err(error) = self.start(window) {
                    unsafe {
                        let _ = KillTimer(Some(window), TIMER_JOB);
                    }
                    self.page = Page::Confirm;
                    self.render(window)?;
                    return Err(error);
                }
                return Ok(());
            }
            Page::Progress => return Ok(()),
            Page::Done => {
                #[cfg(test)]
                ensure!(
                    self.test_driver.is_none(),
                    "Test harness cannot launch installed programs."
                );
                if !self.removing
                    && self.options.launch
                    && let Err(failure) =
                        self.state
                            .launch(Registry::user(), &self.root(), &self.package)
                {
                    error(
                        Some(window),
                        &format!("已安装，但未能启动 TentTimer。\n{failure:#}"),
                    );
                }
                unsafe {
                    DestroyWindow(window)?;
                }
                return Ok(());
            }
            _ => {}
        }
        self.page = self.sequence()[self.index() + 1];
        self.render(window)
    }
    fn start(&mut self, window: HWND) -> Result<()> {
        let request = Request {
            root: self.root(),
            action: self.action(),
            automatic: false,
        };
        let state = self.state.clone();
        let package = self.package.clone();
        let (sender, receive) = mpsc::channel();
        self.percent = 0;
        self.status = "检查程序与计划任务的使用状态".into();
        self.page = Page::Progress;
        self.render(window)?;
        ensure!(
            unsafe { SetTimer(Some(window), TIMER_JOB, 55, None) } != 0,
            "无法启动进度显示。"
        );
        #[cfg(test)]
        if let Some(driver) = &self.test_driver {
            let result = driver.run(&state, &package, &request, &mut |value, text| {
                let _ = sender.send(Event::Progress(value, text));
            });
            let _ = sender.send(Event::Finish(result));
            self.receiver = Some(receive);
            return Ok(());
        }
        thread::Builder::new()
            .name("tt-setup-transaction".into())
            .spawn(move || {
                let result = session::apply(&state, &package, &request, &mut |value, text| {
                    let _ = sender.send(Event::Progress(value, text));
                });
                let _ = sender.send(Event::Finish(result));
            })?;
        self.receiver = Some(receive);
        Ok(())
    }
    fn timer(&mut self, window: HWND, id: usize) -> Result<()> {
        if id == TIMER_PATH {
            unsafe {
                let _ = KillTimer(Some(window), TIMER_PATH);
            }
            if self.page == Page::Path {
                self.show_space(window)?;
            }
            return Ok(());
        }
        let Some(receiver) = &self.receiver else {
            return Ok(());
        };
        match receiver.try_recv() {
            Ok(Event::Progress(value, text)) => {
                self.percent = value;
                self.status = text.into();
                set_text(window, PERCENT, &format!("{value}%"))?;
                set_text(window, PROGRESS, text)?;
                unsafe {
                    let _ = InvalidateRect(Some(window), None, false);
                }
                return Ok(());
            }
            Err(TryRecvError::Empty) => return Ok(()),
            result => {
                unsafe {
                    let _ = KillTimer(Some(window), TIMER_JOB);
                }
                self.receiver = None;
                let outcome = match result {
                    Ok(Event::Finish(value)) => value,
                    _ => Err(anyhow::anyhow!("操作意外中断，请检查安装目录和用户数据。")),
                };
                match outcome {
                    Ok(report) => {
                        self.warnings = report.warnings;
                        self.page = Page::Done;
                    }
                    Err(failure) => {
                        self.page = Page::Confirm;
                        self.render(window)?;
                        return Err(failure);
                    }
                }
            }
        }
        self.render(window)
    }
    fn browse(&mut self, window: HWND) -> Result<()> {
        let mut selected = unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(
                FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT
                    | FOS_NODEREFERENCELINKS
                    | FOS_NOTESTFILECREATE,
            )?;
            dialog.SetTitle(w!("选择 TentTimer 的安装文件夹"))?;
            if let Ok(dir) = Directory::nearest(&self.root()) {
                let path = wide(&dir.path);
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }
            if let Err(failure) = dialog.Show(Some(window)) {
                if failure.code() == ERROR_CANCELLED.to_hresult() {
                    return Ok(());
                }
                return Err(failure.into());
            }
            let ptr = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let result = ptr.to_string();
            CoTaskMemFree(Some(ptr.0.cast()));
            PathBuf::from(result?)
        };
        let chosen = Directory::open(&selected)?;
        if !same(&selected, &self.state.root())
            && (!chosen.empty()? || selected.parent().is_none())
            && !selected
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("TentTimer"))
        {
            selected.push("TentTimer");
        }
        self.folder = selected.to_string_lossy().into_owned();
        set_text(window, FOLDER, &self.folder)?;
        self.show_space(window)
    }
    fn resize(&mut self, window: HWND, new_dpi: u32, proposed: RECT) -> Result<()> {
        let work = work_area(Some(window));
        let (dpi, w, h) = window_size(new_dpi as i32, work)?;
        let left = proposed
            .left
            .clamp(work.left, (work.right - w).max(work.left));
        let top = proposed
            .top
            .clamp(work.top, (work.bottom - h).max(work.top));
        self.clear();
        self.theme = Theme::new(dpi, self.theme.icon);
        unsafe {
            SetWindowPos(window, None, left, top, w, h, SWP_NOZORDER | SWP_NOACTIVATE)?;
        }
        self.render(window)
    }
}

fn control(parent: HWND, id: u32) -> Result<HWND> {
    Ok(unsafe { GetDlgItem(Some(parent), id as i32)? })
}
fn control_text(window: HWND) -> String {
    unsafe {
        let mut buffer = vec![0u16; (GetWindowTextLengthW(window).max(0) as usize) + 1];
        let n = GetWindowTextW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..n as usize])
    }
}
fn set_text(window: HWND, id: u32, value: &str) -> Result<()> {
    let text = wide(value);
    unsafe {
        SetWindowTextW(control(window, id)?, PCWSTR(text.as_ptr()))?;
    }
    Ok(())
}
fn checked(window: HWND, id: u32) -> Result<bool> {
    let result = unsafe { SendMessageW(control(window, id)?, BM_GETCHECK, None, None) };
    Ok(result.0 == BST_CHECKED.0 as isize)
}
#[cfg(test)]
pub fn error(_: Option<HWND>, text: &str) {
    eprintln!("Hidden wizard error: {text}");
}

#[cfg(not(test))]
pub fn error(window: Option<HWND>, text: &str) {
    let text = wide(text);
    unsafe {
        MessageBoxW(
            window,
            PCWSTR(text.as_ptr()),
            w!("TentTimer"),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn confirm_purge(window: HWND) -> bool {
    let title = wide(PURGE_TITLE);
    let body = wide(PURGE_WARNING);
    unsafe {
        MessageBoxW(
            Some(window),
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

unsafe extern "system" fn procedure(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SendMessage and modal dialogs can re-enter this function. A nested call
    // that cannot borrow the active scene is handled by the system procedure.
    let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const RefCell<Wizard>;
    if msg == WM_NCDESTROY {
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
        }
    }
    if msg == WM_DESTROY {
        unsafe {
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if !pointer.is_null() {
        let cell = unsafe { &*pointer };
        if let Ok(mut wizard) = cell.try_borrow_mut() {
            let result = match msg {
                WM_PAINT => {
                    wizard.paint_window(window);
                    return LRESULT(0);
                }
                WM_PRINTCLIENT => {
                    wizard.print(HDC(w.0 as _));
                    return LRESULT(0);
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
                    return wizard.control_color(HDC(w.0 as _), HWND(l.0 as _));
                }
                WM_DRAWITEM if l.0 != 0 => {
                    let draw = unsafe { &*(l.0 as *const DRAWITEMSTRUCT) };
                    wizard.theme.button(draw, wizard.destructive());
                    return LRESULT(1);
                }
                WM_COMMAND => {
                    wizard.command(window, (w.0 & 0xffff) as u32, ((w.0 >> 16) & 0xffff) as u32)
                }
                WM_TIMER => wizard.timer(window, w.0),
                WM_DPICHANGED if l.0 != 0 => wizard.resize(window, (w.0 & 0xffff) as u32, unsafe {
                    *(l.0 as *const RECT)
                }),
                WM_CLOSE => wizard.command(window, CANCEL, BN_CLICKED),
                _ => return unsafe { DefWindowProcW(window, msg, w, l) },
            };
            drop(wizard);
            if let Err(failure) = result {
                error(Some(window), &format!("{failure:#}"));
            }
            return LRESULT(0);
        }
    }
    unsafe { DefWindowProcW(window, msg, w, l) }
}

fn work_area(window: Option<HWND>) -> RECT {
    unsafe {
        if let Some(window) = window {
            let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                return info.rcWork;
            }
        }
        let mut area = RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        };
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(ptr::from_mut(&mut area).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        area
    }
}
fn style() -> WINDOW_STYLE {
    WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN
}
fn window_size(dpi: i32, area: RECT) -> Result<(i32, i32, i32)> {
    let mut border = RECT::default();
    unsafe {
        AdjustWindowRectExForDpi(&mut border, style(), false, WS_EX_CONTROLPARENT, dpi as u32)?;
    }
    let (bw, bh) = (border.right - border.left, border.bottom - border.top);
    let scale = dpi
        .min((area.right - area.left - bw - 12) * 96 / WIDTH)
        .min((area.bottom - area.top - bh - 12) * 96 / HEIGHT)
        .max(72);
    Ok((
        scale,
        (WIDTH * scale + 48) / 96 + bw,
        (HEIGHT * scale + 48) / 96 + bh,
    ))
}

struct Window {
    hwnd: HWND,
    _state: Box<RefCell<Wizard>>,
}
impl Window {
    fn create(state: Arc<Snapshot>, package: Arc<Package>, removing: bool) -> Result<Self> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            // MAKEINTRESOURCEW(1) identifies the current TentTimer icon.
            let icon_name = PCWSTR(ptr::without_provenance(1));
            let icon =
                HICON(LoadImageW(Some(instance), icon_name, IMAGE_ICON, 128, 128, LR_SHARED)?.0);
            let class = w!("FordGantt.TentTimer.Setup.Wizard");
            let definition = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hIcon: LoadIconW(Some(instance), icon_name)?,
                lpszClassName: class,
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&definition) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
                "无法注册安装向导窗口。"
            );
            let area = work_area(None);
            let (dpi, width, height) = window_size(GetDpiForSystem() as i32, area)?;
            let title = if removing {
                w!("卸载 TentTimer")
            } else if state.installed.is_some() {
                w!("更新或修复 TentTimer")
            } else {
                w!("安装 TentTimer")
            };
            let hwnd = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                class,
                title,
                style(),
                area.left + (area.right - area.left - width) / 2,
                area.top + (area.bottom - area.top - height) / 2,
                width,
                height,
                None,
                None,
                Some(instance),
                None,
            )?;
            paint::set_caption_color(hwnd);
            let owner = Box::new(RefCell::new(Wizard::new(
                Theme::new(dpi, icon),
                state,
                package,
                removing,
            )));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr::from_ref(owner.as_ref()) as isize);
            let window = Self {
                hwnd,
                _state: owner,
            };
            window._state.borrow_mut().render(hwnd)?;
            Ok(window)
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

pub fn run(state: Arc<Snapshot>, package: Arc<Package>, removing: bool) -> Result<()> {
    let window = Window::create(state, package, removing)?;
    unsafe {
        let _ = ShowWindow(window.hwnd, SW_SHOWNORMAL);
        let _ = UpdateWindow(window.hwnd);
        let mut message = MSG::default();
        loop {
            let status = GetMessageW(&mut message, None, 0, 0).0;
            ensure!(status != -1, "Windows 消息循环失败。");
            if status == 0 {
                break;
            }
            if message.message == WM_KEYDOWN && message.wParam.0 == VK_RETURN.0 as usize {
                let focus = GetFocus();
                let id = GetDlgCtrlID(focus);
                let target = match id as u32 {
                    CANCEL | BACK | BROWSE | NOTICE => id as u32,
                    _ => NEXT,
                };
                if let Ok(button) = control(window.hwnd, target)
                    && IsWindowEnabled(button).as_bool()
                {
                    SendMessageW(window.hwnd, WM_COMMAND, Some(WPARAM(target as usize)), None);
                }
            } else if !IsDialogMessageW(window.hwnd, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}
