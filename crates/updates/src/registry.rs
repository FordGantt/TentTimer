//! Explicit HKCU values with compare-before-write and reverse-order rollback.
//! No recursive key deletion. Tests substitute an isolated volatile root.
use crate::files::wide;
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use windows::{
    Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*},
    core::PCWSTR,
};

pub const ARP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TentTimer.FordGantt";
pub const OLD_ARP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TentTimer";
pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const APPROVED: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
pub const TITLE: &str = "TentTimer";
// A v1 Velopack uninstall unconditionally deletes the original Run and
// StartupApproved values, even if their commands no longer point to v1.
pub const LOGIN: &str = "TentTimer 2";
pub const FIELDS: [&str; 10] = [
    "DisplayName",
    "DisplayVersion",
    "Publisher",
    "DisplayIcon",
    "UninstallString",
    "InstallLocation",
    "InstallManifestSHA256",
    "NoModify",
    "NoRepair",
    "EstimatedSize",
];
pub type Values = BTreeMap<&'static str, Value>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value(REG_VALUE_TYPE, Vec<u8>);
impl Value {
    pub fn sz(text: &str) -> Self {
        Self(
            REG_SZ,
            wide(text).into_iter().flat_map(u16::to_le_bytes).collect(),
        )
    }
    pub fn number(value: u32) -> Self {
        Self(REG_DWORD, value.to_le_bytes().to_vec())
    }
    pub fn string(&self) -> Option<String> {
        if self.0 != REG_SZ || !self.1.len().is_multiple_of(2) {
            return None;
        }
        let mut units: Vec<_> = self
            .1
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes(*p))
            .collect();
        if units.pop() != Some(0) || units.contains(&0) {
            return None;
        }
        String::from_utf16(&units).ok()
    }
    pub fn disabled(&self) -> bool {
        self.valid_approval() && self.1[0] & 1 != 0
    }
    pub fn valid_approval(&self) -> bool {
        self.0 == REG_BINARY && self.1.len() == 12 && matches!(self.1[0], 2 | 3 | 6 | 7)
    }
    #[cfg(any(test, feature = "isolated-tests"))]
    pub fn disabled_sample() -> Self {
        Self(REG_BINARY, vec![3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    }
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

#[derive(Clone, Copy)]
pub struct Registry {
    root: HKEY,
    flags: REG_OPEN_CREATE_OPTIONS,
}
impl Registry {
    pub fn user() -> Self {
        Self {
            root: HKEY_CURRENT_USER,
            flags: REG_OPTION_NON_VOLATILE,
        }
    }
    fn open(self, path: &str, rights: REG_SAM_FLAGS) -> Result<Option<Key>> {
        let mut key = HKEY::default();
        let path = wide(path);
        let result =
            unsafe { RegOpenKeyExW(self.root, PCWSTR(path.as_ptr()), None, rights, &mut key) };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        result.ok()?;
        Ok(Some(Key(key)))
    }
    fn create(self, path: &str) -> Result<(Key, bool)> {
        let mut key = HKEY::default();
        let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
        let path = wide(path);
        unsafe {
            RegCreateKeyExW(
                self.root,
                PCWSTR(path.as_ptr()),
                None,
                PCWSTR::null(),
                self.flags,
                KEY_READ | KEY_WRITE,
                None,
                &mut key,
                Some(&mut disposition),
            )
            .ok()?;
        }
        Ok((Key(key), disposition == REG_CREATED_NEW_KEY))
    }
    pub fn read(self, path: &str, name: &str) -> Result<Option<Value>> {
        #[cfg(any(test, feature = "isolated-tests"))]
        if self.root.0.is_null() {
            return Ok(TEST_DATA.with_borrow(|data| data.get(&(path.into(), name.into())).cloned()));
        }
        let Some(key) = self.open(path, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        let mut kind = REG_VALUE_TYPE::default();
        let name = wide(name);
        let mut bytes = vec![0u8; 16384];
        let mut size = bytes.len() as u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        status.ok()?;
        bytes.truncate(size as usize);
        Ok(Some(Value(kind, bytes)))
    }
    pub fn string(self, path: &str, name: &str) -> Result<Option<String>> {
        self.read(path, name)?
            .map(|value| value.string().context("注册信息的格式无法核实。"))
            .transpose()
    }
    pub fn fields(self) -> Result<Values> {
        let mut values = Values::new();
        for name in FIELDS {
            if let Some(value) = self.read(ARP, name)? {
                values.insert(name, value);
            }
        }
        Ok(values)
    }
    fn write(self, path: &str, name: &str, value: Option<&Value>) -> Result<()> {
        #[cfg(any(test, feature = "isolated-tests"))]
        if self.root.0.is_null() {
            TEST_DATA.with_borrow_mut(|data| {
                let key = (path.into(), name.into());
                if let Some(value) = value {
                    data.insert(key, value.clone());
                } else {
                    data.remove(&key);
                }
            });
            return Ok(());
        }
        let name = wide(name);
        unsafe {
            if let Some(value) = value {
                let (key, _) = self.create(path)?;
                RegSetValueExW(key.0, PCWSTR(name.as_ptr()), None, value.0, Some(&value.1)).ok()?;
            } else if let Some(key) = self.open(path, KEY_SET_VALUE)? {
                RegDeleteValueW(key.0, PCWSTR(name.as_ptr())).ok()?;
            }
        }
        Ok(())
    }
    fn delete_empty(self, path: &str) -> Result<()> {
        #[cfg(any(test, feature = "isolated-tests"))]
        if self.root.0.is_null() {
            return Ok(());
        }
        let Some(key) = self.open(path, KEY_READ)? else {
            return Ok(());
        };
        let (mut children, mut count) = (0, 0);
        unsafe {
            RegQueryInfoKeyW(
                key.0,
                None,
                None,
                None,
                Some(&mut children),
                None,
                None,
                Some(&mut count),
                None,
                None,
                None,
                None,
            )
            .ok()?;
        }
        if children == 0 && count == 0 {
            drop(key);
            let path = wide(path);
            unsafe {
                RegDeleteKeyW(self.root, PCWSTR(path.as_ptr())).ok()?;
            }
        }
        Ok(())
    }
    pub fn transaction(self) -> Result<Transaction> {
        #[cfg(any(test, feature = "isolated-tests"))]
        if self.root.0.is_null() {
            return Ok(Transaction {
                store: self,
                changes: Vec::new(),
                existing: false,
                done: false,
            });
        }
        Ok(Transaction {
            store: self,
            changes: Vec::new(),
            existing: self.open(ARP, KEY_READ)?.is_some(),
            done: false,
        })
    }
}

struct Change {
    path: &'static str,
    name: &'static str,
    before: Option<Value>,
    after: Option<Value>,
}

pub struct Transaction {
    store: Registry,
    changes: Vec<Change>,
    existing: bool,
    done: bool,
}
impl Transaction {
    pub fn put(
        &mut self,
        path: &'static str,
        name: &'static str,
        before: Option<&Value>,
        after: Option<&Value>,
    ) -> Result<()> {
        ensure!(
            self.store.read(path, name)?.as_ref() == before,
            "注册信息发生变化，请重新打开向导。"
        );
        if before == after {
            return Ok(());
        }
        self.store.write(path, name, after)?;
        self.changes.push(Change {
            path,
            name,
            before: before.cloned(),
            after: after.cloned(),
        });
        ensure!(
            self.store.read(path, name)?.as_ref() == after,
            "无法核实 Windows 中的更改。"
        );
        Ok(())
    }
    pub fn registration(&mut self, before: &Values, after: &Values) -> Result<()> {
        for name in FIELDS {
            self.put(ARP, name, before.get(name), after.get(name))?;
        }
        Ok(())
    }
    pub fn commit(&mut self, remove: bool) -> Result<()> {
        self.done = true;
        if remove {
            self.store.delete_empty(ARP)?;
        }
        Ok(())
    }
    pub fn rollback(&mut self) -> Result<()> {
        if self.done {
            return Ok(());
        }
        let mut missed = false;
        for change in self.changes.drain(..).rev() {
            let restored = (|| -> Result<()> {
                ensure!(
                    self.store.read(change.path, change.name)? == change.after,
                    "注册信息已变化。"
                );
                self.store
                    .write(change.path, change.name, change.before.as_ref())?;
                ensure!(
                    self.store.read(change.path, change.name)? == change.before,
                    "注册信息未还原。"
                );
                Ok(())
            })();
            missed |= restored.is_err();
        }
        self.done = true;
        if !self.existing {
            self.store.delete_empty(ARP)?;
        }
        if missed {
            bail!("部分注册信息在操作期间发生变化，请检查 Windows 中的启动和应用设置。");
        }
        Ok(())
    }
}
impl Drop for Transaction {
    fn drop(&mut self) {
        let _ = self.rollback();
    }
}

#[cfg(any(test, feature = "isolated-tests"))]
thread_local! {
    static TEST_DATA:std::cell::RefCell<BTreeMap<(String,String),Value>>=const{std::cell::RefCell::new(BTreeMap::new())};
    pub static VOLATILE_TEST:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
}
#[cfg(any(test, feature = "isolated-tests"))]
pub struct Sandbox(Option<(Key, String)>);
#[cfg(any(test, feature = "isolated-tests"))]
impl Sandbox {
    pub fn new() -> Result<Self> {
        if !VOLATILE_TEST.get() {
            TEST_DATA.with_borrow_mut(BTreeMap::clear);
            return Ok(Self(None));
        }
        let path = format!(
            r"Software\FordGantt.TT.Setup.Test.{}",
            uuid::Uuid::new_v4().simple()
        );
        let (key, fresh) = Registry {
            root: HKEY_CURRENT_USER,
            flags: REG_OPTION_VOLATILE,
        }
        .create(&path)?;
        ensure!(fresh, "Test key collision");
        Ok(Self(Some((key, path))))
    }
    pub fn registry(&self) -> Registry {
        Registry {
            root: self.0.as_ref().map(|(key, _)| key.0).unwrap_or_default(),
            flags: REG_OPTION_VOLATILE,
        }
    }
}
#[cfg(any(test, feature = "isolated-tests"))]
impl Drop for Sandbox {
    fn drop(&mut self) {
        let Some((key, branch)) = self.0.take() else {
            TEST_DATA.with_borrow_mut(BTreeMap::clear);
            return;
        };
        let root = Registry {
            root: key.0,
            flags: REG_OPTION_VOLATILE,
        };
        for (path, names) in [
            (ARP, &FIELDS[..]),
            (RUN, &[TITLE, LOGIN][..]),
            (APPROVED, &[TITLE, LOGIN][..]),
            (OLD_ARP, &["InstallLocation"][..]),
        ] {
            for name in names {
                let _ = root.write(path, name, None);
            }
            let mut prefix = Some(path);
            while let Some(candidate) = prefix {
                let _ = root.delete_empty(candidate);
                prefix = candidate.rsplit_once('\\').map(|(p, _)| p);
            }
        }
        drop(key);
        let _ = Registry::user().delete_empty(&branch);
        if !std::thread::panicking() {
            assert!(
                matches!(Registry::user().open(&branch, KEY_READ), Ok(None)),
                "isolated test registration was not cleaned"
            );
        }
    }
}
