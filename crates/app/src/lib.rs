//! TentTimer. This crate wires pure view state to the platform crates. Scheduled
//! dispatch is a separate entry path; opening a window never runs a due task.
mod about;
mod advanced;
mod canvas;
mod controls;
mod dashboard;
mod editor;
mod events;
mod format;
mod panels;
mod plan_motion;
mod session;
mod settings;
mod space;
mod studio;
#[cfg(test)]
mod tests;
mod theme;
mod updates;

use anyhow::Result;
use canvas::{Board, Studio};
use controls::{Dialog, Intent, Menu, Notice, Scroll};
use editor::Editor;
pub use session::run;
use space::Discovery;
use std::path::PathBuf;
use theme::{Custom, Page, resolve_theme};
use tt_automation::{AutomationConfig, AutomationStore};
use tt_lifecycle::Profile;
use tt_scheduler::{EntryKind, PowerAction, PowerCapabilities, Schedule, ScheduleEntry, Scheduler};
use tt_store::{Settings, log};
use tt_ui::*;

const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const ACTIONS: [PowerAction; 4] = [
    PowerAction::Wake,
    PowerAction::Sleep,
    PowerAction::Restart,
    PowerAction::Shutdown,
];

struct Desktop {
    profile: Profile,
    exe: PathBuf,
    scheduler: Scheduler,
    monitor: Option<tt_scheduler::Monitor>,
    capabilities: PowerCapabilities,
    audit: tt_audit::Audit,
    reminders: Option<tt_audit::ReminderGuard>,
    updates: updates::Updates,
    settings: Settings,
    startup: bool,
    lang: Locale,
    theme: Theme,
    custom: Custom,
    wallpaper_revision: u64,
    plans: Vec<ScheduleEntry>,
    plan_motion: plan_motion::PlanMotion,
    automation: AutomationConfig,
    advanced: advanced::Advanced,
    page: Page,
    previous_page: Page,
    menu: Option<Menu>,
    anchors: std::collections::HashMap<String, Rect>,
    phone_open: bool,
    query: String,
    filter: Option<PowerAction>,
    scroll: Scroll,
    nav_scroll: Scroll,
    dialog: Option<Dialog>,
    notice: Option<Notice>,
    editor: Option<Editor>,
    studio: Option<Studio>,
    board: Board,
    discovery: Discovery,
    guide: about::Guide,
    inputs: settings::Numbers,
    time: chrono::DateTime<chrono::FixedOffset>,
    page_since: f64,
    last_theme: Theme,
    theme_since: f64,
    marked_wake: bool,
    wake_offered: bool,
    wake_checked: bool,
    wake_was_off: bool,
    completed_at: f64,
    was_visible: bool,
    last_focused: String,

    sleeping: bool,
}

impl Desktop {
    fn new(profile: Profile, exe: PathBuf) -> Result<Self> {
        let dir = &profile.data;
        let settings = Settings::load(dir)?;
        let (custom, invalid) = Custom::read(dir, &settings);
        let theme = resolve_theme(&settings, &custom, false);
        let lang = Locale::new(&settings.language);
        let scheduler = if profile.isolated {
            Scheduler::isolated(dir, &exe)
        } else {
            Scheduler::new(dir, &exe)
        };
        let audit = if profile.isolated {
            tt_audit::Audit::isolated(dir)
        } else {
            tt_audit::Audit::new(dir)
        };
        let mut errors = vec![];
        if let Err(error) =
            profile.finish_login_transfer(|| tt_updates::adopt_startup(&exe).map(|_| ()))
        {
            log(dir, &format!("Could not move login item: {error:#}"));
            errors.push(lang.t("StartupTransferIncomplete"));
        }

        let mut broken = None;
        let automation = AutomationStore::new(dir).load().unwrap_or_else(|e| {
            let reason = advanced::storage_error(&e);
            broken = Some(reason);
            log(dir, &format!("Load wake presets: {e:#}"));
            errors.push(lang.t(reason));
            Default::default()
        });
        let mut problem = |e: anyhow::Error| {
            log(dir, &format!("Load: {e:#}"));
            errors.push(e.to_string());
        };
        let plans = scheduler.overview().unwrap_or_else(|e| {
            problem(e);
            vec![]
        });
        let startup = !profile.isolated
            && tt_updates::startup_enabled(&exe).unwrap_or_else(|e| {
                problem(e);
                false
            });
        let mut advanced = advanced::Advanced::load(&audit)?;
        advanced.broken = broken;
        let capabilities = scheduler.capabilities();
        let time = scheduler.now();
        let marked_wake = settings::wake_read(dir);
        if invalid {
            errors.push(lang.t("ProfileRecovered"));
        }
        let dialog =
            (!errors.is_empty()).then(|| Dialog::info(&lang, "Settings", &errors.join("\n")));
        Ok(Self {
            profile,
            exe,
            scheduler,
            monitor: None,
            capabilities,
            audit,
            reminders: None,
            updates: Default::default(),
            startup,
            lang,
            theme,
            custom,
            wallpaper_revision: 0,
            plans,
            plan_motion: Default::default(),
            automation,
            advanced,
            page: Page::Home,
            previous_page: Page::Home,
            menu: None,
            anchors: Default::default(),
            phone_open: false,
            query: String::new(),
            filter: None,
            scroll: Default::default(),
            nav_scroll: Default::default(),
            dialog,
            notice: None,
            editor: None,
            studio: None,
            board: Default::default(),
            discovery: Default::default(),
            guide: Default::default(),
            inputs: settings::Numbers::from(&settings),
            settings,
            time,
            page_since: -1.,
            last_theme: theme,
            theme_since: -1.,
            marked_wake,
            sleeping: false,
            wake_offered: false,
            wake_checked: false,
            wake_was_off: false,
            completed_at: -10.,
            was_visible: false,
            last_focused: String::new(),
        })
    }
    fn t(&self, key: &str) -> String {
        self.lang.t(key)
    }
    fn fmt(&self, key: &str, values: &[&dyn std::fmt::Display]) -> String {
        self.lang.format(key, values)
    }
    fn appearance(&self) -> &Custom {
        self.studio.as_ref().map_or(&self.custom, |s| &s.draft)
    }
    fn custom_active(&self) -> bool {
        self.studio.is_some() || self.settings.theme == "Custom"
    }
    fn customized(&self, page: Page) -> bool {
        if self
            .studio
            .as_ref()
            .is_some_and(|s| s.page == page && !s.preview)
        {
            return true;
        }
        if !self.custom_active() || !self.appearance().changed(page) {
            return false;
        }
        // Search must still find schedules moved to a different page or hidden.
        !matches!(page, Page::Home | Page::History | Page::Upcoming)
            || self.query.trim().is_empty()
            || self
                .appearance()
                .slots(page)
                .any(|s| !s.hidden && s.module().template == "schedules")
    }
    fn sync_theme(&mut self, now: f64) {
        let theme = resolve_theme(&self.settings, self.appearance(), self.studio.is_some());
        if theme != self.theme {
            self.last_theme = self.theme;
            self.theme = theme;
            self.theme_since = now;
        }
    }
    fn edit(&mut self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        self.settings = Settings::edit(&self.profile.data, change)?;
        Ok(())
    }
    fn reload_schedules(&mut self) -> Result<()> {
        self.plans = self.scheduler.overview()?;
        self.time = self.scheduler.now();
        Ok(())
    }
    fn reload_automation(&mut self) -> Result<()> {
        match AutomationStore::new(&self.profile.data).load() {
            Ok(value) => {
                self.automation = value;
                self.advanced.broken = None;
            }
            Err(e) => {
                self.automation = Default::default();
                let reason = advanced::storage_error(&e);
                self.advanced.broken = Some(reason);
                log(&self.profile.data, &format!("Load wake presets: {e:#}"));
                return Err(anyhow::anyhow!("{}", self.t(reason)));
            }
        }
        Ok(())
    }
    fn can_sleep_now(&self) -> bool {
        !self.sleeping
            && !self.profile.isolated
            && self.editor.is_none()
            && self.studio.is_none()
            && self.dialog.is_none()
            && self.menu.is_none()
            && !self.discovery.active()
    }
    fn warn(&mut self, ctx: &mut Context, error: anyhow::Error) {
        log(&self.profile.data, &format!("UI: {error:#}"));
        if !ctx.visible {
            ctx.show();
        }
        self.dialog = Some(Dialog::info(&self.lang, "TentTimer", &format!("{error:#}")));
    }
    fn navigate(&mut self, page: Page, now: f64) {
        self.phone_open = false;
        self.menu = None;
        if self.page != page {
            self.previous_page = self.page;
            self.page = page;
            self.page_since = now;
            self.scroll = Scroll::default();
            self.discovery.reset();
        }
    }
    fn notice(&mut self, ctx: &mut Context, text: String, undo: Option<Schedule>) {
        self.notice = Some(Notice {
            text,
            undo,
            since: ctx.now,
        });
        ctx.after(events::NOTICE, 5500);
    }
}
impl View for Desktop {
    fn style(&self) -> Style {
        Style::new(self.theme, self.lang.clone())
    }
    fn draw(&mut self, ui: &mut Ui) {
        self.paint(ui);
    }
    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        if let Err(e) = self.handle(ctx, event) {
            self.warn(ctx, e);
        }
        Ok(())
    }
    fn capture_key(&self, key: Key, now: f64) -> bool {
        (self.discovery.in_progress(now) && !self.discovery.active() && matches!(key.code, 13 | 32))
            || (self.menu.is_some() && matches!(key.code, 9 | 13 | 32 | 38 | 40))
    }
    fn capture_alt_arrows(&self) -> bool {
        self.dialog.is_none()
            && self.menu.is_none()
            && self
                .studio
                .as_ref()
                .is_some_and(|s| !s.free && !s.preview && !s.wallpaper_only)
    }
    fn tray_tip(&self) -> String {
        if self.profile.isolated {
            return format!("TentTimer · {}", self.t("DryBanner"));
        }
        self.updates
            .version()
            .map(|version| self.fmt("UpdateTip", &[&version]))
            .unwrap_or_else(|| "TentTimer".into())
    }
    fn tray_menu(&self) -> Vec<TrayEntry> {
        let mut menu = vec![];
        if let Some(version) = self.updates.version() {
            menu.push(TrayEntry::Action(
                "updates.restart".into(),
                self.fmt("UpdateVersion", &[&version]),
            ));
            menu.push(TrayEntry::Separator);
        }
        menu.push(TrayEntry::Open(self.t("OpenApp")));
        if self.can_sleep_now() {
            menu.push(TrayEntry::Action("tray.sleep".into(), self.t("SleepNow")));
        }
        menu.extend([TrayEntry::Separator, TrayEntry::Quit(self.t("QuitApp"))]);
        menu
    }
}
