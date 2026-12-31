use super::*;
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, sync::Barrier};
use tt_store::read_json;

#[test]
fn isolated_constructor_forces_simulation_and_uses_an_in_memory_task_store() {
    let f = Fixture::new();
    let app = Scheduler::isolated(f.root.path(), EXE);
    let future = app.now() + TimeDelta::days(1);
    let mut item = plan(PowerAction::Restart, future, false);
    item.time = NaiveTime::from_hms_opt(1, 30, 0).unwrap();
    app.save(&item).unwrap();
    assert!(app.settings().unwrap().dry_run);
    assert_eq!(app.inspect(&item).unwrap().state, RegistrationState::Ready);
    assert!(f.fake.inner.entries.lock().unwrap().is_empty());
    app.sleep_now().unwrap();
    app.delete(item.id).unwrap();
    assert!(app.all().unwrap().is_empty());
}

#[test]
fn migration_preflights_real_occurrence_files_only() -> Result<()> {
    let f = Fixture::new();
    let plan = f.add(PowerAction::Restart, due(), false);
    let dir = f.root.path();
    let path = dir
        .join("schedules.json.runs")
        .join(format!("{}.json", plan.id.simple()));
    let plans = f.app.all()?;
    validate_checkpoints(dir, &plans)?;
    std::fs::remove_file(&path)?;
    validate_checkpoints(dir, &plans)?;
    write_json(&path, &serde_json::json!({}))?;
    assert!(validate_checkpoints(dir, &plans).is_err());
    validate_checkpoints(dir, &[])?;
    assert!(path.exists());
    Ok(())
}

#[test]
fn losing_an_initialized_schedule_index_does_not_restart_from_zero() -> Result<()> {
    let f = Fixture::new();
    let existing = f.add(PowerAction::Wake, due(), false);
    let writes = f.fake.writes.load(Ordering::SeqCst);
    write_json(&f.root.path().join("profile.json"), &serde_json::json!({}))?;
    let path = f.app.plans_path();
    std::fs::remove_file(&path)?;
    assert!(f.app.all().is_err());
    assert!(f.app.save(&plan(PowerAction::Sleep, due(), true)).is_err());
    assert!(f.app.arm_all().is_err());
    assert!(!path.exists());
    assert_eq!(f.fake.writes.load(Ordering::SeqCst), writes);
    assert!(f.fake.task(&existing).enabled);
    Ok(())
}

#[test]
fn validation_and_saved_weekly_overview() {
    let f = Fixture::new();
    let invalid = Schedule {
        recurrence: Recurrence::default(),
        ..Default::default()
    };
    assert_eq!(f.app.validate(&invalid), ["GiveName", "PickDay"]);
    assert!(f.app.save(&invalid).is_err());
    assert!(f.app.save(&plan(PowerAction::Wake, start(), true)).is_err());
    assert!(f.app.all().unwrap().is_empty());
    assert_eq!(f.fake.writes.load(Ordering::SeqCst), 0);
    let late = f.add(PowerAction::Wake, due() + TimeDelta::hours(3), false);
    let first = f.add(PowerAction::Sleep, due(), false);
    let paused = f.add(PowerAction::Shutdown, due() + TimeDelta::minutes(15), true);
    f.app.set_enabled(paused.id, false).unwrap();
    let entries = f.app.overview().unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|x| x.schedule.as_ref().unwrap().id)
            .collect::<Vec<_>>(),
        [first.id, late.id, paused.id]
    );
    assert_eq!(entries[2].kind, EntryKind::Paused);
    assert!(f.app.has_pending_wake().unwrap());
    f.app.set_enabled(late.id, false).unwrap();
    assert!(!f.app.has_pending_wake().unwrap());
    f.app.set_enabled(late.id, true).unwrap();
    assert!(f.app.has_pending_wake().unwrap());
    f.app.delete(first.id).unwrap();
    assert!(f.app.find(first.id).unwrap().is_none());
    assert_eq!(
        f.app.inspect(&first).unwrap().state,
        RegistrationState::Missing
    );
}

#[test]
fn failed_registration_or_file_swap_does_not_publish_failed_edits() {
    let f = Fixture::new();
    let item = plan(PowerAction::Shutdown, due(), false);
    f.fake.fail_write.store(1, Ordering::SeqCst);
    assert!(f.app.save(&item).is_err());
    assert!(f.app.all().unwrap().is_empty());
    f.app.save(&item).unwrap();
    let initial = f.fake.task(&item);
    // No FILE_SHARE_DELETE, so publication will fail after the bounded retries.
    let _reader = OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(f.app.plans_path())
        .unwrap();
    let replacement = Schedule {
        action: PowerAction::Restart,
        ..item.clone()
    };
    assert!(f.app.save(&replacement).is_err());
    assert_eq!(f.fake.task(&item), initial);
    assert!(f.app.set_enabled(item.id, false).is_err());
    assert_eq!(f.fake.task(&item), initial);
    assert!(f.app.delete(item.id).is_err());
    assert_eq!(f.fake.task(&item), initial);
    let new = plan(PowerAction::Sleep, due(), false);
    assert!(f.app.save(&new).is_err());
    assert_eq!(
        f.app.inspect(&new).unwrap().state,
        RegistrationState::Missing
    );
    assert_eq!(f.app.all().unwrap(), [item]);
}

#[test]
fn lost_update_and_delete_acknowledgements_restore_the_last_published_schedule() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let initial = f.fake.task(&item);
    for operation in 0..3 {
        f.fake
            .fail_after_write
            .store(f.fake.writes.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
        let result = match operation {
            0 => f.app.save(&Schedule {
                action: PowerAction::Restart,
                ..item.clone()
            }),
            1 => f.app.set_enabled(item.id, false),
            _ => f.app.delete(item.id),
        };
        assert!(result.is_err());
        assert_eq!(f.fake.task(&item), initial);
        assert_eq!(f.app.find(item.id).unwrap().as_ref(), Some(&item));
    }
}

#[test]
fn concurrent_task_replacement_survives_both_prewrite_and_postwrite_failures() {
    for after_commit in [false, true] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Sleep, due(), false);
        let fake = f.fake.clone();
        let original = item.clone();
        let replace: Box<dyn FnOnce() + Send> = Box::new(move || {
            fake.mutate_task(&original, |task| {
                task.xml = task.xml.replace(EXE, "unrelated.exe");
            });
        });
        let before = f.fake.writes.load(Ordering::SeqCst);
        if after_commit {
            f.fake.fail_after_write.store(before + 1, Ordering::SeqCst);
            *f.fake.on_write.lock().unwrap() = Some(replace);
        } else {
            *f.fake.on_read.lock().unwrap() = Some(replace);
        }
        let replacement = Schedule {
            action: PowerAction::Restart,
            ..item.clone()
        };
        assert!(f.app.save(&replacement).is_err());
        assert!(f.fake.task(&item).xml.contains("unrelated.exe"));
        assert_eq!(
            f.fake.writes.load(Ordering::SeqCst),
            before + usize::from(after_commit)
        );
        assert_eq!(f.app.all().unwrap(), [item]);
    }
}

#[test]
fn simultaneous_edits_and_runs_keep_each_other_and_all_history() {
    let f = Fixture::new();
    let plans = (0..8)
        .map(|_| f.add(PowerAction::Restart, due(), true))
        .collect::<Vec<_>>();
    let barrier = Arc::new(Barrier::new(plans.len()));
    f.clock.set(due());
    let workers = plans
        .iter()
        .map(|plan| {
            let app = f.restart();
            let trigger = f.trigger(plan);
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let extra = super::plan(PowerAction::Sleep, due() + TimeDelta::hours(1), false);
                barrier.wait();
                app.save(&extra).unwrap();
                assert!(app.run(trigger, &()).unwrap());
                app.set_enabled(extra.id, false).unwrap();
                app.overview().unwrap();
            })
        })
        .collect::<Vec<_>>();
    for thread in workers {
        thread.join().unwrap();
    }
    let all = f.app.all().unwrap();
    assert_eq!(all.len(), 16);
    assert!(all.iter().all(|s| !s.enabled));
    let history = f.app.history().unwrap();
    assert_eq!(history.len(), 8);
    for item in plans {
        assert_eq!(
            history.iter().filter(|r| r.schedule_id == item.id).count(),
            1
        );
    }
}

#[test]
fn history_is_bounded_and_deleted_records_are_never_restored_by_late_callbacks() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let records = (0..HISTORY_LIMIT)
        .map(|i| RunRecord::new(&item, due(), start() + TimeDelta::seconds(i as i64)))
        .collect::<Vec<_>>();
    write_json(&f.app.history_path(), &records).unwrap();
    let extra = RunRecord::new(&item, due(), due());
    f.app.record(&extra, false).unwrap();
    let rows = f.app.history().unwrap();
    assert_eq!(rows.len(), HISTORY_LIMIT);
    assert_eq!(rows[0], records[1]);
    f.app.clear_history().unwrap();
    f.app.record(&extra, true).unwrap();
    assert!(f.app.history().unwrap().is_empty());
    assert_eq!(f.app.all().unwrap(), [item]);
}

#[test]
fn removing_last_past_entry_discards_only_finished_one_shot() {
    let f = Fixture::new();
    let once = f.add(PowerAction::Shutdown, due(), true);
    let recurring = f.add(PowerAction::Restart, due(), false);
    f.clock.set(due());
    f.run(&once, &()).unwrap();
    f.run(&recurring, &()).unwrap();
    let past = f
        .app
        .overview()
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == EntryKind::Past)
        .collect::<Vec<_>>();
    assert_eq!(past.len(), 2);
    for row in &past {
        f.app.remove_past(row).unwrap();
    }
    assert_eq!(f.app.all().unwrap(), [recurring]);
    assert!(f.app.history().unwrap().is_empty());
}

#[test]
fn stale_cleanup_does_not_remove_a_newly_rescheduled_one_shot() {
    let f = Fixture::new();
    let once = f.add(PowerAction::Wake, due(), true);
    f.clock.set(due() + TimeDelta::seconds(1));
    let past = f.app.overview().unwrap().pop().unwrap();
    assert_eq!(past.kind, EntryKind::Past);
    assert_eq!(past.when, Some(due()));
    let item = Schedule {
        time: NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
        ..once
    };
    f.app.save(&item).unwrap();
    f.app.remove_past(&past).unwrap();
    assert_eq!(f.app.all().unwrap(), [item]);
}

#[test]
fn registration_crossing_the_due_minute_remembers_the_exact_time() {
    let f = Fixture::new();
    let clock = f.clock.clone();
    *f.fake.on_write.lock().unwrap() =
        Some(Box::new(move || clock.set(due() + TimeDelta::seconds(5))));
    let item = f.add(PowerAction::Wake, due(), false);
    assert_eq!(f.app.state(&item).unwrap().unwrap().expected, Some(due()));
    f.clock.set(due() + TimeDelta::minutes(6));
    assert_eq!(f.app.reconcile("startup").unwrap().missed, 1);
    assert_eq!(f.last().scheduled_for, Some(due()));
}

#[test]
fn activation_floor_blocks_power_retries_and_old_history_without_losing_future_calendar() {
    let f = Fixture::new();
    let once = f.add(PowerAction::Shutdown, due(), true);
    let weekly = f.add(PowerAction::Restart, due(), false);
    let future = f.add(PowerAction::Sleep, due() + TimeDelta::minutes(2), true);
    let old_once = f.trigger(&once);
    let old_weekly = f.trigger(&weekly);
    let floor = due() + TimeDelta::minutes(2);
    f.activation(floor);
    f.clock.set(due());
    f.app.run(old_once, &()).unwrap();
    f.app.run(old_weekly.clone(), &()).unwrap();
    f.app.arm_all().unwrap();
    assert!(!f.app.find(once.id).unwrap().unwrap().enabled);
    assert_eq!(f.fake.task(&weekly).next, Some(due() + TimeDelta::days(1)));
    assert!(f.app.history().unwrap().is_empty());
    assert!(f.fake.calls().is_empty());
    f.clock.set(floor);
    f.run(&future, &()).unwrap();
    assert_eq!(f.fake.calls(), ["sleep"]);
    f.clock.set(due() + TimeDelta::days(1));
    f.app.run(old_weekly, &()).unwrap();
    assert_eq!(f.fake.calls(), ["sleep", "restart"]);
    assert_eq!(f.app.history().unwrap().len(), 2);
}

#[test]
fn stale_delayed_command_cannot_consume_a_paused_then_resumed_plan() {
    let f = Fixture::new();
    let weekly = f.add(PowerAction::Shutdown, due(), false);
    let trigger = f.trigger(&weekly);
    f.clock.set(due() + TimeDelta::seconds(10));
    f.app.set_enabled(weekly.id, false).unwrap();
    f.app.set_enabled(weekly.id, true).unwrap();
    f.app.run(trigger, &()).unwrap();
    assert!(f.fake.calls().is_empty());
    assert_eq!(f.fake.task(&weekly).next, Some(due() + TimeDelta::days(1)));
}

#[test]
fn eastward_time_zone_change_preserves_local_date_and_rejects_old_anchor() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let stale = f.trigger(&item);
    f.clock.zone(3600);
    let report = f.app.reconcile("clock").unwrap();
    assert_eq!(report.missed, 1);
    assert_eq!(f.last().scheduled_for, Some(due() - TimeDelta::hours(1)));
    f.clock.set(due());
    f.app.run(stale, &()).unwrap();
    assert!(f.fake.calls().is_empty());
    assert_eq!(f.fake.task(&item).next, Some(due() + TimeDelta::hours(23)));
}

#[test]
fn long_absence_bounds_history_and_never_replays_overdue_power() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Restart, due(), false);
    f.clock
        .set(due() + TimeDelta::days(365) + TimeDelta::minutes(10));
    let report = f.app.reconcile("resume").unwrap();
    assert_eq!(report.missed, 31);
    assert_eq!(report.repaired, 1);
    assert!(f.fake.calls().is_empty());
    assert_eq!(f.app.reconcile("edit").unwrap().missed, 0);
    let rows = f.app.history().unwrap();
    assert_eq!(rows.len(), 31);
    assert!(
        rows.iter()
            .all(|r| r.outcome == RunOutcome::SkippedLate && r.schedule_id == item.id)
    );
    let list = f.app.overview().unwrap();
    assert_eq!(list[1].when, rows.last().unwrap().scheduled_for);
}

#[test]
fn original_weekly_command_handles_gaps_and_deduplicates_next_day() {
    let f = Fixture::new();
    let mut item = plan(PowerAction::Shutdown, due(), false);
    item.recurrence = Recurrence::weekdays();
    f.app.save(&item).unwrap();
    let cmd = f.trigger(&item);
    f.clock.set(due() + TimeDelta::days(6)); // Tue -> Mon
    f.app.run(cmd.clone(), &()).unwrap();
    f.app.run(cmd, &()).unwrap();
    assert_eq!(f.fake.calls(), ["shutdown"]);
    let records = f.app.history().unwrap();
    assert_eq!(records.len(), 5);
    assert!(
        records[..4]
            .iter()
            .all(|r| r.outcome == RunOutcome::SkippedLate)
    );
    assert_eq!(records[4].outcome, RunOutcome::Done);
}

#[test]
fn running_disabled_and_unknown_tasks_are_never_recreated() {
    for status in [1, 2, 4, 0, 91] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Wake, due(), false);
        f.fake.mutate_task(&item, |t| {
            t.state = status;
            t.enabled = status != 1;
        });
        let report = f.app.reconcile("startup").unwrap();
        assert_eq!(report.repaired, 0);
        assert_eq!(f.fake.writes.load(Ordering::SeqCst), 1);
        assert_eq!(report.failed, if matches!(status, 2 | 4) { 0 } else { 1 });
        if status == 1 {
            f.app.arm_all().unwrap();
        }
    }
}

#[test]
fn a_changed_plan_seen_during_inspection_is_not_resurrected() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let app = f.app.clone();
    *f.fake.on_read.lock().unwrap() = Some(Box::new(move || app.delete(item.id).unwrap()));
    let report = f.app.reconcile("startup").unwrap();
    assert_eq!(report.repaired, 0);
    assert!(f.app.all().unwrap().is_empty());
    assert!(f.fake.inner.entries.lock().unwrap().is_empty());
}

#[test]
fn repair_needs_verified_readback_and_an_existing_missed_one_off_is_recorded_once() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Wake, due(), true);
    f.fake.inner.entries.lock().unwrap().clear();
    f.fake.corrupt.store(true, Ordering::SeqCst);
    let report = f.app.reconcile("startup").unwrap();
    assert_eq!((report.failed, report.repaired), (1, 0));
    f.clock.set(due() + TimeDelta::minutes(6));
    let report = f.app.reconcile("resume").unwrap();
    assert_eq!((report.missed, report.missed_wakes), (1, 1));
    assert_eq!(f.last().detail.as_deref(), Some("MissedTrigger"));
    assert!(!f.app.find(item.id).unwrap().unwrap().enabled);
    assert_eq!(f.app.reconcile("resume").unwrap().missed, 0);
    assert!(f.fake.calls().is_empty());
}

#[test]
fn malformed_checkpoint_is_visible_but_never_treated_as_a_new_permission() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    let file = f
        .root
        .path()
        .join("schedules.json.runs")
        .join(format!("{}.json", item.id.simple()));
    let state: serde_json::Value = read_json(&file).unwrap().unwrap();
    assert!(state["Plan"].as_str().is_some_and(|s| s.len() == 64));
    std::fs::write(&file, "{").unwrap();
    assert_eq!(f.app.overview().unwrap().len(), 1);
    f.clock.set(due());
    assert!(f.run(&item, &()).is_err());
    assert!(f.fake.calls().is_empty());
    f.app.delete(item.id).unwrap();
    assert!(!file.exists());
}

#[test]
fn activation_floor_agrees_across_previews_overview_and_native_targets() {
    let f = Fixture::new();
    let once = f.add(PowerAction::Shutdown, due(), true);
    let weekly = f.add(PowerAction::Restart, due(), false);
    let boundary = f.add(PowerAction::Wake, due() + TimeDelta::minutes(1), true);
    f.activation(due() + TimeDelta::minutes(1));
    assert_eq!(f.app.next_run(&once), None);
    assert_eq!(f.app.next_run(&weekly), Some(due() + TimeDelta::days(1)));
    assert_eq!(
        f.app.next_run(&boundary),
        Some(due() + TimeDelta::minutes(1))
    );
    f.app.arm_all().unwrap();
    let overview = f.app.overview().unwrap();
    for item in [weekly, boundary] {
        let next = overview
            .iter()
            .find(|e| e.schedule.as_ref() == Some(&item))
            .unwrap();
        assert_eq!(next.kind, EntryKind::Upcoming);
        assert_eq!(next.when, f.fake.task(&item).next);
    }
    assert!(
        overview
            .iter()
            .all(|e| e.kind != EntryKind::Upcoming || e.schedule.as_ref().unwrap().id != once.id)
    );
}
