//! The task edit lease is acquired before any list transaction. Never hold a
//! history or schedule list lease across an OS call or a user interaction.
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use tt_store::{Lease, Settings, check_plain, lock, read_json, write_json};
use uuid::Uuid;

use crate::calendar::{Clock, WallClock, calendar_stamp, from_unix, next};
use crate::monitor::MonitorState;
use crate::platform::{Isolated, Platform};
use crate::registration::Change;
use crate::{
    EntryKind, Instant, LATE_LIMIT, PowerAction, PowerCapabilities, RunRecord, Schedule,
    ScheduleEntry,
};

pub const HISTORY_LIMIT: usize = 500;

#[derive(Clone)]
pub struct Scheduler {
    pub(crate) core: Arc<Core>,
}

pub(crate) struct Core {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub platform: Arc<dyn Platform>,
    pub clock: Arc<dyn Clock>,
    pub isolated: bool,
    pub monitor: MonitorState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Checkpoint {
    pub plan: String,
    pub last_due: i64,
    pub postponed_to: Option<Instant>,
    pub expected: Option<Instant>,
    pub wake_retry: Option<i64>,
    #[serde(default)]
    pub automatic_postponements: u32,
}

impl Checkpoint {
    pub fn new(plan: &Schedule, last_due: i64, expected: Option<Instant>) -> Self {
        Self {
            plan: calendar_stamp(plan),
            last_due,
            expected,
            postponed_to: None,
            wake_retry: None,
            automatic_postponements: 0,
        }
    }
}

fn checkpoint_path(dir: &Path, id: Uuid) -> PathBuf {
    dir.join("schedules.json.runs")
        .join(format!("{}.json", id.simple()))
}

/// Check each owned occurrence record before migration changes any OS tasks.
/// Missing checkpoints are legitimate. A corrupt one must not be interpreted
/// as permission to replay a callback or discard a pending postponement.
pub fn validate_checkpoints(dir: &Path, plans: &[Schedule]) -> Result<()> {
    for plan in plans {
        read_json::<Checkpoint>(&checkpoint_path(dir, plan.id))
            .with_context(|| format!("Invalid schedule checkpoint for {}", plan.id))?;
    }
    Ok(())
}

pub(crate) fn validate_ids(plans: &[Schedule]) -> Result<()> {
    let mut seen = HashSet::new();
    ensure!(
        plans.iter().all(|s| !s.id.is_nil() && seen.insert(s.id)),
        "empty or duplicate schedule identifier"
    );
    Ok(())
}

impl Scheduler {
    pub fn new(data_dir: impl AsRef<Path>, exe: impl AsRef<Path>) -> Self {
        Self::with_platform(
            data_dir,
            exe,
            Arc::new(crate::native::Windows::default()),
            Arc::new(WallClock(Local)),
            false,
        )
    }

    /// Uses the supplied private profile but never registers OS tasks, arms a
    /// kernel timer, reads the system event log or submits a power request.
    pub fn isolated(data_dir: impl AsRef<Path>, exe: impl AsRef<Path>) -> Self {
        Self::with_platform(
            data_dir,
            exe,
            Arc::new(Isolated::default()),
            Arc::new(WallClock(Local)),
            true,
        )
    }

    pub(crate) fn with_platform(
        dir: impl AsRef<Path>,
        exe: impl AsRef<Path>,
        platform: Arc<dyn Platform>,
        clock: Arc<dyn Clock>,
        isolated: bool,
    ) -> Self {
        Self {
            core: Arc::new(Core {
                dir: dir.as_ref().to_owned(),
                exe: exe.as_ref().to_owned(),
                platform,
                clock,
                isolated,
                monitor: MonitorState::default(),
            }),
        }
    }

    pub fn now(&self) -> Instant {
        self.core.clock.now()
    }
    pub(crate) fn local(&self, at: Instant) -> Instant {
        self.core.clock.local(at)
    }
    pub fn capabilities(&self) -> PowerCapabilities {
        self.core.platform.capabilities()
    }
    pub(crate) fn log(&self, message: impl AsRef<str>) {
        tt_store::log(&self.core.dir, message.as_ref());
    }

    pub(crate) fn settings(&self) -> Result<Settings> {
        let mut settings = Settings::load(&self.core.dir)?;
        settings.dry_run |= self.core.isolated;
        Ok(settings)
    }

    pub(crate) fn real(&self) -> bool {
        !self.core.isolated && self.settings().is_ok_and(|s| !s.dry_run)
    }

    pub(crate) fn plans_path(&self) -> PathBuf {
        self.core.dir.join("schedules.json")
    }
    pub(crate) fn history_path(&self) -> PathBuf {
        self.core.dir.join("history.json")
    }

    fn checkpoint_file(&self, id: Uuid) -> PathBuf {
        checkpoint_path(&self.core.dir, id)
    }

    pub(crate) fn edit(&self, id: Uuid) -> Result<Lease> {
        lock(&self.checkpoint_file(id).with_extension("edit"))
    }

    pub(crate) fn state(&self, plan: &Schedule) -> Result<Option<Checkpoint>> {
        let item: Option<Checkpoint> = read_json(&self.checkpoint_file(plan.id))?;
        Ok(item.filter(|v| v.plan == calendar_stamp(plan)))
    }

    pub(crate) fn save_state(&self, plan: &Schedule, state: &Checkpoint) -> Result<()> {
        write_json(&self.checkpoint_file(plan.id), state)
    }

    pub(crate) fn remove_state(&self, id: Uuid) -> Result<()> {
        let file = self.checkpoint_file(id);
        let _lease = lock(&file)?;
        check_plain(&file)?;
        match fs::remove_file(file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub(crate) fn checkpoint(&self, plan: &Schedule, due: Instant) -> Result<()> {
        if plan.recurrence.is_once() {
            // The one-shot is already disabled in the schedule store.
            self.remove_state(plan.id)
        } else {
            self.save_state(
                plan,
                &Checkpoint::new(plan, due.timestamp(), self.next(plan, due)),
            )
        }
    }

    pub(crate) fn remember_expected(&self, plan: &Schedule, at: Instant) {
        if let Err(error) = self.save_state(plan, &Checkpoint::new(plan, 0, Some(at))) {
            self.log(format!(
                "Recovery: checkpoint failed id={} error={error}",
                plan.id.simple()
            ));
        }
    }

    pub fn all(&self) -> Result<Vec<Schedule>> {
        let plans: Vec<Schedule> = match read_json(&self.plans_path())? {
            Some(plans) => plans,
            None if self.core.dir.join("profile.json").try_exists()? => {
                bail!("Missing schedules.json in initialized profile")
            }
            None => Vec::new(),
        };
        validate_ids(&plans)?;
        Ok(plans)
    }

    pub fn history(&self) -> Result<Vec<RunRecord>> {
        Ok(read_json(&self.history_path())?.unwrap_or_default())
    }

    pub fn find(&self, id: Uuid) -> Result<Option<Schedule>> {
        Ok(self.all()?.into_iter().find(|s| s.id == id))
    }

    pub(crate) fn current(&self, plan: &Schedule) -> Result<bool> {
        Ok(self.find(plan.id)?.as_ref() == Some(plan))
    }

    pub(crate) fn next(&self, plan: &Schedule, after: Instant) -> Option<Instant> {
        next(plan, after, self.core.clock.as_ref())
    }

    pub fn next_run(&self, plan: &Schedule) -> Option<Instant> {
        self.next_allowed(plan, self.now(), self.activation().ok()?)
    }

    pub fn has_pending_wake(&self) -> Result<bool> {
        let now = self.now();
        let floor = self.activation()?;
        Ok(self
            .all()?
            .iter()
            .any(|s| s.action == PowerAction::Wake && self.next_allowed(s, now, floor).is_some()))
    }

    pub fn validate(&self, plan: &Schedule) -> Vec<&'static str> {
        let mut errors = vec![];
        if plan.name.trim().is_empty() {
            errors.push("GiveName");
        }
        if plan.recurrence.date.is_none() && plan.recurrence.days.is_empty() {
            errors.push("PickDay");
        } else if plan.recurrence.date.is_some()
            && self.next_run(&plan.with_enabled(true)).is_none()
        {
            errors.push("PastTime");
        }
        if plan.id.is_nil()
            || plan.recurrence.days.iter().any(|&d| d >= 7)
            || plan.time.nanosecond() >= 1_000_000_000
            || plan.time.nanosecond() % 100 != 0
            || plan
                .recurrence
                .date
                .is_some_and(|d| !(1..=9999).contains(&d.year()))
            || (plan.wake_preset_id.is_some() && plan.action != PowerAction::Wake)
            || plan.wake_preset_id.is_some_and(|id| id.is_nil())
            || (plan.locked_retry_for.is_some() && !plan.allows_locked_retry())
        {
            errors.push("ScheduleReview");
        }
        errors
    }

    pub fn save(&self, plan: &Schedule) -> Result<()> {
        let _edit = self.edit(plan.id)?;
        self.save_current(plan, self.find(plan.id)?.as_ref(), false)
    }

    pub fn set_enabled(&self, id: Uuid, enabled: bool) -> Result<()> {
        let _edit = self.edit(id)?;
        let plan = self.find(id)?.context("MissingSchedule")?;
        let outstanding = plan.recurrence.is_once()
            && self
                .state(&plan)?
                .and_then(|s| s.postponed_to)
                .is_some_and(|at| at > self.now() || (!enabled && at >= self.now() - LATE_LIMIT));
        self.save_current(&plan.with_enabled(enabled), Some(&plan), outstanding)
    }

    fn save_current(
        &self,
        plan: &Schedule,
        previous: Option<&Schedule>,
        retry_only: bool,
    ) -> Result<()> {
        if !retry_only && let Some(first) = self.validate(plan).first() {
            bail!("{first}");
        }
        let keep = retry_only
            || (plan.enabled && previous.is_some_and(|s| s.enabled) && self.state(plan)?.is_some());
        let (change, first) = if keep {
            (self.arm_current(plan)?, None)
        } else if let Some(next) = self.next_allowed(plan, self.now(), self.activation()?) {
            (self.register(plan, next, None, None)?, Some(next))
        } else {
            ensure!(!plan.enabled, "PastTime");
            (self.unregister(previous.unwrap_or(plan))?, None)
        };
        change.persist(self, || self.replace(plan))?;
        if !keep {
            self.remove_state(plan.id)?;
            // Registration may complete after a minute boundary. Preserve the
            // original slot rather than calculating tomorrow's time again.
            if let Some(first) = first {
                self.remember_expected(plan, first);
            }
        }
        self.log(format!(
            "Saved schedule id={} action={:?} enabled={}",
            plan.id.simple(),
            plan.action,
            plan.enabled
        ));
        self.refresh();
        Ok(())
    }

    pub(crate) fn replace(&self, plan: &Schedule) -> Result<()> {
        let path = self.plans_path();
        let _write = lock(&path)?;
        let mut list = self.all()?;
        list.retain(|s| s.id != plan.id);
        list.push(plan.clone());
        write_json(&path, &list)
    }

    pub fn delete(&self, id: Uuid) -> Result<()> {
        let _edit = self.edit(id)?;
        let Some(plan) = self.find(id)? else {
            return Ok(());
        };
        let change = self.unregister(&plan)?;
        change.persist(self, || {
            let path = self.plans_path();
            let _write = lock(&path)?;
            let mut list = self.all()?;
            list.retain(|s| s.id != id);
            write_json(&path, &list)
        })?;
        self.remove_state(id)?;
        self.log(format!("Removed schedule {id}"));
        self.refresh();
        Ok(())
    }

    fn arm_current(&self, plan: &Schedule) -> Result<Change> {
        let now = self.now();
        if !plan.enabled {
            return self.unregister(plan);
        }
        let state = self.state(plan)?;
        let floor = self.activation()?;
        if let Some(retry) = state
            .as_ref()
            .and_then(|s| s.postponed_to)
            .filter(|&at| at >= now - LATE_LIMIT && floor.is_none_or(|f| at >= f))
        {
            if retry <= now {
                return Ok(Change::default());
            }
            return self.register(plan, retry, self.next(plan, retry), None);
        }
        let after = state
            .as_ref()
            .and_then(|s| from_unix(s.last_due))
            .unwrap_or(now)
            .max(now);
        if let Some(at) = self.next_allowed(plan, after, floor) {
            self.register(plan, at, None, None)
        } else {
            self.unregister(plan)
        }
    }

    /// Restore via inspection, preserving Windows-side disables, queued
    /// callbacks and in-flight jobs. No missed power operation is replayed.
    pub fn arm_all(&self) -> Result<()> {
        let report = self.reconcile("restore")?;
        ensure!(
            report.failed == 0,
            "{} registrations unavailable",
            report.failed
        );
        Ok(())
    }

    pub(crate) fn record(&self, record: &RunRecord, replace_only: bool) -> Result<()> {
        let _edit = self.edit(record.schedule_id)?;
        let path = self.history_path();
        let _txn = lock(&path)?;
        let mut list = self.history()?;
        if replace_only && !list.iter().any(|r| r.id == record.id) {
            return Ok(());
        }
        list.retain(|r| r.id != record.id);
        list.push(record.clone());
        list.sort_by_key(|r| r.ran_at);
        write_json(&path, &list[list.len().saturating_sub(HISTORY_LIMIT)..])
    }

    pub fn remove_past(&self, entry: &ScheduleEntry) -> Result<()> {
        if entry.kind != EntryKind::Past {
            return Ok(());
        }
        let Some(id) = entry
            .run
            .as_ref()
            .map(|r| r.schedule_id)
            .or_else(|| entry.schedule.as_ref().map(|s| s.id))
        else {
            return Ok(());
        };
        let _edit = self.edit(id)?;
        if let Some(run) = &entry.run {
            let path = self.history_path();
            let _txn = lock(&path)?;
            let mut list = self.history()?;
            let prior = list.len();
            list.retain(|record| !(record.id == run.id && record.schedule_id == id));
            if list.len() == prior {
                return Ok(());
            }
            write_json(&path, &list)?;
        } else if let Some(plan) = &entry.schedule
            && !self.current(plan)?
        {
            return Ok(());
        }
        self.remove_finished(id)
    }

    fn finished(&self, plan: &Schedule) -> bool {
        plan.recurrence.is_once() && self.next_run(&plan.with_enabled(true)).is_none()
    }

    fn remove_finished(&self, id: Uuid) -> Result<()> {
        let Some(current) = self.find(id)? else {
            return Ok(());
        };
        let limit = if current.enabled {
            self.now() - LATE_LIMIT
        } else {
            self.now()
        };
        if self.finished(&current)
            && !self
                .state(&current)?
                .and_then(|s| s.postponed_to)
                .is_some_and(|at| at >= limit)
            && !self.history()?.iter().any(|r| r.schedule_id == id)
        {
            self.delete(id)?;
        }
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        let finished = self
            .all()?
            .into_iter()
            .filter(|p| self.finished(p))
            .collect::<Vec<_>>();
        write_json(&self.history_path(), &Vec::<RunRecord>::new())?;
        for plan in finished {
            let _edit = self.edit(plan.id)?;
            if self.current(&plan)? {
                self.remove_finished(plan.id)?;
            }
        }
        Ok(())
    }

    pub fn overview(&self) -> Result<Vec<ScheduleEntry>> {
        let now = self.now();
        let floor = self.activation()?;
        let plans = self.all()?;
        let history = self.history()?;
        let past_ids: HashSet<_> = history.iter().map(|r| r.schedule_id).collect();
        let mut entries: Vec<_> = history
            .into_iter()
            .map(|run| ScheduleEntry {
                kind: EntryKind::Past,
                name: run.name.clone(),
                action: run.action,
                when: Some(run.when()),
                schedule: None,
                run: Some(run),
                is_postponed: false,
            })
            .collect();
        for plan in plans {
            // A damaged optional checkpoint must not make the plan impossible
            // to view or delete. Execution still requires a clean checkpoint.
            let retry = if plan.action == PowerAction::Wake {
                None
            } else {
                self.state(&plan)
                    .ok()
                    .flatten()
                    .and_then(|s| s.postponed_to)
                    .filter(|&at| at > now && floor.is_none_or(|f| at >= f))
            };
            let mut kind = if plan.enabled {
                EntryKind::Upcoming
            } else {
                EntryKind::Paused
            };
            let when = if let Some(at) = retry {
                Some(self.local(at))
            } else if let Some(next) = self.next_allowed(&plan.with_enabled(true), now, floor) {
                Some(next)
            } else if let Some(date) = plan
                .recurrence
                .date
                .filter(|_| !past_ids.contains(&plan.id))
            {
                kind = EntryKind::Past;
                self.core.clock.resolve(date.and_time(plan.time))
            } else {
                continue;
            };
            entries.push(ScheduleEntry {
                kind,
                name: plan.name.clone(),
                action: plan.action,
                when,
                schedule: Some(plan),
                run: None,
                is_postponed: retry.is_some(),
            });
        }
        entries.sort_by(|a, b| {
            a.kind.cmp(&b.kind).then_with(|| {
                if a.kind == EntryKind::Past {
                    b.when.cmp(&a.when)
                } else {
                    a.when.cmp(&b.when)
                }
            })
        });
        Ok(entries)
    }
}
