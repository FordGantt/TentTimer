use std::{
    io,
    ptr::{null, null_mut},
    time::Duration,
};

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::ConvertSidToStringSidW, *},
    System::{
        RemoteDesktop::*, StationsAndDesktops::*, SystemInformation::GetTickCount64, Threading::*,
    },
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::WSF_VISIBLE,
    },
};

use super::{Handle, check};
use crate::{DesktopState, Instant};

/// Query this process's logon session only. No desktop or identity changes.
fn session() -> Option<(i32, i32, i64)> {
    let mut data = null_mut();
    let mut size = 0;
    // SAFETY: WTS allocates the returned buffer, which is size-checked before
    // reading level 1. We copy only status fields and free it on all paths.
    unsafe {
        if WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut size,
        ) == 0
            || data.is_null()
        {
            return None;
        }
        let info = data.cast::<WTSINFOEXW>();
        let value = if size as usize >= size_of::<WTSINFOEXW>() && (*info).Level == 1 {
            let level = &(*info).Data.WTSInfoExLevel1;
            Some((level.SessionState, level.SessionFlags, level.LogonTime))
        } else {
            None
        };
        WTSFreeMemory(data.cast());
        value
    }
}

fn interactive() -> bool {
    let mut flags = USEROBJECTFLAGS::default();
    let mut needed = 0;
    // SAFETY: GetProcessWindowStation lends the process station. It must
    // not be closed by the caller. Query only its visibility flags.
    unsafe {
        let station = GetProcessWindowStation();
        !station.is_null()
            && GetUserObjectInformationW(
                station,
                UOI_FLAGS,
                (&raw mut flags).cast(),
                size_of_val(&flags) as u32,
                &mut needed,
            ) != 0
            && flags.dwFlags & WSF_VISIBLE as u32 != 0
    }
}

fn input_is_default() -> bool {
    let mut text = [0u16; 128];
    let mut needed = 0;
    // SAFETY: only open a read-only input desktop, query its name, then
    // release our handle regardless of the result. Never switch desktops.
    let ok = unsafe {
        let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desktop.is_null() {
            return false;
        }
        let result = GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            text.as_mut_ptr().cast(),
            size_of_val(&text) as u32,
            &mut needed,
        );
        CloseDesktop(desktop);
        result != 0
    };
    let end = text.iter().position(|&n| n == 0).unwrap_or(text.len());
    ok && String::from_utf16_lossy(&text[..end]).eq_ignore_ascii_case("Default")
}

fn classify(info: Option<(i32, i32, i64)>, default_input: impl FnOnce() -> bool) -> DesktopState {
    let Some((state, flags, _)) = info else {
        return DesktopState::Unavailable;
    };
    if state != WTSActive {
        return DesktopState::LoggedOut;
    }
    match flags as u32 {
        WTS_SESSIONSTATE_LOCK => DesktopState::Locked,
        // An unlocked session may still display a secure prompt.
        WTS_SESSIONSTATE_UNLOCK if default_input() => DesktopState::Ready,
        _ => DesktopState::Unavailable,
    }
}

pub fn desktop_state() -> DesktopState {
    classify(interactive().then(session).flatten(), input_is_default)
}

pub fn last_sign_in() -> Option<Instant> {
    let (_, _, logon) = session()?;
    logon_at(logon, Utc::now())
}

fn logon_at(logon: i64, now: DateTime<Utc>) -> Option<Instant> {
    let ticks = logon
        .checked_sub(116_444_736_000_000_000)
        .filter(|n| *n >= 0)?;
    let at = DateTime::from_timestamp(ticks / 10_000_000, (ticks % 10_000_000 * 100) as u32)?;
    (at <= now).then_some(at.fixed_offset())
}

pub(super) fn idle() -> Option<Duration> {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: LASTINPUTINFO has a valid size and is used only on success.
    unsafe {
        if GetLastInputInfo(&mut last) == 0 {
            return None;
        }
        let elapsed = (GetTickCount64() as u32).wrapping_sub(last.dwTime);
        Some(Duration::from_millis(u64::from(elapsed)))
    }
}

pub(super) fn identity() -> Result<(String, String)> {
    // SAFETY: GetTokenInformation fills an aligned, size-checked buffer. The
    // SID remains owned by that buffer for every API call which reads it.
    unsafe {
        let mut handle = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut handle,
        ))?;
        let token = Handle(handle);
        let mut size = 0;
        GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut size);
        ensure!(
            (size as usize) >= size_of::<TOKEN_USER>(),
            "invalid token size"
        );
        let mut bytes = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        check(GetTokenInformation(
            token.0,
            TokenUser,
            bytes.as_mut_ptr().cast(),
            size,
            &mut size,
        ))?;
        let sid = (*bytes.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut text = null_mut();
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let sid_string = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        let (mut nl, mut dl, mut kind) = (0, 0, 0);
        LookupAccountSidW(
            null(),
            sid,
            null_mut(),
            &mut nl,
            null_mut(),
            &mut dl,
            &mut kind,
        );
        if nl == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut name = vec![0u16; nl as usize];
        let mut domain = vec![0u16; dl as usize];
        check(LookupAccountSidW(
            null(),
            sid,
            name.as_mut_ptr(),
            &mut nl,
            domain.as_mut_ptr(),
            &mut dl,
            &mut kind,
        ))?;
        let name = String::from_utf16(&name[..nl as usize])?;
        let domain = String::from_utf16(&domain[..dl as usize])?;
        let account = if domain.is_empty() {
            name
        } else {
            format!("{domain}\\{name}")
        };
        Ok((account, sid_string))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_active_confirmed_lock_allows_the_locked_path() {
        let never_open = || panic!("the input desktop is only needed in an unlocked session");
        assert_eq!(classify(None, never_open), DesktopState::Unavailable);
        assert_eq!(
            classify(
                Some((WTSDisconnected, WTS_SESSIONSTATE_LOCK as i32, 1)),
                never_open
            ),
            DesktopState::LoggedOut
        );
        assert_eq!(
            classify(Some((WTSActive, -1, 1)), never_open),
            DesktopState::Unavailable
        );
        assert_eq!(
            classify(
                Some((WTSActive, WTS_SESSIONSTATE_LOCK as i32, 1)),
                never_open
            ),
            DesktopState::Locked
        );
        let open = Some((WTSActive, WTS_SESSIONSTATE_UNLOCK as i32, 1));
        assert_eq!(classify(open, || true), DesktopState::Ready);
        assert_eq!(classify(open, || false), DesktopState::Unavailable);
    }

    #[test]
    fn invalid_or_future_session_times_cannot_link_a_wake_to_this_login() {
        let now = DateTime::from_timestamp(1_000_000_000, 0).unwrap();
        let ticks = 116_444_736_000_000_000 + 10_000_000 * now.timestamp();
        for bad in [i64::MIN, 0, 116_444_735_999_999_999, ticks + 1, i64::MAX] {
            assert_eq!(logon_at(bad, now), None);
        }
        assert_eq!(logon_at(ticks, now), Some(now.fixed_offset()));
        assert_eq!(
            logon_at(ticks - 1, now),
            Some((now - chrono::TimeDelta::nanoseconds(100)).fixed_offset())
        );
    }
}
