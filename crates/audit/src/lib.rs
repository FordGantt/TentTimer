//! Optional local shutdown history, reminders and the per-occurrence dialog.
#![forbid(unsafe_op_in_unsafe_fn)]

mod archive;
mod capture;
mod cards;
mod date;
mod history;
mod icon;
mod model;
mod prompt;
mod reminders;
#[cfg(test)]
mod tests;

pub use model::{MAX_IGNORED, MAX_RETENTION_DAYS, ShutdownAuditOptions};
pub use prompt::ask;
pub use reminders::{AuditMessage, ReminderGuard};

use anyhow::Result;
use archive::Archive;
use model::{ApplicationSnapshot, ShutdownLog, ShutdownRequest, caption};
use reminders::Hub;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};
use tt_scheduler::{PowerCompletion, RunOutcome, RunRecord, Schedule};
use tt_store::{Settings, log};

#[derive(Clone)]
pub struct Audit {
    dir: PathBuf,
    archive: Archive,
    isolated: bool,
    hub: Arc<Hub>,
}

impl Audit {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        Self {
            dir: dir.as_ref().to_path_buf(),
            archive: Archive::new(dir.as_ref()),
            isolated: false,
            hub: Arc::default(),
        }
    }

    /// An isolated profile can record simulations, but neither subscribe to
    /// desktop notifications nor inspect any running applications.
    pub fn isolated(dir: impl AsRef<Path>) -> Self {
        Self {
            isolated: true,
            ..Self::new(dir)
        }
    }

    pub fn options(&self) -> Result<ShutdownAuditOptions> {
        self.archive.options()
    }

    pub fn save_options(&self, options: &ShutdownAuditOptions) -> Result<()> {
        let saved = self.archive.save(options);
        // Retention cleanup may have failed after publishing changed options.
        // Always configure listeners from the value now on disk.
        self.hub.changed();
        saved
    }

    /// Runs after the scheduler's activity guard and before the power request.
    /// Audit failures are diagnostic only. The callback consumes itself, so the
    /// result can transition from Started at most once.
    pub fn before_power(
        &self,
        plan: &Schedule,
        run: &RunRecord,
    ) -> Result<Option<PowerCompletion>> {
        self.before_using(plan, run, capture::capture)
    }

    fn before_using(
        &self,
        plan: &Schedule,
        run: &RunRecord,
        capture: impl FnOnce(&HashSet<String>) -> Result<ApplicationSnapshot>,
    ) -> Result<Option<PowerCompletion>> {
        if !plan.action.is_shutdown_or_restart()
            || plan.action != run.action
            || plan.id != run.schedule_id
            || !matches!(run.outcome, RunOutcome::Done | RunOutcome::DryRun)
        {
            return Ok(None);
        }
        let result = self.record_request(plan, run, capture);
        match result {
            Ok(completion) => Ok(completion),
            Err(_) => {
                log(&self.dir, "Shutdown audit unavailable");
                Ok(None)
            }
        }
    }

    fn record_request(
        &self,
        plan: &Schedule,
        run: &RunRecord,
        capture: impl FnOnce(&HashSet<String>) -> Result<ApplicationSnapshot>,
    ) -> Result<Option<PowerCompletion>> {
        let options = self.archive.options()?;
        if !options.detect {
            return Ok(None);
        }
        let simulated = self.isolated
            || run.outcome == RunOutcome::DryRun
            || Settings::load(&self.dir)?.dry_run;
        let detected_at = (self.archive.clock)();
        let mut snapshot = ApplicationSnapshot::default();
        if !simulated {
            let ignored = options.ignored();
            snapshot = match capture(&ignored) {
                Ok(value) => value.sanitized(&ignored),
                Err(_) => {
                    log(&self.dir, "Shutdown audit snapshot unavailable");
                    ApplicationSnapshot {
                        incomplete: true,
                        ..ApplicationSnapshot::default()
                    }
                }
            };
        }

        // Recheck after capture in case simulation was enabled during enumeration.
        let simulated = simulated || Settings::load(&self.dir)?.dry_run;
        let entry = ShutdownLog {
            id: run.id,
            schedule_id: plan.id,
            action: plan.action,
            task_name: if plan.use_action_name {
                String::new()
            } else {
                caption(&plan.name)
            },
            scheduled_for: run.scheduled_for,
            detected_at,
            result: if simulated {
                ShutdownRequest::Simulated
            } else {
                ShutdownRequest::Started
            },
            snapshot: if simulated {
                ApplicationSnapshot::default()
            } else {
                snapshot
            },
        };
        let Some(entry) = self.archive.begin(entry)? else {
            return Ok(None);
        };
        if simulated {
            return Ok(None);
        }
        let archive = self.archive.clone();
        let dir = self.dir.clone();
        Ok(Some(Box::new(move |accepted| {
            if archive.complete(entry, accepted).is_err() {
                log(&dir, "Shutdown audit completion unavailable");
            }
        })))
    }
}
