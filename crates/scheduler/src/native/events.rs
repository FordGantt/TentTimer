use std::{
    io,
    ptr::{null, null_mut},
};

use anyhow::{Result, ensure};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, GetLastError},
        System::EventLog::*,
    },
    core::w,
};

use super::check;
use crate::evidence::{Observation, PowerEvent, latest};

struct Event(EVT_HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: each successful Evt* handle is owned by this wrapper once.
        unsafe {
            EvtClose(self.0);
        }
    }
}

fn utf16(value: &[u16]) -> Result<String> {
    let end = value.iter().position(|&x| x == 0).unwrap_or(value.len());
    Ok(String::from_utf16(&value[..end])?)
}

impl Event {
    fn new(raw: EVT_HANDLE) -> Result<Self> {
        if raw == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self(raw))
    }

    fn xml(&self) -> Result<String> {
        let (mut size, mut count) = (0, 0);
        // SAFETY: EvtRender takes a byte count. The second buffer is bounded
        // and aligned for UTF-16, and read only after a successful render.
        unsafe {
            EvtRender(
                0,
                self.0,
                EvtRenderEventXml,
                0,
                null_mut(),
                &mut size,
                &mut count,
            );
            ensure!(
                GetLastError() == ERROR_INSUFFICIENT_BUFFER && (2..=2_097_152).contains(&size),
                "resume event XML unavailable"
            );
            let mut text = vec![0u16; (size as usize).div_ceil(2)];
            check(EvtRender(
                0,
                self.0,
                EvtRenderEventXml,
                size,
                text.as_mut_ptr().cast(),
                &mut size,
                &mut count,
            ))?;
            utf16(&text)
        }
    }

    fn description(&self) -> Result<String> {
        // SAFETY: EvtFormatMessage counts WCHARs, not bytes. Localized
        // message text is consumed in memory and never used as a log entry.
        unsafe {
            let publisher = Event::new(EvtOpenPublisherMetadata(
                0,
                w!("Microsoft-Windows-Power-Troubleshooter"),
                null(),
                0,
                0,
            ))?;
            let mut chars = 0;
            EvtFormatMessage(
                publisher.0,
                self.0,
                0,
                0,
                null(),
                EvtFormatMessageEvent,
                0,
                null_mut(),
                &mut chars,
            );
            ensure!(
                GetLastError() == ERROR_INSUFFICIENT_BUFFER && (1..=262_144).contains(&chars),
                "resume description unavailable"
            );
            let mut text = vec![0u16; chars as usize];
            check(EvtFormatMessage(
                publisher.0,
                self.0,
                0,
                0,
                null(),
                EvtFormatMessageEvent,
                chars,
                text.as_mut_ptr(),
                &mut chars,
            ))?;
            utf16(&text)
        }
    }
}

pub(super) fn read(source: bool) -> Result<Option<Observation>> {
    const FILTER: *const u16 = w!(
        "*[System[(Provider[@Name='Microsoft-Windows-Power-Troubleshooter'] and EventID=1) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=107 or EventID=507))]]"
    );
    // SAFETY: the query is constant, local, read-only and restricted to just
    // these three power records. EvtNext writes at most one handle per call.
    let query = Event::new(unsafe {
        EvtQuery(
            0,
            w!("System"),
            FILTER,
            EvtQueryChannelPath | EvtQueryReverseDirection,
        )
    })?;
    latest(|| {
        let (mut raw, mut returned) = (0, 0);
        if unsafe { EvtNext(query.0, 1, &mut raw, 1500, 0, &mut returned) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                return Ok(None);
            }
            return Err(error.into());
        }
        let event = Event::new(raw)?;
        let mut item = PowerEvent::read(event.xml()?)?;
        if source && item.id == 1 {
            item.description = event.description().ok();
        }
        Ok(Some(item))
    })
}
