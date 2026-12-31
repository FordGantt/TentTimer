//! Handle-based file transactions. We never walk a directory tree to uninstall.
//! Pin each ancestor without delete sharing, open reparse points themselves, and
//! rename / mark for deletion through the same handle whose bytes we verified.
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Seek, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*},
    core::PCWSTR,
};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn same(left: &Path, right: &Path) -> bool {
    left.as_os_str().eq_ignore_ascii_case(right.as_os_str())
}

fn reserved(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (["COM", "LPT"].iter().any(|prefix| stem.starts_with(prefix))
        && matches!(
            stem.get(3..),
            Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        ))
}

pub fn check_local(path: &Path) -> Result<()> {
    let text = path.to_str().context("路径包含无效字符。")?;
    let bytes = text.as_bytes();
    ensure!(
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\",
        "请输入包含本地盘符的完整文件夹路径。"
    );
    ensure!(
        text.encode_utf16().count() < 259,
        "路径过长，请选择更短的路径。"
    );
    if bytes.len() > 3 {
        for part in text[3..].split('\\') {
            ensure!(
                !part.is_empty()
                    && !part.ends_with(['.', ' '])
                    && !reserved(part)
                    && !part.contains(['<', '>', ':', '"', '/', '|', '?', '*'])
                    && !part.chars().any(char::is_control),
                "路径不能含有无效字符、设备名或相对目录。"
            );
        }
    }
    // DRIVE_REMOVABLE / DRIVE_FIXED. Do not open remote shares or device paths.
    let root = wide(&text[..3]);
    ensure!(
        matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3),
        "请选择可用的本地磁盘。"
    );
    Ok(())
}

fn raw(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

fn file_id(info: &BY_HANDLE_FILE_INFORMATION) -> (u32, u32, u32) {
    (
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    )
}

enum Entry {
    Directory,
    SingleFile,
    BuildReference,
}

fn inspect(file: &File, path: &Path, entry: Entry) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(raw(file), &mut info)? };
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "为保护原文件，无法使用符号链接、联接或重定向路径。"
    );
    ensure!(
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0)
            == matches!(entry, Entry::Directory),
        "文件或文件夹类型不匹配。"
    );
    ensure!(
        !matches!(entry, Entry::SingleFile) || info.nNumberOfLinks == 1,
        "无法更改有多个硬链接的文件。"
    );
    let mut full = [0u16; 512];
    let n =
        unsafe { GetFinalPathNameByHandleW(raw(file), &mut full, FILE_NAME_NORMALIZED) } as usize;
    ensure!(n > 0 && n < full.len(), "无法核实文件的真实位置。");
    let full = String::from_utf16(&full[..n])?;
    let final_path = full
        .strip_prefix(r"\\?\")
        .context("无法核实文件所属磁盘。")?;
    ensure!(
        same(path, Path::new(final_path)),
        "请使用完整的实际路径，不要使用文件别名。"
    );
    Ok(info)
}

/// Cargo hard-links the top-level release binary to its private artifact.
/// Only the read-only package verifier can use this input. Do not expose a
/// mutable handle, bypass path/reparse checks, or relax the installer rules.
pub fn build_reference_hash(path: &Path, limit: u64) -> Result<String> {
    check_local(path)?;
    let _directory = Directory::open(path.parent().context("缺少构建目录。")?)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    inspect(&file, path, Entry::BuildReference)?;
    HeldFile {
        file,
        path: path.to_owned(),
    }
    .hash(limit)
}

fn dispose(file: &File) -> Result<()> {
    let flags = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            raw(file),
            FileDispositionInfo,
            std::ptr::from_ref(&flags).cast(),
            std::mem::size_of_val(&flags) as u32,
        )?
    };
    Ok(())
}

fn open_dir(path: &Path, deleting: bool) -> std::io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0 | if deleting { DELETE.0 } else { 0 })
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
}

struct Pin {
    file: File,
    path: PathBuf,
    created: bool,
    id: (u32, u32, u32),
}
impl Pin {
    fn remove_empty(self) -> Result<()> {
        let Self { file, path, id, .. } = self;
        drop(file);
        let deleting = open_dir(&path, true)?;
        let info = inspect(&deleting, &path, Entry::Directory)?;
        ensure!(file_id(&info) == id, "文件夹在操作期间发生了变化。");
        dispose(&deleting)
    }
}

pub struct Directory {
    pins: Vec<Pin>,
    pub path: PathBuf,
    committed: bool,
}

impl Directory {
    /// Return the closest existing ancestor without probing through a link.
    pub fn nearest(path: &Path) -> Result<Self> {
        check_local(path)?;
        let mut out = Self {
            pins: Vec::new(),
            path: PathBuf::new(),
            committed: false,
        };
        let ancestors: Vec<_> = path.ancestors().collect();
        for ancestor in ancestors.into_iter().rev() {
            match open_dir(ancestor, false) {
                Ok(file) => out.pin(ancestor, file, false)?,
                Err(e) if e.kind() == ErrorKind::NotFound => break,
                Err(e) => return Err(e).context("无法访问所选文件夹。"),
            }
        }
        ensure!(!out.pins.is_empty(), "无法访问本地磁盘。");
        Ok(out)
    }
    pub fn open(path: &Path) -> Result<Self> {
        let dir = Self::nearest(path)?;
        ensure!(same(&dir.path, path), "找不到文件夹。");
        Ok(dir)
    }
    fn pin(&mut self, path: &Path, file: File, created: bool) -> Result<()> {
        let info = inspect(&file, path, Entry::Directory)?;
        self.path = path.to_owned();
        self.pins.push(Pin {
            file,
            path: self.path.clone(),
            created,
            id: file_id(&info),
        });
        Ok(())
    }
    pub fn create(path: &Path) -> Result<Self> {
        let mut out = Self::nearest(path)?;
        let rest = path.strip_prefix(&out.path)?;
        for part in rest.iter() {
            let next = out.path.join(part);
            fs::create_dir(&next).context("无法创建安装目录，请选择有写入权限的位置。")?;
            let file = open_dir(&next, false)?;
            out.pin(&next, file, true)?;
        }
        Ok(out)
    }
    pub fn free_bytes(&self) -> Result<u64> {
        let path = wide(&self.path);
        let mut bytes = 0;
        unsafe { GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), Some(&mut bytes), None, None)? };
        Ok(bytes)
    }
    pub fn writable(&self) -> Result<()> {
        self.temporary(&[])?.delete()
    }
    pub fn empty(&self) -> Result<bool> {
        Ok(fs::read_dir(&self.path)?.next().is_none())
    }
    pub fn retain(&mut self) {
        self.committed = true;
    }
    /// Remove just the verified installation directory, never its children or ancestors.
    pub fn remove_empty(&mut self) -> Result<()> {
        ensure!(
            self.pins.len() > 1 && self.empty()?,
            "文件夹内还有其他文件。"
        );
        self.committed = true;
        self.pins
            .pop()
            .context("没有可移除的目录。")?
            .remove_empty()
    }
    pub fn file(&self, name: &str, edit: bool) -> Result<Option<HeldFile>> {
        ensure!(
            Path::new(name).file_name() == Some(OsStr::new(name)),
            "文件名无效。"
        );
        let path = self.path.join(name);
        check_local(&path)?;
        let mut options = OpenOptions::new();
        options
            .access_mode(FILE_GENERIC_READ.0 | if edit { DELETE.0 } else { 0 })
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .share_mode(FILE_SHARE_READ.0);
        let file = match options.open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("无法打开 {name}，请先退出正在使用它的程序。"));
            }
        };
        inspect(&file, &path, Entry::SingleFile)?;
        Ok(Some(HeldFile { file, path }))
    }
    pub fn read(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        self.file(name, false)?
            .with_context(|| format!("缺少 {name}。"))?
            .read(limit)
    }
    pub fn temporary(&self, bytes: &[u8]) -> Result<HeldFile> {
        self.create_new(&format!(".tt-{}.tmp", Uuid::new_v4().simple()), bytes)
    }
    pub fn create_new(&self, name: &str, bytes: &[u8]) -> Result<HeldFile> {
        ensure!(
            Path::new(name).file_name() == Some(OsStr::new(name)),
            "文件名无效。"
        );
        let path = self.path.join(name);
        check_local(&path)?;
        let file = OpenOptions::new()
            .access_mode(FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0 | DELETE.0)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)
            .context("无法在此目录写入文件。")?;
        let mut held = HeldFile { file, path };
        let result = (|| -> Result<()> {
            inspect(&held.file, &held.path, Entry::SingleFile)?;
            held.file.write_all(bytes)?;
            held.file.sync_all()?;
            ensure!(
                held.hash(bytes.len() as u64)? == digest(bytes),
                "写入后校验未通过。"
            );
            Ok(())
        })();
        if let Err(e) = result {
            let _ = held.delete();
            return Err(e);
        }
        Ok(held)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        if !self.committed {
            while self.pins.last().is_some_and(|p| p.created) {
                if let Some(pin) = self.pins.pop() {
                    let _ = pin.remove_empty();
                }
            }
        }
    }
}

pub struct HeldFile {
    file: File,
    pub path: PathBuf,
}
impl HeldFile {
    pub(crate) fn prefix(&mut self, limit: u64) -> Result<(Vec<u8>, u64)> {
        let len = self.file.metadata()?.len();
        let mut bytes = vec![0; usize::try_from(len.min(limit))?];
        self.file.rewind()?;
        self.file.read_exact(&mut bytes)?;
        Ok((bytes, len))
    }

    /// Convert the just-created scratch file to a read-only, delete-on-close
    /// handle. Reopen the original file object, never a substituted pathname.
    /// The bridge keeps its ID reserved while dropping the writing handle,
    /// which Windows cannot retain on a launchable executable.
    pub fn temporary_image(self, expected: &[u8]) -> Result<File> {
        let before = inspect(&self.file, &self.path, Entry::SingleFile)?;
        let bridge = OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&self.path)?;
        ensure!(
            file_id(&inspect(&bridge, &self.path, Entry::SingleFile)?) == file_id(&before),
            "卸载临时文件已发生变化。"
        );
        drop(self.file);
        // SAFETY: the bridge remains open. ReOpenFile returns a new owned
        // handle, transferred exactly once to File, or an error.
        let image = unsafe {
            let handle = ReOpenFile(
                raw(&bridge),
                FILE_GENERIC_READ.0,
                FILE_SHARE_READ,
                FILE_FLAG_DELETE_ON_CLOSE,
            )?;
            File::from_raw_handle(handle.0)
        };
        let mut lock = Self::checked_image(&self.path, image)?;
        ensure!(
            lock.hash(expected.len() as u64)? == digest(expected),
            "卸载临时文件校验失败。"
        );
        Ok(lock.file)
    }

    /// Validate an inherited image handle under the same rules as an owned file.
    pub fn checked_image(path: &Path, file: File) -> Result<Self> {
        check_local(path)?;
        inspect(&file, path, Entry::SingleFile)?;
        Ok(Self {
            file,
            path: path.to_owned(),
        })
    }

    pub fn handle(&self) -> &File {
        &self.file
    }

    // version.dll cannot inspect an executable while the writing handle holds
    // DELETE access. Keep an independent reference alive across the transition
    // so the OS cannot reuse the original file ID. Check both identity and
    // contents again under the final lock, including before a rollback delete.
    fn lock_image(&mut self, for_removal: bool, proof: &ImageProof) -> Result<()> {
        let id = file_id(&inspect(&self.file, &self.path, Entry::SingleFile)?);
        let open = |remove: bool, sharing: FILE_SHARE_MODE| -> Result<File> {
            let file = OpenOptions::new()
                .access_mode(FILE_GENERIC_READ.0 | if remove { DELETE.0 } else { 0 })
                .share_mode(sharing.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(&self.path)?;
            ensure!(
                file_id(&inspect(&file, &self.path, Entry::SingleFile)?) == id,
                "程序文件在校验时被替换。"
            );
            Ok(file)
        };
        self.file = open(
            false,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?;
        self.file = open(for_removal, FILE_SHARE_READ)?;
        ensure!(
            self.hash(proof.len)? == proof.hash,
            "程序文件在校验时被修改。"
        );
        Ok(())
    }

    pub fn read(&mut self, limit: u64) -> Result<Vec<u8>> {
        ensure!(self.file.metadata()?.len() <= limit, "文件超出允许大小。");
        self.file.rewind()?;
        let mut bytes = Vec::new();
        std::io::Read::by_ref(&mut self.file)
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= limit, "文件大小发生变化。");
        Ok(bytes)
    }
    pub fn hash(&mut self, limit: u64) -> Result<String> {
        ensure!(self.file.metadata()?.len() <= limit, "文件超出允许大小。");
        self.file.rewind()?;
        let mut hash = Sha256::new();
        ensure!(
            std::io::copy(
                &mut std::io::Read::by_ref(&mut self.file).take(limit + 1),
                &mut hash
            )? <= limit,
            "文件大小发生变化。"
        );
        Ok(format!("{:x}", hash.finalize()))
    }
    fn rename(&mut self, destination: &Path) -> Result<()> {
        // FILE_RENAME_INFO with storage for its trailing, variable-length UTF-16 name.
        #[repr(C)]
        struct Name {
            replace: u32,
            root: HANDLE,
            len: u32,
            chars: [u16; 260],
        }
        check_local(destination)?;
        let path = wide(destination);
        let mut name = Name {
            replace: 0,
            root: HANDLE::default(),
            len: ((path.len() - 1) * 2) as u32,
            chars: [0; 260],
        };
        name.chars[..path.len()].copy_from_slice(&path);
        unsafe {
            SetFileInformationByHandle(
                raw(&self.file),
                FileRenameInfo,
                std::ptr::from_ref(&name).cast(),
                std::mem::size_of_val(&name) as u32,
            )?
        };
        self.path = destination.to_owned();
        Ok(())
    }
    pub fn delete(self) -> Result<()> {
        dispose(&self.file)
    }
}

#[derive(Default)]
pub struct Changes {
    changes: Vec<Change>,
}
struct Change {
    live: PathBuf,
    backup: Option<HeldFile>,
    current: Option<HeldFile>,
    image: Option<ImageProof>,
}
struct ImageProof {
    len: u64,
    hash: String,
}
impl Change {
    fn discard(&mut self) -> Result<()> {
        if let Some(mut current) = self.current.take() {
            if let Some(proof) = &self.image {
                current.lock_image(true, proof)?;
            }
            current.delete()?;
        }
        Ok(())
    }
}

/// A manual or unattended upgrade may need to replace a bundled text file
/// edited by the user. Preflight checks conflicts before shutdown. The worker
/// re-checks under the original file lock and includes any copy in its rollback.
pub fn preserve_document(
    dir: &Directory,
    name: &str,
    version: &str,
    contents: &[u8],
    changes: Option<&mut Changes>,
) -> Result<u64> {
    use crate::identity::{LIC_NAME, NOTICE_NAME};
    ensure!(
        matches!(name, "README.txt" | LIC_NAME | NOTICE_NAME),
        "无效的文档名称。"
    );
    crate::release::Version::parse(version)?;
    let previous = format!("{name}.v{version}.bak");
    if let Some(mut backup) = dir.file(&previous, false)? {
        ensure!(
            backup.read(contents.len() as u64)? == contents,
            "文档备份已存在且内容不同，请先保留两个版本。"
        );
        return Ok(0);
    }
    if let Some(tx) = changes {
        tx.replace(dir, &previous, None, Some(contents))?;
    }
    Ok(contents.len() as u64)
}

impl Changes {
    pub fn replace_image(
        &mut self,
        dir: &Directory,
        name: &str,
        old: Option<HeldFile>,
        bytes: &[u8],
    ) -> Result<()> {
        self.replace(dir, name, old, Some(bytes))?;
        let change = self.changes.last_mut().context("未暂存主程序。")?;
        let proof = change.image.insert(ImageProof {
            len: bytes.len() as u64,
            hash: digest(bytes),
        });
        change
            .current
            .as_mut()
            .context("新主程序已丢失。")?
            .lock_image(false, proof)
    }

    pub fn replace(
        &mut self,
        dir: &Directory,
        name: &str,
        mut old: Option<HeldFile>,
        bytes: Option<&[u8]>,
    ) -> Result<()> {
        let live = dir.path.join(name);
        if let Some(file) = old.as_mut() {
            ensure!(same(&file.path, &live), "原文件位置发生变化。");
            file.rename(
                &dir.path
                    .join(format!(".tt-{}.bak", Uuid::new_v4().simple())),
            )
            .with_context(|| format!("无法移动 {name}。请先从托盘退出 TentTimer。"))?;
        }
        self.changes.push(Change {
            live: live.clone(),
            backup: old,
            current: None,
            image: None,
        });
        if let Some(bytes) = bytes {
            let mut incoming = dir.temporary(bytes)?;
            if let Err(error) = incoming.rename(&live) {
                let _ = incoming.delete();
                return Err(error).with_context(|| format!("无法写入 {name}，已保留原文件。"));
            }
            self.changes.last_mut().unwrap().current = Some(incoming);
        }
        Ok(())
    }
    pub fn commit(&mut self, warnings: &mut Vec<String>) {
        for change in self.changes.drain(..) {
            if let Some(backup) = change.backup {
                let path = backup.path.clone();
                if backup.delete().is_err() {
                    warnings.push(format!("文件仍被占用，已保留临时副本 {}。", path.display()));
                }
            }
        }
    }
    pub fn rollback(&mut self) -> Result<()> {
        let mut missed = vec![];
        for mut change in self.changes.drain(..).rev() {
            if change.discard().is_err() {
                missed.push(change.live.clone());
            }
            if let Some(mut backup) = change.backup
                && backup.rename(&change.live).is_err()
            {
                missed.push(backup.path);
            }
        }
        if !missed.is_empty() {
            bail!("回退时部分文件被占用，请保留并检查 {missed:?}。");
        }
        Ok(())
    }
}
impl Drop for Changes {
    fn drop(&mut self) {
        let _ = self.rollback();
    }
}
