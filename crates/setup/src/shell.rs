//! Shell links are serialized in memory. We never resolve a missing shortcut,
//! ask Explorer to search for a new target, or save over a foreign .lnk.
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Threading::CreateMutexW},
        UI::Shell::*,
    },
    core::{GUID, Interface, PCWSTR, w},
};

use crate::{
    files::{Directory, same, wide},
    package::APP_NAME,
    registry::{LOGIN, OLD_ARP, RUN, Registry, TITLE},
};

pub const LINK: &str = "TentTimer.lnk";
pub const MAX_LINK: u64 = 1 << 20;
pub struct Apartment;
impl Apartment {
    pub fn enter() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

pub struct Instance(HANDLE);
impl Instance {
    pub fn single() -> Result<Self> {
        let handle =
            unsafe { CreateMutexW(None, false, w!("Local\\FordGantt.TentTimer.Setup.2"))? };
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let instance = Self(handle);
        ensure!(!exists, "已有一个 TentTimer 安装或卸载向导正在运行。");
        Ok(instance)
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub(crate) fn known(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let pointer = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?;
        let value = pointer.to_string();
        CoTaskMemFree(Some(pointer.0.cast()));
        Ok(PathBuf::from(value?))
    }
}

#[derive(Clone)]
pub struct Locations {
    pub local: PathBuf,
    pub roaming: PathBuf,
    pub desktop: PathBuf,
    pub start: PathBuf,
    pub temp: PathBuf,
}
impl Locations {
    pub fn user() -> Result<Self> {
        let local = known(&FOLDERID_LocalAppData)?;
        let temp = local.join("Temp");
        Ok(Self {
            local,
            roaming: known(&FOLDERID_RoamingAppData)?,
            desktop: known(&FOLDERID_Desktop)?,
            start: known(&FOLDERID_Programs)?,
            temp,
        })
    }
    pub fn default_path(&self) -> PathBuf {
        self.local.join(r"Programs\TentTimer")
    }
    pub fn valid_root(&self, path: &Path, old: Option<&Path>) -> Result<()> {
        tt_updates::location::validate_destination(path, &self.local, &self.roaming, old)?;
        let text = path.to_string_lossy().to_lowercase();
        ensure!(
            text.encode_utf16().count() <= 190 && path.file_name().is_some(),
            "请选择磁盘中的独立文件夹，路径长度不超过 190 个字符。"
        );
        ensure!(
            !text.contains('%'),
            "为避免 Windows 计划任务展开环境变量，请选择不含 % 的路径。"
        );
        ensure!(
            ![
                &self.local,
                &self.roaming,
                &self.desktop,
                &self.start,
                &self.temp
            ]
            .iter()
            .any(|folder| same(folder, path)),
            "请为 TentTimer 选择单独的安装文件夹。"
        );
        Ok(())
    }
    pub fn discover(&self, store: Registry, current: &Path) -> Vec<Previous> {
        let mut candidates = vec![self.local.join(TITLE), self.default_path()];
        if let Some(p) = current.parent() {
            candidates.push(p.to_owned());
        }
        if let Ok(Some(path)) = store.string(OLD_ARP, "InstallLocation") {
            candidates.push(PathBuf::from(path));
        }
        let mut references = vec![];
        for name in [TITLE, LOGIN] {
            if let Ok(Some(value)) = store.string(RUN, name)
                && let Some(path) = login_path(&value)
            {
                references.push(path);
            }
        }
        for directory in [&self.desktop, &self.start] {
            if let Ok(link) = Directory::open(directory)
                .and_then(|d| d.read(LINK, MAX_LINK))
                .and_then(|bytes| read_link(&bytes))
            {
                references.push(link);
            }
        }
        for path in references {
            if let Some(parent) = path.parent() {
                candidates.push(parent.to_owned());
                if parent
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("current"))
                    && let Some(base) = parent.parent()
                {
                    candidates.push(base.to_owned());
                    if base
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("Resources"))
                        && let Some(outer) = base.parent()
                    {
                        candidates.push(outer.to_owned());
                    }
                }
            }
        }
        let mut found = Vec::<Previous>::new();
        for path in candidates {
            if !found.iter().any(|old| same(&old.root, &path))
                && let Some(previous) = Previous::detect(&path)
            {
                found.push(previous);
            }
        }
        found
    }
}

pub use tt_updates::login_path;

fn link_object() -> Result<IShellLinkW> {
    Ok(unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? })
}

pub fn make_link(exe: &Path) -> Result<Vec<u8>> {
    let link = link_object()?;
    let name = wide(exe);
    let cwd = wide(exe.parent().context("主程序路径不完整。")?);
    let bytes = unsafe {
        link.SetPath(PCWSTR(name.as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(cwd.as_ptr()))?;
        link.SetIconLocation(PCWSTR(name.as_ptr()), 0)?;
        link.SetDescription(w!("TentTimer"))?;
        let stream = SHCreateMemStream(None).context("无法创建快捷方式。")?;
        link.cast::<IPersistStream>()?.Save(&stream, true)?;
        let mut stats = STATSTG::default();
        stream.Stat(&mut stats, STATFLAG_NONAME)?;
        ensure!(
            (76..=MAX_LINK).contains(&stats.cbSize),
            "快捷方式大小异常。"
        );
        let mut bytes = vec![0; stats.cbSize as usize];
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut read = 0;
        stream
            .Read(
                bytes.as_mut_ptr().cast(),
                bytes.len() as u32,
                Some(&mut read),
            )
            .ok()?;
        ensure!(read as usize == bytes.len(), "快捷方式写入不完整。");
        bytes
    };
    ensure!(same(&read_link(&bytes)?, exe), "快捷方式目标不匹配。");
    Ok(bytes)
}

pub fn read_link(bytes: &[u8]) -> Result<PathBuf> {
    ensure!(
        (76..=MAX_LINK).contains(&(bytes.len() as u64)),
        "快捷方式格式无效。"
    );
    let link = link_object()?;
    let mut path = vec![0u16; 32768];
    let mut args = vec![0u16; 32768];
    unsafe {
        let stream = SHCreateMemStream(Some(bytes)).context("无法读取快捷方式。")?;
        link.cast::<IPersistStream>()?.Load(&stream)?;
        link.GetPath(&mut path, ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        link.GetArguments(&mut args)?;
    }
    let end = path
        .iter()
        .position(|&unit| unit == 0)
        .context("快捷方式路径过长。")?;
    ensure!(args[0] == 0, "快捷方式包含自定义参数。");
    let raw = PathBuf::from(String::from_utf16(&path[..end])?);
    ensure!(
        raw.is_absolute()
            && raw
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(APP_NAME)),
        "快捷方式指向其他程序。"
    );
    Ok(raw)
}

#[derive(Clone)]
pub struct Previous {
    pub root: PathBuf,
    pub label: &'static str,
    pub targets: Vec<PathBuf>,
    managed: Option<PathBuf>,
}

fn old_manifest(bytes: Vec<u8>) -> bool {
    let Ok(xml) = String::from_utf8(bytes) else {
        return false;
    };
    !xml.contains("<!")
        && xml.matches("<id>").count() == 1
        && [
            "<id>TentTimer</id>",
            "<mainExe>TentTimer.exe</mainExe>",
            "<authors>FordGantt</authors>",
        ]
        .iter()
        .all(|required| xml.lines().any(|line| line.trim() == *required))
}

impl Previous {
    pub fn managed_path(&self, path: &Path) -> bool {
        self.managed
            .as_ref()
            .is_some_and(|dir| tt_updates::location::contains_path(dir, path))
    }

    /// Detection is a hint for defaults and migration. No legacy program files
    /// are ever moved, removed, or executed by this installer.
    pub fn detect(path: &Path) -> Option<Self> {
        let dir = Directory::open(path).ok()?;
        let exe = path.join(APP_NAME);
        let launcher = dir.file(APP_NAME, false).ok().flatten().is_some();
        if launcher
            && dir
                .read("TentTimer.portable", 64)
                .is_ok_and(|data| tt_updates::identity::portable_marker(&data))
        {
            return Some(Self {
                root: path.into(),
                label: "TentTimer 2 便携版",
                targets: vec![exe],
                managed: None,
            });
        }
        for resources in [path.join("Resources"), path.to_owned()] {
            let Ok(container) = Directory::open(&resources) else {
                continue;
            };
            let Ok(current) = Directory::open(&resources.join("current")) else {
                continue;
            };
            let portable = container.file(".portable", false).ok().flatten().is_some();
            if (!same(path, &resources) && !(portable && launcher))
                || !container
                    .file("Update.exe", false)
                    .is_ok_and(|file| file.is_some())
                || !current
                    .file(APP_NAME, false)
                    .is_ok_and(|file| file.is_some())
                || !current.read("sq.version", 65536).is_ok_and(old_manifest)
            {
                continue;
            }
            let mut targets = vec![current.path.join(APP_NAME)];
            if launcher {
                targets.push(exe.clone());
            }
            if !same(path, &resources) && container.file(APP_NAME, false).ok().flatten().is_some() {
                targets.push(resources.join(APP_NAME));
            }
            return Some(Self {
                root: path.into(),
                label: if portable {
                    "旧版便携版"
                } else {
                    "旧版安装版"
                },
                targets,
                managed: Some(path.to_owned()),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{APPROVED, Sandbox, Value};
    #[test]
    fn shortcut_round_trip_and_scoped_registration() -> Result<()> {
        let _com = Apartment::enter()?;
        let path =
            crate::test_area().join(format!("tt-测试 安装-{}", uuid::Uuid::new_v4().simple()));
        let dir = Directory::create(&path)?;
        dir.create_new(APP_NAME, b"simulated")?;
        let target = path.join(APP_NAME);
        let bytes = make_link(&target)?;
        assert!(same(&read_link(&bytes)?, &target));
        assert!(read_link(&[0; 120]).is_err());
        let sandbox = Sandbox::new()?;
        let registry = sandbox.registry();
        let mut tx = registry.transaction()?;
        let command = format!("\"{}\" --tray", target.display());
        tx.put(RUN, TITLE, None, Some(&Value::sz(&command)))?;
        tx.put(APPROVED, TITLE, None, Some(&Value::disabled_sample()))?;
        assert_eq!(
            login_path(&registry.string(RUN, TITLE)?.unwrap()),
            Some(target)
        );
        assert!(registry.read(APPROVED, TITLE)?.unwrap().disabled());
        tx.rollback()?;
        assert!(registry.read(RUN, TITLE)?.is_none());
        assert!(registry.read(APPROVED, TITLE)?.is_none());
        dir.file(APP_NAME, true)?.unwrap().delete()?;
        Ok(())
    }
}
