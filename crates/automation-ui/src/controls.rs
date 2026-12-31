use super::*;

pub(super) const GAP: f32 = 8.;
const TRACK: f32 = 13.;
pub(super) const BUTTON_H: f32 = 40.;

/// A page always keeps a footer. Explanations and errors take only as much
/// height as they need, so the scroll area remains usable at high DPI.
pub(super) struct Page {
    pub body: Rect,
    pub footer: Rect,
}
impl Page {
    pub fn draw(ui: &mut Ui, title: &str, back: bool, error: &str) -> Self {
        let margin = if ui.w < 530. || ui.h < 470. { 14. } else { 22. };
        let panel = ui.bounds().inset(margin);
        let heading = panel.skip(if back { 52. } else { 0. });
        let width = ui.width(title, 22.) * 1.08;
        let size = 22. * (heading.w / width.max(1.)).min(1.);
        let head_h = if size >= 18. {
            ui.text(heading.top(40.), title, size, ui.p.ink, 600, Align::Start);
            40.
        } else {
            // Confirmation titles contain the operation being approved. Never
            // elide it on narrow screens or in languages with longer words.
            ui.paragraph(heading, title, 18., ui.p.ink).max(40.)
        };
        if back {
            ui.icon_button(
                "PresetBack",
                panel.top(40.).left(40.),
                "Back",
                ui.t("Adv.List"),
            );
        }
        let footer = panel.last(BUTTON_H);
        let mut bottom = footer.y - 12.;
        if !error.is_empty() {
            let h = lines(ui, error, panel.w, 13.).min((panel.h - 192.).max(44.));
            bottom -= h;
            ui.wrap(r(panel.x, bottom, panel.w, h), error, 13., ui.p.danger);
            bottom -= 8.;
        }
        let top = panel.y + head_h + 12.;
        Self {
            body: r(panel.x, top, panel.w, (bottom - top).max(0.)),
            footer,
        }
    }
}

pub(super) fn lines(ui: &Ui, text: &str, width: f32, size: f32) -> f32 {
    ui.measure(text, size, width.max(1.)).1.ceil() + 3.
}
pub(super) fn button_width(ui: &Ui, text: &str, icon: bool) -> f32 {
    (ui.width(text, 14.) + if icon { 57. } else { 34. }).max(86.)
}

pub(super) fn button(
    ui: &mut Ui,
    area: Rect,
    id: &str,
    key: &str,
    icon: &str,
    style: Button,
) -> f32 {
    let label = ui.t(key);
    let width = button_width(ui, &label, !icon.is_empty()).min(area.w);
    let short = !icon.is_empty() && ui.width(&label, 14.) + 42. > width;
    ui.button(
        id,
        area.left(width),
        if short { "" } else { &label },
        icon,
        style,
    );
    if short || style == Button::Disabled {
        ui.tip(id, label);
    }
    width
}

pub(super) fn actions(ui: &mut Ui, area: Rect, cancel: &str, save: &str, key: &str, style: Button) {
    let accept = ui.t(key);
    let reject = ui.t("Cancel");
    let w = button_width(ui, &reject, false).min(area.w * 0.36);
    let primary_w = button_width(ui, &accept, false).min(area.w - w - GAP);
    ui.button(
        cancel,
        area.cut(primary_w + GAP).end(w),
        reject,
        "",
        Button::Plain,
    );
    ui.button(save, area.end(primary_w), accept, "", style);
}
pub(super) fn card(ui: &mut Ui, rect: Rect, active: bool) {
    ui.fill(
        rect,
        17.,
        if active {
            ui.p.primary_soft
        } else {
            ui.p.surface
        },
    );
    ui.outline(
        rect.inset(0.5),
        16.5,
        if active { ui.p.primary } else { ui.p.outline },
        1.,
    );
}
pub(super) fn note_height(ui: &Ui, width: f32, message: &str) -> f32 {
    lines(ui, message, width - 26., 13.) + 22.
}
pub(super) fn note(ui: &mut Ui, area: Rect, message: &str, warning: bool) {
    let (fill, ink) = if warning {
        (ui.p.warning_soft, ui.p.warning)
    } else {
        (ui.p.primary_soft, ui.p.on_soft)
    };
    ui.fill(area, 15., fill);
    ui.wrap(area.pad(13., 11.), message, 13., ink);
}

#[derive(Default, Clone)]
pub(super) struct Scroll {
    pub offset: f32,
    pub viewport: Rect,
    limit: f32,
    track: f32,
    drag_start: f32,
}
impl Scroll {
    pub fn content(rect: Rect) -> Rect {
        rect.cut(TRACK)
    }
    /// Keep a requested row visible after an insertion, move or edit.
    pub fn begin(
        &mut self,
        ui: &mut Ui,
        viewport: Rect,
        height: f32,
        reveal: Option<(f32, f32)>,
    ) -> Rect {
        self.viewport = viewport;
        self.limit = (height - viewport.h).max(0.);
        if let Some((y, h)) = reveal {
            self.offset = self.offset.max(y + h - viewport.h).min(y);
        }
        self.offset = self.offset.clamp(0., self.limit);
        ui.wheel("Scroll", viewport);
        ui.clip(viewport);
        Self::content(viewport).shift(0., -self.offset).top(height)
    }
    pub fn end(&mut self, ui: &mut Ui) {
        ui.unclip();
        if self.limit <= 0. || self.viewport.h <= 0. {
            return;
        }
        let gutter = self.viewport.end(TRACK);
        let handle_h = (gutter.h * gutter.h / (gutter.h + self.limit))
            .max(26.)
            .min(gutter.h);
        self.track = gutter.h - handle_h;
        let handle = gutter
            .top(handle_h)
            .shift(0., self.offset / self.limit * self.track);
        let hot = ui.hovered("ScrollBar") || ui.pressed("ScrollBar");
        ui.drag("ScrollBar", handle, Cursor::Hand);
        ui.fill(
            handle.end(if hot { 7. } else { 5. }),
            3.5,
            if hot {
                ui.p.primary
            } else {
                ui.p.strong_outline
            },
        );
    }
    pub fn scroll_by(&mut self, delta: f32) {
        self.offset = (self.offset + delta).clamp(0., self.limit);
    }
    pub fn event(&mut self, e: &Event) -> bool {
        match e {
            Event::Wheel(id, delta) if id == "Scroll" => self.scroll_by(-delta * 56.),
            Event::Drag(id, phase, start, current) if id == "ScrollBar" => match phase {
                DragPhase::Begin => self.drag_start = self.offset,
                DragPhase::Cancel => self.offset = self.drag_start,
                _ => {
                    self.offset = (self.drag_start
                        + (current.y - start.y) * self.limit / self.track.max(1.))
                    .clamp(0., self.limit)
                }
            },
            Event::Key(k) if k.code == 33 => self.scroll_by(-self.viewport.h * 0.85),
            Event::Key(k) if k.code == 34 => self.scroll_by(self.viewport.h * 0.85),
            _ => return false,
        }
        true
    }
}

/// Confirmation replies carry the exact immutable operation that was shown.
/// Cancelling or closing leaves the caller's draft untouched.
pub(super) fn confirm<A: Send + 'static>(
    ctx: &mut Context,
    style: &Style,
    title: &str,
    body: String,
    key: &str,
    danger: bool,
    operation: A,
) {
    let heading = style.lang.t(title);
    ctx.open(
        WindowSpec::new(&heading, 490., 268.).min(340., 240.),
        Confirmation {
            style: style.clone(),
            heading,
            body,
            accept: key.to_string(),
            danger,
            operation: Some(operation),
            scroll: Scroll::default(),
        },
    );
}

struct Confirmation<A> {
    style: Style,
    heading: String,
    body: String,
    accept: String,
    danger: bool,
    operation: Option<A>,
    scroll: Scroll,
}
impl<A: Send + 'static> View for Confirmation<A> {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        let Page { body, footer } = Page::draw(ui, &self.heading, false, "");
        let h = lines(ui, &self.body, Scroll::content(body).w, 14.);
        let text = self.scroll.begin(ui, body, h, None);
        ui.wrap(text, &self.body, 14., ui.p.ink);
        self.scroll.end(ui);
        actions(
            ui,
            footer,
            "Cancel",
            "Confirm",
            &self.accept,
            if self.danger {
                Button::Danger
            } else {
                Button::Primary
            },
        );
    }
    fn event(&mut self, ctx: &mut Context, e: Event) -> Result<()> {
        if self.scroll.event(&e) {
            return Ok(());
        }
        match e {
            Event::Opened => ctx.focus("Cancel"),
            Event::Click(id) if id == "Confirm" => {
                if let Some(a) = self.operation.take() {
                    ctx.reply(a);
                }
                ctx.request_close();
            }
            Event::Key(k) if k.code == 27 => self.cancel(ctx),
            Event::Click(id) if id == "Cancel" => self.cancel(ctx),
            Event::Close | Event::EndSession => self.operation = None,
            _ => {}
        }
        Ok(())
    }
}

impl<A> Confirmation<A> {
    fn cancel(&mut self, ctx: &mut Context) {
        self.operation = None;
        ctx.request_close();
    }
}

#[cfg(test)]
mod tests;

/// Move only a tool window belonging to this GUI thread. Input points are in
/// the moving client's DIPs, so each update uses the current screen bounds.
pub(super) fn move_toolbar(ctx: &Context, rtl: bool, start: Point, point: Point) {
    use windows_sys::Win32::{
        Foundation::RECT,
        System::Threading::GetCurrentThreadId,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    };
    if ctx.hwnd == 0 {
        return;
    }
    unsafe {
        let hwnd = ctx.hwnd as _;
        let mut rc = RECT::default();
        if GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) != GetCurrentThreadId()
            || GetWindowRect(hwnd, &mut rc) == 0
        {
            return;
        }
        let scale = GetDpiForWindow(hwnd) as f32 / 96.;
        let dx = (point.x - start.x) * scale * if rtl { -1. } else { 1. };
        let dy = (point.y - start.y) * scale;
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            rc.left.saturating_add(dx.round() as i32),
            rc.top.saturating_add(dy.round() as i32),
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

pub(super) fn keep_visible(ctx: &Context) {
    use windows_sys::Win32::{
        Foundation::RECT, Graphics::Gdi::*, System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::*,
    };
    if ctx.hwnd == 0 {
        return;
    }
    unsafe {
        let hwnd = ctx.hwnd as _;
        let mut rc = RECT::default();
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) != GetCurrentThreadId()
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &mut rc) == 0
            || GetMonitorInfoW(MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
        {
            return;
        }
        let work = monitor.rcWork;
        let x = rc.left.clamp(
            work.left,
            (work.right - (rc.right - rc.left)).max(work.left),
        );
        let y = rc
            .top
            .clamp(work.top, (work.bottom - (rc.bottom - rc.top)).max(work.top));
        if x != rc.left || y != rc.top {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}
