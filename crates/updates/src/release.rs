//! Strict, public GitHub Releases metadata. No URL or checksum read from a local
//! cache is ever an authority to download or execute an update.
use crate::{
    files::digest,
    identity::Edition,
    timing::{Failure, Kind},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;

pub const REPOSITORY: &str = "FordGantt/TentTimer";
pub const API_LATEST: &str = "/repos/FordGantt/TentTimer/releases/latest";
pub const MAX_RELEASE: u64 = 192 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u32; 3]);
impl Version {
    pub fn parse(text: &str) -> Result<Self> {
        let fields: Vec<_> = text.split('.').collect();
        ensure!(fields.len() == 3, "版本号格式无效。");
        let mut numbers = [0; 3];
        for (index, part) in fields.into_iter().enumerate() {
            ensure!(
                !part.is_empty()
                    && part.len() <= 10
                    && (part == "0" || !part.starts_with('0'))
                    && part.bytes().all(|b| b.is_ascii_digit()),
                "版本号必须为正式版本。"
            );
            numbers[index] = part.parse()?;
        }
        Ok(Self(numbers))
    }
}

#[derive(Deserialize)]
struct Release {
    id: u64,
    url: String,
    html_url: String,
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Metadata>,
}
#[derive(Deserialize)]
struct Metadata {
    id: u64,
    url: String,
    name: String,
    browser_download_url: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub version: String,
    pub edition: Edition,
    pub size: u64,
    pub hash: String,
}
impl Asset {
    pub fn filename(&self) -> String {
        filename(&self.version, self.edition)
    }
    pub fn path(&self) -> String {
        format!(
            "/{REPOSITORY}/releases/download/v{}/{}",
            self.version,
            self.filename()
        )
    }
    pub fn verify(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            self.size == bytes.len() as u64 && digest(bytes) == self.hash,
            "更新文件校验失败。"
        );
        Ok(())
    }
}
pub fn filename(version: &str, edition: Edition) -> String {
    let suffix = match edition {
        Edition::Installed => "Setup-x64.exe",
        Edition::Portable => "Portable-x64.zip",
    };
    format!("TentTimer-v{version}-{suffix}")
}

pub fn parse(bytes: &[u8], running: &str, edition: Edition) -> Result<Option<Asset>> {
    ensure!(bytes.len() <= 1 << 20, "发布信息过大。");
    let release: Release = serde_json::from_slice(bytes).context("GitHub 发布信息无效。")?;
    let version = release
        .tag_name
        .strip_prefix('v')
        .context("缺少正式版本标签。")?;
    let latest = Version::parse(version)?;
    let api = format!("https://api.github.com/repos/{REPOSITORY}/releases");
    ensure!(
        release.id != 0
            && !release.draft
            && !release.prerelease
            && release.url == format!("{api}/{}", release.id)
            && release.html_url
                == format!("https://github.com/{REPOSITORY}/releases/tag/v{version}"),
        "发布来源、版本或产品不匹配。"
    );
    if latest <= Version::parse(running)? {
        return Ok(None);
    }
    let required = filename(version, edition);
    let mut matched = release
        .assets
        .into_iter()
        .filter(|asset| asset.name == required);
    let asset = matched
        .next()
        .context("正式版本未提供所需的 Windows x64 文件。")?;
    ensure!(
        matched.next().is_none()
            && asset.id != 0
            && asset.state == "uploaded"
            && (1..=MAX_RELEASE).contains(&asset.size)
            && asset.url == format!("{api}/assets/{}", asset.id),
        "发布文件信息不完整或重复。"
    );
    let hash = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .ok_or_else(|| Failure::new(Kind::Digest))?;
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "发布文件摘要无效。"
    );
    let approved = Asset {
        version: version.into(),
        edition,
        size: asset.size,
        hash: hash.to_ascii_lowercase(),
    };
    ensure!(
        asset.browser_download_url == format!("https://github.com{}", approved.path()),
        "下载地址不属于对应的发布版本。"
    );
    Ok(Some(approved))
}

/// Follow GitHub release asset redirects only. Keep the opaque, signed query
/// strictly in memory, never in the persisted schedule, logs or error messages.
pub fn cdn(location: &str) -> Result<(&str, &str)> {
    ensure!(
        location.len() <= 16384
            && location.bytes().all(|b| b.is_ascii_graphic())
            && !location.contains(['\\', '#']),
        "更新重定向无效。"
    );
    let address = location
        .strip_prefix("https://")
        .context("更新需要 HTTPS。")?;
    let index = address.find('/').context("更新重定向缺少路径。")?;
    let (host, path) = address.split_at(index);
    ensure!(
        matches!(
            host,
            "release-assets.githubusercontent.com"
                | "objects.githubusercontent.com"
                | "github-releases.githubusercontent.com"
        ) && path.starts_with("/github-production-release-asset/"),
        "更新重定向不属于 GitHub 发布资源。"
    );
    Ok((host, path))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    pub fn sample() -> serde_json::Value {
        json!({
            "id":100,"url":"https://api.github.com/repos/FordGantt/TentTimer/releases/100",
            "html_url":"https://github.com/FordGantt/TentTimer/releases/tag/v2.1.0",
            "tag_name":"v2.1.0","draft":false,"prerelease":false,
            "assets":[{"id":101,"url":"https://api.github.com/repos/FordGantt/TentTimer/releases/assets/101",
                "name":"TentTimer-v2.1.0-Setup-x64.exe","state":"uploaded","size":4,
                "digest":format!("sha256:{}",digest(b"demo")),
                "browser_download_url":"https://github.com/FordGantt/TentTimer/releases/download/v2.1.0/TentTimer-v2.1.0-Setup-x64.exe"}]
        })
    }
    #[test]
    fn binds_owner_tag_edition_asset_checksum_and_size() -> Result<()> {
        let get = |value: &serde_json::Value| {
            parse(value.to_string().as_bytes(), "2.0.0", Edition::Installed)
        };
        let good = get(&sample())?.unwrap();
        good.verify(b"demo")?;
        assert!(good.verify(b"demo!").is_err() && good.verify(b"fake").is_err());
        assert!(parse(sample().to_string().as_bytes(), "2.1.0", Edition::Installed)?.is_none());
        assert!(parse(sample().to_string().as_bytes(), "2.0.0", Edition::Portable).is_err());
        for (path, wrong) in [
            ("/draft", json!(true)),
            ("/prerelease", json!(true)),
            ("/tag_name", json!("v2.1.0-rc.1")),
            ("/id", json!(0)),
            ("/assets/0/digest", json!(null)),
            ("/assets/0/digest", json!("sha256:1234")),
            ("/assets/0/url", json!("https://example.org")),
            ("/assets/0/name", json!("Other.exe")),
            (
                "/assets/0/browser_download_url",
                json!("https://github.com/other"),
            ),
            ("/assets/0/size", json!(MAX_RELEASE + 1)),
            ("/assets/0/state", json!("pending")),
        ] {
            let mut payload = sample();
            *payload.pointer_mut(path).unwrap() = wrong;
            assert!(get(&payload).is_err(), "{path}");
        }
        let mut payload = sample();
        payload["assets"]
            .as_array_mut()
            .unwrap()
            .push(sample()["assets"][0].clone());
        assert!(get(&payload).is_err());
        Ok(())
    }
    #[test]
    fn cdn_pins_scheme_host_and_resource() {
        assert!(cdn("https://release-assets.githubusercontent.com/github-production-release-asset/1/abc?sig=123%3D").is_ok());
        for value in [
            "http://release-assets.githubusercontent.com/github-production-release-asset/1/a",
            "https://release-assets.githubusercontent.com.example.org/github-production-release-asset/1/a",
            "https://release-assets.githubusercontent.com@other.invalid/github-production-release-asset/1/a",
            "https://release-assets.githubusercontent.com/other",
            "https://objects.githubusercontent.com\\bad/file",
            "https://objects.githubusercontent.com:444/github-production-release-asset/1/a",
        ] {
            assert!(cdn(value).is_err(), "{value}");
        }
    }
}
