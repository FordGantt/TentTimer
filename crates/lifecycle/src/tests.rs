use super::*;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Default)]
struct RegistrationProbe {
    calls: RefCell<Vec<&'static str>>,
    fail: Cell<bool>,
    transfer_failure: Cell<bool>,
    unregister_failure: Cell<bool>,
    grants: RefCell<Vec<PathBuf>>,
}
impl Registrations for RegistrationProbe {
    fn take_over(&self, _: &Path) -> Result<()> {
        self.calls.borrow_mut().push("take");
        ensure!(!self.transfer_failure.get(), "synthetic transfer failure");
        Ok(())
    }
    fn detach(&self, _: &Path) -> Result<()> {
        self.calls.borrow_mut().push("detach");
        Ok(())
    }
    fn arm(&self) -> Result<()> {
        self.calls.borrow_mut().push("arm");
        ensure!(!self.fail.get(), "synthetic failure");
        Ok(())
    }
    fn forget_preset_grant(&self, dir: &Path) -> Result<()> {
        self.grants.borrow_mut().push(dir.to_owned());
        Ok(())
    }
    fn unregister(&self) -> Result<()> {
        self.calls.borrow_mut().push("unregister");
        ensure!(
            !self.unregister_failure.get(),
            "synthetic unregister failure"
        );
        Ok(())
    }
}

struct Fixture {
    root: PathBuf,
    profile: Profile,
    registrations: RegistrationProbe,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("TT 数据迁移 {}", Uuid::new_v4()));
        let profile = Profile::from_folders(&root.join("roaming"), &root.join("local"));
        Self {
            root,
            profile,
            registrations: RegistrationProbe::default(),
        }
    }
    fn v1(&self) -> Result<()> {
        let p = &self.profile.previous;
        write_json(
            &p.join("settings.json"),
            &json!({"DryRun":true,"Language":"zh-Hans","Theme":"Space","SpaceUnlocked":true,
            "CustomThemeId":"c7088a0fba5d48e78b8fe7a39731486b","ShutdownGraceSeconds":71,"ExperimentalOption":9}),
        )?;
        write_json(
            &p.join("schedules.json"),
            &[
                Schedule::default(),
                Schedule {
                    enabled: false,
                    ..Default::default()
                },
            ],
        )?;
        write_json(&p.join("history.json"), &json!([]))?;
        write_bytes(&p.join("wake-timer-guide.state"), b"read")?;
        write_json(
            &p.join("appearance/theme-c7088a0fba5d48e78b8fe7a39731486b.json"),
            &json!({
                "Version":1,"Profile":{"Wallpaper":{"Path":self.root.join("family.jpg")},"Modules":[{"Id":"language"}]}
            }),
        )?;
        write_bytes(&self.root.join("family.jpg"), b"original personal file")?;
        write_bytes(
            &p.join("shutdown-audit/options.json"),
            br#"{"Enabled":true}"#,
        )?;
        write_bytes(
            &p.join("automation/runs/c7088a0fba5d48e78b8fe7a39731486b-1789785455.claim"),
            b"1",
        )?;
        write_bytes(
            &p.join("automation/runs/0000000000000011952-c7088a0fba5d48e78b8fe7a39731486b.json"),
            b"{}",
        )?;
        write_bytes(
            &p.join("schedules.json.runs/c7088a0fba5d48e78b8fe7a39731486b.json"),
            b"{}",
        )?;
        Ok(())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn preserves_full_legacy_profile_on_import_uninstall_reinstall_then_fresh_start() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    let summary = p.inspect()?;
    assert!(summary.present && summary.previous_version);
    assert_eq!(summary.schedules, 2);
    let old = fs::read(p.previous.join("settings.json"))?;
    p.install(true, r)?;
    let s = Settings::load(&p.data)?;
    assert_eq!(s.theme, "Space");
    assert!(s.space_unlocked && s.dry_run && s.start_at_sign_in_default_applied);
    assert_eq!(s.language, "zh-Hans");
    assert_eq!(s.reminder_seconds, 71);
    assert_eq!(s.additional["ExperimentalOption"], 9);
    assert_eq!(fs::read(p.previous.join("settings.json"))?, old);
    let current = validate(&p.data)?;
    assert!(current[0].enabled && !current[1].enabled);
    let paused = validate(&p.previous)?;
    assert!(paused.iter().all(|s| !s.enabled));
    assert_eq!(paused[0].id, current[0].id);
    let archive = fs::read_dir(&p.previous)?
        .flatten()
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("schedules.pre-v2-")
        })
        .unwrap()
        .path();
    assert_eq!(read_json::<Vec<Schedule>>(&archive)?.unwrap(), current);
    assert_eq!(fs::read(p.data.join("wake-timer-guide.state"))?, b"read");
    for sub in [
        "appearance",
        "automation/runs",
        "schedules.json.runs",
        "shutdown-audit",
    ] {
        for entry in fs::read_dir(p.previous.join(sub))? {
            let file = entry?.path();
            assert_eq!(
                fs::read(p.data.join(file.strip_prefix(&p.previous)?))?,
                fs::read(file)?
            );
        }
    }
    let activation: Activation = read_json(&p.data.join("activation.json"))?.unwrap();
    assert!(activation.not_before > Local::now().fixed_offset() + TimeDelta::seconds(100));
    let empty = Path::new("unused");
    p.prepare_app(empty, true)?;
    let edited = Settings::edit(&p.data, |s| s.language = "fr".into())?;
    p.uninstall(false, r)?;
    assert!(p.prepare_app(empty, true).is_err());
    assert_eq!(edited, Settings::load(&p.data)?);
    assert!(!p.inspect()?.previous_version);
    p.install(true, r)?;
    assert_eq!(Settings::load(&p.data)?, edited);
    p.prepare_app(empty, true)?;
    assert_eq!(
        &*r.calls.borrow(),
        &["take", "arm", "unregister", "take", "arm"]
    );
    for file in [
        "notes.txt",
        "appearance/photo.png",
        "automation/runs/family.claim",
        "shutdown-audit/entry-do-not-touch.json",
    ] {
        write_bytes(&p.data.join(file), b"unowned")?;
    }
    write_bytes(
        &p.cache.join("updates/TentTimer-v3.0.1-Setup-x64.exe"),
        b"test",
    )?;
    write_bytes(&p.cache.join("updates/not-our-data.zip"), b"user data")?;
    p.uninstall(true, r)?;
    for dir in [&p.previous, &p.data] {
        assert!(!dir.join("schedules.json").exists());
        assert!(!dir.join("settings.json").exists());
        assert!(
            !dir.join("appearance/theme-c7088a0fba5d48e78b8fe7a39731486b.json")
                .exists()
        );
    }
    assert!(
        !p.cache
            .join("updates/TentTimer-v3.0.1-Setup-x64.exe")
            .exists()
    );
    assert!(p.cache.join("updates/not-our-data.zip").exists());
    for file in [
        "notes.txt",
        "appearance/photo.png",
        "automation/runs/family.claim",
        "shutdown-audit/entry-do-not-touch.json",
    ] {
        assert_eq!(fs::read(p.data.join(file))?, b"unowned")
    }
    assert_eq!(
        fs::read(f.root.join("family.jpg"))?,
        b"original personal file"
    );
    assert!(!archive.exists());
    assert!(!p.inspect()?.present);
    p.install(true, r)?;
    assert!(validate(&p.data)?.is_empty());
    assert!(!Settings::load(&p.data)?.space_unlocked);
    Ok(())
}

#[test]
fn unsuccessful_takeover_never_changes_legacy_plans() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    let file = p.previous.join("schedules.json");
    let old = fs::read(&file)?;
    r.transfer_failure.set(true);
    assert!(p.install(true, r).is_err());
    assert_eq!(old, fs::read(&file)?);
    assert!(p.dispatch_guard().is_err());
    assert_eq!(&*r.calls.borrow(), &["take"]);
    r.transfer_failure.set(false);
    p.install(true, r)?;
    assert!(validate(&p.previous)?.iter().all(|s| !s.enabled));
    Ok(())
}

#[test]
fn failed_registration_never_authorizes_dispatch_and_retry_is_idempotent() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    let original = fs::read(p.previous.join("schedules.json"))?;
    let key = retirement::Snapshot::capture(p, Source::Previous, None)?
        .unwrap()
        .key();
    r.fail.set(true);
    assert!(p.install(true, r).is_err());
    assert!(validate(&p.previous)?.iter().all(|s| !s.enabled));
    assert_eq!(
        fs::read(p.previous.join(format!("schedules.pre-v2-{key}.json")))?,
        original
    );
    assert!(p.prepare_app(Path::new("unused"), true).is_err());
    assert!(p.data.join("detached.state").is_file());
    assert!(!p.data.join("profile.json").exists());
    assert!(p.install(false, r).is_err());
    // A partial arm can advance a schedule, checkpoint, or history record.
    // Replaying the v1 copy would either lose the change or hit a collision.
    let mut plans = validate(&p.data)?;
    plans[0].enabled = !plans[0].enabled;
    write_json(&p.data.join("schedules.json"), &plans)?;
    write_bytes(&p.data.join("tenttimer.log"), b"v2 registration started")?;
    r.fail.set(false);
    p.install(true, r)?;
    assert_eq!(validate(&p.data)?, plans);
    assert!(validate(&p.previous)?.iter().all(|s| !s.enabled));
    assert!(!p.data.join(".seeded-v2.json").exists());
    assert_eq!(p.inspect()?.schedules, 2);
    assert!(!p.data.join("detached.state").exists());
    Ok(())
}

#[test]
fn declining_legacy_import_preserves_source_without_firing_old_jobs() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    p.install(false, r)?;
    assert_eq!(&*r.calls.borrow(), &["detach", "arm"]);
    assert!(validate(&p.data)?.is_empty());
    assert_eq!(validate(&p.previous)?.len(), 2);
    assert!(validate(&p.previous)?.iter().all(|s| !s.enabled));
    Ok(())
}
#[test]
fn invalid_legacy_never_overwrites_or_makes_a_new_live_profile() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    let path = p.previous.join("schedules.json");
    write_bytes(&path, b"bad")?;
    assert!(p.install(true, r).is_err());
    assert_eq!(fs::read(&path)?, b"bad");
    assert!(r.calls.borrow().is_empty());
    assert!(!p.data.join("settings.json").exists());
    Ok(())
}
#[test]
fn unknown_schema_and_competing_profiles_stop_registration() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    write_json(&p.original.join("schedules.json"), &json!([]))?;
    assert!(p.install(true, r).is_err());
    write_json(
        &p.data.join("profile.json"),
        &json!({"Product":"TentTimer","Version":999,"Imported":"New"}),
    )?;
    assert!(p.install(true, r).is_err());
    assert!(r.calls.borrow().is_empty());
    Ok(())
}
#[test]
fn scheduled_callbacks_cannot_bootstrap_profiles_or_borrow_test_profiles() -> Result<()> {
    let mut f = Fixture::new();
    let p = &mut f.profile;
    assert!(p.prepare_app(Path::new("unused"), true).is_err());
    assert!(!p.data.try_exists()?);
    p.isolated = true;
    p.prepare_app(Path::new("unused"), false)?;
    assert!(Settings::load(&p.data)?.dry_run);
    assert!(p.prepare_app(Path::new("unused"), true).is_err());
    Ok(())
}

#[test]
fn two_generations_of_logs_are_imported_without_name_collision() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    write_bytes(&p.previous.join("nappilot.log"), b"oldest")?;
    write_bytes(&p.previous.join("tenttimer.log"), b"newer")?;
    p.install(true, &f.registrations)?;
    assert_eq!(fs::read(p.data.join("nappilot.log"))?, b"oldest");
    assert!(fs::read(p.data.join("tenttimer.log"))?.starts_with(b"newer"));
    Ok(())
}

#[test]
fn changing_legacy_schedule_while_recovering_refuses_overwrite() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let r = &f.registrations;
    let before = validate(&p.previous)?;
    r.fail.set(true);
    assert!(p.install(true, r).is_err());
    assert!(validate(&p.previous)?.iter().all(|s| !s.enabled));
    let mut changed = before;
    changed[0].name = "Edited with 1.x".into();
    write_json(&p.previous.join("schedules.json"), &changed)?;
    r.fail.set(false);
    assert!(p.install(true, r).is_err());
    assert_eq!(changed, validate(&p.previous)?);
    assert!(p.dispatch_guard().is_err());
    Ok(())
}

#[test]
fn archive_preserves_raw_bytes_including_unrecognized_fields_and_refuses_collisions() -> Result<()>
{
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let path = p.previous.join("schedules.json");
    let mut v: serde_json::Value = read_json(&path)?.unwrap();
    v[0]["Future"] = json!({"Name":"preserved"});
    write_json(&path, &v)?;
    let raw = fs::read(&path)?;
    let snap = retirement::Snapshot::capture(p, Source::Previous, None)?.unwrap();
    let id = snap.key();
    let archive = p.previous.join(format!("schedules.pre-v2-{id}.json"));
    write_bytes(&archive, b"other data")?;
    assert!(snap.retire().is_err());
    assert_eq!(raw, fs::read(&path)?);
    assert_eq!(fs::read(&archive)?, b"other data");
    fs::remove_file(&archive)?;
    let snap = retirement::Snapshot::capture(p, Source::Previous, None)?.unwrap();
    snap.retire()?;
    let snap = retirement::Snapshot::capture(p, Source::Previous, Some(&id))?.unwrap();
    snap.retire()?;
    assert_eq!(raw, fs::read(&archive)?);
    let paused: serde_json::Value = read_json(&path)?.unwrap();
    assert_eq!(paused[0]["Future"], v[0]["Future"]);
    assert_eq!(paused[0]["Enabled"], false);
    Ok(())
}

#[test]
fn stale_dispatch_no_side_effects_before_install_and_after_purge() -> Result<()> {
    let f = Fixture::new();
    let p = &f.profile;
    assert!(p.dispatch_guard().is_err());
    assert!(!p.previous.exists());
    p.install(true, &f.registrations)?;
    let running = p.dispatch_guard()?;
    assert!(p.previous.join(".tenttimer-running-v2").is_file());
    drop(running);
    p.uninstall(true, &f.registrations)?;
    assert!(p.dispatch_guard().is_err());
    assert!(!p.data.exists());
    Ok(())
}

#[test]
fn portable_login_transfer_retries_after_an_interruption_only_until_success() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    p.activate(true, &f.registrations, true)?;
    assert!(p.schema()?.unwrap().startup_pending);
    assert!(
        p.finish_login_transfer(|| anyhow::bail!("login value in use"))
            .is_err()
    );
    let reopened = Profile::from_folders(&f.root.join("roaming"), &f.root.join("local"));
    let calls = Cell::new(0);
    for _ in 0..2 {
        reopened.finish_login_transfer(|| {
            calls.set(calls.get() + 1);
            Ok(())
        })?;
    }
    assert_eq!(calls.get(), 1);
    assert!(!p.schema()?.unwrap().startup_pending);
    Ok(())
}

#[test]
fn wizard_selection_supersedes_pending_portable_handoff() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    p.activate(true, &f.registrations, true)?;
    p.install(true, &f.registrations)?;
    p.finish_login_transfer(|| panic!("wizard owns the startup choice"))?;
    assert!(!p.schema()?.unwrap().startup_pending);
    Ok(())
}

#[test]
fn fresh_plans_are_not_delayed_and_purge_forgets_orphaned_grants_only_for_owned_profiles()
-> Result<()> {
    let f = Fixture::new();
    let p = &f.profile;
    let tasks = &f.registrations;
    p.install(true, tasks)?;
    let start: Activation = read_json(&p.data.join("activation.json"))?.unwrap();
    assert!(start.not_before <= Local::now().fixed_offset());
    assert!(!p.data.join("automation/presets.dat").exists());
    p.uninstall(false, tasks)?;
    assert!(tasks.grants.borrow().is_empty());
    p.install(true, tasks)?;
    p.uninstall(true, tasks)?;
    assert_eq!(
        &*tasks.grants.borrow(),
        &[p.data.clone(), p.previous.clone()]
    );
    Ok(())
}

#[test]
fn lost_schedule_index_blocks_execution_and_reactivation_but_not_unregistration() -> Result<()> {
    let f = Fixture::new();
    let p = &f.profile;
    let t = &f.registrations;
    p.install(true, t)?;
    let path = p.data.join("schedules.json");
    fs::remove_file(&path)?;
    t.calls.borrow_mut().clear();
    assert!(p.inspect().is_err());
    assert!(p.require_active().is_err());
    assert!(p.install(true, t).is_err());
    assert!(!path.exists() && t.calls.borrow().is_empty());
    p.uninstall(false, t)?;
    assert_eq!(*t.calls.borrow(), ["unregister"]);
    Ok(())
}

#[test]
fn preflight_rejects_broken_progress_before_touching_legacy_plans() -> Result<()> {
    let f = Fixture::new();
    f.v1()?;
    let p = &f.profile;
    let first = validate(&p.previous)?[0].id;
    let file = p.previous.join("schedules.json");
    let old = fs::read(&file)?;
    let step = p
        .previous
        .join("schedules.json.runs")
        .join(format!("{}.json", first.simple()));
    write_bytes(&step, b"{")?;
    assert!(p.install(true, &f.registrations).is_err());
    assert!(f.registrations.calls.borrow().is_empty());
    assert_eq!(fs::read(&file)?, old);
    assert!(p.schema()?.is_none());
    assert_eq!(fs::read(step)?, b"{");
    Ok(())
}

#[test]
fn empty_v1_profile_without_a_schedule_index_can_still_upgrade() -> Result<()> {
    let f = Fixture::new();
    let p = &f.profile;
    write_json(&p.previous.join("settings.json"), &json!({"DryRun":true}))?;
    p.install(true, &f.registrations)?;
    p.require_active()?;
    assert!(validate(&p.data)?.is_empty());
    Ok(())
}

#[test]
fn legacy_runs_without_a_manifest_stop_import_and_clean_install_before_transfer() -> Result<()> {
    for original in [true, false] {
        for has_settings in [true, false] {
            let f = Fixture::new();
            let p = &f.profile;
            let dir = if original { &p.original } else { &p.previous };
            if has_settings {
                write_json(&dir.join("settings.json"), &json!({"DryRun":true}))?;
            }
            let runs = dir.join("schedules.json.runs");
            write_bytes(&runs.join("user-note.json"), b"unrelated")?;
            assert!(p.inspect().is_ok());
            let log = runs.join(format!("{}.json", Uuid::new_v4().simple()));
            write_bytes(&log, b"{}")?;
            assert!(p.inspect().is_err());
            for import in [false, true] {
                assert!(p.install(import, &f.registrations).is_err());
                assert!(f.registrations.calls.borrow().is_empty());
                assert!(!p.data.join("profile.json").exists());
                assert_eq!(fs::read(&log)?, b"{}");
            }
            // An explicit empty manifest is authoritative after the last
            // plan was deleted. Never synthesize a new plan from old records.
            write_bytes(&dir.join("schedules.json"), b"[]")?;
            assert_eq!(p.inspect()?.schedules, 0);
            p.install(true, &f.registrations)?;
            assert!(validate(&p.data)?.is_empty());
        }
    }
    Ok(())
}

#[test]
fn failed_unregister_blocks_dispatch_without_deleting_profiles_and_can_be_retried() -> Result<()> {
    for purge in [false, true] {
        let f = Fixture::new();
        f.v1()?;
        let p = &f.profile;
        let tasks = &f.registrations;
        p.install(true, tasks)?;
        p.require_active()?;
        let preserved = [
            p.data.join("settings.json"),
            p.data.join("schedules.json"),
            p.previous.join("schedules.json"),
            p.previous.join("settings.json"),
        ];
        let before = preserved
            .iter()
            .map(fs::read)
            .collect::<std::io::Result<Vec<_>>>()?;
        tasks.calls.borrow_mut().clear();
        tasks.unregister_failure.set(true);
        let err = p.uninstall(purge, tasks).unwrap_err();
        assert!(err.to_string().contains("synthetic unregister failure"));
        assert_eq!(*tasks.calls.borrow(), ["unregister"]);
        assert!(tasks.grants.borrow().is_empty());
        assert!(p.data.join("detached.state").is_file());
        assert!(p.prepare_app(Path::new("unused"), true).is_err());
        for (path, bytes) in preserved.iter().zip(&before) {
            assert_eq!(&fs::read(path)?, bytes);
        }
        tasks.unregister_failure.set(false);
        p.uninstall(purge, tasks)?;
        assert_eq!(*tasks.calls.borrow(), ["unregister", "unregister"]);
        assert!(p.prepare_app(Path::new("unused"), true).is_err());
        for path in preserved {
            assert_eq!(path.try_exists()?, !purge);
        }
        assert_eq!(
            fs::read(f.root.join("family.jpg"))?,
            b"original personal file"
        );
        if !purge {
            p.install(true, tasks)?;
            p.require_active()?;
            assert_eq!(fs::read(p.data.join("schedules.json"))?, before[1]);
        }
    }
    Ok(())
}

#[test]
fn removing_only_the_program_remains_possible_with_damaged_profile_metadata() -> Result<()> {
    let f = Fixture::new();
    let p = &f.profile;
    f.v1()?;
    p.install(true, &f.registrations)?;
    let schema = p.data.join("profile.json");
    let settings = p.data.join("settings.json");
    let saved = fs::read(&settings)?;
    write_bytes(&schema, b"{")?;
    f.registrations.calls.borrow_mut().clear();
    assert!(p.uninstall(true, &f.registrations).is_err());
    assert!(f.registrations.calls.borrow().is_empty());
    p.uninstall(false, &f.registrations)?;
    assert_eq!(*f.registrations.calls.borrow(), vec!["unregister"]);
    assert_eq!(fs::read(settings)?, saved);
    assert_eq!(fs::read(schema)?, b"{");
    assert!(p.data.join("detached.state").is_file());
    assert!(f.registrations.grants.borrow().is_empty());
    Ok(())
}
