//! Only a 32-byte digest lives in Windows Credential Manager. DPAPI uses the
//! signed-in Windows account with no application secret or interactive prompt.
use super::{LocalBlock, security::pin_profile, wide};
use crate::storage::{Digest32, Protection};
use anyhow::{Result, bail, ensure};
use std::{
    fs::File,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND, GetLastError},
    Security::{
        Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
        Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    },
};
use zeroize::{Zeroize, Zeroizing};

pub(crate) struct WindowsProtection;

fn target(profile: &str) -> Result<Vec<u16>> {
    ensure!(
        profile.len() == 64 && profile.bytes().all(|b| b.is_ascii_hexdigit()),
        "ConfigInvalid"
    );
    Ok(wide(&format!("TentTimer:Automation:v1:{profile}")))
}

fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // Both functions treat input bytes as read-only. Only the returned
    // buffer belongs to this call, and must be wiped before LocalFree.
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        // The external digest, checked before decryption, is the integrity
        // boundary. Do not suggest resetting data when DPAPI is unavailable.
        let code = unsafe { GetLastError() };
        if !protect && matches!(code, ERROR_INVALID_DATA | ERROR_INVALID_PARAMETER) {
            bail!("ConfigInvalid");
        }
        bail!("AuthorityUnavailable");
    }
    ensure!(!output.pbData.is_null(), "AuthorityUnavailable");
    let _block = LocalBlock(output.pbData.cast());
    // DPAPI reports exactly cbData initialized bytes in its own allocation.
    let bytes = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let copy = bytes.to_vec();
    bytes.zeroize();
    Ok(copy)
}

struct Entry(*mut CREDENTIALW);
impl Drop for Entry {
    fn drop(&mut self) {
        // This pointer was returned successfully by CredReadW.
        unsafe {
            CredFree(self.0.cast());
        }
    }
}

impl Protection for WindowsProtection {
    fn pin(&self, file: &Path, create: bool) -> Result<Vec<File>> {
        pin_profile(file, create)
    }

    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>> {
        dpapi(plain, true)
    }

    fn unprotect(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        dpapi(data, false).map(Zeroizing::new)
    }

    fn read(&self, profile: &str) -> Result<Option<Digest32>> {
        let name = target(profile)?;
        let mut ptr = null_mut();
        // Read just the single exact application target. Never enumerate credentials.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) } == 0 {
            if unsafe { GetLastError() } == ERROR_NOT_FOUND {
                return Ok(None);
            }
            bail!("AuthorityUnavailable");
        }
        ensure!(!ptr.is_null(), "AuthorityUnavailable");
        let memory = Entry(ptr);
        // All fields in the returned allocation remain live until CredFree.
        let item = unsafe { &*memory.0 };
        ensure!(
            item.Type == CRED_TYPE_GENERIC
                && item.Persist == CRED_PERSIST_LOCAL_MACHINE
                && item.CredentialBlobSize == 32
                && !item.CredentialBlob.is_null()
                && !item.UserName.is_null(),
            "AuthorityUnavailable"
        );
        for (i, ch) in wide("TentTimer").iter().enumerate() {
            // UserName is NUL-terminated. A shorter string stops at the first mismatch.
            ensure!(
                unsafe { *item.UserName.add(i) } == *ch,
                "AuthorityUnavailable"
            );
        }
        let mut bytes = [0u8; 32];
        // Blob size and non-null storage were validated above.
        unsafe {
            std::ptr::copy_nonoverlapping(item.CredentialBlob, bytes.as_mut_ptr(), bytes.len());
        }
        Ok(Some(bytes))
    }

    fn commit(&self, profile: &str, mut digest: Digest32) -> Result<()> {
        let mut name = target(profile)?;
        let mut user = wide("TentTimer");
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            TargetName: name.as_mut_ptr(),
            UserName: user.as_mut_ptr(),
            CredentialBlobSize: 32,
            CredentialBlob: digest.as_mut_ptr(),
            ..Default::default()
        };
        // CredWriteW copies the stack-backed entry synchronously.
        ensure!(
            unsafe { CredWriteW(&entry, 0) } != 0,
            "AuthorityUnavailable"
        );
        Ok(())
    }

    fn remove(&self, profile: &str) -> Result<()> {
        if self.read(profile)?.is_none() {
            return Ok(());
        }
        let name = target(profile)?;
        // Only the verified grant associated with this exact path is removed.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0
            && unsafe { GetLastError() } != ERROR_NOT_FOUND
        {
            bail!("AuthorityUnavailable");
        }
        Ok(())
    }
}
