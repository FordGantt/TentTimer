//! HWNDs belong to the message-loop thread. A worker may only queue messages
//! through a weak lifetime-bound endpoint, never pass native pointers by message.
use crate::{Point, Style, Ui};
use anyhow::Result;
use std::{any::Any, sync::mpsc, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragPhase {
    Begin,
    Move,
    End,
    Cancel,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct Key {
    pub code: u32,
    pub repeat: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}
impl Key {
    pub fn is(&self, c: char) -> bool {
        self.code == c.to_ascii_uppercase() as u32
    }
    /// A single Ctrl+key command. AltGr is reported as Ctrl+Alt by Windows.
    pub fn shortcut(&self, c: char) -> bool {
        self.ctrl && !self.alt && !self.shift && !self.repeat && self.is(c)
    }
}
/// One frame-local decode failure. The default canvas remains usable.
pub struct WallpaperFailure;

pub enum Event {
    Opened,
    Close,
    Activated(bool),
    Visible(bool),
    Resized,
    Click(String),
    Change(String, String),
    Focus(String),
    Wheel(String, f32),
    Drag(String, DragPhase, Point, Point),
    Key(Key),
    KeyUp(u32),
    Character(char),
    Timer(usize),
    FileDrop(std::path::PathBuf),
    Message(Box<dyn Any + Send>),
    SystemChanged,
    EndSession,
}
pub enum TrayEntry {
    Open(String),
    Action(String, String),
    Separator,
    Quit(String),
}

#[derive(Clone, Debug)]
pub struct WindowSpec {
    pub title: String,
    pub w: f32,
    pub h: f32,
    pub min_w: f32,
    pub min_h: f32,
    pub resize: bool,
    pub frameless: bool,
    pub topmost: bool,
    pub modal: bool,
    pub visible: bool,
    pub tray: bool,
    pub accept_activation: bool,
    pub tool: bool,
    pub no_activate: bool,
    pub initially_inactive: bool,
}
impl WindowSpec {
    pub fn new(title: impl Into<String>, w: f32, h: f32) -> Self {
        Self {
            title: title.into(),
            w,
            h,
            min_w: w.min(380.),
            min_h: h.min(360.),
            resize: true,
            frameless: false,
            topmost: false,
            modal: true,
            visible: true,
            tray: false,
            accept_activation: false,
            tool: false,
            no_activate: false,
            initially_inactive: false,
        }
    }
    pub fn min(mut self, w: f32, h: f32) -> Self {
        self.min_w = w;
        self.min_h = h;
        self
    }
    pub fn topmost(mut self) -> Self {
        self.topmost = true;
        self
    }
    pub fn no_activate(mut self) -> Self {
        self.no_activate = true;
        self
    }
    pub fn show_inactive(mut self) -> Self {
        self.initially_inactive = true;
        self
    }
    /// Borderless fixed dialog with its own close control. Reserve its
    /// non-interactive heading via Ui::caption for native drag handling.
    pub fn frameless(mut self) -> Self {
        self.frameless = true;
        self.fixed()
    }
    pub fn fixed(mut self) -> Self {
        self.resize = false;
        self
    }
    pub fn modeless(mut self) -> Self {
        self.modal = false;
        self
    }
}

pub trait View: 'static {
    fn style(&self) -> Style;
    fn draw(&mut self, ui: &mut Ui);
    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()>;
    fn capture_key(&self, _key: Key, _now: f64) -> bool {
        false
    }
    fn capture_alt_arrows(&self) -> bool {
        false
    }
    fn tray_tip(&self) -> String {
        "TentTimer".into()
    }
    fn tray_menu(&self) -> Vec<TrayEntry> {
        vec![]
    }
}

pub(crate) const WAKE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 33;
#[derive(Clone)]
pub struct Messenger {
    pub(crate) id: isize,
    pub(crate) tx: mpsc::Sender<Box<dyn Any + Send>>,
}
impl Messenger {
    pub fn send(&self, msg: impl Any + Send) -> bool {
        if self.tx.send(Box::new(msg)).is_err() {
            return false;
        }
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(self.id as _, WAKE, 0, 0) != 0
        }
    }
}

pub(crate) enum Effect {
    Open(WindowSpec, Box<dyn View>),
    Close,
    Hide,
    Show,
    Focus(String, bool),
    Timer(usize, Option<Duration>),
    Title(String),
    RefreshTray,
    Dialog(String, String),
    Beep,
}
pub struct Context {
    pub hwnd: isize,
    pub parent: Option<Messenger>,
    pub owner: Option<isize>,
    pub width: f32,
    pub height: f32,
    pub active: bool,
    pub visible: bool,
    pub motion: bool,
    pub now: f64,
    pub focused: String,
    pub(crate) actions: Vec<Effect>,
    pub(crate) messenger: Messenger,
    pub(crate) keep: bool,
    pub(crate) dirty: bool,
}
impl Context {
    pub fn sender(&self) -> Messenger {
        self.messenger.clone()
    }
    pub fn reply(&self, msg: impl Any + Send) {
        if let Some(p) = &self.parent {
            p.send(msg);
        }
    }
    pub fn open(&mut self, options: WindowSpec, view: impl View) {
        self.actions.push(Effect::Open(options, Box::new(view)));
    }
    pub fn request_close(&mut self) {
        self.actions.push(Effect::Close);
    }
    pub fn prevent_close(&mut self) {
        self.keep = true;
    }
    pub fn hide(&mut self) {
        self.actions.push(Effect::Hide);
    }
    pub fn show(&mut self) {
        self.actions.push(Effect::Show);
    }
    pub fn focus(&mut self, id: impl Into<String>) {
        self.actions.push(Effect::Focus(id.into(), false));
    }
    pub fn focus_select_all(&mut self, id: impl Into<String>) {
        self.actions.push(Effect::Focus(id.into(), true));
    }
    pub fn after(&mut self, id: usize, millis: u64) {
        self.actions
            .push(Effect::Timer(id, Some(Duration::from_millis(millis))));
    }
    pub fn cancel_timer(&mut self, id: usize) {
        self.actions.push(Effect::Timer(id, None));
    }
    pub fn refresh_tray(&mut self) {
        self.actions.push(Effect::RefreshTray);
    }
    pub fn title(&mut self, s: impl Into<String>) {
        self.actions.push(Effect::Title(s.into()));
    }
    pub fn error(&mut self, s: impl Into<String>) {
        self.actions
            .push(Effect::Dialog("TentTimer".into(), s.into()));
    }
    pub fn beep(&mut self) {
        self.actions.push(Effect::Beep);
    }
    pub fn repaint(&mut self) {
        self.dirty = true;
    }
    pub fn skip_paint(&mut self) {
        self.dirty = false;
    }
}
