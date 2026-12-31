//! Shared, DIP-based controls. Menus, prompts and drawers use separate input
//! scopes. The scrim is hit-tested and never redispatches to the underlying tab.
use super::*;
#[derive(Default, Debug, Clone)]
pub struct Scroll {
    pub offset: f32,
    pub limit: f32,
    scale: f32,
    start: f32,
}
impl Scroll {
    pub fn wheel(&mut self, lines: f32) {
        self.offset = (self.offset - lines * 62.).clamp(0., self.limit);
    }
    pub fn drag(&mut self, phase: DragPhase, dy: f32) {
        if phase == DragPhase::Begin {
            self.start = self.offset;
        }
        self.offset = if phase == DragPhase::Cancel {
            self.start
        } else {
            self.start + dy * self.scale
        }
        .clamp(0., self.limit);
    }
    pub fn fit(&mut self, viewport: f32, content: f32) {
        self.limit = (content - viewport).max(0.);
        self.offset = self.offset.min(self.limit);
    }
    pub fn bar(&mut self, ui: &mut Ui, id: &str, area: Rect) {
        if self.limit < 0.5 || area.h < 20. {
            return;
        }
        let track = area.end(15.).pad(0., 4.);
        let thumb = (track.h * area.h / (area.h + self.limit))
            .max(24.)
            .min(track.h - 1.);
        self.scale = self.limit / (track.h - thumb);
        let y = track.y + self.offset / self.scale;
        let hot = ui.hovered(id) || ui.pressed(id);
        let zone = r(track.x, y, track.w, thumb);
        ui.drag(id, zone, Cursor::Normal);
        ui.fill(
            zone.pad(if hot { 2.5 } else { 3.5 }, 0.),
            5.,
            if hot { ui.p.strong_outline } else { ui.p.track },
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    Dismiss,
    Hide,
    Quit,
    Restart,
    Page(Page),
}
pub enum Confirm {
    Info,
    Wake,
    ResetPresets,
    Retention(u32),
    Delete(ScheduleEntry),
    Clear,
    LeaveSchedule(Intent),
    LeaveStudio(Intent),
    SavePower(Schedule),
    Grant(uuid::Uuid, tt_automation::AutomationOptions),
}
pub struct Dialog {
    pub title: String,
    pub description: String,
    pub choices: Vec<(String, Button)>,
    pub action: Confirm,
    pub(super) standby: Option<settings::StandbyOption>,
    pub scroll: Scroll,
}
impl Dialog {
    pub fn new(
        l: &Locale,
        title: &str,
        description: String,
        choices: &[(&str, Button)],
        action: Confirm,
    ) -> Self {
        Self {
            title: l.t(title),
            description,
            choices: choices
                .iter()
                .map(|(text, style)| (l.t(text), *style))
                .collect(),
            action,
            standby: None,
            scroll: Scroll::default(),
        }
    }
    pub fn info(l: &Locale, title: &str, description: &str) -> Self {
        Self::new(
            l,
            title,
            description.into(),
            &[("Close", Button::Primary)],
            Confirm::Info,
        )
    }
    pub fn unsaved(l: &Locale, studio: bool, intent: Intent) -> Self {
        if studio {
            Self::new(
                l,
                "UnsavedTitle",
                l.t("UnsavedBody"),
                &[
                    ("KeepEditing", Button::Text),
                    ("DiscardChanges", Button::Danger),
                    ("SaveApply", Button::Primary),
                ],
                Confirm::LeaveStudio(intent),
            )
        } else {
            Self::new(
                l,
                "UnsavedTitle",
                l.t("DiscardScheduleBody"),
                &[
                    ("KeepEditing", Button::Primary),
                    ("DiscardChanges", Button::Danger),
                ],
                Confirm::LeaveSchedule(intent),
            )
        }
    }
    pub fn paint(&mut self, ui: &mut Ui) {
        ui.modal();
        ui.cover("dialog.dismiss", ui.bounds());
        ui.fill(ui.bounds(), 0., ui.p.scrim);
        let w = (ui.w - 28.).min(562.);
        let inner = w - 48.;
        let widths = self
            .choices
            .iter()
            .map(|(s, _)| (ui.width(s, 14.) + 42.).max(82.))
            .collect::<Vec<_>>();
        let bw = widths.iter().sum::<f32>() + 8. * (widths.len() - 1) as f32;
        let stack = bw > inner;
        let footer = if stack {
            50. * widths.len() as f32
        } else {
            50.
        };
        let title_h = ui.measure(&self.title, 21., inner - 38.).1.max(34.);
        let body_width = inner - 14.;
        let text_h = ui.measure(&self.description, 14., body_width).1 + 6.;
        let standby_h = self.standby.as_ref().map_or(0., |s| {
            settings::joined_height(ui, &s.title, &s.description, body_width, 70.)
        });
        let content = text_h + standby_h;
        let height = (content + footer + title_h + 82.).min(ui.h - 26.);
        let card = ui.bounds().mid(w, height);
        ui.fill(card, 26., ui.p.surface);
        ui.outline(card, 26., ui.p.outline, 1.);
        ui.cover("", card);
        ui.wrap(
            r(card.x + 24., card.y + 20., inner - 38., title_h),
            &self.title,
            21.,
            ui.p.ink,
        );
        ui.icon_button(
            "dialog.close",
            r(card.right() - 54., card.y + 18., 36., 36.),
            "Close",
            ui.t("Close"),
        );
        let body = r(
            card.x + 24.,
            card.y + 36. + title_h,
            inner,
            height - 70. - footer - title_h,
        );
        self.scroll.fit(body.h, content);
        ui.wheel("dialog", card);
        ui.clip(body);
        ui.wrap(
            r(body.x, body.y - self.scroll.offset, body_width, text_h),
            &self.description,
            14.,
            ui.p.muted,
        );
        if let Some(s) = &self.standby {
            let row = r(
                body.x,
                body.y + text_h - self.scroll.offset,
                body_width,
                standby_h,
            );
            settings::joined_text(ui, row.cut(70.), &s.title, &s.description);
            ui.toggle("dialog.modern", row.end(49.).mid(49., 38.), s.on, true);
        }
        ui.unclip();
        self.scroll.bar(ui, "dialog.scroll", body);
        let mut x = if stack {
            card.x + 24.
        } else {
            card.right() - 24. - bw
        };
        let mut y = card.bottom() - footer - 16.;
        for (i, (label, kind)) in self.choices.iter().enumerate() {
            let w = if stack { inner } else { widths[i] };
            ui.button(&format!("dialog.{i}"), r(x, y, w, 42.), label, "", *kind);
            if stack {
                y += 50.
            } else {
                x += w + 8.;
            }
        }
    }
}

pub struct Notice {
    pub text: String,
    pub undo: Option<Schedule>,
    pub since: f64,
}
impl Notice {
    pub fn paint(&self, ui: &mut Ui, stage: Rect) {
        let t = (ui.now - self.since) as f32;
        let progress = if ui.motion { ease(t / 0.18) } else { 1. };
        if progress < 1. {
            ui.animate();
        }
        let undo = self.undo.is_some();
        let w = (stage.w - 30.)
            .min((ui.width(&self.text, 14.) + if undo { 192. } else { 88. }).max(275.));
        let rect = stage.last(92.).mid(w, 56.).shift(0., 24. * (1. - progress));
        ui.fill(rect, 17., ui.p.ink);
        ui.cover("", rect);
        ui.label(
            rect.skip(18.).cut(if undo { 162. } else { 50. }),
            &self.text,
            14.,
            ui.p.surface,
        );
        if undo {
            let b = rect.end(144.).left(92.).pad(0., 6.);
            ui.hit("notice.undo", b);
            ui.state("notice.undo", b, 22.);
            ui.text(b, ui.t("Undo"), 14., ui.p.surface, 600, Align::Center);
        }
        let x = rect.end(54.).mid(38., 38.);
        ui.hit("notice.close", x);
        ui.state("notice.close", x, 19.);
        ui.icon(x.mid(19., 19.), "Close", ui.p.surface);
    }
}

pub struct Menu {
    pub key: String,
    pub items: Vec<(String, String)>,
    pub selected: String,
    pub cursor: usize,
    pub scroll: Scroll,
    pub since: f64,
}
impl Menu {
    pub fn new(key: &str, items: Vec<(String, String)>, selected: String, now: f64) -> Self {
        let cursor = items
            .iter()
            .position(|(id, _)| *id == selected)
            .unwrap_or(0);
        Self {
            key: key.to_owned(),
            items,
            selected,
            cursor,
            scroll: Default::default(),
            since: now,
        }
    }
    pub fn step(&mut self, forward: bool) {
        let n = self.items.len();
        if n > 0 {
            self.cursor = (self.cursor + if forward { 1 } else { n - 1 }) % n;
        }
        self.reveal_cursor();
    }
    fn reveal_cursor(&mut self) {
        let y = self.cursor as f32 * 41.;
        let h = self.items.len() as f32 * 41. - self.scroll.limit;
        self.scroll.offset = self
            .scroll
            .offset
            .min(y)
            .max(y + 41. - h)
            .clamp(0., self.scroll.limit);
    }
    pub fn paint(&mut self, ui: &mut Ui, anchor: Rect) {
        ui.modal();
        ui.cover("menu.dismiss", ui.bounds());
        let width = self
            .items
            .iter()
            .map(|(_, s)| ui.width(s, 14.) + 76.)
            .fold(192f32, f32::max)
            .min(ui.w - 26.);
        let content = self.items.len() as f32 * 41.;
        let h = (content + 14.).min(490.).min(ui.h - 28.);
        let x = (anchor.right() - width).clamp(12., ui.w - width - 12.);
        let y = if anchor.bottom() + h + 8. < ui.h {
            anchor.bottom() + 4.
        } else if anchor.y >= h + 16. {
            anchor.y - h - 4.
        } else {
            (ui.h - h) * 0.5
        };
        let t = if ui.motion {
            ease((ui.now - self.since) as f32 / 0.15)
        } else {
            1.
        };
        if t < 1. {
            ui.animate();
        }
        let card = r(x, y - 6. * (1. - t), width, h);
        for i in 1..5 {
            ui.fill(
                card.inset(-i as f32).shift(0., 2.),
                17. + i as f32,
                0x07001331,
            );
        }
        ui.fill(card, 17., ui.p.surface);
        ui.outline(card, 17., ui.p.outline, 1.);
        ui.cover("", card);
        ui.wheel("menu", card);
        let inner = card.inset(7.);
        let old_limit = self.scroll.limit;
        self.scroll.fit(inner.h, content);
        if old_limit != self.scroll.limit {
            self.reveal_cursor();
        }
        ui.clip(inner);
        for (i, (id, name)) in self.items.iter().enumerate() {
            let y = inner.y + i as f32 * 41. - self.scroll.offset;
            let row = r(
                inner.x,
                y,
                inner.w - if self.scroll.limit > 0. { 12. } else { 0. },
                40.,
            );
            let hit = format!("menu.item.{i}");
            ui.hit(&hit, row);
            if *id == self.selected {
                ui.fill(row, 13., ui.p.primary_soft);
                ui.icon(row.end(36.).mid(17., 17.), "Check", ui.p.primary);
            } else if i == self.cursor {
                ui.fill(row, 13., ui.p.subtle);
            }
            ui.state(&hit, row, 13.);
            ui.label(row.skip(14.).cut(32.), name, 14., ui.p.ink);
        }
        ui.unclip();
        self.scroll.bar(ui, "menu.scroll", card.inset(3.));
    }
}

pub fn chip(ui: &mut Ui, id: &str, area: Rect, label: &str, icon: &str) {
    ui.fill(area, area.h * 0.5, ui.p.subtle);
    ui.hit(id, area);
    ui.state(id, area, area.h * 0.5);
    let mut left = 16.;
    if !icon.is_empty() {
        ui.icon(area.left(48.).mid(20., 20.), icon, ui.p.ink);
        left = 42.;
    }
    ui.label(area.skip(left).cut(32.), label, 14., ui.p.ink);
    ui.icon(area.end(36.).mid(14., 14.), "Down", ui.p.muted);
}

pub fn section(ui: &mut Ui, rect: Rect, label: &str) {
    ui.text(rect, label, 18., ui.p.primary, 600, Align::Start);
}

pub fn segment(ui: &mut Ui, id: &str, rect: Rect, items: &[String], chosen: usize) {
    let inner = rect.inset(3.);
    ui.fill(rect, rect.h / 2., ui.p.subtle);
    let col = inner.w / items.len() as f32;
    for (i, name) in items.iter().enumerate() {
        let b = r(inner.x + col * i as f32, inner.y, col, inner.h);
        let k = format!("{id}.{i}");
        ui.hit(&k, b);
        let on = chosen == i;
        if on {
            ui.fill(b, b.h / 2., ui.p.primary_soft);
        }
        ui.state(&k, b, b.h / 2.);
        ui.text(
            b.pad(3., 0.),
            name,
            14.,
            if on { ui.p.on_soft } else { ui.p.ink },
            if on { 600 } else { 400 },
            Align::Center,
        );
    }
}
