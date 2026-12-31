use super::*;
use anyhow::{Context as _, ensure};

pub(super) struct SavedStep {
    pub index: Option<usize>,
    pub step: AutomationStep,
}

pub(super) fn open(
    ctx: &mut Context,
    style: &Style,
    index: Option<usize>,
    initial: AutomationStep,
    wake_authentication: bool,
) {
    let editor = Editor::new(style.clone(), index, initial, wake_authentication);
    ctx.open(editor.spec(), editor);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Menu {
    Kind,
    Failure,
    Locked,
}
impl Menu {
    const ALL: [Self; 3] = [Self::Kind, Self::Failure, Self::Locked];
    fn id(self) -> &'static str {
        match self {
            Self::Kind => "StepKind",
            Self::Failure => "StepFailure",
            Self::Locked => "StepLocked",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Kind => "Adv.Choose",
            Self::Failure => "Adv.OnFail",
            Self::Locked => "Adv.WhenLocked",
        }
    }
    fn entry(self, i: usize) -> Option<String> {
        Some(match self {
            Self::Kind => {
                let k = StepKind::ALL.get(i)?;
                if *k == StepKind::Pointer {
                    return None;
                }
                format!("Step.{}", k.as_str())
            }
            Self::Failure => format!("OnFailure.{}", OnFailure::ALL.get(i)?.as_str()),
            Self::Locked => format!("WhenLocked.{}", WhenLocked::ALL.get(i)?.as_str()),
        })
    }
    fn selected(self, step: &AutomationStep) -> usize {
        match self {
            Self::Kind => step.kind as usize,
            Self::Failure => step.on_failure as usize,
            Self::Locked => step.when_locked as usize,
        }
    }
    fn len(self) -> usize {
        match self {
            // A pointer step can only come from a recording.
            Self::Kind => StepKind::Pointer as usize,
            Self::Failure => OnFailure::ALL.len(),
            Self::Locked => WhenLocked::ALL.len(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Num {
    Delay,
    Timeout,
    X,
    Y,
    EndX,
    EndY,
    Duration,
    Wheel,
}
impl Num {
    const ALL: [Self; 8] = [
        Self::Delay,
        Self::Timeout,
        Self::X,
        Self::Y,
        Self::EndX,
        Self::EndY,
        Self::Duration,
        Self::Wheel,
    ];
    fn id(self) -> &'static str {
        match self {
            Self::Delay => "DelayMs",
            Self::Timeout => "StepTimeout",
            Self::X => "PointerX",
            Self::Y => "PointerY",
            Self::EndX => "PointerEndX",
            Self::EndY => "PointerEndY",
            Self::Duration => "DragDuration",
            Self::Wheel => "WheelDelta",
        }
    }
    fn bounds(self) -> (f64, f64, f64) {
        match self {
            Self::Delay => (1., 300_000., 100.),
            Self::Timeout => (1., 300., 1.),
            Self::X | Self::Y | Self::EndX | Self::EndY => (0., 100., 0.25),
            Self::Duration => (0., 30_000., 100.),
            Self::Wheel => (-12_000., 12_000., 120.),
        }
    }
    fn text(self, s: &AutomationStep) -> String {
        if let Some(p) = &s.pointer {
            match self {
                Self::X => return percent(p.x),
                Self::Y => return percent(p.y),
                Self::EndX => return percent(p.end_x),
                Self::EndY => return percent(p.end_y),
                Self::Duration => return p.duration_ms.to_string(),
                Self::Wheel => return p.wheel_delta.to_string(),
                _ => {}
            }
        }
        match self {
            Self::Delay => s.delay_ms.to_string(),
            Self::Timeout => s.timeout_seconds.to_string(),
            _ => String::new(),
        }
    }
}

struct Form {
    initial: AutomationStep,
    edit: AutomationStep,
    reviewed: Option<LaunchIdentity>,
    values: [String; 8],
    menu: Option<Menu>,
    highlighted: Option<usize>,
    wake_authentication: bool,
}
impl Form {
    fn new(initial: AutomationStep, wake_authentication: bool) -> Self {
        let values = Num::ALL.map(|n| n.text(&initial));
        Self {
            edit: initial.clone(),
            initial,
            values,
            menu: None,
            highlighted: None,
            reviewed: None,
            wake_authentication,
        }
    }
    fn revoke(&mut self) {
        self.reviewed = None;
        self.edit.launch_identity = None;
        self.edit.run_in_background = false;
    }
    fn change(&mut self, id: &str, value: String) -> bool {
        if let Some(n) = Num::ALL.into_iter().find(|n| id == n.id()) {
            self.values[n as usize] = value;
            return true;
        }
        if self.initial.pointer.is_some() {
            return false;
        }
        match id {
            "StepTarget" if self.edit.target != value => self.edit.target = value,
            "StepArguments" if self.edit.arguments != value => self.edit.arguments = value,
            _ => return false,
        }
        self.revoke();
        true
    }
    fn select(&mut self, menu: Menu, i: usize) {
        if menu.entry(i).is_none() {
            return;
        }
        match menu {
            Menu::Kind if self.initial.pointer.is_none() => {
                if self.edit.kind != StepKind::ALL[i] {
                    self.edit.kind = StepKind::ALL[i];
                    self.revoke();
                }
            }
            Menu::Failure => self.edit.on_failure = OnFailure::ALL[i],
            Menu::Locked => self.edit.when_locked = WhenLocked::ALL[i],
            _ => {}
        }
        self.menu = None;
        self.highlighted = None;
    }
    fn number(&self, n: Num) -> Result<f64> {
        let (min, max, increment) = n.bounds();
        let text = self.values[n as usize].trim();
        let value = if increment < 1. {
            ensure!(
                text.chars()
                    .all(|c| c.is_ascii_digit() || c == ',' || c == '.'),
                "InvalidStep"
            );
            text.replace(',', ".")
                .parse::<f64>()
                .context("InvalidStep")?
        } else {
            text.parse::<i32>().context("InvalidStep")? as f64
        };
        ensure!((min..=max).contains(&value), "InvalidStep");
        Ok(value)
    }
    fn spin(&mut self, n: Num, up: bool) {
        let (min, max, increment) = n.bounds();
        let delta = if up { increment } else { -increment };
        let value = (self.number(n).unwrap_or_default() + delta).clamp(min, max);
        self.values[n as usize] = ((value * 100.).round() / 100.).to_string();
    }
    fn coordinate(&self, n: Num, original: f64) -> Result<f64> {
        let value = self.number(n)?;
        // Retain untouched subpixel data and its verified physical fallback.
        Ok(if value == (original * 10_000.).round_ties_even() / 100. {
            original
        } else {
            value / 100.
        })
    }
    fn candidate(&self) -> Result<AutomationStep> {
        let mut result = self.edit.clone();
        if result.kind == StepKind::Delay {
            result.delay_ms = self.number(Num::Delay)? as i32;
        } else {
            result.timeout_seconds = self.number(Num::Timeout)? as i32;
        }
        if let Some(p) = &mut result.pointer {
            p.x = self.coordinate(Num::X, p.x)?;
            p.y = self.coordinate(Num::Y, p.y)?;
            if p.kind == PointerKind::Drag {
                p.end_x = self.coordinate(Num::EndX, p.end_x)?;
                p.end_y = self.coordinate(Num::EndY, p.end_y)?;
                p.duration_ms = self.number(Num::Duration)? as i32;
            }
            if p.kind == PointerKind::Wheel {
                p.wheel_delta = self.number(Num::Wheel)? as i32;
            }
        }
        Ok(result)
    }
}

struct Checked {
    serial: u64,
    candidate: AutomationStep,
    reviewed: Option<LaunchIdentity>,
    error: Option<String>,
}
struct Editor {
    style: Style,
    index: Option<usize>,
    form: Form,
    scroll: Scroll,
    error: String,
    checking: bool,
    serial: u64,
    reveal: bool,
}
impl Editor {
    fn new(style: Style, index: Option<usize>, initial: AutomationStep, wake: bool) -> Self {
        Self {
            style,
            index,
            form: Form::new(initial, wake),
            scroll: Scroll::default(),
            error: String::new(),
            checking: false,
            serial: 0,
            reveal: false,
        }
    }
    fn title(&self) -> String {
        self.style.lang.t(if self.index.is_some() {
            "Adv.EditStep"
        } else {
            "Adv.Add"
        })
    }
    fn spec(&self) -> WindowSpec {
        WindowSpec::new(self.title(), 570., 690.).min(350., 365.)
    }
    fn edited(&mut self) {
        self.serial += 1;
        self.error.clear();
    }
    fn accept(&mut self, ctx: &mut Context) -> Result<()> {
        if self.checking {
            return Ok(());
        }
        self.form.menu = None;
        let mut candidate = self.form.candidate()?;
        let mut reviewed = self.form.reviewed.clone();
        let initial = self.index.map(|_| self.form.initial.clone());
        if candidate.kind != StepKind::Launch {
            prepare_step(initial.as_ref(), &mut candidate, &mut reviewed)?;
            self.save(ctx, candidate);
            return Ok(());
        }
        // Hashing a large app must not freeze the editor. Bind the result to
        // this click and discard it if any field changed during inspection.
        let tx = ctx.sender();
        let serial = self.serial;
        std::thread::Builder::new()
            .name("approve executable".into())
            .spawn(move || {
                let error = prepare_step(initial.as_ref(), &mut candidate, &mut reviewed)
                    .err()
                    .map(|e| e.to_string());
                tx.send(Checked {
                    serial,
                    candidate,
                    reviewed,
                    error,
                });
            })?;
        self.checking = true;
        Ok(())
    }
    fn checked(&mut self, ctx: &mut Context, result: Checked) {
        self.checking = false;
        if self.serial != result.serial {
            return;
        }
        let Some(error) = result.error else {
            self.save(ctx, result.candidate);
            return;
        };
        self.form.reviewed = result.reviewed;
        self.form.edit.run_in_background = result.candidate.run_in_background;
        let l = &self.style.lang;
        self.error = if error == "SharedLaunchWarning" {
            format!("{} {}", l.get("SharedLaunchWarning"), l.get("LaunchReview"))
        } else if l.has(&error) {
            l.t(&error)
        } else {
            l.t("UnsafeProgram")
        };
    }
    fn save(&self, ctx: &mut Context, step: AutomationStep) {
        ctx.reply(SavedStep {
            index: self.index,
            step,
        });
        ctx.request_close();
    }
    fn browse(&mut self, ctx: &mut Context) {
        let kind = match self.form.edit.kind {
            StepKind::OpenFile => FileKind::Document,
            StepKind::OpenFolder => FileKind::Folder,
            StepKind::Launch | StepKind::WaitForWindow | StepKind::Focus => FileKind::Application,
            _ => return,
        };
        if let Some(path) = pick_file(ctx.hwnd, kind) {
            let Some(value) = path.to_str() else {
                self.error = self.style.lang.t("BadTarget");
                return;
            };
            if self.form.change("StepTarget", value.into()) {
                self.edited();
            }
        }
    }
    fn select(&mut self, ctx: &mut Context, menu: Menu, i: usize) {
        self.form.select(menu, i);
        if menu == Menu::Kind {
            self.scroll.offset = 0.;
        }
        self.edited();
        ctx.focus(menu.id());
    }
    fn click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        self.form.highlighted = None;
        for menu in Menu::ALL {
            if id == menu.id() {
                self.form.menu = (self.form.menu != Some(menu)).then_some(menu);
                self.reveal = self.form.menu.is_some();
                return Ok(());
            }
            if let Some(i) = id.strip_prefix(menu.id()).and_then(|v| v.parse().ok()) {
                self.select(ctx, menu, i);
                return Ok(());
            }
        }
        self.form.menu = None;
        for n in Num::ALL {
            if let Some("Up" | "Down") = id.strip_prefix(n.id()) {
                self.form.spin(n, id.ends_with("Up"));
                self.edited();
                return Ok(());
            }
        }
        match id {
            "CancelStep" => ctx.request_close(),
            "BrowseStep" => self.browse(ctx),
            "SaveStep" => self.accept(ctx)?,
            "BackgroundLaunch" if self.form.edit.kind == StepKind::Launch => {
                self.form.edit.run_in_background ^= true;
                self.edited();
            }
            _ => {}
        }
        Ok(())
    }

    // Keep keyboard exploration separate from changing the step. Escape
    // leaves the previous selection and its approval intact.
    fn menu_key(&mut self, ctx: &mut Context, key: Key) -> bool {
        if key.ctrl || key.alt || key.shift {
            return false;
        }
        let Some(menu) = self.form.menu else {
            return false;
        };
        let Some(choice) = ctx.focused.strip_prefix(menu.id()) else {
            return false;
        };
        let len = menu.len();
        let i = self
            .form
            .highlighted
            .or_else(|| choice.parse().ok().filter(|i| *i < len))
            .unwrap_or_else(|| menu.selected(&self.form.edit));
        let next = match key.code {
            38 => (i + len - 1) % len,
            40 => (i + 1) % len,
            36 => 0,
            35 => len - 1,
            13 | 32 if self.form.highlighted.is_some() => {
                if !key.repeat {
                    self.select(ctx, menu, i);
                }
                return true;
            }
            _ => return false,
        };
        self.form.highlighted = Some(next);
        self.reveal = true;
        true
    }
}

enum Field {
    Heading(String),
    LongLabel(String),
    Caption(String),
    Background(String),
    Target,
    Arguments,
    Number(Num),
    Position(Num, Num),
    Select(Menu),
    Choice(Menu, usize),
    Spacer,
}

#[derive(Default)]
struct Fields {
    width: f32,
    items: Vec<(Field, f32)>,
    height: f32,
    reveal: Option<(f32, f32)>,
}
impl Fields {
    fn add(&mut self, item: Field, height: f32) {
        self.items.push((item, height));
        self.height += height;
    }
    fn label(&mut self, ui: &Ui, key: &str) {
        let label = ui.t(key);
        if ui.width(&label, 14.) * 1.08 > self.width {
            let h = lines(ui, &label, self.width, 14.).max(24.);
            self.add(Field::LongLabel(label), h);
        } else {
            self.add(Field::Heading(label), 24.);
        }
    }
    fn tip(&mut self, ui: &Ui, text: String, width: f32) {
        let h = lines(ui, &text, width, 13.);
        self.add(Field::Caption(text), h);
    }
    fn input(&mut self, ui: &Ui, key: &str, field: Field) {
        self.label(ui, key);
        self.add(field, 42.);
        self.add(Field::Spacer, 6.);
    }
    fn picker(&mut self, ui: &Ui, menu: Menu, form: &Form) {
        let y = self.height;
        self.label(ui, menu.key());
        // Policies such as "retry once, stop on timeout" must fit in full.
        let width = self.width;
        let height = |index, pad, base| {
            let key = menu.entry(index).unwrap_or_default();
            (lines(ui, ui.l.get(&key), width - pad, 14.) + 12.).max(base)
        };
        self.add(
            Field::Select(menu),
            height(menu.selected(&form.edit), 55., 42.),
        );
        if form.menu == Some(menu) {
            for i in 0..menu.len() {
                let h = height(i, 44., 37.);
                if form.highlighted == Some(i) {
                    self.reveal = Some((self.height, h));
                }
                self.add(Field::Choice(menu, i), h);
            }
            self.reveal.get_or_insert((y, self.height - y));
        }
        if menu != Menu::Locked {
            self.add(Field::Spacer, 6.);
        }
    }
}
impl Form {
    fn fields(&self, ui: &Ui, width: f32) -> Fields {
        let mut fields = Fields {
            width,
            ..Default::default()
        };
        if self.initial.pointer.is_none() {
            fields.picker(ui, Menu::Kind, self);
        }
        if self.edit.kind == StepKind::Delay {
            fields.input(ui, "Adv.Delay", Field::Number(Num::Delay));
            return fields;
        }
        if let Some(p) = &self.initial.pointer {
            fields.add(Field::Heading(step_label(&ui.l, &self.initial)), 26.);
            fields.tip(ui, self.initial.target.clone(), width);
            fields.add(Field::Spacer, 6.);
            fields.tip(ui, ui.t("Adv.PointerHelp"), width);
            fields.add(Field::Spacer, 12.);
            fields.label(ui, "Adv.Coordinates");
            if p.kind == PointerKind::Drag {
                fields.label(ui, "Adv.From");
            }
            fields.add(Field::Position(Num::X, Num::Y), 54.);
            if p.kind == PointerKind::Drag {
                fields.label(ui, "Adv.To");
                fields.add(Field::Position(Num::EndX, Num::EndY), 54.);
                fields.input(ui, "Adv.DragTime", Field::Number(Num::Duration));
            }
            if p.kind == PointerKind::Wheel {
                fields.input(ui, "Adv.Wheel", Field::Number(Num::Wheel));
            }
        } else {
            fields.input(ui, "Adv.Target", Field::Target);
        }
        if self.edit.kind == StepKind::Launch {
            fields.input(ui, "Adv.Arguments", Field::Arguments);
            fields.tip(ui, ui.t("Adv.ArgTip"), width);
            fields.add(Field::Spacer, 8.);
            let mut text = ui.t("Adv.NonInteractiveTip");
            if !self.wake_authentication {
                text.push(' ');
                text.push_str(ui.l.get("WakeAuth.Off"));
            }
            let h = lines(ui, &text, width - 66., 13.)
                + lines(ui, &ui.t("Adv.NonInteractive"), width - 66., 14.)
                + 4.;
            fields.add(Field::Background(text), h.max(48.));
            fields.add(Field::Spacer, 8.);
        }
        fields.input(ui, "Adv.Timeout", Field::Number(Num::Timeout));
        fields.picker(ui, Menu::Failure, self);
        fields.picker(ui, Menu::Locked, self);
        fields
    }
    fn draw_num(&self, ui: &mut Ui, area: Rect, n: Num) {
        let value = &self.values[n as usize];
        let (min, _, step) = n.bounds();
        let kind = if step < 1. || min < 0. {
            Input::Text
        } else {
            Input::Number
        };
        let field = area.cut(35.);
        ui.field_style(n.id(), field, value, "", kind, 14., Align::Start, 10);
        for (name, rect, tip) in [
            ("Up", area.end(31.).top(21.), "Adv.Up"),
            ("Down", area.end(31.).last(21.), "Adv.Down"),
        ] {
            ui.icon_button(&format!("{}{name}", n.id()), rect, name, ui.t(tip));
        }
    }
    fn draw_field(&self, ui: &mut Ui, area: Rect, field: Field) {
        match field {
            Field::Heading(title) => ui.text(area, title, 14., ui.p.ink, 600, Align::Start),
            Field::LongLabel(text) => ui.wrap(area, text, 14., ui.p.ink),
            Field::Caption(text) => ui.wrap(area, text, 13., ui.p.muted),
            Field::Background(tip) => {
                let label = area.cut(66.);
                let h = ui.paragraph(label, &ui.t("Adv.NonInteractive"), 14., ui.p.ink);
                ui.wrap(
                    label.shift(0., h + 4.).top(area.h - h - 4.),
                    tip,
                    13.,
                    ui.p.muted,
                );
                ui.toggle(
                    "BackgroundLaunch",
                    area.end(56.),
                    self.edit.run_in_background,
                    true,
                );
                ui.tip("BackgroundLaunch", ui.t("Adv.NonInteractive"));
            }
            Field::Target => {
                let placeholder = ui.t(match self.edit.kind {
                    StepKind::Website => "Adv.Url",
                    StepKind::OpenFolder => "Adv.Folder",
                    StepKind::OpenFile => "Adv.File",
                    _ => "Adv.Exe",
                });
                let mut target = area;
                if self.edit.kind != StepKind::Website {
                    ui.icon_button("BrowseStep", area.end(42.), "Folder", &placeholder);
                    target = target.cut(50.);
                }
                ui.field(
                    "StepTarget",
                    target,
                    &self.edit.target,
                    &placeholder,
                    Input::Text,
                );
            }
            Field::Arguments => {
                ui.field("StepArguments", area, &self.edit.arguments, "", Input::Text)
            }
            Field::Number(n) => self.draw_num(ui, area.left(area.w.min(182.)), n),
            Field::Position(x, y) => {
                let w = (area.w - 10.) / 2.;
                for (rect, label, num) in [(area.left(w), "X", x), (area.end(w), "Y", y)] {
                    ui.label(rect.top(42.).left(22.), label, 14., ui.p.ink);
                    self.draw_num(ui, rect.skip(22.).top(42.), num);
                }
            }
            Field::Select(menu) => {
                let active = self.menu == Some(menu);
                let key = menu.entry(menu.selected(&self.edit)).unwrap_or_default();
                let id = menu.id();
                ui.fill(area, 12., ui.p.surface);
                ui.outline(
                    area.inset(0.8),
                    12.,
                    if active {
                        ui.p.primary
                    } else {
                        ui.p.strong_outline
                    },
                    1.,
                );
                ui.hit(id, area);
                ui.state(id, area, 12.);
                let label = area.skip(13.).cut(42.);
                if area.h > 42. {
                    ui.wrap(label.pad(0., 6.), ui.t(&key), 14., ui.p.ink);
                } else {
                    ui.label(label, ui.t(&key), 14., ui.p.ink);
                }
                ui.icon(
                    area.end(42.).mid(18., 18.),
                    if active { "Up" } else { "Down" },
                    ui.p.muted,
                );
                ui.tip(id, ui.t(&key));
            }
            Field::Choice(menu, i) => {
                let id = format!("{}{i}", menu.id());
                let key = menu.entry(i).unwrap_or_default();
                let active = i == menu.selected(&self.edit);
                ui.fill(
                    area,
                    5.,
                    if active {
                        ui.p.primary_soft
                    } else {
                        ui.p.surface
                    },
                );
                ui.hit(&id, area);
                ui.state(&id, area, 5.);
                if self.highlighted == Some(i) {
                    ui.outline(area.inset(1.), 5., ui.p.focus, 1.5);
                }
                ui.tip(&id, ui.t(&key));
                if active {
                    ui.icon(area.left(36.).mid(18., 18.), "Check", ui.p.primary);
                }
                let label = area.skip(36.).cut(8.);
                let ink = if active { ui.p.on_soft } else { ui.p.ink };
                if area.h > 37. {
                    ui.wrap(label.pad(0., 6.), ui.t(&key), 14., ink);
                } else {
                    ui.label(label, ui.t(&key), 14., ink);
                }
            }
            Field::Spacer => {}
        }
    }
}

#[cfg(test)]
mod tests;

impl View for Editor {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn capture_key(&self, key: Key, _: f64) -> bool {
        self.form.menu.is_some()
            && self.form.highlighted.is_some()
            && matches!(key.code, 13 | 32)
            && !key.ctrl
            && !key.alt
            && !key.shift
    }
    fn draw(&mut self, ui: &mut Ui) {
        let Page { body, footer } = Page::draw(ui, &self.title(), false, &self.error);
        let fields = self.form.fields(ui, Scroll::content(body).w);
        let reveal = if std::mem::take(&mut self.reveal) {
            fields.reveal
        } else {
            None
        };
        let mut area = self.scroll.begin(ui, body, fields.height, reveal);
        for (field, height) in fields.items {
            let item = area.top(height);
            // A clipped sliver must not become a focusable native edit box.
            if item.intersect(body).h >= 10. {
                self.form.draw_field(ui, item, field);
            }
            area.y += height;
        }
        self.scroll.end(ui);
        actions(
            ui,
            footer,
            "CancelStep",
            "SaveStep",
            "Adv.SaveStep",
            if self.checking {
                Button::Disabled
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
            Event::Opened => ctx.focus(match self.form.edit.kind {
                StepKind::Delay => "DelayMs",
                StepKind::Pointer => "PointerX",
                _ => "StepTarget",
            }),
            Event::Click(id) => {
                if let Err(e) = self.click(ctx, &id) {
                    self.error = reason(&self.style.lang, &e, "Adv.SaveFailed");
                }
            }
            Event::Change(id, value) => {
                if self.form.change(&id, value) {
                    self.edited();
                }
            }
            Event::Focus(_) => self.form.highlighted = None,
            Event::Key(k) if self.menu_key(ctx, k) => {}
            Event::Key(k) if k.code == 27 => {
                self.form.highlighted = None;
                if let Some(menu) = self.form.menu.take() {
                    if menu == Menu::Kind {
                        self.scroll.offset = 0.;
                    }
                    ctx.focus(menu.id());
                } else {
                    ctx.request_close();
                }
            }
            Event::Key(k) if k.shortcut('S') => {
                if let Err(e) = self.accept(ctx) {
                    self.error = reason(&self.style.lang, &e, "Adv.SaveFailed");
                }
            }
            Event::Message(msg) => {
                if let Ok(value) = msg.downcast::<Checked>() {
                    self.checked(ctx, *value);
                }
            }
            _ => {}
        }
        Ok(())
    }
}
