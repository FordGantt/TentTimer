//! Installed Apps registration and the path-bound manifest shared by Setup and the updater.
use crate::{
    files::{Directory, digest, same},
    registry::{Registry, TITLE, Value, Values},
    release::Version,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
pub const APP_NAME: &str = "TentTimer.exe";
pub const SETUP_NAME: &str = "Uninstall.exe";
pub const LIC_NAME: &str = "LICENSE.txt";
pub const NOTICE_NAME: &str = "NOTICE.txt";
pub const PORTABLE_MARKER: &str = "TentTimer.portable";
pub const MARKER: &str = ".tenttimer-install.json";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAX_BINARY: u64 = 320 << 20;
pub const MAX_MARKER: u64 = 16 << 10;
pub const FILES: [&str; 4] = [APP_NAME, SETUP_NAME, LIC_NAME, NOTICE_NAME];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edition {
    Installed,
    Portable,
}

pub fn portable_marker(bytes: &[u8]) -> bool {
    matches!(
        bytes,
        b"TentTimer portable v2" | b"TentTimer portable v2\n" | b"TentTimer portable v2\r\n"
    )
}
pub fn require_user() -> Result<()> {
    ensure!(
        ["TENTTIMER_DATA_DIR", "NAPPILOT_DATA_DIR"]
            .iter()
            .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty())),
        "隔离配置不支持安装、卸载、登录启动或更新。请在默认用户配置中重试。"
    );
    Ok(())
}
pub(crate) fn current(exe: &Path) -> Result<Edition> {
    require_user()?;
    ensure!(
        same(&std::env::current_exe()?, exe),
        "更新目标必须是当前程序。"
    );
    edition(Registry::user(), exe)
}

pub(crate) fn edition(store: Registry, exe: &Path) -> Result<Edition> {
    ensure!(
        !exe.to_string_lossy().contains('%'),
        "程序路径含 %，请移动到不含环境变量的文件夹后重试。"
    );
    ensure!(
        exe.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(APP_NAME)),
        "当前构建不支持更新。"
    );
    let dir = Directory::open(exe.parent().context("找不到程序位置。")?)?;
    let marker = dir.file(MARKER, false)?.is_some();
    if let Some(mut portable) = dir.file(PORTABLE_MARKER, false)? {
        ensure!(
            !marker
                && dir.file(SETUP_NAME, false)?.is_none()
                && portable_marker(&portable.read(64)?),
            "检测到混合或无效的便携版文件。"
        );
        ensure!(dir.file(APP_NAME, false)?.is_some(), "便携版缺少主程序。");
        return Ok(Edition::Portable);
    }
    ensure!(marker, "开发构建不支持自动更新。");
    let old = Installed::find(store)?
        .context("当前账户没有匹配的安装记录。")?
        .manifest;
    ensure!(
        same(&old.root, &dir.path) && old.version == VERSION,
        "安装记录与当前程序不匹配。"
    );
    for (name, hash) in [(APP_NAME, old.app), (SETUP_NAME, old.setup)] {
        ensure!(
            dir.file(name, false)?
                .context("安装文件不完整。")?
                .hash(MAX_BINARY)?
                == hash,
            "程序校验失败，请重新下载安装包。"
        );
    }
    Ok(Edition::Installed)
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub product: String,
    pub format: u32,
    pub version: String,
    pub root: PathBuf,
    pub app: String,
    pub setup: String,
    pub license: String,
    pub notice: String,
}

impl Manifest {
    pub fn hashes(&self) -> [&str; 4] {
        [&self.app, &self.setup, &self.license, &self.notice]
    }
    pub fn registration(&self, body: &[u8], estimated_kb: u32) -> Values {
        let exe = self.root.join(APP_NAME);
        let remove = self.root.join(SETUP_NAME);
        Values::from([
            ("DisplayName", Value::sz(TITLE)),
            ("DisplayVersion", Value::sz(&self.version)),
            ("Publisher", Value::sz("FordGantt")),
            (
                "DisplayIcon",
                Value::sz(&format!("\"{}\",0", exe.display())),
            ),
            (
                "UninstallString",
                Value::sz(&format!("\"{}\"", remove.display())),
            ),
            ("InstallLocation", Value::sz(&self.root.to_string_lossy())),
            ("InstallManifestSHA256", Value::sz(&digest(body))),
            ("NoModify", Value::number(1)),
            ("NoRepair", Value::number(1)),
            ("EstimatedSize", Value::number(estimated_kb)),
        ])
    }
}

pub struct Installed {
    pub manifest: Manifest,
    pub registration: Values,
}
impl Installed {
    pub fn find(store: Registry) -> Result<Option<Self>> {
        let fields = store.fields()?;
        if fields.is_empty() {
            return Ok(None);
        }
        let path = fields
            .get("InstallLocation")
            .and_then(Value::string)
            .context("现有的安装记录不完整。请先检查 Windows 已安装的应用。")?;
        let dir = Directory::open(Path::new(&path))
            .context("旧安装位置不可用。请连接原磁盘并核实安装位置。")?;
        let body = dir
            .read(MARKER, MAX_MARKER)
            .context("旧安装清单缺失，无法安全接管该目录。")?;
        let manifest: Manifest = serde_json::from_slice(&body).context("无法读取安装清单。")?;
        ensure!(
            manifest.product == TITLE
                && manifest.format == 2
                && same(&manifest.root, &dir.path)
                && manifest
                    .hashes()
                    .iter()
                    .all(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())),
            "安装清单与所选目录不匹配。"
        );
        let version = Version::parse(&manifest.version).context("登记版本格式无效。")?;
        ensure!(
            version.0[0] >= 2 && version <= Version::parse(VERSION)?,
            "请使用当前安装版本或更高版本的向导。"
        );
        let mut expected = manifest.registration(&body, 0);
        let mut check = fields.clone();
        expected.remove("EstimatedSize");
        check.remove("EstimatedSize");
        ensure!(
            check == expected,
            "Windows 安装记录与清单不一致，未更改任何文件。"
        );
        Ok(Some(Self {
            manifest,
            registration: fields,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{handle_worker, handoff, take_installed_update};
    use std::process::Command;

    #[test]
    fn custom_profiles_are_refused_before_worker_or_registry_access() -> Result<()> {
        const CHILD: &str = "TT_TEST_ISOLATED_HOOKS";
        // Do not mutate process-global environment variables in parallel tests.
        if std::env::var_os(CHILD).is_some() {
            let guard = require_user().unwrap_err().to_string();
            assert!(guard.contains("隔离配置"));
            let exe = Path::new(r"D:\test\TentTimer.exe");
            assert_eq!(crate::startup_enabled(exe).unwrap_err().to_string(), guard);
            assert_eq!(
                crate::set_startup(exe, true).unwrap_err().to_string(),
                guard
            );
            assert_eq!(crate::adopt_startup(exe).unwrap_err().to_string(), guard);
            assert_eq!(
                handle_worker(&[handoff::PORTABLE.into()])
                    .unwrap_err()
                    .to_string(),
                guard
            );
            assert_eq!(
                take_installed_update(&[handoff::INSTALLED.into()])
                    .err()
                    .unwrap()
                    .to_string(),
                guard
            );
            return Ok(());
        }
        for setting in ["TENTTIMER_DATA_DIR", "NAPPILOT_DATA_DIR"] {
            let child = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "identity::tests::custom_profiles_are_refused_before_worker_or_registry_access",
                ])
                .env(CHILD, "1")
                .env_remove("TENTTIMER_DATA_DIR")
                .env_remove("NAPPILOT_DATA_DIR")
                .env(setting, "isolated-fixture")
                .output()?;
            assert!(child.status.success(), "{child:?}");
        }
        Ok(())
    }
}
