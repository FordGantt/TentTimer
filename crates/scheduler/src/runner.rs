use std::time::Duration;

use anyhow::{Result, bail, ensure};
use chrono::TimeDelta;
use tt_store::claim;

use crate::evidence::observe;
use crate::service::Checkpoint;
use crate::{
    ACTIVITY_CHANGED_DETAIL, ALREADY_AWAKE_DETAIL, AUTOMATIC_LIMIT_DETAIL, DEFAULT_POSTPONE,
    DecisionSource, DesktopState, EARLY_LIMIT, Effects, Instant, LATE_LIMIT,
    MAX_AUTOMATIC_POSTPONEMENTS, ON_TIME_WAKE_DETAIL, PostponeChoice, PostponeDecision,
    PowerAction, PowerReminder, RunOutcome, RunRecord, Schedule, ScheduleTrigger, Scheduler,
    WakeCheck, WakeSlot,
};

const PROMPT_OVERHEAD: TimeDelta = TimeDelta::seconds(5);
const MACHINE_LOCKED: i32 = 1271;

struct Activity<'a> {
    service: &'a Scheduler,
    plan: &'a Schedule,
    due: Instant,
    protect: bool,
    threshold: Duration,
    prior: DesktopState,
}

impl Activity<'_> {
    fn read(&mut self, phase: &str, explicit: bool) -> (DesktopState, Option<Duration>) {
        let platform = &self.service.core.platform;
        let state = platform.desktop();
        let query = self.protect && !explicit && state == DesktopState::Ready;
        // A confirmed lock is independent of synthetic input and idle-query failures.
        let idle = if query { platform.idle() } else { None };
        let seconds = match (query, idle) {
            (true, Some(d)) => d.as_secs().to_string(),
            (true, None) => "unavailable".to_owned(),
            _ => "skipped".to_owned(),
        };
        if phase != "submit" {
            self.service.log(format!(
            "Power check id={} action={:?} due={} phase={phase} session={state:?} protection={} idleSeconds={seconds} thresholdSeconds={}",
            self.plan.id.simple(), self.plan.action, self.due, self.protect, self.threshold.as_secs()));
        }
        self.prior = state;
        (state, idle)
    }

    fn block_reason(
        &mut self,
        phase: &str,
        decision: Option<PostponeDecision>,
    ) -> Option<DecisionSource> {
        let locked = self.prior == DesktopState::Locked;
        let explicit = decision.is_some_and(|d| {
            d.source == DecisionSource::User && d.choice == PostponeChoice::Proceed
        });
        let (state, idle) = self.read(phase, explicit);
        if !matches!(state, DesktopState::Ready | DesktopState::Locked) {
            return Some(DecisionSource::SessionUnavailable);
        }
        if explicit || state == DesktopState::Locked {
            return None;
        }
        if locked {
            return Some(DecisionSource::Unlocked);
        }
        if !self.protect {
            return None;
        }
        match idle {
            None => Some(DecisionSource::IdleUnavailable),
            Some(duration) if duration < self.threshold => Some(DecisionSource::InputResumed),
            _ => None,
        }
    }
}

impl Scheduler {
    /// Run one validated Windows invocation. False means the saved plan no
    /// longer exists or is paused. Stale, early or duplicate stamps have no
    /// effect. No un-stamped entry point can authorize a power action.
    pub fn run(&self, trigger: ScheduleTrigger, effects: &dyn Effects) -> Result<bool> {
        let id = trigger.schedule_id;
        let Some(plan) = self.find(id)?.filter(|s| s.enabled) else {
            self.log(format!("Run {id}: no enabled schedule"));
            return Ok(false);
        };
        let started = self.now();
        let Some(at) = self.resolve_trigger(&plan, &trigger)? else {
            self.log(format!(
                "Run {id}: ignored early, repeated or obsolete trigger"
            ));
            return Ok(true);
        };
        if !self.registered_for_dispatch(&plan, Some(at))? {
            self.log(format!(
                "Run {id}: ignored an inactive or superseded registration"
            ));
            return Ok(true);
        }
        // The occurrence claim is deliberately separate from the edit lease.
        // An open prompt must not block pausing, deleting or revising a plan.
        let _presenter = if plan.action == PowerAction::Wake {
            None
        } else {
            let key = self
                .core
                .dir
                .join(format!("power-{}-{:X}", id.simple(), at.timestamp()));
            let Some(guard) = claim(&key)? else {
                self.log(format!("Run {id}: occurrence already in progress"));
                return Ok(true);
            };
            Some(guard)
        };
        let settings = self.settings()?;
        let mut record = RunRecord::new(&plan, at, started);
        let mut late = self.now() - at > LATE_LIMIT;
        let power = plan.action.is_shutdown_or_restart();
        let mut guard = Activity {
            service: self,
            plan: &plan,
            due: at,
            protect: settings.pause_for_active_use,
            threshold: Duration::from_secs(u64::from(settings.idle_threshold_seconds)),
            prior: DesktopState::Unavailable,
        };
        let mut decision = None;
        let mut automatic = 0;
        let mut allowed = TimeDelta::zero();

        if !late && plan.action != PowerAction::Wake {
            let active = if power {
                automatic = self
                    .state(&plan)?
                    .filter(|state| {
                        state
                            .postponed_to
                            .is_some_and(|due| due.timestamp() == at.timestamp())
                    })
                    .map_or(0, |state| {
                        state
                            .automatic_postponements
                            .min(MAX_AUTOMATIC_POSTPONEMENTS)
                    });
                let (state, idle) = guard.read("start", false);
                if !matches!(state, DesktopState::Locked | DesktopState::Ready) {
                    decision = Some(PostponeDecision::defer(DecisionSource::SessionUnavailable));
                }
                guard.protect
                    && state == DesktopState::Ready
                    && idle.is_none_or(|d| d < guard.threshold)
            } else {
                guard.protect && self.core.platform.idle().unwrap_or_default() < guard.threshold
            };
            if decision.is_none()
                && let Some(mut reminder) =
                    PowerReminder::for_action(plan.action, active, settings.reminder_seconds)
            {
                if !self.can_dispatch(&plan, at)? {
                    return Ok(true);
                }
                reminder.at_automatic_limit = automatic >= MAX_AUTOMATIC_POSTPONEMENTS;
                reminder.dry_run = settings.dry_run;
                allowed = TimeDelta::from_std(reminder.duration)?;
                let answer = match effects.ask(&plan, at, reminder) {
                    Ok(answer) if answer.source == DecisionSource::User => answer,
                    Ok(answer) if answer.choice != PostponeChoice::Proceed => answer,
                    Ok(answer) if answer.source == DecisionSource::Timeout => {
                        reminder.on_timeout(false)
                    }
                    _ => PostponeDecision::defer(DecisionSource::PromptFailure),
                };
                self.log(format!("Activity prompt id={} action={:?} due={at} active={} seconds={} choice={:?} source={:?}",
                    id.simple(), plan.action, active, reminder.duration.as_secs(), answer.choice, answer.source));
                decision = Some(answer);
            }
        }

        {
            let _edit = self.edit(id)?;
            if !self.can_dispatch(&plan, at)?
                || self.now() < at - EARLY_LIMIT
                || !self.registered_for_dispatch(&plan, Some(at))?
            {
                self.log(format!("Run {id}: schedule changed or already handled"));
                return Ok(true);
            }
            let fresh = self.settings()?;
            if trigger.weekly {
                self.prior_gaps(&plan, at)?;
            }
            let now = self.now();
            late |= now - at > LATE_LIMIT
                && (decision.is_none() || now - started > allowed + PROMPT_OVERHEAD);
            // An explicit click is itself input. Only an unattended proceed
            // must be converted to a deferral on unlock or resumed activity.
            if !late
                && power
                && decision.is_some_and(|d| d.choice == PostponeChoice::Proceed)
                && let Some(reason) = guard.block_reason("after-prompt", decision)
            {
                decision = Some(PostponeDecision::defer(reason));
            }

            if !late
                && let Some(answer) = decision
                && answer.choice == PostponeChoice::Postpone
            {
                let counted = power && answer.source != DecisionSource::User;
                if !counted || automatic < MAX_AUTOMATIC_POSTPONEMENTS {
                    let count = if counted { automatic + 1 } else { 0 };
                    self.postpone(&plan, at, answer, count, &mut record)
                        .inspect_err(|error| {
                            // Keep the v1 diagnostic context without logging
                            // arbitrary task XML, application names or paths.
                            let code = error
                                .downcast_ref::<windows::core::Error>()
                                .map(|e| format!("HRESULT({:#010X})", e.code().0))
                                .or_else(|| {
                                    error.downcast_ref::<std::io::Error>()
                                        .map(|e| format!("{:?}({:?})", e.kind(), e.raw_os_error()))
                                })
                                .unwrap_or_else(|| "unavailable".into());
                            self.log(format!("Postpone failed id={} action={:?} due={at} source={:?} automatic={count} code={code}",
                                id.simple(), plan.action, answer.source));
                        })?;
                    return Ok(true);
                }
                self.log(format!("Power skip id={} action={:?} due={at} reason=AutomaticLimit source={:?} automatic={automatic}",
                    id.simple(), plan.action, answer.source));
                decision = Some(PostponeDecision {
                    choice: PostponeChoice::CancelledForToday,
                    postpone_by: None,
                    source: DecisionSource::AutomaticLimit,
                });
            }

            // Commit the occurrence before any user-visible effect. The native
            // weekly calendar survives the process and need not be replaced.
            if plan.recurrence.is_once() {
                self.replace(&plan.with_enabled(false))?;
            } else if !trigger.weekly
                && let Some(next) = self.next(&plan, now.max(at))
                && let Err(error) = self.register(&plan, next, None, None)
            {
                self.log(format!(
                    "Run {id}: could not re-arm recurring calendar: {error}"
                ));
            }
            self.checkpoint(&plan, at)?;
            if let Some(answer) = decision.filter(|d| d.choice == PostponeChoice::CancelledForToday)
            {
                record.outcome = RunOutcome::CancelledForToday;
                if answer.source == DecisionSource::AutomaticLimit {
                    record.detail = Some(AUTOMATIC_LIMIT_DETAIL.to_owned());
                }
                self.record(&record, false)?;
                return Ok(true);
            }
            if late {
                record.outcome = RunOutcome::SkippedLate;
                self.log(format!(
                    "Skipping {id}: due={at} detected={now} lateSeconds={}",
                    (now - at).num_seconds()
                ));
                self.record(&record, false)?;
                return Ok(true);
            }

            // Simulation wins if it was selected either before or during the prompt.
            if settings.dry_run || fresh.dry_run {
                record.outcome = RunOutcome::DryRun;
            }
            if plan.action != PowerAction::Wake {
                self.record(&record, false)?;
            }
        }

        let completed = if power {
            match effects.before_power(&plan, &record) {
                Ok(callback) => callback,
                Err(_) => {
                    self.log("Application audit unavailable");
                    None
                }
            }
        } else {
            None
        };

        let mut dispatch = || -> Result<bool> {
            let simulated = record.outcome == RunOutcome::DryRun;
            if power && !simulated {
                self.log(format!("Preparing {:?}", plan.action));
                let live = self.settings()?;
                if live.pause_for_active_use {
                    let threshold = Duration::from_secs(u64::from(live.idle_threshold_seconds));
                    guard.threshold = if guard.protect {
                        threshold.max(guard.threshold)
                    } else {
                        threshold
                    };
                    guard.protect = true;
                }
            }
            if power && let Some(reason) = guard.block_reason("dispatch", decision) {
                self.log(format!(
                    "Power skip id={} action={:?} due={at} reason={reason:?}",
                    id.simple(),
                    plan.action
                ));
                return Ok(false);
            }
            // An application scan, a session transition or another process can
            // change authorization after the provisional history write.
            if !self.action_current(&plan, at, allowed, simulated)? {
                return Ok(false);
            }
            match plan.action {
                PowerAction::Shutdown | PowerAction::Restart => {
                    if simulated {
                        self.log(format!("[dry-run] would request {:?}", plan.action));
                    } else {
                        // No disk write between the last desktop check and
                        // submission. An unlock while logging also cancels it.
                        if let Some(reason) = guard.block_reason("submit", decision) {
                            self.log(format!("Power skipped at submission ({reason:?})"));
                            return Ok(false);
                        }
                        if !self.timely(at, allowed) {
                            return Ok(false);
                        }
                        self.request_power(&plan, &record, at, allowed)?;
                    }
                }
                PowerAction::Sleep => {
                    if simulated {
                        self.log("[dry-run] would sleep");
                    } else {
                        self.sleep_checked(false, || {
                            self.action_current(&plan, at, allowed, false)
                        })?;
                    }
                }
                PowerAction::Wake => self.run_wake(&plan, at, &mut record, effects)?,
            }
            Ok(true)
        };
        let result = dispatch();
        if let Some(callback) = completed {
            callback(matches!(result, Ok(true)));
        }
        match result {
            Ok(true) => (),
            Ok(false) => {
                record.outcome = RunOutcome::CancelledForToday;
                record.detail = Some(ACTIVITY_CHANGED_DETAIL.into());
                self.record(&record, plan.action != PowerAction::Wake)?;
            }
            Err(error) => {
                record.outcome = RunOutcome::Failed;
                record.detail = Some(error.to_string());
                self.record(&record, plan.action != PowerAction::Wake)?;
                return Err(error);
            }
        }
        Ok(true)
    }

    fn timely(&self, at: Instant, allowed: TimeDelta) -> bool {
        let now = self.now();
        now >= at - EARLY_LIMIT && now - at <= LATE_LIMIT + allowed
    }

    fn action_current(
        &self,
        plan: &Schedule,
        at: Instant,
        allowed: TimeDelta,
        simulated: bool,
    ) -> Result<bool> {
        Ok(self.registered_for_dispatch(plan, None)?
            && self.current(&plan.with_enabled(!plan.recurrence.is_once()))?
            && self.activation()?.is_none_or(|floor| at >= floor)
            && (simulated || self.real())
            && self.timely(at, allowed))
    }

    fn postpone(
        &self,
        plan: &Schedule,
        occurrence: Instant,
        decision: PostponeDecision,
        count: u32,
        record: &mut RunRecord,
    ) -> Result<()> {
        let by = decision.postpone_by.unwrap_or(DEFAULT_POSTPONE);
        ensure!((1..=3600).contains(&by.as_secs()), "invalid postponement");
        let retry = self.now() + TimeDelta::from_std(by)?;
        let following = self.next(plan, retry);
        let change = self.register(plan, retry, following, None)?;
        let mut state = Checkpoint::new(plan, occurrence.timestamp(), None);
        state.postponed_to = Some(retry);
        state.automatic_postponements = count;
        change.persist(self, || self.save_state(plan, &state))?;
        self.log(format!("Postpone id={} action={:?} due={occurrence} source={:?} automatic={count} next={retry}",
                         plan.id.simple(), plan.action, decision.source));
        record.outcome = RunOutcome::Postponed;
        record.detail = Some(if by.as_secs() == 3600 {
            "Postponed 1h".into()
        } else {
            format!("Postponed {}m", by.as_secs() / 60)
        });
        self.record(record, false)?;
        self.refresh();
        Ok(())
    }

    fn request_power(
        &self,
        plan: &Schedule,
        record: &RunRecord,
        at: Instant,
        allowed: TimeDelta,
    ) -> Result<()> {
        let restart = plan.action == PowerAction::Restart;
        let name = if restart { "restart" } else { "shutdown" };
        let mut code = self.core.platform.power(restart)?;
        if code == 0 {
            return Ok(());
        }
        self.log(format!("Windows rejected {name}: {code}"));
        if code == MACHINE_LOCKED
            && plan.allows_locked_retry()
            && self.timely(at, allowed)
            && self.retry_authorized(plan, record).unwrap_or(false)
            && self.real()
            && self.timely(at, allowed)
            && self.core.platform.desktop() == DesktopState::Locked
        {
            code = self.core.platform.retry_locked(restart)?;
            if code == 0 {
                self.log(format!(
                    "Windows accepted the locked-session {name} request"
                ));
                return Ok(());
            }
            self.log(format!("Locked-session {name} rejected: {code}"));
        } else if code == MACHINE_LOCKED {
            let reason = if plan.allows_locked_retry() {
                "session, wake evidence or authorization no longer valid"
            } else {
                "no permission for this schedule"
            };
            self.log(format!("Locked {name} retry skipped: {reason}"));
        }
        if code == MACHINE_LOCKED {
            bail!(crate::LOCKED_REQUEST_DETAIL);
        }
        bail!("{} ({code})", std::io::Error::from_raw_os_error(code))
    }

    fn run_wake(
        &self,
        plan: &Schedule,
        due: Instant,
        record: &mut RunRecord,
        effects: &dyn Effects,
    ) -> Result<()> {
        let slot = WakeSlot { id: plan.id, due };
        let platform = &self.core.platform;
        let read = || {
            observe(
                slot,
                self.now(),
                || platform.latest_resume(true),
                |d| platform.wait(d),
            )
            .unwrap_or_else(|_| {
                self.log("Wake check unavailable");
                WakeCheck::Unknown
            })
        };
        let mut check = read();
        let simulated = record.outcome == RunOutcome::DryRun;
        if !simulated
            && plan.wake_preset_id.is_some()
            && !matches!(check, WakeCheck::WokeOnSchedule | WakeCheck::ResumedLate)
            && effects
                .wait_for_wake_evidence(plan, record)
                .unwrap_or(false)
        {
            for _ in 0..3 {
                platform.wait(Duration::from_secs(1));
                if !self.action_current(plan, due, TimeDelta::zero(), false)? {
                    break;
                }
                check = read();
                if matches!(check, WakeCheck::WokeOnSchedule | WakeCheck::ResumedLate) {
                    break;
                }
            }
        }
        self.log(format!("Wake check id={}: {check:?}", plan.id.simple()));
        if !simulated && (check == WakeCheck::ResumedLate || !self.timely(due, TimeDelta::zero())) {
            record.outcome = RunOutcome::SkippedLate;
            if check == WakeCheck::ResumedLate {
                record.detail = Some("ResumedLate".into());
            }
            return self.record(record, false);
        }
        if !self.action_current(plan, due, TimeDelta::zero(), simulated)? {
            record.outcome = RunOutcome::CancelledForToday;
            return self.record(record, false);
        }
        if simulated {
            self.log("[dry-run] would turn the display on");
        } else if !platform.display()? {
            // A best-effort display broadcast says nothing about which
            // device or task woke Windows. Keep the independent observation.
            self.log("Windows did not accept the display-on broadcast");
        }
        if check == WakeCheck::Unknown && !simulated {
            record.outcome = RunOutcome::WakeUnconfirmed;
        }
        record.detail = Some(
            match check {
                WakeCheck::WokeOnSchedule => ON_TIME_WAKE_DETAIL,
                WakeCheck::AlreadyAwake => ALREADY_AWAKE_DETAIL,
                WakeCheck::OtherWakeSource => "Something else woke the computer",
                _ => "Could not confirm what woke the computer",
            }
            .into(),
        );
        self.record(record, false)?;
        if plan.wake_preset_id.is_some() && effects.after_wake(plan, record, check).is_err() {
            self.log(format!("Automation unavailable for {}", plan.id));
        }
        Ok(())
    }
}
