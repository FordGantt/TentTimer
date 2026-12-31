//! Installation, data import and per-user profile versioning. The application
//! never runs an import from a schedule callback or a non-default data directory.
mod files;
mod retirement;
mod scope;
mod tasks;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, Local, TimeDelta};
pub use scope::{LegacyReservation, Maintenance, Profile, Running, begin_maintenance};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, path::Path};
use tasks::{Registrations, WindowsTasks};
use tt_automation::AutomationStore;
use tt_scheduler::{RunRecord, Schedule};
use tt_store::{Settings, check_plain, ensure_dir, lock, log, read_json, write_bytes, write_json};

#[derive(Clone, Debug, Default)]
pub struct ProfileSummary {
    pub present: bool,
    pub previous_version: bool,
    pub schedules: usize,
    pub presets: usize,
}

const SCHEMA: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
struct Schema {
    product: String,
    version: u32,
    imported: Source,
    #[serde(default)]
    startup_pending: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Source {
    New,
    Previous,
    Original,
    Retained,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Activation {
    not_before: DateTime<FixedOffset>,
}

// Durable boundary between copying a v1 snapshot and editing its v2 runtime
// state. Registration and activation can legitimately change files post-copy.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImportProgress {
    source: Source,
    origin: Source,
    snapshot: Option<String>,
    transferred: bool,
}

fn is_previous(path: &Path) -> Result<bool> {
    if !path.join("schedules.json").try_exists()? {
        ensure_no_orphaned_runs(path)?;
    }
    for file in [
        "settings.json",
        "schedules.json",
        "history.json",
        "automation/presets.dat",
        "automation/presets.dat.pending",
        "shutdown-audit/options.json",
    ] {
        if path.join(file).try_exists()? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn ensure_no_orphaned_runs(dir: &Path) -> Result<()> {
    ensure!(
        !files::has_checkpoints(dir)?,
        "计划清单丢失，仍有执行记录。请先恢复 schedules.json。 / Restore the missing schedules.json before migration."
    );
    Ok(())
}

fn validate(dir: &Path) -> Result<Vec<Schedule>> {
    let schedules: Vec<Schedule> = match read_json(&dir.join("schedules.json"))? {
        Some(plans) => plans,
        None => {
            ensure_no_orphaned_runs(dir)?;
            // Early releases did not create the file until the first plan.
            // A seeded v2 profile always has a manifest, even for zero plans.
            ensure!(
                !dir.join("profile.json").try_exists()?
                    && !dir.join(".seeded-v2.json").try_exists()?,
                "Missing schedules.json"
            );
            Vec::new()
        }
    };
    let mut seen = HashSet::new();
    for plan in &schedules {
        ensure!(
            !plan.id.is_nil() && seen.insert(plan.id),
            "Invalid or duplicate schedule ID"
        );
        let rec = &plan.recurrence;
        ensure!(
            rec.date.is_some() == rec.days.is_empty() && rec.days.iter().all(|&v| v < 7),
            "Invalid schedule recurrence"
        );
    }
    tt_scheduler::validate_checkpoints(dir, &schedules)?;
    let _: Option<Vec<RunRecord>> = read_json(&dir.join("history.json"))?;
    Ok(schedules)
}

impl Profile {
    fn schema(&self) -> Result<Option<Schema>> {
        let doc: Option<Schema> = read_json(&self.data.join("profile.json"))?;
        if let Some(d) = &doc {
            ensure!(
                d.product == "TentTimer" && d.version == SCHEMA,
                "Unsupported TentTimer profile. Use a compatible version."
            );
        }
        Ok(doc)
    }
    fn source(&self) -> Result<Source> {
        if self.schema()?.is_some() {
            return Ok(Source::Retained);
        }
        if self.isolated {
            return Ok(Source::New);
        }
        let tt = is_previous(&self.previous)?;
        let original = is_previous(&self.original)?;
        ensure!(
            !tt || !original || !self.original.join("schedules.json").try_exists()?,
            "Two existing schedule profiles. Check TentTimer and NapPilot before importing."
        );
        Ok(if tt {
            Source::Previous
        } else if original {
            Source::Original
        } else {
            Source::New
        })
    }
    fn path_for(&self, source: Source) -> &Path {
        match source {
            Source::Previous => &self.previous,
            Source::Original => &self.original,
            _ => &self.data,
        }
    }
    fn inspect(&self) -> Result<ProfileSummary> {
        let source = self.source()?;
        let dir = self.path_for(source);
        let present = source != Source::New;
        if !present {
            return Ok(ProfileSummary::default());
        }
        let schedules = validate(dir)?.len();
        let store = AutomationStore::new(dir);
        let presets = if store.exists() {
            store.inspect()?.presets.len()
        } else {
            0
        };
        Ok(ProfileSummary {
            present,
            previous_version: source != Source::Retained,
            schedules,
            presets,
        })
    }

    fn seed(&self, source: Source) -> Result<()> {
        let dir = self.path_for(source);
        if source == Source::Retained {
            Settings::load(dir)?;
            validate(dir)?;
            return Ok(());
        }
        if source != Source::New {
            validate(dir)?;
        }
        let mut settings = if dir.join("settings.json").try_exists()? {
            // Some early profiles omitted DryRun. They cannot silently authorize
            // a live action while transitioning to the new engine.
            let mut value: serde_json::Value =
                read_json(&dir.join("settings.json"))?.context("Missing settings")?;
            let object = value.as_object_mut().context("Invalid settings")?;
            if object.contains_key("ReminderSeconds") {
                object.remove("ShutdownGraceSeconds");
            }
            object
                .entry("DryRun")
                .or_insert(serde_json::Value::Bool(true));
            serde_json::from_value(value)?
        } else {
            Settings {
                dry_run: source != Source::New || cfg!(debug_assertions),
                ..Settings::default()
            }
        };
        if self.isolated {
            settings.dry_run = true;
            settings.check_for_updates = false;
        }
        if source != Source::New {
            settings.start_at_sign_in_default_applied = true;
            let source_files = files::list(dir, false, true)?;
            source_files.copy_to(&self.data)?;
            let automation = AutomationStore::new(&self.data);
            if AutomationStore::new(dir).exists() {
                automation
                    .import_legacy(dir)
                    .context("Cannot migrate existing wake presets")?;
                automation.load()?;
            }
        }
        settings.save(&self.data)?;
        if !self.data.join("schedules.json").try_exists()? {
            write_json(&self.data.join("schedules.json"), &Vec::<Schedule>::new())?;
        }
        validate(&self.data)?;
        Ok(())
    }

    fn install(&self, import: bool, tasks: &dyn Registrations) -> Result<()> {
        self.activate(import, tasks, false)
    }

    // Setup owns the login choice for installed copies. The portable app must
    // carry the existing v1 login choice across its own first-run boundary.
    fn activate(&self, import: bool, tasks: &dyn Registrations, portable: bool) -> Result<()> {
        let _gate = lock(&self.data.join("profile.json"))?;
        let detected = self.source()?;
        let source = match (detected, import) {
            (Source::Previous | Source::Original, false) => Source::New,
            _ => detected,
        };
        let path = self.data.join(".migration-v2.json");
        let pending: Option<Source> = read_json(&path)?;
        if let Some(prior) = pending {
            ensure!(
                prior == source || source == Source::Retained,
                "Incomplete profile migration. Retry the same import choice."
            );
        } else if source != Source::Retained && !self.isolated {
            ensure!(
                !is_previous(&self.data)?,
                "V2 profile found without a valid version marker. Check data before continuing."
            );
        }
        ensure_dir(&self.data)?;
        if source != Source::Retained {
            write_json(&path, &source)?;
        }
        let checkpoint = self.data.join(".seeded-v2.json");
        let done: Option<ImportProgress> = read_json(&checkpoint)?;
        let old = retirement::Snapshot::capture(
            self,
            detected,
            done.as_ref().and_then(|d| d.snapshot.as_deref()),
        )?;
        let snapshot = old.as_ref().map(retirement::Snapshot::key);
        let mut transferred = false;
        if source != Source::Retained
            && let Some(stage) = done
        {
            ensure!(
                pending == Some(stage.source)
                    && source == stage.source
                    && detected == stage.origin
                    && snapshot == stage.snapshot,
                "Cannot resume an inconsistent profile migration"
            );
            ensure!(
                self.data.join("settings.json").is_file()
                    && self.data.join("schedules.json").is_file(),
                "Migration snapshot is incomplete"
            );
            self.seed(Source::Retained)?;
            let migrated = AutomationStore::new(&self.data);
            if migrated.exists() || AutomationStore::new(self.path_for(source)).exists() {
                ensure!(migrated.exists(), "Missing wake preset migration snapshot");
                migrated.load()?;
            }
            transferred = stage.transferred;
        } else {
            self.seed(source)
                .context("Profile migration failed; original files kept")?;
            if source != Source::Retained {
                write_json(
                    &checkpoint,
                    &ImportProgress {
                        source,
                        origin: detected,
                        snapshot: snapshot.clone(),
                        transferred: false,
                    },
                )?;
            }
        }
        let mut schema = self.schema()?.unwrap_or(Schema {
            product: "TentTimer".into(),
            version: SCHEMA,
            imported: source,
            startup_pending: portable && source == Source::Previous,
        });
        if !portable {
            schema.startup_pending = false;
        }
        self.block_dispatch(!validate(&self.data)?.is_empty())?;
        // An interrupted install leaves registration disabled. Retrying is
        // idempotent and starts with an identical, already validated snapshot.
        if detected != Source::New && source == Source::New {
            tasks.detach(self.path_for(detected))?;
        }
        if source != Source::New {
            let original_dir = if transferred {
                &self.data
            } else {
                self.path_for(source)
            };
            tasks.take_over(original_dir)?;
            if !transferred && source != Source::Retained {
                write_json(
                    &checkpoint,
                    &ImportProgress {
                        source,
                        origin: detected,
                        snapshot,
                        transferred: true,
                    },
                )?;
            }
        }
        // The OS now targets v2. Pause the legacy schedule store *before*
        // reconciling v2, so a failed arm cannot let 1.x silently recreate a
        // parallel task. Keep the original bytes and the transfer checkpoint.
        if let Some(previous) = old {
            previous
                .retire()
                .context("Could not disable legacy schedules; exit the old app and retry")?;
        }
        tasks.arm().context("Could not restore all schedules. Keep both profiles, exit both apps and retry the same installation.")?;
        write_json(&self.data.join("profile.json"), &schema)?;
        for file in [checkpoint, path] {
            if file.try_exists()? {
                fs::remove_file(file)?;
            }
        }
        fs::remove_file(self.data.join("detached.state"))?;
        log(
            &self.data,
            &format!("Profile v{SCHEMA} ready ({source:?}); earliest runs protected"),
        );
        Ok(())
    }

    /// Retry only an interrupted v1 portable login handoff. Never replay it
    /// over a later choice made in Settings or in the installation wizard.
    pub fn finish_login_transfer(&self, transfer: impl FnOnce() -> Result<()>) -> Result<()> {
        if self.isolated {
            return Ok(());
        }
        let path = self.data.join("profile.json");
        let _gate = lock(&path)?;
        let mut schema = self
            .schema()?
            .context("Cannot identify the active profile")?;
        if schema.startup_pending && schema.imported == Source::Previous {
            transfer()?;
            schema.startup_pending = false;
            write_json(&path, &schema)?;
        }
        Ok(())
    }

    fn block_dispatch(&self, restoring_schedules: bool) -> Result<()> {
        write_bytes(&self.data.join("detached.state"), b"inactive")?;
        let activation = Activation {
            // Only restored actions need the two-minute grace period. A new
            // profile should accept a plan for the very next clock minute.
            not_before: Local::now().fixed_offset()
                + if restoring_schedules {
                    TimeDelta::minutes(2)
                } else {
                    TimeDelta::zero()
                },
        };
        write_json(&self.data.join("activation.json"), &activation)
    }

    fn uninstall(&self, purge: bool, tasks: &dyn Registrations) -> Result<()> {
        let _gate = lock(&self.data.join("profile.json"))?;
        let mut remove = Vec::new();
        let mut authorities = Vec::new();
        if purge {
            // Detaching a verified installation must remain possible even
            // when profile metadata cannot be decoded. Destructive cleanup
            // still requires an unambiguous format and provenance.
            let schema = self.schema()?;
            let mut dirs = vec![&self.data, &self.previous];
            if schema
                .as_ref()
                .is_some_and(|d| d.imported == Source::Original)
            {
                dirs.push(&self.original);
            }
            for dir in dirs {
                remove.push(files::list(dir, false, false)?);
                // The per-profile authorization can outlive a lost or
                // damaged presets file. Its key is derived from this path.
                authorities.push(dir);
            }
            remove.push(files::list(&self.cache, true, false)?);
        }
        if self.data.try_exists()? {
            write_bytes(&self.data.join("detached.state"), b"inactive")?;
        }
        tasks.unregister()?;
        if purge {
            for directory in authorities {
                tasks.forget_preset_grant(directory)?;
            }
            for items in remove {
                items.purge()?;
            }
            // The dispatch barrier may have been created after inventory.
            let barrier = self.data.join("detached.state");
            if barrier.try_exists()? {
                check_plain(&barrier)?;
                fs::remove_file(barrier)?;
                let _ = fs::remove_dir(&self.data);
            }
            if let Some(parent) = self.cache.parent() {
                let _ = fs::remove_dir(parent);
            }
        }
        Ok(())
    }

    fn verify_active_files(&self) -> Result<()> {
        let plans = self.data.join("schedules.json");
        check_plain(&plans)?;
        ensure!(plans.is_file(), "Missing schedules.json");
        Settings::load(&self.data)?;
        Ok(())
    }

    fn require_active(&self) -> Result<()> {
        let _gate = lock(&self.data.join("profile.json"))?;
        ensure!(
            self.schema()?.is_some() && !self.data.join("detached.state").try_exists()?,
            "Schedule dispatch disabled during migration or after uninstall"
        );
        self.verify_active_files()
    }

    /// Alternate profiles are permanently isolated: no Windows registration,
    /// live power changes, startup, real automation or automatic updates.
    pub fn prepare_app(&self, exe: &Path, scheduled: bool) -> Result<()> {
        ensure!(
            !scheduled || !self.isolated,
            "Ignoring non-user schedule profile"
        );
        if scheduled {
            return self.require_active();
        }
        let _gate = lock(&self.data.join("profile.json"))?;
        let schema = self.schema()?;
        if self.isolated {
            ensure_dir(&self.data)?;
            if schema.is_none() {
                self.seed(Source::New)?;
                write_json(
                    &self.data.join("profile.json"),
                    &Schema {
                        product: "TentTimer".into(),
                        version: SCHEMA,
                        imported: Source::New,
                        startup_pending: false,
                    },
                )?;
            }
            return Ok(());
        }
        if schema.is_none() || self.data.join("detached.state").try_exists()? {
            if schema.is_none() && self.source()? != Source::New {
                // Portable upgrades can also overlap a 1.x callback process,
                // which (unlike the tray) does not reserve an instance mutex.
                ensure!(
                    !scope::old_process_running()?,
                    "请先退出旧版 TentTimer / Exit the previous version first"
                );
            }
            self.activate(true, &WindowsTasks::new(&self.data, exe), true)?;
        }
        self.verify_active_files()
    }
}

pub fn inspect_profile() -> Result<ProfileSummary> {
    Profile::user()?.inspect()
}

fn check_exe(exe: &Path) -> Result<()> {
    ensure!(
        exe.is_absolute()
            && exe
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("TentTimer.exe")),
        "Invalid application target"
    );
    Ok(())
}
pub fn prepare_install(import: bool, exe: &Path) -> Result<()> {
    check_exe(exe)?;
    let profile = Profile::user()?;
    profile.install(import, &WindowsTasks::new(&profile.data, exe))
}
pub fn prepare_uninstall(purge: bool, exe: &Path) -> Result<()> {
    check_exe(exe)?;
    let profile = Profile::user()?;
    profile.uninstall(purge, &WindowsTasks::new(&profile.data, exe))
}

#[cfg(test)]
mod tests;

#[cfg(feature = "isolated-tests")]
pub mod isolated_test;
