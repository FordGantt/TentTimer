//! Profile transactions shared by the UI, schedule runners and setup.
mod mutex;
mod settings;
pub use mutex::{Claim, Lease, claim, lock, try_lock};
pub use settings::Settings;

use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{Error, ErrorKind, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::*;

pub fn check_plain(path: &Path) -> Result<()> {
    for ancestor in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(ancestor) {
            Ok(m) => ensure!(
                m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "Redirected profile entry: {}",
                ancestor.display()
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub fn ensure_dir(dir: &Path) -> Result<()> {
    check_plain(dir)?;
    fs::create_dir_all(dir)?;
    check_plain(dir)
}

pub fn read_bytes(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    let _txn = lock(path)?;
    check_plain(path)?;
    let mut bytes = Vec::new();
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(f.metadata()?.len() <= limit, "Profile entry too large");
    f.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Profile entry too large");
    Ok(Some(bytes))
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(bytes) = read_bytes(path, 128 * 1024 * 1024)? else {
        return Ok(None);
    };
    let payload = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(payload).map(Some).with_context(|| {
        format!(
            "Invalid JSON in {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    })
}
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    write_bytes(path, &serde_json::to_vec(value)?)
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut name = path.as_os_str().encode_wide().collect::<Vec<_>>();
    ensure!(!name.contains(&0), "Invalid path");
    name.push(0);
    Ok(name)
}

/// Only publication is retried on transient sharing violations. No caller's edit,
/// registration or power decision can be replayed by an interrupted file write.
pub fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let _txn = lock(path)?;
    let dir = path.parent().context("Missing parent directory")?;
    ensure_dir(dir)?;
    check_plain(path)?;
    if path.is_file()
        && fs::metadata(path)?.len() == bytes.len() as u64
        && read_bytes(path, bytes.len() as u64)?.as_deref() == Some(bytes)
    {
        return Ok(());
    }
    let nonce = Uuid::new_v4().simple();
    let name = dir.join(format!(".tt-{nonce}.tmp"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&name)?;
    let staged = Staged(name);
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    result?;
    let from = wide(&staged.0)?;
    let to = wide(path)?;
    for attempt in 0..5 {
        if unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } != 0
        {
            return Ok(());
        }
        let err = Error::last_os_error();
        if attempt == 4 || !matches!(err.raw_os_error(), Some(5 | 32 | 33)) {
            return Err(err.into());
        }
        std::thread::sleep(Duration::from_millis(15 << attempt));
    }
    bail!("Cannot publish profile entry")
}

pub fn log(dir: &Path, message: &str) {
    // A logging failure must not cancel an already acknowledged operation.
    let _ = try_log(dir, message);
}
fn try_log(dir: &Path, message: &str) -> Result<()> {
    let path = dir.join("tenttimer.log");
    let _log = lock(&path)?;
    ensure_dir(dir)?;
    check_plain(&path)?;
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() >= 4 * 1024 * 1024
    {
        let last = dir.join("tenttimer.log.1");
        check_plain(&last)?;
        fs::rename(&path, last)?;
    }
    let mut file = OpenOptions::new().append(true).create(true).open(&path)?;
    use std::os::windows::io::AsRawHandle;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1,
        "Shared log file"
    );
    writeln!(
        file,
        "{}  {}",
        chrono::Local::now().format("%F %T%.3f %:z"),
        message.replace(['\r', '\n'], " ")
    )?;
    Ok(())
}
