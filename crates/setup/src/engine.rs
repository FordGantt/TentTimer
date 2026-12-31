//! One transaction across program files, links, HKCU and lifecycle services.
//! The lifecycle callback runs last, while rollback copies and locks are intact.
use crate::{
    files::{Changes, Directory, preserve_document, same},
    package::{APP_NAME, FILES, Installed, MARKER, MAX_BINARY, MAX_MARKER, Package, SETUP_NAME},
    registry::{OLD_ARP, Registry, Transaction, Value, Values},
    shell::{LINK, Locations, MAX_LINK, Previous, make_link, read_link},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choices {
    pub desktop: bool,
    pub start: bool,
    pub login: bool,
    pub launch: bool,
    pub import: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Install(Choices),
    Keep,
    Purge,
}
impl Operation {
    pub fn installing(self) -> bool {
        matches!(self, Self::Install(_))
    }
}
pub use tt_lifecycle::ProfileSummary as Profile;

pub struct Snapshot {
    pub locations: Locations,
    pub installed: Option<Installed>,
    pub previous: Vec<Previous>,
    pub profile: Profile,
    login: tt_updates::StartupState,
    registered_v1: Option<PathBuf>,
}
impl Snapshot {
    pub fn read(
        store: Registry,
        locations: Locations,
        source: &Path,
        profile: Profile,
    ) -> Result<Self> {
        let installed = Installed::find(store)?;
        let previous = locations.discover(store, source);
        Ok(Self {
            locations,
            installed,
            previous,
            profile,
            login: tt_updates::StartupState::read(store)?,
            registered_v1: store.string(OLD_ARP, "InstallLocation")?.map(PathBuf::from),
        })
    }
    pub fn root(&self) -> PathBuf {
        self.installed
            .as_ref()
            .map(|old| old.manifest.root.clone())
            .unwrap_or_else(|| self.locations.default_path())
    }
    pub fn prior_target(&self, path: &Path) -> bool {
        self.previous
            .iter()
            .any(|p| p.targets.iter().any(|target| same(target, path)))
            && (tt_updates::is_legacy_login(path) || tt_updates::is_portable_login(path))
    }
    fn owns_target(&self, path: &Path) -> bool {
        self.installed
            .as_ref()
            .is_some_and(|p| same(path, &p.manifest.root.join(APP_NAME)))
    }
    pub fn defaults(&self) -> Choices {
        let link_enabled = |folder: &Path, default: bool| {
            let Ok(dir) = Directory::open(folder) else {
                return false;
            };
            match dir.file(LINK, false) {
                Ok(None) => self.installed.is_none() && default,
                Ok(Some(mut file)) => file
                    .read(MAX_LINK)
                    .and_then(|b| read_link(&b))
                    .is_ok_and(|path| self.owns_target(&path) || self.prior_target(&path)),
                Err(_) => false,
            }
        };
        // Don't re-enable startup on repair or reinstall merely because a
        // formerly missing v1 host has become verifiable.
        let initial_import =
            self.installed.is_none() && (!self.profile.present || self.profile.previous_version);
        let login = (self.login.present() || initial_import)
            && self
                .login
                .default_on(|path| self.owns_target(path) || self.prior_target(path));
        Choices {
            desktop: link_enabled(&self.locations.desktop, true),
            start: link_enabled(&self.locations.start, true),
            login,
            launch: true,
            import: self.profile.previous_version,
        }
    }

    pub fn probe(&self, root: &Path, needed: u64, write: bool) -> Result<u64> {
        self.locations
            .valid_root(root, self.registered_v1.as_deref())?;
        ensure!(
            !self.previous.iter().any(|prior| prior.managed_path(root)),
            "此目录由旧版更新程序管理，请在旧版目录之外安装。"
        );
        if let Some(old) = &self.installed {
            ensure!(
                same(root, &old.manifest.root),
                "已安装在 {}。如需更换位置，请先卸载并保留用户数据。",
                old.manifest.root.display()
            );
        }
        let dir = Directory::nearest(root)?;
        tt_updates::location::outside_legacy_tree(&dir)?;
        if same(root, &dir.path) && self.installed.is_none() && !dir.empty()? {
            if let Some(previous) = Previous::detect(root) {
                bail!(
                    "此处已有{}。请选择新的空文件夹，旧程序和设置会保留。",
                    previous.label
                );
            }
            bail!("文件夹中已有其他文件。请选择空文件夹或新建一个。");
        }
        let free = dir.free_bytes()?;
        ensure!(free >= needed, "磁盘可用空间不足，请选择其他位置。");
        if write {
            dir.writable()
                .context("目标目录不可写，请选择当前账户可写入的文件夹。")?;
        }
        Ok(free)
    }
    pub fn validate_uninstall(&self, package: &Package) -> Result<()> {
        let old = self
            .installed
            .as_ref()
            .context("此程序未在当前账户中登记安装。")?;
        let root = &old.manifest.root;
        self.locations
            .valid_root(root, self.registered_v1.as_deref())?;
        ensure!(
            old.manifest == package.manifest(root),
            "卸载程序与登记的安装版本不符。"
        );
        let dir = Directory::open(root)?;
        let mut image = dir
            .file(SETUP_NAME, false)?
            .context("卸载程序已丢失，请重新安装。")?;
        ensure!(
            image.hash(MAX_BINARY)? == old.manifest.setup,
            "卸载程序已更改，无法继续。"
        );
        Ok(())
    }
    pub fn launch(&self, store: Registry, root: &Path, package: &Package) -> Result<()> {
        let installed = Installed::find(store)?.context("无法确认安装状态。")?;
        ensure!(
            installed.manifest == package.manifest(root),
            "安装记录已发生变化。"
        );
        let dir = Directory::open(root)?;
        let mut app = dir.file(APP_NAME, false)?.context("找不到主程序。")?;
        ensure!(
            app.hash(MAX_BINARY)? == installed.manifest.app,
            "程序在安装后发生了变化。"
        );
        Command::new(&app.path).current_dir(root).spawn()?;
        Ok(())
    }
}

pub struct Request {
    pub root: PathBuf,
    pub action: Operation,
    pub automatic: bool,
}
pub struct Outcome {
    pub warnings: Vec<String>,
}
pub type Progress<'a> = dyn FnMut(u8, &'static str) + 'a;

struct Edit<'a> {
    files: Changes,
    registry: Transaction,
    // Keep all ancestor handles alive through commit or rollback.
    folders: Vec<Directory>,
    warnings: Vec<String>,
    snapshot: &'a Snapshot,
    request: &'a Request,
}
impl Edit<'_> {
    fn replace_program(&mut self, dir: &Directory, package: &Package) -> Result<Values> {
        let installing = self.request.action.installing();
        let existing = self.snapshot.installed.as_ref();
        let hashes = existing.map(|p| p.manifest.hashes());
        let old_marker = if let Some(old) = existing {
            let mut marker = dir.file(MARKER, true)?.context("安装清单已丢失。")?;
            let marker_hash = marker.hash(MAX_MARKER)?;
            ensure!(
                old.registration.get("InstallManifestSHA256") == Some(&Value::sz(&marker_hash)),
                "安装清单在操作期间发生了变化。"
            );
            Some(marker)
        } else {
            None
        };
        for (index, (name, part)) in FILES.into_iter().zip(package.bytes()).enumerate() {
            let mut old = dir.file(name, true)?;
            if let Some(file) = old.as_mut() {
                let expected = hashes.context("目标目录出现了同名文件，已保留原文件。")?[index];
                if file.hash(MAX_BINARY)? != expected {
                    if name == SETUP_NAME || (installing && name == APP_NAME) {
                        bail!("{name} 与原安装清单不符。请先将改动的文件备份到其他位置。");
                    }
                    if !installing {
                        self.warnings.push(format!("{name} 已更改，已在原处保留。"));
                        continue;
                    }
                    let version = &existing.context("缺少原安装记录。")?.manifest.version;
                    preserve_document(
                        dir,
                        name,
                        version,
                        &file.read(16 << 20)?,
                        Some(&mut self.files),
                    )?;
                    self.warnings
                        .push(format!("原有的 {name} 已保留为 {name}.v{version}.bak。"));
                }
            } else if !installing && name == SETUP_NAME {
                bail!("找不到原卸载程序。");
            }
            if installing && name == APP_NAME {
                self.files.replace_image(dir, name, old, part)?;
            } else if old.is_some() || installing {
                self.files
                    .replace(dir, name, old, installing.then_some(part))?;
            }
        }
        let manifest = package.manifest(&dir.path);
        let body = serde_json::to_vec_pretty(&manifest)?;
        self.files.replace(
            dir,
            MARKER,
            old_marker,
            installing.then_some(body.as_slice()),
        )?;
        if installing {
            let size = package.bytes().iter().map(|b| b.len()).sum::<usize>() + body.len();
            Ok(manifest.registration(&body, size.div_ceil(1024) as u32))
        } else {
            Ok(Values::new())
        }
    }

    fn shortcut(&mut self, path: &Path, wanted: bool, label: &str) -> Result<()> {
        let dir = match Directory::open(path) {
            Ok(dir) => dir,
            Err(_) => {
                if wanted || self.snapshot.installed.is_some() {
                    self.warnings
                        .push(format!("{label}位置不可访问，未更改该快捷方式。"));
                }
                return Ok(());
            }
        };
        let mut old = match dir.file(LINK, true) {
            Ok(file) => file,
            Err(_) => {
                self.warnings
                    .push(format!("无法安全更改{label}快捷方式，已保留。"));
                return Ok(());
            }
        };
        if let Some(file) = old.as_mut() {
            let target = file.read(MAX_LINK).and_then(|b| read_link(&b));
            if !target.as_ref().is_ok_and(|p| self.snapshot.owns_target(p)) {
                let legacy = target.as_ref().is_ok_and(|p| self.snapshot.prior_target(p));
                if !wanted || !legacy {
                    if wanted {
                        self.warnings
                            .push(format!("{label}中已有同名快捷方式，未覆盖。"));
                    } else if legacy && self.request.action.installing() {
                        self.warnings
                            .push(format!("{label}的原快捷方式仍指向旧程序，请勿使用。"));
                    }
                    return Ok(());
                }
            }
        } else if !wanted {
            return Ok(());
        }
        let exe = self.request.root.join(APP_NAME);
        let incoming = if wanted { Some(make_link(&exe)?) } else { None };
        self.folders.push(dir);
        let dir = self.folders.last().unwrap();
        self.files
            .replace(dir, LINK, old, incoming.as_deref())
            .with_context(|| format!("无法更改{label}快捷方式。"))
    }

    fn startup(&mut self, enabled: bool) -> Result<()> {
        let state = self.snapshot;
        let installing = self.request.action.installing();
        let login = &state.login;
        let owned = login.path().is_some_and(|p| state.owns_target(&p));
        if !installing {
            return if owned {
                login.remove(&mut self.registry)
            } else {
                Ok(())
            };
        }
        let takeover = login.previous().is_some_and(|p| state.prior_target(&p));
        if !takeover && login.previous_present() {
            self.warnings.push(
                "未能核实旧版登录项，已保留。请在 Windows 启动应用中核对，避免同时运行新旧版。"
                    .into(),
            );
        }
        if !login.current_status_known() {
            self.warnings
                .push("无法核实登录启动状态，相关设置已保留。请在 Windows 启动应用中核对。".into());
            return Ok(());
        }
        if login.present() && !owned && !login.path().is_some_and(|p| state.prior_target(&p)) {
            ensure!(
                !takeover,
                "同名登录项已被其他程序占用。为避免旧版自动运行，已中止接管。"
            );
            self.warnings
                .push("另一程序正在使用同名登录项，未覆盖。".into());
            return Ok(());
        }
        login.transfer(
            &mut self.registry,
            &self.request.root.join(APP_NAME),
            takeover,
            enabled,
        )
    }
}

pub fn perform(
    store: Registry,
    state: &Snapshot,
    package: &Package,
    request: &Request,
    progress: &mut Progress<'_>,
    lifecycle: impl FnOnce(Operation, &Path) -> Result<()>,
) -> Result<Outcome> {
    let installing = request.action.installing();
    ensure!(
        !request.automatic || (installing && state.installed.is_some()),
        "仅允许自动升级当前账户中已登记的程序。"
    );
    progress(6, "核对安装记录与目标目录");
    let before = state
        .installed
        .as_ref()
        .map(|p| p.registration.clone())
        .unwrap_or_default();
    ensure!(
        store.fields()? == before,
        "安装记录已变化，请重新打开向导。"
    );
    if installing {
        ensure!(!package.app.is_empty(), "卸载程序不包含安装文件。");
        ensure!(
            store.string(OLD_ARP, "InstallLocation")?.map(PathBuf::from) == state.registered_v1,
            "旧版安装位置已变化，请重新打开向导。"
        );
        state.probe(&request.root, package.needed(), true)?;
    } else {
        ensure!(same(&state.root(), &request.root), "卸载目录与原目录不符。");
        state.validate_uninstall(package)?;
    }
    let mut dir = if installing {
        Directory::create(&request.root)?
    } else {
        Directory::open(&request.root)?
    };
    if state.installed.is_none() {
        ensure!(dir.empty()?, "目录中出现了其他文件，未写入程序。");
    }
    let mut transaction = Edit {
        files: Changes::default(),
        registry: store.transaction()?,
        folders: vec![],
        warnings: vec![],
        snapshot: state,
        request,
    };
    let result = (|| -> Result<()> {
        progress(
            22,
            if installing {
                "写入并校验程序文件"
            } else {
                "核对并移出已登记的程序文件"
            },
        );
        let after = transaction.replace_program(&dir, package)?;
        let (desktop, start, login) = match request.action {
            Operation::Install(opts) => (opts.desktop, opts.start, opts.login),
            _ => (false, false, false),
        };
        if !request.automatic {
            progress(50, "更新桌面和开始菜单快捷方式");
            transaction.shortcut(&state.locations.desktop, desktop, "桌面")?;
            transaction.shortcut(&state.locations.start, start, "开始菜单")?;
            transaction.startup(login)?;
        }
        progress(65, "更新当前账户的 Windows 注册信息");
        transaction.registry.registration(&before, &after)?;
        progress(
            80,
            match request.action {
                Operation::Install(_) => "检查用户数据和计划任务",
                Operation::Keep => "解除计划任务登记，保留用户数据",
                Operation::Purge => "解除计划任务登记并清理用户数据",
            },
        );
        let transfer = lifecycle(request.action, &request.root.join(APP_NAME));
        if installing && state.profile.previous_version {
            transfer.context(
                "迁移未完成。请保留旧程序和两版数据，退出两版，使用同一目录和导入选项重试。中途不要再启动旧版或手动改计划。",
            )
        } else {
            transfer
        }
    })();
    if let Err(error) = result {
        progress(90, "正在恢复原有文件和注册信息");
        let registration = transaction.registry.rollback();
        let files = transaction.files.rollback();
        if let Err(failed) = registration.and(files) {
            return Err(error.context(format!("回退未能全部完成。{failed:#}")));
        }
        return Err(error);
    }
    progress(95, "完成更改并清理临时文件");
    if transaction.registry.commit(!installing).is_err() {
        transaction
            .warnings
            .push("Windows 中可能保留了空的安装记录。".into());
    }
    transaction.files.commit(&mut transaction.warnings);
    if installing {
        dir.retain();
    } else if dir.remove_empty().is_err() {
        transaction
            .warnings
            .push("安装目录中仍有其他文件或文件夹被占用，已保留该目录。".into());
    }
    progress(100, "操作完成");
    Ok(Outcome {
        warnings: transaction.warnings,
    })
}
