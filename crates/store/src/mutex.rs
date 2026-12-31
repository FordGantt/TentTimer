//! Short, reentrant transactions shared across login sessions of one user.
//! Only that user and SYSTEM can open objects in the private namespace.
use anyhow::{Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    io::Error,
    marker::PhantomData,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    System::Threading::*,
};

const PREFIX: &str = "TentTimer.Private.v2";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Memory(HLOCAL);
impl Drop for Memory {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}
struct Boundary(HANDLE);
impl Drop for Boundary {
    fn drop(&mut self) {
        unsafe {
            DeleteBoundaryDescriptor(self.0);
        }
    }
}

fn check(ok: i32) -> std::io::Result<()> {
    if ok == 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Reserve the alias until process exit. Never destroy a namespace in use by a peer.
fn reserve() -> std::io::Result<usize> {
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = Handle(token);
        let mut needed = 0;
        GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut needed);
        if needed < size_of::<TOKEN_USER>() as u32 {
            return Err(Error::last_os_error());
        }
        let mut storage = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        check(GetTokenInformation(
            token.0,
            TokenUser,
            storage.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ))?;
        let sid = (*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let alias = wide(PREFIX);
        let raw = CreateBoundaryDescriptorW(alias.as_ptr(), 0);
        if raw.is_null() {
            return Err(Error::last_os_error());
        }
        let mut boundary = Boundary(raw);
        check(AddSIDToBoundaryDescriptor(&mut boundary.0, sid))?;
        let mut text = null_mut();
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let _text = Memory(text.cast());
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        let user = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        let sddl = wide(&format!("O:{user}D:P(A;;GA;;;{user})(A;;GA;;;SY)"));
        let mut sd = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut sd,
            null_mut(),
        ))?;
        let _sd = Memory(sd);
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let mut h = CreatePrivateNamespaceW(&sa, boundary.0, alias.as_ptr());
        if h.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            h = OpenPrivateNamespaceW(boundary.0, alias.as_ptr());
        }
        if h.is_null() {
            return Err(Error::last_os_error());
        }
        Ok(h as usize)
    }
}

fn open(path: &Path, kind: &str) -> Result<(Handle, bool)> {
    static NS: OnceLock<std::result::Result<usize, Error>> = OnceLock::new();
    if let Err(e) = NS.get_or_init(reserve) {
        bail!("Private user namespace: {e}")
    }
    let absolute = std::path::absolute(path)?;
    let mut hasher = Sha256::new();
    let text = absolute.to_string_lossy();
    for unit in std::ffi::OsStr::new(&text.trim_start_matches(r"\\?\").to_uppercase()).encode_wide()
    {
        hasher.update(unit.to_le_bytes());
    }
    let name = wide(&format!(r"{PREFIX}\{kind}-{:x}", hasher.finalize()));
    unsafe {
        SetLastError(0);
        let h = CreateMutexW(null(), 0, name.as_ptr());
        if h.is_null() {
            return Err(Error::last_os_error().into());
        }
        let new = GetLastError() != ERROR_ALREADY_EXISTS;
        Ok((Handle(h), new))
    }
}

/// A mutex must be released on the same OS thread on which it was acquired.
#[must_use]
pub struct Lease(Handle, PhantomData<Rc<()>>);
impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.0);
        }
    }
}

fn acquire(path: &Path, timeout: u32) -> Result<Option<Lease>> {
    let (h, _) = open(path, "Store")?;
    match unsafe { WaitForSingleObject(h.0, timeout) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Some(Lease(h, PhantomData))),
        WAIT_TIMEOUT => Ok(None),
        _ => Err(Error::last_os_error().into()),
    }
}
pub fn lock(path: &Path) -> Result<Lease> {
    let guard = acquire(path, 5000)?;
    ensure!(guard.is_some(), "TentTimer data is busy");
    Ok(guard.unwrap())
}
pub fn try_lock(path: &Path) -> Result<Option<Lease>> {
    acquire(path, 0)
}

/// Atomic first creator, independent of thread ownership. Closing the last handle
/// releases the claim, including when the owning application crashes.
#[must_use]
pub struct Claim {
    _handle: Handle,
}
// SAFETY: only the kernel's close operation is used on this handle after creation.
unsafe impl Send for Claim {}
unsafe impl Sync for Claim {}

pub fn claim(path: &Path) -> Result<Option<Claim>> {
    let (handle, created) = open(path, "Claim")?;
    Ok(created.then_some(Claim { _handle: handle }))
}
