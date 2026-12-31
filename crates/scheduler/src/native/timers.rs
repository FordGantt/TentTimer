use std::{
    io::{self, Read},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::{Child, Stdio},
    ptr::{null, null_mut},
    sync::Arc,
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, bail, ensure};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_SUPPORTED, GetLastError, HANDLE, SetLastError, WAIT_OBJECT_0},
    Security::{
        CheckTokenMembership, CreateWellKnownSid, SECURITY_MAX_SID_SIZE,
        WinBuiltinAdministratorsSid,
    },
    System::Threading::*,
};

use super::power::system_program;
use crate::{
    ResumeRequest, TimerEvidence, WakeSlot,
    evidence::classify_timer,
    platform::{Notify, Signal},
};

fn administrator() -> bool {
    // SAFETY: CheckTokenMembership checks effective membership. It never
    // prompts for elevation or asks Windows to change the user's token.
    let mut sid = [0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
    let mut bytes = size_of_val(&sid) as u32;
    let mut member = 0;
    unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            null_mut(),
            sid.as_mut_ptr().cast(),
            &mut bytes,
        ) != 0
            && CheckTokenMembership(null_mut(), sid.as_mut_ptr().cast(), &mut member) != 0
            && member != 0
    }
}

pub(super) fn inspect(id: Uuid) -> Result<TimerEvidence> {
    if !administrator() {
        return Ok(TimerEvidence::AccessRequired);
    }
    let child = system_program("powercfg.exe")?
        .arg("/waketimers")
        .stdout(Stdio::piped())
        .spawn()?;
    inspect_output(id, child, 1800)
}

fn inspect_output(id: Uuid, mut child: Child, timeout_ms: u32) -> Result<TimerEvidence> {
    // Drain stdout concurrently so a full pipe cannot stall powercfg.
    const MAX_OUTPUT: usize = 4 * 1024 * 1024;
    let pipe = child.stdout.take().context("powercfg stdout unavailable")?;
    let reader = thread::Builder::new()
        .name("TentTimer wake diagnostics".into())
        .spawn(move || -> io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            pipe.take((MAX_OUTPUT + 1) as u64).read_to_end(&mut bytes)?;
            Ok(bytes)
        });
    let out = match reader {
        Ok(reader) => reader,
        Err(error) => {
            if child.kill().is_ok() {
                let _ = child.wait();
            }
            return Err(error.into());
        }
    };
    // SAFETY: the process handle belongs to child until after the wait. No
    // timer polling or wake request is needed to bound this diagnostic.
    let finished =
        unsafe { WaitForSingleObject(child.as_raw_handle(), timeout_ms) } == WAIT_OBJECT_0;
    if !finished && child.kill().is_err() {
        return Ok(TimerEvidence::Unavailable);
    }
    let status = child.wait();
    let Ok(bytes) = out.join() else {
        bail!("powercfg output unavailable");
    };
    let bytes = bytes?;
    if !finished || bytes.len() > MAX_OUTPUT {
        return Ok(TimerEvidence::Unavailable);
    }
    let code = status?.code().unwrap_or(-1);
    // Windows emits either UTF-16 or a system code page. The task key is
    // ASCII. Output may contain other applications' paths and is never logged.
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|w| u16::from_le_bytes([w[0], w[1]]))
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(classify_timer(id, code, &text))
}

#[cfg(test)]
#[test]
fn timer_inspection_uses_a_bounded_child_and_never_calls_powercfg() -> Result<()> {
    use std::{io::Write, os::windows::process::CommandExt, process::Command};

    // Run only this test in a child to serve fixed output or model a stuck
    // diagnostic. Never inspect the machine's real timers, even as admin.
    const MODE: &str = "TT_TEST_TIMER_READER";
    let id = Uuid::nil();
    if let Ok(mode) = std::env::var(MODE) {
        if mode == "delayed" {
            thread::sleep(std::time::Duration::from_secs(3));
        } else {
            let line = format!("NT TASK\\{}", crate::task_name(id));
            let mut out = io::stdout().lock();
            out.write_all(&vec![b' '; 70_000])?;
            writeln!(out, "{line}")?;
        }
        return Ok(());
    }
    let inspect = |mode, ms| -> Result<_> {
        let child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "native::timers::timer_inspection_uses_a_bounded_child_and_never_calls_powercfg",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(MODE, mode)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        inspect_output(id, child, ms)
    };
    assert_eq!(inspect("ok", 8000)?, TimerEvidence::Listed);
    assert_eq!(inspect("delayed", 50)?, TimerEvidence::Unavailable);
    Ok(())
}

pub(crate) fn interpret(success: bool, error: u32) -> ResumeRequest {
    // Windows can return TRUE with ERROR_NOT_SUPPORTED. That schedules an
    // ordinary timer and is not evidence of an accepted resume request.
    if error == ERROR_NOT_SUPPORTED {
        ResumeRequest::Unsupported
    } else if success {
        ResumeRequest::Accepted
    } else {
        ResumeRequest::Failed
    }
}

fn handle(raw: HANDLE) -> Result<Arc<OwnedHandle>> {
    if raw.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: callers transfer ownership of a new, non-null kernel handle.
    Ok(Arc::new(unsafe { OwnedHandle::from_raw_handle(raw) }))
}

pub(super) struct Alarm {
    slot: WakeSlot,
    stop: Arc<OwnedHandle>,
    timer: Arc<OwnedHandle>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Alarm {
    fn drop(&mut self) {
        // SAFETY: worker references remain valid until its Arc clones drop.
        unsafe {
            SetEvent(self.stop.as_raw_handle());
            CancelWaitableTimer(self.timer.as_raw_handle());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Alarm {
    pub fn replace(
        current: &mut Option<Self>,
        slot: Option<WakeSlot>,
        notify: Notify,
    ) -> Result<ResumeRequest> {
        if current.as_ref().is_some_and(|old| {
            Some(old.slot) == slot
                && old
                    .worker
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished())
        }) {
            return Ok(ResumeRequest::Accepted);
        }
        current.take();
        let Some(slot) = slot else {
            return Ok(ResumeRequest::Off);
        };
        let ticks = slot
            .due
            .timestamp()
            .checked_add(11_644_473_600)
            .and_then(|s| s.checked_mul(10_000_000))
            .and_then(|t| t.checked_add(i64::from(slot.due.timestamp_subsec_nanos() / 100)))
            .context("invalid wake deadline")?;
        ensure!(ticks > 0, "invalid absolute timer");
        // SAFETY: use an unnamed absolute UTC timer. The only code reached
        // when it fires is a queued reconciliation, never a power operation.
        let (timer, stop, status) = unsafe {
            let timer = handle(CreateWaitableTimerW(null(), 0, null()))?;
            let stop = handle(CreateEventW(null(), 1, 0, null()))?;
            SetLastError(0);
            let success = SetWaitableTimer(timer.as_raw_handle(), &ticks, 0, None, null(), 1) != 0;
            let status = interpret(success, GetLastError());
            if status != ResumeRequest::Accepted {
                CancelWaitableTimer(timer.as_raw_handle());
            }
            (timer, stop, status)
        };
        if status != ResumeRequest::Accepted {
            return Ok(status);
        }
        let mut alarm = Self {
            slot,
            stop: stop.clone(),
            timer: timer.clone(),
            worker: None,
        };
        alarm.worker = Some(
            thread::Builder::new()
                .name("TentTimer wake alarm".to_owned())
                .spawn(move || {
                    let handles = [stop.as_raw_handle(), timer.as_raw_handle()];
                    // SAFETY: both handles are owned by this worker for the full wait.
                    if unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) }
                        == WAIT_OBJECT_0 + 1
                    {
                        notify(Signal::Alarm);
                    }
                })?,
        );
        *current = Some(alarm);
        Ok(status)
    }
}
