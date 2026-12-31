//! Current-user update workers. Installed updates execute only the verified
//! newer Setup from our release cache. Portable updates use a byte-identical
//! copy of the running app, never an executable supplied by a local manifest.
use crate::{
    check::READY,
    files::{Changes, Directory, HeldFile, digest, preserve_document, same},
    handoff::{self, Parent},
    identity::{self, APP_NAME, Edition, Installed, MAX_BINARY, SETUP_NAME, VERSION},
    portable::Payload,
    registry::Registry,
    release::{self, MAX_RELEASE, Version},
    timing::{Failure, Kind, TIMER, error_key},
    trust::{self, Product},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{env, ffi::OsString, path::Path, process::Command};

const WORKER: &str = "TentTimer-UpdateWorker.exe";
const RECEIPT: &str = "update-worker.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    product: String,
    image: String,
}
impl Receipt {
    fn read(receipt: &mut HeldFile) -> Result<Self> {
        let data: Self = serde_json::from_slice(&receipt.read(512)?)?;
        ensure!(
            data.product == "TentTimer.UpdateWorker"
                && data.image.len() == 64
                && data.image.bytes().all(|b| b.is_ascii_hexdigit()),
            "更新助手标识无效。"
        );
        Ok(data)
    }
}

/// This receipt identifies leftovers in the dedicated cache only. It cannot
/// authorize process creation, an update, or any variable pathname.
pub fn clean_helper(folder: &Directory) -> Result<()> {
    let Some(mut receipt) = folder.file(RECEIPT, true)? else {
        return Ok(());
    };
    let previous = Receipt::read(&mut receipt)?;
    if let Some(mut worker) = folder.file(WORKER, true)? {
        ensure!(
            worker.hash(MAX_BINARY)? == previous.image,
            "已有同名程序，未覆盖。"
        );
        worker.delete()?;
    }
    receipt.delete()
}

fn copy_helper(folder: &Directory, old: &[u8]) -> Result<HeldFile> {
    clean_helper(folder)?;
    let hash = digest(old);
    let tag = Receipt {
        product: "TentTimer.UpdateWorker".into(),
        image: hash.clone(),
    };
    let mut update = Changes::default();
    update.replace(folder, RECEIPT, None, Some(&serde_json::to_vec(&tag)?))?;
    update.replace(folder, WORKER, None, Some(old))?;
    update.commit(&mut vec![]);
    let mut active = folder.file(WORKER, false)?.context("更新助手写入失败。")?;
    ensure!(active.hash(MAX_BINARY)? == hash, "更新助手校验失败。");
    Ok(active)
}

/// Verify the embedded program before the active client exits. Use a
/// pinned temporary image because WinVerifyTrust needs a path to the PE.
/// Roll it back immediately, then recheck the installed image in the worker.
pub(crate) fn verify_portable_image(
    folder: &Directory,
    payload: &Payload,
    version: &str,
    signed: bool,
) -> Result<()> {
    let name = format!(".tt-{}.exe", uuid::Uuid::new_v4().simple());
    let mut tx = Changes::default();
    tx.replace_image(folder, &name, None, payload.image())?;
    let mut file = folder.file(&name, false)?.context("更新映像不可用。")?;
    let checked = trust::inspect(&mut file, Product::Program, version, signed);
    drop(file);
    tx.rollback()?;
    checked.map(|_| ())
}

fn check_installed_files(root: &Directory) -> Result<()> {
    let manifest = Installed::find(Registry::user())?
        .context("原安装记录已丢失。")?
        .manifest;
    ensure!(
        same(&manifest.root, &root.path) && manifest.version == VERSION,
        "目标安装已更改。"
    );
    let mut extra = 0;
    for (name, expected) in [
        (identity::LIC_NAME, manifest.license),
        (identity::NOTICE_NAME, manifest.notice),
    ] {
        if let Some(mut file) = root.file(name, true)? {
            let bytes = file.read(16 << 20)?;
            if digest(&bytes) != expected {
                extra += preserve_document(root, name, VERSION, &bytes, None)?;
            }
        }
    }
    ensure!(root.free_bytes()? > extra + (1 << 20), "安装磁盘空间不足。");
    Ok(())
}

pub fn apply(exe: &Path, restart: bool) -> Result<bool> {
    if READY.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return Ok(false);
    }
    let profile = tt_lifecycle::Profile::user()?;
    let _lease = tt_store::try_lock(&profile.cache.join(TIMER))?.context("更新检查尚未结束。")?;
    let ready = READY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(ready) = ready else { return Ok(false) };
    let asset = ready.asset;
    ensure!(
        same(&ready.exe, exe)
            && identity::current(exe)? == asset.edition
            && Version::parse(&asset.version)? > Version::parse(VERSION)?,
        "当前程序与已下载的更新不匹配。"
    );
    let folder = Directory::open(&profile.cache.join("updates"))?;
    let mut package = folder
        .file(&asset.filename(), false)?
        .context("下载的更新文件已不存在。")?;
    ensure!(
        package.hash(MAX_RELEASE)? == asset.hash,
        Failure::new(Kind::Invalid)
    );
    let root = Directory::open(exe.parent().context("程序目录无效。")?)?;
    let signed_program = trust::program(&root, VERSION, false)?;
    match asset.edition {
        Edition::Installed => {
            check_installed_files(&root)?;
            let mut previous = root
                .file(SETUP_NAME, false)?
                .context("原卸载程序已丢失。")?;
            let signed_installer =
                trust::inspect(&mut previous, Product::Installer, VERSION, false)?;
            trust::inspect(
                &mut package,
                Product::Installer,
                &asset.version,
                signed_installer || signed_program,
            )?;
            handoff::start(&package.path, &asset, restart)?;
        }
        Edition::Portable => {
            let payload = Payload::parse(&package.read(MAX_RELEASE)?)
                .map_err(|e| Failure::annotate(e, Kind::Invalid))?;
            payload.preflight(&root)?;
            verify_portable_image(&folder, &payload, &asset.version, signed_program)?;
            drop(payload);
            let image = root.read(APP_NAME, MAX_BINARY)?;
            let helper = copy_helper(&folder, &image)?;
            handoff::start(&helper.path, &asset, restart)?;
        }
    }
    *READY.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(true)
}

struct Staged {
    owner: Parent,
    root: Directory,
    original: String,
    signed_program: bool,
    _cache: Directory,
    package: HeldFile,
}
impl Staged {
    fn receive(edition: Edition) -> Result<Self> {
        identity::require_user()?;
        let owner = Parent::bind()?;
        let profile = tt_lifecycle::Profile::user()?;
        let cache = Directory::open(&profile.cache.join("updates"))?;
        let expected = release::filename(&owner.version, edition);
        let worker = if edition == Edition::Portable {
            WORKER
        } else {
            expected.as_str()
        };
        ensure!(
            same(&env::current_exe()?, &cache.path.join(worker)),
            "更新进程不在指定缓存位置。"
        );
        let root = Directory::open(owner.exe.parent().context("原程序目录无效。")?)?;
        let mut program = root.file(APP_NAME, false)?.context("原程序不存在。")?;
        let original = program.hash(MAX_BINARY)?;
        let target = Version::parse(&owner.version)?;
        let version = match edition {
            Edition::Installed => {
                let old = Installed::find(Registry::user())?
                    .context("安装记录不可用。")?
                    .manifest;
                ensure!(
                    same(&old.root, &root.path)
                        && old.app == original
                        && owner.version == VERSION
                        && target > Version::parse(&old.version)?,
                    "更新不是同一安装的较新版本。"
                );
                old.version
            }
            Edition::Portable => {
                ensure!(
                    target > Version::parse(VERSION)?
                        && identity::edition(Registry::user(), &owner.exe)? == Edition::Portable
                        && cache
                            .file(WORKER, false)?
                            .context("找不到更新助手。")?
                            .hash(MAX_BINARY)?
                            == original,
                    "便携版标记或更新助手身份不匹配。"
                );
                VERSION.to_owned()
            }
        };
        let signed_program = trust::inspect(&mut program, Product::Program, &version, false)?;
        let mut package = cache
            .file(&expected, false)?
            .context("缺少待安装的更新。")?;
        owner.confirm_and_wait(&package.hash(MAX_RELEASE)?)?;
        Ok(Self {
            owner,
            root,
            original,
            signed_program,
            _cache: cache,
            package,
        })
    }
}

/// Only an accepted handoff can produce this marker. Command-line failures
/// before the parent authorizes the transfer must stay silent and read-only.
#[derive(Debug)]
struct RestartFailure(Failure);
impl std::fmt::Display for RestartFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
pub fn worker_notice(error: &anyhow::Error) -> Option<&'static str> {
    error.is::<RestartFailure>().then(|| error_key(error))
}

fn finish_worker<T>(restart: bool, result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        // Do not create a profile if the user uninstalled after the handoff.
        if let Ok(profile) = tt_lifecycle::Profile::user()
            && !profile.isolated
            && let Ok(_pin) = Directory::open(&profile.data)
            && profile.data.join("profile.json").is_file()
        {
            tt_store::log(
                &profile.data,
                &format!("Update failed: {}", error_key(&error)),
            );
        }
        worker_failure(restart, &error)
    })
}

fn worker_failure(restart: bool, error: &anyhow::Error) -> anyhow::Error {
    let kind = error
        .downcast_ref::<Failure>()
        .map_or(Kind::Storage, |e| e.kind);
    // Do not forward a remote URL, filesystem path or nested OS error.
    let safe = Failure::new(kind);
    if restart {
        anyhow::Error::new(safe).context(RestartFailure(Failure::new(kind)))
    } else {
        anyhow::Error::new(safe)
    }
}

pub struct InstallUpdate {
    staged: Staged,
}
impl InstallUpdate {
    pub fn finish(self, result: Result<()>) -> Result<()> {
        finish_worker(self.restart(), result)
    }
    pub fn exe(&self) -> &Path {
        &self.staged.owner.exe
    }
    pub fn restart(&self) -> bool {
        self.staged.owner.restart
    }
    pub fn original_hash(&self) -> &str {
        &self.staged.original
    }
    pub fn verify_replacement(&self, path: &Path) -> Result<()> {
        ensure!(same(self.exe(), path), "升级目标发生变化。");
        trust::program(&self.staged.root, VERSION, self.staged.signed_program)?;
        Ok(())
    }
}

fn command(args: &[OsString], verb: &str) -> Result<bool> {
    if args.first().is_none_or(|arg| arg != verb) {
        return Ok(false);
    }
    ensure!(args.len() == 1, "更新进程不接受自定义参数。");
    Ok(true)
}

pub fn take_installed_update(args: &[OsString]) -> Result<Option<InstallUpdate>> {
    if !command(args, handoff::INSTALLED)? {
        return Ok(None);
    }
    Ok(Some(InstallUpdate {
        staged: Staged::receive(Edition::Installed)?,
    }))
}

pub fn handle_worker(args: &[OsString]) -> Result<bool> {
    if !command(args, handoff::PORTABLE)? {
        return Ok(false);
    }
    let stage = Staged::receive(Edition::Portable)?;
    finish_worker(stage.owner.restart, apply_portable(stage))
}

fn apply_portable(mut stage: Staged) -> Result<bool> {
    let archive = Payload::parse(&stage.package.read(MAX_RELEASE)?)
        .map_err(|e| Failure::annotate(e, Kind::Invalid))?;
    let maintenance = tt_lifecycle::begin_maintenance()?;
    let profile = tt_lifecycle::inspect_profile()?;
    ensure!(
        profile.present && !profile.previous_version,
        "当前配置不允许自动迁移。"
    );
    archive.install(&stage.root, &stage.original, |exe| {
        trust::program(&stage.root, &stage.owner.version, stage.signed_program)?;
        tt_lifecycle::prepare_install(true, exe)
    })?;
    drop(maintenance);
    if stage.owner.restart {
        let mut exe = stage
            .root
            .file(APP_NAME, false)?
            .context("更新后的主程序不可用。")?;
        ensure!(
            exe.hash(MAX_BINARY)? == digest(archive.image()),
            "更新后程序校验失败。"
        );
        Command::new(&exe.path)
            .current_dir(&stage.root.path)
            .spawn()?;
    }
    Ok(true)
}

/// Read-only release-script check of ZIP structure and executable bytes.
pub fn verify_portable(zip: &Path, exe: &Path) -> Result<()> {
    fn source(path: &Path) -> Result<Vec<u8>> {
        let directory = Directory::open(path.parent().context("缺少文件夹。")?)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("缺少文件名。")?;
        directory.read(name, MAX_RELEASE)
    }
    let package = Payload::parse(&source(zip)?)?;
    ensure!(
        digest(package.image()) == crate::files::build_reference_hash(exe, MAX_BINARY)?,
        "便携包主程序与发布文件不一致。"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_never_accepts_a_path_or_extra_switch() {
        for verb in [handoff::PORTABLE, handoff::INSTALLED] {
            assert!(command(&[verb.into(), "D:\\Application".into()], verb).is_err());
            assert!(command(&[verb.into(), "--force".into()], verb).is_err());
            assert!(!command(&[], verb).unwrap());
        }
        assert!(!handle_worker(&["--tray".into()]).unwrap());
    }
    #[test]
    fn only_a_confirmed_restart_gets_a_sanitized_notice() {
        for verb in [handoff::PORTABLE, handoff::INSTALLED] {
            let error = command(&[verb.into(), "extra".into()], verb).unwrap_err();
            assert!(worker_notice(&error).is_none());
        }
        for (error, key) in [
            (anyhow::anyhow!("private location"), "UpdateStorage"),
            (
                anyhow::Error::new(Failure::new(Kind::Signature)).context("private location"),
                "UpdateSignature",
            ),
        ] {
            let silent = worker_failure(false, &error);
            assert!(worker_notice(&silent).is_none());
            let manual = worker_failure(true, &error);
            assert_eq!(worker_notice(&manual), Some(key));
            for error in [&silent, &manual] {
                assert!(!format!("{error:#}").contains("private location"));
            }
        }
    }

    #[test]
    fn helper_ownership_is_bound_to_its_receipt_and_copy() -> Result<()> {
        let folder = crate::check::tests::area()?;
        let image = b"old host";
        drop(copy_helper(&folder, image)?);
        clean_helper(&folder)?;
        assert!(folder.empty()?);
        folder.create_new(WORKER, b"personal")?;
        assert!(copy_helper(&folder, image).is_err());
        assert_eq!(folder.read(WORKER, 32)?, b"personal");
        folder.file(WORKER, true)?.unwrap().delete()?;
        drop(copy_helper(&folder, image)?);
        std::fs::write(folder.path.join(WORKER), b"changed")?;
        assert!(clean_helper(&folder).is_err());
        assert_eq!(folder.read(WORKER, 32)?, b"changed");
        folder.file(WORKER, true)?.unwrap().delete()?;
        folder.file(RECEIPT, true)?.unwrap().delete()?;
        Ok(())
    }
}
