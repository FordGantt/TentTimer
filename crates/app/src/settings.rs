use super::*;
use crate::format::action_key;
use controls::Confirm;
use std::path::Path;
use tt_scheduler::{RegistrationState, ResumeRequest, RunOutcome, TimerEvidence};

const GUIDE: &str = "wake-timer-guide.state";
#[cfg(test)]
mod tests;

const THEMES: [&str; 5] = ["System", "Light", "Dark", "Custom", "Space"];
// v1 represented disabled protection with a zero threshold, even when
// PauseForActiveUse remained true. Display its default without writing it.
pub(super) fn idle_enabled(settings: &Settings) -> bool {
    settings.pause_for_active_use && settings.idle_threshold_seconds > 0
}

fn idle_display(settings: &Settings) -> u32 {
    match settings.idle_threshold_seconds {
        0 => Settings::default().idle_threshold_seconds,
        value => value,
    }
}

pub(super) struct StandbyOption {
    pub title: String,
    pub description: String,
    pub on: bool,
}

pub struct Numbers {
    pub warning: String,
    pub idle: String,
}
impl From<&Settings> for Numbers {
    fn from(s: &Settings) -> Self {
        Self {
            warning: s.reminder_seconds.to_string(),
            idle: idle_display(s).to_string(),
        }
    }
}
pub fn wake_read(dir: &Path) -> bool {
    read_marker(dir, "read")
}
fn read_marker(dir: &Path, test: &str) -> bool {
    tt_store::read_bytes(&dir.join(GUIDE), 32)
        .ok()
        .flatten()
        .is_some_and(|bytes| bytes == test.as_bytes())
}
impl Desktop {
    pub fn refresh_capabilities(&mut self) {
        self.capabilities = self.scheduler.capabilities();
        if !self.marked_wake
            && !self.wake_was_off
            && self.capabilities.wake_timers_known
            && !self.capabilities.timers_enabled()
        {
            let _ = tt_store::write_bytes(&self.profile.data.join(GUIDE), b"off");
            self.wake_was_off = true;
        }
    }
    pub fn offer_wake(&mut self, _ctx: &mut Context, activated: bool) -> Result<()> {
        if self.marked_wake
            || self.wake_offered
            || self.editor.is_some()
            || self.studio.is_some()
            || self.dialog.is_some()
        {
            return Ok(());
        }
        let enabled = self.capabilities.timers_enabled();
        let saw_off = self.wake_was_off || read_marker(&self.profile.data, "off");
        if !activated {
            if !enabled {
                return Ok(());
            }
            let first = !self.wake_checked;
            self.wake_checked = true;
            if !saw_off && !(first && self.scheduler.has_pending_wake()?) {
                return Ok(());
            }
        }
        self.wake_offered = true;
        if enabled && saw_off {
            self.wake_was_off = false;
            let _ = tt_store::write_bytes(&self.profile.data.join(GUIDE), b"shown");
        }
        self.wake_info();
        Ok(())
    }
    fn history_warning(&self) -> Option<&'static str> {
        let run = self
            .plans
            .iter()
            .find(|r| {
                r.kind == EntryKind::Past && r.action == PowerAction::Wake && r.run.is_some()
            })?
            .run
            .as_ref()?;
        if self.time - run.ran_at >= chrono::TimeDelta::hours(24) {
            return None;
        }
        match run.outcome {
            RunOutcome::SkippedLate if run.detail.as_deref() == Some("ResumedLate") => {
                Some("WakeResumedLate")
            }
            RunOutcome::SkippedLate => Some("WakeMissed"),
            RunOutcome::WakeUnconfirmed => Some("UnknownWake"),
            _ => None,
        }
    }
    fn warning_keys(&self) -> Vec<&'static str> {
        let mut warnings = self
            .capabilities
            .assess(self.settings.use_modern_standby)
            .warnings;
        if let Some(key) = self.history_warning() {
            warnings.push(key);
        }
        let health = self.scheduler.health();
        if health.registration_problem() {
            warnings.push("WakeRepairFailed");
        }
        if matches!(
            health.backup,
            ResumeRequest::Failed | ResumeRequest::Unsupported
        ) {
            warnings.push("WakeBackupFailed");
        }
        if health.evidence == TimerEvidence::NotListed {
            warnings.push("WakeUnlisted");
        }
        warnings
    }
    pub fn has_warnings(&self) -> bool {
        !self.warning_keys().is_empty()
    }
    pub fn wake_messages(&self) -> Vec<String> {
        self.warning_keys().iter().map(|s| self.t(s)).collect()
    }
    pub fn wake_title(&self) -> &'static str {
        match self.warning_keys().len() {
            0 => "WakeInfo",
            1 if self.history_warning().is_some() => "LastWake",
            _ => "WakeLimited",
        }
    }
    pub(super) fn wake_settings_fallback(&self, page: Page) -> bool {
        page == Page::Settings
            && self.customized(page)
            && !self
                .appearance()
                .slots(page)
                .any(|s| !s.hidden && s.module().template == "wakeInfo")
    }

    pub fn wake_info(&mut self) {
        self.refresh_capabilities();
        self.show_wake_guide();
    }

    fn show_wake_guide(&mut self) {
        let mut lines = self.wake_messages();
        lines.push(self.t("WakeScope"));
        lines.push(self.t("WakeTimerHelp"));
        lines.extend(
            self.capabilities
                .assess(self.settings.use_modern_standby)
                .guidance
                .iter()
                .map(|s| self.t(s)),
        );
        let health = self.scheduler.health();
        if let Some(slot) = health.next {
            lines.push(
                self.fmt(
                    "WakePlanned",
                    &[&slot
                        .due
                        .with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")],
                ),
            );
            if health.registration == Some(RegistrationState::Ready) {
                lines.push(self.t("WakeRegistered"));
            }
            let key = match health.evidence {
                TimerEvidence::Listed => "WakeListed",
                TimerEvidence::AccessRequired => "WakeAccess",
                TimerEvidence::Unavailable => "WakeCheckUnavailable",
                _ => "",
            };
            if !key.is_empty() {
                lines.push(self.t(key));
            }
            if health.backup == ResumeRequest::Accepted {
                lines.push(self.t("WakeBackup"));
            }
        }
        let mut dialog = Dialog::new(
            &self.lang,
            self.wake_title(),
            String::new(),
            &[("GotIt", Button::Primary)],
            Confirm::Wake,
        );
        if self.wake_settings_fallback(self.page)
            && self.capabilities.supports_modern_standby()
            && self.studio.is_none()
        {
            let (title, description) = self.setting_text("modern");
            lines.retain(|line| line != &description);
            dialog.standby = Some(StandbyOption {
                title,
                description,
                on: self.settings.use_modern_standby,
            });
        }
        dialog.description = lines.join("\n\n");
        self.dialog = Some(dialog);
    }

    fn toggle_standby(&mut self) -> Result<()> {
        if self.studio.is_none() && self.capabilities.supports_modern_standby() {
            self.edit(|s| s.use_modern_standby = !s.use_modern_standby)?;
            if self.monitor.is_some() {
                self.scheduler.refresh();
            }
        }
        Ok(())
    }

    pub(super) fn toggle_guide_standby(&mut self) -> Result<()> {
        let Some(current) = self.dialog.as_ref().filter(|d| d.standby.is_some()) else {
            return Ok(());
        };
        let offset = current.scroll.offset;
        self.toggle_standby()?;
        // The guidance changes with the selected sleep path. Updating the
        // dialog must neither acknowledge it nor move the user back to the top.
        self.show_wake_guide();
        if let Some(dialog) = &mut self.dialog {
            dialog.scroll.offset = offset;
        }
        Ok(())
    }
    pub fn dropdown(&mut self, ctx: &Context, id: &str) {
        let (list, selected) = match id {
            "language" | "appearance.language" => {
                let choices = LANGUAGES
                    .iter()
                    .map(|&(key, name, _)| {
                        (
                            key.into(),
                            if key.is_empty() {
                                self.t("SystemLanguage")
                            } else {
                                name.into()
                            },
                        )
                    })
                    .collect();
                (choices, self.settings.language.clone())
            }
            "theme" => (
                self.themes()
                    .iter()
                    .map(|&n| (n.into(), self.t(&format!("Theme{n}"))))
                    .collect(),
                self.settings.theme.clone(),
            ),
            "filter" => {
                let mut v = vec![("".to_owned(), self.t("AllActions"))];
                v.extend(ACTIONS.iter().map(|&a| {
                    let key = action_key(a);
                    (key.into(), self.t(key))
                }));
                (v, self.filter.map_or("", action_key).into())
            }
            _ => return,
        };
        self.menu = Some(Menu::new(id, list, selected, ctx.now));
    }
    pub fn pick(&mut self, ctx: &mut Context, key: &str, value: &str) -> Result<()> {
        match key {
            "language" | "appearance.language" => {
                if self.settings.language != value && LANGUAGES.iter().any(|row| row.0 == value) {
                    self.edit(|s| s.language = value.to_owned())?;
                    self.lang = Locale::new(value);
                    ctx.refresh_tray();
                    self.scroll.offset = 0.;
                }
            }
            "theme" => self.set_theme(ctx, value)?,
            "filter" => {
                self.filter = dashboard::action_index(value);
                self.scroll.offset = 0.;
            }
            "adv.timeout" => self.set_timeout(value)?,
            _ if self.studio.is_some() => self.pick_studio(ctx, key, value)?,
            _ => {}
        }
        Ok(())
    }
    fn themes(&self) -> &'static [&'static str] {
        &THEMES[..if self.settings.space_unlocked { 5 } else { 4 }]
    }
    pub fn set_theme(&mut self, ctx: &mut Context, key: &str) -> Result<()> {
        if !self.themes().contains(&key) {
            return Ok(());
        }
        if key == "Custom" {
            self.open_studio(ctx);
            return Ok(());
        }
        if self.settings.theme != key {
            self.edit(|s| s.theme = key.to_owned())?;
            self.sync_theme(ctx.now);
        }
        Ok(())
    }
    pub fn commit_number(&mut self, id: &str) -> Result<()> {
        if id == "number.idle" && !idle_enabled(&self.settings) {
            self.inputs.idle = idle_display(&self.settings).to_string();
            return Ok(());
        }
        let warn = id == "number.warning";
        let slot = if warn {
            &mut self.inputs.warning
        } else {
            &mut self.inputs.idle
        };
        let old = if warn {
            self.settings.reminder_seconds
        } else {
            self.settings.idle_threshold_seconds
        };
        let max = if warn { 600 } else { i32::MAX as u32 };
        let value = slot
            .parse::<u32>()
            .unwrap_or(old)
            .clamp(u32::from(!warn), max);
        *slot = value.to_string();
        if old == value {
            return Ok(());
        }
        if let Err(error) = self.edit(|s| {
            if warn {
                s.reminder_seconds = value;
            } else {
                s.idle_threshold_seconds = value;
            }
        }) {
            self.inputs = Numbers::from(&self.settings);
            return Err(error);
        }
        Ok(())
    }
    pub fn step_number(&mut self, id: &str, delta: i32) -> Result<()> {
        if id == "number.idle" && !idle_enabled(&self.settings) {
            return Ok(());
        }
        let warn = id == "number.warning";
        let slot = if warn {
            &mut self.inputs.warning
        } else {
            &mut self.inputs.idle
        };
        let n = slot.parse::<u32>().unwrap_or(0);
        *slot = n
            .saturating_add_signed(delta * if warn { 5 } else { 15 })
            .to_string();
        self.commit_number(id)
    }
    pub fn setting_click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        match id {
            "nav.advanced.link" => {
                self.navigate(Page::Advanced, ctx.now);
                self.reload_automation()?;
            }
            "settings.dry" if !self.profile.isolated => self.edit(|s| s.dry_run = !s.dry_run)?,
            "settings.modern" => self.toggle_standby()?,
            "settings.active" => {
                self.edit(|s| {
                    s.pause_for_active_use = !idle_enabled(s);
                    s.idle_threshold_seconds = idle_display(s);
                })?;
                self.inputs = Numbers::from(&self.settings);
            }
            "settings.start" if !self.profile.isolated => {
                tt_updates::set_startup(&self.exe, !self.startup)?;
                self.startup = tt_updates::startup_enabled(&self.exe)?;
                self.profile.finish_login_transfer(|| Ok(()))?;
            }
            "settings.update" if !self.profile.isolated => {
                self.edit(|s| s.check_for_updates = !s.check_for_updates)?;
                if self.settings.check_for_updates {
                    ctx.after(events::UPDATES, 400);
                } else {
                    ctx.cancel_timer(events::UPDATES);
                    self.updates.cancel();
                }
            }
            _ if id.starts_with("theme.") => self.set_theme(ctx, &id[6..])?,
            _ if id.starts_with("number.") => {
                if let Some((field, dir)) = id.rsplit_once('.') {
                    self.step_number(field, if dir == "up" { 1 } else { -1 })?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

const GROUPS: &[(&str, &[&str])] = &[
    ("Appearance", &["language", "theme"]),
    (
        "PowerSettings",
        &[
            "simulation",
            "warning",
            "active",
            "idle",
            "wakeInfo",
            "modern",
            "advanced",
        ],
    ),
    ("Startup", &["startup"]),
    ("Updates", &["updates"]),
];

pub fn joined_height(ui: &Ui, title: &str, desc: &str, w: f32, reserved: f32) -> f32 {
    let width = (w - reserved).max(80.);
    let base = ui.measure(title, 14., width).1;
    let help = if desc.is_empty() {
        0.
    } else {
        4. + ui.measure(desc, 13., width).1
    };
    (base + help + 26.).max(64.)
}
pub fn joined_text(ui: &mut Ui, rect: Rect, title: &str, desc: &str) {
    let h = ui.measure(title, 14., rect.w).1;
    if desc.is_empty() {
        ui.wrap(
            r(rect.x, rect.cy() - h * 0.5, rect.w, h + 1.),
            title,
            14.,
            ui.p.ink,
        );
        return;
    }
    let h2 = ui.measure(desc, 13., rect.w).1;
    let top = rect.cy() - (h + h2 + 4.) * 0.5;
    ui.wrap(r(rect.x, top, rect.w, h), title, 14., ui.p.ink);
    ui.wrap(r(rect.x, top + h + 4., rect.w, h2), desc, 13., ui.p.muted);
}
fn stepper(ui: &mut Ui, id: &str, box_: Rect, value: &str, on: bool) {
    ui.fill(box_, 12., ui.p.surface);
    let button_width = 34.;
    let f = box_.cut(2. * button_width);
    if on {
        ui.number_segment(id, f, value);
        ui.wheel(id, box_);
    } else {
        ui.text(f, value, 14., ui.p.muted, 400, Align::Center);
    }
    let mut hovered = ui.hovered(id);
    for (index, (name, icon)) in [("up", "Up"), ("down", "Down")].into_iter().enumerate() {
        let k = format!("{id}.{name}");
        let rect = box_
            .left(button_width)
            .shift(f.w + index as f32 * button_width, 0.);
        if on {
            ui.hit(&k, rect);
            ui.state(&k, rect.inset(2.), 9.);
            hovered |= ui.hovered(&k);
        }
        ui.icon(
            rect.mid(17., 17.),
            icon,
            if on { ui.p.ink } else { ui.p.muted },
        );
        ui.line(
            pt(rect.x, rect.y + 1.),
            pt(rect.x, rect.bottom() - 1.),
            ui.p.strong_outline,
            0.8,
        );
    }
    let focused = on && ui.focused(id);
    let line = if focused { 1.6 } else { 1. };
    ui.outline(
        box_.inset(line * 0.5),
        12. - line * 0.5,
        if focused {
            ui.p.focus
        } else if on && hovered {
            ui.p.ink
        } else {
            ui.p.strong_outline
        },
        line,
    );
}

impl Desktop {
    fn setting_text(&self, key: &str) -> (String, String) {
        let (title, desc) = match key {
            "simulation" => (
                "DryMode",
                if self.settings.dry_run {
                    "DryHelp"
                } else {
                    "DryOff"
                },
            ),
            "active" => ("ActiveProtection", "ActiveProtectionHelp"),
            "warning" => ("WarningSeconds", "WarningHelp"),
            "idle" => ("IdleThreshold", ""),
            "startup" => ("StartLogin", "StartupHelp"),
            "modern" => (
                "ModernStandby",
                if self.settings.use_modern_standby {
                    "ModernStandbyOn"
                } else if self.capabilities.hibernate {
                    "ModernStandbyOff"
                } else {
                    "NoHibernate"
                },
            ),
            "wakeInfo" => ("WakeInfo", "WakeScope"),
            "advanced" => ("Advanced", ""),
            "language" => ("Language", ""),
            _ => ("", ""),
        };
        (self.t(title), self.t(desc))
    }
    fn theme_cols(&self, width: f32) -> usize {
        let n = self.themes().len();
        if width >= (n as f32) * 107. - 10. {
            n
        } else if width > 308. {
            3
        } else {
            2
        }
    }
    pub fn setting_height(&self, ui: &Ui, key: &str, w: f32) -> f32 {
        if key == "theme" {
            let cols = self.theme_cols(w);
            return 50. + 92. * self.themes().len().div_ceil(cols) as f32;
        }
        if key == "updates" {
            return self.updates_height(ui, w);
        }
        if key == "language" {
            return if w < 298. { 98. } else { 72. };
        }
        if key == "modern" && !self.capabilities.supports_modern_standby() {
            return 0.;
        }
        let (title, desc) = self.setting_text(key);
        if matches!(key, "warning" | "idle" | "wakeInfo") && w < 382. {
            return joined_height(ui, &title, &desc, w, 0.) + 50.;
        }
        let res = if matches!(key, "warning" | "idle") {
            176.
        } else if key == "wakeInfo" {
            166.
        } else {
            70.
        };
        joined_height(ui, &title, &desc, w, res)
    }
    pub fn settings_page(&mut self, ui: &mut Ui, view: Rect) {
        let mut y = 0.;
        let mut rows = vec![];
        for &(title, items) in GROUPS {
            rows.push((title, y, 38., true, false));
            y += 38.;
            let mut first = true;
            for &item in items {
                let height = self.setting_height(ui, item, view.w);
                if height < 1. {
                    continue;
                }
                rows.push((item, y, height, false, !first));
                y += height;
                first = false;
            }
            y += 23.;
        }
        self.scroll.fit(view.h, y);
        for (key, top, h, heading, rule) in rows {
            let area = r(view.x, view.y + top - self.scroll.offset, view.w, h);
            if area.intersect(view).empty() {
                continue;
            }
            if heading {
                controls::section(ui, area, &ui.t(key));
            } else {
                if rule {
                    ui.rule(area.x, area.y, area.w);
                }
                self.setting_part(ui, key, area);
            }
        }
    }
    pub fn setting_part(&mut self, ui: &mut Ui, key: &str, b: Rect) {
        let (title, desc) = self.setting_text(key);
        match key {
            "language" => {
                let name = if self.settings.language.is_empty() {
                    ui.t("SystemLanguage")
                } else {
                    self.lang.name.into()
                };
                let w = (ui.width(&name, 14.) + 84.).clamp(136., 213.).min(b.w);
                let narrow = b.w < 298.;
                let end = if narrow {
                    b.last(54.).mid(b.w, 44.)
                } else {
                    b.end(w).mid(w, 46.)
                };
                joined_text(
                    ui,
                    if narrow { b.top(38.) } else { b.cut(w + 6.) },
                    &title,
                    "",
                );
                controls::chip(ui, "appearance.language", end, &name, "Globe");
                self.anchors.insert("appearance.language".to_owned(), end);
            }
            "theme" => {
                ui.label(b.top(47.), ui.t("Theme"), 14., ui.p.ink);
                let cols = self.theme_cols(b.w);
                let w = (b.w + 8.) / cols as f32 - 8.;
                for (i, &name) in self.themes().iter().enumerate() {
                    let k = format!("theme.{name}");
                    let tile = r(
                        b.x + i.rem_euclid(cols) as f32 * (w + 8.),
                        b.y + 47. + (i / cols) as f32 * 92.,
                        w,
                        83.,
                    );
                    let active = self.settings.theme == name;
                    let c = if active { ui.p.on_soft } else { ui.p.ink };
                    ui.fill(
                        tile,
                        17.,
                        if active {
                            ui.p.primary_soft
                        } else {
                            ui.p.subtle
                        },
                    );
                    if active {
                        ui.outline(tile.inset(0.3), 17., ui.p.primary, 1.8);
                    }
                    ui.hit(&k, tile);
                    ui.state(&k, tile, 17.);
                    ui.icon(tile.top(51.).mid(27., 27.), dashboard::icon_for(name), c);
                    let label = ui.t(&format!("Theme{name}"));
                    ui.tip(&k, &label);
                    let font = (14. * (w - 8.) / ui.width(&label, 14.).max(1.)).clamp(11., 14.);
                    ui.text(
                        tile.last(38.).pad(3., 0.),
                        label,
                        font,
                        c,
                        400,
                        Align::Center,
                    );
                }
            }
            "warning" | "idle" | "wakeInfo" => {
                let narrow = b.w < 382.;
                let text = if narrow {
                    b.top(b.h - 52.)
                } else {
                    b.cut(if key == "wakeInfo" { 166. } else { 176. })
                };
                joined_text(ui, text, &title, &desc);
                let end = if narrow {
                    b.last(53.).top(44.)
                } else {
                    b.end(153.).mid(153., 44.)
                };
                if key == "wakeInfo" {
                    ui.button(
                        "settings.wake.info",
                        end,
                        ui.t("WakeTimers"),
                        "Info",
                        Button::Tonal,
                    );
                } else if key == "warning" {
                    stepper(ui, "number.warning", end, &self.inputs.warning, true);
                } else {
                    stepper(
                        ui,
                        "number.idle",
                        end,
                        &self.inputs.idle,
                        idle_enabled(&self.settings),
                    );
                }
            }
            "updates" => self.updates_panel(ui, b),
            "advanced" => {
                ui.hit("nav.advanced.link", b);
                ui.state("nav.advanced.link", b.pad(0., 5.), 16.);
                ui.icon(b.left(45.).mid(21., 21.), "Tune", ui.p.muted);
                ui.label(b.skip(48.).cut(45.), title, 14., ui.p.ink);
                ui.icon(b.end(43.).mid(18., 18.), "Open", ui.p.muted);
            }
            _ => {
                let s = &self.settings;
                let (id, flag, enabled) = match key {
                    "simulation" => ("settings.dry", s.dry_run, !self.profile.isolated),
                    "active" => ("settings.active", idle_enabled(s), true),
                    "startup" => ("settings.start", self.startup, !self.profile.isolated),
                    "modern" => ("settings.modern", s.use_modern_standby, true),
                    _ => return,
                };
                joined_text(ui, b.cut(70.), &title, &desc);
                ui.toggle(id, b.end(49.).mid(49., 38.), flag, enabled);
            }
        }
    }
}
