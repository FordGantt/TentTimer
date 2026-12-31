//! Reconcile the persisted calendar with Windows without replaying power
//! requests. A bounded grace period permits one verified wake helper only.
use anyhow::Result;
use chrono::TimeDelta;
use serde::Deserialize;
use tt_store::{lock, read_json, write_json};

use crate::calendar::{from_unix, occurs_at};
use crate::service::Checkpoint;
use crate::{
    EARLY_LIMIT, Instant, LATE_LIMIT, PowerAction, RESUME_GRACE, RecoveryReport, RegistrationState,
    RunOutcome, RunRecord, Schedule, ScheduleRegistration, ScheduleTrigger, Scheduler,
    SleepInterval, WakeSlot,
};

const DISPATCH_GRACE: TimeDelta = TimeDelta::seconds(25);
const MAX_GAP: TimeDelta = TimeDelta::days(31);

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Activation {
    not_before: Instant,
}

impl Scheduler {
    pub(crate) fn activation(&self) -> Result<Option<Instant>> {
        Ok(read_json::<Activation>(&self.core.dir.join("activation.json"))?.map(|v| v.not_before))
    }

    pub(crate) fn next_allowed(
        &self,
        plan: &Schedule,
        after: Instant,
        floor: Option<Instant>,
    ) -> Option<Instant> {
        // NotBefore is inclusive, whereas next() is strictly after its bound.
        let after = floor
            .and_then(|f| f.checked_sub_signed(TimeDelta::nanoseconds(1)))
            .map_or(after, |limit| after.max(limit));
        self.next(plan, after)
    }

    pub(crate) fn expected(&self, plan: &Schedule, state: Option<&Checkpoint>) -> Option<Instant> {
        if let Some(at) = state.and_then(|s| s.postponed_to) {
            return Some(at);
        }
        // A calendar follows wall-clock time in a new zone. An explicit
        // postponement is an elapsed duration, so its absolute time wins.
        if let Some(date) = plan
            .recurrence
            .date
            .or_else(|| state?.expected.map(|t| t.date_naive()))
        {
            return self.core.clock.resolve(date.and_time(plan.time));
        }
        state
            .filter(|s| s.last_due > 0)
            .and_then(|s| from_unix(s.last_due))
            .and_then(|at| self.next(plan, at))
    }

    pub(crate) fn can_dispatch(&self, plan: &Schedule, at: Instant) -> Result<bool> {
        if !plan.enabled
            || !self.current(plan)?
            || self.activation()?.is_some_and(|floor| at < floor)
        {
            return Ok(false);
        }
        let state = self.state(plan)?;
        Ok(state.as_ref().is_none_or(|s| s.last_due < at.timestamp())
            && self
                .expected(plan, state.as_ref())
                .is_none_or(|next| at.timestamp() >= next.timestamp()))
    }

    pub(crate) fn resolve_trigger(
        &self,
        plan: &Schedule,
        t: &ScheduleTrigger,
    ) -> Result<Option<Instant>> {
        let Some(at) = t.latest(plan, self.now() + EARLY_LIMIT, &*self.core.clock) else {
            return Ok(None);
        };
        let retry = plan.action != PowerAction::Wake
            && self
                .state(plan)?
                .and_then(|s| s.postponed_to)
                .is_some_and(|v| v.timestamp() == at.timestamp());
        if !(retry || occurs_at(plan, at, &*self.core.clock)) || !self.can_dispatch(plan, at)? {
            return Ok(None);
        }
        Ok(Some(at))
    }

    /// Correct an ambiguous wake only with matching, recent proof of sleep at
    /// its scheduled time. A deleted row can never be resurrected here.
    pub fn correct_late_wake_history(&self, interval: SleepInterval) -> Result<usize> {
        let now = self.now();
        if !interval.recent(now) {
            return Ok(0);
        }
        let path = self.history_path();
        let _write = lock(&path)?;
        let mut records = self.history()?;
        let mut count = 0;
        for row in &mut records {
            let Some(due) = row.scheduled_for else {
                continue;
            };
            if row.action != PowerAction::Wake
                || !matches!(row.outcome, RunOutcome::Done | RunOutcome::WakeUnconfirmed)
                || !matches!(
                    row.detail.as_deref(),
                    Some(
                        "The computer was already awake"
                            | "Something else woke the computer"
                            | "Could not confirm what woke the computer"
                    )
                )
                || !interval.missed(due)
                || row.ran_at < interval.resumed - EARLY_LIMIT
                || row.ran_at - due > LATE_LIMIT
                || row.ran_at > now
            {
                continue;
            }
            row.outcome = RunOutcome::SkippedLate;
            row.initial_wake_detail = row.detail.replace("ResumedLate".into());
            count += 1;
        }
        if count > 0 {
            write_json(&path, &records)?;
        }
        drop(_write);
        if count > 0 {
            self.log(format!(
                "Recovery: corrected={count} resume={} evidence=asleep-at-due,resumed-late",
                interval.resumed
            ));
        }
        Ok(count)
    }

    pub fn is_next_wake(&self, target: WakeSlot) -> Result<bool> {
        let now = self.now();
        let floor = self.activation()?;
        let mut found = false;
        for plan in self.all()? {
            if plan.action != PowerAction::Wake {
                continue;
            }
            let Some(at) = self.next_allowed(&plan, now, floor) else {
                continue;
            };
            if at < target.due {
                return Ok(false);
            }
            found |= plan.id == target.id && at == target.due;
        }
        Ok(found)
    }

    pub(crate) fn prior_gaps(&self, plan: &Schedule, current: Instant) -> Result<()> {
        let state = self.state(plan)?;
        let Some(first) = self
            .expected(plan, state.as_ref())
            .filter(|&at| at < current)
        else {
            return Ok(());
        };
        let now = self.now();
        let floor = self.activation()?;
        let mut at = if first < now - MAX_GAP || floor.is_some_and(|v| first < v) {
            self.next_allowed(plan, now - MAX_GAP, floor)
        } else {
            Some(first)
        };
        while let Some(missed) = at.filter(|&v| v < current && now - v > LATE_LIMIT) {
            if state
                .as_ref()
                .is_none_or(|s| s.last_due < missed.timestamp())
            {
                self.record_miss(plan, missed, now, false)?;
            }
            at = self.next(plan, missed);
        }
        Ok(())
    }

    fn record_miss(
        &self,
        plan: &Schedule,
        at: Instant,
        detected: Instant,
        late_resume: bool,
    ) -> Result<()> {
        // Already under the plan lease. A crash after appending history and
        // before checkpointing must not produce two "missed" rows on restart.
        {
            let _write = lock(&self.history_path())?;
            if !self
                .history()?
                .iter()
                .any(|r| r.schedule_id == plan.id && r.scheduled_for == Some(at))
            {
                let mut row = RunRecord::new(plan, at, detected);
                row.outcome = RunOutcome::SkippedLate;
                row.detail = Some(
                    if late_resume {
                        "ResumedLate"
                    } else {
                        "MissedTrigger"
                    }
                    .into(),
                );
                self.record(&row, false)?;
            }
        }
        if plan.recurrence.is_once() {
            self.replace(&plan.with_enabled(false))?;
        }
        self.checkpoint(plan, at)?;
        self.log(format!(
            "Recovery: missed id={} action={:?} due={} detected={} lateSeconds={}",
            plan.id.simple(),
            plan.action,
            self.local(at),
            self.local(detected),
            (detected - at).num_seconds()
        ));
        Ok(())
    }

    /// A direct call is passive with respect to power and wake helper launches.
    /// Only an active, non-simulated monitor may request a wake fallback.
    pub fn reconcile(&self, reason: &str) -> Result<RecoveryReport> {
        self.recover(reason, false, false, &mut || None)
    }

    pub(crate) fn recover(
        &self,
        reason: &str,
        wake_only: bool,
        retry: bool,
        sleep: &mut dyn FnMut() -> Option<SleepInterval>,
    ) -> Result<RecoveryReport> {
        let floor = self.activation()?;
        let mut report = RecoveryReport::default();
        for plan in self.all()? {
            if !plan.enabled || (wake_only && plan.action != PowerAction::Wake) {
                continue;
            }
            let mut check = || -> Result<()> {
                let _edit = self.edit(plan.id)?;
                if !self.current(&plan)? {
                    return Ok(());
                }
                report.checked += 1;
                let os = self.inspect_for_recovery(&plan)?;
                if !self.current(&plan)? {
                    return Ok(());
                }
                let mut recovery = Recovery {
                    service: self,
                    reason,
                    report: &mut report,
                    can_retry: retry,
                    sleep,
                    floor,
                };
                recovery.one(&plan, os)
            };
            if let Err(error) = check() {
                report.failed += 1;
                report.review(self.now() + TimeDelta::minutes(1));
                self.log(format!(
                    "Recovery: reason={reason} id={} action={:?} error={error}",
                    plan.id.simple(),
                    plan.action
                ));
            }
        }
        Ok(report)
    }
}

struct Recovery<'a> {
    service: &'a Scheduler,
    reason: &'a str,
    report: &'a mut RecoveryReport,
    can_retry: bool,
    sleep: &'a mut dyn FnMut() -> Option<SleepInterval>,
    floor: Option<Instant>,
}

impl Recovery<'_> {
    fn one(&mut self, plan: &Schedule, os: ScheduleRegistration) -> Result<()> {
        use RegistrationState::*;
        let service = self.service;
        let mut state = service.state(plan)?;
        let now = service.now();
        let summary = || {
            format!(
                "reason={} id={} action={:?} state={:?} next={:?} result={:?} issue={}",
                self.reason,
                plan.id.simple(),
                plan.action,
                os.state,
                os.next,
                os.last_result,
                os.problem.as_deref().unwrap_or("-")
            )
        };
        match os.state {
            Unknown | Disabled => {
                // A Windows-side pause is an explicit choice, not a missing task.
                if self.reason != "restore" || os.state != Disabled {
                    self.report.failed += 1;
                }
                self.report.review(now + TimeDelta::minutes(5));
                service.log(format!("Recovery: unverified {}", summary()));
                self.note_wake(plan, service.next_allowed(plan, now, self.floor), os.state);
                return Ok(());
            }
            Running => {
                self.report.review(now + TimeDelta::minutes(1));
                return Ok(());
            }
            _ => (),
        }

        let mut expected = service.expected(plan, state.as_ref()).or_else(|| {
            os.trigger
                .as_ref()
                .filter(|t| t.matches(plan))
                .map(|t| t.due)
        });
        if let Some(floor) = self.floor
            && expected.is_some_and(|at| at < floor)
        {
            // Old installations may carry both a postponed retry and a native
            // weekly anchor. Do not backfill a single slot from before import.
            if plan.recurrence.is_once() {
                if os.state != Missing {
                    service.unregister(plan)?;
                }
                service.replace(&plan.with_enabled(false))?;
                service.remove_state(plan.id)?;
                self.report.repaired += 1;
                return Ok(());
            }
            expected = service.next_allowed(plan, floor - TimeDelta::seconds(1), self.floor);
            state = Some(Checkpoint::new(
                plan,
                state.as_ref().map_or(0, |s| s.last_due),
                expected,
            ));
            service.save_state(plan, state.as_ref().unwrap())?;
        }

        if let Some(first) = expected.filter(|&first| {
            first <= now
                && state
                    .as_ref()
                    .is_none_or(|s| s.last_due < first.timestamp())
        }) {
            let mut at = if !plan.recurrence.is_once() && first < now - MAX_GAP {
                service
                    .next_allowed(plan, now - MAX_GAP, self.floor)
                    .unwrap_or(first)
            } else {
                first
            };
            while at <= now {
                let resumed_late = plan.action == PowerAction::Wake
                    && now - at > RESUME_GRACE
                    && (self.sleep)()
                        .is_some_and(|interval| interval.recent(now) && interval.missed(at));
                if !resumed_late && now - at <= LATE_LIMIT {
                    let probe_at = at + DISPATCH_GRACE;
                    if self.can_retry
                        && plan.action == PowerAction::Wake
                        && now >= probe_at
                        && os.state == Ready
                        && os
                            .trigger
                            .as_ref()
                            .is_some_and(|t| t.matches(plan) && t.due <= at)
                        && occurs_at(plan, at, &*service.core.clock)
                        && state.as_ref().and_then(|s| s.wake_retry) != Some(at.timestamp())
                        && service.can_dispatch(plan, at)?
                        && service.real()
                    {
                        let mut claim = Checkpoint::new(
                            plan,
                            state.as_ref().map_or(0, |s| s.last_due),
                            Some(service.local(at)),
                        );
                        claim.wake_retry = Some(at.timestamp());
                        service.save_state(plan, &claim)?;
                        service.log(format!(
                            "Recovery: wake retry due={} {}",
                            service.local(at),
                            summary()
                        ));
                        if service.real() {
                            service
                                .core
                                .platform
                                .submit_wake(&service.core.exe, plan, at)?;
                        }
                    }
                    self.report.review(if now < probe_at {
                        probe_at
                    } else {
                        at + LATE_LIMIT + TimeDelta::seconds(1)
                    });
                    return Ok(());
                }
                if state.as_ref().is_none_or(|s| s.last_due < at.timestamp()) {
                    service.record_miss(plan, at, now, resumed_late)?;
                    self.report.missed += 1;
                    if plan.action == PowerAction::Wake {
                        self.report.missed_wakes += 1;
                        self.report.last_missed_wake =
                            Some(self.report.last_missed_wake.map_or(at, |v| v.max(at)));
                    }
                    if plan.recurrence.is_once() {
                        return Ok(());
                    }
                }
                let Some(next) = service.next(plan, at).filter(|&v| v > at) else {
                    break;
                };
                at = next;
                state = service.state(plan)?;
            }
        }

        let pending = state
            .as_ref()
            .and_then(|s| s.postponed_to)
            .filter(|&t| t > now && self.floor.is_none_or(|f| t >= f));
        let after = state
            .as_ref()
            .and_then(|s| from_unix(s.last_due))
            .map_or(now, |v| now.max(v));
        let Some(future) = pending.or_else(|| service.next_allowed(plan, after, self.floor)) else {
            return Ok(());
        };
        self.report.review(future + DISPATCH_GRACE);
        if !os.covers(plan, future) {
            if future - service.now() <= EARLY_LIMIT && os.state != Missing {
                self.report.review(now + TimeDelta::seconds(30));
                self.note_wake(plan, Some(future), Incorrect);
                return Ok(());
            }
            let following = pending.and_then(|at| service.next(plan, at));
            service.register(plan, future, following, Some(os.state))?;
            let checked = service.inspect(plan)?;
            if !checked.covers(plan, future) {
                self.report.failed += 1;
                self.report.review(now + TimeDelta::minutes(1));
                service.log(format!(
                    "Recovery: verification failed expected={future} actual={:?} {}",
                    checked.next,
                    summary()
                ));
                self.note_wake(plan, Some(future), Incorrect);
                return Ok(());
            }
            self.report.repaired += 1;
            service.log(format!(
                "Recovery: repaired expected={future} {}",
                summary()
            ));
        }
        if pending.is_none() && state.is_none() {
            service.remember_expected(plan, future);
        }
        self.note_wake(plan, Some(future), Ready);
        Ok(())
    }

    fn note_wake(&mut self, plan: &Schedule, due: Option<Instant>, state: RegistrationState) {
        if plan.action == PowerAction::Wake
            && let Some(due) = due
            && self.report.next_wake.is_none_or(|slot| due < slot.due)
        {
            self.report.next_wake = Some(WakeSlot { id: plan.id, due });
            self.report.wake_state = Some(state);
        }
    }
}
