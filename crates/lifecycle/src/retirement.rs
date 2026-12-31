//! Prevent a later launch of the old tray from re-registering live actions.
//! The original bytes remain available for a deliberate rollback. A failed
//! transfer never publishes the disabled copy, and a retry refuses to replace
//! schedules modified with v1 in the meantime.
use super::{Profile, Source, validate};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tt_store::{lock, read_bytes, write_bytes};

const LIMIT: u64 = 128 * 1024 * 1024;
const PREFIX: &str = "schedules.pre-v2-";

fn fingerprint(raw: &[u8]) -> String {
    format!("{:x}", Sha256::digest(raw))
}

pub(crate) fn owned_archive(path: &Path, file: &str) -> Result<bool> {
    let Some(key) = file
        .strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix(".json"))
    else {
        return Ok(false);
    };
    if key.len() != 64 || !key.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Ok(false);
    }
    Ok(read_bytes(path, LIMIT)?.is_some_and(|v| fingerprint(&v) == key))
}

pub(crate) struct Snapshot {
    path: PathBuf,
    original: Vec<u8>,
    paused: Vec<u8>,
    archive: PathBuf,
}

impl Snapshot {
    pub fn capture(
        profile: &Profile,
        source: Source,
        expected: Option<&str>,
    ) -> Result<Option<Self>> {
        if !matches!(source, Source::Previous | Source::Original) {
            return Ok(None);
        }
        let dir = profile.path_for(source);
        let path = dir.join("schedules.json");
        let _lease = lock(&path)?;
        let live = read_bytes(&path, LIMIT)?;
        let Some(current) = live else {
            ensure!(
                expected.is_none(),
                "Legacy schedules disappeared. Check source before retrying."
            );
            super::ensure_no_orphaned_runs(dir)?;
            return Ok(None);
        };
        validate(dir)?;
        let key = expected.map_or_else(|| fingerprint(&current), str::to_owned);
        ensure!(
            key.len() == 64 && key.bytes().all(|v| v.is_ascii_hexdigit()),
            "Invalid migration fingerprint"
        );
        let archive = dir.join(format!("{PREFIX}{key}.json"));
        let original = if let Some(saved) = read_bytes(&archive, LIMIT)? {
            ensure!(fingerprint(&saved) == key, "Conflicting legacy archive");
            saved
        } else {
            ensure!(
                fingerprint(&current) == key,
                "Legacy schedules changed during migration. Check source before retrying."
            );
            current.clone()
        };
        let mut plans: Vec<Value> =
            serde_json::from_slice(original.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&original))?;
        let mut change = false;
        for plan in &mut plans {
            let item = plan.as_object_mut().context("Invalid legacy schedule")?;
            if item.get("Enabled") != Some(&Value::Bool(false)) {
                item.insert("Enabled".into(), Value::Bool(false));
                change = true;
            }
        }
        let paused = if change {
            serde_json::to_vec_pretty(&plans)?
        } else {
            original.clone()
        };
        ensure!(
            current == original || current == paused,
            "Legacy schedules changed after transfer. Check source before retrying."
        );
        Ok(Some(Self {
            path,
            original,
            paused,
            archive,
        }))
    }

    pub fn key(&self) -> String {
        fingerprint(&self.original)
    }

    pub fn retire(self) -> Result<()> {
        let _lease = lock(&self.path)?;
        let current = read_bytes(&self.path, LIMIT)?.context("Legacy schedules disappeared")?;
        if current == self.paused {
            return Ok(());
        }
        ensure!(
            current == self.original,
            "Legacy schedules changed during transfer"
        );
        if let Some(old) = read_bytes(&self.archive, LIMIT)? {
            ensure!(
                old == self.original,
                "Legacy archive changed during transfer"
            );
        } else {
            write_bytes(&self.archive, &self.original)?;
        }
        ensure!(
            read_bytes(&self.archive, LIMIT)?.as_deref() == Some(self.original.as_slice()),
            "Cannot verify legacy schedules archive"
        );
        ensure!(
            read_bytes(&self.path, LIMIT)?.as_deref() == Some(self.original.as_slice()),
            "Legacy schedules changed during transfer"
        );
        write_bytes(&self.path, &self.paused)
    }
}
