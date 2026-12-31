use super::*;
use crate::evidence::{PowerEvent, classify_timer, latest, observe, task_matches};

#[test]
fn task_identity_requires_whole_name_and_root_namespace() {
    let id = Uuid::new_v4();
    let name = task_name(id);
    for good in [
        name.clone(),
        format!(r"计划任务“NT TASK\{}”", name.to_ascii_uppercase()),
        format!(r"'\{name}'"),
    ] {
        assert!(task_matches(&good, id), "{good}");
        assert_eq!(classify_timer(id, 0, &good), TimerEvidence::Listed);
    }
    for bad in [
        format!("TentTimer-{}", id.simple()),
        format!("NapPilot-{}", id.simple()),
        format!("prefix{name}"),
        format!("{name}-copy"),
        format!("{name}.bak"),
        format!("{name}0"),
        format!(r"{name}\Other"),
        format!(r"NT TASK\Other\{name}"),
        format!("folder/{name}"),
        format!(r"UNC\\{name}"),
        task_name(Uuid::new_v4()),
    ] {
        assert!(!task_matches(&bad, id), "{bad}");
        assert_eq!(classify_timer(id, 0, &bad), TimerEvidence::NotListed);
    }
    assert_eq!(classify_timer(id, 5, &name), TimerEvidence::Unavailable);
    assert_eq!(classify_timer(id, 0, ""), TimerEvidence::Unavailable);
}

#[test]
fn broker_needs_structured_task_identity_and_never_accepts_a_different_timer() {
    let id = Uuid::new_v4();
    let slot = WakeSlot { id, due: due() };
    let name = task_name(id);
    let classify = |timer: &str, source: &str| {
        let xml = format!(
            r#"<Event><Data Name="WakeTimerContext">{timer}</Data>
                              <Data Name="WakeSourceText">{source}</Data></Event>"#
        );
        Observation::parse(&xml, None, Some(due()), Some(name.clone())).classify(slot)
    };
    assert_eq!(classify("SystemEventsBroker", ""), WakeCheck::Unknown);
    assert_eq!(
        classify("SystemEventsBroker", &name),
        WakeCheck::WokeOnSchedule
    );
    assert_eq!(
        classify("SystemEventsBroker", "Other"),
        WakeCheck::OtherWakeSource
    );
    assert_eq!(
        classify("SystemEventsBrokerCopy", &name),
        WakeCheck::OtherWakeSource
    );
    assert_eq!(classify(&name, "Other"), WakeCheck::WokeOnSchedule);
    assert_eq!(
        Observation::parse("<broken", None, Some(due()), Some(name.clone())).classify(slot),
        WakeCheck::WokeOnSchedule
    );
    assert_eq!(
        Observation::parse("<broken", None, None, Some(name)).classify(slot),
        WakeCheck::Unknown
    );
    let unknown = r#"<Event><Data Name="WakeSourceType">0</Data></Event>"#;
    assert_eq!(
        Observation::parse(unknown, None, Some(due()), Some("unknown".to_owned())).classify(slot),
        WakeCheck::Unknown
    );
}

#[test]
fn wake_window_and_stricter_locked_pair_use_the_original_due_and_actual_resume() {
    let slot = WakeSlot {
        id: Uuid::new_v4(),
        due: due(),
    };
    for (offset, expected) in [
        (-480, WakeCheck::AlreadyAwake),
        (-31, WakeCheck::AlreadyAwake),
        (-30, WakeCheck::WokeOnSchedule),
        (0, WakeCheck::WokeOnSchedule),
        (60, WakeCheck::WokeOnSchedule),
        (61, WakeCheck::ResumedLate),
    ] {
        let observation = event(slot.id, due() + TimeDelta::seconds(offset));
        assert_eq!(observation.classify(slot), expected);
        assert_eq!(observation.prior_wake(slot, Some(start())), expected);
        assert_eq!(observation.prior_wake(slot, None), WakeCheck::Unknown);
        assert_eq!(
            observation.prior_wake(slot, Some(due() + TimeDelta::seconds(1))),
            WakeCheck::Unknown
        );
    }
}

fn power_event(id: u16, at: Instant, fields: &str) -> PowerEvent {
    PowerEvent::read(format!(
        r#"<Event xmlns="http://schemas.microsoft.com/win/2004/08/events/event">
        <System><TimeCreated SystemTime="{}"/><EventID>{id}</EventID></System>
        <EventData>{fields}</EventData></Event>"#,
        at.to_rfc3339()
    ))
    .unwrap()
}

fn modern(at: Instant, entered: &str, sleep: i64, total: i64) -> PowerEvent {
    power_event(
        507,
        at,
        &format!(
            r#"<Data Name="SleepEntered">{entered}</Data>
        <Data Name="SleepDurationInUs">{sleep}</Data><Data Name="DurationInUs">{total}</Data>"#
        ),
    )
}

#[test]
fn event_order_filters_display_transitions_and_keeps_programmed_time_out_of_authorization() {
    let at = due() + TimeDelta::minutes(2);
    let resume = || {
        power_event(
            1,
            at,
            &format!(
                r#"<Data Name="SleepTime">{}</Data><Data Name="WakeTime">{}</Data>
        <Data Name="EffectiveState">5</Data><Data Name="WakeSourceType">0</Data>"#,
                start().to_rfc3339(),
                at.to_rfc3339()
            ),
        )
    };
    let kernel = || {
        power_event(
            107,
            start(),
            &format!(
                r#"<Data Name="WakeFromState">5</Data>
        <Data Name="ProgrammedWakeTimeAc">{}</Data>"#,
                (due() - TimeDelta::seconds(22)).to_rfc3339()
            ),
        )
    };
    let display = || modern(at, "false", 0, 30000);
    let mut events = VecDeque::from([display(), resume(), display(), kernel()]);
    let sample = latest(|| Ok(events.pop_front())).unwrap().unwrap();
    let facts = sample.facts.unwrap();
    assert_eq!(facts.interval.resumed, at);
    assert_eq!(facts.relation(due()), "asleep-at-due,timer-near-due");
    assert_eq!(
        sample.classify(WakeSlot {
            id: Uuid::new_v4(),
            due: due()
        }),
        WakeCheck::ResumedLate
    );
    let mut newer = VecDeque::from([kernel(), resume()]);
    assert!(latest(|| Ok(newer.pop_front())).unwrap().is_none());
}

#[test]
fn s0_intervals_can_disprove_but_never_authorize_a_timer_source() {
    let id = Uuid::new_v4();
    for seconds in [0, 60, 61] {
        let when = due() + TimeDelta::seconds(seconds);
        let mut event = Some(modern(when, "true", 120_000_000, 122_000_000));
        let sample = latest(|| Ok(event.take())).unwrap().unwrap();
        assert_eq!(
            sample.facts.unwrap().interval.entered,
            when - TimeDelta::minutes(2)
        );
        let slot = WakeSlot { id, due: due() };
        assert_eq!(
            sample.classify(slot),
            if seconds == 61 {
                WakeCheck::ResumedLate
            } else {
                WakeCheck::Unknown
            }
        );
        assert_eq!(sample.prior_wake(slot, Some(start())), WakeCheck::Unknown);
    }
    for (entered, sleep, total) in [
        ("false", 1, 1),
        ("false", 0, 123),
        ("true", 0, 123),
        ("true", 500, 150),
        ("true", i64::MAX, i64::MAX),
    ] {
        let mut invalid = Some(modern(due(), entered, sleep, total));
        assert!(latest(|| Ok(invalid.take())).unwrap().is_none());
    }
}

#[test]
fn retry_wait_is_bounded_and_missing_observation_is_not_proof_of_an_awake_desktop() {
    let slot = WakeSlot {
        id: Uuid::new_v4(),
        due: due(),
    };
    let mut delay = Duration::ZERO;
    let observed = observe(
        slot,
        due() + TimeDelta::minutes(2),
        || Ok(None),
        |d| delay += d,
    )
    .unwrap();
    assert_eq!(delay, Duration::from_millis(2100));
    assert_eq!(observed, WakeCheck::Unknown);
    assert_eq!(
        observe(
            slot,
            due(),
            || Ok(None),
            |_| panic!("on-time callback should not wait")
        )
        .unwrap(),
        WakeCheck::Unknown
    );
}

#[test]
fn corrected_history_retains_original_observation_and_never_corrects_a_confirmed_wake() {
    let f = Fixture::new();
    let item = f.add(PowerAction::Wake, due(), false);
    let at = due() + TimeDelta::minutes(2);
    f.clock.set(at);
    let interval = SleepInterval {
        entered: start(),
        resumed: at,
    };
    for note in [
        ALREADY_AWAKE_DETAIL,
        ON_TIME_WAKE_DETAIL,
        "Could not confirm what woke the computer",
    ] {
        let mut row = RunRecord::new(&item, due(), at);
        row.detail = Some(note.into());
        f.app.record(&row, false).unwrap();
    }
    assert_eq!(f.app.correct_late_wake_history(interval).unwrap(), 2);
    assert_eq!(f.app.correct_late_wake_history(interval).unwrap(), 0);
    let rows = f.app.history().unwrap();
    assert_eq!(
        rows[0].initial_wake_detail.as_deref(),
        Some(ALREADY_AWAKE_DETAIL)
    );
    assert_eq!(rows[1].outcome, RunOutcome::Done);
    f.app.clear_history().unwrap();
    assert_eq!(f.app.correct_late_wake_history(interval).unwrap(), 0);
    assert!(f.app.history().unwrap().is_empty());
}

#[test]
fn resume_helper_is_stamped_once_and_never_submits_a_power_action() {
    for action in [
        PowerAction::Wake,
        PowerAction::Shutdown,
        PowerAction::Restart,
        PowerAction::Sleep,
    ] {
        let f = Fixture::new();
        let item = f.add(action, due(), false);
        let original = f.trigger(&item);
        f.clock.set(due() + TimeDelta::seconds(24));
        f.audit(Signal::Resume).unwrap();
        assert!(f.fake.submitted.lock().unwrap().is_empty());
        f.clock.add(TimeDelta::seconds(1));
        f.audit(Signal::Session).unwrap();
        f.audit(Signal::Alarm).unwrap();
        let commands = f.fake.submitted.lock().unwrap().clone();
        assert_eq!(commands.len(), usize::from(action == PowerAction::Wake));
        assert!(f.fake.calls().is_empty());
        if let Some(helper) = commands.into_iter().next() {
            assert!(helper.matches(&item));
            f.app.run(helper, &()).unwrap();
            f.restart().run(original, &()).unwrap();
            assert_eq!(f.fake.calls(), ["display"]);
        }
    }
}

#[test]
fn a_late_resume_inside_five_minutes_preempts_wake_helper_and_updates_the_tray() {
    for once in [false, true] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Wake, due(), once);
        f.clock.set(due() + TimeDelta::seconds(80));
        f.fake.set_event(Some(event(item.id, f.clock.now())));
        let report = f.audit(Signal::Resume).unwrap();
        assert_eq!(report.missed_wakes, 1);
        assert_eq!(f.last().detail.as_deref(), Some("ResumedLate"));
        assert!(f.fake.submitted.lock().unwrap().is_empty());
        assert_eq!(f.app.health().next.is_some(), !once);
    }
}

#[test]
fn health_and_preflight_distinguish_os_registration_evidence_and_backup() {
    for (evidence, backup, permitted) in [
        (TimerEvidence::AccessRequired, ResumeRequest::Accepted, true),
        (TimerEvidence::NotListed, ResumeRequest::Accepted, true),
        (TimerEvidence::Listed, ResumeRequest::Unsupported, true),
        (
            TimerEvidence::Unavailable,
            ResumeRequest::Unsupported,
            false,
        ),
        (TimerEvidence::NotListed, ResumeRequest::Failed, false),
    ] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Wake, due(), true);
        *f.fake.timers.lock().unwrap() = evidence;
        *f.fake.backup.lock().unwrap() = backup;
        assert_eq!(f.app.sleep_now().is_ok(), permitted);
        let health = f.app.health();
        assert_eq!(
            health.next,
            Some(WakeSlot {
                id: item.id,
                due: due()
            })
        );
        assert_eq!((health.evidence, health.backup), (evidence, backup));
        assert_eq!(f.fake.calls().len(), usize::from(permitted));
    }
}

#[test]
fn power_policy_or_plan_change_during_inspection_cannot_arm_a_stale_backup() {
    for change in ["disabled", "simulation", "modern", "battery", "near"] {
        let f = Fixture::new();
        let item = f.add(PowerAction::Wake, due(), true);
        let app = f.restart();
        let host = f.fake.clone();
        *f.fake.on_inspect.lock().unwrap() = Some(Box::new(move || match change {
            "disabled" => app.set_enabled(item.id, false).unwrap(),
            "simulation" => {
                Settings::edit(&app.core.dir, |s| s.dry_run = true).unwrap();
            }
            "modern" => {
                Settings::edit(&app.core.dir, |s| s.use_modern_standby = true).unwrap();
            }
            "battery" => {
                host.caps.lock().unwrap().supply_known = false;
            }
            _ => host.clock.set(due() - TimeDelta::seconds(44)),
        }));
        assert!(f.app.sleep_now().is_err(), "{change}");
        assert!(f.fake.calls().is_empty());
        if matches!(change, "disabled" | "simulation" | "modern") {
            assert!(f.fake.alarm.lock().unwrap().is_none());
        }
    }
}

#[test]
fn dry_run_cancels_an_existing_backup_and_never_starts_a_helper() {
    let f = Fixture::new();
    f.add(PowerAction::Wake, due(), false);
    f.audit(Signal::Startup).unwrap();
    assert!(f.fake.alarm.lock().unwrap().is_some());
    f.settings(|s| s.dry_run = true);
    f.clock.set(due() + TimeDelta::seconds(30));
    f.audit(Signal::Resume).unwrap();
    assert!(f.fake.alarm.lock().unwrap().is_none());
    assert!(f.fake.submitted.lock().unwrap().is_empty());
    f.app.sleep_now().unwrap();
    assert!(f.fake.calls().is_empty());
}

#[test]
fn modern_standby_is_optional_and_native_failure_does_not_retry_as_hibernation() {
    let f = Fixture::new();
    *f.fake.caps.lock().unwrap() = PowerCapabilities {
        modern_standby: true,
        s3_sleep: false,
        ..good_caps()
    };
    f.app.sleep_now().unwrap();
    f.settings(|s| s.use_modern_standby = true);
    f.app.sleep_now().unwrap();
    f.app.hibernate_now().unwrap();
    f.fake.reject_sleep.store(true, Ordering::SeqCst);
    assert!(f.app.sleep_now().is_err());
    assert_eq!(f.fake.calls(), ["S4", "sleep", "S4", "sleep"]);
}

#[test]
fn assessments_distinguish_known_and_unknown_hardware_supplies_and_important_only() {
    let modern = PowerCapabilities {
        modern_standby: true,
        s3_sleep: false,
        hibernate: false,
        rtc_from_hibernate: Some(false),
        ..good_caps()
    };
    assert!(modern.permits_wake(true) && modern.assess(true).can_wake);
    assert!(!modern.permits_wake(false) && !modern.assess(false).can_wake);
    let unknown = PowerCapabilities::default();
    assert_eq!(unknown.assess(true).warnings, ["WakeCheckUnavailable"]);
    let important = PowerCapabilities {
        important_timers_only: true,
        ..good_caps()
    };
    assert_eq!(important.assess(false).warnings, ["WakeImportantOnly"]);
    assert!(!important.permits_wake(false));
    let ac = PowerCapabilities {
        wake_timers_on_battery: false,
        ..good_caps()
    };
    assert_eq!(ac.assess(false).guidance, ["NeedPower"]);
    let dc = PowerCapabilities {
        on_ac_power: false,
        ..ac
    };
    assert_eq!(dc.assess(false).warnings, ["NeedPower", "OnBattery"]);
}

#[test]
fn manual_modern_sleep_conversion_respects_policy_marker_active_runs_and_generation() {
    for block in [
        "s3",
        "disabled",
        "simulation",
        "native",
        "active",
        "recent",
        "generation",
        "no-hibernate",
        "none",
    ] {
        let f = Fixture::new();
        let wake = f.add(PowerAction::Wake, due(), true);
        *f.fake.caps.lock().unwrap() = PowerCapabilities {
            s3_sleep: block == "s3",
            modern_standby: true,
            hibernate: block != "no-hibernate",
            ..good_caps()
        };
        match block {
            "disabled" => f.app.set_enabled(wake.id, false).unwrap(),
            "simulation" => f.settings(|s| s.dry_run = true),
            "native" => f.settings(|s| s.use_modern_standby = true),
            "active" => {
                let folder = f.root.path().join("automation/runs");
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::write(
                    folder.join(format!("{}.active", Uuid::new_v4().simple())),
                    [],
                )
                .unwrap();
            }
            "recent" => std::fs::write(
                f.root.path().join("sleep-request.txt"),
                (start() - TimeDelta::seconds(29)).to_rfc3339(),
            )
            .unwrap(),
            _ => {}
        }
        f.app
            .convert_sleep(u64::from(block == "generation"))
            .unwrap();
        if block == "none" {
            assert_eq!(f.fake.calls(), ["S4"]);
            f.clock.add(TimeDelta::seconds(35));
            f.app.convert_sleep(0).unwrap();
            assert_eq!(f.fake.calls(), ["S4"], "one conversion per sleep request");
        } else {
            assert!(f.fake.calls().is_empty(), "{block}");
        }
    }
}

#[test]
fn a_new_wake_a_near_deadline_or_policy_change_after_preflight_aborts_before_the_marker() {
    use std::cell::Cell;
    for cause in [
        "earlier",
        "too-close",
        "dry",
        "battery",
        "changed-mode",
        "none-to-one",
    ] {
        let f = Fixture::new();
        if cause != "none-to-one" {
            f.add(PowerAction::Wake, due(), true);
        }
        let first = Cell::new(true);
        let result = f.app.sleep_checked(false, || {
            if !first.replace(false) {
                match cause {
                    "earlier" | "none-to-one" => {
                        f.add(PowerAction::Wake, due() - TimeDelta::minutes(1), true);
                    }
                    "too-close" => f.clock.set(due() - TimeDelta::seconds(44)),
                    "dry" => f.settings(|s| s.dry_run = true),
                    "battery" => f.fake.caps.lock().unwrap().wake_timers_on_ac = false,
                    "changed-mode" => f.settings(|s| s.use_modern_standby = true),
                    _ => unreachable!(),
                }
            }
            Ok(true)
        });
        assert!(result.is_err(), "{cause}");
        assert!(f.fake.calls().is_empty());
        assert!(!f.root.path().join("sleep-request.txt").exists());
    }
}

#[test]
fn hibernate_now_requires_s4_timer_capability_even_when_another_state_can_wake() {
    for use_modern in [true, false] {
        let f = Fixture::new();
        f.add(PowerAction::Wake, due(), true);
        f.settings(|s| s.use_modern_standby = use_modern);
        *f.fake.caps.lock().unwrap() = PowerCapabilities {
            s3_sleep: !use_modern,
            modern_standby: use_modern,
            rtc_from_hibernate: Some(false),
            ..good_caps()
        };
        assert!(f.app.hibernate_now().is_err());
        assert!(f.fake.calls().is_empty());
        f.app.sleep_now().unwrap();
        assert_eq!(f.fake.calls(), ["sleep"]);
    }
}
