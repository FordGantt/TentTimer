//! Shared add/edit drawer. Closing is irreversible and uses the exact opening
//! fraction at the time of dismissal, including rapid pointer/keyboard events.
use super::*;
use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveTime, TimeDelta, TimeZone};
use controls::Confirm;
use format::{action_icon, action_key};
use tt_scheduler::{Instant, Recurrence};
use uuid::Uuid;

const ENTER: f64 = 0.220;
const EXIT: f64 = 0.185;

// A full-width sheet needs a gentle start as well as a soft landing. The
// derivative 12t(1-t)² is zero at both ends and peaks early in the slide.
fn travel(elapsed: f64, duration: f64) -> f32 {
    let t = (elapsed / duration).clamp(0., 1.);
    (t * t * (6. - 8. * t + 3. * t * t)) as f32
}
const PARTS: [&str; 5] = [
    "edit.action",
    "edit.name",
    "edit.time",
    "edit.quick",
    "edit.when",
];
const DELAYS: [i64; 5] = [5, 15, 30, 60, 120];
const TIMES: [&str; 5] = ["07:00", "08:00", "18:00", "22:00", "23:30"];

#[derive(Clone, PartialEq)]
pub struct Draft {
    pub id: Uuid,
    pub preset: Option<Uuid>,
    name: String,
    pub action: PowerAction,
    hour: String,
    minute: String,
    enabled: bool,
    once: bool,
    date: String,
    days: [bool; 7],
}
// Windows keyboard layouts can produce full-width, Arabic and Indic digits.
// Reject signs and partial garbage rather than silently scheduling an old value.
fn clock_number(text: &str, limit: u32) -> Option<u32> {
    if !(1..=2).contains(&text.chars().count()) {
        return None;
    }
    let n = text.chars().try_fold(0u32, |value, ch| {
        let digit = [0x30u32, 0x660, 0x6f0, 0x966, 0xff10]
            .iter()
            .map(|zero| (ch as u32).wrapping_sub(*zero))
            .find(|v| *v < 10)?;
        Some(value * 10 + digit)
    })?;
    (n < limit).then_some(n)
}
impl Draft {
    fn new(now: Instant, existing: Option<&Schedule>, action: PowerAction) -> Self {
        let mut v = Self {
            id: Uuid::new_v4(),
            preset: None,
            name: String::new(),
            action,
            hour: String::new(),
            minute: String::new(),
            enabled: true,
            once: false,
            date: now.date_naive().to_string(),
            days: [false, true, true, true, true, true, false],
        };
        if let Some(p) = existing {
            v.id = p.id;
            if !p.use_action_name {
                v.name = p.name.clone();
            }
            v.action = p.action;
            v.enabled = p.enabled;
            v.preset = p.wake_preset_id;
            v.set_time(p.time);
            if let Some(d) = p.recurrence.date {
                v.date = d.to_string();
                v.once = true;
            }
            v.days = std::array::from_fn(|i| p.recurrence.days.contains(&(i as u8)));
        } else {
            v.set_time((now + TimeDelta::minutes(30)).with_timezone(&Local).time());
        }
        v
    }
    fn set_time(&mut self, time: NaiveTime) {
        self.hour = time.format("%H").to_string();
        self.minute = time.format("%M").to_string();
    }
    fn parse_time(&self) -> Option<NaiveTime> {
        NaiveTime::from_hms_opt(
            clock_number(&self.hour, 24)?,
            clock_number(&self.minute, 60)?,
            0,
        )
    }
    fn parse_date(&self) -> Option<NaiveDate> {
        let d = NaiveDate::parse_from_str(&self.date, "%Y-%m-%d").ok()?;
        (1..=9999).contains(&d.year()).then_some(d)
    }
    pub(super) fn spin(&mut self, hours: bool, delta: i32) {
        if let Some(time) = self.parse_time() {
            let step = if hours { 60 } else { 1 };
            self.set_time(time + TimeDelta::minutes(i64::from(delta) * step));
            return;
        }
        let (field, modulus) = if hours {
            (&mut self.hour, 24)
        } else {
            (&mut self.minute, 60)
        };
        let n = clock_number(field, modulus).map_or(if delta < 0 { modulus - 1 } else { 0 }, |v| {
            (v as i32 + delta).rem_euclid(modulus as i32) as u32
        });
        *field = format!("{n:02}");
    }
    fn delay(&mut self, minutes: i64, at: Instant) -> Result<(), &'static str> {
        let target = (at + TimeDelta::minutes(minutes)).with_timezone(&Local);
        self.once = true;
        self.date = target.date_naive().to_string();
        let earliest = Local.from_local_datetime(&target.naive_local()).earliest();
        if earliest.is_none_or(|v| v.offset() != target.offset()) {
            self.hour.clear();
            self.minute.clear();
            return Err("AmbiguousDelay");
        }
        self.set_time(target.time());
        Ok(())
    }
    fn plan(&self, l: &Locale) -> Result<Schedule, &'static str> {
        let auto = self.name.trim().is_empty();
        let name = if auto {
            l.t(action_key(self.action))
        } else {
            self.name.trim().to_owned()
        };
        let time = self.parse_time().ok_or("PickTime")?;
        let recurrence = if self.once {
            Recurrence::once(self.parse_date().ok_or("PickDate")?)
        } else {
            Recurrence::weekly((0u8..7).filter(|n| self.days[*n as usize]))
        };
        Ok(Schedule {
            id: self.id,
            name,
            use_action_name: auto,
            action: self.action,
            time,
            recurrence,
            enabled: self.enabled,
            wake_preset_id: if self.action == PowerAction::Wake {
                self.preset
            } else {
                None
            },
            locked_retry_for: None,
        })
    }
}
struct Closing {
    since: f64,
    start: f32,
    intent: Intent,
    wake: bool,
}
pub struct Editor {
    original: Draft,
    pub draft: Draft,
    pub editing: bool,
    pub scroll: Scroll,
    since: f64,
    close: Option<Closing>,
    last_painted: f32,
    pub calendar: Option<NaiveDate>,
    pub show_all: bool,
    pub error: String,
    pub pending_focus: bool,
}
impl Editor {
    pub fn new(now: Instant, existing: Option<&Schedule>, action: PowerAction, at: f64) -> Self {
        let draft = Draft::new(now, existing, action);
        Self {
            original: draft.clone(),
            draft,
            editing: existing.is_some(),
            scroll: Default::default(),
            since: at,
            close: None,
            last_painted: 0.,
            calendar: None,
            show_all: false,
            error: String::new(),
            pending_focus: true,
        }
    }
    pub fn is_closing(&self) -> bool {
        self.close.is_some()
    }
    pub fn dirty(&self) -> bool {
        // Only values saved for this action and recurrence count as edits.
        // An incomplete time or date differs from the valid initial value.
        let (d, start) = (&self.draft, &self.original);
        d.action != start.action
            || d.enabled != start.enabled
            || d.name != start.name
            || (d.action == PowerAction::Wake && d.preset != start.preset)
            || d.parse_time() != start.parse_time()
            || d.once != start.once
            || if d.once {
                d.parse_date() != start.parse_date()
            } else {
                d.days != start.days
            }
    }
    pub(super) fn fraction(&self, now: f64) -> f32 {
        if let Some(c) = &self.close {
            c.start * (1. - travel(now - c.since, EXIT))
        } else {
            travel(now - self.since, ENTER)
        }
    }
    fn preset_name(&self, l: &Locale, library: &AutomationConfig) -> String {
        let Some(id) = self.draft.preset else {
            return l.t("Adv.Unbound");
        };
        let Some(preset) = library.presets.iter().find(|p| p.id == id) else {
            return l.t("Adv.Missing");
        };
        if !library.options.wake_enabled {
            format!("{}  ·  {}", preset.name, l.get("Disabled"))
        } else if preset.requires_review {
            format!("{}  ·  {}", preset.name, l.get("PresetReview"))
        } else {
            preset.name.clone()
        }
    }
    pub fn change(&mut self, id: &str, value: String) {
        self.error.clear();
        match id {
            "edit.name" => self.draft.name = value,
            "edit.hour" => self.draft.hour = value,
            "edit.minute" => self.draft.minute = value,
            "edit.date" => self.draft.date = value,
            _ => {}
        }
    }
    pub fn focus(&mut self, id: &str) {
        for (name, field) in [
            ("edit.hour", &mut self.draft.hour),
            ("edit.minute", &mut self.draft.minute),
        ] {
            if id != name
                && let Some(n) = clock_number(field, if name == "edit.hour" { 24 } else { 60 })
            {
                *field = format!("{n:02}");
            }
        }
    }
    pub fn part_height(&self, ui: &Ui, key: &str, w: f32) -> f32 {
        let small = w < 412.;
        match key {
            "edit.action" => {
                let h = if small { 78. } else { 90. };
                if self.draft.action == PowerAction::Wake {
                    h + 73.
                } else {
                    h
                }
            }
            "edit.name" => 50.,
            "edit.time" => 100.,
            "edit.quick" => {
                if small {
                    143.
                } else {
                    79.
                }
            }
            "edit.when" => {
                if self.draft.once {
                    140.
                } else if repeat_labels(ui).2 > w {
                    208.
                } else {
                    174.
                }
            }
            _ => 0.,
        }
    }
    fn preview(&self, ui: &Ui, now: Instant) -> String {
        let Ok(plan) = self.draft.plan(&ui.l) else {
            return String::new();
        };
        if !plan.enabled {
            return ui.t("PausedHint");
        }
        let Some(next) = tt_scheduler::next_occurrence(&plan, now) else {
            return ui.t(if self.draft.once {
                "PastTime"
            } else {
                "PickDay"
            });
        };
        let local = next.with_timezone(&Local);
        ui.fmt(
            "Preview",
            &[
                &ui.t(action_key(plan.action)),
                &format::date(&ui.l, local.date_naive(), ui.l.get("DatePattern")),
                &local.format("%H:%M"),
                &format::relative(&ui.l, next - now),
            ],
        )
    }
}
impl Desktop {
    pub fn show_editor(
        &mut self,
        ctx: &mut Context,
        action: PowerAction,
        existing: Option<&Schedule>,
    ) {
        if self.editor.is_some() || self.studio.is_some() || self.dialog.is_some() {
            return;
        }
        self.phone_open = false;
        self.menu = None;
        self.notice = None;
        self.time = self.scheduler.now();
        let at = if ctx.motion { ctx.now } else { ctx.now - 1. };
        self.editor = Some(Editor::new(self.time, existing, action, at));
        ctx.focus("");
        if ctx.motion {
            ctx.after(events::FOCUS_NAME, (ENTER * 1000.) as u64);
        } else {
            self.focus_editor(ctx);
        }
    }
    pub fn focus_editor(&mut self, ctx: &mut Context) {
        if let Some(e) = &mut self.editor
            && e.pending_focus
            && !e.is_closing()
            && self.dialog.is_none()
            && self.studio.is_none()
        {
            e.pending_focus = false;
            ctx.focus("edit.name");
        }
    }
    pub fn finish_editor(&mut self, ctx: &mut Context, intent: Intent, wake: bool) -> Result<()> {
        let Some(e) = self.editor.as_mut() else {
            return Ok(());
        };
        if e.is_closing() {
            return Ok(());
        }
        e.pending_focus = false;
        e.calendar = None;
        self.menu = None;
        // Reverse from the last displayed position. Esc may already be queued
        // before the first paint, in which case there is nothing to animate.
        let start = e.last_painted;
        e.close = Some(Closing {
            since: ctx.now,
            start,
            intent,
            wake,
        });
        ctx.cancel_timer(events::FOCUS_NAME);
        ctx.focus("");
        if ctx.motion && start > 0. {
            ctx.after(events::CLOSED, (EXIT * 1000.) as u64);
        } else {
            self.closed(ctx)?;
        }
        Ok(())
    }
    pub fn closed(&mut self, ctx: &mut Context) -> Result<()> {
        if self.editor.as_ref().is_some_and(Editor::is_closing) {
            let c = self.editor.take().and_then(|e| e.close).unwrap();
            self.apply_intent(ctx, c.intent)?;
            if c.wake {
                self.offer_wake(ctx, true)?;
            }
        }
        Ok(())
    }
    pub fn editor_click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        let Some(e) = &mut self.editor else {
            return Ok(());
        };
        if e.is_closing() {
            return Ok(());
        }
        e.pending_focus = false;
        if let Some(month) = e.calendar {
            match id {
                "calendar.next" => {
                    e.calendar = Some(
                        month
                            .checked_add_months(Months::new(1))
                            .filter(|m| m.year() <= 9999)
                            .unwrap_or(month),
                    )
                }
                "calendar.prev" => {
                    e.calendar = Some(
                        month
                            .checked_sub_months(Months::new(1))
                            .filter(|m| m.year() > 0)
                            .unwrap_or(month),
                    )
                }
                "calendar.today" => {
                    e.draft.date = self.scheduler.now().date_naive().to_string();
                    e.calendar = None;
                }
                "calendar.dismiss" | "calendar.close" => e.calendar = None,
                _ => {
                    if let Some(day) = id
                        .strip_prefix("calendar.day.")
                        .and_then(|v| v.parse().ok())
                        .and_then(|n| month.with_day(n))
                    {
                        e.draft.date = day.to_string();
                        e.calendar = None;
                    }
                }
            }
            return Ok(());
        }
        e.error.clear();
        let d = &mut e.draft;
        match id {
            "edit.dismiss" | "edit.cancel" | "edit.close" => {
                return self.request_exit(ctx, Intent::Dismiss);
            }
            "edit.save" => return self.request_save(ctx),
            "edit.active" => d.enabled = !d.enabled,
            "edit.all" => {
                e.show_all = !e.show_all;
                e.scroll = Default::default();
            }
            "edit.preset" => tt_automation_ui::open_presets(
                ctx,
                Style::new(self.theme, self.lang.clone()),
                &self.profile.data,
                tt_automation_ui::LibraryMode::Choose(d.preset),
            ),
            "edit.info" | "edit.warning" => self.wake_info(),
            "edit.hour.up" => d.spin(true, 1),
            "edit.hour.down" => d.spin(true, -1),
            "edit.minute.up" => d.spin(false, 1),
            "edit.minute.down" => d.spin(false, -1),
            "edit.repeat.0" => d.once = false,
            "edit.repeat.1" => d.once = true,
            "edit.calendar" => {
                let current = d.parse_date().unwrap_or(self.time.date_naive());
                e.calendar = current.with_day(1);
            }
            "edit.days.0" => d.days = [true; 7],
            "edit.days.1" => d.days = [false, true, true, true, true, true, false],
            "edit.days.2" => d.days = [true, false, false, false, false, false, true],
            "edit.days.3" => d.days = [false; 7],
            _ => {
                if let Some(a) = id
                    .strip_prefix("edit.action.")
                    .and_then(dashboard::action_index)
                {
                    d.action = a;
                }
                if let Some(i) = item(id, "edit.day.", 7) {
                    d.days[i] = !d.days[i];
                }
                if let Some(i) = item(id, "edit.after.", DELAYS.len())
                    && let Err(msg) = d.delay(DELAYS[i], self.scheduler.now())
                {
                    e.error = self.lang.t(msg);
                }
                if let Some(i) = item(id, "edit.at.", TIMES.len()) {
                    d.set_time(NaiveTime::parse_from_str(TIMES[i], "%H:%M")?);
                }
            }
        }
        Ok(())
    }
    pub fn request_save(&mut self, ctx: &mut Context) -> Result<()> {
        let Some(e) = &mut self.editor else {
            return Ok(());
        };
        if e.is_closing() || self.studio.is_some() || e.calendar.is_some() {
            return Ok(());
        }
        let plan = match e.draft.plan(&self.lang) {
            Ok(p) => p,
            Err(key) => {
                e.error = self.lang.t(key);
                return Ok(());
            }
        };
        if let Some(id) = plan.wake_preset_id {
            self.reload_automation()?;
            if !self.automation.presets.iter().any(|p| p.id == id) {
                if let Some(editor) = &mut self.editor {
                    editor.error = self.lang.t("Adv.Missing");
                }
                return Ok(());
            }
        }
        let Some(e) = &mut self.editor else {
            return Ok(());
        };
        let issues = self.scheduler.validate(&plan);
        if !issues.is_empty() {
            e.error = issues
                .into_iter()
                .map(|k| self.lang.t(k))
                .collect::<Vec<_>>()
                .join(" ");
            return Ok(());
        }
        if plan.action.is_shutdown_or_restart() && self.scheduler.follows_wake(&plan)? {
            let key = action_key(plan.action);
            self.dialog = Some(Dialog::new(
                &self.lang,
                &format!("Locked{key}Title"),
                self.t(&format!("Locked{key}Body")),
                &[
                    ("Cancel", Button::Text),
                    (&format!("Ordinary{key}"), Button::Primary),
                    (&format!("AllowLocked{key}"), Button::Danger),
                ],
                Confirm::SavePower(plan),
            ));
            Ok(())
        } else {
            self.commit_plan(ctx, plan, false)
        }
    }
    pub fn commit_plan(
        &mut self,
        ctx: &mut Context,
        mut plan: Schedule,
        force: bool,
    ) -> Result<()> {
        let Some(e) = &mut self.editor else {
            return Ok(());
        };
        if e.is_closing()
            || e.draft.plan(&self.lang).ok().as_ref() != Some(&plan)
            || self.studio.is_some()
        {
            return Ok(());
        }
        if force && plan.action.is_shutdown_or_restart() && self.scheduler.follows_wake(&plan)? {
            plan.locked_retry_for = Some(plan.action);
        }
        if let Err(error) = self.scheduler.save(&plan) {
            log(
                &self.profile.data,
                &format!("Schedule not saved: {error:#}"),
            );
            e.error = self
                .lang
                .format("RegisterError", &[&self.lang.t(&error.to_string())]);
            return Ok(());
        }
        let added = !e.editing;
        let text = self.fmt(if added { "Added" } else { "Saved" }, &[&plan.name]);
        if self.filter.is_some_and(|a| a != plan.action)
            || !plan
                .name
                .to_lowercase()
                .contains(&self.query.trim().to_lowercase())
        {
            self.filter = None;
            self.query.clear();
        }
        self.notice(ctx, text, None);
        self.refresh_after_change()?;
        let intent = if matches!(self.page, Page::Home | Page::Upcoming) {
            Intent::Dismiss
        } else {
            Intent::Page(Page::Home)
        };
        self.finish_editor(
            ctx,
            intent,
            plan.action == PowerAction::Wake && plan.enabled,
        )
    }
}
fn item(id: &str, prefix: &str, len: usize) -> Option<usize> {
    id.strip_prefix(prefix)?
        .parse::<usize>()
        .ok()
        .filter(|&i| i < len)
}

impl Desktop {
    pub fn paint_editor(&mut self, ui: &mut Ui) {
        let Some(e) = self.editor.as_mut() else {
            return;
        };
        let closing = e.is_closing();
        let fraction = if ui.motion {
            e.fraction(ui.now)
        } else if closing {
            0.
        } else {
            1.
        };
        e.last_painted = fraction;
        let e = self.editor.as_ref().unwrap();
        let playing = ui.motion
            && if closing {
                fraction > 0.
            } else {
                fraction < 1.
            };
        if playing {
            ui.animate();
        }
        let custom = self.customized(Page::Editor) && !e.show_all;
        let show_toggle = self.custom_active() && self.appearance().changed(Page::Editor);
        let inset = if ui.w < 580. { 5. } else { 10. };
        let w = (ui.w - 2. * inset).min(520.);
        // Move paint, native edits and hit targets on the same pixel grid.
        let scale = ui.dpi.max(1) as f32 / 96.;
        let dx = ((1. - fraction) * (w + inset) * scale).round() / scale;
        let area = r(ui.w - inset - w + dx, inset, w, ui.h - 2. * inset);
        let pad = if area.w < 435. { 16. } else { 24. };
        ui.modal();
        ui.cover(if closing { "" } else { "edit.dismiss" }, ui.bounds());
        ui.fill(
            ui.bounds(),
            0.,
            opacity(ui.p.scrim, (fraction * 255.) as u8),
        );
        ui.cover("", area);
        if closing {
            ui.passive();
        }
        ui.fill(area, 26., ui.p.surface);
        if ui.space() {
            ui.outline(area, 26., ui.p.outline, 1.);
        }
        let inner = area.pad(pad, 0.);
        let title = inner.top(76.);
        let sw = title.end(92.).left(48.).mid(48., 36.);
        let label = ui.t(if e.draft.enabled { "Active" } else { "Paused" });
        let toggle_w = (ui.width(&label, 13.) + 10.).clamp(43., 92.);
        let active = title.cut(102.).end(toggle_w);
        let mut words = title.left(active.x - title.x - 4.);
        if show_toggle {
            ui.icon_button(
                "edit.all",
                words.end(38.).mid(36., 36.),
                if custom { "Library" } else { "Layout" },
                ui.t(if custom {
                    "ShowAllFields"
                } else {
                    "ShowLayout"
                }),
            );
            words = words.cut(40.);
        }
        ui.text(
            words,
            ui.t(if e.editing {
                "EditSchedule"
            } else {
                "NewSchedule"
            }),
            22.,
            ui.p.ink,
            600,
            Align::Start,
        );
        ui.text(active, label, 13., ui.p.muted, 400, Align::End);
        ui.toggle("edit.active", sw, e.draft.enabled, true);
        ui.icon_button(
            "edit.close",
            title.end(32.).mid(36., 36.),
            "Close",
            ui.t("Close"),
        );
        let footer_h = if e.error.is_empty() {
            101.
        } else {
            (ui.measure(&e.error, 13., inner.w).1 + 78.).clamp(105., 175.)
        };
        let footer = inner.last(footer_h);
        ui.rule(footer.x, footer.y, footer.w);
        if e.error.is_empty() {
            ui.label(footer.top(43.), e.preview(ui, self.time), 14., ui.p.on_soft);
        } else {
            let region = footer.top(footer.h - 62.);
            ui.wrap(region, &e.error, 13., ui.p.danger);
            ui.cover("edit.error", region);
            ui.tip("edit.error", &e.error);
        }
        let save = ui.t(if e.editing {
            "SaveChanges"
        } else {
            "AddSchedule"
        });
        let width = (ui.width(&save, 14.) + 42.).clamp(92., inner.w - 114.);
        let button = footer.last(60.).top(40.);
        ui.button("edit.save", button.end(width), save, "", Button::Primary);
        let cancel = ui.t("Cancel");
        ui.button(
            "edit.cancel",
            button
                .cut(width + 8.)
                .end((ui.width(&cancel, 14.) + 40.).min(inner.w - width - 9.)),
            cancel,
            "",
            Button::Text,
        );
        let top = if ui.h < 655. { 64. } else { 72. };
        let view = r(
            inner.x,
            area.y + top,
            inner.w,
            area.h - top - footer.h - 10.,
        );
        ui.wheel("editor", area);
        ui.clip(view.inset(-2.));
        if custom {
            self.free_section(ui, Page::Editor, view);
        } else {
            let heights = PARTS.map(|key| e.part_height(ui, key, view.w));
            // Each part already has bottom padding. Keep the last row fully
            // visible at the default window size, even with a wake warning.
            let gap = 7.;
            let content = heights.iter().sum::<f32>() + (heights.len() - 1) as f32 * gap;
            let scroll = &mut self.editor.as_mut().unwrap().scroll;
            scroll.fit(view.h, content);
            let mut y = view.y - scroll.offset;
            for (key, h) in PARTS.iter().zip(heights) {
                self.edit_part(ui, key, r(view.x, y, view.w, h));
                y += h + gap;
            }
        }
        ui.unclip();
        let e = self.editor.as_mut().unwrap();
        e.scroll.bar(
            ui,
            "editor.scroll",
            r(area.right() - 16., view.y, 15., view.h),
        );
        if let Some(month) = e.calendar {
            calendar(
                ui,
                area,
                month,
                e.draft.parse_date(),
                self.time.date_naive(),
            );
        }
        if closing {
            ui.interactive();
        }
    }
    pub fn edit_part(&self, ui: &mut Ui, key: &str, rect: Rect) {
        let Some(e) = self.editor.as_ref() else {
            return;
        };
        let d = &e.draft;
        let small = rect.w < 412.;
        match key {
            "edit.action" => {
                let w = (rect.w + 8.) / 4. - 8.;
                let h = if small { 68. } else { 80. };
                for (i, a) in ACTIONS.into_iter().enumerate() {
                    let name = action_key(a);
                    let k = format!("edit.action.{name}");
                    let tile = r(rect.x + (w + 8.) * i as f32, rect.y, w, h);
                    let active = a == d.action;
                    ui.fill(tile, 17., if active { ui.p.hero } else { ui.p.subtle });
                    if active {
                        ui.outline(tile.inset(0.4), 17., ui.p.primary, 1.65);
                    }
                    ui.hit(&k, tile);
                    ui.state(&k, tile, 17.);
                    action_icon(ui, a, tile.top(h - 24.), if small { 32. } else { 40. });
                    let text = ui.t(name);
                    ui.tip(&k, &text);
                    let size = (13. * (w - 8.) / ui.width(&text, 13.).max(1.)).clamp(11., 13.);
                    ui.text(
                        tile.last(30.).top(22.),
                        text,
                        size,
                        if active { ui.p.primary } else { ui.p.ink },
                        500,
                        Align::Center,
                    );
                }
                if d.action == PowerAction::Wake {
                    let b = rect.top(40.).shift(0., h + 10.);
                    ui.button(
                        "edit.preset",
                        b.cut(48.),
                        ui.t("Adv.Presets"),
                        "Play",
                        Button::Tonal,
                    );
                    ui.icon_button("edit.info", b.end(40.), "Info", ui.t("WakeInfo"));
                    let name = e.preset_name(&ui.l, &self.automation);
                    let mut line = b.top(26.).shift(0., 45.);
                    if self.has_warnings() {
                        let label = ui.t(self.wake_title());
                        let natural = ui.width(&label, 13.) + 44.;
                        let compact = natural + 104. > line.w;
                        let alert = line.end(if compact { line.h } else { natural });
                        line = line.cut(alert.w + 8.);
                        ui.hit("edit.warning", alert);
                        ui.fill(alert, 13., ui.p.warning_soft);
                        ui.state("edit.warning", alert, 13.);
                        let slot = if compact { alert } else { alert.left(34.) };
                        ui.icon(slot.mid(16., 16.), "Warning", ui.p.warning);
                        if !compact {
                            ui.label(alert.skip(33.).cut(9.), label, 13., ui.p.warning);
                        }
                        ui.tip("edit.warning", self.wake_messages().join("\n"));
                    }
                    ui.label(line, &name, 13., ui.p.muted);
                    ui.tip("edit.preset", name);
                }
            }
            "edit.name" => ui.field_style(
                "edit.name",
                rect.top(44.),
                &d.name,
                &ui.t("Name"),
                Input::Text,
                14.,
                Align::Start,
                200,
            ),
            "edit.time" => {
                ui.label(rect.top(27.), ui.t("Time"), 14., ui.p.ink);
                ui.text(
                    rect.top(27.).skip(70.),
                    ui.t("Time24"),
                    13.,
                    ui.p.muted,
                    400,
                    Align::End,
                );
                let w = ((rect.w - 28.) * 0.5).min(150.);
                let b = rect.top(66.).shift(0., 31.);
                for (id, value, x) in [
                    ("edit.hour", &d.hour, b.cx() - w - 14.),
                    ("edit.minute", &d.minute, b.cx() + 14.),
                ] {
                    let field = r(x, b.y, w, b.h);
                    ui.fill(field, 15., ui.p.subtle);
                    ui.field_style(
                        id,
                        field.cut(39.),
                        value,
                        "—",
                        Input::Time,
                        if w < 115. { 30. } else { 38. },
                        Align::Center,
                        2,
                    );
                    if clock_number(value, if id == "edit.hour" { 24 } else { 60 }).is_none() {
                        ui.outline(field.inset(0.8), 14.2, ui.p.danger, 1.6);
                    } else if ui.focused(id) {
                        ui.outline(field.inset(0.9), 14.1, ui.p.focus, 1.8);
                    } else if ui.hovered(id) {
                        ui.outline(field.inset(0.5), 14.5, ui.p.ink, 1.);
                    }
                    ui.wheel(id, field);
                    for (up, arrow, box_) in [
                        (true, "Up", field.end(39.).top(33.)),
                        (false, "Down", field.end(39.).last(33.)),
                    ] {
                        let k = format!("{id}.{}", if up { "up" } else { "down" });
                        ui.hit(&k, box_);
                        ui.state(&k, box_.inset(2.), 11.);
                        ui.icon(box_.mid(16., 16.), arrow, ui.p.muted);
                    }
                }
                ui.digits(b.mid(27., 62.), ":", 29., ui.p.ink, 600, Align::Center);
            }
            "edit.quick" => {
                let delays = DELAYS.map(|n| {
                    if n < 60 {
                        ui.fmt("Minutes", &[&n])
                    } else {
                        ui.fmt("Hours", &[&(n / 60)])
                    }
                });
                let lines = if small { 2 } else { 1 };
                quick_row(
                    ui,
                    "edit.after",
                    rect.top(37. * lines as f32),
                    &ui.t("In"),
                    &delays,
                    lines,
                );
                quick_row(
                    ui,
                    "edit.at",
                    rect.top(37. * lines as f32).shift(0., 37. * lines as f32),
                    &ui.t("At"),
                    &TIMES.map(String::from),
                    lines,
                );
            }
            "edit.when" => {
                ui.label(rect.top(25.), ui.t("When"), 14., ui.p.ink);
                let segment = rect.top(44.).shift(0., 31.);
                controls::segment(
                    ui,
                    "edit.repeat",
                    segment,
                    &[ui.t("RepeatShort"), ui.t("OnceShort")],
                    usize::from(d.once),
                );
                let line = rect.top(45.).shift(0., 85.);
                if d.once {
                    ui.field_style(
                        "edit.date",
                        line.cut(58.),
                        &d.date,
                        "YYYY-MM-DD",
                        Input::IsoDate,
                        14.,
                        Align::Start,
                        10,
                    );
                    ui.icon_button("edit.calendar", line.end(46.), "Calendar", ui.t("PickDate"));
                } else {
                    let w = (line.w / 7.).min(40.);
                    let delta = (line.w - w) / 6.;
                    for k in 0..7 {
                        let i = (k + 1) % 7;
                        let rect = r(line.x + delta * k as f32, line.cy() - w / 2., w, w);
                        let hit = format!("edit.day.{i}");
                        ui.hit(&hit, rect);
                        ui.fill(
                            rect,
                            w / 2.,
                            if d.days[i] { ui.p.primary } else { ui.p.subtle },
                        );
                        ui.state(&hit, rect, w / 2.);
                        let day = format::day(&ui.l, i as u8);
                        ui.tip(&hit, &day);
                        let size = (13. * (w - 3.) / ui.width(&day, 13.).max(1.)).clamp(10., 13.);
                        ui.text(
                            rect,
                            day,
                            size,
                            if d.days[i] { ui.p.on_primary } else { ui.p.ink },
                            500,
                            Align::Center,
                        );
                    }
                    let (names, widths, span) = repeat_labels(ui);
                    let columns = if span <= line.w { 4 } else { 2 };
                    let mut x = line.x
                        + if columns == 4 {
                            (line.w - span) / 2.
                        } else {
                            0.
                        };
                    for (i, label) in names.iter().enumerate() {
                        let w = if columns == 4 {
                            widths[i]
                        } else {
                            line.w / 2. - 3.
                        };
                        let b = r(x, line.bottom() + 5. + (i / columns) as f32 * 34., w, 31.);
                        pill(ui, &format!("edit.days.{i}"), b, label);
                        x = if (i + 1) % columns == 0 {
                            line.x
                        } else {
                            x + w + 6.
                        };
                    }
                }
            }
            _ => {}
        }
    }
}
fn repeat_labels(ui: &Ui) -> ([String; 4], [f32; 4], f32) {
    let names = ["EveryDay", "Weekdays", "Weekends", "Clear"].map(|key| ui.t(key));
    let widths = names.each_ref().map(|n| (ui.width(n, 13.) + 20.).max(42.));
    let span = widths.iter().sum::<f32>() + 18.;
    (names, widths, span)
}
fn pill(ui: &mut Ui, id: &str, rect: Rect, label: &str) {
    ui.hit(id, rect);
    ui.tip(id, label);
    ui.fill(rect, rect.h * 0.5, ui.p.subtle);
    ui.state(id, rect, rect.h * 0.5);
    let size = (13. * (rect.w - 8.) / ui.width(label, 13.).max(1.)).clamp(10., 13.);
    ui.text(rect.pad(2., 0.), label, size, ui.p.ink, 400, Align::Center);
}
fn quick_row(ui: &mut Ui, id: &str, rect: Rect, key: &str, items: &[String; 5], lines: usize) {
    let left = (ui.width(key, 13.) + 12.).clamp(38., 80.);
    ui.label(rect.left(left - 3.).top(32.), key, 13., ui.p.muted);
    let columns = if lines == 1 { 5 } else { 3 };
    let max = (rect.w - left + 5.) / columns as f32 - 5.;
    let mut x = rect.x + left;
    for (i, item) in items.iter().enumerate() {
        let width = (ui.width(item, 13.) + 20.).max(47.).min(max);
        let b = r(x, rect.y + 37. * (i / columns) as f32, width, 32.);
        pill(ui, &format!("{id}.{i}"), b, item);
        x = if (i + 1) % columns == 0 {
            rect.x + left
        } else {
            x + width + 5.
        };
    }
}

fn calendar(
    ui: &mut Ui,
    drawer: Rect,
    month: NaiveDate,
    selection: Option<NaiveDate>,
    today: NaiveDate,
) {
    ui.modal();
    ui.cover("calendar.dismiss", ui.bounds());
    ui.fill(ui.bounds(), 0., ui.p.scrim);
    let card = drawer.mid((drawer.w - 30.).min(368.), 398.);
    ui.fill(card, 23., ui.p.surface);
    ui.outline(card, 23., ui.p.outline, 1.);
    ui.cover("", card);
    let inner = card.inset(16.);
    let head = inner.top(42.);
    ui.icon_button(
        "calendar.prev",
        head.left(38.),
        "Back",
        ui.t("Audit.Previous"),
    );
    ui.text(
        head.pad(45., 0.),
        format::date(&ui.l, month, "month"),
        17.,
        ui.p.ink,
        600,
        Align::Center,
    );
    let bx = head.end(38.);
    ui.hit("calendar.next", bx);
    ui.state("calendar.next", bx, 19.);
    let c = bx.center();
    let dir = if ui.l.rtl { -1. } else { 1. };
    ui.line(
        pt(c.x - 4. * dir, c.y - 7.),
        pt(c.x + 4. * dir, c.y),
        ui.p.muted,
        1.7,
    );
    ui.line(
        pt(c.x + 4. * dir, c.y),
        pt(c.x - 4. * dir, c.y + 7.),
        ui.p.muted,
        1.7,
    );
    let w = inner.w / 7.;
    for i in 0..7 {
        ui.text(
            r(inner.x + w * i as f32, inner.y + 46., w, 33.),
            format::day(&ui.l, (i + 1) % 7),
            12.,
            ui.p.muted,
            500,
            Align::Center,
        );
    }
    let offset = month.weekday().num_days_from_monday();
    for i in 0..31 {
        let Some(day) = month.checked_add_days(Days::new(i)) else {
            break;
        };
        if day.month() != month.month() {
            break;
        }
        let index = offset + i as u32;
        let cell = r(
            inner.x + w * (index % 7) as f32,
            inner.y + 80. + 40. * (index / 7) as f32,
            w,
            40.,
        )
        .mid(36., 36.);
        let id = format!("calendar.day.{}", day.day());
        ui.hit(&id, cell);
        let on = selection == Some(day);
        if on {
            ui.fill(cell, 18., ui.p.primary);
        } else if day == today {
            ui.outline(cell, 18., ui.p.primary, 1.2);
        }
        ui.state(&id, cell, 18.);
        ui.text(
            cell,
            day.day().to_string(),
            14.,
            if on { ui.p.on_primary } else { ui.p.ink },
            500,
            Align::Center,
        );
    }
    ui.button(
        "calendar.today",
        inner.last(38.).left(136.),
        ui.t("Today"),
        "",
        Button::Tonal,
    );
    ui.button(
        "calendar.close",
        inner.last(38.).end(118.),
        ui.t("Close"),
        "",
        Button::Text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_has_continuous_endpoints_at_each_refresh_rate() {
        assert_eq!(travel(-0.01, ENTER), 0.);
        assert_eq!(travel(0., ENTER), 0.);
        assert_eq!(travel(ENTER, ENTER), 1.);
        assert!(travel(1. / 60., ENTER) < 0.05);
        for hz in [60, 90, 120, 144, 165, 240] {
            let mut last = 0.;
            for n in 1..=hz {
                let x = travel(n as f64 / hz as f64, ENTER);
                assert!((last..=1.).contains(&x));
                assert!(x - last <= 1.8 / (hz as f32 * ENTER as f32));
                last = x;
            }
            assert_eq!(last, 1.);
        }
    }

    #[test]
    fn reversing_mid_slide_uses_the_last_visible_position() -> Result<()> {
        let (_folder, mut app, mut ctx) = crate::tests::Sandbox::desktop()?;
        ctx.motion = true;
        app.show_editor(&mut ctx, PowerAction::Wake, None);
        let at = ctx.now;
        let prior = app.editor.as_ref().unwrap().fraction(at + 0.065);
        app.editor.as_mut().unwrap().last_painted = prior;
        ctx.now += 0.091;
        app.finish_editor(&mut ctx, Intent::Dismiss, false)?;
        let e = app.editor.as_ref().unwrap();
        assert!((0.1..0.8).contains(&prior));
        assert_eq!(e.fraction(ctx.now), prior);
        assert!(e.fraction(ctx.now + EXIT * 0.5) < prior);
        assert!(e.fraction(ctx.now + EXIT) < 0.001);
        Ok(())
    }

    #[test]
    fn unsaved_warning_tracks_only_the_effective_plan() {
        let mut e = Editor::new(Local::now().fixed_offset(), None, PowerAction::Sleep, 0.);
        e.original.hour = "07".into();
        e.draft.hour = "７".into();
        e.draft.preset = Some(Uuid::new_v4());
        e.draft.once = true;
        e.draft.date = "2030-01-12".into();
        assert!(e.dirty());
        e.draft.once = false;
        assert!(!e.dirty());
        e.draft.minute.clear();
        assert!(e.dirty());
        e.draft.minute = e.original.minute.clone();
        e.draft.days[0] = true;
        assert!(e.dirty());
        e.original.once = true;
        e.draft.once = true;
        e.draft.date = e.original.date.clone();
        assert!(!e.dirty());
        e.draft.date.clear();
        assert!(e.dirty());
        e.draft.date = e.original.date.clone();
        e.draft.action = PowerAction::Wake;
        e.original.action = PowerAction::Wake;
        assert!(e.dirty());
    }

    #[test]
    fn time_stepper_carries_across_hours_and_midnight_in_both_directions() {
        let mut d = Draft::new(Local::now().fixed_offset(), None, PowerAction::Wake);
        for (hour, min, by_hour, amount, next_h, next_m) in [
            ("09", "59", false, 1, "10", "00"),
            ("00", "00", false, -1, "23", "59"),
            ("23", "59", false, 1, "00", "00"),
            ("23", "40", true, 1, "00", "40"),
            ("٩", "٥٩", false, 1, "10", "00"),
            ("१२", "१३", true, -1, "11", "13"),
            ("００", "５９", false, -1, "00", "58"),
            ("", "00", true, 1, "00", "00"),
            ("25", "", false, -1, "25", "59"),
            ("9", "x", true, 1, "10", "x"),
        ] {
            d.hour = hour.into();
            d.minute = min.into();
            d.spin(by_hour, amount);
            assert_eq!((d.hour.as_str(), d.minute.as_str()), (next_h, next_m));
        }
        assert!(d.parse_time().is_none());
        for invalid in [" ", "+1", "-", "005", "24", "--", "9f"] {
            assert!(clock_number(invalid, 24).is_none());
        }
    }
}
