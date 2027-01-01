//! Paint commands and input regions share the same clipped, floating-point DIP
//! rectangles. Only the host converts client pixels to DIPs, once, per event.
use crate::{Color, DARK, LIGHT, Locale, Palette, SPACE, mix, opacity};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use windows_numerics::Matrix3x2;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
pub const fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub const fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn cx(self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn center(self) -> Point {
        pt(self.cx(), self.cy())
    }
    pub fn inset(self, n: f32) -> Self {
        self.pad(n, n)
    }
    pub fn pad(self, dx: f32, dy: f32) -> Self {
        r(
            self.x + dx,
            self.y + dy,
            (self.w - 2. * dx).max(0.),
            (self.h - 2. * dy).max(0.),
        )
    }
    pub fn shift(self, x: f32, y: f32) -> Self {
        r(self.x + x, self.y + y, self.w, self.h)
    }
    pub fn left(self, n: f32) -> Self {
        r(self.x, self.y, n, self.h)
    }
    pub fn end(self, n: f32) -> Self {
        r(self.right() - n, self.y, n, self.h)
    }
    pub fn top(self, n: f32) -> Self {
        r(self.x, self.y, self.w, n)
    }
    pub fn last(self, n: f32) -> Self {
        r(self.x, self.bottom() - n, self.w, n)
    }
    pub fn skip(self, dx: f32) -> Self {
        r(self.x + dx, self.y, (self.w - dx).max(0.), self.h)
    }
    pub fn cut(self, dx: f32) -> Self {
        self.left((self.w - dx).max(0.))
    }
    pub fn mid(self, w: f32, h: f32) -> Self {
        r(self.cx() - w * 0.5, self.cy() - h * 0.5, w, h)
    }
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    pub fn intersect(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        r(
            x,
            y,
            (self.right().min(other.right()) - x).max(0.),
            (self.bottom().min(other.bottom()) - y).max(0.),
        )
    }
    pub fn empty(self) -> bool {
        self.w <= 0. || self.h <= 0.
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    Space,
}
impl Theme {
    pub fn palette(self) -> Palette {
        match self {
            Self::Light => LIGHT,
            Self::Dark => DARK,
            Self::Space => SPACE,
        }
    }
}
#[derive(Clone)]
pub struct Style {
    pub theme: Theme,
    pub lang: Locale,
}
impl Style {
    pub fn new(theme: Theme, lang: Locale) -> Self {
        Self { theme, lang }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Tonal,
    Text,
    Outline,
    Plain,
    Danger,
    Disabled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Normal,
    Hand,
    Edit,
    Move,
    SizeX,
    SizeY,
    SizeDown,
    SizeUp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Text,
    /// The ISO separator is bidirectionally neutral. Keep the year on
    /// the left even when the surrounding language is right-to-left.
    IsoDate,
    Number,
    Search,
    SearchWithSuffix(u8),
    Time,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
}
#[derive(Clone)]
pub struct Raster {
    pub w: u32,
    pub h: u32,
    pub pixels: Arc<[u8]>,
}
#[derive(Clone)]
pub struct Wallpaper {
    pub file: PathBuf,
    /// Changes only when a user explicitly selects a file, even at the same path.
    pub revision: u64,
    pub fit: Fit,
    pub opacity: f32,
    pub blur: f32,
    pub shade: f32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Gradient {
    Diagonal,
    Vertical,
    Radial,
}
#[derive(Clone)]
pub(crate) enum Draw {
    Fill(Rect, f32, Color),
    Outline(Rect, f32, Color, f32),
    Ellipse(Rect, Color, f32),
    Line(Point, Point, Color, f32),
    Gradient(Rect, f32, [Color; 3], Gradient),
    Stars(Rect, bool, f32),
    Text(Rect, String, f32, Color, u16, Align, bool, bool),
    Icon(Rect, String, Color),
    Logo(Rect),
    Raster(Rect, Raster),
    Wallpaper(Wallpaper),
    Clip(Rect),
    Unclip,
    Transform(Matrix3x2),
    ResetTransform,
}
#[derive(Clone, Debug)]
pub(crate) struct Hit {
    pub rect: Rect,
    pub id: String,
    pub cursor: Cursor,
    pub drag: bool,
    pub tab: bool,
    pub tip: String,
}
#[derive(Clone)]
pub(crate) struct Field {
    pub rect: Rect,
    pub id: String,
    pub text: String,
    pub kind: Input,
    pub size: f32,
    pub align: Align,
    pub max: u32,
}
#[derive(Default)]
pub(crate) struct Frame {
    pub cmds: Vec<Draw>,
    pub hits: Vec<Hit>,
    pub fields: Vec<Field>,
    pub wheels: Vec<(Rect, String)>,
    pub caption: Option<Rect>,
    pub next: Option<u32>,
    pub follow_display: bool,
    pub parallax: bool,
    pub focus_group: Option<usize>,
}
impl Frame {
    pub(crate) fn hit(&self, point: Point) -> Option<&Hit> {
        self.hits
            .iter()
            .rev()
            .find(|item| item.rect.contains(point))
    }
    pub(crate) fn field(&self, id: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.id == id)
    }
    pub(crate) fn wheel(&self, p: Point) -> Option<String> {
        self.wheels
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, id)| id.clone())
    }
}
#[derive(Default, Clone)]
pub(crate) struct InputState {
    pub pointer: Option<Point>,
    pub hover: String,
    pub down: String,
    pub focus: String,
    pub native: String,
    pub keyboard: bool,
    pub pressed_at: f64,
    pub press_point: Point,
}
#[derive(Default)]
pub(crate) struct Motion {
    tweens: HashMap<String, (f32, f32, f64, u64)>,
    frame: u64,
}
pub fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}
pub struct Ui<'a> {
    pub w: f32,
    pub h: f32,
    pub dpi: u32,
    pub now: f64,
    pub active: bool,
    pub motion: bool,
    pub p: Palette,
    pub l: Locale,
    pub theme: Theme,
    pub pointer: Option<Point>,
    pub(crate) frame: Frame,
    controls: &'a InputState,
    cache: &'a mut Motion,
    clipped: Vec<Rect>,
    passive: usize,
    transform: u32,
}

pub(crate) struct Surface {
    pub w: f32,
    pub h: f32,
    pub dpi: u32,
    pub now: f64,
    pub active: bool,
    pub motion: bool,
}
impl<'a> Ui<'a> {
    pub(crate) fn new(
        s: Surface,
        style: Style,
        controls: &'a InputState,
        cache: &'a mut Motion,
    ) -> Self {
        cache.frame = cache.frame.wrapping_add(1);
        if cache.frame % 60 == 0 {
            let frame = cache.frame;
            cache.tweens.retain(|_, v| frame.saturating_sub(v.3) < 60);
        }
        let pointer = controls.pointer.map(|mut p| {
            if style.lang.rtl {
                p.x = s.w - p.x;
            }
            p
        });
        Self {
            w: s.w,
            h: s.h,
            dpi: s.dpi,
            now: s.now,
            active: s.active,
            motion: s.motion,
            p: style.theme.palette(),
            theme: style.theme,
            l: style.lang,
            pointer,
            controls,
            cache,
            frame: Frame::default(),
            clipped: vec![r(0., 0., s.w, s.h)],
            passive: 0,
            transform: 0,
        }
    }
    pub fn bounds(&self) -> Rect {
        r(0., 0., self.w, self.h)
    }
    pub fn space(&self) -> bool {
        self.theme == Theme::Space
    }
    pub fn t(&self, key: &str) -> String {
        self.l.t(key)
    }
    pub fn fmt(&self, key: &str, values: &[&dyn std::fmt::Display]) -> String {
        self.l.format(key, values)
    }
    pub fn hovered(&self, id: &str) -> bool {
        self.passive == 0 && !id.is_empty() && self.controls.hover == id
    }
    pub fn pressed(&self, id: &str) -> bool {
        self.passive == 0 && !id.is_empty() && self.controls.down == id
    }
    pub fn focused(&self, id: &str) -> bool {
        self.passive == 0 && !id.is_empty() && self.controls.focus == id
    }
    pub fn repaint_in(&mut self, ms: u32) {
        self.frame.next = Some(self.frame.next.map_or(ms, |v| v.min(ms)));
    }
    pub fn animate(&mut self) {
        if self.motion && self.active {
            self.frame.follow_display = true;
        } else if self.motion {
            self.repaint_in(50);
        }
    }
    pub fn tween(&mut self, id: &str, goal: f32, seconds: f32) -> f32 {
        if !self.motion || seconds <= 0. {
            return goal;
        }
        let (start, end, at, stamp) = self.cache.tweens.entry(id.to_owned()).or_insert((
            goal,
            goal,
            self.now,
            self.cache.frame,
        ));
        let t = (self.now - *at) as f32 / seconds;
        let current = *start + (*end - *start) * ease(t);
        if self.cache.frame.saturating_sub(*stamp) > 1 {
            *start = goal;
            *end = goal;
            *at = self.now;
            *stamp = self.cache.frame;
            return goal;
        }
        *stamp = self.cache.frame;
        if *end != goal {
            *start = current;
            *end = goal;
            *at = self.now;
        }
        if *start != *end && self.now - *at < seconds as f64 {
            self.animate();
        }
        current
    }
    pub fn pulse(&self, age: f32) -> f32 {
        ((self.now - self.controls.pressed_at) as f32 / age).clamp(0., 1.)
    }
    fn physical_rect(&self, mut rect: Rect) -> Rect {
        if self.l.rtl {
            rect.x = self.w - rect.right();
        }
        rect
    }
    fn clip_rect(&self, rect: Rect) -> Rect {
        rect.intersect(*self.clipped.last().unwrap())
    }
    fn map(&self, rect: Rect) -> Rect {
        self.physical_rect(self.clip_rect(rect))
    }
    fn visible(&self, rect: Rect) -> bool {
        !rect.empty() && (self.transform != 0 || !self.clip_rect(rect).empty())
    }
    pub fn clip(&mut self, rect: Rect) {
        let next = self.clip_rect(rect);
        self.clipped.push(next);
        self.frame.cmds.push(Draw::Clip(self.physical_rect(next)));
    }
    pub fn unclip(&mut self) {
        if self.clipped.len() > 1 {
            self.clipped.pop();
            self.frame.cmds.push(Draw::Unclip);
        }
    }
    pub fn passive(&mut self) {
        self.passive += 1;
    }
    pub fn interactive(&mut self) {
        self.passive = self.passive.saturating_sub(1);
    }
    pub fn caption(&mut self, rect: Rect) {
        self.frame.caption = Some(self.map(rect));
    }
    pub fn modal(&mut self) {
        self.frame.caption = None;
        self.frame.hits.clear();
        self.frame.fields.clear();
        self.frame.wheels.clear();
        self.frame.focus_group = Some(0);
    }
    pub fn transform(&mut self, c: Point, scale: f32, radians: f32, dx: f32, dy: f32) {
        let (sin, cos) = radians.sin_cos();
        let a = cos * scale;
        let b = sin * scale;
        self.frame.cmds.push(Draw::Transform(Matrix3x2 {
            M11: a,
            M12: b,
            M21: -b,
            M22: a,
            M31: dx + c.x - a * c.x + b * c.y,
            M32: dy + c.y - b * c.x - a * c.y,
        }));
        self.transform += 1;
    }
    pub fn reset_transform(&mut self) {
        if self.transform > 0 {
            self.frame.cmds.push(Draw::ResetTransform);
            self.transform -= 1;
        }
    }
    pub fn fill(&mut self, rect: Rect, rad: f32, color: Color) {
        if self.visible(rect) {
            self.frame
                .cmds
                .push(Draw::Fill(self.physical_rect(rect), rad, color));
        }
    }
    pub fn outline(&mut self, rect: Rect, rad: f32, color: Color, width: f32) {
        if self.visible(rect) {
            self.frame
                .cmds
                .push(Draw::Outline(self.physical_rect(rect), rad, color, width))
        }
    }
    pub fn ellipse(&mut self, rect: Rect, color: Color, stroke: f32) {
        if self.visible(rect) {
            self.frame
                .cmds
                .push(Draw::Ellipse(self.physical_rect(rect), color, stroke))
        }
    }
    pub fn dot(&mut self, c: Point, radius: f32, color: Color) {
        self.ellipse(
            r(c.x - radius, c.y - radius, radius * 2., radius * 2.),
            color,
            0.,
        )
    }
    pub fn line(&mut self, mut a: Point, mut b: Point, color: Color, width: f32) {
        if self.l.rtl {
            a.x = self.w - a.x;
            b.x = self.w - b.x;
        }
        self.frame.cmds.push(Draw::Line(a, b, color, width));
    }
    pub fn rule(&mut self, x: f32, y: f32, w: f32) {
        self.line(pt(x, y), pt(x + w, y), self.p.outline, 1.)
    }
    pub fn gradient(&mut self, rect: Rect, rad: f32, colors: [Color; 3], direction: Gradient) {
        if self.visible(rect) {
            self.frame.cmds.push(Draw::Gradient(
                self.physical_rect(rect),
                rad,
                colors,
                direction,
            ));
        }
    }
    pub fn wallpaper(&mut self, settings: Wallpaper) {
        self.frame.cmds.push(Draw::Wallpaper(settings));
    }
    pub fn raster(&mut self, rect: Rect, image: Raster) {
        if self.visible(rect) {
            self.frame
                .cmds
                .push(Draw::Raster(self.physical_rect(rect), image));
        }
    }
    pub fn logo(&mut self, rect: Rect) {
        self.frame.cmds.push(Draw::Logo(self.physical_rect(rect)));
    }
    pub fn icon(&mut self, rect: Rect, name: &str, color: Color) {
        if !name.is_empty() && self.visible(rect) {
            self.frame.cmds.push(Draw::Icon(
                self.physical_rect(rect),
                name.trim_start_matches("Icon.").into(),
                color,
            ));
        }
    }
    pub fn text(
        &mut self,
        rect: Rect,
        text: impl Into<String>,
        size: f32,
        color: Color,
        weight: u16,
        align: Align,
    ) {
        if self.visible(rect) {
            self.frame.cmds.push(Draw::Text(
                self.physical_rect(rect),
                text.into(),
                size,
                color,
                weight,
                align,
                false,
                false,
            ))
        }
    }
    pub fn digits(
        &mut self,
        rect: Rect,
        text: impl Into<String>,
        size: f32,
        color: Color,
        weight: u16,
        align: Align,
    ) {
        if self.visible(rect) {
            self.frame.cmds.push(Draw::Text(
                self.physical_rect(rect),
                text.into(),
                size,
                color,
                weight,
                align,
                false,
                true,
            ))
        }
    }
    pub fn label(&mut self, rect: Rect, text: impl Into<String>, size: f32, color: Color) {
        self.text(rect, text, size, color, 400, Align::Start)
    }
    pub fn wrap(&mut self, rect: Rect, text: impl Into<String>, size: f32, color: Color) {
        if self.visible(rect) {
            self.frame.cmds.push(Draw::Text(
                self.physical_rect(rect),
                text.into(),
                size,
                color,
                400,
                Align::Start,
                true,
                false,
            ))
        }
    }
    pub fn paragraph(&mut self, rect: Rect, text: &str, size: f32, color: Color) -> f32 {
        let height = self.measure(text, size, rect.w).1.ceil() + 2.;
        self.wrap(rect.top(height), text, size, color);
        height
    }
    pub fn measure(&self, text: &str, size: f32, width: f32) -> (f32, f32) {
        crate::render::measure(&self.l, text, size, width)
    }
    pub fn width(&self, text: &str, size: f32) -> f32 {
        self.measure(text, size, 16384.).0.ceil()
    }
    pub fn push_hit(&mut self, id: &str, rect: Rect, cursor: Cursor, drag: bool, tab: bool) {
        if self.passive != 0 {
            return;
        }
        let rect = self.map(rect);
        if rect.empty() {
            return;
        }
        self.frame.hits.push(Hit {
            rect,
            id: id.into(),
            cursor,
            drag,
            tab,
            tip: String::new(),
        });
    }
    pub fn hit(&mut self, id: &str, rect: Rect) {
        self.push_hit(id, rect, Cursor::Hand, false, true)
    }
    pub fn cover(&mut self, id: &str, rect: Rect) {
        self.push_hit(id, rect, Cursor::Normal, false, false)
    }
    pub fn draggable_handle(&mut self, id: &str, rect: Rect) {
        self.push_hit(id, rect, Cursor::Move, true, true)
    }
    pub fn drag(&mut self, id: &str, rect: Rect, cursor: Cursor) {
        self.push_hit(id, rect, cursor, true, false)
    }
    pub fn wheel(&mut self, id: &str, rect: Rect) {
        if self.passive == 0 {
            self.frame.wheels.push((self.map(rect), id.to_owned()));
        }
    }
    pub fn tip(&mut self, id: &str, tip: impl Into<String>) {
        if let Some(h) = self.frame.hits.iter_mut().rev().find(|h| h.id == id) {
            h.tip = tip.into();
        }
    }
    pub fn state(&mut self, id: &str, rect: Rect, radius: f32) {
        let target = if self.pressed(id) {
            2.
        } else if self.hovered(id) {
            1.
        } else {
            0.
        };
        let level = self.tween(&format!("hover:{id}"), target, 0.10);
        if level > 0.001 {
            let tone = if level < 1. {
                opacity(self.p.hover, (level * 255.) as u8)
            } else {
                mix(self.p.hover, self.p.press, level - 1.)
            };
            self.fill(rect, radius, tone);
            if self.space() {
                self.outline(
                    rect.inset(0.6),
                    radius,
                    opacity(0xff93dfff, (level * 86.) as u8),
                    1.1,
                );
            }
        }
        if self.controls.keyboard && self.focused(id) {
            self.outline(rect.inset(-1.5), radius + 1.5, self.p.focus, 2.);
        }
    }
    pub fn button(
        &mut self,
        id: &str,
        rect: Rect,
        label: impl Into<String>,
        icon: &str,
        kind: Button,
    ) {
        let (fill, ink) = match kind {
            Button::Primary => (self.p.primary, self.p.on_primary),
            Button::Tonal => (self.p.primary_soft, self.p.on_soft),
            Button::Outline | Button::Text => (0, self.p.primary),
            Button::Plain => (self.p.subtle, self.p.ink),
            Button::Danger => (self.p.danger_soft, self.p.danger),
            Button::Disabled => (opacity(self.p.subtle, 140), opacity(self.p.muted, 130)),
        };
        let radius = rect.h * 0.5;
        let enabled = kind != Button::Disabled;
        if self.space() && kind == Button::Primary {
            self.gradient(
                rect,
                radius,
                [0xff83e2ff, 0xff93c4ff, 0xffa9a4ff],
                Gradient::Diagonal,
            );
        } else if fill != 0 {
            self.fill(rect, radius, fill)
        }
        if kind == Button::Outline {
            self.outline(rect.inset(0.5), radius, self.p.strong_outline, 1.);
        }
        if enabled {
            self.hit(id, rect);
            self.state(id, rect, radius);
        }
        let label = label.into();
        let size = if rect.h < 33. { 12. } else { 14. };
        let weight = if kind == Button::Plain { 400 } else { 600 };
        let icon_size = 18.0_f32.min(rect.h - 8.);
        let mut area = rect.pad(8., 0.);
        if enabled && self.pressed(id) {
            area = area.inset(1.);
        }
        if !icon.is_empty() {
            let iw = icon_size + if label.is_empty() { 0. } else { 7. };
            let total = if label.is_empty() {
                iw
            } else {
                (iw + crate::render::measure_weight(&self.l, &label, size, 16384., weight)
                    .0
                    .ceil()
                    + 2.)
                    .min(area.w)
            };
            let group = area.mid(total, area.h);
            self.icon(group.left(icon_size).mid(icon_size, icon_size), icon, ink);
            area = group.skip(iw);
        }
        if !label.is_empty() {
            // Long translations fit compact actions without moving the hit
            // target. Keep a tooltip when the minimum legible size overflows.
            let natural = crate::render::measure_weight(&self.l, &label, size, 16384., weight)
                .0
                .ceil();
            let font = (size * (area.w - 2.) / natural.max(1.)).clamp(11.5, size);
            if natural * font > area.w * size && enabled {
                self.tip(id, &label);
            }
            self.text(area, label, font, ink, weight, Align::Center);
        }
    }
    pub fn icon_button(&mut self, id: &str, rect: Rect, icon: &str, tooltip: impl Into<String>) {
        self.hit(id, rect);
        self.state(id, rect, rect.h.min(rect.w) * 0.5);
        let size = 20.0_f32.min(rect.h - 4.).min(rect.w - 4.);
        self.icon(rect.mid(size, size), icon, self.p.muted);
        self.tip(id, tooltip);
    }
    pub fn toggle(&mut self, id: &str, rect: Rect, on: bool, enabled: bool) {
        let track = rect.mid(48., 28.);
        let amount = self.tween(&format!("switch:{id}"), if on { 1. } else { 0. }, 0.16);
        let alpha = if enabled { 255 } else { 112 };
        self.fill(
            track,
            14.,
            opacity(mix(self.p.track, self.p.primary, amount), alpha),
        );
        self.dot(
            pt(track.x + 14. + amount * 20., track.cy()),
            9. + amount,
            opacity(mix(self.p.knob, self.p.on_primary, amount), alpha),
        );
        if enabled {
            self.hit(id, track);
            self.state(id, track, 14.);
        }
    }
    /// One contiguous outline belongs to the stepper, including both buttons.
    pub fn number_segment(&mut self, id: &str, rect: Rect, value: &str) {
        let body = rect.pad(4., 2.);
        if self.controls.native != id || self.passive > 0 {
            self.text(body, value, 14., self.p.ink, 400, Align::Center);
        }
        if self.passive == 0 && !self.map(body).empty() {
            self.push_hit(id, rect, Cursor::Edit, false, true);
            self.frame.fields.push(Field {
                rect: self.map(body),
                id: id.into(),
                text: value.into(),
                kind: Input::Number,
                size: 14.,
                align: Align::Center,
                max: 10,
            });
        }
    }
    pub fn field(&mut self, id: &str, rect: Rect, value: &str, placeholder: &str, kind: Input) {
        self.field_style(id, rect, value, placeholder, kind, 14., Align::Start, 2048);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn field_style(
        &mut self,
        id: &str,
        rect: Rect,
        value: &str,
        placeholder: &str,
        kind: Input,
        size: f32,
        align: Align,
        max: u32,
    ) {
        let focus = self.focused(id);
        let hot = self.hovered(id);
        let search = matches!(kind, Input::Search | Input::SearchWithSuffix(_));
        let rad = if search { rect.h * 0.5 } else { 12. };
        let base = if search {
            self.p.search
        } else {
            self.p.surface
        };
        // Time is one segment of a composite editor. Its parent draws the
        // shared background and focus outline around both value and arrows.
        if kind != Input::Time {
            self.fill(rect, rad, base);
        }
        if kind != Input::Time && (focus || hot || !search) {
            self.outline(
                rect.inset(0.8),
                rad,
                if focus {
                    self.p.focus
                } else if hot {
                    self.p.ink
                } else {
                    self.p.strong_outline
                },
                if focus { 1.8 } else { 1. },
            );
        }
        let mut body = rect.pad(13., 1.);
        if search {
            self.icon(rect.left(52.).mid(20., 20.), "Search", self.p.muted);
            body = body.skip(32.);
            // Keep the painted text and the focused EDIT child out of the trailing action.
            if let Input::SearchWithSuffix(width) = kind {
                body = body.cut(f32::from(width));
            }
        }
        if self.controls.native != id || self.passive > 0 {
            let (text, color) = if value.is_empty() {
                (placeholder, self.p.muted)
            } else {
                (value, self.p.ink)
            };
            if kind == Input::Time {
                self.digits(body, text, size, color, 600, align)
            } else if kind == Input::IsoDate {
                self.digits(body, text, size, color, 400, align)
            } else {
                self.text(body, text, size, color, 400, align);
            }
        }
        if self.passive == 0 && !self.map(body).empty() {
            self.push_hit(id, rect, Cursor::Edit, false, true);
            self.frame.fields.push(Field {
                rect: self.map(body),
                id: id.into(),
                text: value.into(),
                kind,
                size,
                align,
                max,
            });
        }
    }
}
