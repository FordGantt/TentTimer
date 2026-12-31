//! Scheduled callbacks and the tray process share the maintenance gate but
//! never share an event loop. A task cannot be upgraded into a UI invocation.
use super::*;
use anyhow::{Context as _, ensure};
use std::{ffi::OsString, path::Path};
use tt_lifecycle::Profile;
use tt_scheduler::{
    Effects, Instant, PostponeDecision, PowerCompletion, PowerReminder, RunRecord, ScheduleTrigger,
    WakeCheck,
};
use tt_store::log;

pub fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|v| v == "--tt-portable-update") {
        return match tt_updates::handle_worker(&args) {
            Ok(true) => Ok(()),
            Err(error) => {
                let Some(key) = tt_updates::worker_notice(&error) else {
                    std::process::exit(3);
                };
                let language = Profile::user()
                    .and_then(|profile| Settings::load(&profile.data))
                    .map(|settings| settings.language)
                    .unwrap_or_default();
                Err(anyhow::anyhow!("{}", Locale::new(&language).t(key)))
            }
            Ok(false) => std::process::exit(3),
        };
    }
    if args.first().is_some_and(|v| v == "--run") {
        return match scheduled(&args) {
            Ok(true) => Ok(()),
            Ok(false) => std::process::exit(1),
            Err(_) => std::process::exit(2),
        };
    }
    let tray = matches!(&args[..],[v] if v=="--tray");
    ensure!(args.is_empty() || tray, "Unsupported command");
    let profile = Profile::application()?;
    let exe = std::env::current_exe()?;
    if !profile.isolated {
        tt_updates::validate_location(&exe)?;
    }
    let _running = profile.runner_guard()?;
    let Some(_owner) = tt_store::claim(&profile.data.join(".desktop"))? else {
        if !tray && !profile.isolated {
            tt_ui::show_existing();
        }
        return Ok(());
    };
    let _legacy = profile.reserve_legacy_shells()?;
    profile.prepare_app(&exe, false)?;
    let allow_activation = !profile.isolated;
    let desktop = Desktop::new(profile, exe)?;
    let mut spec = WindowSpec::new("TentTimer", 1200., 800.).min(420., 480.);
    spec.tray = true;
    spec.accept_activation = allow_activation;
    spec.visible = !tray;
    tt_ui::show(spec, desktop)
}

pub(super) fn parse_trigger(args: &[OsString]) -> Result<ScheduleTrigger> {
    ensure!(matches!(args.len(), 6 | 7), "Invalid schedule arguments");
    let args = args
        .iter()
        .map(|arg| {
            arg.to_str()
                .map(String::from)
                .context("Invalid task argument")
        })
        .collect::<Result<Vec<_>>>()?;
    ScheduleTrigger::parse(&args).context("Invalid schedule trigger")
}

fn scheduled(args: &[OsString]) -> Result<bool> {
    // Reject malformed and redirected invocations before opening a gate or
    // creating any file. Stale callbacks cannot bootstrap an uninstalled app.
    let trigger = parse_trigger(args)?;
    let exe = std::env::current_exe()?;
    let profile = Profile::application()?;
    let _running = profile.dispatch_guard()?;
    let scheduler = Scheduler::new(&profile.data, &exe);
    let callbacks = Callbacks { dir: &profile.data };
    scheduler
        .run(trigger, &callbacks)
        .inspect_err(|e| log(&profile.data, &format!("Dispatch stopped: {e:#}")))
}

struct Callbacks<'a> {
    dir: &'a Path,
}
impl Callbacks<'_> {
    fn style(&self) -> Result<(Style, bool)> {
        let s = Settings::load(self.dir)?;
        let custom = Custom::read(self.dir, &s).0;
        Ok((
            Style::new(resolve_theme(&s, &custom, false), Locale::new(&s.language)),
            s.dry_run,
        ))
    }
}
impl Effects for Callbacks<'_> {
    fn ask(
        &self,
        schedule: &Schedule,
        due: Instant,
        reminder: PowerReminder,
    ) -> Result<PostponeDecision> {
        let (style, dry) = self.style()?;
        tt_audit::ask(schedule, due, reminder, dry, style)
    }
    fn before_power(&self, plan: &Schedule, record: &RunRecord) -> Result<Option<PowerCompletion>> {
        tt_audit::Audit::new(self.dir).before_power(plan, record)
    }
    fn wait_for_wake_evidence(&self, schedule: &Schedule, record: &RunRecord) -> Result<bool> {
        AutomationStore::new(self.dir).wait_for_wake_evidence(schedule, record)
    }
    fn after_wake(&self, schedule: &Schedule, record: &RunRecord, check: WakeCheck) -> Result<()> {
        if let Some((revision, request)) =
            AutomationStore::new(self.dir).after_wake(schedule, record, check)?
        {
            tt_automation_ui::run_scheduled(
                self.style()?.0,
                self.dir,
                revision,
                request,
                schedule,
            )?;
        }
        Ok(())
    }
}
