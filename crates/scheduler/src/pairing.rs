//! A draft warning is advisory. It is never used to authorize a retry.
//! At dispatch we require exact current consent, an uninterrupted sequence
//! and fresh evidence from the originating Windows session.
use anyhow::Result;
use chrono::TimeDelta;
use uuid::Uuid;

use crate::calendar::occurs_at;
use crate::{
    Instant, PowerAction, Recurrence, RunOutcome, RunRecord, Schedule, Scheduler, WakeCheck,
    WakeSlot,
};

pub const ON_TIME_WAKE_DETAIL: &str = "Woke the computer on schedule";
pub const ALREADY_AWAKE_DETAIL: &str = "The computer was already awake";

fn follows(at: Instant, target: Instant) -> bool {
    at < target && target - at < TimeDelta::days(1)
}

impl Scheduler {
    pub fn follows_wake(&self, draft: &Schedule) -> Result<bool> {
        if !draft.action.is_shutdown_or_restart() {
            return Ok(false);
        }
        let target = draft.with_enabled(true);
        let now = self.now();
        let others = self
            .all()?
            .into_iter()
            .filter(|s| s.enabled && s.id != target.id)
            .collect::<Vec<_>>();
        for source in others.iter().filter(|s| s.action == PowerAction::Wake) {
            if target.recurrence.is_once() {
                let Some(due) = self.next(&target, now) else {
                    return Ok(false);
                };
                if let Some(at) = self.next(source, due - TimeDelta::days(1))
                    && self.consecutive(source.id, at, due, &others, None, false)
                {
                    return Ok(true);
                }
            } else if source.recurrence.is_once() {
                if let Some(at) = self.next(source, now - TimeDelta::days(1))
                    && let Some(due) = self.next(&target, at)
                    && due > now
                    && self.consecutive(source.id, at, due, &others, None, false)
                {
                    return Ok(true);
                }
            } else {
                // A one-time interruption may affect a single week, but not
                // all later occurrences of an opted-in repeating pair.
                for &day in &source.recurrence.days {
                    let day_plan = Schedule {
                        recurrence: Recurrence::weekly([day]),
                        ..source.clone()
                    };
                    if let Some(at) = self.next(&day_plan, now)
                        && let Some(due) = self.next(&target, at)
                        && self.consecutive(source.id, at, due, &others, None, true)
                    {
                        return Ok(true);
                    }
                }
            }
        }
        // A one-off wake can already have disabled itself when the user adds
        // a following shutdown.
        let Some(due) = self.next(&target, now) else {
            return Ok(false);
        };
        self.confirmed_predecessor(&target, due, None, None)
    }

    fn consecutive(
        &self,
        wake: Uuid,
        at: Instant,
        due: Instant,
        others: &[Schedule],
        next_id: Option<Uuid>,
        weekly: bool,
    ) -> bool {
        follows(at, due)
            && !others.iter().any(|s| {
                s.id != wake
                    && Some(s.id) != next_id
                    && !(weekly && s.recurrence.is_once())
                    && self
                        .next(s, at - TimeDelta::nanoseconds(100))
                        .is_some_and(|other| other <= due)
            })
    }

    fn confirmed_predecessor(
        &self,
        target: &Schedule,
        due: Instant,
        current: Option<Uuid>,
        verify: Option<&dyn Fn(WakeSlot) -> WakeCheck>,
    ) -> Result<bool> {
        let mut history = self.history()?;
        history.retain(|row| {
            Some(row.id) != current
                && !(row.schedule_id == target.id && row.outcome == RunOutcome::Postponed)
        });
        history.sort_by_key(|row| std::cmp::Reverse(row.when()));
        let others = self
            .all()?
            .into_iter()
            .filter(|s| s.id != target.id)
            .collect::<Vec<_>>();
        let floor = self.activation()?;
        let mut next = due;
        let mut next_id = target.id;
        for row in history {
            let Some(at) = row.scheduled_for else {
                return Ok(false);
            };
            if row.action != PowerAction::Wake
                || !matches!(row.outcome, RunOutcome::Done | RunOutcome::WakeUnconfirmed)
                || !follows(at, due)
                || at >= next
                || floor.is_some_and(|f| at < f)
            {
                return Ok(false);
            }
            let Some(source) = others.iter().find(|s| s.id == row.schedule_id) else {
                return Ok(false);
            };
            if source.action != PowerAction::Wake
                || (!source.enabled && !source.recurrence.is_once())
                || !occurs_at(&source.with_enabled(true), at, &*self.core.clock)
                || !self.consecutive(source.id, at, next, &others, Some(next_id), false)
            {
                return Ok(false);
            }
            let observed = verify.map(|check| {
                check(WakeSlot {
                    id: source.id,
                    due: at,
                })
            });
            if row.outcome == RunOutcome::WakeUnconfirmed {
                if observed == Some(WakeCheck::WokeOnSchedule) {
                    return Ok(true);
                }
                if observed != Some(WakeCheck::AlreadyAwake) {
                    return Ok(false);
                }
            } else if row.detail.as_deref() == Some(ON_TIME_WAKE_DETAIL) {
                return Ok(matches!(observed, None | Some(WakeCheck::WokeOnSchedule)));
            } else if row.detail.as_deref() != Some(ALREADY_AWAKE_DETAIL)
                || !matches!(observed, None | Some(WakeCheck::AlreadyAwake))
            {
                return Ok(false);
            }
            next = at;
            next_id = source.id;
        }
        Ok(false)
    }

    pub(crate) fn retry_authorized(&self, plan: &Schedule, record: &RunRecord) -> Result<bool> {
        let Some(due) = record.scheduled_for else {
            return Ok(false);
        };
        if !plan.allows_locked_retry()
            || record.action != plan.action
            || record.schedule_id != plan.id
            || record.outcome != RunOutcome::Done
            || !self.real()
        {
            return Ok(false);
        }
        let sign_in = self.core.platform.sign_in();
        let Some(evidence) = self.core.platform.latest_resume(true)? else {
            return Ok(false);
        };
        if evidence
            .facts
            .is_none_or(|facts| facts.interval.resumed > self.now() + TimeDelta::seconds(5))
        {
            return Ok(false);
        }
        let _edit = self.edit(plan.id)?;
        let expected = plan.with_enabled(!plan.recurrence.is_once());
        let verify = |slot| evidence.prior_wake(slot, sign_in);
        Ok(self.registered_for_dispatch(plan, None)?
            && self.current(&expected)?
            && self.confirmed_predecessor(plan, due, Some(record.id), Some(&verify))?)
    }
}
