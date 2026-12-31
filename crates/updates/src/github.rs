//! Synchronous WinHTTP is used exclusively on update worker threads.
//! No ambient authentication, cookies, automatic redirects or insecure flags.
use crate::{
    files::wide,
    identity::VERSION,
    release::{API_LATEST, Asset, cdn},
    timing::{Failure, Kind},
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{PCWSTR, w},
};

pub trait Remote {
    fn metadata(&self, cancel: &AtomicBool) -> Result<Vec<u8>>;
    fn download(
        &self,
        asset: &Asset,
        cancel: &AtomicBool,
        notify: &mut dyn FnMut(u64),
    ) -> Result<Vec<u8>>;
}

pub struct GitHub;
struct Http(*mut c_void);
impl Http {
    fn new(value: *mut c_void) -> Result<Self> {
        if value.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(value))
    }
    fn header(&self, field: u32, name: Option<&str>) -> Option<String> {
        let name = name.map(wide);
        let mut buffer = vec![0u16; 16385];
        let mut size = (buffer.len() * 2) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.0,
                field,
                name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                ptr::null_mut(),
            )
            .ok()?;
        }
        let chars = buffer.get(..(size as usize / 2))?;
        String::from_utf16(chars)
            .ok()
            .map(|v| v.trim_end_matches('\0').to_owned())
    }
    fn chunk(&self, buffer: &mut [u8]) -> Result<usize> {
        let mut written = 0;
        unsafe {
            WinHttpReadData(
                self.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut written,
            )?;
        }
        Ok(written as usize)
    }
    fn failure(&self, status: u16) -> Failure {
        let header = |name| self.header(WINHTTP_QUERY_CUSTOM, Some(name));
        let wait = self.header(WINHTTP_QUERY_RETRY_AFTER, None);
        let now = header("Date")
            .as_deref()
            .and_then(date)
            .unwrap_or_else(|| Utc::now().timestamp());
        let exhausted = header("X-RateLimit-Remaining").as_deref() == Some("0");
        let reset = header("X-RateLimit-Reset").and_then(|s| s.parse().ok());
        let mut body = [0; 4096];
        let mut n = 0;
        if status == 403 && wait.is_none() && !exhausted {
            while n < body.len() {
                match self.chunk(&mut body[n..]) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => n += read,
                }
            }
        }
        classify(
            status,
            wait.as_deref(),
            now,
            exhausted,
            reset,
            &String::from_utf8_lossy(&body[..n]),
        )
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn date(text: &str) -> Option<i64> {
    DateTime::parse_from_rfc2822(text)
        .ok()
        .map(|d| d.timestamp())
}
fn classify(
    status: u16,
    retry: Option<&str>,
    now: i64,
    exhausted: bool,
    reset: Option<i64>,
    body: &str,
) -> Failure {
    let text = body.to_ascii_lowercase();
    let mut delay = retry
        .and_then(|value| {
            value
                .parse::<i64>()
                .ok()
                .or_else(|| date(value).map(|stamp| stamp.saturating_sub(now)))
        })
        .unwrap_or(0)
        .max(0);
    if let Some(limit) = reset
        && exhausted
    {
        delay = delay.max(limit.saturating_sub(now));
    }
    let kind = match status {
        429 => Kind::Limited,
        403 if exhausted
            || retry.is_some()
            || text.contains("rate limit")
            || text.contains("too many requests") =>
        {
            Kind::Limited
        }
        403 => Kind::Denied,
        404 => Kind::Unavailable,
        503 if retry.is_some() => Kind::Busy,
        _ => Kind::Network,
    };
    Failure { kind, delay }
}

fn get(asset: Option<&Asset>, cancel: &AtomicBool, notify: &mut dyn FnMut(u64)) -> Result<Vec<u8>> {
    let user_agent = wide(format!("TentTimer/{VERSION}"));
    let session = unsafe {
        let value = Http::new(WinHttpOpen(
            PCWSTR(user_agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(value.0, 3500, 5000, 5000, 7000)?;
        value
    };
    let mut target = asset
        .map(|a| ("github.com".to_owned(), a.path()))
        .unwrap_or_else(|| ("api.github.com".to_owned(), API_LATEST.to_owned()));
    let limit = asset.map_or(1 << 20, |a| a.size);
    let deadline = Instant::now() + Duration::from_secs(if asset.is_some() { 1200 } else { 30 });
    let check = || -> Result<()> {
        ensure!(!cancel.load(Ordering::Acquire), "已取消更新。");
        ensure!(Instant::now() < deadline, "连接 GitHub 超时。");
        Ok(())
    };
    for _ in 0..4 {
        check()?;
        let host = wide(&target.0);
        let path = wide(&target.1);
        let connection =
            unsafe { Http::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0))? };
        let request = unsafe {
            let req = Http::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
            ))?;
            let disabled = WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_AUTHENTICATION
                | WINHTTP_DISABLE_COOKIES;
            WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disabled.to_ne_bytes()),
            )?;
            WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
            )?;
            let headers = if asset.is_none() {
                "Accept: application/vnd.github+json\r\n"
            } else {
                "Accept: application/octet-stream\r\n"
            };
            let headers: Vec<u16> = headers.encode_utf16().collect();
            WinHttpSendRequest(req.0, Some(&headers), None, 0, 0, 0)?;
            check()?;
            WinHttpReceiveResponse(req.0, ptr::null_mut())?;
            req
        };
        check()?;
        let status = request
            .header(WINHTTP_QUERY_STATUS_CODE, None)
            .context("没有收到 HTTP 状态。")?
            .parse::<u16>()?;
        if asset.is_some() && matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = request
                .header(WINHTTP_QUERY_LOCATION, None)
                .context("缺少 GitHub 发布资源地址。")?;
            let (host, path) = cdn(&location).map_err(|e| Failure::annotate(e, Kind::Invalid))?;
            target = (host.to_owned(), path.to_owned());
            continue;
        }
        if status != 200 {
            return Err(request.failure(status).into());
        }
        if let Some(length) = request.header(WINHTTP_QUERY_CONTENT_LENGTH, None) {
            let bytes = length.parse::<u64>()?;
            ensure!(
                bytes <= limit && asset.is_none_or(|asset| asset.size == bytes),
                Failure::new(Kind::Invalid)
            );
        }
        let mut result = Vec::with_capacity(limit.min(4 << 20) as usize);
        let mut buffer = vec![0u8; 65536];
        let mut percent = None;
        loop {
            check()?;
            let count = request.chunk(&mut buffer)?;
            if count == 0 {
                break;
            }
            ensure!(
                result.len() + count <= limit as usize,
                Failure::new(Kind::Invalid)
            );
            result.extend_from_slice(&buffer[..count]);
            let progress = result.len() as u64 * 100 / limit;
            if percent != Some(progress) {
                percent = Some(progress);
                notify(result.len() as u64);
            }
        }
        check()?;
        ensure!(!result.is_empty(), Failure::new(Kind::Invalid));
        return Ok(result);
    }
    bail!("GitHub 发布资源重定向次数过多。")
}

impl Remote for GitHub {
    fn metadata(&self, cancel: &AtomicBool) -> Result<Vec<u8>> {
        get(None, cancel, &mut |_| {})
    }
    fn download(
        &self,
        asset: &Asset,
        cancel: &AtomicBool,
        notify: &mut dyn FnMut(u64),
    ) -> Result<Vec<u8>> {
        get(Some(asset), cancel, notify)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "read-only smoke test against the public GitHub Releases API"]
    fn public_metadata() -> Result<()> {
        let bytes = GitHub.metadata(&AtomicBool::new(false))?;
        let data: serde_json::Value = serde_json::from_slice(&bytes)?;
        let tag = data["tag_name"].as_str().context("Missing release tag")?;
        let latest =
            crate::release::Version::parse(tag.strip_prefix('v').context("Invalid release tag")?)?;
        for edition in [
            crate::identity::Edition::Installed,
            crate::identity::Edition::Portable,
        ] {
            let update = crate::release::parse(&bytes, VERSION, edition)?;
            assert_eq!(
                latest > crate::release::Version::parse(VERSION)?,
                update.is_some()
            );
            println!(
                "Latest {tag}; {edition:?} client {VERSION}; {} metadata bytes; newer = {}",
                bytes.len(),
                update.is_some()
            );
        }
        Ok(())
    }
    /// Exercise the shipping updater against both live attachments. Nothing
    /// gets installed, executed, or stored in the user's profile.
    #[test]
    #[ignore = "downloads the current GitHub release after publishing"]
    fn public_release_files() -> Result<()> {
        let cancelled = AtomicBool::new(false);
        let metadata = GitHub.metadata(&cancelled)?;
        for edition in [
            crate::identity::Edition::Installed,
            crate::identity::Edition::Portable,
        ] {
            // Select the upgrade path even when testing the current version.
            let asset = crate::release::parse(&metadata, "0.0.0", edition)?
                .context("No stable upgrade found")?;
            assert_eq!(asset.version, VERSION);
            let mut downloaded = 0;
            let bytes = GitHub.download(&asset, &cancelled, &mut |n| downloaded = n)?;
            assert_eq!(downloaded, asset.size);
            asset.verify(&bytes)?;
            println!("{}  {}  {} B", asset.hash, asset.filename(), downloaded);
        }
        Ok(())
    }

    #[test]
    fn github_backoff_distinguishes_policy_denial_and_rate_limits() {
        assert_eq!(
            classify(403, None, 0, false, None, "Forbidden").kind,
            Kind::Denied
        );
        assert_eq!(
            classify(403, None, 0, false, None, "secondary rate limit").kind,
            Kind::Limited
        );
        assert_eq!(
            classify(429, Some("75"), 100, true, Some(300), "").delay,
            200
        );
        assert_eq!(
            classify(503, Some("120"), 0, false, None, "").kind,
            Kind::Busy
        );
        let when = date("Thu, 31 Dec 2026 04:00:00 GMT").unwrap();
        assert_eq!(
            classify(
                503,
                Some("Thu, 31 Dec 2026 04:01:00 GMT"),
                when,
                false,
                None,
                ""
            )
            .delay,
            60
        );
    }
}
