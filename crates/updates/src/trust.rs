//! Release image identity supplements the mandatory GitHub asset digest. Check
//! embedded Authenticode signatures offline when present. Signed deployments
//! cannot transition to unsigned binaries through the automatic update path.
use crate::{
    files::{Directory, HeldFile, wide},
    identity::APP_NAME,
    release::{self, Version},
    timing::{Failure, Kind},
};
use anyhow::{Context, Result, ensure};
use std::{path::Path, ptr};
use windows::{
    Win32::{
        Foundation::HWND,
        Security::WinTrust::*,
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
    },
    core::PCWSTR,
};

#[derive(Clone, Copy)]
pub enum Product {
    Program,
    Installer,
}

fn field<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N]> {
    Ok(data
        .get(offset..offset + N)
        .context("程序头不完整。")?
        .try_into()?)
}

// For a PE32+ image the certificate table is data directory 4. Its address
// is a file offset. Never treat a partial or malformed entry as unsigned.
fn embedded(header: &[u8], size: u64) -> Result<bool> {
    Ok(certificate_offset(header, size)?.is_some())
}

/// The installer can safely omit its SFX overlay from the uninstaller only
/// when there is no certificate. Never truncate a signed executable.
pub fn certificate_offset(header: &[u8], size: u64) -> Result<Option<usize>> {
    let word = |offset| field(header, offset).map(u16::from_le_bytes);
    let dword = |offset| field(header, offset).map(u32::from_le_bytes);
    let pe = dword(60)? as usize;
    let optional = pe + 24;
    ensure!(
        header.starts_with(b"MZ")
            && pe >= 64
            && dword(pe)? == 0x4550
            && word(pe + 4)? == 0x8664
            && word(pe + 20)? >= 152
            && word(pe + 22)? & 0x2002 == 0x0002
            && word(optional)? == 0x20b
            && dword(optional + 108)? >= 5,
        "更新程序不是预期的 Windows x64 可执行文件。"
    );
    let position = u64::from(dword(optional + 144)?);
    let length = u64::from(dword(optional + 148)?);
    if position == 0 && length == 0 {
        return Ok(None);
    }
    ensure!(
        position >= (optional + 152) as u64
            && position.is_multiple_of(8)
            && length >= 8
            && position + length <= size,
        "更新程序的证书表无效。"
    );
    Ok(Some(position as usize))
}

fn verify_signature(path: &Path) -> Result<()> {
    let name = wide(path);
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_IGNORE,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // The strings and request structs remain live for this synchronous call.
    // IGNORE requests no persistent trust state. WinVerifyTrust returns LONG,
    // where only exactly zero indicates success.
    let status = unsafe {
        WinVerifyTrust(
            HWND(ptr::without_provenance_mut(usize::MAX)),
            &mut action,
            ptr::from_mut(&mut data).cast(),
        )
    };
    ensure!(
        status == 0,
        "Windows 未能验证更新程序的签名 (0x{status:08X})。"
    );
    Ok(())
}

fn version_info(path: &Path, product: Product, version: &str) -> Result<()> {
    let path = wide(path);
    let name = PCWSTR(path.as_ptr());
    let size = unsafe { GetFileVersionInfoSizeW(name, None) };
    ensure!(
        (1..=4_194_304).contains(&size),
        "更新程序没有有效的版本资源。"
    );
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    unsafe { GetFileVersionInfoW(name, None, size, data.as_mut_ptr().cast())? };
    let candidate = release::filename(version, crate::identity::Edition::Installed);
    let (internal, description, original) = match product {
        Product::Program => ("TentTimer", "TentTimer", APP_NAME),
        Product::Installer => ("TentTimer.Setup", "TentTimer Setup", candidate.as_str()),
    };
    for (key, expected) in [
        ("ProductName", "TentTimer"),
        ("CompanyName", "FordGantt"),
        ("FileDescription", description),
        ("OriginalFilename", original),
        ("InternalName", internal),
        ("ProductVersion", version),
        ("FileVersion", &format!("{version}.0")),
    ] {
        // Both package build scripts emit this precise resource table.
        let query = wide(format!(r"\StringFileInfo\040904B0\{key}"));
        let mut address = ptr::null_mut();
        let mut length = 0;
        unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(query.as_ptr()),
                &mut address,
                &mut length,
            )
            .ok()?;
        }
        let offset = (address as usize)
            .checked_sub(data.as_ptr() as usize)
            .context("版本资源越界。")?;
        let expected = wide(expected);
        ensure!(
            length as usize == expected.len()
                && offset.is_multiple_of(2)
                && offset.saturating_add(expected.len() * 2) <= size as usize,
            "更新程序的版本信息不匹配 ({key})。"
        );
        // Bounds, alignment and UTF-16 length, including the terminator, have
        // been checked against our allocation. Use our allocation's provenance.
        let value = unsafe {
            std::slice::from_raw_parts(data.as_ptr().cast::<u16>().add(offset / 2), expected.len())
        };
        ensure!(value == expected, "更新程序的版本信息不匹配 ({key})。");
    }
    Ok(())
}

pub fn inspect(
    image: &mut HeldFile,
    product: Product,
    version: &str,
    require_signature: bool,
) -> Result<bool> {
    Version::parse(version)?;
    let (header, size) = image.prefix(64 * 1024)?;
    let signed = embedded(&header, size).map_err(|e| Failure::annotate(e, Kind::Signature))?;
    ensure!(signed || !require_signature, Failure::new(Kind::Signature));
    if signed {
        verify_signature(&image.path).map_err(|e| Failure::annotate(e, Kind::Signature))?;
    }
    version_info(&image.path, product, version).map_err(|e| Failure::annotate(e, Kind::Invalid))?;
    Ok(signed)
}

pub fn program(folder: &Directory, version: &str, require_signature: bool) -> Result<bool> {
    let mut image = folder
        .file(APP_NAME, false)?
        .context("缺少待核验的主程序。")?;
    inspect(&mut image, Product::Program, version, require_signature)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        files::digest,
        identity::{PORTABLE_MARKER, VERSION},
        portable::Payload,
    };
    use std::{env, fs, path::PathBuf};

    #[test]
    fn malformed_certificate_entries_never_fall_back_to_unsigned() -> Result<()> {
        let mut data = vec![0; 512];
        data[..2].copy_from_slice(b"MZ");
        data[60] = 64;
        data[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        data[84] = 240;
        data[86] = 2;
        data[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        data[196] = 16;
        assert!(!embedded(&data, 1024)?);
        for (position, length, valid) in [
            (0u32, 24u32, false),
            (512, 0, false),
            (511, 24, false),
            (512, 7, false),
            (512, 520, false),
            (512, 24, true),
        ] {
            data[232..236].copy_from_slice(&position.to_le_bytes());
            data[236..240].copy_from_slice(&length.to_le_bytes());
            let checked = embedded(&data, 1024);
            if valid {
                assert!(checked?);
            } else {
                assert!(checked.is_err());
            }
        }
        for length in 0..240 {
            assert!(embedded(&data[..length], 1024).is_err());
        }
        Ok(())
    }

    fn test_image(name: &str) -> Result<(Directory, HeldFile)> {
        let path = PathBuf::from(env::var_os(name).context("Missing test image")?);
        let folder = Directory::open(path.parent().context("No parent")?)?;
        let file = folder
            .file(path.file_name().unwrap().to_str().unwrap(), false)?
            .context("No image")?;
        Ok((folder, file))
    }

    #[test]
    #[ignore = "requires TT_SETUP_TEST_ZIP and TT_SETUP_TEST_INSTALLER for this unsigned version"]
    fn real_product_metadata_downgrade_refusal_and_file_rollback() -> Result<()> {
        let (_source, mut installer) = test_image("TT_SETUP_TEST_INSTALLER")?;
        assert!(!inspect(
            &mut installer,
            Product::Installer,
            VERSION,
            false
        )?);
        assert!(inspect(&mut installer, Product::Installer, VERSION, true).is_err());
        assert!(inspect(&mut installer, Product::Program, VERSION, false).is_err());
        assert!(inspect(&mut installer, Product::Installer, "99.0.0", false).is_err());
        assert!(verify_signature(&installer.path).is_err());
        let (_source, mut zip) = test_image("TT_SETUP_TEST_ZIP")?;
        let payload = Payload::parse(&zip.read(release::MAX_RELEASE)?)?;
        let folder = crate::check::tests::area()?;
        let old = b"previous test image";
        folder.create_new(APP_NAME, old)?;
        folder.create_new(PORTABLE_MARKER, b"TentTimer portable v2")?;
        for (version, signed) in [("99.0.0", false), (VERSION, true)] {
            let result = payload.install(&folder, &digest(old), |_| {
                assert!(!program(&folder, VERSION, false)?);
                program(&folder, version, signed)?;
                Ok(())
            });
            let failure = result.unwrap_err();
            assert_eq!(
                crate::error_key(&failure),
                if signed {
                    "UpdateSignature"
                } else {
                    "UpdateIntegrity"
                }
            );
            assert_eq!(folder.read(APP_NAME, 64)?, old);
            assert_eq!(folder.read(PORTABLE_MARKER, 64)?, b"TentTimer portable v2");
            assert_eq!(fs::read_dir(&folder.path)?.count(), 2);
        }
        folder.file(APP_NAME, true)?.unwrap().delete()?;
        folder.file(PORTABLE_MARKER, true)?.unwrap().delete()?;
        Ok(())
    }

    #[test]
    #[ignore = "requires TT_SETUP_TEST_SIGNED pointing to a trusted, signed third-party x64 executable"]
    fn trusted_embedded_signature_alone_cannot_authorize_another_product() -> Result<()> {
        let (_folder, mut file) = test_image("TT_SETUP_TEST_SIGNED")?;
        let (header, size) = file.prefix(65536)?;
        assert!(embedded(&header, size)?);
        verify_signature(&file.path)?;
        assert!(inspect(&mut file, Product::Program, VERSION, true).is_err());
        Ok(())
    }
}
