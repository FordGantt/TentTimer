//! Timing only. No release URL, checksum, launch argument, or target path is
//! deserialized from this file, even when it was written by this process.
use crate::{
    files::{Changes, Directory},
    identity::VERSION,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const TIMER: &str = "update-check.json";
pub const MAX_DELAY: i64 = 7 * 24 * 60 * 60;
const SIX_HOURS: i64 = 6 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Current,
    Limited,
    Busy,
    Network,
    Unavailable,
    Denied,
    Invalid,
    Digest,
    Signature,
    Storage,
}

#[derive(Debug)]
pub struct Failure {
    pub kind: Kind,
    pub delay: i64,
}
impl Failure {
    pub fn new(kind: Kind) -> Self {
        Self { kind, delay: 0 }
    }
    pub fn annotate(error: anyhow::Error, fallback: Kind) -> anyhow::Error {
        if error.is::<Self>() {
            error
        } else {
            error.context(Self::new(fallback))
        }
    }
}

/// Only stable locale keys cross the UI boundary. HTTP bodies, URLs, paths,
/// operating-system details and internal exception text are not messages.
pub fn error_key(error: &anyhow::Error) -> &'static str {
    let kind = error
        .downcast_ref::<Failure>()
        .map_or(Kind::Storage, |f| f.kind);
    match kind {
        Kind::Digest => "UpdateDigest",
        Kind::Invalid => "UpdateIntegrity",
        Kind::Signature => "UpdateSignature",
        Kind::Denied => "UpdateDenied",
        Kind::Unavailable => "UpdateUnavailable",
        Kind::Storage => "UpdateStorage",
        _ => "UpdateError",
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.kind {
            Kind::Limited => "GitHub 限制了检查频率，请稍后重试。",
            Kind::Busy => "GitHub 服务正忙，请稍后重试。",
            Kind::Denied => "GitHub 拒绝了请求，请检查网络访问权限。",
            Kind::Unavailable => "GitHub 暂时没有可用的正式版本。",
            Kind::Invalid => "更新信息或文件校验失败。",
            Kind::Digest => "GitHub 未提供 SHA-256 校验值，已停止更新。",
            Kind::Signature => "Windows 无法验证签名，已停止更新。",
            Kind::Storage => "更新文件不可用，请检查占用、权限和磁盘空间。",
            _ => "无法连接 GitHub，请检查网络后重试。",
        })
    }
}
impl std::error::Error for Failure {}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    version: String,
    checked_at: i64,
    pub kind: Kind,
    failures: u8,
    delay: i64,
}
impl Timing {
    pub fn load(cache: &Directory, now: i64) -> Option<Self> {
        let bytes = cache.read(TIMER, 4096).ok()?;
        let state: Self = serde_json::from_slice(&bytes).ok()?;
        (state.version == VERSION
            && state.checked_at <= now
            && now.saturating_sub(state.checked_at) <= MAX_DELAY
            && (0..=MAX_DELAY).contains(&state.delay)
            && state.failures <= 5)
            .then_some(state)
    }
    pub fn save(&self, cache: &Directory) -> Result<()> {
        let mut changes = Changes::default();
        changes.replace(
            cache,
            TIMER,
            cache.file(TIMER, true)?,
            Some(&serde_json::to_vec(self)?),
        )?;
        changes.commit(&mut vec![]);
        Ok(())
    }
    pub fn after(now: i64, kind: Kind, delay: i64, previous: Option<&Self>) -> Self {
        let failures = if kind == Kind::Current {
            0
        } else {
            previous
                .filter(|old| old.kind == kind)
                .map_or(1, |old| (old.failures + 1).min(5))
        };
        Self {
            version: VERSION.into(),
            checked_at: now,
            kind,
            failures,
            delay: delay.clamp(0, MAX_DELAY),
        }
    }
    pub fn until(&self, manual: bool) -> i64 {
        let limited = matches!(self.kind, Kind::Limited | Kind::Busy);
        let mut wait = if manual && !limited { 30 } else { SIX_HOURS };
        if (1..=4).contains(&self.failures) {
            if limited {
                wait = 60 << (self.failures - 1);
            } else if !manual && self.kind == Kind::Network {
                wait = 300 << (self.failures - 1);
            }
        }
        self.checked_at.saturating_add(wait.max(self.delay))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cooldowns_survive_manual_requests_and_cap_errors() {
        let current = Timing::after(1000, Kind::Current, 0, None);
        assert_eq!(current.until(true), 1030);
        assert_eq!(current.until(false), 22600);
        let mut limited = Timing::after(0, Kind::Limited, 0, None);
        let mut network = Timing::after(0, Kind::Network, 0, None);
        for delay in [60, 120, 240, 480, SIX_HOURS] {
            assert_eq!(limited.until(true), delay);
            assert_eq!(limited.until(false), delay);
            assert_eq!(network.until(false), (5 * delay).min(SIX_HOURS));
            assert_eq!(network.until(true), 30);
            limited = Timing::after(0, Kind::Limited, 0, Some(&limited));
            network = Timing::after(0, Kind::Network, 0, Some(&network));
        }
        assert_eq!(Timing::after(1, Kind::Busy, 600, None).until(true), 601);
        assert_eq!(
            Timing::after(0, Kind::Busy, i64::MAX, None).until(false),
            MAX_DELAY
        );
    }
}
