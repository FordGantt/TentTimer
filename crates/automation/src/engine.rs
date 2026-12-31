//! Every scheduled, manual, preview and single-step run passes through the
//! same permission, occurrence, liveness and cancellation checks.
use crate::{
    AutomationJournal, AutomationOptions, AutomationRun, AutomationStep, AutomationStore,
    DesktopState, OnFailure, RunMode, RunStatus, StepKind, StepReport, WakeCheck, WakePreset,
    WhenLocked,
};
use anyhow::Result;
use chrono::Utc;
use std::{
    fs::File,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant as Tick},
};
use tt_scheduler::{
    EARLY_LIMIT, Instant, LATE_LIMIT, PowerAction, RunOutcome, RunRecord, Schedule, is_due,
};
use tt_store::Settings;
use uuid::Uuid;

const BUDGET: Duration = Duration::from_secs(30 * 60);
const QUEUE_LIMIT: Duration = Duration::from_secs(2 * 60);
const CHECK_INTERVAL: Duration = Duration::from_millis(250);
const STOP_POLL: Duration = Duration::from_millis(20);

#[cfg(test)]
mod tests;

fn now() -> Instant {
    Utc::now().fixed_offset()
}

#[derive(Default)]
struct StopSignal {
    cancelled: AtomicBool,
    gate: Mutex<()>,
    wake: Condvar,
}

#[derive(Clone, Default)]
pub struct StopToken(Arc<StopSignal>);
impl StopToken {
    pub fn cancel(&self) {
        if !self.0.cancelled.swap(true, Ordering::Release) {
            // Share the predicate check / sleep boundary to avoid a missed
            // notification when Stop arrives as a wait is about to begin.
            let _hold = self.0.gate.lock().unwrap_or_else(|e| e.into_inner());
            self.0.wake.notify_all();
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    fn wait(&self, duration: Duration) {
        let gate = self.0.gate.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.0
                .wake
                .wait_timeout_while(gate, duration, |_| !self.is_cancelled()),
        );
    }
}

#[derive(Clone, Debug)]
pub struct AutomationRequest {
    pub preset: WakePreset,
    pub options: AutomationOptions,
    pub mode: RunMode,
    pub dry_run: bool,
    pub schedule_id: Option<Uuid>,
    pub due: Option<Instant>,
    pub wake: Option<WakeCheck>,
}

impl AutomationRequest {
    pub fn is_scheduled(&self) -> bool {
        self.mode == RunMode::Scheduled
    }
    pub fn simulation(&self) -> bool {
        self.dry_run || self.mode == RunMode::Preview
    }

    pub fn needs_panel(&self) -> bool {
        !self.simulation()
            && (!self.is_scheduled()
                || self.wake != Some(WakeCheck::ResumedLate)
                    && (self.options.when_already_awake
                        || self.wake == Some(WakeCheck::WokeOnSchedule)))
    }

    fn allow_locked(&self) -> bool {
        self.is_scheduled() && self.options.wake_authentication && self.options.allow_launch
    }

    fn permission(&self, step: &AutomationStep) -> Option<&'static str> {
        if step.opens_target() && !self.options.allow_launch {
            Some("LaunchOff")
        } else if step.kind == StepKind::Pointer
            && matches!(self.mode, RunMode::Scheduled | RunMode::Preview)
            && !self.options.auto_replay
        {
            Some("ReplayOff")
        } else {
            None
        }
    }
}

/// The scheduler may already have disabled the just-completed one-shot.
/// Its original calendar and preset binding must still be intact.
pub fn same_wake_binding(before: &Schedule, saved: &Schedule) -> bool {
    before.action == PowerAction::Wake
        && saved.action == PowerAction::Wake
        && before.enabled
        && (saved.enabled || before.recurrence.is_once())
        && before.id == saved.id
        && before.wake_preset_id.is_some()
        && before.wake_preset_id == saved.wake_preset_id
        && before.time == saved.time
        && before.recurrence == saved.recurrence
}

impl AutomationStore {
    /// Run on a worker after presenting the stop panel. The extra guard
    /// revalidates the caller's live settings and original schedule binding.
    pub fn run(
        &self,
        revision: Uuid,
        request: AutomationRequest,
        stop: StopToken,
        still_allowed: impl Fn() -> bool + Send + Sync + 'static,
        mut report: impl FnMut(&StepReport),
    ) -> Result<AutomationRun> {
        anyhow::ensure!(
            request.simulation() || !crate::isolated_profile(),
            "Disabled"
        );
        let store = self.clone();
        let grant = if request.simulation() || stop.is_cancelled() {
            None
        } else {
            self.grant(revision, |config| {
                config.options.wake_enabled
                    && config.options == request.options.normalize()
                    && (!request.is_scheduled()
                        || config
                            .presets
                            .iter()
                            .any(|p| !p.requires_review && p == &request.preset))
            })
            .ok()
        };
        let allowed: Approval = Arc::new(move || {
            !crate::isolated_profile()
                && still_allowed()
                && Settings::load(&store.dir).is_ok_and(|s| !s.dry_run)
                && grant.as_ref().is_some_and(|g| store.verify(g))
        });
        let delay = if request.needs_panel() {
            Duration::from_millis(350)
        } else {
            Duration::ZERO
        };
        let run = Runner::new(
            AutomationJournal::new(&self.dir),
            Arc::new(crate::native::desktop::WindowsDesktop),
            request,
            stop,
            allowed,
            &mut report,
        )
        .run(delay)?;
        if run.mode == RunMode::Scheduled
            && let Some(id) = run.schedule_id
        {
            tt_store::log(
                &self.dir,
                &format!("Wake automation {id}: {}", run.status.as_str()),
            );
        }
        Ok(run)
    }

    fn eligible(&self, schedule: &Schedule, record: &RunRecord) -> bool {
        schedule.enabled
            && schedule.id == record.schedule_id
            && record.action == PowerAction::Wake
            && matches!(
                record.outcome,
                RunOutcome::Done | RunOutcome::DryRun | RunOutcome::WakeUnconfirmed
            )
            && is_due(schedule, record.scheduled_for, now())
            && self.exists()
    }

    /// Request the scheduler's bounded recheck of late-arriving resume evidence.
    pub fn wait_for_wake_evidence(&self, schedule: &Schedule, record: &RunRecord) -> Result<bool> {
        if record.outcome != RunOutcome::Done
            || !self.eligible(schedule, record)
            || Settings::load(&self.dir)?.dry_run
        {
            return Ok(false);
        }
        let config = self.load()?;
        Ok(config.options.wake_enabled
            && !config.options.when_already_awake
            && config
                .presets
                .iter()
                .any(|p| Some(p.id) == schedule.wake_preset_id && !p.requires_review))
    }

    /// Resolves only the plan linked to this already verified occurrence.
    /// The caller presents its stop panel, then starts the job on a worker.
    pub fn after_wake(
        &self,
        schedule: &Schedule,
        record: &RunRecord,
        check: WakeCheck,
    ) -> Result<Option<(Uuid, AutomationRequest)>> {
        let Some(id) = schedule.wake_preset_id else {
            return Ok(None);
        };
        if !self.eligible(schedule, record) {
            return Ok(None);
        }
        let config = self.load()?;
        if !config.options.wake_enabled {
            return Ok(None);
        }
        let dry_run = record.outcome == RunOutcome::DryRun || Settings::load(&self.dir)?.dry_run;
        let Some(preset) = config.presets.into_iter().find(|p| p.id == id) else {
            tt_store::log(
                &self.dir,
                &format!("Wake automation: linked preset missing for {}", schedule.id),
            );
            let at = now();
            let mut run = AutomationRun::new(
                id,
                Some(schedule.id),
                record.scheduled_for,
                at,
                RunMode::Scheduled,
                dry_run,
            );
            run.status = RunStatus::Skipped;
            run.finished = Some(at);
            run.record(StepReport {
                number: 0,
                kind: None,
                message: "Adv.Missing".into(),
                at,
            });
            AutomationJournal::new(&self.dir).save(&run)?;
            return Ok(None);
        };
        if preset.requires_review {
            tt_store::log(
                &self.dir,
                &format!("Wake automation {}: preset requires approval", schedule.id),
            );
            return Ok(None);
        }
        Ok(Some((
            config.revision,
            AutomationRequest {
                preset,
                options: config.options,
                mode: RunMode::Scheduled,
                dry_run,
                schedule_id: Some(schedule.id),
                due: record.scheduled_for,
                wake: Some(check),
            },
        )))
    }
}

impl AutomationStep {
    pub fn can_execute(&self, state: DesktopState, allow_locked: bool) -> bool {
        state == DesktopState::Ready
            || state == DesktopState::Locked
                && (self.kind == StepKind::Delay || allow_locked && !self.requires_desktop())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fault {
    pub code: &'static str,
    pub uncertain: bool,
}

pub(crate) type StepResult<T> = std::result::Result<T, Fault>;

impl Fault {
    pub fn new(code: &'static str) -> Self {
        Self {
            code,
            uncertain: false,
        }
    }
    pub fn uncertain(code: &'static str) -> Self {
        Self {
            code,
            uncertain: true,
        }
    }

    fn retry_safe(self) -> bool {
        !self.uncertain
            && !matches!(
                self.code,
                "Changed"
                    | "LaunchReview"
                    | "UnsafeProgram"
                    | "UserStop"
                    | "RunTimeout"
                    | "SessionStop"
                    | "UnlockTimeout"
                    | "Adv.SaveFailed"
            )
    }

    fn status(self) -> RunStatus {
        match self.code {
            "UnlockTimeout" | "StepTimeout" | "RunTimeout" => RunStatus::TimedOut,
            "Changed" | "UserStop" => RunStatus::Cancelled,
            _ => RunStatus::Failed,
        }
    }
}

type Approval = Arc<dyn Fn() -> bool + Send + Sync>;

/// Passed into each native worker, including its bounded UIA calls. The
/// worker checks the same stop signal immediately before it acts.
#[derive(Clone)]
pub(crate) struct StepGuard {
    stop: StopToken,
    revoked: StopToken,
    allowed: Approval,
    pub allow_locked: bool,
    run_deadline: Tick,
    step_deadline: Tick,
    wait_only: bool,
}

impl StepGuard {
    pub fn check(&self) -> StepResult<()> {
        if self.stop.is_cancelled() {
            return Err(Fault::new("UserStop"));
        }
        if Tick::now() >= self.run_deadline {
            return Err(Fault::new("RunTimeout"));
        }
        if Tick::now() >= self.step_deadline {
            return Err(Fault {
                code: "StepTimeout",
                uncertain: !self.wait_only,
            });
        }
        if self.revoked.is_cancelled() {
            return Err(Fault::new("Changed"));
        }
        Ok(())
    }

    pub fn verify(&self) -> StepResult<()> {
        self.check()?;
        if !(self.allowed)() {
            return Err(Fault::new("Changed"));
        }
        self.check()
    }

    pub fn pause(&self, duration: Duration) -> StepResult<()> {
        let end = Tick::now() + duration;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Tick::now());
            if left.is_zero() {
                return Ok(());
            }
            thread::sleep(left.min(STOP_POLL));
        }
    }
}

pub(crate) trait Desktop: Send + Sync {
    fn state(&self) -> DesktopState;
    fn execute(&self, step: &AutomationStep, guard: &StepGuard) -> StepResult<()>;
}

struct RevokeOnExit(StopToken);

impl Drop for RevokeOnExit {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct Runner<'a> {
    journal: AutomationJournal,
    desktop: Arc<dyn Desktop>,
    request: AutomationRequest,
    run: AutomationRun,
    allowed: Approval,
    progress: &'a mut dyn FnMut(&StepReport),
    stop: StopToken,
    lease: Option<Arc<File>>,
    active: Option<File>,
    deadline: Tick,
    number: usize,
    kind: Option<StepKind>,
    partial: bool,
}

impl<'a> Runner<'a> {
    fn new(
        journal: AutomationJournal,
        desktop: Arc<dyn Desktop>,
        mut request: AutomationRequest,
        stop: StopToken,
        allowed: Approval,
        progress: &'a mut dyn FnMut(&StepReport),
    ) -> Self {
        request.options = request.options.normalize();
        let run = AutomationRun::new(
            request.preset.id,
            request.schedule_id,
            request.due,
            now(),
            request.mode,
            request.simulation(),
        );
        Self {
            journal,
            desktop,
            request,
            run,
            allowed,
            progress,
            stop,
            lease: None,
            active: None,
            deadline: Tick::now() + BUDGET,
            number: 0,
            kind: None,
            partial: false,
        }
    }

    fn report(&mut self, code: &str) {
        let event = StepReport {
            number: self.number,
            kind: self.kind,
            message: code.into(),
            at: now(),
        };
        (self.progress)(&event);
        self.run.record(event);
    }

    fn finish(mut self, status: RunStatus, reason: Option<&str>) -> Result<AutomationRun> {
        if let Some(code) = reason {
            self.report(code);
        }
        self.run.status = status;
        self.run.finished = Some(now());
        self.journal.save(&self.run)?;
        Ok(self.run)
    }

    fn run(mut self, presentation_delay: Duration) -> Result<AutomationRun> {
        let simulated = self.run.simulation;
        let scheduled = self.request.is_scheduled();
        let options = self.request.options;
        if self.request.preset.requires_review && !simulated {
            return self.finish(RunStatus::Skipped, Some("PresetReview"));
        }
        // A read-only preview must never suppress a scheduled occurrence.
        if scheduled || !simulated {
            self.lease = self.journal.acquire()?.map(Arc::new);
            if self.lease.is_none()
                && scheduled
                && !simulated
                && options.wake_enabled
                && options.wake_authentication
                && let Some(due) = self.request.due
            {
                self.report("WakeAuth.Queue");
                let start = Tick::now();
                while self.lease.is_none()
                    && start.elapsed() < QUEUE_LIMIT
                    && due >= now() - LATE_LIMIT
                {
                    if let Err(fault) = self.pause(Duration::from_millis(500)) {
                        return self.finish(fault.status(), Some(fault.code));
                    }
                    self.lease = self.journal.acquire()?.map(Arc::new);
                }
            }
            if self.lease.is_none() {
                return self.finish(RunStatus::Skipped, Some("Busy"));
            }
        }
        if self.request.mode != RunMode::Preview && !options.wake_enabled {
            return self.finish(RunStatus::Skipped, Some("Disabled"));
        }
        if let Err(error) = self.request.preset.validate() {
            // Validation errors are fixed translation keys, without target contents.
            return self.finish(RunStatus::Failed, Some(&error.to_string()));
        }
        if !self.request.preset.steps.iter().any(|s| s.enabled) {
            return self.finish(RunStatus::Skipped, Some("EmptySteps"));
        }
        if scheduled {
            let Some(at) = self.request.due else {
                return self.finish(RunStatus::Skipped, Some("NotDue"));
            };
            let outside = at < now() - LATE_LIMIT || at > now() + EARLY_LIMIT;
            if outside
                || self.request.schedule_id.is_none_or(|id| id.is_nil())
                || self.request.wake == Some(WakeCheck::ResumedLate)
            {
                return self.finish(RunStatus::Skipped, Some("NotDue"));
            }
            self.report(match self.request.wake {
                Some(WakeCheck::WokeOnSchedule) => "Confirmed",
                Some(WakeCheck::AlreadyAwake) => "AlreadyAwake",
                Some(WakeCheck::OtherWakeSource) => "OtherWake",
                _ => "Unconfirmed",
            });
            if !simulated
                && self.request.wake != Some(WakeCheck::WokeOnSchedule)
                && !options.when_already_awake
            {
                return self.finish(RunStatus::Skipped, Some("WakeOnly"));
            }
            if !self.journal.claim(self.request.preset.id, at, now())? {
                return self.finish(RunStatus::Skipped, Some("Duplicate"));
            }
        }
        // A later unauthorized click cannot leave earlier apps running.
        if !simulated {
            for (i, step) in self.request.preset.steps.iter().enumerate() {
                if step.enabled
                    && let Some(block) = self.request.permission(step)
                {
                    self.number = i + 1;
                    self.kind = Some(step.kind);
                    return self.finish(RunStatus::Failed, Some(block));
                }
            }
        }
        self.active = Some(self.journal.mark_running(self.run.id)?);
        self.journal.save(&self.run)?;
        self.deadline = Tick::now() + BUDGET;
        match self.perform(presentation_delay) {
            Ok(status) => self.finish(status, None),
            Err(fault) => self.finish(fault.status(), Some(fault.code)),
        }
    }

    fn check_stop(&self) -> StepResult<()> {
        if self.stop.is_cancelled() {
            return Err(Fault::new("UserStop"));
        }
        if Tick::now() >= self.deadline {
            return Err(Fault::new("RunTimeout"));
        }
        Ok(())
    }

    fn check(&self) -> StepResult<()> {
        self.check_stop()?;
        if !self.run.simulation && !(self.allowed)() {
            return Err(Fault::new("Changed"));
        }
        self.check_stop()
    }

    fn pause(&self, duration: Duration) -> StepResult<()> {
        let end = Tick::now() + duration;
        let mut next = Tick::now();
        loop {
            self.check_stop()?;
            if Tick::now() >= next {
                self.check()?;
                next = Tick::now() + CHECK_INTERVAL;
            }
            let left = end.saturating_duration_since(Tick::now());
            if left.is_zero() {
                return Ok(());
            }
            // Long delays and locked-session waits only wake for a fresh
            // authorization check or an explicit stop, not every 20 ms.
            self.stop
                .wait(left.min(next.saturating_duration_since(Tick::now())));
        }
    }

    fn checkpoint(&self) -> StepResult<()> {
        self.journal
            .save(&self.run)
            .map_err(|_| Fault::new("Adv.SaveFailed"))
    }

    fn perform(&mut self, presentation_delay: Duration) -> StepResult<RunStatus> {
        // The durable claim is written first, so even a stop during presentation
        // prevents the exact same occurrence from being replayed later.
        self.pause(presentation_delay)?;
        for i in 0..self.request.preset.steps.len() {
            let step = self.request.preset.steps[i].clone();
            self.kind = Some(step.kind);
            self.number = i + 1;
            self.check()?;
            if !step.enabled {
                self.report("StepDisabled");
            } else if self.run.simulation {
                self.report(self.request.permission(&step).unwrap_or("SimulatedStep"));
            } else {
                self.perform_step(&step)?;
            }
        }
        self.check()?;
        Ok(if self.run.simulation {
            RunStatus::Simulated
        } else if self.partial {
            RunStatus::Partial
        } else {
            RunStatus::Completed
        })
    }

    fn check_session(
        &mut self,
        step: &AutomationStep,
        wait: &mut SessionWait,
    ) -> StepResult<Option<DesktopState>> {
        let mut last = None;
        loop {
            self.check()?;
            let state = self.desktop.state();
            if wait.expired() {
                return Err(Fault::new("UnlockTimeout"));
            }
            if step.can_execute(state, self.request.allow_locked()) {
                wait.resume();
                if last.is_some() {
                    self.report("SessionReady");
                }
                return Ok(Some(state));
            }
            wait.begin();
            if last != Some(state) {
                self.report(match state {
                    DesktopState::Locked => "SessionLocked",
                    DesktopState::LoggedOut => "NoSession",
                    _ => "Unavailable",
                });
                self.checkpoint()?;
                last = Some(state);
            }
            match step.when_locked {
                WhenLocked::Skip => return Ok(None),
                WhenLocked::Stop => return Err(Fault::new("SessionStop")),
                WhenLocked::Wait => self.pause(Duration::from_secs(1))?,
            }
        }
    }

    fn perform_step(&mut self, step: &AutomationStep) -> StepResult<()> {
        let mut wait = SessionWait::new(self.request.options.unlock_timeout_seconds);
        let mut retry = step.on_failure == OnFailure::RetryOnce;
        while let Some(permitted) = self.check_session(step, &mut wait)? {
            self.report("StepStarted");
            if step.opens_target()
                || matches!(step.kind, StepKind::Focus | StepKind::Pointer)
                || step.kind == StepKind::Delay && step.delay_ms >= 5000
            {
                self.checkpoint()?;
            }
            match self.execute(step) {
                Ok(()) => {
                    self.check()?;
                    if step.kind == StepKind::Launch
                        && step.run_in_background
                        && self.request.allow_locked()
                        && permitted == DesktopState::Locked
                    {
                        self.report("WakeAuth.Running");
                    }
                    self.report("StepDone");
                    return Ok(());
                }
                Err(err) if self.session_changed_before_dispatch(step, err) => {
                    // A lock race consumes the same per-step wait allocation.
                    wait.begin();
                    match step.when_locked {
                        WhenLocked::Skip => break,
                        WhenLocked::Stop => return Err(Fault::new("SessionStop")),
                        WhenLocked::Wait => self.pause(CHECK_INTERVAL)?,
                    }
                }
                Err(err) if retry && err.retry_safe() => {
                    retry = false;
                    self.report(err.code);
                    self.report("Retry");
                    self.pause(Duration::from_secs(1))?;
                }
                Err(err) if step.on_failure == OnFailure::Continue && err.retry_safe() => {
                    self.partial = true;
                    self.report(err.code);
                    return Ok(());
                }
                Err(err) => return Err(err),
            }
        }
        self.partial = true;
        self.report("SessionSkipped");
        Ok(())
    }

    fn session_changed_before_dispatch(&self, step: &AutomationStep, fault: Fault) -> bool {
        // A lock between the last session check and window resolution can
        // invalidate a foreground handle or UIA probe. Re-enter the user's
        // session policy only if no press, focus or Invoke was attempted.
        !fault.uncertain
            && (fault.code == "SessionChanged"
                || matches!(step.kind, StepKind::Pointer | StepKind::Focus)
                    && matches!(
                        fault.code,
                        "Interaction.Target"
                            | "Interaction.Unavailable"
                            | "Interaction.Control"
                            | "Interaction.Ambiguous"
                            | "Interaction.Busy"
                            | "FocusDenied"
                    )
                    && self.desktop.state() != DesktopState::Ready)
    }

    fn execute(&self, step: &AutomationStep) -> StepResult<()> {
        if step.kind == StepKind::Delay {
            return self.pause(Duration::from_millis(step.delay_ms as u64));
        }
        self.check()?;
        let guard = StepGuard {
            stop: self.stop.clone(),
            revoked: StopToken::default(),
            allowed: self.allowed.clone(),
            run_deadline: self.deadline,
            step_deadline: Tick::now() + Duration::from_secs(step.timeout_seconds as u64),
            wait_only: step.kind == StepKind::WaitForWindow,
            allow_locked: self.request.allow_locked(),
        };
        let _abort = RevokeOnExit(guard.revoked.clone());
        let (tx, rx) = mpsc::sync_channel(1);
        let native = guard.clone();
        let desktop = self.desktop.clone();
        let step = step.clone();
        let lease = self.lease.clone();
        thread::Builder::new()
            .name("tt-automation-step".into())
            .spawn(move || {
                // Keep a second live job out while a blocking OS request unwinds.
                let result = native
                    .check()
                    .and_then(|()| desktop.execute(&step, &native));
                drop(lease);
                let _ = tx.send(result);
            })
            .map_err(|_| Fault::new("StepFailed"))?;
        let mut next = Tick::now() + CHECK_INTERVAL;
        loop {
            guard.check()?;
            if Tick::now() >= next {
                guard.verify()?;
                next = Tick::now() + CHECK_INTERVAL;
            }
            match rx.recv_timeout(STOP_POLL) {
                Ok(result) => {
                    guard.check()?;
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Fault::uncertain("StepFailed"));
                }
            }
        }
    }
}

struct SessionWait {
    accumulated: Duration,
    start: Option<Tick>,
    limit: Duration,
}

impl SessionWait {
    fn new(seconds: i32) -> Self {
        Self {
            accumulated: Duration::ZERO,
            start: None,
            limit: Duration::from_secs(seconds as u64),
        }
    }

    fn begin(&mut self) {
        self.start.get_or_insert_with(Tick::now);
    }

    fn expired(&self) -> bool {
        self.start
            .is_some_and(|start| self.accumulated + start.elapsed() >= self.limit)
    }

    fn resume(&mut self) {
        if let Some(start) = self.start.take() {
            self.accumulated += start.elapsed();
        }
    }
}
