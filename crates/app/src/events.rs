use super::*;
use anyhow::ensure;
use chrono::Timelike;
use controls::Confirm;
use tt_automation_ui::{LibraryChanged, PresetChoice};
use uuid::Uuid;

pub const NOTICE: usize = 21;
pub const FOCUS_NAME: usize = 22;
pub const CLOSED: usize = 23;
const CLOCK: usize = 24;
pub const UPDATES: usize = 25;

struct MonitorChange;
struct Slept(Result<()>);

impl Desktop {
    pub fn handle(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        match event {
            Event::Opened => {
                if !self.profile.isolated {
                    let tx = ctx.sender();
                    match self.scheduler.start_monitor(move || {
                        tx.send(MonitorChange);
                    }) {
                        Ok(m) => self.monitor = Some(m),
                        Err(e) => self.warn(ctx, e),
                    }
                    match self.audit.attach(ctx.sender()) {
                        Ok(w) => self.reminders = Some(w),
                        Err(e) => self.warn(ctx, e),
                    }
                    if self.settings.check_for_updates {
                        ctx.after(UPDATES, 6000);
                    }
                }
            }
            Event::Visible(on) => {
                self.was_visible = on;
                if on {
                    self.time = self.scheduler.now();
                    self.set_clock(ctx);
                    self.reload_schedules()?;
                    self.refresh_capabilities();
                    self.sync_theme(ctx.now);
                    self.offer_wake(ctx, false)?;
                } else {
                    ctx.cancel_timer(CLOCK);
                    self.menu = None;
                    self.phone_open = false;
                    self.discovery.suspend();
                    self.finish_current_field(ctx)?;
                    self.last_focused.clear();
                }
            }
            Event::Activated(active) => {
                if !active {
                    self.discovery.suspend();
                    self.menu = None;
                    self.finish_current_field(ctx)?;
                } else {
                    self.refresh_capabilities();
                    self.offer_wake(ctx, false)?;
                }
            }
            Event::SystemChanged => {
                if self.settings.language.is_empty() {
                    self.lang = Locale::new("");
                }
                self.sync_theme(ctx.now);
                self.refresh_capabilities();
                if self.was_visible {
                    self.reload_schedules()?;
                    self.set_clock(ctx);
                }
            }
            Event::Close => {
                ctx.prevent_close();
                if self.discovery.active() {
                    self.discovery.dismiss(ctx);
                } else if self.dialog.is_some() {
                    self.dialog = None;
                } else {
                    self.request_exit(ctx, Intent::Hide)?;
                }
            }
            Event::EndSession => {
                self.updates.cancel();
                self.reminders = None;
                self.monitor = None;
            }
            Event::Resized => {
                self.menu = None;
                if ctx.width >= 680. {
                    self.phone_open = false;
                }
                self.studio_resize();
            }
            Event::Click(id) => self.click(ctx, &id)?,
            Event::Key(k) => self.key(ctx, k)?,
            Event::KeyUp(code) => {
                self.discovery.release(code);
                ctx.skip_paint();
            }
            Event::Character(_) => ctx.skip_paint(),
            Event::Change(id, value) => self.change(ctx, &id, value)?,
            Event::Focus(id) => {
                self.discovery.focus_changed(&id, ctx.now);
                let old = std::mem::replace(&mut self.last_focused, id.clone());
                if let Some(menu) = &mut self.menu
                    && let Some(i) = id
                        .strip_prefix("menu.item.")
                        .and_then(|v| v.parse::<usize>().ok())
                    && i < menu.items.len()
                {
                    menu.cursor = i;
                }
                if let Some(e) = &mut self.editor {
                    if !id.is_empty() {
                        e.pending_focus = false;
                    }
                    e.focus(&id);
                }
                if old != id && self.dialog.is_none() {
                    self.finish_field(ctx, &old)?;
                }
            }
            Event::Wheel(id, lines) => self.wheel(ctx, &id, lines),
            Event::Drag(id, phase, origin, p) => self.drag(ctx, &id, phase, origin, p)?,
            Event::Timer(id) => match id {
                NOTICE => self.notice = None,
                FOCUS_NAME => self.focus_editor(ctx),
                CLOSED => self.closed(ctx)?,
                CLOCK if self.was_visible => {
                    self.time = self.scheduler.now();
                    self.set_clock(ctx);
                    if self.studio.is_none() {
                        self.check_history(ctx)?;
                    }
                }
                UPDATES if self.settings.check_for_updates => self.check_updates(ctx, false)?,
                _ => ctx.skip_paint(),
            },
            Event::FileDrop(path) if self.studio.is_some() && self.dialog.is_none() => {
                self.replace_wallpaper(ctx, path)?
            }
            Event::FileDrop(_) => {}
            Event::Message(m) => {
                if m.is::<WallpaperFailure>() {
                    self.studio_wallpaper_failed();
                    if self.notice.is_none() && ctx.visible {
                        self.notice(ctx, self.t("ImageMissing"), None);
                    }
                } else if m.is::<MonitorChange>() {
                    self.refresh_capabilities();
                    if self.was_visible {
                        self.check_history(ctx)?;
                    } else {
                        ctx.skip_paint();
                    }
                } else if let Some(message) = m.downcast_ref::<tt_audit::AuditMessage>() {
                    self.audit.handle(ctx, message, self.style())?;
                } else if m.is::<LibraryChanged>() {
                    self.reload_automation()?;
                } else if let Some(PresetChoice(id)) = m.downcast_ref::<PresetChoice>() {
                    self.reload_automation()?;
                    if let Some(e) = &mut self.editor
                        && e.draft.action == PowerAction::Wake
                        && !e.is_closing()
                        && self.studio.is_none()
                    {
                        e.draft.preset = *id;
                    }
                } else if let Some(done) = m.downcast_ref::<Slept>() {
                    self.sleeping = false;
                    if let Err(error) = &done.0 {
                        anyhow::bail!("{}", self.t(&error.to_string()));
                    }
                } else if let Ok(progress) = m.downcast::<updates::Notification>() {
                    self.update_changed(ctx, *progress)?;
                }
            }
        }
        Ok(())
    }
    fn set_clock(&self, ctx: &mut Context) {
        // One display tick per minute. Never poll a hidden/minimized window.
        ctx.after(
            CLOCK,
            60_015
                - u64::from(self.time.second()) * 1000
                - u64::from(self.time.timestamp_subsec_millis()),
        );
    }
    fn check_history(&mut self, ctx: &Context) -> Result<()> {
        let old = &self.plans;
        let next = self.scheduler.overview()?;
        if !old.is_empty()
            && next.iter().filter_map(|e| e.run.as_ref()).any(|run| {
                matches!(
                    run.outcome,
                    tt_scheduler::RunOutcome::Done | tt_scheduler::RunOutcome::DryRun
                ) && (self.scheduler.now() - run.ran_at).num_seconds().abs() < 120
                    && !old
                        .iter()
                        .any(|e| e.run.as_ref().is_some_and(|r| r.id == run.id))
            })
        {
            self.completed_at = ctx.now;
        }
        self.plans = next;
        self.time = self.scheduler.now();
        Ok(())
    }
    pub fn refresh_after_change(&mut self) -> Result<()> {
        if self.monitor.is_some() {
            self.scheduler.refresh();
        }
        self.reload_schedules()
    }
    fn click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        if id.is_empty() {
            return Ok(());
        }
        if id == "tray.quit" || id == "updates.restart" {
            if self.dialog.is_some() {
                ctx.show();
                return Ok(());
            }
            return self.request_exit(
                ctx,
                if id == "tray.quit" {
                    Intent::Quit
                } else {
                    Intent::Restart
                },
            );
        }
        if self.dialog.is_some() {
            if matches!(id, "dialog.close" | "dialog.dismiss") {
                self.dialog = None;
            } else if id == "dialog.modern" {
                self.toggle_guide_standby()?;
            } else if let Some(which) = id.strip_prefix("dialog.").and_then(|s| s.parse().ok()) {
                self.decide(ctx, which)?;
            }
            return Ok(());
        }
        if let Some(menu) = self.menu.take() {
            if let Some(index) = id
                .strip_prefix("menu.item.")
                .and_then(|v| v.parse::<usize>().ok())
                && let Some((code, _)) = menu.items.get(index)
            {
                self.pick(ctx, &menu.key, code)?;
            }
            return Ok(());
        }
        if self.discovery.active() {
            if matches!(id, "space.enable" | "space.later") {
                self.discovery.dismiss(ctx);
                if id == "space.enable" {
                    self.set_theme(ctx, "Space")?;
                }
            }
            return Ok(());
        }
        if self.studio.is_some() {
            return self.studio_click(ctx, id);
        }
        if id == "tray.sleep" {
            if self.can_sleep_now() {
                self.sleeping = true;
                let s = self.scheduler.clone();
                let tx = ctx.sender();
                std::thread::spawn(move || {
                    tx.send(Slept(s.sleep_now()));
                });
            }
            return Ok(());
        }
        if self.editor.is_some() {
            return self.editor_click(ctx, id);
        }
        if let Some(key) = id.strip_prefix("nav.")
            && let Some(page) = dashboard::nav_page(key)
        {
            self.navigate(page, ctx.now);
            ctx.focus("");
            if page == Page::Advanced {
                self.reload_automation()?;
            }
            return Ok(());
        }
        if let Some(key) = id.strip_prefix("new.").and_then(dashboard::action_index) {
            self.show_editor(ctx, key, None);
            return Ok(());
        }
        match id {
            "new" => self.show_editor(ctx, PowerAction::Wake, None),
            "nav.menu" => self.phone_open = true,
            "nav.dismiss" => self.phone_open = false,
            "search.clear" => {
                self.query.clear();
                ctx.focus("search");
            }
            "clear" => {
                self.query.clear();
                self.filter = None;
                self.scroll = Scroll::default();
            }
            "filter" | "theme" | "language" | "appearance.language" => self.dropdown(ctx, id),
            "dry.info" => {
                self.dialog = Some(Dialog::info(&self.lang, "DryHeading", &self.t("DryBanner")))
            }
            "wake.info" | "settings.wake.info" => self.wake_info(),
            "history.clear" => {
                self.dialog = Some(Dialog::new(
                    &self.lang,
                    "ClearHistoryTitle",
                    self.t("ClearHistoryHint"),
                    &[("Cancel", Button::Text), ("ClearPast", Button::Danger)],
                    Confirm::Clear,
                ))
            }
            "notice.undo" => {
                if let Some(schedule) = self.notice.as_ref().and_then(|n| n.undo.as_ref()) {
                    ensure!(
                        self.scheduler.find(schedule.id)?.is_none(),
                        "Schedule already restored"
                    );
                    self.scheduler.save(schedule)?;
                    self.notice = None;
                    self.refresh_after_change()?;
                }
            }
            "notice.close" => self.notice = None,
            _ if id.starts_with("plan.") => self.plan_click(ctx, id)?,
            _ if id.starts_with("about.") => self.about_click(ctx, id)?,
            _ if id.starts_with("adv.") => self.advanced_click(ctx, id)?,
            _ if id.starts_with("updates.") => self.check_updates(ctx, true)?,
            _ => self.setting_click(ctx, id)?,
        }
        Ok(())
    }
    fn plan_click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        let Some((kind, value)) = id.strip_prefix("plan.").and_then(|s| s.split_once('.')) else {
            return Ok(());
        };
        let uid = Uuid::parse_str(value)?;
        let Some(entry) = self
            .plans
            .iter()
            .find(|item| {
                item.run.as_ref().is_some_and(|r| r.id == uid)
                    || item.schedule.as_ref().is_some_and(|p| p.id == uid)
            })
            .cloned()
        else {
            return Ok(());
        };
        let past = entry.kind == EntryKind::Past;
        if kind == "delete" {
            let name = format::name(&self.lang, &entry);
            self.dialog = Some(Dialog::new(
                &self.lang,
                if past {
                    "DeleteHistoryTitle"
                } else {
                    "DeleteTitle"
                },
                self.fmt("DeleteHint", &[&name]),
                &[("Cancel", Button::Text), ("Delete", Button::Danger)],
                Confirm::Delete(entry),
            ));
        } else if let Some(plan) = entry.schedule
            && !past
        {
            match kind {
                "edit" | "button" => self.show_editor(ctx, plan.action, Some(&plan)),
                "toggle" => {
                    self.scheduler.set_enabled(plan.id, !plan.enabled)?;
                    self.refresh_after_change()?;
                    if ctx.motion {
                        self.plan_motion.toggled(plan.id);
                    }
                    if !plan.enabled && plan.action == PowerAction::Wake {
                        self.offer_wake(ctx, true)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn request_exit(&mut self, ctx: &mut Context, intent: Intent) -> Result<()> {
        // Closing via the title bar or tray need not move keyboard focus first.
        self.finish_current_field(ctx)?;
        self.menu = None;
        if let Some(studio) = &self.studio {
            if studio.dirty() {
                ctx.show();
                self.dialog = Some(Dialog::unsaved(&self.lang, true, intent));
                return Ok(());
            }
            self.exit_studio(ctx, false)?;
        } else if let Some(e) = &self.editor {
            if e.is_closing() {
                return Ok(());
            }
            if e.dirty() {
                if !ctx.visible {
                    ctx.show();
                }
                self.dialog = Some(Dialog::unsaved(&self.lang, false, intent));
                return Ok(());
            }
            return self.finish_editor(ctx, intent, false);
        }
        self.apply_intent(ctx, intent)
    }
    pub fn apply_intent(&mut self, ctx: &mut Context, intent: Intent) -> Result<()> {
        match intent {
            Intent::Dismiss => ctx.focus(""),
            Intent::Hide => ctx.hide(),
            Intent::Quit | Intent::Restart => {
                self.updates.cancel();
                let restart = intent == Intent::Restart;
                if self.updates.ready() && !self.profile.isolated {
                    let result = self.apply_update(restart);
                    if restart {
                        if !matches!(result, Ok(true)) {
                            self.updates = Default::default();
                        }
                        ensure!(result?, "{}", self.t("UpdateUnavailable"));
                    } else if let Err(e) = result {
                        log(&self.profile.data, &format!("Update deferred: {e:#}"));
                    }
                } else {
                    ensure!(!restart, "{}", self.t("UpdateUnavailable"));
                }
                ctx.request_close();
            }
            Intent::Page(p) => self.navigate(p, ctx.now),
        }
        Ok(())
    }
    fn decide(&mut self, ctx: &mut Context, choice: usize) -> Result<()> {
        let Some(d) = self.dialog.take() else {
            return Ok(());
        };
        if choice >= d.choices.len() {
            return Ok(());
        }
        match d.action {
            Confirm::Info => {}
            Confirm::Wake => {
                tt_store::write_bytes(&self.profile.data.join("wake-timer-guide.state"), b"read")?;
                self.marked_wake = true;
            }
            _ if choice == 0 => {}
            Confirm::Clear => {
                self.scheduler.clear_history()?;
                self.refresh_after_change()?;
                self.notice(ctx, self.t("PastCleared"), None);
            }
            Confirm::Delete(entry) => {
                let name = format::name(&self.lang, &entry);
                let mut undo = None;
                if entry.kind == EntryKind::Past {
                    self.scheduler.remove_past(&entry)?;
                } else if let Some(p) = entry.schedule {
                    self.scheduler.delete(p.id)?;
                    undo = Some(p);
                }
                self.refresh_after_change()?;
                self.notice(ctx, self.fmt("Deleted", &[&name]), undo);
            }
            Confirm::SavePower(plan) => self.commit_plan(ctx, plan, choice == 2)?,
            Confirm::LeaveSchedule(intent) => self.finish_editor(ctx, intent, false)?,
            Confirm::LeaveStudio(intent) => {
                self.exit_studio(ctx, choice == 2)?;
                self.apply_intent(ctx, intent)?;
            }
            Confirm::ResetPresets => {
                self.automation = match AutomationStore::new(&self.profile.data).reset() {
                    Ok(value) => value,
                    Err(e) => {
                        self.reload_automation()?;
                        let reason = if e.to_string() == "Changed" {
                            "Changed"
                        } else {
                            advanced::storage_error(&e)
                        };
                        return Err(anyhow::anyhow!("{}", self.t(reason)));
                    }
                };
                self.advanced.broken = None;
            }
            Confirm::Retention(days) => self.commit_retention(days)?,
            Confirm::Grant(revision, options) => {
                self.reload_automation()?;
                ensure!(
                    self.automation.revision == revision && self.automation.options.wake_enabled,
                    "{}",
                    self.t("Changed")
                );
                self.save_automation(options)?;
            }
        }
        Ok(())
    }
    fn key(&mut self, ctx: &mut Context, key: Key) -> Result<()> {
        let esc = key.code == 27;
        let enter = key.code == 13;
        if self.dialog.is_some() {
            if esc {
                self.dialog = None;
            } else if enter
                && !key.repeat
                && self
                    .dialog
                    .as_ref()
                    .is_some_and(|d| matches!(d.action, Confirm::Info | Confirm::Wake))
            {
                self.decide(ctx, 0)?;
            }
            return Ok(());
        }
        if let Some(menu) = &mut self.menu {
            match key.code {
                27 => self.menu = None,
                9 | 38 | 40 => {
                    menu.step(key.code == 40 || (key.code == 9 && !key.shift));
                    ctx.focus(format!("menu.item.{}", menu.cursor));
                }
                13 | 32 if !key.repeat => {
                    let cursor = menu.cursor;
                    self.click(ctx, &format!("menu.item.{cursor}"))?;
                }
                _ => {}
            }
            return Ok(());
        }
        if self.discovery.active() {
            if esc {
                self.discovery.dismiss(ctx);
            } else if enter
                && !key.repeat
                && !key.alt
                && !key.ctrl
                && ctx.active
                && ctx.visible
                && self.discovery.can_confirm()
            {
                let id = if ctx.focused == "space.later" {
                    "space.later"
                } else {
                    "space.enable"
                };
                self.click(ctx, id)?;
            }
            return Ok(());
        }
        if self.studio.is_some() {
            return self.studio_key(ctx, key);
        }
        if let Some(e) = &mut self.editor {
            if e.is_closing() {
                return Ok(());
            }
            if e.calendar.is_some() {
                if esc {
                    e.calendar = None;
                }
                return Ok(());
            }
            if esc {
                self.request_exit(ctx, Intent::Dismiss)?;
            } else if key.shortcut('S') {
                self.request_save(ctx)?;
            } else if enter && ctx.focused == "edit.hour" && !key.repeat {
                ctx.focus("edit.minute");
            } else if matches!(ctx.focused.as_str(), "edit.hour" | "edit.minute")
                && matches!(key.code, 38 | 40)
            {
                e.draft.spin(
                    ctx.focused == "edit.hour",
                    if key.code == 38 { 1 } else { -1 },
                );
            }
            return Ok(());
        }
        if self.page == Page::About
            && ctx.active
            && ctx.visible
            && !self.phone_open
            && !matches!(ctx.focused.as_str(), "search" | "about.search")
        {
            match self.discovery.press(key, ctx.now, ctx.motion) {
                space::Reaction::Unlocked => {
                    if !self.settings.space_unlocked
                        && let Err(error) = self.edit(|s| s.space_unlocked = true)
                    {
                        self.discovery.dismiss(ctx);
                        return Err(error);
                    }
                    ctx.focus("");
                    return Ok(());
                }
                space::Reaction::Handled => return Ok(()),
                space::Reaction::Pass => {}
            }
        }
        if esc {
            if self.phone_open {
                self.phone_open = false;
            } else if !self.query.is_empty() {
                self.query.clear();
            } else if !self.guide.query.is_empty() && self.page == Page::About {
                self.guide.query.clear();
            } else {
                self.notice = None;
            }
        } else if key.shortcut('N') || key.shortcut('K') {
            if key.is('N') {
                self.show_editor(ctx, PowerAction::Wake, None);
            } else if key.is('K') {
                self.phone_open = false;
                if !matches!(self.page, Page::Home | Page::History | Page::Upcoming) {
                    self.navigate(Page::Home, ctx.now);
                }
                ctx.focus_select_all("search");
            }
        } else if matches!(key.code, 33..=36) && ctx.focused.is_empty() {
            self.scroll.offset = match key.code {
                35 => self.scroll.limit,
                36 => 0.,
                33 => (self.scroll.offset - ctx.height * 0.7).max(0.),
                _ => (self.scroll.offset + ctx.height * 0.7).min(self.scroll.limit),
            };
        } else if enter {
            self.finish_field(ctx, &ctx.focused.clone())?;
            ctx.focus("");
        }
        Ok(())
    }
    fn change(&mut self, ctx: &mut Context, id: &str, text: String) -> Result<()> {
        if self.dialog.is_some() || self.menu.is_some() {
            return Ok(());
        }
        if self.studio.is_some() {
            self.studio_text(id, text);
            return Ok(());
        }
        if let Some(e) = &mut self.editor {
            if !e.is_closing() {
                e.change(id, text);
            }
            return Ok(());
        }
        match id {
            "search" => {
                self.query = text;
                if !self.query.trim().is_empty()
                    && !matches!(self.page, Page::Home | Page::Upcoming | Page::History)
                {
                    self.navigate(Page::Home, ctx.now);
                }
                self.scroll.offset = 0.;
            }
            "about.search" => self.guide.query = text,
            "number.warning" => self.inputs.warning = text,
            "number.idle" if settings::idle_enabled(&self.settings) => self.inputs.idle = text,
            "adv.ignore" => self.advanced.ignore = text,
            "adv.days" => self.advanced.days = text,
            _ => {}
        }
        Ok(())
    }
    fn finish_current_field(&mut self, ctx: &mut Context) -> Result<()> {
        // The host releases its input state before reporting a minimized
        // or hidden window. Its last Focus event still identifies the edit.
        let id = if ctx.focused.is_empty() {
            self.last_focused.clone()
        } else {
            ctx.focused.clone()
        };
        self.finish_field(ctx, &id)
    }

    fn finish_field(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        if id.starts_with("studio.") && self.studio.is_some() {
            self.finish_studio_field(ctx, id)?;
        } else if self.studio.is_none() {
            match id {
                "number.warning" | "number.idle" => self.commit_number(id)?,

                _ => {}
            }
        }
        Ok(())
    }
    fn wheel(&mut self, _ctx: &Context, id: &str, lines: f32) {
        if let Some(d) = &mut self.dialog {
            d.scroll.wheel(lines);
        } else if let Some(m) = &mut self.menu {
            m.scroll.wheel(lines);
        } else if self.discovery.active() {
        } else if let Some(s) = &mut self.studio {
            if id == "studio.tools" {
                s.scroll = (s.scroll - lines * 45.).clamp(0., s.limit);
            } else if s.page == Page::Navigation {
                self.nav_scroll.wheel(lines);
            } else if s.page == Page::Editor {
                if let Some(e) = &mut self.editor {
                    e.scroll.wheel(lines);
                }
            } else {
                self.scroll.wheel(lines);
            }
        } else if let Some(e) = &mut self.editor {
            if !e.is_closing() && e.calendar.is_none() {
                if matches!(id, "edit.hour" | "edit.minute") {
                    e.draft.spin(id == "edit.hour", lines.signum() as i32);
                } else {
                    e.scroll.wheel(lines);
                }
            }
        } else if id == "number.warning" || id == "number.idle" {
            if let Err(e) = self.step_number(id, lines.signum() as i32) {
                self.dialog = Some(Dialog::info(&self.lang, "Settings", &e.to_string()));
            }
        } else if id == "nav.wheel" {
            self.nav_scroll.wheel(lines);
        } else if !self.phone_open {
            self.scroll.wheel(lines);
        }
    }
    fn drag(
        &mut self,
        ctx: &mut Context,
        id: &str,
        phase: DragPhase,
        origin: Point,
        p: Point,
    ) -> Result<()> {
        let dy = p.y - origin.y;
        match id {
            "dialog.scroll" => {
                if let Some(d) = &mut self.dialog {
                    d.scroll.drag(phase, dy);
                }
            }
            "menu.scroll" => {
                if let Some(m) = &mut self.menu {
                    m.scroll.drag(phase, dy);
                }
            }
            _ if self.menu.is_some() || self.dialog.is_some() => {}
            "editor.scroll" => {
                if let Some(e) = &mut self.editor {
                    e.scroll.drag(phase, dy);
                }
            }
            "nav.scroll" => self.nav_scroll.drag(phase, dy),
            "page.scroll" => self.scroll.drag(phase, dy),
            _ if self.studio.is_some() => self.studio_drag(ctx, id, phase, origin, p)?,
            _ => {}
        }
        Ok(())
    }
}
