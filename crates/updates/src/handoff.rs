//! Two-way update handoff. The worker learns *no* target path, download URL,
//! or digest from command-line arguments or a cache record. Windows identifies
//! the parent process and both inherited pipes. The parent keeps the package
//! read-locked, checks the worker-computed digest against its API response and
//! only then sends the short commit acknowledgement.
use crate::{
    identity::{APP_NAME, Edition},
    release::{Asset, Version},
};
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Security::*,
        Storage::FileSystem::*,
        System::{Console::*, Diagnostics::ToolHelp::*, Pipes::*, Threading::*},
    },
    core::PWSTR,
};

const MESSAGE: usize = 40;
const ACK: &[u8; 8] = b"APPLY-V2";
const TIMEOUT: Duration = Duration::from_secs(5);
pub const PORTABLE: &str = "--tt-portable-update";
pub const INSTALLED: &str = "--tt-installed-update";

struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn packet(version: &str, restart: bool) -> Result<[u8; MESSAGE]> {
    Version::parse(version)?;
    ensure!(version.len() <= 32, "版本号过长。");
    let mut bytes = [0; MESSAGE];
    bytes[..4].copy_from_slice(b"TTU2");
    bytes[4] = restart as u8;
    bytes[5] = version.len() as u8;
    bytes[6..6 + version.len()].copy_from_slice(version.as_bytes());
    Ok(bytes)
}
fn parse(bytes: &[u8; MESSAGE]) -> Result<(String, bool)> {
    let length = bytes[5] as usize;
    let version = std::str::from_utf8(bytes.get(6..6 + length).context("更新握手无效。")?)?;
    let restart = bytes[4] == 1;
    ensure!(packet(version, restart)? == *bytes, "更新握手格式无效。");
    Ok((version.into(), restart))
}

fn wait_data(handle: HANDLE, size: usize) -> Result<()> {
    let start = Instant::now();
    loop {
        let mut available = 0;
        unsafe {
            PeekNamedPipe(handle, None, 0, None, Some(&mut available), None)?;
        }
        if available as usize >= size {
            return Ok(());
        }
        ensure!(
            start.elapsed() < TIMEOUT,
            "更新进程未能及时确认，请稍后重试。"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn authorize(
    input: &mut impl Write,
    output: &mut (impl Read + AsRawHandle),
    asset: &Asset,
    restart: bool,
) -> Result<()> {
    input.write_all(&packet(&asset.version, restart)?)?;
    input.flush()?;
    let mut digest = [0; 64];
    wait_data(HANDLE(output.as_raw_handle()), digest.len())?;
    output.read_exact(&mut digest)?;
    ensure!(
        digest == asset.hash.as_bytes(),
        "更新文件在交接期间发生了更改。"
    );
    input.write_all(ACK)?;
    input.flush()?;
    Ok(())
}

pub fn start(program: &Path, asset: &Asset, restart: bool) -> Result<()> {
    let mut child = Command::new(program)
        .arg(match asset.edition {
            Edition::Installed => INSTALLED,
            Edition::Portable => PORTABLE,
        })
        .current_dir(program.parent().context("无法定位更新目录。")?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let mut input = child.stdin.take().context("无法获取更新输入管道。")?;
    let mut output = child.stdout.take().context("无法获取更新输出管道。")?;
    // A failed exchange closes stdin. The child cannot proceed with only
    // the first packet, even if its parent terminates during this call.
    authorize(&mut input, &mut output, asset, restart)
}

fn login_token(process: HANDLE) -> Result<Vec<usize>> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let token = Owned(token);
        let mut required = 0;
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut required);
        ensure!(
            (size_of::<TOKEN_USER>() as u32..=65536).contains(&required),
            "无法核实更新账户。"
        );
        let mut bytes = vec![0usize; (required as usize).div_ceil(size_of::<usize>())];
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(bytes.as_mut_ptr().cast()),
            required,
            &mut required,
        )?;
        Ok(bytes)
    }
}

fn parent_id() -> Result<u32> {
    unsafe {
        let snapshot = Owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(snapshot.0, &mut item)?;
        while item.th32ProcessID != GetCurrentProcessId() {
            Process32NextW(snapshot.0, &mut item)?;
        }
        ensure!(
            item.th32ParentProcessID != 0 && item.th32ParentProcessID != item.th32ProcessID,
            "无效的更新来源进程。"
        );
        Ok(item.th32ParentProcessID)
    }
}

fn parent(pid: u32) -> Result<(Owned, PathBuf)> {
    unsafe {
        let process = Owned(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )?);
        ensure!(
            WaitForSingleObject(process.0, 0) == WAIT_TIMEOUT,
            "发起更新的程序已退出。"
        );
        let expected = login_token(GetCurrentProcess())?;
        let actual = login_token(process.0)?;
        EqualSid(
            (*expected.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*actual.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        )?;
        let mut path = [0; 512];
        let mut size = path.len() as u32;
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )?;
        Ok((
            process,
            PathBuf::from(String::from_utf16(&path[..size as usize])?),
        ))
    }
}

fn pipe(id: STD_HANDLE, pid: u32) -> Result<HANDLE> {
    let handle = unsafe { GetStdHandle(id)? };
    ensure!(
        unsafe { GetFileType(handle) } == FILE_TYPE_PIPE,
        "更新流程缺少应用内部管道。"
    );
    let (mut server, mut client) = (0, 0);
    unsafe {
        GetNamedPipeServerProcessId(handle, &mut server)?;
        GetNamedPipeClientProcessId(handle, &mut client)?;
    }
    ensure!(
        (server == pid || client == pid)
            && [server, client]
                .iter()
                .all(|&owner| owner == pid || owner == std::process::id()),
        "更新管道来源与调用进程不符。"
    );
    Ok(handle)
}

fn receive(handle: HANDLE, bytes: &mut [u8]) -> Result<()> {
    wait_data(handle, bytes.len())?;
    let mut count = 0;
    unsafe {
        ReadFile(handle, Some(bytes), Some(&mut count), None)?;
    }
    ensure!(count as usize == bytes.len(), "更新进程交接数据不完整。");
    Ok(())
}

pub struct Parent {
    process: Owned,
    pub exe: PathBuf,
    input: HANDLE,
    output: HANDLE,
    pub version: String,
    pub restart: bool,
}
impl Parent {
    pub fn bind() -> Result<Self> {
        let caller = Self::connect(STD_OUTPUT_HANDLE)?;
        ensure!(
            caller
                .exe
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(APP_NAME)),
            "只有活动的 TentTimer 可请求安装更新。"
        );
        Ok(caller)
    }
    fn connect(channel: STD_HANDLE) -> Result<Self> {
        let pid = parent_id()?;
        let (process, exe) = parent(pid)?;
        let input = pipe(STD_INPUT_HANDLE, pid)?;
        let output = pipe(channel, pid)?;
        let mut data = [0; MESSAGE];
        receive(input, &mut data)?;
        let (version, restart) = parse(&data)?;
        Ok(Self {
            process,
            exe,
            input,
            output,
            version,
            restart,
        })
    }
    fn permission(&self, hash: &str) -> Result<()> {
        ensure!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "无效的更新摘要。"
        );
        let mut written = 0;
        unsafe {
            WriteFile(self.output, Some(hash.as_bytes()), Some(&mut written), None)?;
        }
        ensure!(written == 64, "无法向应用确认更新文件。");
        let mut reply = [0u8; 8];
        receive(self.input, &mut reply)?;
        ensure!(&reply == ACK, "主程序未确认更新。");
        Ok(())
    }
    pub fn confirm_and_wait(&self, hash: &str) -> Result<()> {
        self.permission(hash)?;
        ensure!(
            unsafe { WaitForSingleObject(self.process.0, 30000) } == WAIT_OBJECT_0,
            "原程序仍在运行，未替换任何文件。"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CHILD: &str = "TT_HANDOFF_TEST_CHILD";
    #[test]
    fn exact_packets() {
        let bytes = packet("2.10.1", true).unwrap();
        assert_eq!(parse(&bytes).unwrap(), ("2.10.1".into(), true));
        for index in [0, 1, 2, 3, 4, 5, 38, 39] {
            let mut malformed = bytes;
            malformed[index] = 254;
            assert!(parse(&malformed).is_err());
        }
        assert!(packet("2.0.0 --tray", true).is_err());
    }

    #[test]
    fn bound_pipe_exchange() -> Result<()> {
        if let Some(case) = std::env::var_os(CHILD) {
            let parent = Parent::connect(STD_ERROR_HANDLE)?;
            assert_eq!(parent.version, "2.2.0");
            assert!(parent.restart);
            assert!(crate::files::same(&parent.exe, &std::env::current_exe()?));
            if case == "accept" {
                parent.permission(&"a".repeat(64))?;
            } else {
                assert!(parent.permission(&"b".repeat(64)).is_err());
            }
            return Ok(());
        }
        exchange("accept")?;
        exchange("mismatch")
    }
    fn exchange(case: &str) -> Result<()> {
        let mut child = Command::new(std::env::current_exe()?)
            .env(CHILD, case)
            .args([
                "--exact",
                "handoff::tests::bound_pipe_exchange",
                "--nocapture",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
        let asset = Asset {
            version: "2.2.0".into(),
            edition: Edition::Portable,
            size: 10,
            hash: "a".repeat(64),
        };
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stderr.take().unwrap();
        let result = authorize(&mut input, &mut output, &asset, true);
        drop(input);
        let status = child.wait()?;
        if !status.success() {
            let mut error = String::new();
            let _ = output.read_to_string(&mut error);
            anyhow::bail!("test child {status}: {error}, parent {result:?}");
        }
        if case == "accept" {
            result
        } else {
            assert!(result.unwrap_err().to_string().contains("发生了更改"));
            Ok(())
        }
    }
}
