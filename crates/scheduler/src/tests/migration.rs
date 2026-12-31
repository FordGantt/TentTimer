use super::*;

fn legacy_task(f: &Fixture, item: &Schedule, enabled: bool) -> String {
    let name = format!("NapPilot-{}", item.id.simple());
    let mut tasks = f.fake.inner.entries.lock().unwrap();
    let mut registration = tasks.remove(&task_name(item.id)).unwrap();
    registration.xml = registration.xml.replace("TentTimer", "NapPilot");
    registration.xml = crate::migration::toggle(&registration.xml, enabled).unwrap();
    registration.state = if enabled { 3 } else { 1 };
    registration.enabled = enabled;
    tasks.insert(name.clone(), registration);
    name
}

fn v1_task(f: &Fixture, item: &Schedule, host: &str, enabled: bool) -> String {
    let old = format!("TentTimer-{}", item.id.simple());
    let mut tasks = f.fake.inner.entries.lock().unwrap();
    let mut task = tasks.remove(&task_name(item.id)).unwrap();
    let xml = task.xml.replace(EXE, host).replace(
        "</RegistrationInfo>",
        &format!(r"<URI>\{old}</URI></RegistrationInfo>"),
    );
    task.xml = crate::migration::toggle(&xml, enabled).unwrap();
    task.state = if enabled { 3 } else { 1 };
    task.enabled = enabled;
    tasks.insert(old.clone(), task);
    old
}

const V1_EXE: &str = r"C:\Legacy\Resources\current\TentTimer.exe";

#[test]
fn old_uninstaller_by_id_cannot_delete_v2_registrations_after_handoff() -> Result<()> {
    let f = Fixture::new();
    let active = f.add(PowerAction::Wake, due(), false);
    let paused = f.add(PowerAction::Shutdown, due() + TimeDelta::minutes(40), false);
    let old_names = [
        v1_task(&f, &active, V1_EXE, true),
        v1_task(&f, &paused, V1_EXE, false),
    ];
    let plans = f.app.all()?;
    f.app.migrate_tasks(f.root.path())?;
    f.app.arm_all()?;
    let transferred = f.fake.inner.entries.lock().unwrap().clone();
    for (name, old) in &transferred {
        assert!(name.starts_with("TentTimer-v2-"));
        assert!(old.xml.contains(&format!(r"<URI>\{name}</URI>")));
        assert!(old.xml.contains(EXE));
        assert!(!old.xml.contains(V1_EXE));
    }
    // The retired uninstaller addresses keys constructed from v1 schedule IDs.
    for old in old_names {
        (&*f.fake).delete(&old)?;
    }
    f.app.migrate_tasks(f.root.path())?;
    assert_eq!(*f.fake.inner.entries.lock().unwrap(), transferred);
    assert_eq!(f.app.all()?, plans);
    assert!(f.app.inspect(&active)?.covers(&active, due()));
    assert_eq!(f.app.inspect(&paused)?.state, RegistrationState::Disabled);
    assert!(f.fake.calls().is_empty());
    Ok(())
}

#[test]
fn v1_collision_with_original_product_or_unverified_host_has_no_side_effects() {
    for conflict in ["wrong-host", "dual", "edited-user", "changed-plan"] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Restart, due(), false);
        let mut original = f.fake.task(&item);
        let old = v1_task(&f, &item, V1_EXE, true);
        {
            let mut entries = f.fake.inner.entries.lock().unwrap();
            let xml = &mut entries.get_mut(&old).unwrap().xml;
            match conflict {
                "wrong-host" => *xml = xml.replace(V1_EXE, r"C:\Unverified\TentTimer.exe"),
                "dual" => {
                    original.xml = original.xml.replace("TentTimer", "NapPilot");
                    entries.insert(format!("NapPilot-{}", item.id.simple()), original);
                }
                "edited-user" => *xml = xml.replace(ACCOUNT, r"PC\External"),
                _ => *xml = xml.replace("--run", "--run invalid"),
            }
        }
        let before = f.fake.inner.entries.lock().unwrap().clone();
        let writes = f.fake.writes.load(Ordering::SeqCst);
        assert!(f.app.migrate_tasks(f.root.path()).is_err(), "{conflict}");
        if conflict != "dual" {
            assert!(
                f.app.detach_legacy_tasks(f.root.path()).is_err(),
                "{conflict}"
            );
        }
        assert_eq!(f.fake.writes.load(Ordering::SeqCst), writes);
        assert_eq!(*f.fake.inner.entries.lock().unwrap(), before);
    }
}

#[test]
fn v1_reappearance_blocks_registration_recovery_and_stale_power_dispatch() -> Result<()> {
    for active in [true, false] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Shutdown, due(), false);
        let trigger = f.trigger(&item);
        let current = f.fake.task(&item);
        let old = v1_task(&f, &item, V1_EXE, true);
        if active {
            f.fake
                .inner
                .entries
                .lock()
                .unwrap()
                .insert(task_name(item.id), current);
        }
        let before = f.fake.inner.entries.lock().unwrap().clone();
        let state = f.app.inspect(&item)?;
        assert_eq!(state.state, RegistrationState::Unknown);
        assert_eq!(
            state.problem.as_deref(),
            Some("legacy-registration-conflict")
        );
        assert!(f.app.save(&item).is_err());
        assert!(f.app.arm_all().is_err());
        f.clock.set(due());
        f.app.run(trigger, &())?;
        assert_eq!(*f.fake.inner.entries.lock().unwrap(), before);
        assert!(f.fake.calls().is_empty());
        assert!(f.app.history()?.is_empty());
        // A v2 uninstall must not remove an unknown installation's key.
        f.app.unregister_all()?;
        assert!(f.fake.inner.entries.lock().unwrap().contains_key(&old));
    }
    Ok(())
}

#[test]
fn opting_out_removes_only_verified_v1_tasks_and_keeps_legacy_data() -> Result<()> {
    let f = Fixture::new();
    let item = f.add(PowerAction::Sleep, due(), true);
    v1_task(&f, &item, V1_EXE, true);
    let plans = f.app.all()?;
    f.app.detach_legacy_tasks(f.root.path())?;
    assert!(f.fake.inner.entries.lock().unwrap().is_empty());
    assert_eq!(f.app.all()?, plans);
    f.app.detach_legacy_tasks(f.root.path())?;
    Ok(())
}

#[test]
fn stale_v1_registration_needs_verified_relocation_and_keeps_an_os_pause() -> Result<()> {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let missing = r"D:\Gone\Resources\current\TentTimer.exe";
    let old = v1_task(&f, &item, missing, false);
    let initial = f.fake.inner.entries.lock().unwrap().clone();
    assert!(f.app.migrate_tasks(f.root.path()).is_err());
    assert!(f.app.detach_legacy_tasks(f.root.path()).is_err());
    assert_eq!(*f.fake.inner.entries.lock().unwrap(), initial);
    f.fake.relocation.store(true, Ordering::SeqCst);
    f.app.migrate_tasks(f.root.path())?;
    assert!(!f.fake.inner.entries.lock().unwrap().contains_key(&old));
    assert!(!f.fake.task(&item).xml.contains(missing));
    assert_eq!(f.app.inspect(&item)?.state, RegistrationState::Disabled);
    assert!(f.fake.calls().is_empty());
    Ok(())
}

#[test]
fn collision_arriving_while_saving_restores_only_the_v2_registration() -> Result<()> {
    let f = Fixture::new();
    let item = f.add(PowerAction::Restart, due(), false);
    let before = f.fake.task(&item);
    let fake = f.fake.clone();
    let key = format!("TentTimer-{}", item.id.simple());
    let old = RegisteredTask {
        xml: before.xml.replace(EXE, V1_EXE),
        ..before.clone()
    };
    let injected = (key.clone(), old.clone());
    *f.fake.on_write.lock().unwrap() = Some(Box::new(move || {
        fake.inner
            .entries
            .lock()
            .unwrap()
            .insert(injected.0, injected.1);
    }));
    let changed = Schedule {
        action: PowerAction::Shutdown,
        ..item.clone()
    };
    assert!(f.app.save(&changed).is_err());
    assert_eq!(f.app.find(item.id)?, Some(item.clone()));
    assert_eq!(f.fake.task(&item), before);
    assert_eq!(f.fake.inner.entries.lock().unwrap()[&key], old);
    assert!(f.fake.calls().is_empty());
    Ok(())
}

#[test]
fn staging_preserves_windows_pauses_weekly_retries_and_one_offs() {
    let f = Fixture::new();
    let once = f.add(PowerAction::Wake, due(), true);
    let recurring = f.add(PowerAction::Sleep, due(), false);
    let original = f.fake.task(&recurring);
    let paused = legacy_task(&f, &once, false);
    let active = legacy_task(&f, &recurring, true);
    f.app.migrate_tasks(f.root.path()).unwrap();
    assert_eq!(
        f.app.inspect(&once).unwrap().state,
        RegistrationState::Disabled
    );
    let mut current = f.fake.task(&recurring);
    let mut xml = current.xml.clone();
    let doc = roxmltree::Document::parse(&current.xml).unwrap();
    let marker = crate::task_xml::child(doc.root_element(), "Data").unwrap();
    assert!(marker.text().unwrap().starts_with("TentTimer:migrate:"));
    xml.replace_range(marker.range(), "");
    current.xml = xml;
    assert_eq!(current, original);
    let map = f.fake.inner.entries.lock().unwrap();
    assert!(!map.contains_key(&paused) && !map.contains_key(&active));
    drop(map);
    let writes = f.fake.writes.load(Ordering::SeqCst);
    f.app.migrate_tasks(f.root.path()).unwrap();
    assert_eq!(f.fake.writes.load(Ordering::SeqCst), writes);
    assert!(f.fake.calls().is_empty());
}

#[test]
fn migration_failure_at_each_write_restores_only_originals() {
    // Two enabled sources plus a disabled one. Three creates, two pairs of
    // pause/enable, and three deletes. Every failure must leave the originals.
    for write in 1..=10 {
        let f = Fixture::new();
        for (i, action) in [
            PowerAction::Wake,
            PowerAction::Shutdown,
            PowerAction::Restart,
        ]
        .into_iter()
        .enumerate()
        {
            let item = f.add(action, due() + TimeDelta::minutes(i as i64), false);
            v1_task(&f, &item, V1_EXE, i != 1);
        }
        let snapshot = f.fake.inner.entries.lock().unwrap().clone();
        f.fake.writes.store(0, Ordering::SeqCst);
        f.fake.fail_write.store(write, Ordering::SeqCst);
        assert!(f.app.migrate_tasks(f.root.path()).is_err(), "write {write}");
        assert_eq!(
            *f.fake.inner.entries.lock().unwrap(),
            snapshot,
            "write {write}"
        );
    }
}

#[test]
fn migration_refuses_dual_busy_foreign_or_elevated_definitions_before_any_write() {
    for condition in [
        "duplicate",
        "busy",
        "different-user",
        "elevated",
        "working-directory",
        "bad-args",
        "trigger",
    ] {
        let f = Fixture::new();
        let a = f.add(PowerAction::Wake, due(), true);
        let b = f.add(PowerAction::Shutdown, due(), false);
        legacy_task(&f, &a, true);
        let original = f.fake.task(&b);
        let old = legacy_task(&f, &b, true);
        {
            let mut map = f.fake.inner.entries.lock().unwrap();
            let value = map.get_mut(&old).unwrap();
            match condition {
                "duplicate" => {
                    map.insert(task_name(b.id), original);
                }
                "busy" => value.state = 4,
                "different-user" => value.xml = value.xml.replace(ACCOUNT, r"PC\Other"),
                "elevated" => value.xml = value.xml.replace("LeastPrivilege", "HighestAvailable"),
                "working-directory" => {
                    value.xml = value.xml.replace(
                        "</Exec>",
                        "<WorkingDirectory>D:\\</WorkingDirectory></Exec>",
                    )
                }
                "bad-args" => value.xml = value.xml.replace("--run", "--run extra"),
                _ => value.xml = value.xml.replace("CalendarTrigger", "RegistrationTrigger"),
            }
        }
        let before = f.fake.inner.entries.lock().unwrap().clone();
        assert!(f.app.migrate_tasks(f.root.path()).is_err(), "{condition}");
        assert_eq!(*f.fake.inner.entries.lock().unwrap(), before);
    }
}

#[test]
fn remove_requires_exact_account_id_host_and_stamp_and_leaves_data_untouched() {
    for (field, other) in [
        (ACCOUNT, "another-user"),
        (EXE, r"C:\Other\TentTimer.exe"),
        ("<Author>TentTimer", "<Author>Other"),
        ("--run", "--run invalid"),
    ] {
        let f = Fixture::new();
        f.add(PowerAction::Shutdown, due(), false);
        let item = f.add(PowerAction::Sleep, due(), true);
        f.fake
            .mutate_task(&item, |t| t.xml = t.xml.replace(field, other));
        let before = f.fake.inner.entries.lock().unwrap().clone();
        assert!(f.app.unregister_all().is_err());
        assert!(f.app.delete(item.id).is_err());
        assert_eq!(f.app.all().unwrap().len(), 2);
        assert_eq!(*f.fake.inner.entries.lock().unwrap(), before);
    }
}

#[test]
fn malformed_or_missing_index_uninstall_targets_only_current_v2_callbacks() -> Result<()> {
    for missing in [true, false] {
        let f = Fixture::new();
        let ours = f.add(PowerAction::Wake, due(), false);
        let paused = f.add(PowerAction::Restart, due(), true);
        (&*f.fake).enable(&task_name(paused.id), false)?;
        let foreign_host = f.add(PowerAction::Sleep, due(), true);
        f.fake
            .mutate_task(&foreign_host, |t| t.xml = t.xml.replace(EXE, V1_EXE));
        let foreign_user = f.add(PowerAction::Shutdown, due(), false);
        f.fake.mutate_task(&foreign_user, |t| {
            t.xml = t.xml.replace(ACCOUNT, "External")
        });
        let old = f.add(PowerAction::Sleep, due(), false);
        let legacy = v1_task(&f, &old, V1_EXE, true);
        let unrelated = f.fake.task(&ours);
        let extra = format!("{}-test", task_name(ours.id));
        f.fake
            .inner
            .entries
            .lock()
            .unwrap()
            .insert(extra.clone(), unrelated);
        let path = f.app.plans_path();
        if missing {
            std::fs::remove_file(&path)?;
        } else {
            std::fs::write(&path, b"invalid")?;
        }
        f.app.unregister_all()?;
        let tasks = f.fake.inner.entries.lock().unwrap();
        assert_eq!(tasks.len(), 4);
        for key in [
            legacy,
            task_name(foreign_user.id),
            task_name(foreign_host.id),
            extra,
        ] {
            assert!(tasks.contains_key(&key));
        }
        assert_eq!(path.exists(), !missing);
        if !missing {
            assert_eq!(std::fs::read(path)?, b"invalid");
        }
    }
    Ok(())
}

#[test]
fn missing_index_uninstall_stops_before_unverified_or_running_task() -> Result<()> {
    for failure in [
        "busy",
        "wrong-key",
        "invalid-trigger",
        "elevated",
        "other-product",
        "missing-principal",
        "bad-uri",
        "extra-action",
        "duplicate-owner",
    ] {
        let f = Fixture::new();
        f.add(PowerAction::Wake, due(), false);
        let item = f.add(PowerAction::Restart, due(), true);
        f.fake.mutate_task(&item, |t| match failure {
            "busy" => t.state = 4,
            "wrong-key" => {
                t.xml = t
                    .xml
                    .replace(&item.id.to_string(), &Uuid::new_v4().to_string())
            }
            "invalid-trigger" => t.xml = t.xml.replace("TimeTrigger", "BootTrigger"),
            "other-product" => t.xml = t.xml.replace("<Author>TentTimer", "<Author>External"),
            "missing-principal" => t.xml = t.xml.replace("UserId", "GroupId"),
            "duplicate-owner" => {
                t.xml = t
                    .xml
                    .replace("</UserId>", "</UserId><UserId>Other</UserId>")
            }
            "bad-uri" => {
                t.xml = t
                    .xml
                    .replace("</RegistrationInfo>", "<URI>Other</URI></RegistrationInfo>")
            }
            "extra-action" => t.xml = t.xml.replace("</Exec>", "</Exec><Exec/>"),
            _ => t.xml = t.xml.replace("LeastPrivilege", "HighestAvailable"),
        });
        let before = f.fake.inner.entries.lock().unwrap().clone();
        std::fs::remove_file(f.app.plans_path())?;
        assert!(f.app.unregister_all().is_err(), "{failure}");
        assert_eq!(*f.fake.inner.entries.lock().unwrap(), before);
    }
    Ok(())
}

#[test]
fn cannot_bypass_locked_duplicate_or_unsupported_indexes_on_uninstall() -> Result<()> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    let f = Fixture::new();
    let plan = f.add(PowerAction::Wake, due(), false);
    let path = f.app.plans_path();
    let before = f.fake.inner.entries.lock().unwrap().clone();
    let exclusive = OpenOptions::new().read(true).share_mode(0).open(&path)?;
    assert!(f.app.unregister_all().is_err());
    drop(exclusive);
    write_json(&path, &[&plan, &plan])?;
    assert!(f.app.unregister_all().is_err());
    write_json(&path, &serde_json::json!({"next_version": 3}))?;
    assert!(f.app.unregister_all().is_err());
    assert_eq!(*f.fake.inner.entries.lock().unwrap(), before);
    Ok(())
}

#[test]
fn migration_keeps_app_pauses_even_with_an_old_windows_registration() -> Result<()> {
    for legacy in [true, false] {
        let f = Fixture::new();
        let stale = f.add(PowerAction::Wake, due(), false);
        if legacy {
            v1_task(&f, &stale, V1_EXE, true);
        }
        let paused = stale.with_enabled(false);
        write_json(&f.app.plans_path(), &[&paused])?;
        f.app.migrate_tasks(f.root.path())?;
        f.restart().arm_all()?;
        assert_eq!(
            f.app.inspect(&paused)?.state,
            RegistrationState::Disabled,
            "legacy={legacy}"
        );
        assert!(!f.fake.task(&paused).enabled);
        f.app.set_enabled(paused.id, true)?;
        assert!(f.app.inspect(&stale)?.covers(&stale, due()));
    }
    Ok(())
}

#[test]
fn legacy_detach_cannot_remove_a_current_v2_registration_or_user_history() {
    let f = Fixture::new();
    let once = f.add(PowerAction::Shutdown, due(), true);
    let current = f.add(PowerAction::Sleep, due(), false);
    let old = legacy_task(&f, &once, false);
    f.app
        .record(&RunRecord::new(&once, due(), due()), false)
        .unwrap();
    f.app.detach_legacy_tasks(f.root.path()).unwrap();
    assert_eq!(f.app.all().unwrap().len(), 2);
    assert_eq!(f.app.history().unwrap().len(), 1);
    assert!(!f.fake.inner.entries.lock().unwrap().contains_key(&old));
    assert_eq!(
        f.app.inspect(&current).unwrap().state,
        RegistrationState::Ready
    );
    f.app.unregister_all().unwrap();
    assert!(f.fake.inner.entries.lock().unwrap().is_empty());
    assert_eq!(f.app.history().unwrap().len(), 1);
}

#[test]
fn moving_a_verified_portable_task_changes_only_its_command_and_preserves_external_pause() {
    for enabled in [true, false] {
        let f = Fixture::new();
        let once = f.add(PowerAction::Shutdown, due(), true);
        let initial = f.fake.task(&once);
        f.fake.mutate_task(&once, |t| {
            t.xml =
                crate::migration::toggle(&t.xml.replace(EXE, r"D:\Moved\TentTimer.exe"), enabled)
                    .unwrap();
            t.enabled = enabled;
            t.state = if enabled { 3 } else { 1 };
        });
        let before = f.fake.task(&once);
        assert_eq!(f.app.reconcile("startup").unwrap().failed, 1);
        assert_eq!(f.fake.task(&once), before);
        f.fake.relocation.store(true, Ordering::SeqCst);
        f.app.reconcile("startup").unwrap();
        let current = f.fake.task(&once);
        assert_eq!(current.enabled, enabled);
        assert_eq!(
            current.xml,
            crate::migration::toggle(&initial.xml, enabled).unwrap()
        );
    }
}

#[test]
fn legacy_arguments_are_preserved_for_passive_reconciliation_only() {
    let f = Fixture::new();
    let plan = f.add(PowerAction::Shutdown, due(), false);
    let old = legacy_task(&f, &plan, true);
    {
        let mut map = f.fake.inner.entries.lock().unwrap();
        let xml = &mut map.get_mut(&old).unwrap().xml;
        *xml = xml.replace(
            &ScheduleTrigger::arguments(&plan, due(), true),
            &format!("--run {}", plan.id),
        );
    }
    f.app.migrate_tasks(f.root.path()).unwrap();
    assert_eq!(
        f.app.inspect(&plan).unwrap().state,
        RegistrationState::Incorrect
    );
    f.app.arm_all().unwrap();
    assert!(f.app.inspect(&plan).unwrap().covers(&plan, due()));
    assert!(f.fake.calls().is_empty());
}

#[test]
fn lost_create_reply_never_confers_ownership_over_a_replacement() {
    for field in ["marker", "calendar", "account"] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Restart, due(), false);
        let old = v1_task(&f, &item, V1_EXE, true);
        let new = task_name(item.id);
        let orig = f.fake.inner.entries.lock().unwrap()[&old].clone();
        let live = new.clone();
        let fake = f.fake.clone();
        *f.fake.on_write.lock().unwrap() = Some(Box::new(move || {
            let mut entries = fake.inner.entries.lock().unwrap();
            let task = entries.get_mut(&live).unwrap();
            task.xml = match field {
                "marker" => task.xml.replace("TentTimer:migrate:", "unrelated:"),
                "calendar" => task.xml.replace("T07:00:00", "T07:35:00"),
                _ => task.xml.replace(ACCOUNT, "Other"),
            };
        }));
        f.fake.writes.store(0, Ordering::SeqCst);
        f.fake.fail_after_write.store(1, Ordering::SeqCst);
        assert!(f.app.migrate_tasks(f.root.path()).is_err());
        let actual = f.fake.inner.entries.lock().unwrap();
        assert_eq!(actual[&old], orig);
        assert!(!actual[&new].enabled);
        assert_eq!(f.fake.writes.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn preexisting_metadata_survives_migration_unchanged() -> Result<()> {
    let f = Fixture::new();
    let item = f.add(PowerAction::Sleep, due(), true);
    let old = v1_task(&f, &item, V1_EXE, true);
    let metadata = "<Data>user data remains untouched</Data>";
    {
        let mut entries = f.fake.inner.entries.lock().unwrap();
        let task = entries.get_mut(&old).unwrap();
        task.xml = task
            .xml
            .replace("<Actions ", &format!("{metadata}<Actions "));
    }
    f.app.migrate_tasks(f.root.path())?;
    let task = f.fake.task(&item);
    assert_eq!(task.xml.matches("<Data>").count(), 1);
    assert!(task.xml.contains(metadata));
    Ok(())
}

#[test]
fn post_commit_rpc_failures_do_not_leave_duplicate_or_half_moved_tasks() {
    // Even a lost create-only reply can be rolled back if the disabled
    // task has this operation's unique marker and passes readback.
    for write in 1..=10 {
        let f = Fixture::new();
        for (i, action) in [PowerAction::Wake, PowerAction::Sleep, PowerAction::Restart]
            .into_iter()
            .enumerate()
        {
            let item = f.add(action, due() + TimeDelta::minutes(i as i64), i == 2);
            legacy_task(&f, &item, i != 1);
        }
        let before = f.fake.inner.entries.lock().unwrap().clone();
        f.fake.writes.store(0, Ordering::SeqCst);
        f.fake.fail_after_write.store(write, Ordering::SeqCst);
        assert!(f.app.migrate_tasks(f.root.path()).is_err(), "write {write}");
        assert_eq!(
            *f.fake.inner.entries.lock().unwrap(),
            before,
            "write {write}"
        );
    }
}

#[test]
fn verified_live_portable_can_transfer_only_during_explicit_setup_and_rollback_is_exact() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let old = r"C:\Portable\TentTimer.exe";
    f.fake
        .mutate_task(&item, |t| t.xml = t.xml.replace(EXE, old));
    f.fake.takeover.store(true, Ordering::SeqCst);
    let original = f.fake.task(&item);
    assert!(f.app.arm_all().is_err());
    // The v2 name is outside the legacy-only uninstall scope.
    f.app.detach_legacy_tasks(f.root.path()).unwrap();
    assert_eq!(f.fake.task(&item), original);
    f.fake.writes.store(0, Ordering::SeqCst);
    f.fake.fail_after_write.store(1, Ordering::SeqCst);
    assert!(f.app.migrate_tasks(f.root.path()).is_err());
    assert_eq!(f.fake.task(&item), original);
    f.app.migrate_tasks(f.root.path()).unwrap();
    assert!(f.fake.task(&item).xml.contains(EXE));
    assert!(f.app.inspect(&item).unwrap().covers(&item, due()));
}

#[test]
fn uninstall_retains_os_pauses_across_missing_registrations_and_later_rearm() {
    let f = Fixture::new();
    let disabled = f.add(PowerAction::Restart, due(), false);
    let trigger_off = f.add(PowerAction::Shutdown, due(), false);
    let enabled = f.add(PowerAction::Wake, due(), false);
    f.fake.mutate_task(&disabled, |t| {
        t.enabled = false;
        t.state = 1;
        t.xml = crate::migration::toggle(&t.xml, false).unwrap();
    });
    f.fake.mutate_task(&trigger_off, |t| {
        t.xml = t
            .xml
            .replacen("<Enabled>true</Enabled>", "<Enabled>false</Enabled>", 1);
    });
    f.app.unregister_all().unwrap();
    assert!(f.fake.inner.entries.lock().unwrap().is_empty());
    for plan in [&disabled, &trigger_off] {
        assert!(!f.app.find(plan.id).unwrap().unwrap().enabled);
    }
    f.activation(start() + TimeDelta::minutes(2));
    f.app.arm_all().unwrap();
    let remaining = f.fake.inner.entries.lock().unwrap();
    assert_eq!(remaining.len(), 1);
    assert!(remaining.contains_key(&task_name(enabled.id)));
    assert!(f.fake.calls().is_empty());
}

#[test]
fn failed_uninstall_restores_every_registration_and_the_original_schedule_profile() {
    for after in [false, true] {
        for position in 1..=3 {
            let f = Fixture::new();
            let disabled = f.add(PowerAction::Shutdown, due(), false);
            f.add(PowerAction::Wake, due(), false);
            f.add(PowerAction::Sleep, due(), true);
            f.fake.mutate_task(&disabled, |t| {
                t.enabled = false;
                t.state = 1;
                t.xml = crate::migration::toggle(&t.xml, false).unwrap();
            });
            let plans = f.app.all().unwrap();
            let original = f.fake.inner.entries.lock().unwrap().clone();
            f.fake.writes.store(0, Ordering::SeqCst);
            let fault = if after {
                &f.fake.fail_after_write
            } else {
                &f.fake.fail_write
            };
            fault.store(position, Ordering::SeqCst);
            assert!(f.app.unregister_all().is_err());
            assert_eq!(f.app.all().unwrap(), plans);
            assert_eq!(*f.fake.inner.entries.lock().unwrap(), original);
        }
    }
}

#[test]
fn ordinal_comparison_does_not_conflate_distinct_windows_names() {
    assert!(crate::migration::same(
        r"C:\TÉST\TentTimer.exe",
        r"c:\tést\tenttimer.EXE"
    ));
    assert!(!crate::migration::same(
        r"C:\Straße\TentTimer.exe",
        r"C:\STRASSE\TentTimer.exe"
    ));
}

#[test]
fn migration_rejects_catch_up_or_busy_tasks_without_modifying_any_state() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    f.fake.mutate_task(&item, |task| {
        task.xml = task
            .xml
            .replace("<StartWhenAvailable>false", "<StartWhenAvailable>true");
    });
    let old = legacy_task(&f, &item, true);
    assert!(f.app.migrate_tasks(f.root.path()).is_err());
    assert!(f.fake.inner.entries.lock().unwrap().contains_key(&old));
    let active = f.add(PowerAction::Sleep, due(), false);
    f.fake.mutate_task(&active, |task| task.state = 4);
    assert!(f.app.unregister_all().is_err());
    assert!(
        f.fake
            .inner
            .entries
            .lock()
            .unwrap()
            .contains_key(&task_name(active.id))
    );
}

#[test]
fn portable_marker_alone_never_proves_v2_host_identity() {
    let f = Fixture::new();
    let marker = f.root.path().join("TentTimer.portable");
    let exe = f.root.path().join("TentTimer.exe");
    std::fs::write(&marker, "TentTimer portable v2\n").unwrap();
    std::fs::write(&exe, b"fixture, not an executable").unwrap();
    assert!(!is_portable_host(&exe));
    assert!(!is_portable_host(&f.root.path().join("Other.exe")));
    assert!(!is_portable_host(std::path::Path::new(
        r"\\server\share\TentTimer.exe"
    )));
}

#[test]
#[ignore = "requires released v1 and v2 PE fixtures, see docs/operations.md"]
fn release_host_identity_uses_both_version_resources_and_markers() -> Result<()> {
    use std::{env, fs, path::PathBuf};
    let variable = |name| -> Result<PathBuf> {
        let file = PathBuf::from(env::var(name)?);
        assert!(file.is_absolute(), "release QA paths must be absolute");
        Ok(file)
    };
    let v1 = variable("TT_SCHEDULER_QA_V1")?;
    let v2 = variable("TT_SCHEDULER_QA_V2")?;
    let private = variable("TT_SCHEDULER_QA_DIR")?;
    let tree = tempfile::Builder::new()
        .prefix("identity-")
        .tempdir_in(private)?;
    let root = tree.path();
    let host = root.join("TentTimer.exe");
    let marker = root.join("TentTimer.portable");
    // Only copy and inspect bytes. No process is started and no real profile,
    // startup item, registry key or scheduled task is consulted.
    fs::copy(&v2, &host)?;
    assert_eq!(version_description(&host).as_deref(), Some("TentTimer"));
    assert!(!is_legacy_host(&host));
    assert!(!is_portable_host(&host));
    for value in [
        "TentTimer portable v2",
        "TentTimer portable v2\n",
        "TentTimer portable v2\r\n",
    ] {
        fs::write(&marker, value)?;
        assert!(is_portable_host(&host));
    }
    for value in [
        "",
        "TentTimer portable v1",
        "TentTimer portable v2 ",
        "TentTimer portable v2\nother",
    ] {
        fs::write(&marker, value)?;
        assert!(!is_portable_host(&host));
    }
    fs::write(&marker, "TentTimer portable v2")?;
    let wrong_name = root.join("Other.exe");
    fs::copy(&v2, &wrong_name)?;
    assert!(!is_portable_host(&wrong_name));
    fs::copy(&v1, &host)?;
    assert_eq!(version_description(&host).as_deref(), Some("TentTimer"));
    assert!(!is_portable_host(&host));
    assert!(!is_legacy_host(&host));

    for packaged in [false, true] {
        let outer = root.join(if packaged { "launcher" } else { "old" });
        let base = if packaged {
            outer.join("Resources")
        } else {
            outer.clone()
        };
        let current = base.join("current");
        fs::create_dir_all(&current)?;
        let binary = current.join("TentTimer.exe");
        fs::copy(&v1, &binary)?;
        fs::write(base.join(".portable"), [])?;
        assert!(!is_legacy_host(&binary));
        fs::write(base.join("Update.exe"), b"fixture")?;
        if packaged {
            assert!(!is_legacy_host(&binary));
            fs::write(outer.join("TentTimer.exe"), b"fixture")?;
        }
        assert!(is_legacy_host(&binary));
        assert!(!is_portable_host(&binary));
        fs::copy(&v2, &binary)?;
        assert!(!is_legacy_host(&binary));
    }
    Ok(())
}
