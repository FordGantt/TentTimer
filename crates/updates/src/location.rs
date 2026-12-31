//! Keep v2 executables out of directories managed by a v1 uninstaller.
//! Velopack removes the whole installation tree, including unknown subfolders.
use crate::files::Directory;
use crate::identity::{MARKER, PORTABLE_MARKER, require_user};
use crate::registry::{OLD_ARP, Registry, TITLE};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{System::Com::CoTaskMemFree, UI::Shell::*},
    core::GUID,
};

fn known(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let pointer = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None)?;
        let value = pointer.to_string();
        CoTaskMemFree(Some(pointer.0.cast()));
        Ok(PathBuf::from(value?))
    }
}

pub fn contains_path(parent: &Path, path: &Path) -> bool {
    // A sibling named "TentTimer 2" is safe. Do not use raw string prefixes.
    let key = parent.to_string_lossy().to_lowercase();
    parent.is_absolute()
        && parent.file_name().is_some()
        && path
            .ancestors()
            .any(|part| part.to_string_lossy().to_lowercase() == key)
}

pub fn validate_destination(
    root: &Path,
    local: &Path,
    roaming: &Path,
    previous: Option<&Path>,
) -> Result<()> {
    for reserved in [
        roaming.join(TITLE),
        roaming.join("NapPilot"),
        roaming.join("PowerPlan"),
        local.join(TITLE),
        local.join("TentTimer-v2"),
        local.join("NapPilot"),
    ] {
        ensure!(
            !contains_path(&reserved, root),
            "请将程序放在用户数据、缓存及旧版目录之外的独立文件夹。"
        );
    }
    ensure!(
        previous.is_none_or(|old| !contains_path(old, root)),
        "旧版卸载会删除整个旧安装目录。请在其外部选择独立文件夹。"
    );
    Ok(())
}

/// Check a normal desktop launch before migrating a profile or adopting tasks.
/// Developer builds have no deployment marker and do not own an installation.
pub fn validate_location(exe: &Path) -> Result<()> {
    let root = exe.parent().context("找不到程序位置。")?;
    if !root.join(MARKER).try_exists()? && !root.join(PORTABLE_MARKER).try_exists()? {
        return Ok(());
    }
    require_user()?;
    let previous = Registry::user()
        .string(OLD_ARP, "InstallLocation")?
        .map(PathBuf::from);
    validate_destination(
        root,
        &known(&FOLDERID_LocalAppData)?,
        &known(&FOLDERID_RoamingAppData)?,
        previous.as_deref(),
    )?;
    outside_legacy_tree(&Directory::open(root)?)
}

/// Look for a legacy installation even if its registry record and shortcuts
/// are missing. Only probe trusted, pinned ancestors, never a redirected child.
pub fn outside_legacy_tree(folder: &Directory) -> Result<()> {
    for part in folder
        .path
        .ancestors()
        .take_while(|p| p.file_name().is_some())
    {
        if std::fs::symlink_metadata(part.join("Update.exe")).is_err() {
            continue;
        }
        let current = part.join("current");
        let Ok(pinned) = Directory::open(&current) else {
            continue;
        };
        ensure!(
            std::fs::symlink_metadata(pinned.path.join("sq.version")).is_err(),
            "请勿将新版放进旧程序目录或其子目录，请另选空文件夹。"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_tree_and_data_are_excluded_but_not_siblings() {
        let local = Path::new(r"C:\Profile\Local");
        let roaming = Path::new(r"C:\Profile\Roaming");
        let old = Path::new(r"D:\我的 Apps\旧版");
        for bad in [
            r"C:\profile\LOCAL\tenttimer\other",
            r"C:\Profile\Local\TentTimer-v2\cache",
            r"C:\Profile\Roaming\TentTimer\v2",
            r"C:\Profile\Roaming\PowerPlan",
            r"D:\我的 Apps\旧版",
            r"D:\我的 apps\旧版\新程序\unrelated",
        ] {
            assert!(validate_destination(Path::new(bad), local, roaming, Some(old)).is_err());
        }
        for good in [
            r"D:\我的 Apps\旧版 2",
            r"C:\Profile\Local\Programs\TentTimer",
        ] {
            assert!(validate_destination(Path::new(good), local, roaming, Some(old)).is_ok());
        }
    }
}
