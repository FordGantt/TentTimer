//! A login item belongs to this copy only if its fully quoted executable and
//! sole --tray argument match. Respect Task Manager's StartupApproved setting.
use crate::{
    files::{Directory, same},
    identity::{APP_NAME, Edition, current},
    registry::{APPROVED, LOGIN, RUN, Registry, TITLE, Transaction, Value},
};
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};

pub fn login_path(command: &str) -> Option<PathBuf> {
    let inner = command.strip_prefix('"')?.strip_suffix("\" --tray")?;
    if inner.contains('"') {
        return None;
    }
    let exe = PathBuf::from(inner);
    (exe.is_absolute() && exe.file_name()?.eq_ignore_ascii_case(APP_NAME)).then_some(exe)
}

fn owned(value: &Value, exe: &Path) -> bool {
    value
        .string()
        .and_then(|text| login_path(&text))
        .is_some_and(|target| same(&target, exe))
}

#[derive(Clone)]
struct Entry {
    command: Option<Value>,
    approved: Option<Value>,
}
impl Entry {
    fn read(store: Registry, slot: &str) -> Result<Self> {
        Ok(Self {
            command: store.read(RUN, slot)?,
            approved: store.read(APPROVED, slot)?,
        })
    }
    fn path(&self) -> Option<PathBuf> {
        self.command.as_ref()?.string().and_then(|v| login_path(&v))
    }
    fn approval_known(&self) -> bool {
        self.approved.as_ref().is_none_or(Value::valid_approval)
    }
    fn permits(&self) -> bool {
        self.approved
            .as_ref()
            .is_none_or(|v| v.valid_approval() && !v.disabled())
    }
    fn remove(&self, tx: &mut Transaction, slot: &'static str) -> Result<()> {
        tx.put(RUN, slot, self.command.as_ref(), None)?;
        if self.approval_known() {
            // Also check a missing value. Task Manager could have disabled
            // this command since the installer first read the entry.
            tx.put(APPROVED, slot, self.approved.as_ref(), None)?;
        }
        Ok(())
    }
}

/// Record both names at the start of a wizard. Revalidate ownership at
/// commit, and use the same before/after transaction for a portable handoff.
pub struct StartupState {
    current: Entry,
    old: Entry,
}
impl StartupState {
    pub fn read(store: Registry) -> Result<Self> {
        Ok(Self {
            current: Entry::read(store, LOGIN)?,
            old: Entry::read(store, TITLE)?,
        })
    }
    pub fn path(&self) -> Option<PathBuf> {
        self.current.path()
    }
    pub fn present(&self) -> bool {
        self.current.command.is_some()
    }
    pub fn previous_present(&self) -> bool {
        // An unparsable command still represents a real login item.
        self.old.command.is_some()
    }
    pub fn current_status_known(&self) -> bool {
        self.current.approval_known()
    }
    pub fn previous(&self) -> Option<PathBuf> {
        if !self.current_status_known() || !self.old.approval_known() {
            return None;
        }
        self.old.path()
    }
    pub fn default_on(&self, available: impl Fn(&Path) -> bool) -> bool {
        if !self.current.permits() {
            return false;
        }
        if self.present() {
            self.path().is_some_and(|p| available(&p))
        } else {
            self.old.permits() && self.previous().is_some_and(|p| available(&p))
        }
    }
    /// Callers have checked the current path and, if requested, the old
    /// PE/manifest. Preserve an explicit Windows-side disable on transfer.
    pub fn transfer(
        &self,
        tx: &mut Transaction,
        exe: &Path,
        take_previous: bool,
        enable: bool,
    ) -> Result<()> {
        ensure!(
            !take_previous || self.previous().is_some(),
            "无法核实旧版登录项，未做更改。"
        );
        let current = &self.current;
        let before = current.approved.as_ref();
        let prior = if take_previous && !self.present() {
            self.old.approved.as_ref()
        } else {
            None
        };
        let disabled = before
            .filter(|v| v.disabled())
            .or_else(|| prior.filter(|v| v.disabled()));
        let keep_disabled = disabled.is_some() && (self.present() || take_previous);
        let will_register = enable || keep_disabled;
        if will_register {
            ensure!(
                before.is_none_or(Value::valid_approval),
                "登录启动状态无法核实，请先检查 Windows 启动应用设置。"
            );
        }
        if take_previous {
            self.old.remove(tx, TITLE)?;
        }
        if !will_register {
            if self.present() {
                current.remove(tx, LOGIN)?;
            }
            return Ok(());
        }
        // Write the OS status first: never install a disabled command in
        // the enabled state, even briefly. Preserve validated timestamps.
        let approval = if enable {
            before
                .or(prior)
                .filter(|a| a.valid_approval() && !a.disabled())
        } else {
            disabled
        };
        tx.put(APPROVED, LOGIN, before, approval)?;
        let next = Value::sz(&format!("\"{}\" --tray", exe.display()));
        tx.put(RUN, LOGIN, current.command.as_ref(), Some(&next))
    }
    pub fn remove(&self, tx: &mut Transaction) -> Result<()> {
        self.current.remove(tx, LOGIN)
    }
}

fn enabled(store: Registry, exe: &Path) -> Result<bool> {
    let entry = Entry::read(store, LOGIN)?;
    Ok(entry.command.as_ref().is_some_and(|v| owned(v, exe)) && entry.permits())
}

fn toggle(store: Registry, exe: &Path, enable: bool) -> Result<()> {
    let state = StartupState::read(store)?;
    ensure!(
        !state.present() || state.path().is_some_and(|p| same(&p, exe)),
        "已有同名启动项指向其他程序，已保留。"
    );
    if !enable && !state.present() {
        return Ok(());
    }
    let mut tx = store.transaction()?;
    if enable {
        state.transfer(&mut tx, exe, false, true)?;
    } else {
        state.remove(&mut tx)?;
    }
    ensure!(enabled(store, exe)? == enable, "Windows 启动设置回读失败。");
    tx.commit(false)
}

pub fn startup_enabled(exe: &Path) -> Result<bool> {
    current(exe)?;
    enabled(Registry::user(), exe)
}
pub fn set_startup(exe: &Path, on: bool) -> Result<()> {
    current(exe)?;
    toggle(Registry::user(), exe, on)
}

/// A quoted path is insufficient evidence on its own. Pin the old host while
/// inspecting its Win32 metadata and verified Velopack layout.
pub fn is_legacy_login(path: &Path) -> bool {
    previous_host(path, tt_scheduler::is_legacy_host)
}

/// An installer may offer to take over a shortcut or login entry that points
/// at a genuine v2 portable host. A text marker alone does not prove ownership.
pub fn is_portable_login(path: &Path) -> bool {
    previous_host(path, tt_scheduler::is_portable_host)
}

fn previous_host(path: &Path, identify: fn(&Path) -> bool) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(dir) = Directory::open(parent) else {
        return false;
    };
    let Ok(Some(_host)) = dir.file(APP_NAME, false) else {
        return false;
    };
    identify(path)
}

fn adopt(store: Registry, exe: &Path, legacy: impl FnOnce(&Path) -> bool) -> Result<bool> {
    let state = StartupState::read(store)?;
    let own = |p: &Path| same(exe, p);
    if !state.previous_present() {
        return enabled(store, exe);
    }
    ensure!(
        state.previous().is_some_and(|p| legacy(&p)),
        "未能核实旧版登录项，已保留。请在 Windows 启动应用中核对，避免同时运行新旧版。"
    );
    ensure!(
        !state.present() || state.path().is_some_and(|p| own(&p)),
        "已有同名启动项指向其他程序，未移动旧版启动项。"
    );
    let mut tx = store.transaction()?;
    if state.present() {
        // A previous attempt may have succeeded just before a crash, or
        // the user may have made a new choice. Recheck the current values
        // without rewriting them, then retire only the verified old item.
        for (key, value) in [
            (RUN, &state.current.command),
            (APPROVED, &state.current.approved),
        ] {
            tx.put(key, LOGIN, value.as_ref(), value.as_ref())?;
        }
        state.old.remove(&mut tx, TITLE)?;
    } else {
        state.transfer(&mut tx, exe, true, state.default_on(|_| true))?;
    }
    let active = enabled(store, exe)?;
    tx.commit(false)?;
    Ok(active)
}

pub fn adopt_startup(exe: &Path) -> Result<bool> {
    match current(exe)? {
        Edition::Portable => adopt(Registry::user(), exe, is_legacy_login),
        Edition::Installed => enabled(Registry::user(), exe),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Sandbox;
    #[test]
    #[ignore = "requires an isolated v1 portable fixture and an NTFS junction"]
    fn archived_v1_and_redirected_path_proof() -> Result<()> {
        let root = PathBuf::from(std::env::var_os("TT_SETUP_TEST_FILES").ok_or_else(|| {
            anyhow::anyhow!("Set TT_SETUP_TEST_FILES to the isolated archive fixture.")
        })?);
        let fixture = Directory::open(&root)?;
        let old = fixture
            .path
            .join(r"legacy-copy\Resources\current\TentTimer.exe");
        assert!(is_legacy_login(&old));
        assert!(!is_legacy_login(
            &fixture.path.join(r"legacy-copy\TentTimer.exe")
        ));
        assert!(Directory::nearest(&fixture.path.join(r"junction\child")).is_err());
        let branch = Sandbox::new()?;
        let store = branch.registry();
        let new = fixture.path.join(r"中文 便携包\TentTimer.exe");
        let mut stage = store.transaction()?;
        stage.put(
            RUN,
            TITLE,
            None,
            Some(&Value::sz(&format!("\"{}\" --tray", old.display()))),
        )?;
        stage.commit(false)?;
        assert!(adopt(store, &new, is_legacy_login)?);
        assert!(enabled(store, &new)?);
        assert_eq!(
            Directory::open(&root.join("target-only"))?.read("untouched.txt", 64)?,
            b"unrelated test data"
        );
        Ok(())
    }
    #[test]
    fn adoption_only_redirects_proven_hosts_and_preserves_user_disablement() -> Result<()> {
        let branch = Sandbox::new()?;
        let store = branch.registry();
        let old = Path::new(r"D:\Previous\Resources\current\TentTimer.exe");
        let new = Path::new(r"D:\便携版\TentTimer.exe");
        let prior = Value::sz(&format!("\"{}\" --tray", old.display()));
        let mut setup = store.transaction()?;
        let disabled = Value::disabled_sample();
        setup.put(RUN, TITLE, None, Some(&prior))?;
        setup.put(APPROVED, TITLE, None, Some(&disabled))?;
        setup.commit(false)?;
        assert!(adopt(store, new, |_| false).is_err());
        assert_eq!(store.read(RUN, TITLE)?, Some(prior));
        assert!(!adopt(store, new, |path| path == old)?);
        assert!(store.read(RUN, TITLE)?.is_none());
        assert!(store.read(APPROVED, TITLE)?.is_none());
        assert_eq!(store.read(APPROVED, LOGIN)?, Some(disabled));
        assert!(owned(&store.read(RUN, LOGIN)?.unwrap(), new));
        for text in [
            r#""D:\Previous\current\TentTimer.exe" --tray --other"#,
            r#"D:\Previous\TentTimer.exe --tray"#,
            r#""D:\Previous\Other.exe" --tray"#,
        ] {
            assert!(login_path(text).is_none());
        }
        Ok(())
    }
    #[test]
    fn unverified_legacy_commands_never_complete_portable_handoff() -> Result<()> {
        let new = Path::new(r"D:\便携版\TentTimer.exe");
        for (command, approval) in [
            (Value::sz("unknown"), Value::disabled_sample()),
            (Value::number(7), Value::disabled_sample()),
            (
                Value::sz(r#""D:\Previous\TentTimer.exe" --tray"#),
                Value::number(0),
            ),
        ] {
            let branch = Sandbox::new()?;
            let store = branch.registry();
            let mut setup = store.transaction()?;
            setup.put(RUN, TITLE, None, Some(&command))?;
            setup.put(APPROVED, TITLE, None, Some(&approval))?;
            setup.commit(false)?;
            assert!(adopt(store, new, |_| true).is_err());
            assert_eq!(store.read(RUN, TITLE)?, Some(command));
            assert_eq!(store.read(APPROVED, TITLE)?, Some(approval));
            assert!(store.read(RUN, LOGIN)?.is_none());
            assert!(store.read(APPROVED, LOGIN)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn transfer_rolls_back_if_task_manager_disables_a_login_during_setup() -> Result<()> {
        let branch = Sandbox::new()?;
        let store = branch.registry();
        let old = Value::sz(r#""D:\Previous\TentTimer.exe" --tray"#);
        let disabled = Value::disabled_sample();
        let mut initial = store.transaction()?;
        initial.put(RUN, TITLE, None, Some(&old))?;
        initial.commit(false)?;
        let state = StartupState::read(store)?;
        let mut user = store.transaction()?;
        user.put(APPROVED, TITLE, None, Some(&disabled))?;
        user.commit(false)?;
        let mut install = store.transaction()?;
        assert!(
            state
                .transfer(
                    &mut install,
                    Path::new(r"D:\Current\TentTimer.exe"),
                    true,
                    true
                )
                .is_err()
        );
        install.rollback()?;
        assert_eq!(store.read(RUN, TITLE)?, Some(old));
        assert_eq!(store.read(APPROVED, TITLE)?, Some(disabled));
        assert!(store.read(RUN, LOGIN)?.is_none());
        Ok(())
    }

    #[test]
    fn portable_retry_honors_a_more_recent_windows_startup_choice() -> Result<()> {
        let exe = Path::new(r"D:\Current\TentTimer.exe");
        for disabled in [false, true] {
            let branch = Sandbox::new()?;
            let store = branch.registry();
            let command = Value::sz(r#""D:\CURRENT\TentTimer.exe" --tray"#);
            let current = disabled.then(Value::disabled_sample);
            let old = (!disabled).then(Value::disabled_sample);
            let mut setup = store.transaction()?;
            setup.put(
                RUN,
                TITLE,
                None,
                Some(&Value::sz(r#""D:\Previous\TentTimer.exe" --tray"#)),
            )?;
            setup.put(APPROVED, TITLE, None, old.as_ref())?;
            setup.put(RUN, LOGIN, None, Some(&command))?;
            setup.put(APPROVED, LOGIN, None, current.as_ref())?;
            setup.commit(false)?;
            assert!(adopt(store, exe, |_| false).is_err());
            assert_eq!(adopt(store, exe, |_| true)?, !disabled);
            assert_eq!(store.read(RUN, LOGIN)?, Some(command));
            assert_eq!(store.read(APPROVED, LOGIN)?, current);
            assert!(store.read(RUN, TITLE)?.is_none());
            assert!(store.read(APPROVED, TITLE)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn quote_disable_reenable_and_preserve_collision() -> Result<()> {
        let branch = Sandbox::new()?;
        let store = branch.registry();
        let exe = Path::new(r"D:\我的 程序\TentTimer.exe");
        toggle(store, exe, true)?;
        assert!(enabled(store, exe)?);
        assert_eq!(
            store.string(RUN, LOGIN)?.unwrap(),
            r#""D:\我的 程序\TentTimer.exe" --tray"#
        );
        let mut tx = store.transaction()?;
        tx.put(APPROVED, LOGIN, None, Some(&Value::disabled_sample()))?;
        tx.commit(false)?;
        assert!(!enabled(store, exe)?);
        toggle(store, exe, true)?;
        assert!(enabled(store, exe)?);
        let foreign = Path::new(r"C:\Another\TentTimer.exe");
        assert!(toggle(store, foreign, true).is_err());
        assert!(toggle(store, foreign, false).is_err());
        assert!(enabled(store, exe)?);
        toggle(store, exe, false)?;
        assert!(store.read(RUN, LOGIN)?.is_none());
        Ok(())
    }
}
