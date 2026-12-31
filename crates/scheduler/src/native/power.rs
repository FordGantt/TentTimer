use std::{
    ffi::OsString,
    io,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    ptr::{null, null_mut},
};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::Win32::{
    Foundation::{ERROR_MACHINE_LOCKED, GetLastError, LUID, LocalFree, SetLastError},
    Security::*,
    System::{
        Power::*,
        Shutdown::*,
        SystemInformation::GetSystemDirectoryW,
        SystemServices::{GUID_ALLOW_RTC_WAKE, GUID_SLEEP_SUBGROUP},
        Threading::*,
    },
    UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND},
};

use super::{Handle, check, desktop_state};
use crate::{DesktopState, Instant, PowerAction, PowerCapabilities, Schedule, ScheduleTrigger};

pub(super) fn system_program(name: &str) -> Result<Command> {
    let mut path = [0u16; 32768];
    // SAFETY: Windows receives the actual destination capacity in WCHARs.
    let size = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    ensure!(
        size != 0 && size < path.len(),
        "system directory unavailable"
    );
    let directory = OsString::from_wide(&path[..size]);
    let mut command = Command::new(Path::new(&directory).join(name));
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

pub(super) fn wake_helper(exe: &Path, plan: &Schedule, at: Instant) -> Result<()> {
    ensure!(
        plan.action == PowerAction::Wake && exe.is_absolute(),
        "invalid wake helper"
    );
    let args = ScheduleTrigger::arguments(plan, at, !plan.recurrence.is_once());
    // The helper owns its lifecycle. Both it and any concurrent scheduled
    // callback must pass the same stamp, time and consumption checks.
    let child = Command::new(exe)
        .args(args.split_ascii_whitespace())
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    drop(child);
    Ok(())
}

pub(crate) fn request_args(restart: bool) -> [&'static str; 3] {
    // A positive timeout implies /f. TentTimer already owns the countdown.
    [if restart { "/r" } else { "/s" }, "/t", "0"]
}

pub(super) fn request(restart: bool) -> Result<i32> {
    system_program("shutdown.exe")?
        .args(request_args(restart))
        .status()?
        .code()
        .context("missing power request exit code")
}

pub(crate) fn locked_flags(restart: bool) -> u32 {
    SHUTDOWN_FORCE_SELF
        | if restart {
            SHUTDOWN_RESTART
        } else {
            SHUTDOWN_POWEROFF
        }
}

pub(super) fn locked(restart: bool) -> Result<i32> {
    // SAFETY: enable only an already assigned right on this --run process.
    // Never elevate or force other sessions. Restore the prior token state
    // before releasing the handle, even if the lock vanished in the meantime.
    unsafe {
        let mut raw = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES,
            &mut raw,
        ))?;
        let token = Handle(raw);
        let mut id = LUID::default();
        check(LookupPrivilegeValueW(null(), SE_SHUTDOWN_NAME, &mut id))?;
        let requested = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: id,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let mut prior = TOKEN_PRIVILEGES::default();
        let mut length = 0;
        SetLastError(0);
        check(AdjustTokenPrivileges(
            token.0,
            0,
            &requested,
            size_of::<TOKEN_PRIVILEGES>() as u32,
            &mut prior,
            &mut length,
        ))?;
        let error = GetLastError();
        let code = if error != 0 {
            error // TRUE can still mean ERROR_NOT_ALL_ASSIGNED.
        } else if desktop_state() != DesktopState::Locked {
            ERROR_MACHINE_LOCKED
        } else {
            InitiateShutdownW(
                null(),
                null(),
                0,
                locked_flags(restart),
                SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_FLAG_PLANNED,
            )
        };
        if prior.PrivilegeCount != 0 {
            AdjustTokenPrivileges(token.0, 0, &prior, 0, null_mut(), null_mut());
        }
        Ok(code as i32)
    }
}

pub(super) fn suspend(hibernate: bool) -> Result<()> {
    // SAFETY: this single, non-forced request leaves wake events enabled.
    // A refused S0 sleep must never fall through to a second S4 request.
    unsafe {
        SetLastError(0);
        if !SetSuspendState(hibernate, false, false) {
            let code = match GetLastError() {
                0 => 50,
                code => code,
            };
            bail!(
                "Sleep · {} ({code})",
                io::Error::from_raw_os_error(code as i32)
            );
        }
    }
    Ok(())
}

pub(super) fn display() -> bool {
    // SAFETY: -1 is the documented "monitor on" value, with no pointer data.
    unsafe { PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, -1) != 0 }
}

pub(crate) fn setting(code: u32, value: u32) -> Option<u32> {
    (code == 0 && value <= 2).then_some(value)
}

pub(crate) fn rtc(known: bool, depth: i32, alarm: bool) -> Option<bool> {
    match (known, depth, alarm) {
        (true, 5 | 6, _) => Some(true),
        (true, 1..=4, false) => Some(false),
        _ => None,
    }
}

fn timer_settings() -> (Option<u32>, Option<u32>) {
    let mut scheme = null_mut();
    // SAFETY: PowerGetActiveScheme allocates one GUID, freed with LocalFree.
    // No policy is changed by either ValueIndex query.
    unsafe {
        if PowerGetActiveScheme(null_mut(), &mut scheme) != 0 || scheme.is_null() {
            return (None, None);
        }
        let (mut ac, mut dc) = (0, 0);
        let ac_result = PowerReadACValueIndex(
            null_mut(),
            scheme,
            &GUID_SLEEP_SUBGROUP,
            &GUID_ALLOW_RTC_WAKE,
            &mut ac,
        );
        let dc_result = PowerReadDCValueIndex(
            null_mut(),
            scheme,
            &GUID_SLEEP_SUBGROUP,
            &GUID_ALLOW_RTC_WAKE,
            &mut dc,
        );
        LocalFree(scheme.cast());
        (setting(ac_result, ac), setting(dc_result, dc))
    }
}

pub(super) fn probe() -> PowerCapabilities {
    let mut caps = SYSTEM_POWER_CAPABILITIES::default();
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: both output structures are the SDK definitions and initialized.
    let known = unsafe { GetPwrCapabilities(&mut caps) };
    let supply =
        unsafe { GetSystemPowerStatus(&mut status) } != 0 && matches!(status.ACLineStatus, 0 | 1);
    let on_ac = status.ACLineStatus == 1;
    let (ac, battery) = timer_settings();
    PowerCapabilities {
        modern_standby: caps.AoAc,
        s3_sleep: caps.SystemS3,
        hibernate: caps.SystemS4 && caps.HiberFilePresent,
        wake_timers_on_ac: ac == Some(1),
        wake_timers_on_battery: battery == Some(1),
        on_ac_power: on_ac,
        wake_timers_known: ac.is_some() && battery.is_some(),
        sleep_support_known: known,
        supply_known: supply,
        important_timers_only: supply && (if on_ac { ac } else { battery }) == Some(2),
        rtc_from_hibernate: rtc(known, caps.RtcWake, caps.WakeAlarmPresent),
    }
}
