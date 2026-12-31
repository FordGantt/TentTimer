//! Approval binds the executable bytes, file identity, spelling and scoped
//! shared ACL exception. Open handles pin every component through CreateProcess.
use super::{LocalBlock, wide};
use crate::model::{LaunchIdentity, path_eq, program};
use anyhow::{Result, anyhow, ensure};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, HANDLE},
    Security::{
        ACL,
        Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT},
        DACL_SECURITY_INFORMATION, GetAce, GetTokenInformation, IsValidAcl, IsValidSid,
        OWNER_SECURITY_INFORMATION, PSID, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation,
        TokenUser,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        READ_CONTROL,
    },
    System::Threading::{
        CREATE_NO_WINDOW, CreateProcessW, GetCurrentProcess, OpenProcessToken, PROCESS_INFORMATION,
        STARTUPINFOW,
    },
};

const FILE_MUTABLE: u32 = 0x500D_0116;
#[cfg(test)]
mod tests;
const DIRECTORY_MUTABLE: u32 = 0x500D_0140;
const MODIFY: u32 = 0x0013_01BF; // FileSystemRights.Modify | Synchronize
const DELETE_CHILD: u32 = 0x40;

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(text, "{b:02X}");
    }
    text
}

fn unsafe_access(mask: u32, directory: bool, direct: bool) -> bool {
    let rights = if !directory {
        FILE_MUTABLE
    } else if direct {
        DIRECTORY_MUTABLE | 0x116
    } else {
        DIRECTORY_MUTABLE
    };
    mask & rights != 0
}

fn trusted(sid: &str, user: &str) -> bool {
    sid == user
        || matches!(
            sid,
            "S-1-5-18"
                | "S-1-5-32-544"
                | "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
        )
}

/// One independently approved set of shared grants per executable path.
/// This type is never used to allow shared writes to the preset store.
#[derive(Default)]
struct SharedAccess {
    grants: String,
    component: usize,
    authenticated: u32,
    additional: u32,
    denied: u32,
}

impl SharedAccess {
    fn begin(&mut self, directory: bool) {
        self.component += 1;
        self.authenticated = 0;
        self.additional = 0;
        self.denied = if directory { 0 } else { DELETE_CHILD };
    }

    fn deny(&mut self, sid: &str, mask: u32) {
        if sid == "S-1-1-0" {
            self.denied |= mask & DELETE_CHILD;
        }
    }

    fn allow(&mut self, sid: &str, mask: u32) -> bool {
        if sid == "S-1-5-11" {
            if mask & !MODIFY != 0 {
                return false;
            }
            self.authenticated |= mask;
        } else {
            let Some(extra) = sid.strip_prefix("S-1-4-") else {
                return false;
            };
            let parts: Vec<_> = extra.split('-').collect();
            let effective = mask & !self.denied;
            if parts.len() != 2
                || parts.iter().any(|s| s.parse::<u32>().is_err())
                || effective == 0
                || effective & !MODIFY != 0
            {
                return false;
            }
            self.additional |= effective;
        }
        use std::fmt::Write;
        let _ = write!(self.grants, "{}:{sid}:{mask:08X};", self.component);
        true
    }

    fn valid(&self) -> bool {
        self.additional & !self.authenticated == 0
    }

    fn fingerprint(&self) -> Option<String> {
        (!self.grants.is_empty()).then(|| hex(&Sha256::digest(self.grants.as_bytes())))
    }
}

/// The caller supplies a SID from a live token or validated Windows descriptor.
unsafe fn sid_string(sid: PSID) -> Result<String> {
    let mut ptr = null_mut();
    // ConvertSidToStringSidW allocates a terminated string owned by the caller.
    unsafe {
        ensure!(
            !sid.is_null()
                && IsValidSid(sid) != 0
                && ConvertSidToStringSidW(sid, &mut ptr) != 0
                && !ptr.is_null(),
            "InvalidSid"
        );
        let _memory = LocalBlock(ptr.cast());
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        Ok(String::from_utf16(std::slice::from_raw_parts(ptr, len))?)
    }
}

pub(super) fn process_user(process: HANDLE, require_standard_user: bool) -> Result<String> {
    let mut raw = null_mut();
    // OpenProcessToken returns a new owned handle. Windows fills a TOKEN_USER
    // followed by a variable length SID in a pointer-aligned caller buffer.
    unsafe {
        ensure!(
            OpenProcessToken(process, TOKEN_QUERY, &mut raw) != 0,
            "InvalidToken"
        );
        let _token = OwnedHandle::from_raw_handle(raw);
        let mut size = 0;
        if require_standard_user {
            let mut elevation = TOKEN_ELEVATION::default();
            ensure!(
                GetTokenInformation(
                    raw,
                    TokenElevation,
                    (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &mut size
                ) != 0
                    && elevation.TokenIsElevated == 0,
                "Elevated"
            );
        }
        GetTokenInformation(raw, TokenUser, null_mut(), 0, &mut size);
        ensure!(
            (size_of::<TOKEN_USER>()..=4096).contains(&(size as usize)),
            "InvalidToken"
        );
        let mut bytes = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        ensure!(
            GetTokenInformation(raw, TokenUser, bytes.as_mut_ptr().cast(), size, &mut size) != 0,
            "InvalidToken"
        );
        sid_string((*bytes.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

pub(super) fn current_user() -> Result<String> {
    // This pseudo handle is borrowed for the duration of the token query.
    process_user(unsafe { GetCurrentProcess() }, false)
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(offset..offset + 4)
            .ok_or_else(|| anyhow!("InvalidAce"))?
            .try_into()?,
    ))
}

/// SID offset differs between the common, callback and object ACE layouts.
fn ace_sid(data: &[u8], kind: u8) -> Result<String> {
    let offset = match kind {
        0 | 1 | 9 => 8,
        5 | 11 => {
            let flags = read_u32(data, 8)?;
            12 + 16 * (flags & 3).count_ones() as usize
        }
        _ => return Err(anyhow!("InvalidAce")),
    };
    let bytes = data.get(offset..).ok_or_else(|| anyhow!("InvalidAce"))?;
    ensure!(
        bytes.len() >= 8 && bytes.len() >= 8 + usize::from(bytes[1]) * 4,
        "InvalidAce"
    );
    // The SID has a bounded length and the descriptor remains alive here.
    unsafe { sid_string(bytes.as_ptr().cast_mut().cast()) }
}

fn inspect_acl(
    file: &File,
    user: &str,
    directory: bool,
    direct: bool,
    mut review: Option<&mut SharedAccess>,
) -> Result<()> {
    let mut owner = null_mut();
    let mut acl: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    // GetSecurityInfo owns all pointers through the returned descriptor.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    };
    ensure!(result == 0 && !descriptor.is_null(), "UnsafeAcl");
    let _memory = LocalBlock(descriptor);
    // Reject null DACLs and untrusted owners before inspecting individual ACEs.
    let count = unsafe {
        ensure!(
            !acl.is_null() && IsValidAcl(acl) != 0 && trusted(&sid_string(owner)?, user),
            "UnsafeAcl"
        );
        (*acl).AceCount
    };
    if let Some(shared) = &mut review {
        shared.begin(directory);
    }
    for index in 0..u32::from(count) {
        let mut ptr = null_mut();
        // GetAce returns an ACE_HEADER at the beginning of an entry in the
        // validated ACL. Its size includes the header itself.
        let data = unsafe {
            ensure!(
                GetAce(acl, index, &mut ptr) != 0 && !ptr.is_null(),
                "InvalidAce"
            );
            let head = std::slice::from_raw_parts(ptr.cast::<u8>(), 4);
            let size = u16::from_le_bytes([head[2], head[3]]) as usize;
            ensure!(
                size >= 4 && size <= usize::from((*acl).AclSize),
                "InvalidAce"
            );
            std::slice::from_raw_parts(ptr.cast::<u8>(), size)
        };
        if data[1] & 8 != 0 {
            continue;
        } // INHERIT_ONLY_ACE
        let kind = data[0];
        if !matches!(kind, 0 | 1 | 4 | 5 | 9 | 11) {
            continue;
        }
        let mask = read_u32(data, 4)?;
        if kind == 1 {
            if let Some(shared) = &mut review {
                shared.deny(&ace_sid(data, kind)?, mask);
            }
            continue;
        }
        if !unsafe_access(mask, directory, direct) {
            continue;
        }
        let sid = ace_sid(data, kind)?;
        if trusted(&sid, user) {
            continue;
        }
        ensure!(
            kind == 0
                && review
                    .as_deref_mut()
                    .is_some_and(|shared| shared.allow(&sid, mask)),
            "UnsafeAcl"
        );
    }
    ensure!(review.is_none_or(|shared| shared.valid()), "UnsafeAcl");
    Ok(())
}

fn verify_object(
    file: &File,
    user: &str,
    directory: bool,
    direct: bool,
    review: Option<&mut SharedAccess>,
) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The native call writes one BY_HANDLE_FILE_INFORMATION.
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0,
        "InvalidFile"
    );
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) == directory,
        "UnsafeFile"
    );
    inspect_acl(file, user, directory, direct, review)?;
    Ok(info)
}

fn final_path(file: &File) -> Result<String> {
    let mut path = vec![0u16; 32768];
    // Windows returns the character count without a NUL on success.
    let written = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            0,
        )
    } as usize;
    ensure!(written > 0 && written < path.len(), "InvalidFile");
    let value = String::from_utf16(&path[..written])?;
    Ok(value.strip_prefix(r"\\?\").unwrap_or(&value).to_owned())
}

pub(super) fn drive_type(path: &str) -> u32 {
    let b = path.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !matches!(b[2], b'\\' | b'/') {
        return 0;
    }
    let root = [b[0] as u16, b':' as u16, b'\\' as u16, 0];
    // Drive-qualified, terminated root, independent of the process current directory.
    unsafe { GetDriveTypeW(root.as_ptr()) }
}

fn pin_parents(
    path: &Path,
    user: &str,
    create: bool,
    mut review: Option<&mut SharedAccess>,
) -> Result<Vec<File>> {
    ensure!(
        drive_type(path.to_str().unwrap_or_default()) == 3,
        "BadPath"
    );
    let parent = path.parent().ok_or_else(|| anyhow!("BadPath"))?;
    let mut chain: Vec<_> = parent.ancestors().collect();
    chain.reverse();
    let mut pins = Vec::with_capacity(chain.len());
    for dir in chain {
        if create && !dir.try_exists()? {
            match fs::create_dir(dir) {
                Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => {
                    return Err(err.into());
                }
                _ => {}
            }
        }
        let handle = OpenOptions::new()
            .read(true)
            .access_mode(READ_CONTROL)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)?;
        verify_object(&handle, user, true, dir == parent, review.as_deref_mut())?;
        if review.is_none() && dir == parent {
            ensure!(
                path_eq(dir.to_str().unwrap_or_default(), &final_path(&handle)?),
                "UnsafeStorage"
            );
        }
        pins.push(handle);
    }
    Ok(pins)
}

pub(crate) fn pin_profile(path: &Path, create: bool) -> Result<Vec<File>> {
    current_user()
        .and_then(|user| pin_parents(path, &user, create, None))
        .map_err(|_| anyhow!("UnsafeStorage"))
}

pub(super) struct OpenedLaunch {
    pub identity: LaunchIdentity,
    _file: File,
    _directories: Vec<File>,
}

pub fn authorize_launch(path: &str) -> Result<LaunchIdentity> {
    OpenedLaunch::open(path, None).map(|launch| launch.identity)
}

impl OpenedLaunch {
    pub(super) fn open(path: &str, expected: Option<&LaunchIdentity>) -> Result<Self> {
        Self::inspect(path, expected).map_err(|_| {
            anyhow!(if expected.is_some() {
                "LaunchReview"
            } else {
                "UnsafeProgram"
            })
        })
    }

    fn inspect(path: &str, expected: Option<&LaunchIdentity>) -> Result<Self> {
        ensure!(program(path), "BadProgram");
        let full = PathBuf::from(path.replace('/', r"\"));
        let user = current_user()?;
        let mut review = SharedAccess::default();
        let pins = pin_parents(&full, &user, false, Some(&mut review))?;
        let mut file = OpenOptions::new()
            .read(true)
            .access_mode(GENERIC_READ | READ_CONTROL)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&full)?;
        let info = verify_object(&file, &user, false, false, Some(&mut review))?;
        let canonical = final_path(&file)?;
        ensure!(
            path_eq(full.to_str().unwrap_or_default(), &canonical) && program(&canonical),
            "UnsafeProgram"
        );
        let mut sha = Sha256::new();
        let mut buf = vec![0u8; 128 * 1024];
        loop {
            let len = file.read(&mut buf)?;
            if len == 0 {
                break;
            }
            sha.update(&buf[..len]);
        }
        let identity = LaunchIdentity {
            version: 1,
            canonical_path: canonical,
            volume_serial_number: info.dwVolumeSerialNumber,
            file_id: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            sha256: hex(&sha.finalize()),
            shared_access_hash: review.fingerprint(),
        };
        ensure!(
            identity.is_valid() && expected.is_none_or(|prior| prior.same_file(&identity)),
            "LaunchReview"
        );
        Ok(Self {
            identity,
            _file: file,
            _directories: pins,
        })
    }

    pub(super) fn start(&self, arguments: &str, background: bool) -> Result<(u32, OwnedHandle)> {
        ensure!(!crate::isolated_profile(), "Disabled");
        let path = &self.identity.canonical_path;
        let executable = wide(path);
        let dir = wide(
            Path::new(path)
                .parent()
                .and_then(Path::to_str)
                .ok_or_else(|| anyhow!("BadPath"))?,
        );
        let mut command = if arguments.is_empty() {
            wide(&format!("\"{path}\""))
        } else {
            wide(&format!("\"{path}\" {arguments}"))
        };
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        // Explicit canonical image, no shell, no inherited handles, no elevation.
        // lpCommandLine must point at a writable UTF-16 buffer.
        unsafe {
            ensure!(
                CreateProcessW(
                    executable.as_ptr(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    if background { CREATE_NO_WINDOW } else { 0 },
                    null(),
                    dir.as_ptr(),
                    &startup,
                    &mut process
                ) != 0,
                "OpenFailed"
            );
            drop(OwnedHandle::from_raw_handle(process.hThread));
            Ok((
                process.dwProcessId,
                OwnedHandle::from_raw_handle(process.hProcess),
            ))
        }
    }
}
