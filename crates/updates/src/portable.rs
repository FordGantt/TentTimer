//! Read only TentTimer's five-file ZIP format. There is no generic extraction
//! routine: paths are constants, local and central headers must agree, and
//! authenticated bytes are bounded before DEFLATE decompression.
use crate::{
    files::{Changes, Directory, preserve_document},
    identity::{
        APP_NAME, LIC_NAME, MARKER, MAX_BINARY, NOTICE_NAME, PORTABLE_MARKER, SETUP_NAME,
        portable_marker,
    },
};
use anyhow::{Context, Result, bail, ensure};
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use std::path::Path;

const FILES: [&str; 5] = [
    APP_NAME,
    PORTABLE_MARKER,
    "README.txt",
    LIC_NAME,
    NOTICE_NAME,
];
const LIMITS: [usize; 5] = [128 << 20, 64, 1 << 20, 1 << 20, 16 << 20];
const DIRECTORY: u32 = 0x02014b50;
const ENTRY: u32 = 0x04034b50;
const END: u32 = 0x06054b50;

fn array<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N]> {
    Ok(data
        .get(offset..offset + N)
        .context("更新 ZIP 数据已截断。")?
        .try_into()?)
}
fn short(data: &[u8], off: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(array(data, off)?) as usize)
}
fn word(data: &[u8], off: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(array(data, off)?))
}

fn crc32(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut index = 0;
        while index < 256 {
            let mut crc = index as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 == 0 {
                    crc >> 1
                } else {
                    (crc >> 1) ^ 0xedb88320
                };
                bit += 1;
            }
            table[index] = crc;
            index += 1;
        }
        table
    };
    !data.iter().fold(!0u32, |state, b| {
        TABLE[((state as u8) ^ b) as usize] ^ (state >> 8)
    })
}

fn executable(bytes: &[u8]) -> Result<()> {
    let offset = word(bytes, 60)? as usize;
    ensure!(
        bytes.starts_with(b"MZ")
            && bytes.get(offset..offset + 6) == Some(b"PE\0\0\x64\x86")
            && short(bytes, offset + 24)? == 0x20b,
        "更新文件不包含 Windows x64 程序。"
    );
    Ok(())
}

pub struct Payload([Vec<u8>; 5]);
impl Payload {
    pub fn parse(zip: &[u8]) -> Result<Self> {
        let end = zip.len().checked_sub(22).context("便携包缺少目录。")?;
        ensure!(
            word(zip, end)? == END
                && word(zip, end + 4)? == 0
                && short(zip, end + 8)? == 5
                && short(zip, end + 10)? == 5
                && short(zip, end + 20)? == 0,
            "只接受包含 5 个根目录文件的单卷便携包。"
        );
        let start = word(zip, end + 16)? as usize;
        ensure!(
            start + word(zip, end + 12)? as usize == end,
            "便携包目录长度不符。"
        );
        let mut cursor = start;
        let mut local_end = 0;
        let mut values: [Vec<u8>; 5] = Default::default();
        for _ in 0..FILES.len() {
            ensure!(word(zip, cursor)? == DIRECTORY, "目录条目无效。");
            let flags = short(zip, cursor + 8)?;
            let method = short(zip, cursor + 10)?;
            let crc = word(zip, cursor + 16)?;
            let packed = word(zip, cursor + 20)? as usize;
            let length = word(zip, cursor + 24)? as usize;
            let name_len = short(zip, cursor + 28)?;
            let extra = short(zip, cursor + 30)?;
            let comment = short(zip, cursor + 32)?;
            let attrs = word(zip, cursor + 38)?;
            let offset = word(zip, cursor + 42)? as usize;
            ensure!(
                flags & !0x806 == 0
                    && matches!(method, 0 | 8)
                    && short(zip, cursor + 34)? == 0
                    && matches!((attrs >> 28) & 15, 0 | 8)
                    && attrs & 0x410 == 0
                    && offset == local_end,
                "不接受加密、链接、目录或非标准便携包条目。"
            );
            let name = zip
                .get(cursor + 46..cursor + 46 + name_len)
                .context("便携包文件名无效。")?;
            let index = FILES
                .iter()
                .position(|item| item.as_bytes() == name)
                .context("便携包含有意外文件。")?;
            ensure!(
                values[index].is_empty() && length > 0 && length <= LIMITS[index],
                "便携包条目重复、为空或大小异常。"
            );
            ensure!(
                word(zip, offset)? == ENTRY
                    && short(zip, offset + 6)? == flags
                    && short(zip, offset + 8)? == method
                    && word(zip, offset + 14)? == crc
                    && word(zip, offset + 18)? as usize == packed
                    && word(zip, offset + 22)? as usize == length
                    && short(zip, offset + 26)? == name_len
                    && zip.get(offset + 30..offset + 30 + name_len) == Some(name),
                "便携包文件头不匹配。"
            );
            let data = offset + 30 + name_len + short(zip, offset + 28)?;
            local_end = data + packed;
            ensure!(local_end <= start, "便携包数据越界。");
            let raw = &zip[data..local_end];
            let bytes = match method {
                0 => raw.to_vec(),
                8 => decompress_to_vec_with_limit(raw, length)
                    .map_err(|_| anyhow::anyhow!("便携包解压失败。"))?,
                _ => bail!("便携包使用了不支持的压缩方式。"),
            };
            ensure!(
                bytes.len() == length && crc32(&bytes) == crc,
                "便携包内容校验失败。"
            );
            match index {
                0 => executable(&bytes)?,
                1 => ensure!(portable_marker(&bytes), "便携版标记不匹配。"),
                _ => {
                    std::str::from_utf8(&bytes).context("便携包文档不是 UTF-8。")?;
                }
            }
            values[index] = bytes;
            cursor += 46 + name_len + extra + comment;
        }
        ensure!(
            local_end == start && cursor == end && values.iter().all(|v| !v.is_empty()),
            "便携包目录不完整。"
        );
        Ok(Self(values))
    }
    #[cfg(test)]
    pub(crate) fn initial_files(&self) -> impl Iterator<Item = (&'static str, &[u8])> {
        FILES.into_iter().zip(self.0.iter().map(Vec::as_slice))
    }
    pub fn image(&self) -> &[u8] {
        &self.0[0]
    }
    /// Check free space, write-sharing and backup conflicts while the original
    /// program is still available to explain a failure. No file is replaced.
    pub(crate) fn preflight(&self, dir: &Directory) -> Result<()> {
        ensure!(
            dir.file(MARKER, false)?.is_none() && dir.file(SETUP_NAME, false)?.is_none(),
            "便携版目录混入了安装版。"
        );
        let required = self.0.iter().map(|b| b.len() as u64).sum::<u64>();
        let mut needed = required + (1 << 20);
        for (index, name) in FILES.into_iter().enumerate().skip(2) {
            if let Some(mut file) = dir.file(name, true)? {
                needed += self
                    .preserve(dir, index, &mut file, None)?
                    .unwrap_or_default();
            }
        }
        ensure!(dir.free_bytes()? > needed, "便携版所在磁盘空间不足。");
        Ok(())
    }

    fn preserve(
        &self,
        dir: &Directory,
        index: usize,
        file: &mut crate::files::HeldFile,
        tx: Option<&mut Changes>,
    ) -> Result<Option<u64>> {
        let bytes = file.read(LIMITS[index] as u64)?;
        if bytes == self.0[index] {
            return Ok(None);
        }
        preserve_document(dir, FILES[index], crate::identity::VERSION, &bytes, tx).map(Some)
    }

    pub fn install(
        &self,
        dir: &Directory,
        old_hash: &str,
        finish: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<()> {
        self.preflight(dir)?;
        let mut changes = Changes::default();
        let result = (|| -> Result<()> {
            for (index, name) in FILES.into_iter().enumerate() {
                let mut old = dir.file(name, true)?;
                match index {
                    0 => ensure!(
                        old.as_mut().context("原程序已移动。")?.hash(MAX_BINARY)? == old_hash,
                        "原程序在更新期间发生了更改。"
                    ),
                    1 => ensure!(
                        portable_marker(&old.as_mut().context("缺少便携版标记。")?.read(64)?),
                        "便携版标记已更改。"
                    ),
                    _ => {
                        if let Some(existing) = &mut old
                            && self
                                .preserve(dir, index, existing, Some(&mut changes))?
                                .is_none()
                        {
                            continue;
                        }
                    }
                }
                if name == APP_NAME {
                    changes.replace_image(dir, name, old, &self.0[index])?;
                } else {
                    changes.replace(dir, name, old, Some(&self.0[index]))?;
                }
            }
            finish(&dir.path.join(APP_NAME))
        })();
        if let Err(failure) = result {
            changes.rollback()?;
            return Err(failure);
        }
        let mut warnings = Vec::new();
        changes.commit(&mut warnings);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::digest;
    use miniz_oxide::deflate::compress_to_vec;
    #[test]
    #[ignore = "requires TT_SETUP_TEST_ZIP pointing to a packaged x64 portable fixture"]
    fn win32_version_is_visible_to_scheduler_before_commit() -> Result<()> {
        let source = std::env::var_os("TT_SETUP_TEST_ZIP").context("Missing QA archive")?;
        let data = Payload::parse(&std::fs::read(source)?)?;
        let dir = crate::check::tests::area()?;
        let path = dir.path.join(APP_NAME);
        let mut tx = Changes::default();
        tx.replace_image(&dir, APP_NAME, None, data.image())?;
        assert!(std::fs::write(&path, b"replacement").is_err());
        assert!(std::fs::rename(&path, dir.path.join("move")).is_err());
        tx.replace(&dir, PORTABLE_MARKER, None, Some(&data.0[1]))?;
        let during = tt_scheduler::version_description(&path);
        let portable = tt_scheduler::is_portable_host(&path);
        let readable = tt_store::read_bytes(&path, MAX_BINARY)?.is_some();
        tx.commit(&mut vec![]);
        let released = tt_scheduler::is_portable_host(&path);
        dir.file(APP_NAME, true)?.unwrap().delete()?;
        dir.file(PORTABLE_MARKER, true)?.unwrap().delete()?;
        assert!(released, "invalid portable fixture");
        assert!(readable, "staged app is not readable");
        assert_eq!(
            during.as_deref(),
            Some("TentTimer"),
            "version resource locked"
        );
        assert!(portable, "scheduler cannot read staged portable identity");
        Ok(())
    }
    fn w16(bytes: &mut Vec<u8>, value: usize) {
        bytes.extend_from_slice(&(value as u16).to_le_bytes());
    }
    fn w32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn archive(duplicate: bool, stored: bool) -> Vec<u8> {
        let mut output = vec![];
        let mut entries = vec![];
        for (i, name) in FILES.iter().enumerate() {
            let name = if duplicate && i == 4 { FILES[2] } else { name };
            let plain = match i {
                0 => {
                    let mut exe = vec![0; 400];
                    exe[..2].copy_from_slice(b"MZ");
                    exe[60] = 128;
                    exe[128..134].copy_from_slice(b"PE\0\0\x64\x86");
                    exe[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
                    exe
                }
                1 => b"TentTimer portable v2\n".to_vec(),
                _ => b"updated documentation".to_vec(),
            };
            let packed = if stored {
                plain.clone()
            } else {
                compress_to_vec(&plain, 4)
            };
            let offset = output.len();
            let mut header = vec![];
            for x in [20, 0x800, if stored { 0 } else { 8 }, 0, 0] {
                w16(&mut header, x);
            }
            for x in [crc32(&plain), packed.len() as u32, plain.len() as u32] {
                w32(&mut header, x);
            }
            w16(&mut header, name.len());
            w16(&mut header, 0);
            w32(&mut output, ENTRY);
            output.extend_from_slice(&header);
            output.extend_from_slice(name.as_bytes());
            output.extend_from_slice(&packed);
            w32(&mut entries, DIRECTORY);
            w16(&mut entries, 20);
            entries.extend_from_slice(&header);
            entries.extend_from_slice(&[0; 10]);
            w32(&mut entries, offset as u32);
            entries.extend_from_slice(name.as_bytes());
        }
        let start = output.len();
        output.extend_from_slice(&entries);
        w32(&mut output, END);
        w32(&mut output, 0);
        w16(&mut output, 5);
        w16(&mut output, 5);
        w32(&mut output, entries.len() as u32);
        w32(&mut output, start as u32);
        w16(&mut output, 0);
        output
    }
    #[test]
    fn strict_five_file_zip_stored_deflate_truncation_and_tamper() -> Result<()> {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        for stored in [true, false] {
            let original = archive(false, stored);
            Payload::parse(&original)?;
            for n in 0..original.len() {
                assert!(Payload::parse(&original[..n]).is_err());
            }
            let mut changed = original.clone();
            changed[30] = b'/';
            assert!(Payload::parse(&changed).is_err());
            changed = original;
            changed[50] ^= 1;
            assert!(Payload::parse(&changed).is_err());
            assert!(Payload::parse(&archive(true, stored)).is_err());
        }
        Ok(())
    }
    #[test]
    fn atomic_portable_refresh_leaves_user_files_and_can_restore_on_failure() -> Result<()> {
        let dir = crate::check::tests::area()?;
        let payload = Payload::parse(&archive(false, false))?;
        dir.create_new(APP_NAME, b"old image")?;
        dir.create_new(PORTABLE_MARKER, b"TentTimer portable v2")?;
        dir.create_new("README.txt", b"my copy")?;
        dir.create_new("personal.txt", b"mine")?;
        let hash = digest(b"old image");
        assert!(
            payload
                .install(&dir, &hash, |_| bail!("simulated conflict"))
                .is_err()
        );
        assert_eq!(dir.read(APP_NAME, 64)?, b"old image");
        assert_eq!(dir.read("README.txt", 64)?, b"my copy");
        payload.install(&dir, &hash, |_| Ok(()))?;
        assert_eq!(dir.read(APP_NAME, 1024)?, payload.image());
        assert_eq!(dir.read("personal.txt", 64)?, b"mine");
        let backup = format!("README.txt.v{}.bak", crate::identity::VERSION);
        assert_eq!(dir.read(&backup, 64)?, b"my copy");
        for name in FILES.into_iter().chain(["personal.txt", &backup]) {
            dir.file(name, true)?.unwrap().delete()?;
        }
        Ok(())
    }
}
