//! One atomically published record per request. The short archive lease
//! serialises pruning, deletion, preference edits and completion. Neither
//! capturing windows nor asking Windows for power holds this lease.
use crate::model::*;
use anyhow::{Result, ensure};
use chrono::{NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::ErrorKind,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use tt_scheduler::Instant;
use tt_store::{check_plain, ensure_dir, read_bytes, write_json};
use uuid::Uuid;

const MAX_RECORDS: usize = 500;
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;
const OPTIONS: &str = "options.json";
const WATERMARK: &str = "presented.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Presented {
    ticks: i64,
}

#[derive(Clone)]
pub(crate) struct Archive {
    pub root: PathBuf,
    pub clock: Arc<dyn Fn() -> Instant + Send + Sync>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Entry {
    path: PathBuf,
    ticks: i64,
    id: Uuid,
}

fn entry(path: &Path, name: &str) -> Option<Entry> {
    let stem = name.strip_prefix("entry-")?.strip_suffix(".json")?;
    let (time, id) = stem.split_once('-')?;
    if time.len() != 19
        || !time.bytes().all(|b| b.is_ascii_digit())
        || id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let ticks = time.parse::<i64>().ok().filter(|n| *n <= MAX_TICKS)?;
    Some(Entry {
        path: path.into(),
        ticks,
        id: Uuid::parse_str(id).ok()?,
    })
}

fn interrupted(path: &Path, name: &str) -> bool {
    let Some(file) = name.strip_suffix(".tmp") else {
        return false;
    };
    matches!(file, OPTIONS | WATERMARK)
        || entry(path, file).is_some()
        || file
            .strip_prefix(".tt-")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn read<T: DeserializeOwned>(path: &Path, limit: u64) -> Result<Option<T>> {
    let Some(bytes) = read_bytes(path, limit)? else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?))
}

fn remove(path: &Path) -> Result<()> {
    check_plain(path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

impl Archive {
    pub(crate) fn new(dir: &Path) -> Self {
        Self {
            root: dir.join("shutdown-audit"),
            clock: Arc::new(|| {
                let now = Utc::now().fixed_offset();
                now.with_nanosecond(now.nanosecond() / 100 * 100)
                    .unwrap_or(now)
            }),
        }
    }

    fn lease(&self) -> Result<(tt_store::Lease, fs::File)> {
        // Also observe a v1 writer holding the archive's exclusive file. The
        // gate is opened without truncation and never carries application data.
        ensure_dir(&self.root)?;
        let path = self.root.join("write.lock");
        check_plain(&path)?;
        for attempt in 0..=30 {
            if let Some(token) = tt_store::try_lock(&path)? {
                let gate = fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .share_mode(0)
                    .open(&path);
                match gate {
                    Ok(file) => return Ok((token, file)),
                    Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if attempt < 30 {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
        }
        anyhow::bail!("Shutdown archive busy")
    }

    pub(crate) fn path(&self, log: &ShutdownLog) -> PathBuf {
        self.root.join(format!(
            "entry-{:019}-{}.json",
            ticks(log.detected_at),
            log.id.simple()
        ))
    }

    pub(crate) fn options(&self) -> Result<ShutdownAuditOptions> {
        Ok(
            read::<ShutdownAuditOptions>(&self.root.join(OPTIONS), 512 * 1024)?
                .unwrap_or_default()
                .normalize(),
        )
    }

    pub(crate) fn save(&self, options: &ShutdownAuditOptions) -> Result<()> {
        let options = options.clone().normalize();
        let _lease = self.lease()?;
        write_json(&self.root.join(OPTIONS), &options)?;
        self.trim(&options)
    }

    pub(crate) fn prune(&self) -> Result<()> {
        if !self.root.try_exists()? {
            return Ok(());
        }
        let _lease = self.lease()?;
        // A corrupt preference file cannot justify discarding older logs.
        if let Ok(options) = self.options() {
            self.trim(&options)?
        }
        Ok(())
    }

    fn entries(&self, clean: bool) -> Result<Vec<Entry>> {
        check_plain(&self.root)?;
        let files = match fs::read_dir(&self.root) {
            Ok(files) => files,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut result = Vec::new();
        for file in files {
            let file = file?;
            if !file.file_type()?.is_file() {
                continue;
            }
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            let path = file.path();
            if let Some(key) = entry(&path, &name) {
                result.push(key);
            } else if clean && interrupted(&path, &name) {
                remove(&path)?;
            }
        }
        result.sort_unstable_by_key(|e| std::cmp::Reverse((e.ticks, e.id)));
        Ok(result)
    }

    fn cutoff(&self, options: &ShutdownAuditOptions) -> i64 {
        ticks((self.clock)())
            .saturating_sub(i64::from(options.retention_days) * 864_000_000_000)
            .max(0)
    }

    fn trim(&self, options: &ShutdownAuditOptions) -> Result<()> {
        let cutoff = self.cutoff(options);
        for (i, key) in self.entries(true)?.into_iter().enumerate() {
            if i >= MAX_RECORDS || key.ticks < cutoff {
                remove(&key.path)?
            }
        }
        Ok(())
    }

    pub(crate) fn begin(&self, mut log: ShutdownLog) -> Result<Option<ShutdownLog>> {
        let _lease = self.lease()?;
        let options = self.options()?;
        if !options.detect {
            return Ok(None);
        }
        // Save only apps still allowed after the (potentially slow) capture.
        let ignored = options.ignored();
        log.snapshot
            .applications
            .retain(|app| !ignored.contains(&app.process.to_lowercase()));
        ensure!(
            log.valid(log.id, ticks(log.detected_at)),
            "Invalid shutdown record"
        );
        write_json(&self.path(&log), &log)?;
        self.trim(&options)?;
        Ok(Some(log))
    }

    pub(crate) fn complete(&self, mut log: ShutdownLog, accepted: bool) -> Result<()> {
        let _lease = self.lease()?;
        let path = self.path(&log);
        if read::<ShutdownLog>(&path, MAX_RECORD_BYTES)?.as_ref() == Some(&log) {
            log.result = if accepted {
                ShutdownRequest::Accepted
            } else {
                ShutdownRequest::Failed
            };
            write_json(&path, &log)?;
        }
        Ok(())
    }

    pub(crate) fn delete(&self, log: &ShutdownLog) -> Result<()> {
        let _lease = self.lease()?;
        remove(&self.path(log))
    }

    pub(crate) fn clear(&self) -> Result<()> {
        let _lease = self.lease()?;
        for key in self.entries(true)? {
            remove(&key.path)?
        }
        remove(&self.root.join(WATERMARK))
    }

    /// Stop at the first match a caller needs, without retaining prior icon payloads.
    pub(crate) fn history(
        &self,
        date: Option<NaiveDate>,
        query: &str,
        focus: Option<Uuid>,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(ShutdownLog) -> bool,
    ) -> Result<()> {
        let cutoff = self.options().map_or(0, |o| self.cutoff(&o));
        for key in self.entries(false)?.into_iter().take(MAX_RECORDS) {
            if cancelled() || key.ticks < cutoff {
                break;
            }
            if focus.is_some_and(|id| key.id != id)
                || date.is_some_and(|day| Some(day) != local_day(key.ticks))
            {
                continue;
            }
            let log: ShutdownLog = match read(&key.path, MAX_RECORD_BYTES) {
                Ok(Some(log)) => log,
                Ok(None) => continue,
                Err(error) => {
                    // Broken or oversize entries don't obscure independent records.
                    if error.is::<serde_json::Error>()
                        || fs::metadata(&key.path).is_ok_and(|m| m.len() > MAX_RECORD_BYTES)
                    {
                        continue;
                    }
                    return Err(error);
                }
            };
            if log.valid(key.id, key.ticks) && log.matches(date, query) && !visit(log) {
                break;
            }
        }
        Ok(())
    }

    fn watermark(&self) -> Result<i64> {
        let file = self.root.join(WATERMARK);
        match read::<Presented>(&file, 1024) {
            Ok(Some(value)) => Ok(value.ticks),
            Ok(None) => Ok(0),
            Err(e)
                if e.is::<serde_json::Error>()
                    || fs::metadata(&file).is_ok_and(|m| m.len() > 1024) =>
            {
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    pub(crate) fn candidate(
        &self,
        trigger: Trigger,
        sign_in: Option<Instant>,
    ) -> Result<Option<ShutdownLog>> {
        if !self.options()?.allows(trigger) || (trigger == Trigger::SignIn && sign_in.is_none()) {
            return Ok(None);
        }
        let mut newest = None;
        self.history(
            None,
            "",
            None,
            || false,
            |log| {
                if matches!(
                    log.result,
                    ShutdownRequest::Started | ShutdownRequest::Accepted
                ) {
                    newest = Some(log);
                    return false;
                }
                true
            },
        )?;
        let Some(log) = newest else { return Ok(None) };
        if trigger == Trigger::SignIn && sign_in.is_some_and(|at| log.detected_at >= at)
            || self.watermark()? >= ticks(log.detected_at)
        {
            return Ok(None);
        }
        Ok(Some(log))
    }

    /// Claim a reminder only when its window actually opens. Opening two windows
    /// concurrently cannot make both a sign-in and a resume notification visible.
    pub(crate) fn mark_presented(&self, trigger: Trigger, log: &ShutdownLog) -> Result<bool> {
        let _lease = self.lease()?;
        let ticks = ticks(log.detected_at);
        if !self.options()?.allows(trigger) || self.watermark()? >= ticks {
            return Ok(false);
        }
        let Some(current): Option<ShutdownLog> = read(&self.path(log), MAX_RECORD_BYTES)? else {
            return Ok(false);
        };
        if !current.valid(log.id, ticks)
            || !matches!(
                current.result,
                ShutdownRequest::Started | ShutdownRequest::Accepted
            )
        {
            return Ok(false);
        }
        write_json(&self.root.join(WATERMARK), &Presented { ticks })?;
        Ok(true)
    }
}
