use super::*;
use crate::{PointerKind, SessionRequirement, fixtures::*};
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering::SeqCst},
};

#[derive(Default)]
struct FakeDesktop {
    session: Mutex<Option<DesktopState>>,
    state_reads: AtomicUsize,
    calls: AtomicUsize,
    actions: Mutex<Vec<StepKind>>,
    failure: Mutex<Option<Fault>>,
    race_at: AtomicUsize,
    lock_at: AtomicUsize,
    hang: AtomicBool,
    unwound: AtomicBool,
}

impl Desktop for FakeDesktop {
    fn state(&self) -> DesktopState {
        self.state_reads.fetch_add(1, SeqCst);
        self.session.lock().unwrap().unwrap_or(DesktopState::Ready)
    }

    fn execute(&self, step: &AutomationStep, guard: &StepGuard) -> StepResult<()> {
        guard.verify()?;
        let call = self.calls.fetch_add(1, SeqCst) + 1;
        if call == self.race_at.load(SeqCst) {
            return Err(Fault::new("SessionChanged"));
        }
        if call == self.lock_at.load(SeqCst) {
            *self.session.lock().unwrap() = Some(DesktopState::Locked);
            let fault = self.failure.lock().unwrap().take().unwrap();
            if fault.uncertain {
                self.actions.lock().unwrap().push(step.kind);
            }
            return Err(fault);
        }
        self.actions.lock().unwrap().push(step.kind);
        if self.lock_at.load(SeqCst) == 0
            && let Some(error) = self.failure.lock().unwrap().take()
        {
            return Err(error);
        }
        if self.hang.load(SeqCst) {
            let outcome = guard.pause(Duration::from_secs(10));
            self.unwound.store(true, SeqCst);
            return outcome;
        }
        Ok(())
    }
}

struct Lab {
    _fixture: Fixture,
    desktop: Arc<FakeDesktop>,
    journal: AutomationJournal,
}

impl Lab {
    fn new() -> Self {
        let root = Fixture::new();
        Self {
            journal: AutomationJournal::new(&root),
            _fixture: root,
            desktop: Default::default(),
        }
    }
    fn run(&self, request: AutomationRequest) -> AutomationRun {
        self.run_with(request, StopToken::default(), || true, |_| {})
    }
    fn run_with(
        &self,
        request: AutomationRequest,
        stop: StopToken,
        allowed: impl Fn() -> bool + Send + Sync + 'static,
        mut report: impl FnMut(&StepReport),
    ) -> AutomationRun {
        Runner::new(
            self.journal.clone(),
            self.desktop.clone(),
            request,
            stop,
            Arc::new(allowed),
            &mut report,
        )
        .run(Duration::ZERO)
        .unwrap()
    }
    fn session(&self, state: DesktopState) {
        *self.desktop.session.lock().unwrap() = Some(state);
    }
    fn fail(&self, err: Fault) {
        *self.desktop.failure.lock().unwrap() = Some(err);
    }
    fn actions(&self) -> Vec<StepKind> {
        self.desktop.actions.lock().unwrap().clone()
    }
}

fn plan(steps: Vec<AutomationStep>) -> AutomationRequest {
    AutomationRequest {
        preset: WakePreset { steps, ..preset() },
        options: AutomationOptions {
            when_already_awake: false,
            wake_authentication: false,
            ..all_options()
        },
        mode: RunMode::Scheduled,
        dry_run: false,
        schedule_id: Some(Uuid::new_v4()),
        due: Some(now()),
        wake: Some(WakeCheck::WokeOnSchedule),
    }
}

fn page() -> AutomationStep {
    AutomationStep {
        kind: StepKind::Website,
        target: "https://example.org/private".into(),
        ..Default::default()
    }
}

fn delay(ms: i32) -> AutomationStep {
    AutomationStep {
        kind: StepKind::Delay,
        delay_ms: ms,
        ..Default::default()
    }
}

fn click() -> AutomationStep {
    let mut p = pointer();
    p.kind = PointerKind::DoubleClick;
    AutomationStep {
        kind: StepKind::Pointer,
        target: identity().canonical_path,
        pointer: Some(p),
        ..Default::default()
    }
}

fn last(run: &AutomationRun) -> &str {
    &run.events.last().unwrap().message
}
fn contains(run: &AutomationRun, key: &str) -> bool {
    run.events.iter().any(|evt| evt.message == key)
}

#[test]
fn scheduling_source_requires_consent_but_a_late_resume_is_never_a_wake() {
    for cause in [
        WakeCheck::AlreadyAwake,
        WakeCheck::OtherWakeSource,
        WakeCheck::Unknown,
        WakeCheck::ResumedLate,
    ] {
        let lab = Lab::new();
        let mut req = plan(vec![launch()]);
        req.wake = Some(cause);
        assert!(!req.needs_panel());
        assert_eq!(lab.run(req.clone()).status, RunStatus::Skipped);
        assert!(lab.actions().is_empty());
        req.options.when_already_awake = true;
        let late = cause == WakeCheck::ResumedLate;
        assert_eq!(req.needs_panel(), !late);
        assert_eq!(
            lab.run(req).status,
            if late {
                RunStatus::Skipped
            } else {
                RunStatus::Completed
            }
        );
        assert_eq!(lab.actions().len(), if late { 0 } else { 1 });
    }
}

#[test]
fn no_session_reads_or_desktop_dispatch_for_disallowed_or_simulated_requests() {
    let lab = Lab::new();
    let mut req = plan(vec![launch(), page(), delay(1000)]);
    req.options = AutomationOptions::default();
    assert_eq!(last(&lab.run(req.clone())), "Disabled");
    req.mode = RunMode::Preview;
    assert_eq!(lab.run(req.clone()).status, RunStatus::Simulated);
    req.mode = RunMode::Scheduled;
    req.options = all_options();
    req.dry_run = true;
    assert_eq!(lab.run(req.clone()).status, RunStatus::Simulated);
    req.dry_run = false;
    req.preset.requires_review = true;
    assert_eq!(last(&lab.run(req.clone())), "PresetReview");
    req.preset.requires_review = false;
    for due in [
        None,
        Some(now() + chrono::TimeDelta::minutes(2)),
        Some(now() - chrono::TimeDelta::minutes(6)),
    ] {
        req.due = due;
        assert_eq!(last(&lab.run(req.clone())), "NotDue");
    }
    assert_eq!(lab.desktop.state_reads.load(SeqCst), 0);
    assert!(lab.actions().is_empty());
}

#[test]
fn late_pointer_denial_prevents_earlier_effect_and_manual_play_has_separate_consent() {
    let lab = Lab::new();
    let mut req = plan(vec![launch(), page(), click()]);
    req.options.auto_replay = false;
    let blocked = lab.run(req.clone());
    assert_eq!(last(&blocked), "ReplayOff");
    assert_eq!(blocked.events.last().unwrap().number, 3);
    req.mode = RunMode::Preview;
    assert!(contains(&lab.run(req.clone()), "ReplayOff"));
    req.mode = RunMode::Play;
    req.options.allow_launch = false;
    assert_eq!(last(&lab.run(req.clone())), "LaunchOff");
    assert!(lab.actions().is_empty());
    req.options.allow_launch = true;
    assert_eq!(lab.run(req).status, RunStatus::Completed);
    assert_eq!(
        lab.actions(),
        [StepKind::Launch, StepKind::Website, StepKind::Pointer]
    );
}

#[test]
fn ordering_disabled_steps_claim_and_journal_privacy() {
    let lab = Lab::new();
    let mut request = plan(vec![
        launch(),
        AutomationStep {
            enabled: false,
            ..page()
        },
        delay(2),
        page(),
    ]);
    let r = lab.run(request.clone());
    assert_eq!(r.status, RunStatus::Completed);
    assert!(contains(&r, "StepDisabled"));
    assert_eq!(lab.actions(), [StepKind::Launch, StepKind::Website]);
    assert_eq!(lab.journal.read().unwrap(), vec![r.clone()]);
    let serialized = serde_json::to_string(&r).unwrap();
    for private in ["Example.exe", "private", "example.org", "Personal example"] {
        assert!(!serialized.contains(private));
    }
    assert!(lab.journal.clear().unwrap());
    request.schedule_id = Some(Uuid::new_v4());
    assert_eq!(last(&lab.run(request)), "Duplicate");
    assert_eq!(lab.actions().len(), 2);
}

#[test]
fn locked_background_permissions_do_not_transfer_to_manual_or_interactive_steps() {
    let grant = all_options();
    assert_eq!(launch().classify(&grant), SessionRequirement::Background);
    assert_eq!(page().classify(&grant), SessionRequirement::Interactive);
    assert_eq!(
        click().classify(&AutomationOptions {
            auto_replay: false,
            ..grant
        }),
        SessionRequirement::PermissionMissing
    );
    assert_eq!(
        launch().classify(&AutomationOptions {
            wake_authentication: false,
            ..grant
        }),
        SessionRequirement::Interactive
    );
    assert_eq!(
        launch().classify(&AutomationOptions {
            allow_launch: false,
            ..grant
        }),
        SessionRequirement::PermissionMissing
    );
    for state in [DesktopState::Unavailable, DesktopState::LoggedOut] {
        assert!(!launch().can_execute(state, true));
        assert!(!delay(2).can_execute(state, true));
    }
    assert!(!launch().can_execute(DesktopState::Locked, false));
    assert!(launch().can_execute(DesktopState::Locked, true));
    assert!(!click().can_execute(DesktopState::Locked, true));
    let lab = Lab::new();
    lab.session(DesktopState::Locked);
    let mut req = plan(vec![
        delay(2),
        launch(),
        AutomationStep {
            when_locked: WhenLocked::Skip,
            ..page()
        },
    ]);
    req.options = grant;
    let result = lab.run(req.clone());
    assert_eq!(result.status, RunStatus::Partial);
    assert!(contains(&result, "WakeAuth.Running") && contains(&result, "SessionSkipped"));
    req.preset.steps[1].when_locked = WhenLocked::Stop;
    for mode in [RunMode::Test, RunMode::Play] {
        req.mode = mode;
        assert_eq!(last(&lab.run(req.clone())), "SessionStop");
    }
    assert_eq!(lab.actions(), [StepKind::Launch]);
}

#[test]
fn pause_for_unlock_persists_progress_without_repeating_background_launch() {
    let lab = Lab::new();
    lab.session(DesktopState::Locked);
    let mut req = plan(vec![launch(), page(), click()]);
    req.options = all_options();
    let mut reports = vec![];
    let result = lab.run_with(
        req.clone(),
        StopToken::default(),
        || true,
        |evt| {
            reports.push(evt.clone());
            if evt.message == "SessionLocked" {
                assert_eq!(lab.actions(), [StepKind::Launch]);
                assert!(lab.journal.has_active_run());
                assert!(!lab.journal.clear().unwrap());
                assert_eq!(last(&lab.run(plan(vec![launch()]))), "Busy");
                let preview = AutomationRequest {
                    mode: RunMode::Preview,
                    ..plan(vec![click()])
                };
                assert_eq!(lab.run(preview).status, RunStatus::Simulated);
                lab.session(DesktopState::Ready);
            }
        },
    );
    assert_eq!(reports, result.events);
    assert_eq!(result.status, RunStatus::Completed);
    assert!(contains(&result, "SessionReady"));
    assert_eq!(
        lab.actions(),
        [StepKind::Launch, StepKind::Website, StepKind::Pointer]
    );
    assert_eq!(last(&lab.run(req)), "Duplicate");
    assert!(!lab.journal.has_active_run());
}

#[test]
fn final_boundary_lock_does_not_consume_retry_or_replay_previous_steps() {
    let lab = Lab::new();
    lab.desktop.race_at.store(2, SeqCst);
    let r = lab.run(plan(vec![launch(), page()]));
    assert_eq!(r.status, RunStatus::Completed);
    assert_eq!(lab.actions(), [StepKind::Launch, StepKind::Website]);
    assert_eq!(lab.desktop.calls.load(SeqCst), 3);
    assert!(!contains(&r, "Retry"));
    lab.desktop.race_at.store(4, SeqCst);
    let skip = AutomationStep {
        when_locked: WhenLocked::Skip,
        ..page()
    };
    assert_eq!(lab.run(plan(vec![skip])).status, RunStatus::Partial);
}

#[test]
fn stop_wakes_pending_and_later_waiters_without_a_polling_loop() {
    let signal = StopToken::default();
    let worker = signal.clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        tx.send(false).unwrap();
        worker.wait(Duration::from_secs(30));
        assert!(worker.is_cancelled());
        worker.wait(Duration::from_secs(30));
        tx.send(true).unwrap();
    });
    assert!(!rx.recv().unwrap());
    signal.cancel();
    signal.cancel();
    assert!(rx.recv_timeout(Duration::from_secs(3)).unwrap());
    handle.join().unwrap();
}

#[test]
fn lock_during_lookup_reenters_session_policy_without_replaying_a_dispatch() {
    for policy in [WhenLocked::Wait, WhenLocked::Skip, WhenLocked::Stop] {
        let lab = Lab::new();
        lab.desktop.lock_at.store(2, SeqCst);
        lab.fail(Fault::new("Interaction.Target"));
        let step = AutomationStep {
            on_failure: OnFailure::Continue,
            when_locked: policy,
            ..click()
        };
        let run = lab.run_with(
            plan(vec![launch(), step]),
            StopToken::default(),
            || true,
            |evt| {
                if evt.message == "SessionLocked" {
                    lab.session(DesktopState::Ready);
                }
            },
        );
        assert!(!contains(&run, "Retry"));
        match policy {
            WhenLocked::Wait => {
                assert_eq!(run.status, RunStatus::Completed);
                assert!(contains(&run, "SessionReady"));
                assert_eq!(lab.actions(), [StepKind::Launch, StepKind::Pointer]);
            }
            WhenLocked::Skip => {
                assert_eq!(run.status, RunStatus::Partial);
                assert_eq!(last(&run), "SessionSkipped");
                assert_eq!(lab.actions(), [StepKind::Launch]);
            }
            WhenLocked::Stop => {
                assert_eq!(last(&run), "SessionStop");
                assert_eq!(lab.actions(), [StepKind::Launch]);
            }
        }
    }
}

#[test]
fn a_relock_after_press_or_denied_lookup_never_restarts_the_gesture() {
    for fault in [
        Fault::uncertain("Interaction.Target"),
        Fault::uncertain("Interaction.Busy"),
        Fault::new("Interaction.Restricted"),
    ] {
        let lab = Lab::new();
        lab.desktop.lock_at.store(1, SeqCst);
        lab.fail(fault);
        let result = lab.run(plan(vec![
            AutomationStep {
                on_failure: OnFailure::Stop,
                when_locked: WhenLocked::Skip,
                ..click()
            },
            delay(1),
        ]));
        assert_eq!(result.status, RunStatus::Failed);
        assert_eq!(last(&result), fault.code);
        assert_eq!(lab.desktop.calls.load(SeqCst), 1);
        assert_eq!(lab.actions().len(), usize::from(fault.uncertain));
    }
}

#[test]
fn session_wait_is_cumulative_within_one_step() {
    let mut wait = SessionWait::new(15);
    wait.start = Some(Tick::now() - Duration::from_secs(8));
    wait.resume();
    assert!(!wait.expired());
    wait.start = Some(Tick::now() - Duration::from_secs(8));
    assert!(wait.expired());
    assert_eq!(Fault::new("UnlockTimeout").status(), RunStatus::TimedOut);
}

#[test]
fn stop_before_dispatch_consumes_the_scheduled_occurrence() {
    let lab = Lab::new();
    let request = plan(vec![launch()]);
    let stop = StopToken::default();
    let button = stop.clone();
    let r = Runner::new(
        lab.journal.clone(),
        lab.desktop.clone(),
        request.clone(),
        stop,
        Arc::new(|| true),
        &mut |e| {
            if e.message == "Confirmed" {
                button.cancel();
            }
        },
    )
    .run(Duration::from_secs(10))
    .unwrap();
    assert_eq!(r.status, RunStatus::Cancelled);
    assert_eq!(last(&r), "UserStop");
    assert_eq!(last(&lab.run(request)), "Duplicate");
    assert!(lab.actions().is_empty());
}

#[test]
fn cancellation_during_queued_run_and_revocation_while_locked() {
    let lab = Lab::new();
    let lease = lab.journal.acquire().unwrap().unwrap();
    let mut req = plan(vec![page()]);
    req.options = all_options();
    let stop = StopToken::default();
    let job = lab.run_with(
        req.clone(),
        stop.clone(),
        || true,
        |e| {
            if e.message == "WakeAuth.Queue" {
                stop.cancel();
            }
        },
    );
    assert_eq!(last(&job), "UserStop");
    drop(lease);
    lab.session(DesktopState::Locked);
    let allowed = Arc::new(AtomicBool::new(true));
    let watcher = allowed.clone();
    let r = lab.run_with(
        req,
        StopToken::default(),
        move || watcher.load(SeqCst),
        |e| {
            if e.message == "SessionLocked" {
                allowed.store(false, SeqCst);
            }
        },
    );
    assert_eq!(last(&r), "Changed");
    assert_eq!(r.status, RunStatus::Cancelled);
    assert!(lab.actions().is_empty());
}

#[test]
fn successful_queue_wait_and_policy_order() {
    let lab = Lab::new();
    let mut lease = lab.journal.acquire().unwrap();
    let mut req = plan(vec![launch()]);
    req.options.wake_authentication = true;
    let r = lab.run_with(
        req,
        StopToken::default(),
        || true,
        |e| {
            if e.message == "WakeAuth.Queue" {
                drop(lease.take());
            }
        },
    );
    assert_eq!(r.status, RunStatus::Completed);
    assert!(contains(&r, "WakeAuth.Queue"));
    for (policy, status) in [
        (OnFailure::Stop, RunStatus::Failed),
        (OnFailure::Continue, RunStatus::Partial),
        (OnFailure::RetryOnce, RunStatus::Completed),
    ] {
        lab.fail(Fault::new("NotFound"));
        let r = lab.run(plan(vec![
            AutomationStep {
                on_failure: policy,
                ..launch()
            },
            page(),
        ]));
        assert_eq!(r.status, status);
        assert_eq!(contains(&r, "Retry"), policy == OnFailure::RetryOnce);
    }
    assert_eq!(
        lab.actions(),
        [
            StepKind::Launch,
            StepKind::Launch,
            StepKind::Launch,
            StepKind::Website,
            StepKind::Launch,
            StepKind::Launch,
            StepKind::Website
        ]
    );
}

#[test]
fn no_retry_or_continue_after_uncertainty_or_lost_launch_approval() {
    for policy in [OnFailure::RetryOnce, OnFailure::Continue] {
        for error in [
            Fault::uncertain("Interaction.Busy"),
            Fault::uncertain("StepTimeout"),
            Fault::new("LaunchReview"),
            Fault::new("UnsafeProgram"),
        ] {
            let lab = Lab::new();
            lab.fail(error);
            let r = lab.run(plan(vec![
                AutomationStep {
                    on_failure: policy,
                    ..launch()
                },
                page(),
            ]));
            assert_eq!(r.status, error.status());
            assert_eq!(lab.actions(), [StepKind::Launch]);
            assert!(!contains(&r, "Retry"));
        }
    }
}

#[test]
fn approved_policy_edit_or_revocation_while_locked_stops_before_dispatch() -> Result<()> {
    for edit in [false, true] {
        let lab = Lab::new();
        let req = plan(vec![page(), click()]);
        let store = AutomationStore::with_test_authority(lab._fixture.as_ref());
        let mut saved = store.save(&crate::AutomationConfig {
            options: req.options,
            presets: vec![req.preset.clone()],
            ..Default::default()
        })?;
        let grant = store.grant(saved.revision, |c| c.presets[0] == req.preset)?;
        let watch = store.clone();
        lab.session(DesktopState::Locked);
        let r = lab.run_with(
            req,
            StopToken::default(),
            move || watch.verify(&grant),
            |event| {
                if event.message == "SessionLocked" {
                    if edit {
                        saved.options.wake_enabled = false;
                        store.save(&saved).unwrap();
                    } else {
                        store.delete_authority_for_uninstall(true).unwrap();
                    }
                    lab.session(DesktopState::Ready);
                }
            },
        );
        assert_eq!(last(&r), "Changed");
        assert_eq!(r.status, RunStatus::Cancelled);
        assert!(lab.actions().is_empty());
    }
    Ok(())
}

#[test]
fn approval_change_between_steps_never_replays_the_first_effect() -> Result<()> {
    let lab = Lab::new();
    let req = plan(vec![launch(), click()]);
    let store = AutomationStore::with_test_authority(lab._fixture.as_ref());
    let mut saved = store.save(&crate::AutomationConfig {
        options: req.options,
        presets: vec![req.preset.clone()],
        ..Default::default()
    })?;
    let grant = store.grant(saved.revision, |c| c.options == req.options)?;
    let watch = store.clone();
    let r = lab.run_with(
        req.clone(),
        StopToken::default(),
        move || watch.verify(&grant),
        |event| {
            if event.message == "StepDone" && event.number == 1 {
                saved.options.auto_replay = false;
                store.save(&saved).unwrap();
            }
        },
    );
    assert_eq!(last(&r), "Changed");
    assert_eq!(r.status, RunStatus::Cancelled);
    assert_eq!(lab.actions(), [StepKind::Launch]);
    assert_eq!(last(&lab.run(req)), "Duplicate");
    assert_eq!(lab.actions(), [StepKind::Launch]);
    Ok(())
}

#[test]
fn hung_worker_is_cancelled_on_timeout_or_revocation() {
    for revoke in [false, true] {
        let lab = Lab::new();
        lab.desktop.hang.store(true, SeqCst);
        let req = plan(vec![
            AutomationStep {
                on_failure: OnFailure::RetryOnce,
                timeout_seconds: 1,
                ..launch()
            },
            page(),
        ]);
        let desktop = lab.desktop.clone();
        let r = lab.run_with(
            req,
            StopToken::default(),
            move || !revoke || desktop.actions.lock().unwrap().is_empty(),
            |_| {},
        );
        assert_eq!(last(&r), if revoke { "Changed" } else { "StepTimeout" });
        let limit = Tick::now() + Duration::from_secs(2);
        while Tick::now() < limit && !lab.desktop.unwound.load(SeqCst) {
            thread::sleep(STOP_POLL);
        }
        assert!(lab.desktop.unwound.load(SeqCst));
        assert_eq!(lab.actions(), [StepKind::Launch]);
    }
}

#[test]
fn only_a_completed_one_shot_may_be_disabled_in_the_saved_schedule() {
    use tt_scheduler::Recurrence;
    let mut before = Schedule {
        action: PowerAction::Wake,
        wake_preset_id: Some(Uuid::new_v4()),
        ..Default::default()
    };
    let mut after = before.clone();
    assert!(same_wake_binding(&before, &after));
    after.enabled = false;
    assert!(!same_wake_binding(&before, &after));
    before.recurrence = Recurrence::once(now().date_naive());
    after.recurrence = before.recurrence.clone();
    assert!(same_wake_binding(&before, &after));
    after.wake_preset_id = Some(Uuid::new_v4());
    assert!(!same_wake_binding(&before, &after));
}
