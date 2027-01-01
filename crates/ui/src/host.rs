//! One message loop per interactive process. The view is only borrowed during
//! draw/event, never across ShowWindow, SetFocus or a nested modal dispatch.
mod edit;
mod frames;
mod input;
mod tray;
use crate::{
    event::{Effect, WAKE},
    render::{Renderer, clear_fonts},
    *,
};
use anyhow::{Result, ensure};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    io::Error,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::{null, null_mut},
    rc::Rc,
    sync::{OnceLock, mpsc},
    time::Instant,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::PCWSTR,
};

const CLASS: PCWSTR = windows_sys::w!("TentTimer.Desktop.2");
// Published only by the UI instance after it can dispatch SHOW_MAIN.
const READY: PCWSTR = windows_sys::w!("TentTimer.Desktop.Ready.2");
const REPAINT: usize = 1;
const HINT: usize = 2;
const USER_TIMER: usize = 64;
const REQUEST_PAINT: u32 = WM_APP + 31;
const TRAY: u32 = WM_APP + 32;
const SHOW_MAIN: u32 = WM_APP + 34;
const IMAGE_READY: u32 = crate::render::picture::IMAGE_READY;
const MOUSE_LEAVE: u32 = 0x2a3;
thread_local! {
    static WINDOWS:RefCell<HashMap<isize,Rc<Window>>>=RefCell::new(HashMap::new());
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
fn time() -> f64 {
    static T: OnceLock<Instant> = OnceLock::new();
    T.get_or_init(Instant::now).elapsed().as_secs_f64()
}
fn find(hwnd: HWND) -> Option<Rc<Window>> {
    WINDOWS.with_borrow(|all| all.get(&(hwnd as isize)).cloned())
}
pub fn reduced_motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled == 0
}

fn icon(side: i32) -> HICON {
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            1usize as _,
            IMAGE_ICON,
            side,
            side,
            LR_SHARED,
        )
    }
}
fn show_error(hwnd: HWND, title: &str, message: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(message).as_ptr(),
            wide(title).as_ptr(),
            MB_ICONERROR | MB_OK,
        );
    }
}
pub fn startup_error(message: &str) {
    show_error(null_mut(), "TentTimer", message);
}

pub fn show(spec: WindowSpec, view: impl View) -> Result<()> {
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }
    unsafe {
        let _apt = Apartment(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        SetCurrentProcessExplicitAppUserModelID(windows_sys::w!("FordGantt.TentTimer"));
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as _,
            style: CS_HREDRAW | CS_VREDRAW,
            hInstance: GetModuleHandleW(null()),
            lpfnWndProc: Some(window_proc),
            hIcon: icon(GetSystemMetrics(SM_CXICON)),
            hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Error::last_os_error().into());
        }
        Window::create(spec, Box::new(view), None)?;
        let mut msg = MSG::default();
        let mut pump = frames::Pump::default();
        while pump.next(&mut msg)? {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        clear_fonts();
        ensure!(msg.wParam == 0, "TentTimer could not display the window");
    }
    Ok(())
}

/// Only a visibility request is accepted from another invocation; all data
/// stays within the tray's own process.
pub fn show_existing() {
    // The first instance owns the profile before migration and window creation.
    // Only an explicit second launch waits, never the tray or scheduled callback.
    request_activation(post_activation, std::thread::sleep);
}

fn request_activation(mut post: impl FnMut() -> bool, wait: impl Fn(std::time::Duration)) {
    for delay in [20, 40, 80, 160, 320, 640, 1000, 1000, 1000] {
        if post() {
            return;
        }
        wait(std::time::Duration::from_millis(delay));
    }
    post();
}

fn post_activation() -> bool {
    unsafe {
        let mut h = null_mut();
        loop {
            h = FindWindowExW(null_mut(), h, CLASS, null());
            if h.is_null() {
                return false;
            }
            if !GetWindow(h, GW_OWNER).is_null() || GetPropW(h, READY) != h.cast() {
                continue;
            }
            let mut pid = 0;
            if GetWindowThreadProcessId(h, &mut pid) != 0
                && PostMessageW(h, SHOW_MAIN, pid as usize, 0) != 0
            {
                return true;
            }
        }
    }
}

struct Window {
    hwnd: HWND,
    spec: WindowSpec,
    view: RefCell<Box<dyn View>>,
    parent: Option<Messenger>,
    tx: Messenger,
    rx: mpsc::Receiver<Box<dyn std::any::Any + Send>>,
    queue: RefCell<VecDeque<Event>>,
    handling: Cell<bool>,
    destroyed: Cell<bool>,
    data: RefCell<State>,
    edit: RefCell<Option<edit::Edit>>,
    syncing_edit: Cell<bool>,
    input: RefCell<InputState>,
    pressed: RefCell<Option<input::Press>>,
    animation: Cell<Option<f64>>,
    next_frame: Cell<Option<f64>>,
    active: Cell<bool>,
    motion: Cell<bool>,
    closing: Cell<bool>,
    minimized: Cell<bool>,
    dpi: Cell<u32>,
    dark: Cell<Option<bool>>,
    taskbar: u32,
    tip: Cell<bool>,
    pending_focus: RefCell<Option<(String, bool)>>,
}
#[derive(Default)]
struct State {
    frame: Frame,
    motion: Motion,
    cadence: frames::Cadence,
    device: Option<Renderer>,
    software: bool,
    painting: bool,
}

// A hidden HWND does not guarantee presentation to the desktop compositor.
// Only the main tray window uses this handoff. Independent windows, especially
// time-sensitive power prompts, must never depend on the compositor barrier.
struct FirstFrame<'a>(&'a Window);
impl FirstFrame<'_> {
    fn cloak(window: &Window) -> Option<FirstFrame<'_>> {
        if !Self::set(window.hwnd, 1) {
            None
        } else {
            Some(FirstFrame(window))
        }
    }

    fn set(hwnd: HWND, value: i32) -> bool {
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_CLOAK as _,
                std::ptr::from_ref(&value).cast(),
                size_of_val(&value) as _,
            ) >= 0
        }
    }
}

impl Drop for FirstFrame<'_> {
    fn drop(&mut self) {
        let window = self.0;
        if window.destroyed.get() || Self::set(window.hwnd, 0) {
            return;
        }
        // The compositor may be restarting. Synchronize once before retry.
        unsafe {
            DwmFlush();
        }
        if !window.destroyed.get() && !Self::set(window.hwnd, 0) {
            // Avoid a permanently invisible but seemingly open window after
            // compositor failure. Keep the tray available for the next attempt.
            unsafe {
                ShowWindow(window.hwnd, SW_HIDE);
            }
            startup_error("Could not present the main window. Reopen TentTimer from the tray.");
        }
    }
}

fn scale(value: f32, dpi: u32) -> i32 {
    (value * dpi as f32 / 96.).round() as i32
}
fn dip(pixels: i32, dpi: u32) -> f32 {
    pixels as f32 * 96. / dpi.max(1) as f32
}
fn outer(size: (f32, f32), style: u32, ex: u32, dpi: u32) -> (i32, i32) {
    let mut rect = RECT {
        right: scale(size.0, dpi),
        bottom: scale(size.1, dpi),
        ..Default::default()
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut rect, style, 0, ex, dpi);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

impl Window {
    fn create(spec: WindowSpec, view: Box<dyn View>, parent: Option<Messenger>) -> Result<()> {
        unsafe {
            let owner = parent.as_ref().map_or(null_mut(), |m| m.id as HWND);
            let dpi = if owner.is_null() {
                GetDpiForSystem()
            } else {
                GetDpiForWindow(owner)
            }
            .max(96);
            let style = if spec.frameless {
                WS_POPUP | WS_CLIPCHILDREN
            } else {
                let mut style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
                if spec.resize {
                    style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
                }
                if !spec.tool {
                    style |= WS_MINIMIZEBOX;
                }
                style
            };
            let mut ex = 0;
            if spec.topmost {
                ex |= WS_EX_TOPMOST;
            }
            if spec.tool {
                ex |= WS_EX_TOOLWINDOW;
            }
            if spec.no_activate {
                ex |= WS_EX_NOACTIVATE;
            }
            // A reminder must outlive minimizing the tray window, but not its
            // process. Keep the logical parent without creating an owned HWND.
            let independent = spec.initially_inactive && !spec.modal && !spec.tool;
            if independent {
                ex |= WS_EX_APPWINDOW;
            }
            let (width, height) = outer((spec.w, spec.h), style, ex, dpi);
            let mon = MonitorFromWindow(owner, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            ensure!(GetMonitorInfoW(mon, &mut info) != 0, "No available monitor");
            let work = info.rcWork;
            let width = width.min(work.right - work.left);
            let height = height.min(work.bottom - work.top);
            let mut base = work;
            if !owner.is_null() && IsWindowVisible(owner) != 0 && IsIconic(owner) == 0 {
                GetWindowRect(owner, &mut base);
            }
            let x = ((base.left + base.right - width) / 2).clamp(work.left, work.right - width);
            let y = ((base.top + base.bottom - height) / 2).clamp(work.top, work.bottom - height);
            let (x, y) = if spec.tool && spec.topmost {
                (
                    (work.right - width - scale(24., dpi)).max(work.left),
                    (work.top + scale(24., dpi)).min(work.bottom - height),
                )
            } else {
                (x, y)
            };
            let hwnd = CreateWindowExW(
                ex,
                CLASS,
                wide(&spec.title).as_ptr(),
                style,
                x,
                y,
                width,
                height,
                if independent { null_mut() } else { owner },
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return Err(Error::last_os_error().into());
            }
            if spec.frameless {
                let corner = DWMWCP_ROUND;
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE as _,
                    std::ptr::from_ref(&corner).cast(),
                    size_of_val(&corner) as _,
                );
            }
            let (tx, rx) = mpsc::channel();
            let dt = GetDpiForWindow(hwnd);
            let window = Rc::new(Self {
                hwnd,
                spec,
                view: RefCell::new(view),
                parent,
                tx: Messenger {
                    id: hwnd as isize,
                    tx,
                },
                rx,
                queue: RefCell::new(VecDeque::new()),
                handling: Cell::new(false),
                destroyed: Cell::new(false),
                data: RefCell::new(State::default()),
                edit: RefCell::new(None),
                syncing_edit: Cell::new(false),
                input: RefCell::new(InputState::default()),
                pressed: RefCell::new(None),
                animation: Cell::new(None),
                next_frame: Cell::new(None),
                active: Cell::new(false),
                motion: Cell::new(!reduced_motion()),
                closing: Cell::new(false),
                minimized: Cell::new(false),
                dpi: Cell::new(if dt > 0 { dt } else { dpi }),
                dark: Cell::new(None),
                taskbar: RegisterWindowMessageW(windows_sys::w!("TaskbarCreated")),
                tip: Cell::new(false),
                pending_focus: RefCell::new(None),
            });
            WINDOWS.with_borrow_mut(|all| all.insert(hwnd as isize, window.clone()));
            if !owner.is_null() && window.spec.modal {
                EnableWindow(owner, 0);
            }
            if window.spec.tray {
                if window.spec.accept_activation {
                    SetPropW(hwnd, READY, hwnd.cast());
                }
                window.icon_add();
            }
            window.notify(Event::Opened);
            if window.spec.visible && !window.destroyed.get() {
                window.show_self();
            }
        }
        Ok(())
    }

    fn size(&self) -> (i32, i32) {
        let mut area = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut area);
        }
        (area.right.max(0), area.bottom.max(0))
    }
    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 }
    }
    fn style_dark(&self, theme: Theme) {
        let dark = theme != Theme::Light;
        if self.dark.replace(Some(dark)) != Some(dark) {
            let flag = i32::from(dark);
            unsafe {
                DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as _,
                    (&flag as *const i32).cast(),
                    size_of::<i32>() as _,
                );
            }
        }
    }
    fn repaint(&self) {
        if self.visible() {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }
    // WM_CLOSE and tray notifications can still arrive while a modal editor
    // owns input. Never let them destroy a pending draft or start a tray action.
    fn modal_active(&self) -> bool {
        unsafe {
            if self.destroyed.get() {
                return true;
            }
            if IsWindowEnabled(self.hwnd) != 0 {
                return false;
            }
            let popup = GetLastActivePopup(self.hwnd);
            if !popup.is_null() && popup != self.hwnd {
                if IsIconic(popup) != 0 {
                    ShowWindow(popup, SW_RESTORE);
                }
                SetForegroundWindow(popup);
            }
            true
        }
    }
    fn show_self(&self) {
        if self.modal_active() {
            return;
        }
        unsafe {
            let kind = if self.spec.no_activate || (self.spec.initially_inactive && !self.visible())
            {
                SW_SHOWNOACTIVATE
            } else if IsIconic(self.hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let opening = self.spec.tray && !self.visible();
            let first = if opening {
                FirstFrame::cloak(self)
            } else {
                None
            };
            if opening {
                let theme = self.view.try_borrow().ok().map(|v| v.style().theme);
                if let Some(theme) = theme {
                    self.style_dark(theme);
                }
                // Some remote sessions have no compositor. Warm the target
                // and text caches before showing there; repaint at final DPI.
                if first.is_none() && IsIconic(self.hwnd) == 0 && self.paint(true).is_err() {
                    self.release_device();
                }
            }
            ShowWindow(self.hwnd, kind);
            if self.destroyed.get() || !self.visible() {
                return;
            }
            self.repaint();
            UpdateWindow(self.hwnd);
            if first.is_some() {
                DwmFlush();
                drop(first);
            }
            if kind != SW_SHOWNOACTIVATE && !self.destroyed.get() && self.visible() {
                SetForegroundWindow(self.hwnd);
            }
        }
    }
    fn notify(&self, event: Event) {
        if self.destroyed.get() {
            return;
        }
        self.queue.borrow_mut().push_back(event);
        if self.handling.replace(true) {
            return;
        }
        while !self.destroyed.get() {
            let Some(event) = self.queue.borrow_mut().pop_front() else {
                break;
            };
            if matches!(event, Event::Close | Event::Click(_)) && self.modal_active() {
                continue;
            }
            let closing = matches!(event, Event::Close);
            if closing && self.closing.replace(true) {
                continue;
            }
            let (x, y) = self.size();
            let dpi = self.dpi.get();
            let mut ctx = Context {
                hwnd: self.hwnd as _,
                owner: self.parent.as_ref().map(|p| p.id),
                parent: self.parent.clone(),
                width: dip(x, dpi),
                height: dip(y, dpi),
                active: self.active.get(),
                visible: self.visible(),
                motion: self.motion.get(),
                now: time(),
                focused: self.input.borrow().focus.clone(),
                actions: Vec::new(),
                messenger: self.tx.clone(),
                keep: false,
                dirty: true,
            };
            let result = self.view.borrow_mut().event(&mut ctx, event);
            if let Err(e) = result {
                ctx.keep = true;
                ctx.error(format!("{e:#}"));
            }
            let mut close = closing && !ctx.keep;
            for action in ctx.actions {
                if self.destroyed.get() {
                    break;
                }
                match action {
                    Effect::Open(opts, next) => {
                        if let Err(e) = Self::create(opts, next, Some(self.tx.clone())) {
                            show_error(self.hwnd, "TentTimer", &format!("{e:#}"))
                        }
                    }
                    Effect::Close => {
                        self.destroy();
                        close = false;
                    }
                    Effect::Show => self.show_self(),
                    Effect::Hide => unsafe {
                        ShowWindow(self.hwnd, SW_HIDE);
                    },
                    Effect::Focus(id, select) => {
                        *self.pending_focus.borrow_mut() = Some((id, select));
                        ctx.dirty = true;
                    }
                    Effect::Timer(id, ms) => unsafe {
                        if let Some(tag) = USER_TIMER.checked_add(id) {
                            if let Some(delay) = ms {
                                SetTimer(
                                    self.hwnd,
                                    tag,
                                    delay.as_millis().clamp(1, 0x7fffffff) as _,
                                    None,
                                );
                            } else {
                                KillTimer(self.hwnd, tag);
                            }
                        }
                    },
                    Effect::RefreshTray => {
                        if self.spec.tray {
                            self.icon_update();
                        }
                    }
                    Effect::Title(title) => unsafe {
                        SetWindowTextW(self.hwnd, wide(&title).as_ptr());
                    },
                    Effect::Dialog(title, message) => show_error(self.hwnd, &title, &message),
                    Effect::Beep => unsafe {
                        MessageBeep(MB_ICONEXCLAMATION);
                    },
                }
            }
            if close && !self.destroyed.get() {
                if self.spec.tray {
                    unsafe {
                        ShowWindow(self.hwnd, SW_HIDE);
                    }
                } else {
                    self.destroy();
                }
            }
            if closing {
                self.closing.set(false);
            }
            if ctx.dirty && !self.destroyed.get() {
                self.repaint();
            }
        }
        self.handling.set(false);
    }
    fn destroy(&self) {
        if !self.destroyed.get() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }
    fn release_device(&self) {
        self.next_frame.set(None);
        self.animation.set(None);
        unsafe {
            KillTimer(self.hwnd, REPAINT);
            KillTimer(self.hwnd, HINT);
        }
        if let Ok(mut state) = self.data.try_borrow_mut() {
            *state = State::default();
        }
        self.end_edit();
        *self.input.borrow_mut() = Default::default();
        clear_fonts();
    }
    fn on_destroy(&self) {
        if self.destroyed.replace(true) {
            return;
        }
        if self.spec.tray {
            if self.spec.accept_activation {
                unsafe {
                    RemovePropW(self.hwnd, READY);
                }
            }
            self.icon_remove();
        }
        self.release_device();
        let independent: Vec<_> = WINDOWS.with_borrow(|windows| {
            windows
                .values()
                .filter(|window| {
                    let spec = &window.spec;
                    spec.initially_inactive
                        && !spec.modal
                        && !spec.tool
                        && window
                            .parent
                            .as_ref()
                            .is_some_and(|p| p.id == self.hwnd as isize)
                })
                .cloned()
                .collect()
        });
        for window in independent {
            window.destroy();
        }
        let empty = WINDOWS.with_borrow_mut(|m| {
            m.remove(&(self.hwnd as isize));
            m.is_empty()
        });
        if let Some(parent) = self.parent.as_ref()
            && let Some(w) = find(parent.id as HWND)
        {
            if self.spec.modal {
                unsafe {
                    EnableWindow(w.hwnd, 1);
                    if w.visible() {
                        SetForegroundWindow(w.hwnd);
                    }
                }
            }
            if w.visible() {
                w.repaint();
            }
        }
        if empty {
            unsafe {
                PostQuitMessage(0);
            }
        }
    }
}

impl Window {
    fn paint(&self, prewarm: bool) -> Result<()> {
        if !prewarm && !self.visible() {
            return Ok(());
        }
        let (width, height) = self.size();
        if width < 1 || height < 1 {
            return Ok(());
        }
        let dpi = self.dpi.get();
        let Some(mut view) = self.view.try_borrow_mut().ok() else {
            return Ok(());
        };
        let mut state = match self.data.try_borrow_mut() {
            Ok(v) if !v.painting => v,
            _ => return Ok(()),
        };
        state.painting = true;
        let style = view.style();
        let surface = Surface {
            w: dip(width, dpi),
            h: dip(height, dpi),
            dpi,
            now: time(),
            active: self.active.get(),
            motion: self.motion.get(),
        };
        let input = self.input.borrow().clone();
        let frame_start = surface.now;
        let mut ui = Ui::new(surface, style.clone(), &input, &mut state.motion);
        view.draw(&mut ui);
        drop(view);
        if self.tip.get()
            && let Some(pt) = input.pointer
            && let Some(h) = ui.frame.hit(pt)
            && !h.tip.is_empty()
            && h.id == input.hover
        {
            let text = h.tip.clone();
            let width = (ui.width(&text, 12.) + 22.).min((ui.w - 16.).max(32.));
            let x = ui.pointer.unwrap_or(pt).x;
            let height = ui.measure(&text, 12., width - 16.).1.ceil() + 14.;
            let y = if pt.y + height + 24. > ui.h {
                pt.y - height - 8.
            } else {
                pt.y + 23.
            };
            let box_ = r(
                (x - width / 2.).clamp(6., (ui.w - width - 6.).max(6.)),
                y.max(2.),
                width,
                height,
            );
            ui.fill(box_, 8., ui.p.snack);
            ui.wrap(box_.pad(8., 6.), text, 12., ui.p.on_snack);
        }
        let mut frame = ui.frame;
        let next = frame.next.filter(|_| !frame.follow_display);
        // A device may disappear after suspend or a display change. Retry
        // this exact frame on a fresh software target, without scheduling a
        // second generic paint or leaving hit targets over a blank prompt.
        let submit = |state: &mut State| -> Result<bool> {
            if state.device.is_none() {
                state.device = Some(Renderer::new(
                    self.hwnd as isize,
                    width as _,
                    height as _,
                    dpi,
                    state.software,
                )?);
            }
            let device = state.device.as_mut().unwrap();
            device.resize(width as _, height as _, dpi)?;
            device.paint(&style, &frame)?;
            Ok(!prewarm && device.wallpaper_failed())
        };
        let failed = submit(&mut state).or_else(|_| {
            state.device = None;
            state.software = true;
            submit(&mut state)
        })?;
        if !prewarm {
            self.schedule_frame(&mut state, frame_start, frame.follow_display);
        }
        frame.cmds.clear();
        state.frame = frame;
        state.painting = false;
        let focused = state.frame.field(&input.native).cloned();
        drop(state);
        if prewarm {
            return Ok(());
        }
        self.reconcile_hover();
        self.style_dark(style.theme);
        if let Some(field) = focused {
            self.move_edit(&field, &style);
        } else if !input.native.is_empty() {
            self.end_edit();
        }
        let pending = self.pending_focus.borrow_mut().take();
        if let Some((id, select)) = pending {
            self.set_focus(&id, select);
        }
        if let Some(ms) = next {
            let deadline = time() + f64::from(ms) * 0.001;
            if self
                .animation
                .get()
                .is_none_or(|old| deadline + 0.001 < old)
            {
                self.animation.set(Some(deadline));
                unsafe {
                    SetTimer(self.hwnd, REPAINT, ms.max(1), None);
                }
            }
        } else if self.animation.take().is_some() {
            unsafe {
                KillTimer(self.hwnd, REPAINT);
            }
        }
        if failed {
            self.notify(Event::Message(Box::new(WallpaperFailure)));
        }
        Ok(())
    }
    fn route(&self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        let h = self.hwnd;
        unsafe {
            match msg {
                WM_ERASEBKGND => return Some(1),
                WM_NCHITTEST if self.spec.frameless => {
                    let p = self.screen_point(lp);
                    if self.data.try_borrow().is_ok_and(|s| {
                        s.frame.caption.is_some_and(|rect| rect.contains(p))
                            && s.frame.hit(p).is_none()
                    }) {
                        return Some(HTCAPTION as isize);
                    }
                    return None;
                }
                WM_CLOSE => self.notify(Event::Close),
                WM_DESTROY => self.on_destroy(),
                WM_ENDSESSION if wp != 0 => self.notify(Event::EndSession),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(h, &mut ps);
                    let result = self.paint(false);
                    EndPaint(h, &ps);
                    if result.is_err() {
                        // The scheduler must never treat an invisible reminder
                        // as a completed countdown. Propagate the loop failure.
                        self.release_device();
                        PostQuitMessage(1);
                    }
                }
                WM_SIZE => {
                    let minimized = wp == SIZE_MINIMIZED as usize;
                    let was_minimized = self.minimized.replace(minimized);
                    if minimized {
                        self.release_device();
                        self.notify(Event::Visible(false));
                    } else {
                        self.notify(Event::Resized);
                        if was_minimized && self.visible() {
                            self.notify(Event::Visible(true));
                        }
                    }
                }
                WM_SHOWWINDOW => {
                    if wp == 0 {
                        self.release_device();
                    }
                    self.notify(Event::Visible(wp != 0));
                }
                WM_GETMINMAXINFO => {
                    let info = &mut *(lp as *mut MINMAXINFO);
                    let style = GetWindowLongW(h, GWL_STYLE) as u32;
                    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
                    let (x, y) = outer(
                        (self.spec.min_w, self.spec.min_h),
                        style,
                        ex,
                        self.dpi.get(),
                    );
                    info.ptMinTrackSize = POINT { x, y };
                }
                WM_DPICHANGED => {
                    self.dpi.set((wp & 0xffff) as _);
                    let new = &*(lp as *const RECT);
                    SetWindowPos(
                        h,
                        null_mut(),
                        new.left,
                        new.top,
                        new.right - new.left,
                        new.bottom - new.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    self.repaint();
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DISPLAYCHANGE => {
                    self.motion.set(!reduced_motion());
                    if let Ok(mut state) = self.data.try_borrow_mut() {
                        state.cadence = frames::Cadence::default();
                    }
                    self.notify(Event::SystemChanged);
                }
                WM_ACTIVATE => {
                    let on = wp & 0xffff != WA_INACTIVE as usize;
                    if !on {
                        self.cancel_press();
                    }
                    if self.active.replace(on) != on {
                        self.notify(Event::Activated(on));
                    }
                    return None;
                }
                WM_TIMER => {
                    KillTimer(h, wp);
                    match wp {
                        REPAINT => {
                            self.animation.set(None);
                            self.repaint();
                        }
                        HINT => {
                            self.tip.set(true);
                            self.repaint();
                        }
                        tag if tag >= USER_TIMER => self.notify(Event::Timer(tag - USER_TIMER)),
                        _ => {}
                    }
                }
                REQUEST_PAINT | IMAGE_READY => self.repaint(),
                SHOW_MAIN
                    if self.spec.tray
                        && self.spec.accept_activation
                        && wp == std::process::id() as usize =>
                {
                    self.show_self()
                }
                WAKE => {
                    while let Ok(message) = self.rx.try_recv() {
                        self.notify(Event::Message(message));
                    }
                }
                WM_LBUTTONDOWN => self.mouse_down(lp),
                WM_MOUSEMOVE => self.mouse_move(lp),
                WM_LBUTTONUP => self.mouse_up(lp),
                MOUSE_LEAVE => self.mouse_leave(),
                WM_MOUSEWHEEL => self.wheel(wp, lp),
                WM_CAPTURECHANGED => self.cancel_press(),
                WM_SYSKEYDOWN
                    if matches!(wp as u16, VK_UP | VK_DOWN)
                        && self.view.try_borrow().is_ok_and(|v| v.capture_alt_arrows()) =>
                {
                    self.key(wp as u32, lp, false)
                }
                WM_KEYDOWN | WM_KEYUP => self.key(wp as u32, lp, msg == WM_KEYUP),
                WM_CHAR if wp >= 32 => {
                    if let Some(c) = char::from_u32(wp as u32) {
                        self.notify(Event::Character(c));
                    }
                }
                WM_COMMAND if wp >> 16 == EN_CHANGE as usize => self.edit_changed(lp as HWND),
                WM_CTLCOLOREDIT => return self.edit_color(wp as HDC, lp as HWND),
                WM_SETCURSOR if (lp as u32 & 65535) == HTCLIENT => {
                    self.cursor();
                    return Some(1);
                }
                TRAY if self.spec.tray && wp == 1 => self.icon_event(lp as u32),
                x if x == self.taskbar && self.spec.tray && x != 0 => self.icon_add(),
                _ => return None,
            }
        }
        Some(0)
    }
}
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let result = catch_unwind(AssertUnwindSafe(|| {
        find(hwnd).and_then(|w| w.route(msg, wp, lp))
    }));
    match result {
        Ok(Some(v)) => v,
        Ok(None) => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        Err(_) => {
            // Unwinding through USER32 is forbidden. This fails closed,
            // including if the visible power prompt could not be drawn.
            unsafe {
                PostQuitMessage(1);
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_launch_posts_once_when_the_first_window_is_ready() {
        for ready_at in [1, 2, 6, 10, 100] {
            let mut probes = 0;
            let elapsed = Cell::new(std::time::Duration::ZERO);
            request_activation(
                || {
                    probes += 1;
                    probes >= ready_at
                },
                |delay| elapsed.set(elapsed.get() + delay),
            );
            assert_eq!(probes, ready_at.min(10));
            assert_eq!(elapsed.get().is_zero(), ready_at == 1);
            assert!(elapsed.get().as_secs_f32() < 5.);
        }
    }
}
