//! Optional services are configured here, but this page does not watch windows,
//! start a recorder, or poll the session.
use super::*;
use anyhow::{Context as _, ensure};
use controls::Confirm;
use settings::{joined_height, joined_text};
use tt_audit::ShutdownAuditOptions;
use tt_automation::{AutomationOptions, SessionRequirement};
use tt_automation_ui::LibraryMode;

/// An unavailable Windows credential is not evidence of a damaged file.
/// Offer a destructive reset only for confirmed corruption.
pub(super) fn storage_error(error: &anyhow::Error) -> &'static str {
    if error.chain().any(|cause| {
        matches!(
            cause.to_string().as_str(),
            "UnsafeStorage" | "AuthorityUnavailable"
        )
    }) {
        "UnsafeStorage"
    } else if error
        .chain()
        .any(|cause| cause.to_string() == "ConfigInvalid")
    {
        "ConfigInvalid"
    } else {
        "UnsafeStorage"
    }
}
const JUMPS: [&str; 3] = ["Audit.Preflight", "Adv.Presets", "Adv.Record"];
const MINUTES: [i32; 6] = [1, 3, 5, 10, 15, 20];
#[derive(Default)]
pub struct Advanced {
    audit: ShutdownAuditOptions,
    bad_audit: bool,
    pub ignore: String,
    pub days: String,
    jump: [Option<f32>; 3],
    pub broken: Option<&'static str>,
}

impl Advanced {
    pub fn load(audit: &tt_audit::Audit) -> Result<Self> {
        let result = audit.options();
        let bad = result.is_err();
        let options = result.unwrap_or_default();
        Ok(Self {
            ignore: options.ignore.join(", "),
            days: options.retention_days.to_string(),
            audit: options,
            bad_audit: bad,
            jump: [None; 3],
            broken: None,
        })
    }
}

enum Row {
    Toggle(&'static str, &'static str, &'static str, bool, bool),
    Entry(bool),
    Command(&'static str, &'static str, &'static str, bool),
    Library,
    Timeout,
    Access([usize; 3]),
    Caption(String),
}
struct Card {
    title: &'static str,
    icon: &'static str,
    rows: Vec<Row>,
}
impl Desktop {
    fn cards(&self) -> Vec<Card> {
        use Row::*;
        let audit = &self.advanced.audit;
        let on = audit.detect;
        let mut first = vec![
            Toggle("adv.detect", "Audit.Detect", "Audit.Scope", on, true),
            Entry(false),
        ];
        if self.advanced.bad_audit {
            first.insert(0, Caption(self.t("Audit.Damaged")));
        }
        let mut list = vec![
            Card {
                title: "Audit.Preflight",
                icon: "System",
                rows: first,
            },
            Card {
                title: "Audit.Logs",
                icon: "History",
                rows: vec![
                    Toggle(
                        "adv.login",
                        "Audit.SignIn",
                        if on {
                            "Audit.SignInHelp"
                        } else {
                            "Audit.EnableFirst"
                        },
                        audit.remind_at_sign_in,
                        on,
                    ),
                    Toggle(
                        "adv.resume",
                        "Audit.Resume",
                        if on {
                            "Audit.ResumeHelp"
                        } else {
                            "Audit.EnableFirst"
                        },
                        audit.remind_after_resume,
                        on,
                    ),
                    Entry(true),
                    Command("adv.audit", "Audit.View", "History", true),
                ],
            },
        ];
        if let Some(msg) = self.advanced.broken {
            let mut rows = vec![Caption(self.t(msg))];
            if msg == "ConfigInvalid" {
                rows.push(Command("adv.reset", "Adv.Reset", "Delete", true));
            }
            list.push(Card {
                title: "Adv.Presets",
                icon: "Warning",
                rows,
            });
            return list;
        }
        let options = self.automation.options;
        let enabled = options.wake_enabled;
        let help = |tip| if enabled { tip } else { "Adv.NeedWake" };
        let mut rows = vec![
            Toggle(
                "adv.auto",
                "Adv.Automation",
                "Adv.AutomationTip",
                enabled,
                true,
            ),
            Library,
            Caption(self.fmt("Adv.Count", &[&self.automation.presets.len()])),
        ];
        if self.automation.presets.iter().any(|p| p.requires_review) {
            rows.push(Caption(self.t("PresetReview")));
        } else if !enabled {
            rows.push(Caption(self.t("Adv.NeedWake")));
        }
        rows.extend([
            Toggle(
                "adv.launch",
                "Adv.AllowLaunch",
                help("Adv.LaunchTip"),
                options.allow_launch,
                enabled,
            ),
            Toggle(
                "adv.awake",
                "Adv.AllowAwake",
                help("Adv.AwakeTip"),
                options.when_already_awake,
                enabled,
            ),
            Toggle(
                "adv.auth",
                "WakeAuth.Title",
                help("WakeAuth.Hint"),
                options.wake_authentication,
                enabled,
            ),
        ]);
        if enabled {
            let mut count = [0usize; 3];
            for step in self
                .automation
                .presets
                .iter()
                .flat_map(|p| &p.steps)
                .filter(|s| s.enabled)
            {
                let kind = match step.classify(&options) {
                    SessionRequirement::Background => 0,
                    SessionRequirement::Interactive => 1,
                    SessionRequirement::PermissionMissing => 2,
                };
                count[kind] += 1;
            }
            rows.push(Access(count));
        }
        rows.push(Timeout);
        list.push(Card {
            title: "Adv.Presets",
            icon: "Wake",
            rows,
        });
        let mut rec = vec![
            Toggle(
                "adv.record",
                "Adv.RecordEnable",
                help("Adv.RecordTip"),
                options.record_enabled,
                enabled,
            ),
            Toggle(
                "adv.replay",
                "Adv.Replay",
                help("Adv.ReplayTip"),
                options.auto_replay,
                enabled,
            ),
            Command(
                "adv.recording",
                "Interaction.Start",
                "Record",
                enabled && options.record_enabled && !self.profile.isolated,
            ),
        ];
        if !options.record_enabled {
            rec.push(Caption(self.t(help("Adv.NeedRecord"))));
        }
        list.push(Card {
            title: "Adv.Record",
            icon: "Record",
            rows: rec,
        });
        list
    }
    pub fn advanced_page(&mut self, ui: &mut Ui, view: Rect) {
        let cards = self.cards();
        let pad = if view.w < 480. { 12. } else { 18. };
        let w = view.w - 2. * pad;
        let mut y = 0.;
        let mut x = 0.;
        let mut buttons = Vec::new();
        for (i, key) in JUMPS.iter().enumerate() {
            if !cards.iter().any(|c| c.title == *key) {
                continue;
            }
            let width = (ui.width(ui.l.get(key), 14.) + 36.).min(view.w);
            if x > 0. && x + width > view.w {
                x = 0.;
                y += 46.;
            }
            buttons.push((i, r(x, y, width, 39.)));
            x += width + 8.;
        }
        y += 52.;
        let dry = self.settings.dry_run.then(|| {
            let caption = ui.t("Adv.Dry");
            let h = ui.measure(&caption, 14., view.w).1 + 8.;
            let area = r(0., y, view.w, h);
            y += h + 9.;
            (caption, area)
        });
        self.advanced.jump = [None; 3];
        let mut data = Vec::new();
        for card in cards {
            if let Some(i) = JUMPS.iter().position(|key| *key == card.title) {
                self.advanced.jump[i] = Some((y - 6.).max(0.));
            }
            let heights = card
                .rows
                .iter()
                .map(|row| self.row_size(ui, row, w))
                .collect::<Vec<_>>();
            let h = heights.iter().sum::<f32>() + 78.;
            data.push((card, heights, y, h));
            y += h + 18.;
        }
        self.scroll.fit(view.h, y);
        let origin = view.y - self.scroll.offset;
        for (n, pos) in buttons {
            let b = pos.shift(view.x, origin);
            if !b.intersect(view).empty() {
                ui.button(
                    &format!("adv.jump.{n}"),
                    b,
                    ui.t(JUMPS[n]),
                    "",
                    Button::Tonal,
                );
            }
        }
        if let Some((caption, pos)) = dry {
            ui.wrap(pos.shift(view.x, origin), caption, 14., ui.p.warning);
        }
        for (card, heights, top, h) in data {
            let b = r(view.x, view.y + top - self.scroll.offset, view.w, h);
            if b.intersect(view).empty() {
                continue;
            }
            ui.fill(b, 22., ui.p.subtle);
            let title = b.pad(pad, 0.).top(58.).shift(0., 5.);
            ui.fill(title.left(38.).mid(38., 38.), 14., ui.p.primary_soft);
            ui.icon(title.left(38.).mid(22., 22.), card.icon, ui.p.primary);
            controls::section(ui, title.skip(51.), &ui.t(card.title));
            let mut y = b.y + 62.;
            for (i, (row, h)) in card.rows.iter().zip(heights).enumerate() {
                let rect = r(b.x + pad, y, w, h);
                if !rect.intersect(view).empty() {
                    if i > 0
                        && matches!(
                            row,
                            Row::Toggle(..) | Row::Library | Row::Timeout | Row::Entry(_)
                        )
                    {
                        ui.rule(rect.x, y, rect.w);
                    }
                    self.advanced_row(ui, row, rect);
                }
                y += h;
            }
        }
    }
    fn row_size(&self, ui: &Ui, row: &Row, w: f32) -> f32 {
        match row {
            Row::Toggle(_, title, desc, _, _) => {
                joined_height(ui, ui.l.get(title), ui.l.get(desc), w, 68.)
            }
            Row::Command(..) => 56.,
            Row::Entry(days) => {
                let help = ui.l.get(if *days {
                    "Audit.Expire"
                } else if self.advanced.audit.detect {
                    "Audit.IgnoreHint"
                } else {
                    "Audit.EnableFirst"
                });
                101. + ui.measure(help, 13., w).1
            }
            Row::Library => {
                if w < ui.width(ui.l.get("Adv.Presets"), 14.)
                    + ui.width(ui.l.get("Adv.Log"), 14.)
                    + 143.
                {
                    108.
                } else {
                    60.
                }
            }
            Row::Caption(text) => ui.measure(text, 13., w).1 + 13.,
            Row::Access(count) => ui.measure(&self.access_text(count), 13., w - 32.).1 + 62.,
            Row::Timeout => {
                joined_height(
                    ui,
                    ui.l.get("Adv.UnlockWait"),
                    ui.l.get(if self.automation.options.wake_enabled {
                        "Adv.UnlockTip"
                    } else {
                        "Adv.NeedWake"
                    }),
                    w,
                    129.,
                ) + 3.
            }
        }
    }
    fn access_text(&self, count: &[usize; 3]) -> String {
        format!(
            "{}\n{}",
            self.fmt("WakeAuth.Count", &[&count[0], &count[1], &count[2]]),
            self.t("WakeAuth.Order")
        )
    }
    fn advanced_row(&mut self, ui: &mut Ui, row: &Row, rect: Rect) {
        match row {
            Row::Toggle(id, title, desc, on, enabled) => {
                joined_text(ui, rect.cut(68.), &ui.t(title), &ui.t(desc));
                ui.toggle(id, rect.end(49.).mid(49., 38.), *on, *enabled);
            }
            Row::Entry(days) => {
                let title = if *days {
                    "Audit.Retention"
                } else {
                    "Audit.Ignore"
                };
                let enabled = *days || self.advanced.audit.detect;
                let help = if *days {
                    "Audit.Expire"
                } else if enabled {
                    "Audit.IgnoreHint"
                } else {
                    "Audit.EnableFirst"
                };
                ui.label(rect.top(36.), ui.t(title), 14., ui.p.ink);
                ui.wrap(
                    rect.top(rect.h - 94.).shift(0., 34.),
                    ui.t(help),
                    13.,
                    ui.p.muted,
                );
                let field = rect.last(58.).top(43.);
                let id = if *days { "adv.days" } else { "adv.ignore" };
                let text = if *days {
                    &self.advanced.days
                } else {
                    &self.advanced.ignore
                };
                let save = ui.t("Save");
                let bw = (ui.width(&save, 14.) + 36.).clamp(83., 133.);
                let area = field.cut(bw + 10.);
                if enabled {
                    ui.field_style(
                        id,
                        area,
                        text,
                        if *days {
                            "1–365"
                        } else {
                            "chrome.exe, Code.exe"
                        },
                        if *days { Input::Number } else { Input::Text },
                        14.,
                        Align::Start,
                        if *days { 3 } else { 52000 },
                    );
                } else {
                    ui.outline(area, 12., ui.p.outline, 1.);
                    ui.label(area.pad(13., 0.), text, 14., ui.p.muted);
                }
                ui.button(
                    &format!("{id}.save"),
                    field.end(bw),
                    save,
                    "",
                    if enabled {
                        Button::Tonal
                    } else {
                        Button::Disabled
                    },
                );
            }
            Row::Command(id, label, icon, enabled) => {
                let text = ui.t(label);
                let width = (ui.width(&text, 14.) + 68.).min(rect.w);
                let kind = if !enabled {
                    Button::Disabled
                } else if *id == "adv.reset" {
                    Button::Danger
                } else {
                    Button::Tonal
                };
                ui.button(id, rect.left(width).mid(width, 40.), text, icon, kind);
            }
            Row::Library => {
                let mut x = rect.x;
                let mut y = rect.y + 10.;
                for (id, label, icon, kind) in [
                    ("adv.presets", "Adv.Presets", "Play", Button::Primary),
                    ("adv.log", "Adv.Log", "History", Button::Tonal),
                ] {
                    let text = ui.t(label);
                    let w = (ui.width(&text, 14.) + 66.).min(rect.w);
                    ui.button(id, r(x, y, w, 40.), text, icon, kind);
                    if rect.h > 70. {
                        y += 48.;
                    } else {
                        x += w + 9.;
                    }
                }
            }
            Row::Timeout => {
                let on = self.automation.options.wake_enabled;
                let seconds = self.automation.options.unlock_timeout_seconds;
                let caption = if seconds % 60 == 0 {
                    ui.fmt("Minutes", &[&(seconds / 60)])
                } else {
                    format!("{seconds} s")
                };
                joined_text(
                    ui,
                    rect.cut(129.),
                    &ui.t("Adv.UnlockWait"),
                    &ui.t(if on { "Adv.UnlockTip" } else { "Adv.NeedWake" }),
                );
                let end = rect.end(118.).mid(118., 40.);
                if on {
                    ui.fill(end, 12., ui.p.surface);
                    ui.hit("adv.timeout", end);
                    ui.state("adv.timeout", end, 12.);
                    ui.icon(end.end(33.).mid(15., 15.), "Down", ui.p.muted);
                    self.anchors.insert("adv.timeout".into(), end);
                }
                ui.label(
                    end.skip(12.).cut(30.),
                    caption,
                    14.,
                    if on { ui.p.ink } else { ui.p.muted },
                );
            }
            Row::Caption(text) => ui.wrap(rect, text, 13., ui.p.muted),
            Row::Access(count) => {
                let b = rect.pad(0., 6.);
                ui.fill(b, 17., ui.p.surface);
                ui.label(
                    b.pad(16., 0.).top(36.),
                    ui.t("WakeAuth.Access"),
                    14.,
                    ui.p.on_soft,
                );
                ui.wrap(
                    b.pad(16., 0.).last(b.h - 26.),
                    self.access_text(count),
                    13.,
                    ui.p.muted,
                );
            }
        }
    }

    pub fn advanced_click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        if let Some(i) = id
            .strip_prefix("adv.jump.")
            .and_then(|s| s.parse::<usize>().ok())
        {
            if let Some(Some(y)) = self.advanced.jump.get(i) {
                ctx.focus("");
                self.scroll.offset = y.min(self.scroll.limit);
            }
            return Ok(());
        }
        let mut o = self.automation.options;
        let mut audit = self.advanced.audit.clone();
        match id {
            "adv.audit" => self.audit.open_history(ctx, self.style(), None),
            "adv.detect" | "adv.login" | "adv.resume" => {
                match id {
                    "adv.detect" => audit.detect = !audit.detect,
                    "adv.login" if audit.detect => {
                        audit.remind_at_sign_in = !audit.remind_at_sign_in
                    }
                    "adv.resume" if audit.detect => {
                        audit.remind_after_resume = !audit.remind_after_resume
                    }
                    _ => return Ok(()),
                }
                self.commit_audit(audit)?;
            }
            "adv.ignore.save" if audit.detect => {
                audit.ignore =
                    ShutdownAuditOptions::parse_ignore(&self.advanced.ignore).map_err(|_| {
                        anyhow::anyhow!(
                            "{}",
                            self.fmt("Audit.IgnoreError", &[&tt_audit::MAX_IGNORED])
                        )
                    })?;
                self.commit_audit(audit)?;
                self.advanced.ignore = self.advanced.audit.ignore.join(", ");
                self.notice(ctx, self.t("Audit.Saved"), None);
            }
            "adv.days.save" => {
                let days = self
                    .advanced
                    .days
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=tt_audit::MAX_RETENTION_DAYS).contains(n))
                    .context(self.t("Audit.Expire"))?;
                if days < audit.retention_days {
                    self.dialog = Some(Dialog::new(
                        &self.lang,
                        "Audit.Retention",
                        self.t("Audit.Expire"),
                        &[("Cancel", Button::Text), ("Save", Button::Danger)],
                        Confirm::Retention(days),
                    ));
                    self.advanced.days = audit.retention_days.to_string();
                } else {
                    self.commit_retention(days)?;
                }
            }
            "adv.presets" => tt_automation_ui::open_presets(
                ctx,
                self.style(),
                &self.profile.data,
                LibraryMode::Manage,
            ),
            "adv.log" => tt_automation_ui::open_history(ctx, self.style(), &self.profile.data),
            "adv.reset" if self.advanced.broken == Some("ConfigInvalid") => {
                self.dialog = Some(Dialog::new(
                    &self.lang,
                    "Adv.Reset",
                    self.t("Adv.ResetAsk"),
                    &[("Cancel", Button::Text), ("Adv.Reset", Button::Danger)],
                    Confirm::ResetPresets,
                ));
            }
            "adv.recording" if o.wake_enabled && o.record_enabled && !self.profile.isolated => {
                tt_automation_ui::open_presets(
                    ctx,
                    self.style(),
                    &self.profile.data,
                    LibraryMode::Record,
                )
            }
            "adv.timeout" if o.wake_enabled => {
                self.menu = Some(Menu::new(
                    id,
                    MINUTES
                        .into_iter()
                        .map(|n| (n.to_string(), self.fmt("Minutes", &[&n])))
                        .collect(),
                    (o.unlock_timeout_seconds / 60).to_string(),
                    ctx.now,
                ));
            }
            "adv.auto" | "adv.launch" | "adv.awake" | "adv.auth" | "adv.record" | "adv.replay" => {
                if !o.wake_enabled && id != "adv.auto" {
                    return Ok(());
                }
                match id {
                    "adv.auto" => o.wake_enabled = !o.wake_enabled,
                    "adv.launch" => o.allow_launch = !o.allow_launch,
                    "adv.awake" => o.when_already_awake = !o.when_already_awake,
                    "adv.record" => o.record_enabled = !o.record_enabled,
                    "adv.replay" => o.auto_replay = !o.auto_replay,
                    "adv.auth" => {
                        o.wake_authentication = !o.wake_authentication;
                        if o.wake_authentication {
                            self.dialog = Some(Dialog::new(
                                &self.lang,
                                "WakeAuth.Title",
                                self.t("WakeAuth.Consent"),
                                &[
                                    ("Cancel", Button::Text),
                                    ("WakeAuth.Allow", Button::Primary),
                                ],
                                Confirm::Grant(self.automation.revision, o),
                            ));
                            return Ok(());
                        }
                    }
                    _ => unreachable!(),
                }
                self.save_automation(o)?;
            }
            _ => {}
        }
        Ok(())
    }
    pub fn save_automation(&mut self, options: AutomationOptions) -> Result<()> {
        ensure!(
            self.advanced.broken.is_none(),
            "{}",
            self.t("ConfigInvalid")
        );
        let mut config = self.automation.clone();
        config.options = options.normalize();
        match AutomationStore::new(&self.profile.data).save(&config) {
            Ok(saved) => self.automation = saved,
            Err(e) => {
                let reason = e.to_string();
                let io = storage_error(&e);
                self.reload_automation()?;
                return Err(anyhow::anyhow!(
                    "{}",
                    self.t(if reason == "AuthorityUnavailable" {
                        io
                    } else {
                        &reason
                    })
                ));
            }
        }
        Ok(())
    }
    pub fn set_timeout(&mut self, key: &str) -> Result<()> {
        if let Ok(minutes) = key.parse::<i32>()
            && MINUTES.contains(&minutes)
            && self.automation.options.wake_enabled
        {
            self.save_automation(AutomationOptions {
                unlock_timeout_seconds: minutes * 60,
                ..self.automation.options
            })?;
        }
        Ok(())
    }
    pub fn commit_retention(&mut self, days: u32) -> Result<()> {
        self.commit_audit(ShutdownAuditOptions {
            retention_days: days,
            ..self.advanced.audit.clone()
        })?;
        self.advanced.days = self.advanced.audit.retention_days.to_string();
        Ok(())
    }
    fn commit_audit(&mut self, options: ShutdownAuditOptions) -> Result<()> {
        let result = self.audit.save_options(&options);
        if let Ok(saved) = self.audit.options() {
            self.advanced.audit = saved;
            self.advanced.bad_audit = false;
        }
        result
    }
}
