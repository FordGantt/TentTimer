//! A profile file is useful as a draft by itself. Its permissions are valid
//! only while its exact ciphertext matches a separately stored local grant.
use crate::model::{AutomationConfig, AutomationOptions};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_BYTES: usize = 16 * 1024 * 1024;
#[cfg(test)]
mod tests;
pub(crate) type Digest32 = [u8; 32];

pub(crate) trait Protection: Send + Sync {
    fn pin(&self, file: &Path, create: bool) -> Result<Vec<File>>;
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>>;
    fn unprotect(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
    fn read(&self, profile: &str) -> Result<Option<Digest32>>;
    fn commit(&self, profile: &str, digest: Digest32) -> Result<()>;
    fn remove(&self, profile: &str) -> Result<()>;
}

/// Scoped to one recording or one run. This token owns neither plaintext
/// presets nor OS handles. It is usable only while both independent checks
/// (external authorization and the exact bytes on disk) still agree.
pub(crate) struct LiveGrant(Digest32);

#[derive(Clone)]
pub struct AutomationStore {
    pub(crate) dir: PathBuf,
    protection: Arc<dyn Protection>,
}

impl AutomationStore {
    #[cfg(windows)]
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self::at(
            data_dir.as_ref(),
            Arc::new(crate::native::vault::WindowsProtection),
        )
    }

    fn at(data_dir: &Path, protection: Arc<dyn Protection>) -> Self {
        let dir = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        Self { dir, protection }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("automation").join("presets.dat")
    }
    fn pending(&self) -> PathBuf {
        self.dir.join("automation").join("presets.dat.pending")
    }

    pub fn exists(&self) -> bool {
        self.file().exists() || self.pending().exists()
    }

    pub fn load(&self) -> Result<AutomationConfig> {
        let _lease = tt_store::lock(&self.file())?;
        self.read_pinned(true)
    }

    /// Read-only setup preview. A committed, interrupted publication is
    /// inspected in place, without moving or replacing either original file.
    pub fn inspect(&self) -> Result<AutomationConfig> {
        let _lease = tt_store::lock(&self.file())?;
        self.read_pinned(false)
    }

    fn read_pinned(&self, publish: bool) -> Result<AutomationConfig> {
        let file = self.file();
        if !self
            .dir
            .join("automation")
            .try_exists()
            .context("UnsafeStorage")?
        {
            ensure!(
                self.protection.read(&profile_key(&file)?)?.is_none(),
                "ConfigInvalid"
            );
            return Ok(AutomationConfig::default());
        }
        let _pins = self.protection.pin(&file, false)?;
        self.read_current(publish)
    }

    /// Verify the requested operation against the decrypted, approved revision
    /// once, under the same lease as the digest check. A copied profile, an
    /// interrupted edit or a different set of permissions cannot mint a grant.
    pub(crate) fn grant(
        &self,
        revision: Uuid,
        permits: impl FnOnce(&AutomationConfig) -> bool,
    ) -> Result<LiveGrant> {
        ensure!(!revision.is_nil(), "Changed");
        let file = self.file();
        let _lease = tt_store::lock(&file)?;
        let _pins = self.protection.pin(&file, false)?;
        let (config, digest) = self.approved_current(true)?;
        ensure!(config.revision == revision && permits(&config), "Changed");
        digest.map(LiveGrant).ok_or_else(|| anyhow!("Changed"))
    }

    pub(crate) fn verify(&self, grant: &LiveGrant) -> bool {
        self.verify_inner(grant).is_ok()
    }

    fn verify_inner(&self, grant: &LiveGrant) -> Result<()> {
        let path = self.file();
        let _lease = tt_store::lock(&path)?;
        let _pins = self.protection.pin(&path, false)?;
        ensure!(
            self.protection.read(&profile_key(&path)?)? == Some(grant.0),
            "Changed"
        );
        let (mut file, mut remaining) = open_checked(&path)?.ok_or_else(|| anyhow!("Changed"))?;
        // Always hash the entire encrypted file. Never rely on size, timestamps
        // or a filesystem notification. Avoid a second decrypted copy, JSON
        // parsing and native DPAPI calls on every recorder pulse.
        let mut hash = Sha256::new();
        let mut buffer = [0; 32 * 1024];
        while remaining > 0 {
            let n = buffer.len().min(remaining);
            file.read_exact(&mut buffer[..n])?;
            hash.update(&buffer[..n]);
            remaining -= n;
        }
        let actual: Digest32 = hash.finalize().into();
        ensure!(actual == grant.0, "Changed");
        Ok(())
    }

    fn read_current(&self, publish: bool) -> Result<AutomationConfig> {
        self.approved_current(publish).map(|(config, _)| config)
    }

    fn approved_current(&self, publish: bool) -> Result<(AutomationConfig, Option<Digest32>)> {
        let file = self.file();
        let pending = self.pending();
        let approved = self.protection.read(&profile_key(&file)?)?;
        let main = read_bytes(&file);
        let bytes = if let Some(digest) = approved {
            match main {
                Ok(Some(bytes)) if sha(&bytes) == digest => bytes,
                // A transient sharing or I/O failure is not proof of corruption.
                Err(e) if e.to_string() != "ConfigInvalid" => return Err(e),
                _ => {
                    // The marker may have been committed before the staging file was
                    // published. A migration reads the source without completing its move.
                    let bytes = read_bytes(&pending)?.ok_or_else(|| anyhow!("ConfigInvalid"))?;
                    ensure!(sha(&bytes) == digest, "ConfigInvalid");
                    if publish {
                        fs::rename(&pending, &file).context("UnsafeStorage")?;
                    }
                    bytes
                }
            }
        } else {
            let Some(bytes) = main? else {
                return Ok((AutomationConfig::default(), None));
            };
            bytes
        };
        let plain = self.protection.unprotect(&bytes)?;
        ensure!((1..=MAX_BYTES).contains(&plain.len()), "ConfigInvalid");
        let mut config: AutomationConfig =
            serde_json::from_slice(&plain).map_err(|_| anyhow!("ConfigInvalid"))?;
        ensure!(
            !config.revision.is_nil() && config.validate().is_ok(),
            "ConfigInvalid"
        );
        config.options = config.options.normalize();
        if approved.is_none() {
            downgrade(&mut config);
        }
        Ok((config, approved))
    }

    pub fn save(&self, config: &AutomationConfig) -> Result<AutomationConfig> {
        config.validate()?;
        let file = self.file();
        let _lease = tt_store::lock(&file)?;
        let _pins = self.protection.pin(&file, true)?;
        ensure!(
            self.read_current(true)?.revision == config.revision,
            "Changed"
        );
        self.publish(config.clone())
    }

    /// Only after the user confirms a corrupt-store reset. Recheck under the
    /// write lease so a repaired or recoverable revision is never discarded.
    pub fn reset(&self) -> Result<AutomationConfig> {
        let file = self.file();
        let _lease = tt_store::lock(&file)?;
        if !self
            .dir
            .join("automation")
            .try_exists()
            .context("UnsafeStorage")?
        {
            ensure!(
                self.protection.read(&profile_key(&file)?)?.is_some(),
                "Changed"
            );
        }
        let _pins = self.protection.pin(&file, true)?;
        match self.read_current(false) {
            Ok(_) => bail!("Changed"),
            Err(e) if e.to_string() == "ConfigInvalid" => self.publish(AutomationConfig::default()),
            Err(e) => Err(e),
        }
    }

    fn publish(&self, mut config: AutomationConfig) -> Result<AutomationConfig> {
        config.revision = Uuid::new_v4();
        config.options = config.options.normalize();
        let plain = Zeroizing::new(serde_json::to_vec(&config)?);
        ensure!((1..=MAX_BYTES).contains(&plain.len()), "ConfigInvalid");
        let bytes = self.protection.protect(&plain)?;
        ensure!((1..=MAX_BYTES).contains(&bytes.len()), "ConfigInvalid");
        let file = self.file();
        let pending = self.pending();
        tt_store::write_bytes(&pending, &bytes)?;
        self.protection.commit(&profile_key(&file)?, sha(&bytes))?;
        fs::rename(pending, file)?;
        Ok(config)
    }

    /// Called once for a caller-approved source profile. The source is never
    /// changed. A destination with a committed revision always wins, even
    /// after an explicit reset. Empty/absent legacy stores need no new grant.
    pub fn import_legacy(&self, legacy_data_dir: impl AsRef<Path>) -> Result<bool> {
        let source = Self::at(legacy_data_dir.as_ref(), self.protection.clone());
        let old = source.file();
        let new = self.file();
        if profile_key(&old)? == profile_key(&new)? {
            return Ok(false);
        }
        // A deterministic order prevents opposed imports from deadlocking.
        let (a, b) = if old < new {
            (&old, &new)
        } else {
            (&new, &old)
        };
        let _first = tt_store::lock(a)?;
        let _second = tt_store::lock(b)?;
        if !self.read_pinned(true)?.revision.is_nil() {
            return Ok(false);
        }
        let config = source.read_pinned(false)?;
        if config.revision.is_nil() {
            return Ok(false);
        }
        let _pins = self.protection.pin(&new, true)?;
        ensure!(self.read_current(true)?.revision.is_nil(), "Changed");
        self.publish(config)?;
        Ok(true)
    }

    /// Remove just this product's grant for this exact data directory after
    /// the caller has obtained confirmation to uninstall and erase its data.
    pub fn delete_authority_for_uninstall(&self, confirmed: bool) -> Result<()> {
        if !confirmed {
            bail!("ConfirmationRequired");
        }
        let file = self.file();
        let _lease = tt_store::lock(&file)?;
        self.protection.remove(&profile_key(&file)?)
    }
}

fn sha(data: &[u8]) -> Digest32 {
    Sha256::digest(data).into()
}

fn profile_key(file: &Path) -> Result<String> {
    ensure!(file.is_absolute(), "UnsafeStorage");
    let name = file.to_str().ok_or_else(|| anyhow!("UnsafeStorage"))?;
    // Match StoreLease.Key(Path.GetFullPath(file).ToUpperInvariant()).
    let upper = crate::model::ordinal_upper(&name.replace('/', r"\"));
    Ok(format!("{:X}", Sha256::digest(upper.as_bytes())))
}

fn downgrade(config: &mut AutomationConfig) {
    // Guid.ToByteArray and new Guid(bytes) both use mixed-endian layout.
    let digest = sha(&config.revision.to_bytes_le());
    let mut revision = [0u8; 16];
    revision.copy_from_slice(&digest[..16]);
    config.revision = Uuid::from_bytes_le(revision);
    config.options = AutomationOptions {
        unlock_timeout_seconds: config.options.normalize().unlock_timeout_seconds,
        ..Default::default()
    };
    for preset in &mut config.presets {
        preset.requires_review = true;
        for step in &mut preset.steps {
            step.launch_identity = None;
            step.run_in_background = false;
        }
    }
}

fn open_checked(path: &Path) -> Result<Option<(File, usize)>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow::Error::from(e).context("UnsafeStorage")),
    };
    let meta = file.metadata().context("UnsafeStorage")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "UnsafeStorage"
        );
    }
    ensure!(
        meta.is_file() && (1..=MAX_BYTES as u64).contains(&meta.len()),
        "ConfigInvalid"
    );
    Ok(Some((file, meta.len() as usize)))
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    let Some((mut file, length)) = open_checked(path)? else {
        return Ok(None);
    };
    let mut bytes = vec![0u8; length];
    file.read_exact(&mut bytes).context("UnsafeStorage")?;
    Ok(Some(bytes))
}
