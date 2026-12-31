//! All tests use synthetic profiles, clocks, window metadata and UI events.
//! No desktop subscription, real capture or power operation is needed.
use super::*;
use crate::model::*;
use chrono::TimeDelta;
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    sync::{Barrier, Mutex},
    thread,
};
use tempfile::TempDir;
use tt_scheduler::{Instant, PowerAction};
use uuid::Uuid;

pub(crate) fn now() -> Instant {
    "2026-12-20T12:00:00.1234567+00:00".parse().unwrap()
}

pub(crate) fn sample() -> ShutdownLog {
    ShutdownLog {
        id: Uuid::new_v4(),
        schedule_id: Uuid::new_v4(),
        task_name: "Studio".into(),
        action: PowerAction::Restart,
        scheduled_for: Some(now() - TimeDelta::seconds(5)),
        detected_at: now(),
        result: ShutdownRequest::Accepted,
        snapshot: snapshot().sanitized(&HashSet::from(["ignored.exe".into()])),
    }
}

fn snapshot() -> ApplicationSnapshot {
    use ApplicationStatus::*;
    let entries = [
        ("Example App", "Editor", Running),
        ("Same app", "editor.EXE", Minimized),
        ("Hidden", "ignored.exe", Unresponsive),
        ("Other App", "Helper.EXE", Unknown),
    ];
    ApplicationSnapshot {
        applications: entries
            .into_iter()
            .map(|(name, process, status)| RunningApplication {
                name: name.into(),
                process: process.into(),
                status,
                icon_png: Some(vec![1, 2, 3]),
            })
            .collect(),
        incomplete: false,
    }
}

pub(crate) fn enabled() -> ShutdownAuditOptions {
    ShutdownAuditOptions {
        detect: true,
        remind_at_sign_in: true,
        remind_after_resume: true,
        ignore: vec!["IgNoReD".into()],
        ..ShutdownAuditOptions::default()
    }
}

struct Profile {
    _temp: TempDir,
    audit: Audit,
    clock: Arc<Mutex<Instant>>,
    plan: Schedule,
}

impl Profile {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let mut audit = Audit::isolated(temp.path());
        let clock = Arc::new(Mutex::new(now()));
        let shared = clock.clone();
        audit.archive.clock = Arc::new(move || *shared.lock().unwrap());
        let plan = Schedule {
            name: "Night 1".into(),
            action: PowerAction::Restart,
            ..Schedule::default()
        };
        Self {
            _temp: temp,
            audit,
            clock,
            plan,
        }
    }

    fn opt_in(&self) {
        self.audit.save_options(&enabled()).unwrap();
        self.dry(false);
    }

    fn dry(&self, value: bool) {
        Settings {
            dry_run: value,
            ..Settings::default()
        }
        .save(&self.audit.dir)
        .unwrap();
    }

    fn run(&self) -> RunRecord {
        let at = *self.clock.lock().unwrap();
        RunRecord {
            id: Uuid::new_v4(),
            schedule_id: self.plan.id,
            name: self.plan.name.clone(),
            use_action_name: false,
            action: self.plan.action,
            outcome: RunOutcome::Done,
            ran_at: at,
            scheduled_for: Some(at - TimeDelta::seconds(5)),
            detail: None,
            initial_wake_detail: None,
        }
    }

    fn simulate(
        &self,
        run: &RunRecord,
        capture: impl FnOnce(&HashSet<String>) -> Result<ApplicationSnapshot>,
    ) -> Option<PowerCompletion> {
        // Only the private seam receiving a required fake can pass the isolation
        // check. The public instance remains isolated throughout the test.
        let mut delivery = self.audit.clone();
        delivery.isolated = false;
        delivery.before_using(&self.plan, run, capture).unwrap()
    }

    fn begin(&self) -> PowerCompletion {
        self.simulate(&self.run(), |ignored| {
            assert!(ignored.contains("ignored.exe"));
            Ok(snapshot())
        })
        .unwrap()
    }

    fn advance(&self, delta: TimeDelta) {
        *self.clock.lock().unwrap() += delta;
    }

    fn rows(&self) -> Vec<ShutdownLog> {
        let mut result = Vec::new();
        self.audit
            .archive
            .history(
                None,
                "",
                None,
                || false,
                |entry| {
                    result.push(entry);
                    true
                },
            )
            .unwrap();
        result
    }

    fn single(&self) -> ShutdownLog {
        let mut records = self.rows();
        assert_eq!(records.len(), 1);
        records.pop().unwrap()
    }
}

#[test]
fn opt_in_is_required_and_disabled_has_no_storage_or_scan() {
    let f = Profile::new();
    assert_eq!(f.audit.options().unwrap(), ShutdownAuditOptions::default());
    assert!(f.simulate(&f.run(), |_| panic!("scan")).is_none());
    assert_eq!(fs::read_dir(&f.audit.dir).unwrap().count(), 0);
    f.opt_in();
    f.audit
        .save_options(&ShutdownAuditOptions {
            detect: false,
            ..enabled()
        })
        .unwrap();
    let options = f.audit.options().unwrap();
    assert!(!options.remind_after_resume && !options.remind_at_sign_in);
    assert!(f.simulate(&f.run(), |_| panic!("scan")).is_none());
}

#[test]
fn only_matching_shutdown_and_restart_requests_are_eligible() {
    let mut f = Profile::new();
    f.opt_in();
    let mut run = f.run();
    for outcome in [
        RunOutcome::CancelledForToday,
        RunOutcome::Postponed,
        RunOutcome::SkippedLate,
        RunOutcome::Failed,
        RunOutcome::WakeUnconfirmed,
    ] {
        run.outcome = outcome;
        assert!(f.simulate(&run, |_| panic!("scan")).is_none());
    }
    run = f.run();
    run.schedule_id = Uuid::new_v4();
    assert!(f.simulate(&run, |_| panic!("scan")).is_none());
    run = f.run();
    run.action = PowerAction::Shutdown;
    assert!(f.simulate(&run, |_| panic!("scan")).is_none());
    for action in [PowerAction::Sleep, PowerAction::Wake] {
        f.plan.action = action;
        assert!(f.simulate(&f.run(), |_| panic!("scan")).is_none());
    }
    assert!(f.rows().is_empty());
}

#[test]
fn simulation_isolation_and_changed_settings_prohibit_real_metadata() {
    let f = Profile::new();
    f.opt_in();
    assert!(f.audit.before_power(&f.plan, &f.run()).unwrap().is_none());
    assert!(
        f.simulate(
            &RunRecord {
                outcome: RunOutcome::DryRun,
                ..f.run()
            },
            |_| panic!("scan")
        )
        .is_none()
    );
    f.dry(true);
    assert!(f.simulate(&f.run(), |_| panic!("scan")).is_none());
    f.dry(false);
    assert!(
        f.simulate(&f.run(), |_| {
            f.dry(true);
            Ok(snapshot())
        })
        .is_none()
    );
    assert_eq!(f.rows().len(), 4);
    for log in f.rows() {
        assert_eq!(log.result, ShutdownRequest::Simulated);
        assert_eq!(log.snapshot, ApplicationSnapshot::default());
    }
    assert!(
        f.audit
            .archive
            .candidate(Trigger::Resume, None)
            .unwrap()
            .is_none()
    );
    fs::remove_file(f.audit.dir.join("settings.json")).unwrap();
    assert!(f.simulate(&f.run(), |_| panic!("scan")).is_none());
    assert_eq!(f.rows().len(), 4);
}

#[test]
fn a_preference_edit_mid_scan_is_applied_to_both_stages() {
    let f = Profile::new();
    f.opt_in();
    let done = f
        .simulate(&f.run(), |_| {
            f.audit.save_options(&ShutdownAuditOptions {
                ignore: vec!["Editor.exe".into(), "ignored".into()],
                ..enabled()
            })?;
            Ok(snapshot())
        })
        .unwrap();
    let started = f.single();
    assert_eq!(started.snapshot.applications.len(), 1);
    assert_eq!(started.snapshot.applications[0].process, "Helper.exe");
    done(true);
    assert_eq!(started.snapshot, f.single().snapshot);
    assert!(
        f.simulate(&f.run(), |_| {
            f.audit.save_options(&ShutdownAuditOptions::default())?;
            Ok(snapshot())
        })
        .is_none()
    );
    assert_eq!(f.rows().len(), 1);
}

#[test]
fn started_and_completed_are_distinct_and_v1_tick_and_icon_wire_format_roundtrips() {
    let f = Profile::new();
    f.opt_in();
    let done = f.begin();
    let started = f.single();
    assert_eq!(started.detected_at, now());
    assert_eq!(started.scheduled_for, Some(now() - TimeDelta::seconds(5)));
    assert_eq!(started.task_name, f.plan.name);
    assert_eq!(started.action, f.plan.action);
    assert_eq!(started.schedule_id, f.plan.id);
    assert_eq!(started.result, ShutdownRequest::Started);
    let apps = &started.snapshot.applications;
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].process, "Editor.exe");
    assert_eq!(apps[0].status, ApplicationStatus::Running);
    assert_eq!(apps[0].icon_png.as_deref(), Some(&[1u8, 2, 3][..]));
    let path = f.audit.archive.path(&started);
    assert_eq!(path.file_name().unwrap().len(), 63);
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains(r#""IconPng":"AQID""#));
    assert!(text.contains(r#""Result":"Started""#));
    assert!(!text.to_lowercase().contains("ignored"));
    assert_eq!(
        ticks("1970-01-01T00:00:00Z".parse().unwrap()),
        621355968000000000
    );
    assert_eq!(ticks("0001-01-01T00:00:00Z".parse().unwrap()), 0);
    assert_eq!(
        ticks("9999-12-31T23:59:59.9999999Z".parse().unwrap()),
        MAX_TICKS
    );
    done(true);
    f.audit.archive.complete(started, false).unwrap();
    assert_eq!(f.single().result, ShutdownRequest::Accepted);
}

#[test]
fn capture_failure_retains_partial_status_without_sensitive_diagnostics() {
    let mut f = Profile::new();
    f.opt_in();
    f.plan.action = PowerAction::Shutdown;
    f.plan.use_action_name = true;
    let complete = f
        .simulate(&f.run(), |_| anyhow::bail!("sensitive path"))
        .unwrap();
    complete(false);
    let log = f.single();
    assert!(log.snapshot.incomplete);
    assert!(log.task_name.is_empty());
    assert_eq!(log.action, PowerAction::Shutdown);
    assert_eq!(log.result, ShutdownRequest::Failed);
    let diagnostic = fs::read_to_string(f.audit.dir.join("tenttimer.log")).unwrap();
    assert!(diagnostic.contains("snapshot") && !diagnostic.contains("sensitive"));
    assert!(
        f.audit
            .archive
            .candidate(Trigger::Resume, None)
            .unwrap()
            .is_none()
    );
}

#[test]
fn same_session_and_repeated_notifications_are_suppressed_across_restarts() {
    let f = Profile::new();
    f.opt_in();
    f.begin()(true);
    let archive = &f.audit.archive;
    for sign_in in [None, Some(now()), Some(now() - TimeDelta::minutes(1))] {
        assert!(
            archive
                .candidate(Trigger::SignIn, sign_in)
                .unwrap()
                .is_none()
        );
    }
    let first = archive
        .candidate(Trigger::SignIn, Some(now() + TimeDelta::minutes(1)))
        .unwrap()
        .unwrap();
    assert!(archive.mark_presented(Trigger::SignIn, &first).unwrap());
    assert!(
        archive
            .candidate(Trigger::SignIn, Some(now() + TimeDelta::days(1)))
            .unwrap()
            .is_none()
    );
    assert!(
        archive
            .clone()
            .candidate(Trigger::Resume, None)
            .unwrap()
            .is_none()
    );
    f.advance(TimeDelta::days(1));
    f.begin()(true);
    let next = archive.candidate(Trigger::Resume, None).unwrap().unwrap();
    assert_ne!(first.id, next.id);
    assert!(archive.mark_presented(Trigger::Resume, &next).unwrap());
    archive.delete(&next).unwrap();
    assert!(archive.candidate(Trigger::Resume, None).unwrap().is_none());
    assert!(!archive.mark_presented(Trigger::Resume, &first).unwrap());
}

#[test]
fn simultaneous_resume_and_login_claim_only_one_notification() {
    let f = Profile::new();
    f.opt_in();
    f.begin()(true);
    let first = f.single();
    let barrier = Arc::new(Barrier::new(2));
    let handles = [Trigger::SignIn, Trigger::Resume].map(|trigger| {
        let archive = f.audit.archive.clone();
        let log = first.clone();
        let gate = barrier.clone();
        thread::spawn(move || {
            gate.wait();
            archive.mark_presented(trigger, &log).unwrap()
        })
    });
    assert_eq!(
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .filter(|&v| v)
            .count(),
        1
    );
    let presented = fs::read_to_string(f.audit.archive.root.join("presented.json")).unwrap();
    assert_eq!(presented, format!(r#"{{"Ticks":{}}}"#, ticks(now())));
}

#[test]
fn triggers_are_independent_and_rechecked_when_a_popup_opens() {
    let f = Profile::new();
    f.opt_in();
    f.begin()(true);
    let a = &f.audit.archive;
    let later = Some(now() + TimeDelta::hours(1));
    let item = a.candidate(Trigger::SignIn, later).unwrap().unwrap();
    a.save(&ShutdownAuditOptions {
        remind_at_sign_in: false,
        ..enabled()
    })
    .unwrap();
    assert!(a.candidate(Trigger::SignIn, later).unwrap().is_none());
    assert!(!a.mark_presented(Trigger::SignIn, &item).unwrap());
    assert!(a.candidate(Trigger::Resume, None).unwrap().is_some());
    a.save(&ShutdownAuditOptions {
        remind_after_resume: false,
        ..enabled()
    })
    .unwrap();
    assert!(a.candidate(Trigger::SignIn, later).unwrap().is_some());
    assert!(a.candidate(Trigger::Resume, None).unwrap().is_none());
    a.delete(&item).unwrap();
    assert!(!a.mark_presented(Trigger::SignIn, &item).unwrap());
}

#[test]
fn local_filtering_and_shorter_retention_remove_only_expired_logs() {
    let f = Profile::new();
    f.opt_in();
    f.begin()(true);
    let day = local_day(ticks(now())).unwrap();
    f.advance(TimeDelta::days(2));
    f.begin()(true);
    let a = &f.audit.archive;
    let matching = |query| {
        let mut count = 0;
        a.history(
            Some(day),
            query,
            None,
            || false,
            |_| {
                count += 1;
                true
            },
        )
        .unwrap();
        count
    };
    assert_eq!(matching(" EXAMPLE "), 1);
    assert_eq!(matching("eDiTor.EXE"), 1);
    assert_eq!(matching("ignored"), 0);
    assert_eq!(f.rows().len(), 2);
    a.save(&ShutdownAuditOptions {
        retention_days: 1,
        ..enabled()
    })
    .unwrap();
    assert_eq!(f.rows().len(), 1);
    assert_eq!(matching(""), 0);
    f.advance(TimeDelta::hours(25));
    a.prune().unwrap();
    assert!(f.rows().is_empty());
    assert!(fs::read_dir(&a.root).unwrap().all(|f| {
        !f.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("entry-")
    }));
}

#[test]
fn archive_caps_its_own_entries_at_five_hundred() {
    let f = Profile::new();
    f.opt_in();
    let a = &f.audit.archive;
    let mut row = sample();
    for i in 0..502 {
        row.detected_at = now() - TimeDelta::seconds(i);
        fs::write(a.path(&row), b"{}").unwrap();
    }
    let oldest = a.path(&row);
    a.prune().unwrap();
    assert!(!oldest.exists());
    assert_eq!(
        fs::read_dir(&a.root)
            .unwrap()
            .filter(|f| f
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("entry-"))
            .count(),
        500
    );
}

#[test]
fn deleting_and_clearing_before_completion_cannot_restore_apps_or_preferences() {
    let f = Profile::new();
    f.opt_in();
    let finish = f.begin();
    f.audit.archive.delete(&f.single()).unwrap();
    finish(true);
    assert!(f.rows().is_empty());
    f.begin()(true);
    f.advance(TimeDelta::minutes(5));
    let next = f.begin();
    f.audit.archive.clear().unwrap();
    next(false);
    assert!(f.rows().is_empty());
    assert_eq!(f.audit.options().unwrap(), enabled().normalize());
    assert!(
        fs::read_dir(&f.audit.archive.root).unwrap().all(|p| !p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );
}

#[test]
fn ignore_parser_bounds_input_deduplicates_and_strips_directories() {
    let ignored = ShutdownAuditOptions::parse_ignore(
        r#"  "C:\Work\Allowed App.exe"；ALLOWED APP, runner;foo.exe，RUNNER.exe"#,
    )
    .unwrap();
    assert_eq!(ignored, ["Allowed App.exe", "runner.exe", "foo.exe"]);
    for bad in [
        "odd*.exe",
        "?.exe",
        ".",
        ".exe",
        "..",
        "name:stream",
        "name\u{1}data",
        "folder\\",
    ] {
        assert!(ShutdownAuditOptions::parse_ignore(bad).is_err(), "{bad}");
    }
    assert!(ShutdownAuditOptions::parse_ignore(&"☁".repeat(252)).is_err());
    assert!(ShutdownAuditOptions::parse_ignore(&"🌲".repeat(126)).is_err());
    let many = (0..=MAX_IGNORED)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert!(ShutdownAuditOptions::parse_ignore(&many).is_err());
    assert!(
        ShutdownAuditOptions::parse_ignore(" ;，\n")
            .unwrap()
            .is_empty()
    );
    let f = Profile::new();
    f.audit
        .save_options(&ShutdownAuditOptions {
            ignore: ignored,
            retention_days: u32::MAX,
            ..enabled()
        })
        .unwrap();
    assert_eq!(f.audit.options().unwrap().retention_days, 365);
    let path = f.audit.archive.root.join("options.json");
    assert!(!fs::read_to_string(&path).unwrap().contains("Work"));
    fs::write(
        &path,
        br#"{"Detect":true,"RetentionDays":-5,"Ignore":null}"#,
    )
    .unwrap();
    assert_eq!(f.audit.options().unwrap().retention_days, 1);
    fs::write(path, br#"{"Detect":true,"#).unwrap();
    assert!(f.audit.options().is_err());
    assert!(f.simulate(&f.run(), |_| panic!("scan")).is_none());
}

#[test]
fn damaged_options_never_apply_shorter_defaults_or_remove_unrecognized_files() {
    let f = Profile::new();
    f.opt_in();
    let a = &f.audit.archive;
    a.save(&ShutdownAuditOptions {
        retention_days: 120,
        ..enabled()
    })
    .unwrap();
    f.begin()(true);
    let item = f.single();
    f.advance(TimeDelta::days(90));
    fs::write(a.root.join("options.json"), b"broken").unwrap();
    let interrupted = a.path(&item).with_extension("json.tmp");
    fs::copy(a.path(&item), &interrupted).unwrap();
    let staged = a.root.join(format!(".tt-{}.tmp", Uuid::new_v4().simple()));
    fs::write(&staged, b"interrupted").unwrap();
    let unrelated = [
        "entry-manual.json.tmp",
        ".tt-other.tmp",
        "entry-9999999999999999999-0123456789abcdef0123456789abcdef.json",
        "entry-0000000000000000000-0123456789abcdef0123456789abcde!.json",
        "other.tmp",
    ];
    for file in unrelated {
        fs::write(a.root.join(file), b"unrelated").unwrap();
    }
    a.prune().unwrap();
    assert_eq!(item, f.single());
    a.clear().unwrap();
    assert!(!interrupted.exists());
    assert!(!staged.exists());
    for file in unrelated {
        assert_eq!(fs::read(a.root.join(file)).unwrap(), b"unrelated")
    }
    assert!(a.root.join("options.json").exists());
    assert!(f.rows().is_empty());
}

#[test]
fn history_skips_damaged_spoofed_oversize_or_invalid_status_records() {
    let f = Profile::new();
    f.opt_in();
    f.begin()(true);
    let row = f.single();
    let path = f.audit.archive.path(&row);
    f.advance(TimeDelta::minutes(1));
    f.begin()(true);
    let newest = f.rows()[0].clone();
    let valid = serde_json::to_value(&row).unwrap();
    let mut legacy = valid.clone();
    legacy["Action"] = 1.into();
    legacy["Result"] = 1.into();
    legacy["Snapshot"]["Applications"][0]["Status"] = 0.into();
    tt_store::write_json(&path, &legacy).unwrap();
    assert_eq!(f.rows(), [newest.clone(), row.clone()]);
    for (pointer, value) in [
        ("/Id", serde_json::json!(Uuid::new_v4())),
        ("/Action", "Sleep".into()),
        ("/Result", 99.into()),
        ("/DetectedAt", serde_json::json!(newest.detected_at)),
        ("/Snapshot", serde_json::Value::Null),
        ("/Snapshot/Applications/0/Status", "Oops".into()),
        ("/Snapshot/Applications/0/IconPng", "A".repeat(20000).into()),
        ("/Snapshot/Applications/0/Name", "x".repeat(257).into()),
        ("/Snapshot/Applications/0/Process", "y".repeat(256).into()),
        ("/TaskName", "a".repeat(257).into()),
    ] {
        let mut damaged = valid.clone();
        *damaged.pointer_mut(pointer).unwrap() = value;
        tt_store::write_json(&path, &damaged).unwrap();
        assert_eq!(f.single(), newest);
    }
    fs::File::create(&path)
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    assert_eq!(f.single(), newest);
    fs::write(path, b"invalid").unwrap();
    assert_eq!(f.single(), newest);
}

#[test]
fn a_busy_writer_never_cancels_or_replays_the_power_decision() {
    let f = Profile::new();
    f.opt_in();
    let _locked = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(f.audit.archive.root.join("write.lock"))
        .unwrap();
    assert!(f.simulate(&f.run(), |_| Ok(snapshot())).is_none());
    assert!(f.rows().is_empty());
    assert!(
        fs::read_to_string(f.audit.dir.join("tenttimer.log"))
            .unwrap()
            .contains("unavailable")
    );
}

#[test]
fn snapshot_normalization_limits_bytes_counts_and_utf16_caption_width() {
    let mut data = ApplicationSnapshot::default();
    for i in 0..130 {
        data.applications.push(RunningApplication {
            name: format!("{i:03}\r\n{}", "🌲".repeat(129)),
            process: format!(r"C:\private\app_{i}.exe"),
            status: ApplicationStatus::Minimized,
            icon_png: Some(vec![1; MAX_ICON_BYTES + 1]),
        });
    }
    let result = data.sanitized(&HashSet::new());
    assert_eq!(result.applications.len(), MAX_APPLICATIONS);
    assert!(result.incomplete);
    for app in result.applications {
        assert!(app.name.encode_utf16().count() <= 256 && !app.name.contains(['\r', '\n']));
        assert!(!app.process.contains("private"));
        assert!(app.icon_png.is_none());
    }
}

pub(crate) fn preview(
    label: &str,
    spec: &tt_ui::WindowSpec,
    view: &mut impl tt_ui::View,
    dpi: u32,
) {
    let Some(dir) = std::env::var_os("TT_AUDIT_QA_DIR").map(PathBuf::from) else {
        return;
    };
    assert!(dir.is_absolute());
    tt_store::ensure_dir(&dir).unwrap();
    let file = dir.join(format!("{label}-{dpi}.bmp"));
    tt_store::check_plain(&file).unwrap();
    tt_ui::render_scaled(spec, view, &file, dpi).unwrap();
}

pub(crate) fn visible_regions(
    spec: &tt_ui::WindowSpec,
    view: &mut impl tt_ui::View,
) -> Vec<String> {
    tt_ui::test_regions(spec, view)
        .into_iter()
        .map(|(name, area)| {
            assert!(
                area.x >= -0.1
                    && area.y >= -0.1
                    && area.right() <= spec.w + 0.1
                    && area.bottom() <= spec.h + 0.1
                    && !area.empty(),
                "{name}: {area:?} out of {spec:?}"
            );
            name
        })
        .collect()
}
