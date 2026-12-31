use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io::Error,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::null_mut,
};
use tt_store::{ensure_dir, lock};
use windows_sys::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Com::CoTaskMemFree, Diagnostics::ToolHelp::*, Threading::*},
        UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData, SHGetKnownFolderPath},
    },
    core::GUID,
};

#[derive(Clone, Debug)]
pub struct Profile {
    pub data: PathBuf,
    pub cache: PathBuf,
    pub isolated: bool,
    pub(crate) previous: PathBuf,
    pub(crate) original: PathBuf,
}

fn known(folder: &GUID) -> Result<PathBuf> {
    unsafe {
        let mut ptr = null_mut();
        let hr = SHGetKnownFolderPath(folder, 0, null_mut(), &mut ptr);
        ensure!(
            hr >= 0 && !ptr.is_null(),
            "Windows user folder unavailable (0x{hr:08X})"
        );
        let mut n = 0;
        while *ptr.add(n) != 0 {
            n += 1
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(ptr, n)));
        CoTaskMemFree(ptr.cast());
        ensure!(path.is_absolute(), "Invalid Windows user folder");
        Ok(path)
    }
}

impl Profile {
    pub fn user() -> Result<Self> {
        Ok(Self::from_folders(
            &known(&FOLDERID_RoamingAppData)?,
            &known(&FOLDERID_LocalAppData)?,
        ))
    }

    pub(crate) fn from_folders(roaming: &Path, local: &Path) -> Self {
        let previous = roaming.join("TentTimer");
        Profile {
            data: previous.join("v2"),
            // Velopack removes its entire legacy installation root on uninstall.
            cache: local.join("TentTimer-v2").join("cache"),
            isolated: false,
            previous,
            original: roaming.join("NapPilot"),
        }
    }

    pub fn application() -> Result<Self> {
        for env_name in ["TENTTIMER_DATA_DIR", "NAPPILOT_DATA_DIR"] {
            if let Some(folder) = env::var_os(env_name).filter(|v| !v.is_empty()) {
                let data = std::path::absolute(folder)?;
                ensure!(
                    data.parent().is_some(),
                    "Test data must have its own directory"
                );
                tt_store::check_plain(&data)?;
                return Ok(Self {
                    previous: data.join("v1"),
                    original: data.join("NapPilot"),
                    cache: data.join("cache"),
                    isolated: true,
                    data,
                });
            }
        }
        Self::user()
    }

    pub fn runner_guard(&self) -> Result<Running> {
        let _guard = lock(&self.data.join(".maintenance"))?;
        let gate = self
            .gate(false)
            .context("TentTimer maintenance in progress")?;
        Ok(Running { _gate: gate })
    }

    pub fn dispatch_guard(&self) -> Result<Running> {
        ensure!(
            !self.isolated,
            "Scheduled dispatch disabled for redirected profiles"
        );
        let _guard = lock(&self.data.join(".maintenance"))?;
        self.require_active()?;
        let running = Running {
            _gate: self.gate(false)?,
        };
        self.require_active()?;
        Ok(running)
    }

    fn gate(&self, exclusive: bool) -> Result<File> {
        // Do not use V2's active schedule files for lifecycle coordination.
        // Windows closes the last reference automatically on abnormal exit.
        let dir = if self.isolated {
            &self.data
        } else {
            &self.previous
        };
        ensure_dir(dir)?;
        let file = dir.join(".tenttimer-running-v2");
        tt_store::check_plain(&file)?;
        if !file.try_exists()? {
            File::create_new(&file)?;
        }
        Ok(OpenOptions::new()
            .read(true)
            .share_mode(if exclusive { 0 } else { FILE_SHARE_READ })
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(file)?)
    }
}

pub struct Running {
    _gate: File,
}
pub struct Maintenance {
    _legacy: LegacyReservation,
    file: Option<File>,
    path: PathBuf,
}
impl Drop for Maintenance {
    fn drop(&mut self) {
        self.file.take();
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_dir(dir);
        }
    }
}

pub fn begin_maintenance() -> Result<Maintenance> {
    let profile = Profile::user()?;
    let _guard = lock(&profile.data.join(".maintenance"))?;
    let file = profile
        .gate(true)
        .context("请先退出正在运行的 TentTimer / Exit TentTimer first")?;
    // The 1.x shell does not share the v2 maintenance gate.
    ensure!(
        !old_process_running()?,
        "请先退出旧版 TentTimer / Exit the previous version first"
    );
    Ok(Maintenance {
        _legacy: profile.reserve_legacy_shells()?,
        file: Some(file),
        path: profile.previous.join(".tenttimer-running-v2"),
    })
}

fn legacy_name(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    name.eq_ignore_ascii_case("TentTimer.exe") || name.eq_ignore_ascii_case("NapPilot.exe")
}

pub(crate) fn old_process_running() -> Result<bool> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error().into());
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut entry);
        let mut alive = false;
        while ok != 0 {
            let name = &entry.szExeFile;
            let n = name.iter().position(|&ch| ch == 0).unwrap_or(name.len());
            if entry.th32ProcessID != GetCurrentProcessId()
                && legacy_name(&OsString::from_wide(&name[..n]))
            {
                // A process in any session might own a shared legacy profile.
                alive = true;
                break;
            }
            ok = Process32NextW(snap, &mut entry);
        }
        let err = GetLastError();
        CloseHandle(snap);
        if !alive && err != ERROR_NO_MORE_FILES {
            bail!("Cannot enumerate applications: {err}")
        }
        Ok(alive)
    }
}

pub(crate) fn pin_dir(path: &Path) -> Result<File> {
    use std::os::windows::io::AsRawHandle;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY)
                == FILE_ATTRIBUTE_DIRECTORY,
        "Refusing redirected data directory"
    );
    Ok(file)
}
// 1.x identified a desktop instance by product, account and the first 12
// uppercase hex digits of SHA-256 over its original UTF-8 profile directory.
// Reserve both *old* names only during maintenance or while the real v2 tray owns its private claim.
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;
struct Legacy(HANDLE);
impl Drop for Legacy {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn reserve_legacy(dir: &Path) -> Result<Vec<Legacy>> {
    let old = dir.parent().context("Invalid desktop data path")?;
    let roaming = old.parent().context("Invalid user data path")?;
    let mut name = [0u16; 257];
    let mut n = name.len() as u32;
    if unsafe { GetUserNameW(name.as_mut_ptr(), &mut n) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let account = String::from_utf16(&name[..n.saturating_sub(1) as usize])?;
    let mut guards = Vec::with_capacity(2);
    for product in ["TentTimer", "NapPilot"] {
        let folder = roaming.join(product);
        let hash = format!("{:X}", Sha256::digest(folder.to_string_lossy().as_bytes()));
        let key = format!("{product}-{account}-{}", &hash[..12]);
        let wide: Vec<_> = key.encode_utf16().chain([0]).collect();
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        let error = unsafe { GetLastError() };
        if mutex.is_null() {
            return Err(std::io::Error::from_raw_os_error(error as _).into());
        }
        guards.push(Legacy(mutex));
        ensure!(
            error != ERROR_ALREADY_EXISTS,
            "请先退出旧版 TentTimer。 / Exit the previous TentTimer version first."
        );
    }
    Ok(guards)
}

pub struct LegacyReservation {
    _handles: Vec<Legacy>,
}
impl Profile {
    pub fn reserve_legacy_shells(&self) -> Result<LegacyReservation> {
        let handles = if self.isolated {
            Vec::new()
        } else {
            reserve_legacy(&Self::user()?.data)?
        };
        Ok(LegacyReservation { _handles: handles })
    }
}
