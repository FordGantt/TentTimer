//! Journals hold only opaque IDs and fixed event codes. A separate durable
//! occurrence claim survives history clearing, interruption and plan edits.
use crate::{RunMode, RunStatus, StepKind};
use anyhow::Result;
use chrono::{TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use tt_scheduler::Instant;
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

const LIMIT: usize = 100;
const MAX_RUN_BYTES: u64 = 512 * 1024;
// Repeated desktop availability changes can produce more reports than
// ordinary 200-step execution. Keep checkpoints readable by both versions.
const MAX_EVENTS: usize = 3072;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StepReport {
    pub number: usize,
    pub kind: Option<StepKind>,
    pub message: String,
    pub at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AutomationRun {
    pub id: Uuid,
    pub preset_id: Uuid,
    pub schedule_id: Option<Uuid>,
    pub due: Option<Instant>,
    pub started: Instant,
    pub mode: RunMode,
    pub simulation: bool,
    #[serde(default)]
    pub status: RunStatus,
    pub finished: Option<Instant>,
    #[serde(default)]
    pub events: Vec<StepReport>,
}

impl AutomationRun {
    pub(crate) fn record(&mut self, event: StepReport) {
        if self.events.len() >= MAX_EVENTS {
            // Keep the original trigger evidence and the most recent reports.
            // Trim in batches to avoid shifting the whole vector on every tick.
            self.events.drain(1..MAX_EVENTS / 4);
        }
        self.events.push(event);
    }

    pub(crate) fn new(
        preset_id: Uuid,
        schedule_id: Option<Uuid>,
        due: Option<Instant>,
        started: Instant,
        mode: RunMode,
        simulation: bool,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            preset_id,
            schedule_id,
            due,
            started,
            mode,
            simulation,
            status: RunStatus::Running,
            finished: None,
            events: vec![],
        }
    }
}

#[derive(Clone)]
pub struct AutomationJournal {
    folder: PathBuf,
}

impl AutomationJournal {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            folder: data_dir.as_ref().join("automation").join("runs"),
        }
    }

    pub(crate) fn acquire(&self) -> Result<Option<File>> {
        tt_store::ensure_dir(&self.folder)?;
        let gate = self.folder.join("active.lock");
        tt_store::check_plain(&gate)?;
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(gate)
        {
            Ok(lease) => Ok(Some(lease)),
            Err(err) if matches!(err.raw_os_error(), Some(32 | 33 | 11)) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn marker(&self, id: Uuid) -> PathBuf {
        self.folder.join(format!("{}.active", id.simple()))
    }

    pub(crate) fn mark_running(&self, id: Uuid) -> Result<File> {
        tt_store::ensure_dir(&self.folder)?;
        Ok(OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.marker(id))?)
    }

    /// A reader never takes the runner lease. Windows removes .active files
    /// when a process is terminated, including during a system shutdown.
    pub fn has_active_run(&self) -> bool {
        if tt_store::check_plain(&self.folder).is_err() {
            return false;
        }
        fs::read_dir(&self.folder).is_ok_and(|items| {
            items.flatten().any(|f| {
                f.path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("active"))
            })
        })
    }

    pub(crate) fn claim(&self, id: Uuid, due: Instant, now: Instant) -> Result<bool> {
        let name = self
            .folder
            .join(format!("{}-{}.claim", id.simple(), due.timestamp()));
        let mut file = match OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(&name)
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        file.write_all(&[1])?;
        file.sync_all()?;
        drop(file);
        let expiry = now - TimeDelta::days(2);
        for item in fs::read_dir(&self.folder)?.flatten() {
            let path = item.path();
            if path != name
                && is_claim(&path)
                && item
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|at| chrono::DateTime::<Utc>::from(at) < expiry)
            {
                let _ = fs::remove_file(path);
            }
        }
        Ok(true)
    }

    pub(crate) fn save(&self, run: &AutomationRun) -> Result<()> {
        let ticks = (run.started.timestamp() + 62_135_596_800) * 10_000_000
            + i64::from(run.started.timestamp_subsec_nanos() / 100);
        let file = self
            .folder
            .join(format!("{ticks:019}-{}.json", run.id.simple()));
        tt_store::write_json(&file, run)?;
        if run.status != RunStatus::Running {
            for (path, id) in self.paths()?.into_iter().skip(LIMIT) {
                if !self.marker(id).exists() {
                    let _ = fs::remove_file(path);
                }
            }
        }
        Ok(())
    }

    fn paths(&self) -> Result<Vec<(PathBuf, Uuid)>> {
        tt_store::check_plain(&self.folder)?;
        if !self.folder.try_exists()? {
            return Ok(vec![]);
        }
        let mut out = vec![];
        for item in fs::read_dir(&self.folder)? {
            let file = item?.path();
            if let Some(id) = run_id(&file) {
                out.push((file, id));
            }
        }
        out.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        Ok(out)
    }

    fn read_file(&self, path: &Path, id: Uuid) -> Option<AutomationRun> {
        let bytes = tt_store::read_bytes(path, MAX_RUN_BYTES).ok()??;
        let mut run: AutomationRun = serde_json::from_slice(&bytes).ok()?;
        if run.id != id || run.events.iter().any(|event| event.message.is_empty()) {
            return None;
        }
        if run.status == RunStatus::Running && !self.marker(run.id).exists() {
            run.status = RunStatus::Interrupted;
        }
        Some(run)
    }

    pub fn read(&self) -> Result<Vec<AutomationRun>> {
        Ok(self
            .paths()?
            .into_iter()
            .take(LIMIT)
            .filter_map(|(path, id)| self.read_file(&path, id))
            .collect())
    }

    pub fn clear(&self) -> Result<bool> {
        if !self.folder.try_exists()? {
            return Ok(true);
        }
        let Some(_idle) = self.acquire()? else {
            return Ok(false);
        };
        // Previews have an active checkpoint but deliberately take no lease.
        if self.has_active_run() {
            return Ok(false);
        }
        for (path, id) in self.paths()? {
            if !self.marker(id).exists() {
                fs::remove_file(path)?;
            }
        }
        Ok(true)
    }
}

fn run_id(path: &Path) -> Option<Uuid> {
    let name = path.file_name()?.to_str()?.strip_suffix(".json")?;
    let (ticks, id) = name.split_once('-')?;
    if ticks.len() != 19 || id.len() != 32 || !ticks.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Uuid::parse_str(id).ok()
}

fn is_claim(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(".claim"))
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(id, timestamp)| {
            id.len() == 32 && Uuid::parse_str(id).is_ok() && timestamp.parse::<i64>().is_ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::Fixture;

    fn example() -> AutomationRun {
        let now = Utc::now().fixed_offset();
        AutomationRun::new(
            Uuid::new_v4(),
            Some(Uuid::new_v4()),
            Some(now),
            now,
            RunMode::Scheduled,
            false,
        )
    }

    #[test]
    fn repeated_session_transitions_cannot_make_the_checkpoint_unreadable() {
        let f = Fixture::new();
        let journal = AutomationJournal::new(&f);
        let mut run = example();
        let mut report = StepReport {
            number: 0,
            kind: None,
            message: "Confirmed".into(),
            at: run.started,
        };
        run.record(report.clone());
        report.number = crate::STEP_LIMIT;
        report.kind = Some(StepKind::WaitForWindow);
        report.message = "Interaction.Unavailable".into();
        for _ in 0..MAX_EVENTS * 2 {
            run.record(report.clone());
        }
        report.message = "UnlockTimeout".into();
        run.record(report);
        run.status = RunStatus::TimedOut;
        assert_eq!(run.events[0].message, "Confirmed");
        assert_eq!(run.events.last().unwrap().message, "UnlockTimeout");
        assert!(run.events.len() <= MAX_EVENTS);
        journal.save(&run).unwrap();
        assert_eq!(journal.read().unwrap(), vec![run]);
    }

    #[test]
    fn live_markers_are_independent_of_the_lease_and_disappear_on_drop() {
        let f = Fixture::new();
        let journal = AutomationJournal::new(&f);
        assert!(!journal.has_active_run());
        let run = example();
        let marker = journal.mark_running(run.id).unwrap();
        journal.save(&run).unwrap();
        assert!(journal.has_active_run());
        assert!(!journal.clear().unwrap());
        assert_eq!(journal.read().unwrap(), vec![run.clone()]);
        let lease = journal.acquire().unwrap().unwrap();
        assert!(journal.acquire().unwrap().is_none());
        assert!(!journal.clear().unwrap());
        drop(marker);
        assert!(!journal.has_active_run());
        assert_eq!(journal.read().unwrap()[0].status, RunStatus::Interrupted);
        drop(lease);
        assert!(journal.clear().unwrap());
    }

    #[test]
    fn pruning_never_removes_an_active_checkpoint_and_history_does_not_release_claims() {
        let f = Fixture::new();
        let journal = AutomationJournal::new(&f);
        let run = example();
        let lease = journal.acquire().unwrap().unwrap();
        let marker = journal.mark_running(run.id).unwrap();
        journal.save(&run).unwrap();
        assert!(
            journal
                .claim(run.preset_id, run.started, run.started)
                .unwrap()
        );
        for i in 1..105 {
            let mut next = example();
            next.started = run.started + TimeDelta::seconds(i);
            next.status = RunStatus::Completed;
            journal.save(&next).unwrap();
        }
        assert_eq!(journal.read().unwrap().len(), 100);
        assert_eq!(journal.paths().unwrap().len(), 101);
        assert!(journal.paths().unwrap().iter().any(|(_, id)| *id == run.id));
        drop(marker);
        drop(lease);
        let stray = journal.folder.join("unrelated.json");
        fs::write(&stray, b"other").unwrap();
        assert!(journal.clear().unwrap());
        assert!(stray.exists());
        assert!(journal.read().unwrap().is_empty());
        let _lease = journal.acquire().unwrap().unwrap();
        assert!(
            !journal
                .claim(run.preset_id, run.started, run.started)
                .unwrap()
        );
    }

    #[test]
    fn retired_history_fields_and_oversized_partial_records() {
        let f = Fixture::new();
        let journal = AutomationJournal::new(&f);
        let mut run = example();
        run.finished = Some(run.started);
        run.status = RunStatus::Completed;
        run.events.push(StepReport {
            number: 1,
            kind: Some(StepKind::Launch),
            message: "StepDone".into(),
            at: run.started,
        });
        journal.save(&run).unwrap();
        let path = &journal.paths().unwrap()[0].0;
        let mut old = serde_json::to_value(&run).unwrap();
        old["BeforePrivacy"] = "Unused".into();
        tt_store::write_json(path, &old).unwrap();
        assert_eq!(journal.read().unwrap(), vec![run]);
        fs::write(path, vec![0; MAX_RUN_BYTES as usize + 1]).unwrap();
        assert!(journal.read().unwrap().is_empty());
        fs::write(path, b"{}").unwrap();
        assert!(journal.read().unwrap().is_empty());
    }
}
