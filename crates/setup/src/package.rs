use crate::{
    files::{Directory, build_reference_hash, digest},
    registry::TITLE,
};
use anyhow::{Context, Result, ensure};
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use std::path::Path;
pub use tt_updates::identity::*;

struct Entry {
    packed: usize,
    size: usize,
    hash: &'static str,
}
include!(concat!(env!("OUT_DIR"), "/payload.rs"));

impl Entry {
    fn extract(&self, payload: &mut &[u8]) -> Result<Vec<u8>> {
        let (packed, rest) = payload
            .split_at_checked(self.packed)
            .context("安装文件不完整。")?;
        *payload = rest;
        let result = decompress_to_vec_zlib_with_limit(packed, self.size)
            .map_err(|_| anyhow::anyhow!("无法解压安装包，请重新下载。"))?;
        ensure!(
            result.len() == self.size && digest(&result) == self.hash,
            "安装包内容校验失败，请重新下载。"
        );
        Ok(result)
    }
}

/// The release builder writes [native wizard][64 ASCII SHA-256 bytes
/// for that wizard][compressed, padded payload]. Neither an offset nor a
/// decompression bound is taken from the overlay. Both are compiled in.
fn split(image: &[u8]) -> Result<(&[u8], &[u8])> {
    let certificate = tt_updates::certificate_offset(image, image.len() as u64)?;
    let end = certificate.unwrap_or(image.len());
    let start = end
        .checked_sub(PAYLOAD_SIZE + 64)
        .context("缺少安装内容。")?;
    let wizard = &image[..start];
    let payload = &image[start + 64..end];
    ensure!(
        start.is_multiple_of(8) && start >= 512 && digest(payload) == PAYLOAD_HASH,
        "安装包不完整或已被修改，请重新下载。"
    );
    // Signing modifies the PE header. Retain the entire authenticated file
    // in that case, including the overlay and certificate, without edits.
    if certificate.is_some() {
        return Ok((image, payload));
    }
    ensure!(
        digest(wizard).as_bytes() == &image[start..start + 64],
        "安装向导校验失败，请重新下载。"
    );
    Ok((wizard, payload))
}

fn read_source(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let parent = path.parent().context("缺少来源目录。")?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("来源文件名无效。")?;
    Directory::open(parent)?.read(name, limit)
}

pub fn verify(app: &Path, notice: &Path) -> Result<()> {
    // Exercise the same self-read and decompression path as a real installation.
    let packed = Package::load(&std::env::current_exe()?)?;
    ensure!(
        digest(&packed.app) == build_reference_hash(app, MAX_BINARY)?,
        "主程序内容不匹配。"
    );
    ensure!(
        packed.notice == read_source(notice, 16 << 20)?,
        "声明文件内容不匹配。"
    );
    ensure!(!packed.license.is_empty(), "缺少许可文件。");
    Ok(())
}

/// Run the linked uninstaller itself, without registry or GUI access. Confirm
/// it recognizes the exact bytes and manifest the installer would deploy.
pub fn verify_uninstaller(installer: &Path) -> Result<()> {
    let wizard = std::env::current_exe()?;
    let packed = Package::load(installer)?;
    ensure!(
        digest(&packed.setup) == build_reference_hash(&wizard, MAX_BINARY)?,
        "卸载程序内容不匹配。"
    );
    let root = installer.parent().context("缺少安装包位置。")?;
    let expected = packed.manifest(root);
    ensure!(
        Package::uninstaller(packed.setup)?.manifest(root) == expected,
        "安装与卸载清单不一致。"
    );
    Ok(())
}

pub struct Package {
    pub app: Vec<u8>,
    pub setup: Vec<u8>,
    pub license: Vec<u8>,
    pub notice: Vec<u8>,
}
impl Package {
    pub fn load(exe: &Path) -> Result<Self> {
        ensure!(
            PACKAGED,
            "开发构建没有安装内容。请使用完整的 TentTimer 安装包。"
        );
        let image = read_source(exe, MAX_BINARY)?;
        let (setup, mut payload) = split(&image)?;
        Ok(Self {
            app: APP.extract(&mut payload)?,
            setup: setup.to_vec(),
            license: LICENSE.extract(&mut payload)?,
            notice: NOTICE.extract(&mut payload)?,
        })
    }
    pub fn load_uninstaller(path: &Path) -> Result<Self> {
        Self::uninstaller(read_source(path, MAX_BINARY)?)
    }
    // An uninstaller only needs the installed image and compiled digests.
    // It never extracts, reconstructs or starts the application.
    pub fn uninstaller(setup: Vec<u8>) -> Result<Self> {
        ensure!(PACKAGED, "开发构建不支持卸载。");
        Ok(Self {
            setup,
            app: Vec::new(),
            license: Vec::new(),
            notice: Vec::new(),
        })
    }
    pub fn needed(&self) -> u64 {
        self.bytes().iter().map(|v| v.len() as u64).sum::<u64>() + (1 << 20)
    }
    pub fn bytes(&self) -> [&[u8]; 4] {
        [&self.app, &self.setup, &self.license, &self.notice]
    }
    pub fn manifest(&self, root: &Path) -> Manifest {
        let expected = |entry: Entry, bytes: &[u8]| {
            if self.app.is_empty() {
                entry.hash.to_owned()
            } else {
                digest(bytes)
            }
        };
        Manifest {
            product: TITLE.to_owned(),
            format: 2,
            version: VERSION.to_owned(),
            root: root.to_owned(),
            app: expected(APP, &self.app),
            setup: digest(&self.setup),
            license: expected(LICENSE, &self.license),
            notice: expected(NOTICE, &self.notice),
        }
    }
    #[cfg(test)]
    pub fn candidate() -> Result<Self> {
        // The production build script supplies the same compiled hashes to
        // the test runner. Never execute a candidate or infer a user's profile.
        let input = |name: &str| -> Result<std::path::PathBuf> {
            Ok(std::env::var_os(name)
                .with_context(|| format!("Missing test input {name}"))?
                .into())
        };
        let installer = input("TT_SETUP_TEST_INSTALLER")?;
        let zip = input("TT_SETUP_TEST_ZIP")?;
        let app = input("TT_SETUP_APP")?;
        tt_updates::verify_portable(&zip, &app)?;
        let package = Self::load(&installer)?;
        let removal = Self::uninstaller(package.setup.clone())?;
        ensure!(
            removal.manifest(&installer) == package.manifest(&installer),
            "The extracted uninstaller does not recognize its own payload"
        );
        ensure!(
            digest(&package.app) == build_reference_hash(&app, MAX_BINARY)?
                && package.license == include_bytes!("../../../LICENSE")
                && package.notice == include_bytes!("../../../NOTICE"),
            "Candidate input differs from the compiled test payload."
        );
        Ok(package)
    }
    #[cfg(test)]
    pub fn fixture(tag: &str) -> Self {
        Self {
            app: format!("Mock application {tag}").into_bytes(),
            setup: format!("Mock setup {tag}").into_bytes(),
            license: include_bytes!("../../../LICENSE").to_vec(),
            notice: b"Fixture notices".to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        let mut bytes = vec![0u8; 512];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        bytes[84] = 240;
        bytes[86] = 2;
        bytes[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        bytes[196] = 16;
        bytes.extend(digest(&bytes).as_bytes());
        bytes.extend(include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin")));
        bytes
    }

    #[test]
    fn split_refuses_damage_and_does_not_truncate_a_certificate() -> Result<()> {
        let mut bytes = image();
        let (wizard, payload) = split(&bytes)?;
        assert_eq!(wizard, &bytes[..512]);
        assert_eq!(payload.len(), PAYLOAD_SIZE);
        assert!(split(wizard).is_err());
        for boundary in [0, 60, 64, 100, 152, 512, 576, bytes.len() - 1] {
            assert!(split(&bytes[..boundary]).is_err());
        }
        for position in [0, 64, 350, 521, 576, bytes.len() - 1] {
            bytes[position] ^= 1;
            assert!(split(&bytes).is_err());
            bytes[position] ^= 1;
        }
        let position = bytes.len() as u32;
        bytes[232..236].copy_from_slice(&position.to_le_bytes());
        bytes[236..240].copy_from_slice(&24u32.to_le_bytes());
        assert!(split(&bytes).is_err());
        bytes.extend([0; 24]);
        // This checks framing only. Trust for downloaded packages is verified
        // by WinVerifyTrust before the installer process can be launched.
        assert_eq!(split(&bytes)?.0, bytes);
        Ok(())
    }
}
