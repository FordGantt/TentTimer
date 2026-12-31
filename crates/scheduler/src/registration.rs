use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use roxmltree::Document;
use tt_store::{lock, read_json, write_json};

use crate::migration::{self, same};
use crate::platform::Tasks;
use crate::task_xml::{PRODUCT, RegisteredTask, build, legacy_names, verified_command};
use crate::{Instant, RegistrationState, Schedule, ScheduleRegistration, Scheduler, task_name};

/// Compensation is conditional on the registration still being our edit.
/// Rolling back a file error must not also roll back a concurrent OS-side edit.
#[derive(Default)]
pub(crate) struct Change {
    name: String,
    before: Option<RegisteredTask>,
    after: Option<RegisteredTask>,
}

impl Change {
    fn restore(&self, tasks: &dyn Tasks) -> Result<()> {
        if self.name.is_empty() {
            return Ok(());
        }
        let now = tasks.read(&self.name)?;
        if now == self.before {
            return Ok(());
        }
        ensure!(now == self.after, "registration changed during rollback");
        match (&self.before, &self.after) {
            (None, Some(_)) => tasks.delete(&self.name),
            (Some(old), None) => tasks.create(&self.name, old),
            (Some(old), Some(_)) => tasks.update(&self.name, old),
            _ => Ok(()),
        }
    }

    pub fn persist(self, service: &Scheduler, write: impl FnOnce() -> Result<()>) -> Result<()> {
        if let Err(error) = write() {
            if !self.name.is_empty()
                && let Err(restore) = self.restore(&*service.core.platform.tasks()?)
            {
                bail!("could not save schedule: {error}; restoring registration failed: {restore}");
            }
            return Err(error);
        }
        Ok(())
    }
}

fn check_current(
    tasks: &dyn Tasks,
    current: &RegisteredTask,
    plan: &Schedule,
    exe: &str,
    exact_stamp: bool,
) -> Result<()> {
    let doc = Document::parse(&current.xml)?;
    let (command, trigger) = verified_command(
        doc.root_element(),
        PRODUCT,
        plan.id,
        tasks.account(),
        tasks.sid(),
    )?;
    ensure!(same(command, exe), "another installation owns {}", plan.id);
    ensure!(
        !exact_stamp || trigger.is_none_or(|t| t.matches(plan)),
        "stale task for {}",
        plan.id
    );
    Ok(())
}

/// Retired binaries can repair their own task names if the user opens
/// an old profile. Stop concurrent callbacks without touching the other
/// copy. Only the explicit migration path may take ownership of an old key.
fn legacy_conflict(tasks: &dyn Tasks, plan: &Schedule) -> Result<bool> {
    for (_, name) in legacy_names(plan.id) {
        if tasks.exists(&name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inspection {
    Passive,
    Recovery,
    Dispatch,
}

impl Scheduler {
    fn host(&self) -> Result<&str> {
        self.core
            .exe
            .to_str()
            .filter(|s| !s.is_empty())
            .context("invalid application path")
    }

    pub fn inspect(&self, plan: &Schedule) -> Result<ScheduleRegistration> {
        self.inspect_task(plan, Inspection::Passive)
    }

    pub(crate) fn inspect_for_recovery(&self, plan: &Schedule) -> Result<ScheduleRegistration> {
        self.inspect_task(plan, Inspection::Recovery)
    }

    fn inspect_task(&self, plan: &Schedule, mode: Inspection) -> Result<ScheduleRegistration> {
        let tasks = self.core.platform.tasks()?;
        let name = task_name(plan.id);
        let current = if mode == Inspection::Dispatch {
            tasks.read_for_dispatch(&name)?
        } else {
            tasks.read(&name)?
        };
        if legacy_conflict(&*tasks, plan)? {
            return Ok(ScheduleRegistration {
                problem: Some("legacy-registration-conflict".into()),
                ..ScheduleRegistration::new(RegistrationState::Unknown)
            });
        }
        let Some(mut observed) = current else {
            return Ok(ScheduleRegistration::new(RegistrationState::Missing));
        };
        let host = self.host()?;
        let doc = Document::parse(&observed.xml)?;
        let mismatched = verified_command(
            doc.root_element(),
            PRODUCT,
            plan.id,
            tasks.account(),
            tasks.sid(),
        )
        .is_ok_and(|(command, _)| !same(command, host));
        if mismatched {
            if mode != Inspection::Recovery
                || self.core.isolated
                || !matches!(observed.state, 1 | 3)
            {
                return Ok(ScheduleRegistration {
                    problem: Some("different-installation".into()),
                    ..ScheduleRegistration::new(RegistrationState::Unknown)
                });
            }
            match migration::relocate(&*tasks, plan, &observed, host, false) {
                Ok(saved) => {
                    self.log(format!("Portable: repaired task id={}", plan.id.simple()));
                    observed = saved;
                }
                Err(_) => {
                    return Ok(ScheduleRegistration {
                        problem: Some("different-installation".into()),
                        ..ScheduleRegistration::new(RegistrationState::Unknown)
                    });
                }
            }
        }
        observed.inspect(plan, host, tasks.account(), tasks.sid())
    }

    /// Check the live Windows definition without invoking repair. NextRunTime
    /// may already have advanced or be absent for a running/expired one-shot.
    /// Only the initial checks bind the original anchor; the application can
    /// itself re-arm a recurring plan while committing the slot.
    pub(crate) fn registered_for_dispatch(
        &self,
        plan: &Schedule,
        due: Option<Instant>,
    ) -> Result<bool> {
        let observed = self.inspect_task(plan, Inspection::Dispatch)?;
        Ok(matches!(
            observed.state,
            RegistrationState::Ready | RegistrationState::Running
        ) && observed.trigger.as_ref().is_some_and(|trigger| {
            trigger.matches(plan)
                && due.is_none_or(|at| trigger.latest(plan, at, &*self.core.clock) == Some(at))
        }))
    }

    pub(crate) fn register(
        &self,
        plan: &Schedule,
        at: Instant,
        following: Option<Instant>,
        recovering: Option<RegistrationState>,
    ) -> Result<Change> {
        let tasks = self.core.platform.tasks()?;
        let name = task_name(plan.id);
        let host = self.host()?;
        let before = tasks.read(&name)?;
        ensure!(
            !legacy_conflict(&*tasks, plan)?,
            "legacy task conflict for {}",
            plan.id
        );
        if let Some(current) = &before {
            check_current(&*tasks, current, plan, host, false)?;
            if let Some(state) = recovering {
                let live = current.inspect(plan, host, tasks.account(), tasks.sid())?;
                ensure!(
                    live.state == state
                        && matches!(
                            live.state,
                            RegistrationState::Ready | RegistrationState::Incorrect
                        ),
                    "task changed during recovery"
                );
            }
        } else if let Some(state) = recovering {
            ensure!(
                state == RegistrationState::Missing,
                "task disappeared during recovery"
            );
        }

        let xml = build(
            plan,
            at,
            host,
            tasks.account(),
            following,
            &*self.core.clock,
        )?;
        let target = RegisteredTask {
            xml,
            state: 3,
            enabled: true,
            next: Some(at),
            last_result: None,
        };
        let mutation = if let Some(old) = &before {
            ensure!(
                tasks.read(&name)?.as_ref() == Some(old),
                "task changed before update"
            );
            tasks.update(&name, &target)
        } else {
            // A failed create can also mean a concurrent creator won.
            // Never remove a task solely on the basis of that failure.
            tasks.create(&name, &target)?;
            Ok(())
        };
        let verified = mutation.and_then(|()| {
            let after = tasks
                .read(&name)?
                .context("missing task after registration")?;
            check_current(&*tasks, &after, plan, host, true)?;
            ensure!(
                !legacy_conflict(&*tasks, plan)?,
                "legacy task appeared for {}",
                plan.id
            );
            let registration = after.inspect(plan, host, tasks.account(), tasks.sid())?;
            ensure!(
                registration.trigger.is_some_and(|t| t.matches(plan)
                    && t.due.timestamp() == at.timestamp()
                    && t.weekly != plan.recurrence.is_once()),
                "registration arguments changed"
            );
            ensure!(
                matches!(
                    registration.state,
                    RegistrationState::Ready | RegistrationState::Running
                ),
                "registration failed verification: {:?}",
                registration.problem
            );
            Ok(after)
        });
        match verified {
            Ok(after) => Ok(Change {
                name,
                before,
                after: Some(after),
            }),
            Err(error) => {
                if let Some(current) = tasks.read(&name)?
                    && migration::same_definition(&target, &current)?
                {
                    Change {
                        name,
                        before,
                        after: Some(current),
                    }
                    .restore(&*tasks)
                    .context("could not restore registration after failed write")?;
                }
                Err(error)
            }
        }
    }

    pub(crate) fn unregister(&self, plan: &Schedule) -> Result<Change> {
        let tasks = self.core.platform.tasks()?;
        let name = task_name(plan.id);
        let Some(current) = tasks.read(&name)? else {
            return Ok(Change::default());
        };
        check_current(&*tasks, &current, plan, self.host()?, true)?;
        remove_verified(&*tasks, &[(name.clone(), current.clone())])?;
        Ok(Change {
            name,
            before: Some(current),
            after: None,
        })
    }

    /// Preserve the OS-side disabled state and the entire trigger definition
    /// during a v1 portable move or a NapPilot -> TentTimer profile migration.
    /// The caller owns profile/startup migration and invokes this once while
    /// the primary application and installer are mutually excluded.
    pub fn migrate_tasks(&self, legacy_data_dir: &Path) -> Result<()> {
        let plans = self.migration_plans(legacy_data_dir)?;
        if plans.is_empty() {
            return Ok(());
        }
        let tasks = self.core.platform.tasks()?;
        let migrated = migration::migrate(&*tasks, &plans, self.host()?)?;
        self.log(format!("Windows migration complete: tasks={migrated}"));
        Ok(())
    }

    fn migration_plans(&self, dir: &Path) -> Result<Vec<Schedule>> {
        let path = dir.join("schedules.json");
        let old: Option<Vec<Schedule>> = read_json(&path)?;
        let active: Option<Vec<Schedule>> = read_json(&self.plans_path())?;
        let plans = match (old, active) {
            (Some(a), Some(b)) => {
                ensure!(a == b, "two different schedule profiles");
                b
            }
            (Some(items), _) | (_, Some(items)) => items,
            _ => vec![],
        };
        crate::service::validate_ids(&plans)?;
        Ok(plans)
    }

    /// Called only for an explicitly selected legacy uninstall/empty profile.
    /// Do not touch schedules, checkpoints, history or v2 registrations.
    pub fn detach_legacy_tasks(&self, legacy_data_dir: &Path) -> Result<()> {
        let path = legacy_data_dir.join("schedules.json");
        let _lease = lock(&legacy_data_dir.join("migration.lock"))?;
        let plans: Vec<Schedule> = read_json(&path)?.unwrap_or_default();
        crate::service::validate_ids(&plans)?;
        if plans.is_empty() {
            return Ok(());
        }
        let tasks = self.core.platform.tasks()?;
        let mut removals = vec![];
        for plan in &plans {
            for (product, name) in legacy_names(plan.id) {
                let Some(found) = tasks.read(&name)? else {
                    continue;
                };
                let doc = Document::parse(&found.xml)?;
                let (command, trigger) = verified_command(
                    doc.root_element(),
                    product,
                    plan.id,
                    tasks.account(),
                    tasks.sid(),
                )?;
                ensure!(
                    migration::executable(command, product)
                        && (same(command, self.host()?)
                            || tasks.can_import(command, self.host()?)
                            || tasks.can_redirect(command, self.host()?))
                        && matches!(found.state, 1 | 3)
                        && trigger.is_none_or(|t| t.matches(plan)),
                    "unverified legacy task"
                );
                removals.push((name, found));
            }
        }
        remove_verified(&*tasks, &removals)
    }

    /// An unreadable, locked or unrecognized profile is not an empty one.
    /// Fall back only for actual absence or broken JSON syntax, never to
    /// bypass duplicate IDs, a new schema, access checks or a file lock.
    fn uninstall_index(&self) -> Result<Option<Vec<Schedule>>> {
        match read_json::<Vec<Schedule>>(&self.plans_path()) {
            Ok(Some(plans)) => {
                crate::service::validate_ids(&plans)?;
                Ok(Some(plans))
            }
            Ok(None) => Ok(None),
            Err(error)
                if error
                    .downcast_ref::<serde_json::Error>()
                    .is_some_and(|e| e.is_syntax() || e.is_eof()) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.context("Cannot verify schedule list before uninstall")),
        }
    }

    /// Called only during explicit uninstall with the maintenance gate held.
    /// A missing/corrupt index must not silently strand active callbacks.
    fn unregister_without_index(&self) -> Result<()> {
        let path = self.plans_path();
        let _write = lock(&path)?;
        ensure!(
            self.uninstall_index()?.is_none(),
            "schedule list recovered during uninstall, retry"
        );
        let tasks = self.core.platform.tasks()?;
        let mut removals = Vec::new();
        let mut skipped = 0;
        for id in tasks.v2_ids()? {
            let name = task_name(id);
            let Some(task) = tasks.read(&name)? else {
                continue;
            };
            if !matches_orphan(&*tasks, &task, id, self.host()?)
                .with_context(|| format!("Review {name} in Task Scheduler before uninstall"))?
            {
                skipped += 1;
                continue;
            }
            removals.push((name, task));
        }
        remove_verified(&*tasks, &removals)?;
        self.log(format!(
            "Uninstall without schedule index: removed={} foreign={skipped}",
            removals.len()
        ));
        Ok(())
    }

    /// Keep the normal path targeted and compare every trigger with its full
    /// plan. Only fall back to a name filter if the index itself is unusable.
    pub fn unregister_all(&self) -> Result<()> {
        let Some(plans) = self.uninstall_index()? else {
            return self.unregister_without_index();
        };
        if plans.is_empty() {
            return Ok(());
        }
        let tasks = self.core.platform.tasks()?;
        let mut removals = vec![];
        let mut leases = vec![];
        let mut retained = plans.clone();
        for (plan, keep) in plans.iter().zip(&mut retained) {
            leases.push(self.edit(plan.id)?);
            ensure!(self.current(plan)?, "schedule changed during uninstall");
            let name = task_name(plan.id);
            if let Some(task) = tasks.read(&name)? {
                check_current(&*tasks, &task, plan, self.host()?, true)?;
                ensure!(matches!(task.state, 1 | 3), "task is busy or unavailable");
                // Once a registration is removed, only schedules.json can
                // remember a user pause made directly in Task Scheduler.
                let state = task
                    .inspect(plan, self.host()?, tasks.account(), tasks.sid())?
                    .state;
                if state == RegistrationState::Disabled {
                    keep.enabled = false;
                }
                removals.push((name, task));
            }
        }
        let path = self.plans_path();
        let _write = lock(&path)?;
        ensure!(
            self.all()? == plans,
            "schedule list changed during uninstall"
        );
        if retained != plans {
            write_json(&path, &retained)?;
        }
        let result = remove_verified(&*tasks, &removals);
        if result.is_err()
            && retained != plans
            && removals
                .iter()
                .all(|(name, task)| tasks.read(name).ok().flatten().as_ref() == Some(task))
        {
            write_json(&path, &plans)?;
        }
        result
    }
}

/// Without the schedule index the stamp cannot be recomputed. Require a
/// current-format callback, exact product key, identity, executable, action
/// and calendar. Never use this path to run, edit or migrate a task.
fn matches_orphan(
    tasks: &dyn Tasks,
    task: &RegisteredTask,
    id: uuid::Uuid,
    host: &str,
) -> Result<bool> {
    let doc = Document::parse(&task.xml)?;
    let root = doc.root_element();
    use crate::task_xml::{NS, child, owned, value};

    if !owned(root, PRODUCT, tasks.account(), tasks.sid()) {
        // Skip another account only when the product and principal can be
        // identified. Missing, duplicate or ambiguous identities are errors.
        let other = child(root, "Principals")
            .and_then(|n| child(n, "Principal"))
            .and_then(|n| value(n, "UserId"))
            .context("missing task owner")?;
        ensure!(owned(root, PRODUCT, other, None), "ambiguous task owner");
        return Ok(false);
    }
    let info = child(root, "RegistrationInfo").context("no registration information")?;
    if info.children().any(|n| n.has_tag_name((NS, "URI"))) {
        let expected = format!(r"\{}", task_name(id));
        ensure!(
            value(info, "URI") == Some(expected.as_str()),
            "wrong task URI"
        );
    }
    let (command, trigger) = verified_command(root, PRODUCT, id, tasks.account(), tasks.sid())?;
    ensure!(
        trigger.is_some() && migration::executable(command, PRODUCT),
        "unverified task command"
    );
    if !same(command, host) {
        return Ok(false);
    }
    ensure!(
        task.state == if task.enabled { 3 } else { 1 },
        "task is busy or unavailable"
    );
    migration::verify_calendar(root)?;
    Ok(true)
}

fn remove_verified(tasks: &dyn Tasks, batch: &[(String, RegisteredTask)]) -> Result<()> {
    let mut deleted = Vec::new();
    for (name, task) in batch {
        let mut remove = || -> Result<()> {
            ensure!(
                tasks.read(name)?.as_ref() == Some(task),
                "registration changed before removal"
            );
            // A COM call may have committed before its response failed.
            // Compensation is create-only and never replaces a live task.
            deleted.push((name.as_str(), task));
            tasks.delete(name)?;
            ensure!(tasks.read(name)?.is_none(), "task removal failed");
            Ok(())
        };
        if let Err(error) = remove() {
            let mut failed = false;
            for (name, task) in deleted.into_iter().rev() {
                failed |= match tasks.read(name) {
                    Ok(Some(current)) => &current != task,
                    Ok(None) => tasks.create(name, task).is_err(),
                    Err(_) => true,
                };
            }
            if failed {
                bail!("task removal and rollback failed: {error}");
            }
            return Err(error);
        }
    }
    Ok(())
}
