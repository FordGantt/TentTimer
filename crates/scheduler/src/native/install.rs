//! Host identification uses file resources and layout markers only. Never
//! launch, expand, load as code or follow a shortcut to a candidate binary.
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{ErrorKind, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::{
        Com::CoTaskMemFree,
        Registry::*,
        WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
    },
    UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
};

use crate::{
    migration::{executable, same},
    task_xml::{LEGACY, PRODUCT},
};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn local(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    if text.len() <= 3
        || !text.as_bytes()[0].is_ascii_alphabetic()
        || &text.as_bytes()[1..3] != b":\\"
        || text.contains(['/', '\0'])
        || text[3..]
            .split('\\')
            .any(|s| s.is_empty() || s.contains(':') || s.ends_with([' ', '.']))
    {
        return false;
    }
    let root = wide(OsStr::new(&text[..3]));
    // SAFETY: the path is a NUL-terminated local drive root, never a UNC.
    if !matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    ) {
        return false;
    }
    let mut ancestors = path.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    for ancestor in ancestors {
        match fs::symlink_metadata(ancestor) {
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => (),
            Err(e) if e.kind() == ErrorKind::NotFound && ancestor != Path::new(&text[..3]) => break,
            _ => return false,
        }
    }
    true
}

fn plain_file(path: &Path) -> bool {
    local(path) && path.is_file()
}

struct Version {
    bytes: Vec<u32>,
}

impl Version {
    fn read(path: &Path) -> Option<Self> {
        if !plain_file(path) {
            return None;
        }
        let path = wide(path.as_os_str());
        // SAFETY: version.dll receives a validated path and a bounded aligned
        // buffer of at least the returned byte count. No code is executed.
        unsafe {
            let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
            if !(1..=4_194_304).contains(&size) {
                return None;
            }
            let mut bytes = vec![0u32; (size as usize).div_ceil(4)];
            if GetFileVersionInfoW(path.as_ptr(), 0, size, bytes.as_mut_ptr().cast()) == 0 {
                return None;
            }
            Some(Self { bytes })
        }
    }

    fn query(&self, key: &str, width: usize) -> Option<&[u8]> {
        let mut raw = null_mut();
        let mut count = 0;
        let key = wide(OsStr::new(key));
        let start = self.bytes.as_ptr().cast::<u8>();
        // SAFETY: a result is accepted only inside this initialized block.
        // Translation lengths count bytes, string lengths count WCHARs.
        unsafe {
            if VerQueryValueW(start.cast(), key.as_ptr(), &mut raw, &mut count) == 0
                || raw.is_null()
            {
                return None;
            }
            let offset = (raw as usize).checked_sub(start as usize)?;
            let length = (count as usize).checked_mul(width)?;
            if offset.checked_add(length)? > self.bytes.len() * 4 {
                return None;
            }
            Some(std::slice::from_raw_parts(start.add(offset), length))
        }
    }

    fn languages(&self) -> Vec<String> {
        self.query(r"\VarFileInfo\Translation", 1)
            .unwrap_or_default()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| {
                format!(
                    "{:04x}{:04x}",
                    u16::from_le_bytes([bytes[0], bytes[1]]),
                    u16::from_le_bytes([bytes[2], bytes[3]])
                )
            })
            .collect()
    }

    fn field(&self, language: &str, name: &str) -> Option<String> {
        let key = format!(r"\StringFileInfo\{language}\{name}");
        let mut units = self
            .query(&key, 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        if units.last() == Some(&0) {
            units.pop();
        }
        if units.contains(&0) {
            return None;
        }
        String::from_utf16(&units).ok()
    }

    fn is_v1(&self) -> bool {
        self.languages().iter().any(|language| {
            let field = |key| self.field(language, key);
            field("ProductName").as_deref() == Some(PRODUCT)
                && field("FileDescription").as_deref() == Some(PRODUCT)
                && field("CompanyName").as_deref() == Some("FordGantt")
                && field("ProductVersion").is_some_and(|s| s.starts_with("1."))
        })
    }

    fn is_v2(&self) -> bool {
        self.languages().iter().any(|language| {
            let field = |key| self.field(language, key);
            let Some(version) = field("ProductVersion") else {
                return false;
            };
            version.starts_with("2.")
                && version.split('.').count() == 3
                && version.split('.').all(|part| {
                    !part.is_empty()
                        && part.bytes().all(|b| b.is_ascii_digit())
                        && part.parse::<u16>().is_ok()
                })
                && field("FileVersion") == Some(format!("{version}.0"))
                && field("ProductName").as_deref() == Some(PRODUCT)
                && field("InternalName").as_deref() == Some(PRODUCT)
                && field("OriginalFilename").as_deref() == Some("TentTimer.exe")
                && field("FileDescription").as_deref() == Some(PRODUCT)
                && field("CompanyName").as_deref() == Some("FordGantt")
        })
    }
}

pub fn version_description(file: &Path) -> Option<String> {
    let version = Version::read(file)?;
    version.languages().iter().find_map(|language| {
        version
            .field(language, "FileDescription")
            .filter(|s| !s.trim().is_empty())
    })
}

fn registration(product: &str, name: &str) -> Option<String> {
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{product}");
    let mut data = vec![0u16; 32_768];
    let mut bytes = (data.len() * 2) as u32;
    // SAFETY: read one exact, non-expanded REG_SZ from the current account.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(OsStr::new(&key)).as_ptr(),
            wide(OsStr::new(name)).as_ptr(),
            RRF_RT_REG_SZ | RRF_NOEXPAND,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != 0 || bytes < 2 || bytes % 2 != 0 {
        return None;
    }
    data.truncate(bytes as usize / 2);
    if data.pop() != Some(0) || data.contains(&0) {
        return None;
    }
    String::from_utf16(&data).ok()
}

fn local_app_data() -> Option<PathBuf> {
    let mut text = null_mut();
    // SAFETY: the known-folder string is shell allocated and released here.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, null_mut(), &mut text) < 0
            || text.is_null()
        {
            return None;
        }
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(text, n)));
        CoTaskMemFree(text.cast());
        Some(path)
    }
}

/// A live v1 executable must belong to the former portable layout or the
/// user's verified Velopack root. Version strings alone do not confer ownership.
pub fn is_legacy_host(exe: &Path) -> bool {
    let Some(text) = exe.to_str() else {
        return false;
    };
    if !executable(text, PRODUCT) || !Version::read(exe).is_some_and(|v| v.is_v1()) {
        return false;
    }
    let Some(current) = exe.parent().filter(|p| {
        p.file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("current"))
    }) else {
        return false;
    };
    let Some(root) = current.parent() else {
        return false;
    };
    if !plain_file(&root.join("Update.exe")) {
        return false;
    }
    if plain_file(&root.join(".portable")) {
        return !root
            .file_name()
            .is_some_and(|v| v.eq_ignore_ascii_case("Resources"))
            || root
                .parent()
                .is_some_and(|outer| plain_file(&outer.join("TentTimer.exe")));
    }
    let Some(folder) = root.to_str() else {
        return false;
    };
    local_app_data().is_some_and(|d| d.join(PRODUCT).to_str().is_some_and(|s| same(s, folder)))
        || registration(PRODUCT, "InstallLocation")
            .is_some_and(|s| same(s.trim_end_matches('\\'), folder))
}

#[derive(Deserialize)]
struct Manifest {
    product: String,
    format: u32,
    version: String,
    root: String,
    app: String,
}

fn digest(file: &Path) -> Option<String> {
    let mut reader = File::open(file).ok()?;
    if reader.metadata().ok()?.len() > 512 * 1024 * 1024 {
        return None;
    }
    let mut buffer = [0u8; 64 * 1024];
    let mut hash = Sha256::new();
    loop {
        let size = reader.read(&mut buffer).ok()?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Some(format!("{:x}", hash.finalize()))
}

/// Recognize a v2 portable app by both its marker and the exact host version
/// resource. This is evidence for ownership checks, not a signature verifier.
pub fn is_portable_host(host: &Path) -> bool {
    if !host.to_str().is_some_and(|exe| executable(exe, PRODUCT)) || !plain_file(host) {
        return false;
    }
    let Some(root) = host.parent() else {
        return false;
    };
    let marker = root.join("TentTimer.portable");
    plain_file(&marker)
        && tt_store::read_bytes(&marker, 64)
            .ok()
            .flatten()
            .is_some_and(|bytes| {
                matches!(
                    bytes.as_slice(),
                    b"TentTimer portable v2"
                        | b"TentTimer portable v2\n"
                        | b"TentTimer portable v2\r\n"
                )
            })
        && Version::read(host).is_some_and(|v| v.is_v2())
}

fn current(exe: &str) -> bool {
    let host = Path::new(exe);
    if !executable(exe, PRODUCT) || !plain_file(host) {
        return false;
    }
    let Some(root) = host.parent() else {
        return false;
    };
    if is_portable_host(host) {
        return true;
    }
    let file = root.join(".tenttimer-install.json");
    if !plain_file(&file) {
        return false;
    }
    let Some(bytes) = tt_store::read_bytes(&file, 65_536).ok().flatten() else {
        return false;
    };
    let Ok(manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
        return false;
    };
    let Some(folder) = root.to_str() else {
        return false;
    };
    let install = |name| registration("TentTimer.FordGantt", name);
    let manifest_digest = format!("{:x}", Sha256::digest(&bytes));
    manifest.product == PRODUCT
        && manifest.format == 2
        && manifest.version.starts_with("2.")
        && same(&manifest.root, folder)
        && install("InstallLocation").is_some_and(|s| same(&s, folder))
        && install("InstallManifestSHA256").as_deref() == Some(&manifest_digest)
        && digest(host).as_deref() == Some(&manifest.app)
}

/// A legacy key must belong to an identifiable local binary. Missing
/// executables are handled separately, only for verified v2 destinations.
pub(super) fn legacy_to_current(from: &str, to: &str) -> bool {
    let old = Path::new(from);
    let origin = if executable(from, LEGACY) {
        Version::read(old).is_some_and(|v| {
            v.languages()
                .iter()
                .any(|language| v.field(language, "ProductName").as_deref() == Some(LEGACY))
        })
    } else {
        is_legacy_host(old)
    };
    origin && current(to)
}

pub(super) fn portable_to_installed(from: &str, to: &str) -> bool {
    let destination = Path::new(to);
    is_portable_host(Path::new(from))
        && !is_portable_host(destination)
        && current(to)
        && Version::read(destination).is_some_and(|v| v.is_v2())
}

pub(super) fn moved(from: &str, to: &str) -> bool {
    let path = Path::new(from);
    (executable(from, PRODUCT) || executable(from, LEGACY))
        && local(path)
        && fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
        && current(to)
}
