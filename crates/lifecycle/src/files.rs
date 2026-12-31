//! The file ownership boundary. No deletion follows a wallpaper path or any
//! other path taken from settings. Even inside the profile only our schemas count.
use super::scope::pin_dir;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use tt_store::{check_plain, read_bytes, write_bytes};

const DATA_DIRS: &[&str] = &[
    "",
    "appearance",
    "automation",
    "automation/runs",
    "schedules.json.runs",
    "shutdown-audit",
];
const CACHE_DIRS: &[&str] = &["", "updates"];
const FILE_LIMIT: u64 = 128 * 1024 * 1024;

fn guid(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|v| v.is_ascii_hexdigit())
}
/// v1 wrote the first manifest lazily. Per-schedule checkpoints, however,
/// cannot exist on a profile that has never had a schedule.
pub(crate) fn has_checkpoints(root: &Path) -> Result<bool> {
    let runs = root.join("schedules.json.runs");
    if !runs.try_exists()? {
        return Ok(false);
    }
    check_plain(&runs)?;
    let _pin = pin_dir(&runs)?;
    for item in fs::read_dir(&runs)? {
        let name = item?.file_name();
        if name.to_str().is_some_and(|s| {
            s.to_ascii_lowercase()
                .strip_suffix(".json")
                .is_some_and(guid)
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn ticks(v: &str) -> bool {
    v.len() == 19 && v.bytes().all(|b| b.is_ascii_digit())
}
fn log_name(n: &str) -> bool {
    n.strip_suffix(".json")
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(t, id)| ticks(t) && guid(id))
}
fn claim(n: &str) -> bool {
    n.strip_suffix(".claim")
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(id, t)| guid(id) && t.parse::<i64>().is_ok())
}
fn temp(n: &str) -> bool {
    n.strip_prefix(".tt-")
        .and_then(|s| s.strip_suffix(".tmp"))
        .is_some_and(guid)
}
fn file_kind(dir: &str, n: &str) -> Kind {
    use Kind::*;
    if temp(n) {
        return Ephemeral;
    }
    match dir {
        "" => match n {
            "settings.json"
            | "schedules.json"
            | "history.json"
            | "wake-timer-guide.state"
            | "tenttimer.log"
            | "tenttimer.log.1"
            | "nappilot.log"
            | "startup-error.log" => Import,
            "sleep-request.txt"
            | "update-check.json"
            | "activation.json"
            | "profile.json"
            | ".tenttimer-migration-pending"
            | ".migration-v2.json"
            | ".seeded-v2.json"
            | "detached.state"
            | "welcome.state" => Ephemeral,
            _ => Unknown,
        },
        "appearance"
            if n.strip_prefix("theme-")
                .and_then(|s| s.strip_suffix(".json"))
                .is_some_and(guid) =>
        {
            Import
        }
        "schedules.json.runs" if n.strip_suffix(".json").is_some_and(guid) => Import,
        "shutdown-audit" => match n {
            "options.json" | "presented.json" => Import,
            "write.lock" | "options.json.tmp" | "presented.json.tmp" => Ephemeral,
            _ if n.strip_prefix("entry-").is_some_and(log_name) => Import,
            _ if n
                .strip_prefix("entry-")
                .and_then(|s| s.strip_suffix(".tmp"))
                .is_some_and(log_name) =>
            {
                Ephemeral
            }
            _ => Unknown,
        },
        "automation" => match n {
            "presets.dat" | "presets.dat.pending" => Protected,
            "writer.lock" => Ephemeral,
            _ => Unknown,
        },
        "automation/runs" if log_name(n) || claim(n) => Import,
        "automation/runs" if n == "active.lock" || n.strip_suffix(".active").is_some_and(guid) => {
            Ephemeral
        }
        _ => Unknown,
    }
}
#[derive(PartialEq, Eq)]
enum Kind {
    Import,
    Protected,
    Ephemeral,
    Unknown,
}
fn is_cache(folder: &str, name: &str) -> bool {
    if temp(name) {
        return true;
    }
    if folder.is_empty() {
        return name == "update-check.json";
    }
    if folder != "updates" {
        return false;
    }
    if matches!(name, "TentTimer-UpdateWorker.exe" | "update-worker.json") {
        return true;
    }
    let Some(rest) = name.strip_prefix("TentTimer-v") else {
        return false;
    };
    ["-Setup-x64.exe", "-Portable-x64.zip"]
        .into_iter()
        .any(|suffix| {
            rest.strip_suffix(suffix).is_some_and(|version| {
                version.split('.').count() == 3
                    && version.split('.').all(|v| v.parse::<u32>().is_ok())
            })
        })
}

pub(crate) fn list(root: &Path, cache: bool, importing: bool) -> Result<Inventory> {
    check_plain(root)?;
    let mut entries = Vec::new();
    let mut handles = Vec::new();
    let mut dirs = Vec::new();
    if root.try_exists()? {
        for &sub in if cache { CACHE_DIRS } else { DATA_DIRS } {
            let dir = if sub.is_empty() {
                root.to_owned()
            } else {
                root.join(sub)
            };
            if !dir.try_exists()? {
                continue;
            }
            check_plain(&dir)?;
            handles.push(pin_dir(&dir)?);
            dirs.push(dir.clone());
            for item in fs::read_dir(&dir)? {
                let item = item?;
                let name = item.file_name();
                let Some(n) = name.to_str() else {
                    continue;
                };
                let owned = if cache {
                    is_cache(sub, n)
                } else {
                    let kind = file_kind(sub, n);
                    if importing {
                        kind == Kind::Import
                    } else {
                        kind != Kind::Unknown
                            || (sub.is_empty()
                                && super::retirement::owned_archive(&item.path(), n)?)
                    }
                };
                if !owned {
                    continue;
                }
                let file = item.path();
                check_plain(&file)?;
                ensure!(item.file_type()?.is_file(), "Unexpected data entry {n}");
                entries.push(file);
            }
        }
    }
    Ok(Inventory {
        root: root.to_owned(),
        entries,
        dirs,
        handles,
    })
}

pub(crate) struct Inventory {
    root: PathBuf,
    entries: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    handles: Vec<File>,
}
impl Inventory {
    pub(crate) fn copy_to(&self, destination: &Path) -> Result<()> {
        for file in &self.entries {
            let relative = file.strip_prefix(&self.root)?;
            let target = if relative == Path::new("nappilot.log")
                && !self.root.join("tenttimer.log").try_exists()?
            {
                destination.join("tenttimer.log")
            } else {
                destination.join(relative)
            };
            let bytes =
                read_bytes(file, FILE_LIMIT)?.context("Profile changed during migration")?;
            if target.try_exists()? {
                if relative == Path::new("settings.json") {
                    continue;
                }
                ensure!(
                    read_bytes(&target, FILE_LIMIT)?.as_ref() == Some(&bytes),
                    "Conflicting profile entry: {}",
                    relative.display()
                );
            } else {
                write_bytes(&target, &bytes)?;
            }
        }
        Ok(())
    }

    pub(crate) fn purge(self) -> Result<()> {
        for path in self.entries {
            check_plain(&path)?;
            fs::remove_file(&path)?;
        }
        // Drop each non-delete-sharing handle from leaves upward. Directory
        // removal never recurses; unknown or newly created files remain intact.
        for (dir, held) in self.dirs.into_iter().zip(self.handles).rev() {
            drop(held);
            check_plain(&dir)?;
            if let Err(e) = fs::remove_dir(&dir)
                && !matches!(
                    e.kind(),
                    std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
                )
            {
                return Err(e.into());
            }
        }
        Ok(())
    }
}
