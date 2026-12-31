use super::*;
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Answers {
    ask: Option<Box<dyn Fn(PowerReminder) -> Result<PostponeDecision>>>,
    before: Option<Box<dyn Fn()>>,
    reminder: RefCell<Vec<PowerReminder>>,
    decisions: RefCell<VecDeque<PostponeDecision>>,
    audit: Cell<usize>,
    accepted: Arc<Mutex<Vec<bool>>>,
    broken: bool,
    confirm: bool,
    wake: RefCell<Vec<(WakeCheck, RunOutcome, bool)>>,
}

impl Effects for Answers {
    fn ask(&self, _: &Schedule, _: Instant, reminder: PowerReminder) -> Result<PostponeDecision> {
        self.reminder.borrow_mut().push(reminder);
        if let Some(f) = &self.ask {
            return f(reminder);
        }
        Ok(self
            .decisions
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| reminder.on_timeout(false)))
    }
    fn before_power(&self, _: &Schedule, _: &RunRecord) -> Result<Option<PowerCompletion>> {
        self.audit.set(self.audit.get() + 1);
        if let Some(f) = &self.before {
            f();
        }
        if self.broken {
            bail!("audit is optional");
        }
        let accepted = self.accepted.clone();
        Ok(Some(Box::new(move |result| {
            accepted.lock().unwrap().push(result)
        })))
    }
    fn wait_for_wake_evidence(&self, _: &Schedule, _: &RunRecord) -> Result<bool> {
        Ok(self.confirm)
    }
    fn after_wake(&self, s: &Schedule, record: &RunRecord, check: WakeCheck) -> Result<()> {
        self.wake
            .borrow_mut()
            .push((check, record.outcome, s.enabled));
        if self.broken {
            bail!("unavailable preset");
        }
        Ok(())
    }
}

fn user(choice: PostponeChoice) -> PostponeDecision {
    PostponeDecision::user(choice, None)
}

#[test]
fn malformed_forged_early_and_edited_commands_have_no_effect() {
    let f = Fixture::new();
    f.settings(|s| s.reminder_seconds = 60);
    let once = f.add(PowerAction::Wake, due(), true);
    let trigger = f.trigger(&once);
    let replacement = Schedule {
        action: PowerAction::Restart,
        ..once
    };
    f.app.save(&replacement).unwrap();
    f.clock.set(due() - TimeDelta::seconds(3));
    let answers = Answers::default();
    f.run(&replacement, &answers).unwrap();
    f.clock.set(due());
    f.app.run(trigger, &answers).unwrap();
    f.app
        .run(
            ScheduleTrigger::new(&replacement, due() + TimeDelta::seconds(1), false),
            &answers,
        )
        .unwrap();
    assert!(answers.reminder.borrow().is_empty() && f.fake.calls().is_empty());
    assert!(f.app.history().unwrap().is_empty());
    f.clock.set(due() - TimeDelta::seconds(2));
    f.run(&replacement, &answers).unwrap();
    assert_eq!(f.fake.calls(), ["restart"]);
    assert!(!f.app.find(replacement.id).unwrap().unwrap().enabled);
}

#[test]
fn an_expired_one_shot_with_no_next_run_still_dispatches_once() {
    for state in [2, 3, 4] {
        for action in [
            PowerAction::Wake,
            PowerAction::Sleep,
            PowerAction::Shutdown,
            PowerAction::Restart,
        ] {
            let f = Fixture::new();
            let item = f.add(action, due(), true);
            let trigger = f.trigger(&item);
            f.clock.set(due());
            f.fake.set_event(Some(event(item.id, due())));
            f.fake.mutate_task(&item, |registered| {
                registered.next = None;
                registered.last_result = None;
                registered.state = state;
            });
            f.app.run(trigger.clone(), &()).unwrap();
            f.app.run(trigger, &()).unwrap();
            assert!(!f.app.find(item.id).unwrap().unwrap().enabled);
            assert_eq!(f.last().outcome, RunOutcome::Done, "{state} {action:?}");
            assert_eq!(f.fake.calls().len(), 1);
        }
    }
}

#[test]
fn a_copied_command_cannot_bypass_a_removed_paused_or_reassigned_task() {
    for scenario in [
        "missing",
        "disabled",
        "unknown",
        "moved",
        "moved-running",
        "late-catch-up-queued",
        "altered-calendar-running",
        "changed-user",
        "changed-action",
    ] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Shutdown, due(), true);
        f.settings(|s| s.reminder_seconds = 60);
        let command = f.trigger(&item);
        f.clock.set(due());
        if scenario == "missing" {
            f.fake.inner.entries.lock().unwrap().clear();
        } else {
            f.fake.mutate_task(&item, |task| match scenario {
                "disabled" => task.enabled = false,
                "unknown" => task.state = 0,
                "moved" | "moved-running" => {
                    task.xml = task.xml.replace(EXE, "other.exe");
                    if scenario == "moved-running" {
                        task.state = 4;
                    }
                }
                "late-catch-up-queued" => {
                    task.xml = task
                        .xml
                        .replace("<StartWhenAvailable>false", "<StartWhenAvailable>true");
                    task.state = 2;
                }
                "altered-calendar-running" => {
                    task.xml = task.xml.replace("T07:00:00", "T07:30:00");
                    task.state = 4;
                }
                "changed-user" => task.xml = task.xml.replace(ACCOUNT, "Other"),
                "changed-action" => task.xml = task.xml.replace(&command.plan, &"0".repeat(64)),
                _ => unreachable!(),
            });
        }
        let answers = Answers::default();
        f.app.run(command, &answers).unwrap();
        assert!(answers.reminder.borrow().is_empty(), "{scenario}");
        assert!(f.fake.calls().is_empty(), "{scenario}");
        assert!(f.app.history().unwrap().is_empty(), "{scenario}");
    }
}

#[test]
fn external_disable_at_the_prompt_audit_or_1271_boundary_cancels_the_pending_effect() {
    for after_prompt in [false, true] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Restart, due(), true);
        f.settings(|s| s.reminder_seconds = 30);
        f.clock.set(due());
        let fake = f.fake.clone();
        let copy = item.clone();
        let pause = move || fake.mutate_task(&copy, |task| task.enabled = false);
        let mut answers = Answers::default();
        if after_prompt {
            answers.before = Some(Box::new(pause));
        } else {
            answers.ask = Some(Box::new(move |_| {
                pause();
                Ok(user(PostponeChoice::Proceed))
            }));
        }
        f.run(&item, &answers).unwrap();
        assert!(f.fake.calls().is_empty());
        if after_prompt {
            assert_eq!(f.last().outcome, RunOutcome::CancelledForToday);
            assert_eq!(*answers.accepted.lock().unwrap(), [false]);
        } else {
            assert!(f.app.history().unwrap().is_empty());
        }
    }
    let (f, _, stop) = paired(PowerAction::Shutdown, true, true, true);
    let fake = f.fake.clone();
    let copy = stop.clone();
    *f.fake.on_power.lock().unwrap() = Some(Box::new(move || {
        fake.mutate_task(&copy, |task| task.enabled = false);
    }));
    assert!(f.run(&stop, &()).is_err());
    assert_eq!(f.fake.calls(), ["display", "shutdown"]);
}

#[test]
fn concurrent_and_nested_callbacks_present_a_single_reminder() {
    for once in [true, false] {
        let f = Fixture::new();
        f.settings(|s| s.reminder_seconds = 60);
        let item = f.add(PowerAction::Shutdown, due(), once);
        let app = f.restart();
        let trigger = f.trigger(&item);
        let answers = Answers {
            ask: Some(Box::new(move |_| {
                let trap = Answers {
                    ask: Some(Box::new(|_| panic!("duplicate prompt"))),
                    ..Default::default()
                };
                assert!(app.run(trigger.clone(), &trap).unwrap());
                let thread_app = app.clone();
                let copy = trigger.clone();
                assert!(
                    std::thread::spawn(move || thread_app.run(copy, &()).unwrap())
                        .join()
                        .unwrap()
                );
                Ok(user(PostponeChoice::Proceed))
            })),
            ..Default::default()
        };
        f.clock.set(due());
        f.run(&item, &answers).unwrap();
        assert_eq!(answers.reminder.borrow().len(), 1);
        assert_eq!(answers.audit.get(), 1);
        assert_eq!(*answers.accepted.lock().unwrap(), [true]);
        assert_eq!(f.fake.calls(), ["shutdown"]);
        assert_eq!(f.app.history().unwrap().len(), 1);
    }
}

#[test]
fn deleting_or_rescheduling_during_countdown_never_allows_a_late_answer_to_restore_it() {
    for delete in [true, false] {
        for choice in [
            PostponeChoice::Proceed,
            PostponeChoice::Postpone,
            PostponeChoice::CancelledForToday,
        ] {
            let f = Fixture::new();
            f.settings(|s| s.reminder_seconds = 60);
            let item = f.add(PowerAction::Restart, due(), true);
            let app = f.restart();
            let edited = Schedule {
                time: NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
                ..item.clone()
            };
            let answers = Answers {
                ask: Some(Box::new(move |_| {
                    if delete {
                        app.delete(edited.id)?;
                    } else {
                        app.save(&edited)?;
                    }
                    Ok(user(choice))
                })),
                ..Default::default()
            };
            f.clock.set(due());
            f.run(&item, &answers).unwrap();
            assert_eq!(f.app.all().unwrap().len(), usize::from(!delete));
            assert!(f.fake.calls().is_empty());
            assert!(f.app.history().unwrap().is_empty());
        }
    }
}

#[test]
fn activity_prompts_have_one_cap_and_distinct_duration_deadline() {
    for (action, active, seconds, duration) in [
        (PowerAction::Shutdown, true, 0, 120),
        (PowerAction::Shutdown, false, 0, 0),
        (PowerAction::Sleep, true, 10, 120),
        (PowerAction::Sleep, false, 10, 0),
        (PowerAction::Restart, false, 7200, 600),
        (PowerAction::Wake, true, 600, 0),
    ] {
        let reminder = PowerReminder::for_action(action, active, seconds);
        assert_eq!(
            reminder.map(|r| r.duration.as_secs()).unwrap_or(0),
            duration
        );
        if let Some(reminder) = reminder {
            assert_eq!(
                reminder.on_timeout(false).choice,
                if active {
                    PostponeChoice::Postpone
                } else {
                    PostponeChoice::Proceed
                }
            );
            assert_eq!(
                reminder.on_timeout(true).source,
                DecisionSource::DurationTimeout
            );
        }
    }
}

#[test]
fn countdown_budget_is_not_lateness_but_sleeping_through_it_expires_the_slot() {
    for (seconds, result) in [
        (600, RunOutcome::Done),
        (605, RunOutcome::Done),
        (606, RunOutcome::SkippedLate),
    ] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Shutdown, due(), true);
        f.settings(|s| s.reminder_seconds = 600);
        let clock = f.clock.clone();
        let answers = Answers {
            ask: Some(Box::new(move |r| {
                clock.add(TimeDelta::seconds(seconds));
                Ok(r.on_timeout(false))
            })),
            ..Default::default()
        };
        f.clock.set(due());
        f.run(&item, &answers).unwrap();
        assert_eq!(f.last().outcome, result);
        assert_eq!(answers.audit.get(), usize::from(result == RunOutcome::Done));
    }
}

#[test]
fn all_late_stamped_actions_are_skipped_before_any_effect() {
    for action in [
        PowerAction::Shutdown,
        PowerAction::Restart,
        PowerAction::Wake,
        PowerAction::Sleep,
    ] {
        let f = Fixture::new();
        f.settings(|s| s.reminder_seconds = 60);
        let item = f.add(action, due(), true);
        f.clock.set(due() + TimeDelta::seconds(301));
        let answers = Answers::default();
        f.run(&item, &answers).unwrap();
        assert_eq!(f.last().outcome, RunOutcome::SkippedLate);
        assert_eq!(answers.audit.get(), 0);
        assert!(answers.reminder.borrow().is_empty() && f.fake.calls().is_empty());
    }
}

#[test]
fn automatic_retries_share_three_attempts_across_restarts_and_history_cleanup() {
    for once in [true, false] {
        for action in [PowerAction::Shutdown, PowerAction::Restart] {
            let f = Fixture::new();
            f.settings(|s| s.reminder_seconds = 60);
            let item = f.add(action, due(), once);
            let old = f.trigger(&item);
            f.fake.set_idle(Some(0));
            let answers = Answers::default();
            for i in 0..4 {
                let at = due() + TimeDelta::minutes(10 * i);
                f.clock.set(at);
                let app = f.restart();
                let trigger = f.trigger(&item);
                assert!(app.run(trigger, &answers).unwrap());
                if i < 3 {
                    assert_eq!(f.last().outcome, RunOutcome::Postponed);
                    assert_eq!(
                        f.app.state(&item).unwrap().unwrap().automatic_postponements,
                        i as u32 + 1
                    );
                    assert!(app.run(old.clone(), &answers).unwrap());
                    f.app.clear_history().unwrap();
                    assert_eq!(
                        f.app.overview().unwrap()[0].when,
                        Some(at + TimeDelta::minutes(10))
                    );
                    f.app.arm_all().unwrap();
                }
            }
            assert!(answers.reminder.borrow()[3].at_automatic_limit);
            assert_eq!(f.last().outcome, RunOutcome::CancelledForToday);
            assert_eq!(f.last().detail.as_deref(), Some(AUTOMATIC_LIMIT_DETAIL));
            assert_eq!(f.app.find(item.id).unwrap().unwrap().enabled, !once);
            assert!(f.fake.calls().is_empty());
        }
    }
}

#[test]
fn prompt_failures_never_approve_power_and_still_reach_the_automatic_limit() {
    for action in [PowerAction::Shutdown, PowerAction::Restart] {
        let f = Fixture::new();
        let item = f.add(action, due(), false);
        f.fake.set_desktop(DesktopState::Locked);
        f.settings(|s| s.reminder_seconds = 60);
        let answers = Answers {
            ask: Some(Box::new(|_| bail!("test renderer unavailable"))),
            ..Default::default()
        };
        for attempt in 0..=3 {
            f.clock.set(due() + TimeDelta::minutes(attempt * 10));
            f.run(&item, &answers).unwrap();
            let expected = if attempt == 3 {
                RunOutcome::CancelledForToday
            } else {
                RunOutcome::Postponed
            };
            assert_eq!(f.last().outcome, expected);
        }
        assert_eq!(answers.reminder.borrow().len(), 4);
        assert!(f.fake.calls().is_empty());
        assert_eq!(f.last().detail.as_deref(), Some(AUTOMATIC_LIMIT_DETAIL));
        assert_eq!(
            f.app.overview().unwrap()[0].when,
            Some(due() + TimeDelta::days(1))
        );
        let text = std::fs::read_to_string(f.root.path().join("tenttimer.log")).unwrap();
        assert_eq!(
            text.matches("choice=Postpone source=PromptFailure").count(),
            4
        );
    }
}

#[test]
fn failed_postponement_keeps_the_calendar_and_records_safe_context() {
    for action in [PowerAction::Shutdown, PowerAction::Restart] {
        let f = Fixture::new();
        let plan = Schedule {
            name: "Private title".into(),
            ..plan(action, due(), false)
        };
        f.app.save(&plan).unwrap();
        let original = f.fake.task(&plan);
        f.clock.set(due());
        f.fake.set_desktop(DesktopState::Unavailable);
        f.fake.fail_write.store(2, Ordering::SeqCst);
        assert!(f.run(&plan, &Answers::default()).is_err());
        let text = std::fs::read_to_string(f.root.path().join("tenttimer.log")).unwrap();
        let context = text
            .lines()
            .find(|s| s.contains("Postpone failed"))
            .unwrap();
        assert!(context.contains(&plan.id.simple().to_string()));
        assert!(context.contains("source=SessionUnavailable automatic=1"));
        assert!(!context.contains(&plan.name));
        assert_eq!(f.fake.task(&plan), original);
        assert!(f.fake.calls().is_empty());
    }
}

#[test]
fn explicit_postpone_resets_budget_and_consent_edits_do_not_clear_pending_retry() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Shutdown, due(), false);
    f.fake.set_idle(Some(0));
    f.clock.set(due());
    let answers = Answers::default();
    f.run(&item, &answers).unwrap();
    let mut approved = item.clone();
    approved.locked_retry_for = Some(PowerAction::Shutdown);
    f.app.save(&approved).unwrap();
    assert_eq!(
        f.fake.task(&approved).next,
        Some(due() + TimeDelta::minutes(10))
    );
    f.clock.add(TimeDelta::minutes(10));
    answers
        .decisions
        .borrow_mut()
        .push_back(user(PostponeChoice::Postpone));
    f.run(&approved, &answers).unwrap();
    let state = f.app.state(&approved).unwrap().unwrap();
    assert_eq!(state.automatic_postponements, 0);
    assert_eq!(state.postponed_to, Some(due() + TimeDelta::minutes(20)));
    f.clock.add(TimeDelta::minutes(10));
    f.fake.set_desktop(DesktopState::Locked);
    f.run(&approved, &answers).unwrap();
    assert_eq!(f.fake.calls(), ["shutdown"]);
}

#[test]
fn pause_resume_and_clear_keep_a_deferred_one_off_and_preview_calendar_separate() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Sleep, due(), true);
    let earlier = f.add(PowerAction::Shutdown, due() + TimeDelta::minutes(5), false);
    let original = f.trigger(&item);
    f.fake.set_idle(Some(1));
    f.clock.set(due());
    let answers = Answers::default();
    answers
        .decisions
        .borrow_mut()
        .push_back(PostponeDecision::user(
            PostponeChoice::Postpone,
            Some(Duration::from_secs(1800)),
        ));
    f.run(&item, &answers).unwrap();
    assert_eq!(f.last().detail.as_deref(), Some("Postponed 30m"));
    f.app.clear_history().unwrap();
    let rows = f.app.overview().unwrap();
    assert_eq!(rows[0].schedule.as_ref().unwrap().id, earlier.id);
    assert!(rows[1].is_postponed);
    assert!(f.app.next_run(&item).is_none());
    f.app.set_enabled(item.id, false).unwrap();
    f.app.clear_history().unwrap();
    assert_eq!(f.app.overview().unwrap()[1].kind, EntryKind::Paused);
    f.app.set_enabled(item.id, true).unwrap();
    let retry = due() + TimeDelta::minutes(30);
    assert_eq!(f.fake.task(&item).next, Some(retry));
    f.app.run(original, &answers).unwrap();
    f.clock.set(retry);
    f.fake.set_idle(Some(120));
    f.run(&item, &answers).unwrap();
    assert_eq!(f.fake.calls(), ["sleep"]);
}

#[test]
fn unavailable_or_active_session_defers_even_with_zero_warning_while_lock_does_not_sample_input() {
    for (state, idle, decision, prompts) in [
        (DesktopState::Ready, None, RunOutcome::Postponed, 1),
        (DesktopState::Ready, Some(119), RunOutcome::Postponed, 1),
        (DesktopState::Ready, Some(120), RunOutcome::Done, 0),
        (DesktopState::Locked, None, RunOutcome::Done, 0),
        (
            DesktopState::Unavailable,
            Some(999),
            RunOutcome::Postponed,
            0,
        ),
        (DesktopState::LoggedOut, Some(999), RunOutcome::Postponed, 0),
    ] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Restart, due(), false);
        f.fake.set_desktop(state);
        f.fake.set_idle(idle);
        f.clock.set(due());
        let answers = Answers::default();
        f.run(&item, &answers).unwrap();
        assert_eq!(f.last().outcome, decision);
        assert_eq!(answers.reminder.borrow().len(), prompts);
        if state != DesktopState::Ready {
            assert_eq!(f.fake.idle_reads.load(Ordering::SeqCst), 0);
        }
    }
}

#[test]
fn desktop_transitions_are_rechecked_after_countdown_and_before_power() {
    for phase in 0..4 {
        let f = Fixture::new();
        let item = f.add(PowerAction::Restart, due(), false);
        f.settings(|s| s.reminder_seconds = 60);
        f.fake.set_desktop(DesktopState::Locked);
        let a = f.fake.clone();
        let b = a.clone();
        let answers = Answers {
            ask: Some(Box::new(move |r| {
                if phase == 0 {
                    a.set_desktop(DesktopState::Ready);
                }
                if phase == 2 {
                    bail!("unavailable dialog");
                }
                if phase == 3 {
                    return Ok(user(PostponeChoice::Proceed));
                }
                Ok(r.on_timeout(false))
            })),
            before: Some(Box::new(move || {
                b.set_desktop(DesktopState::Ready);
                b.set_idle(Some(0));
            })),
            ..Default::default()
        };
        f.clock.set(due());
        f.run(&item, &answers).unwrap();
        match phase {
            0 | 2 => {
                assert_eq!(f.last().outcome, RunOutcome::Postponed);
                assert_eq!(answers.audit.get(), 0);
            }
            1 => {
                assert_eq!(f.last().detail.as_deref(), Some(ACTIVITY_CHANGED_DETAIL));
                assert_eq!(*answers.accepted.lock().unwrap(), [false]);
            }
            3 => {
                assert_eq!(f.fake.calls(), ["restart"]);
                assert_eq!(*answers.accepted.lock().unwrap(), [true]);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn simulation_added_during_prompt_is_sticky_and_missing_authorization_stops_actions() {
    for missing in [false, true] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Shutdown, due(), true);
        f.settings(|s| s.reminder_seconds = 60);
        f.clock.set(due());
        let root = f.root.path().to_owned();
        let answers = Answers {
            ask: Some(Box::new(move |_| {
                if missing {
                    std::fs::remove_file(root.join("settings.json"))?;
                } else {
                    Settings::edit(&root, |s| s.dry_run = true)?;
                }
                Ok(user(PostponeChoice::Proceed))
            })),
            ..Default::default()
        };
        assert_eq!(f.run(&item, &answers).is_err(), missing);
        assert!(f.fake.calls().is_empty());
        if !missing {
            assert_eq!(f.last().outcome, RunOutcome::DryRun);
        }
    }
}

#[test]
fn reminder_pins_simulation_even_when_disabled_before_a_user_response() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Restart, due(), true);
    f.settings(|s| {
        s.reminder_seconds = 60;
        s.dry_run = true;
    });
    f.clock.set(due());
    let root = f.root.path().to_owned();
    let answers = Answers {
        ask: Some(Box::new(move |reminder| {
            assert!(reminder.dry_run);
            Settings::edit(&root, |s| s.dry_run = false)?;
            Ok(user(PostponeChoice::Proceed))
        })),
        ..Default::default()
    };
    f.run(&item, &answers).unwrap();
    assert!(f.fake.calls().is_empty());
    assert_eq!(f.last().outcome, RunOutcome::DryRun);
}

#[test]
fn cancellation_does_not_audit_while_broken_audit_cannot_cancel_valid_power() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Restart, due(), false);
    f.settings(|s| s.reminder_seconds = 60);
    f.clock.set(due());
    let answers = Answers {
        broken: true,
        ..Default::default()
    };
    answers
        .decisions
        .borrow_mut()
        .push_back(user(PostponeChoice::CancelledForToday));
    f.run(&item, &answers).unwrap();
    assert_eq!(f.last().outcome, RunOutcome::CancelledForToday);
    assert_eq!(answers.audit.get(), 0);
    f.clock.add(TimeDelta::days(1));
    f.run(&item, &answers).unwrap();
    assert_eq!(answers.audit.get(), 1);
    assert_eq!(f.fake.calls(), ["restart"]);
}

fn paired(
    action: PowerAction,
    once: bool,
    consent: bool,
    initial: bool,
) -> (Fixture, Schedule, Schedule) {
    let f = Fixture::new();
    let wake = f.add(PowerAction::Wake, due(), once);
    let mut stop = plan(action, due() + TimeDelta::minutes(40), once);
    if consent {
        stop.locked_retry_for = Some(action);
    }
    assert!(f.app.follows_wake(&stop).unwrap());
    f.app.save(&stop).unwrap();
    let observation = event(wake.id, due() - TimeDelta::seconds(15));
    if initial {
        f.fake.set_event(Some(observation.clone()));
    }
    f.clock.set(due());
    f.run(&wake, &()).unwrap();
    f.fake.set_event(Some(observation));
    f.clock.add(TimeDelta::minutes(40));
    f.fake.set_desktop(DesktopState::Locked);
    f.fake.power_code.store(1271, Ordering::SeqCst);
    (f, wake, stop)
}

#[test]
fn locked_refusal_records_action_specific_context_without_retrying_or_postponing() {
    for action in [PowerAction::Shutdown, PowerAction::Restart] {
        let (f, _, stop) = paired(action, false, false, true);
        f.settings(|s| s.reminder_seconds = 60);
        let answers = Answers::default();
        assert!(f.run(&stop, &answers).is_err());
        assert_eq!(f.fake.calls().len(), 2);
        assert_eq!(f.fake.idle_reads.load(Ordering::Relaxed), 0);
        let record = f.last();
        assert_eq!(record.action, action);
        assert_eq!(record.outcome, RunOutcome::Failed);
        assert_eq!(record.detail.as_deref(), Some(LOCKED_REQUEST_DETAIL));
        let text = std::fs::read_to_string(f.root.path().join("tenttimer.log")).unwrap();
        assert!(text.contains("retry skipped: no permission for this schedule"));
        assert_eq!(text.matches("Activity prompt id=").count(), 1);
        assert!(text.contains("active=false seconds=60 choice=Proceed source=Timeout"));
    }
}

#[test]
fn approved_1271_retry_only_once_scoped_to_the_originating_action_and_session() {
    for once in [false, true] {
        for action in [PowerAction::Shutdown, PowerAction::Restart] {
            for initial in [false, true] {
                let (f, _, stop) = paired(action, once, true, initial);
                let answers = Answers::default();
                let command = f.trigger(&stop);
                f.app.run(command.clone(), &answers).unwrap();
                f.app.run(command, &answers).unwrap();
                assert_eq!(
                    f.fake.calls(),
                    if action == PowerAction::Shutdown {
                        ["display", "shutdown", "off-self"]
                    } else {
                        ["display", "restart", "restart-self"]
                    }
                );
                assert_eq!(*answers.accepted.lock().unwrap(), [true]);
                assert_eq!(f.last().outcome, RunOutcome::Done);
                assert_eq!(f.app.history().unwrap().len(), 2);
            }
        }
    }
}

#[test]
fn retry_denied_for_unproven_consent_changed_history_permissions_or_superseded_events() {
    for scenario in [
        "no-consent",
        "removed",
        "unknown",
        "other",
        "unlocked",
        "new-login",
        "no-history",
        "permission",
        "revoked",
        "late",
        "simulation",
        "earlier",
        "interrupted",
        "conflict",
        "denied",
    ] {
        let (f, wake, stop) = paired(PowerAction::Shutdown, false, scenario != "no-consent", true);
        let answers = Answers::default();
        match scenario {
            "removed" => f.app.delete(wake.id).unwrap(),
            "unknown" => f.fake.set_event(None),
            "other" => f.fake.set_event(Some(event(Uuid::new_v4(), due()))),
            "unlocked" => f.fake.set_desktop(DesktopState::Ready),
            "new-login" => *f.fake.sign_in.lock().unwrap() = Some(due() + TimeDelta::seconds(1)),
            "no-history" => f.app.clear_history().unwrap(),
            "permission" => f.fake.power_code.store(5, Ordering::SeqCst),
            "revoked" => {
                let app = f.app.clone();
                let mut updated = stop.clone();
                updated.locked_retry_for = None;
                *f.fake.on_power.lock().unwrap() =
                    Some(Box::new(move || app.save(&updated).unwrap()));
            }
            "late" => {
                let clock = f.clock.clone();
                *f.fake.on_power.lock().unwrap() =
                    Some(Box::new(move || clock.add(TimeDelta::minutes(6))));
            }
            "simulation" => {
                let dir = f.root.path().to_owned();
                *f.fake.on_power.lock().unwrap() = Some(Box::new(move || {
                    Settings::edit(&dir, |s| s.dry_run = true).unwrap();
                }));
            }
            "earlier" => f
                .fake
                .set_event(Some(event(wake.id, due() - TimeDelta::seconds(31)))),
            "interrupted" => {
                let at = due() + TimeDelta::minutes(1);
                f.app
                    .record(
                        &RunRecord::new(&plan(PowerAction::Sleep, at, true), at, at),
                        false,
                    )
                    .unwrap();
            }
            "conflict" => {
                f.add(PowerAction::Sleep, due() + TimeDelta::minutes(10), false);
            }
            "denied" => f.fake.retry_code.store(5, Ordering::SeqCst),
            _ => (),
        }
        assert!(f.run(&stop, &answers).is_err(), "{scenario}");
        assert_eq!(
            f.fake.calls().len(),
            if scenario == "denied" { 3 } else { 2 },
            "{scenario}"
        );
        assert_eq!(*answers.accepted.lock().unwrap(), [false]);
        assert_eq!(f.last().outcome, RunOutcome::Failed);
        assert_eq!(
            f.app
                .history()
                .unwrap()
                .iter()
                .filter(|r| r.schedule_id == stop.id)
                .count(),
            1
        );
    }
}

#[test]
fn later_already_awake_observation_can_only_trace_to_actual_uninterrupted_resume() {
    let (f, _, stop) = paired(PowerAction::Restart, false, true, true);
    f.clock.set(due() + TimeDelta::minutes(1));
    let second = f.add(PowerAction::Wake, due() + TimeDelta::minutes(25), false);
    f.clock.set(due() + TimeDelta::minutes(25));
    f.run(&second, &()).unwrap();
    assert_eq!(f.last().outcome, RunOutcome::WakeUnconfirmed);
    f.clock.set(due() + TimeDelta::minutes(40));
    f.run(&stop, &()).unwrap();
    assert_eq!(
        f.fake.calls(),
        ["display", "display", "restart", "restart-self"]
    );
}

#[test]
fn overnight_pair_advice_disregards_row_order_but_respects_real_intervening_actions() {
    let f = Fixture::new();
    let at = instant("2026-12-22T23:50:00Z");
    f.add(PowerAction::Wake, at, true);
    let mut target = plan(PowerAction::Restart, at + TimeDelta::minutes(25), true);
    assert!(f.app.follows_wake(&target).unwrap());
    target.enabled = false;
    assert!(f.app.follows_wake(&target).unwrap());
    let conflict = f.add(PowerAction::Sleep, at + TimeDelta::minutes(15), true);
    assert!(!f.app.follows_wake(&target).unwrap());
    f.app.set_enabled(conflict.id, false).unwrap();
    assert!(f.app.follows_wake(&target).unwrap());
    target.recurrence = Recurrence::weekly([5]);
    assert!(!f.app.follows_wake(&target).unwrap());
    target.action = PowerAction::Sleep;
    assert!(!f.app.follows_wake(&target).unwrap());
}

#[test]
fn delayed_wake_confirmation_is_shared_by_history_and_preset_and_never_replayed() {
    let f = Fixture::new();
    let mut wake = plan(PowerAction::Wake, due(), true);
    wake.wake_preset_id = Some(Uuid::new_v4());
    f.app.save(&wake).unwrap();
    f.clock.set(due());
    *f.fake.deferred.lock().unwrap() = VecDeque::from([None, None, Some(event(wake.id, due()))]);
    let answers = Answers {
        confirm: true,
        broken: true,
        ..Default::default()
    };
    let trigger = f.trigger(&wake);
    f.app.run(trigger.clone(), &answers).unwrap();
    f.app.run(trigger, &answers).unwrap();
    assert_eq!(f.fake.reads.load(Ordering::SeqCst), 3);
    assert_eq!(f.last().detail.as_deref(), Some(ON_TIME_WAKE_DETAIL));
    assert_eq!(
        *answers.wake.borrow(),
        [(WakeCheck::WokeOnSchedule, RunOutcome::Done, true)]
    );
    assert_eq!(f.fake.calls(), ["display"]);
    assert!(!f.app.find(wake.id).unwrap().unwrap().enabled);
}

#[test]
fn a_refused_display_broadcast_cannot_rewrite_wake_evidence_or_retry_the_effect() {
    for confirmed in [false, true] {
        let f = Fixture::new();
        let mut wake = plan(PowerAction::Wake, due(), true);
        wake.wake_preset_id = Some(Uuid::new_v4());
        f.app.save(&wake).unwrap();
        f.clock.set(due());
        f.fake.reject_display.store(true, Ordering::SeqCst);
        let (check, outcome) = if confirmed {
            f.fake.set_event(Some(event(wake.id, due())));
            (WakeCheck::WokeOnSchedule, RunOutcome::Done)
        } else {
            (WakeCheck::Unknown, RunOutcome::WakeUnconfirmed)
        };
        let answers = Answers::default();
        let trigger = f.trigger(&wake);
        f.app.run(trigger.clone(), &answers).unwrap();
        f.app.run(trigger, &answers).unwrap();
        assert_eq!(f.last().outcome, outcome);
        assert_eq!(*answers.wake.borrow(), [(check, outcome, true)]);
        assert_eq!(f.fake.calls(), ["display"]);
    }
}

#[test]
fn resumed_late_does_not_turn_on_the_display_or_authorize_any_preset() {
    let f = Fixture::new();
    let mut wake = plan(PowerAction::Wake, due(), true);
    wake.wake_preset_id = Some(Uuid::new_v4());
    f.app.save(&wake).unwrap();
    f.clock.set(due() + TimeDelta::minutes(2));
    f.fake.set_event(Some(event(wake.id, f.clock.now())));
    let answers = Answers {
        confirm: true,
        ..Default::default()
    };
    f.run(&wake, &answers).unwrap();
    assert_eq!(f.last().outcome, RunOutcome::SkippedLate);
    assert_eq!(f.last().detail.as_deref(), Some("ResumedLate"));
    assert!(f.fake.calls().is_empty() && answers.wake.borrow().is_empty());
}

#[test]
fn wake_consumption_precedes_confirmation_even_when_history_is_cleared() {
    struct Reenter(Scheduler, ScheduleTrigger);
    impl Effects for Reenter {
        fn wait_for_wake_evidence(&self, _: &Schedule, _: &RunRecord) -> Result<bool> {
            assert!(self.0.history()?.is_empty());
            assert!(self.0.run(self.1.clone(), &())?);
            Ok(false)
        }
    }
    let f = Fixture::new();
    let mut wake = plan(PowerAction::Wake, due(), false);
    wake.wake_preset_id = Some(Uuid::new_v4());
    f.app.save(&wake).unwrap();
    let cmd = f.trigger(&wake);
    f.clock.set(due());
    f.app
        .run(cmd.clone(), &Reenter(f.restart(), cmd.clone()))
        .unwrap();
    assert_eq!(f.last().outcome, RunOutcome::WakeUnconfirmed);
    f.app.clear_history().unwrap();
    f.app.run(cmd.clone(), &()).unwrap();
    assert_eq!(f.fake.calls(), ["display"]);
    f.clock.add(TimeDelta::days(1));
    f.app.run(cmd, &()).unwrap();
    assert_eq!(f.fake.calls(), ["display", "display"]);
}
