//! Windows cannot remove a running mapped image. The temporary wizard is
//! created with FILE_FLAG_DELETE_ON_CLOSE *before* launch. A short-lived
//! system process holds a reference until Windows has unmapped it. It only
//! waits briefly; it receives no path, file operation or user input.
use crate::{
    files::{Directory, HeldFile, digest, same, wide},
    package::{MAX_BINARY, Package},
    shell::known,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    mem::size_of,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            Console::{GetStdHandle, STD_INPUT_HANDLE},
            Threading::*,
        },
        UI::Shell::FOLDERID_System,
    },
    core::{PCWSTR, PWSTR},
};

const PREFIX: &str = "TentTimer.Uninstall.";
pub const WIZARD: &str = "--uninstall-wizard";

fn name(id: Uuid, hash: &str) -> String {
    let label = format!("{PREFIX}{}", id.simple());
    let stamp = digest(format!("{label}:{hash}").as_bytes());
    format!("{label}.{}.exe", &stamp[..16])
}

fn valid_name(file: &str, hash: &str) -> bool {
    let Some((id, _)) = file.strip_prefix(PREFIX).and_then(|s| s.split_once('.')) else {
        return false;
    };
    Uuid::parse_str(id).is_ok_and(|id| name(id, hash) == file)
}

pub fn reserved(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|s| s.to_string_lossy().starts_with(PREFIX))
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in spawn; borrowed storage is still in scope.
        unsafe { DeleteProcThreadAttributeList(self.0) }
    }
}

fn duplicate(original: HANDLE, inherit: bool) -> Result<File> {
    ensure!(!original.is_invalid(), "临时卸载文件未传递。");
    let mut handle = HANDLE::default();
    // SAFETY: duplicate only in this process; File takes ownership of the
    // new handle. The existing handle remains owned by its original owner.
    unsafe {
        let current = GetCurrentProcess();
        DuplicateHandle(
            current,
            original,
            current,
            &mut handle,
            0,
            inherit,
            DUPLICATE_SAME_ACCESS,
        )?;
        Ok(File::from_raw_handle(handle.0))
    }
}

enum Child {
    Wizard,
    #[cfg(test)]
    Probe,
    Wait(Vec<u16>),
}
fn spawn(program: &Path, image: &File, kind: Child) -> Result<()> {
    let (args, flags, env) = match &kind {
        Child::Wizard => (
            "Uninstall.exe --uninstall-wizard",
            PROCESS_CREATION_FLAGS(0),
            None,
        ),
        #[cfg(test)]
        Child::Probe => (
            "tt-setup-test.exe --exact --ignored --test-threads=1 transient::tests::exercise_temporary_image_cleanup",
            CREATE_NO_WINDOW,
            None,
        ),
        Child::Wait(values) => (
            "timeout.exe /T 3 /NOBREAK",
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            Some(values.as_ptr().cast()),
        ),
    };
    let mut command = wide(args);
    let cwd = wide(program.parent().context("无法获取卸载工作目录。")?);
    let exe = wide(program);
    let inherited = duplicate(HANDLE(image.as_raw_handle()), true)?;
    let pass = HANDLE(inherited.as_raw_handle());
    let mut needed = 0usize;
    // SAFETY: the sizing call writes only the required length. Attribute
    // storage is word-aligned and outlives the guard. The handle list
    // contains exactly one inheritable handle. No ambient user handles pass.
    unsafe {
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut needed);
        ensure!(needed > 0 && needed < 65536, "无法配置卸载进程。");
        let mut storage = vec![0usize; needed.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut needed)?;
        let attrs = Attributes(list);
        UpdateProcThreadAttribute(
            attrs.0,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(std::ptr::from_ref(&pass).cast()),
            size_of::<HANDLE>(),
            None,
            None,
        )?;
        let wizard = !matches!(kind, Child::Wait(_));
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                // Only the wizard verifies its identity through STDIN. The
                // native waiter gets its own hidden console without redirection.
                dwFlags: if wizard {
                    STARTF_USESTDHANDLES
                } else {
                    Default::default()
                },
                hStdInput: if wizard { pass } else { HANDLE::default() },
                ..Default::default()
            },
            lpAttributeList: attrs.0,
        };
        let mut info = PROCESS_INFORMATION::default();
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            true,
            EXTENDED_STARTUPINFO_PRESENT | flags,
            env,
            PCWSTR(cwd.as_ptr()),
            &startup.StartupInfo,
            &mut info,
        )?;
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
    }
    Ok(())
}

fn wait_after_exit(image: &File) -> Result<()> {
    // Resolve the system directory through Windows, not PATH or environment
    // expansion. Pin the directory and executable during CreateProcess.
    let system = known(&FOLDERID_System)?;
    let win = system.parent().context("无法确定系统目录。")?;
    let folder = Directory::open(&system)?;
    let tool = folder.path.join("timeout.exe");
    let pin = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&tool)?;
    ensure!(
        pin.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "无法核实系统等待程序。"
    );
    let mut env = Vec::new();
    for pair in [
        format!("PATH={}", system.display()),
        format!("SystemRoot={}", win.display()),
        format!("windir={}", win.display()),
    ] {
        env.extend(wide(pair));
    }
    env.push(0);
    spawn(&tool, image, Child::Wait(env))
}

pub fn detach(temp: &Path, package: &Package) -> Result<()> {
    stage(temp, &package.setup, |path, image| {
        spawn(path, image, Child::Wizard)
    })
}
fn stage(temp: &Path, bytes: &[u8], start: impl FnOnce(&Path, &File) -> Result<()>) -> Result<()> {
    let mut dir = Directory::create(temp)?;
    let hash = digest(bytes);
    let file = name(Uuid::new_v4(), &hash);
    let written = dir.create_new(&file, bytes)?;
    // ReOpenFile may be denied by security software. Reclaim an unlaunched
    // image only when its generated name and original bytes still match.
    let result = written
        .temporary_image(bytes)
        .and_then(|held| start(&dir.path.join(&file), &held));
    if let Err(error) = result {
        reclaim(&dir, &file, &hash);
        return Err(error);
    }
    dir.retain();
    Ok(())
}

pub struct Cleanup(HeldFile);
impl Cleanup {
    pub fn receive(temp: &Path, path: &Path) -> Result<(Self, Vec<u8>)> {
        let _dir = Directory::open(temp)?;
        ensure!(
            path.parent().is_some_and(|p| same(p, temp)),
            "临时卸载目录不匹配。"
        );
        // SAFETY: GetStdHandle returns a borrowed handle. Work only on our
        // duplicate and require the handle's physical path to match this EXE.
        let file = duplicate(unsafe { GetStdHandle(STD_INPUT_HANDLE)? }, false)?;
        let mut held = HeldFile::checked_image(path, file)?;
        let bytes = held.read(MAX_BINARY)?;
        ensure!(
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|file| valid_name(file, &digest(&bytes))),
            "临时卸载程序校验失败。"
        );
        Ok((Self(held), bytes))
    }
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        // A policy can disable timeout.exe. In that case a subsequent
        // successful setup can still reclaim a verified file of this build.
        let _ = wait_after_exit(self.0.handle());
    }
}

fn reclaim(dir: &Directory, file: &str, hash: &str) {
    if valid_name(file, hash)
        && let Ok(Some(mut old)) = dir.file(file, true)
        && old.hash(MAX_BINARY).is_ok_and(|value| value == hash)
    {
        let _ = old.delete();
    }
}

pub fn clean_previous(temp: &Path, package: &Package) {
    let Ok(dir) = Directory::open(temp) else {
        return;
    };
    let Ok(entries) = fs::read_dir(temp) else {
        return;
    };
    let hash = digest(&package.setup);
    for entry in entries.flatten().filter(|e| reserved(&e.path())).take(32) {
        if let Some(file) = entry.file_name().to_str() {
            reclaim(&dir, file, &hash);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn staging_failure_closes_only_the_private_image() -> Result<()> {
        let scratch = crate::test_area().join(format!("temp-{}", Uuid::new_v4().simple()));
        let folder = Directory::create(&scratch)?;
        let file = Package::fixture("candidate");
        let result = stage(&scratch, &file.setup, |path, held| {
            ensure!(valid_name(
                path.file_name().unwrap().to_str().unwrap(),
                &digest(&file.setup)
            ));
            ensure!(held.metadata()?.len() == file.setup.len() as u64);
            assert!(fs::write(path, b"replacement").is_err());
            assert!(fs::remove_file(path).is_err());
            anyhow::bail!("simulated launch failure")
        });
        assert_eq!(result.unwrap_err().to_string(), "simulated launch failure");
        assert!(folder.empty()?);
        Ok(())
    }

    #[test]
    fn fallback_requires_a_matching_stamp_and_full_file_hash() -> Result<()> {
        let scratch = crate::test_area().join(format!("temp-{}", Uuid::new_v4().simple()));
        let folder = Directory::create(&scratch)?;
        let active = Package::fixture("candidate");
        let stamp = name(Uuid::new_v4(), &digest(&active.setup));
        let alien = name(Uuid::new_v4(), &digest(&active.setup));
        let unrelated = name(Uuid::new_v4(), "wrong hash");
        folder.create_new(&stamp, &active.setup)?;
        folder.create_new(&alien, b"personal file")?;
        folder.create_new(&unrelated, &active.setup)?;
        clean_previous(&scratch, &Package::fixture("wrong version"));
        assert!(folder.file(&stamp, false)?.is_some());
        clean_previous(&scratch, &active);
        assert!(folder.file(&stamp, false)?.is_none());
        assert_eq!(folder.read(&alien, 100)?, b"personal file");
        assert_eq!(folder.read(&unrelated, 100)?, active.setup);
        folder.file(&alien, true)?.unwrap().delete()?;
        folder.file(&unrelated, true)?.unwrap().delete()?;
        Ok(())
    }

    #[test]
    #[ignore = "runs a temporary copy of this unit test image and the Windows process waiter"]
    fn exercise_temporary_image_cleanup() -> Result<()> {
        let exe = std::env::current_exe()?;
        if reserved(&exe) {
            let directory = exe.parent().unwrap();
            ensure!(
                directory
                    .parent()
                    .is_some_and(|dir| same(dir, &crate::test_area()))
            );
            let (cleanup, bytes) = Cleanup::receive(directory, &exe)?;
            ensure!(bytes.starts_with(b"MZ"));
            Directory::open(directory)?.create_new("read-back", digest(&bytes).as_bytes())?;
            drop(cleanup);
            return Ok(());
        }
        let scratch = crate::test_area().join(format!("temp-{}", Uuid::new_v4().simple()));
        let folder = Directory::create(&scratch)?;
        let bytes = fs::read(&exe)?;
        stage(&scratch, &bytes, |path, file| {
            spawn(path, file, Child::Probe)
        })?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            let remaining = fs::read_dir(&scratch)?.count();
            if remaining == 1 && scratch.join("read-back").is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut report = folder
            .file("read-back", true)?
            .context("missing child marker")?;
        assert_eq!(report.read(80)?, digest(&bytes).as_bytes());
        report.delete()?;
        ensure!(folder.empty()?, "temporary image was not released");
        println!(
            "Isolated wizard image closed and removed after {:?}",
            start.elapsed()
        );
        Ok(())
    }
}
