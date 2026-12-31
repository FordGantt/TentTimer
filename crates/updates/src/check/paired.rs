//! A private release pair exercises the normal update code without publishing
//! a tag, downloading arbitrary URLs, launching an app or touching its profile.
use super::*;
use crate::{
    error_key,
    files::digest,
    identity::APP_NAME,
    portable::Payload,
    release::{Version, tests::sample},
    trust::{self, Product},
};
use serde_json::json;
use std::{env, fs};

struct LocalRelease {
    metadata: serde_json::Value,
    bytes: Vec<u8>,
    denied: bool,
}

impl LocalRelease {
    fn new(version: &str, edition: Edition, bytes: Vec<u8>) -> Result<Self> {
        let hash = digest(&bytes);
        let mut metadata: serde_json::Value =
            serde_json::from_str(&sample().to_string().replace("2.1.0", version))?;
        let file = release::filename(version, edition);
        let asset = &mut metadata["assets"][0];
        asset["name"] = json!(file);
        asset["browser_download_url"] = json!(format!(
            "https://github.com/{}/releases/download/v{version}/{file}",
            release::REPOSITORY
        ));
        asset["digest"] = json!(format!("sha256:{hash}"));
        asset["size"] = json!(bytes.len());
        Ok(Self {
            metadata,
            bytes,
            denied: false,
        })
    }

    fn candidate(folder: &Path, version: &str, edition: Edition) -> Result<Self> {
        let file = release::filename(version, edition);
        let path = folder.join(&file);
        let bytes = fs::read(path)?;
        let list = fs::read_to_string(folder.join("SHA256SUMS.txt"))?;
        ensure!(
            list.lines()
                .any(|line| line == format!("{}  {file}", digest(&bytes))),
            "Fixture checksum mismatch"
        );
        Self::new(version, edition, bytes)
    }
}
impl Remote for LocalRelease {
    fn metadata(&self, _: &AtomicBool) -> Result<Vec<u8>> {
        ensure!(!self.denied, Failure::new(Kind::Denied));
        Ok(serde_json::to_vec(&self.metadata)?)
    }
    fn download(
        &self,
        asset: &Asset,
        _: &AtomicBool,
        report: &mut dyn FnMut(u64),
    ) -> Result<Vec<u8>> {
        ensure!(self.metadata["assets"][0]["name"] == asset.filename());
        let mut downloaded = Vec::new();
        for chunk in self.bytes.chunks(65536) {
            downloaded.extend_from_slice(chunk);
            report(downloaded.len() as u64);
        }
        Ok(downloaded)
    }
}

#[test]
fn actionable_failures_survive_manual_cooldown_without_publishing_a_package() -> Result<()> {
    for expected in ["UpdateDigest", "UpdateIntegrity", "UpdateDenied"] {
        let cache = tests::area()?;
        let mut source = LocalRelease::new("99.0.0", Edition::Installed, b"test payload".to_vec())?;
        match expected {
            "UpdateDigest" => source.metadata["assets"][0]["digest"] = json!(null),
            "UpdateIntegrity" => source.bytes[0] ^= 1,
            _ => source.denied = true,
        }
        let mut query = Check {
            edition: Edition::Installed,
            cache: &cache,
            remote: &source,
            cancel: &AtomicBool::new(false),
            report: &mut |_| {},
        };
        for now in [1000, 1001] {
            let error = query.run(true, true, || now).unwrap_err();
            assert_eq!(error_key(&error), expected);
        }
        assert!(!cache.path.join("updates").try_exists()?);
        cache.file(TIMER, true)?.unwrap().delete()?;
    }
    Ok(())
}

fn staged_release(
    folder: &Path,
    running: &str,
    version: &str,
    edition: Edition,
) -> Result<Vec<u8>> {
    let remote = LocalRelease::candidate(folder, version, edition)?;
    let cache = tests::area()?;
    let mut events = vec![];
    let mut query = Check {
        edition,
        cache: &cache,
        remote: &remote,
        cancel: &AtomicBool::new(false),
        report: &mut |s| events.push(s),
    };
    assert_eq!(query.request(version, true)?.0, Status::Current);
    assert_eq!(
        query.request(running, false)?.0,
        Status::Available(version.into())
    );
    let (status, asset) = query.request(running, true)?;
    assert_eq!(status, Status::Ready(version.into()));
    let asset = asset.unwrap();
    assert!(
        events
            .iter()
            .any(|s| matches!(s,Status::Downloading{bytes,total,..} if bytes==total))
    );
    let mut dir = Directory::open(&cache.path.join("updates"))?;
    assert!(cached(&cache, &asset)?);
    let mut file = dir
        .file(&asset.filename(), false)?
        .context("No verified release cached")?;
    let bytes = file.read(MAX_RELEASE)?;
    asset.verify(&bytes)?;
    if edition == Edition::Installed {
        trust::inspect(&mut file, Product::Installer, version, false)?;
    } else {
        Payload::parse(&bytes)?;
    }
    drop(file);
    dir.file(&asset.filename(), true)?.unwrap().delete()?;
    dir.remove_empty()?;
    ensure!(cache.empty()?);
    println!(
        "{edition:?} {running} to {version}: staged and verified {} bytes",
        bytes.len()
    );
    Ok(bytes)
}

#[test]
#[ignore = "requires exact local paired candidate folders and TT_UPDATE_NEXT_VERSION, never hits GitHub"]
fn staged_pair_updates_portable_with_user_files_and_rollback() -> Result<()> {
    let base = PathBuf::from(env::var_os("TT_UPDATE_BASE").context("Missing base folder")?);
    let next = PathBuf::from(env::var_os("TT_UPDATE_NEXT").context("Missing next folder")?);
    let version = env::var("TT_UPDATE_NEXT_VERSION")?;
    ensure!(Version::parse(&version)? > Version::parse(VERSION)?);
    // 2.0.0 is the first native client. A lower comparator checks its package
    // naming and digest code only. Actual PE upgrade uses the two Rust builds.
    staged_release(&base, "1.99.0", VERSION, Edition::Installed)?;
    let previous = Payload::parse(&staged_release(
        &base,
        "1.99.0",
        VERSION,
        Edition::Portable,
    )?)?;
    staged_release(&next, VERSION, &version, Edition::Installed)?;
    let upgrade = Payload::parse(&staged_release(
        &next,
        VERSION,
        &version,
        Edition::Portable,
    )?)?;
    let dir = tests::area()?;
    let personal = b"User comment and notes";
    for (name, bytes) in previous.initial_files() {
        dir.create_new(
            name,
            if name == "README.txt" {
                personal
            } else {
                bytes
            },
        )?;
    }
    dir.create_new("应用笔记.txt", personal)?;
    trust::program(&dir, VERSION, false)?;
    let before = digest(previous.image());
    let copy = format!("README.txt.v{VERSION}.bak");
    let preflight = tests::area()?;
    let inspect =
        |signed| crate::worker::verify_portable_image(&preflight, &upgrade, &version, signed);
    assert_eq!(error_key(&inspect(true).unwrap_err()), "UpdateSignature");
    assert!(preflight.empty()?);
    inspect(false)?;
    assert!(preflight.empty()?);
    dir.create_new(&copy, b"different private notes")?;
    assert!(upgrade.preflight(&dir).is_err());
    assert_eq!(dir.read(&copy, 1024)?, b"different private notes");
    dir.file(&copy, true)?.unwrap().delete()?;
    upgrade.preflight(&dir)?;
    let locked = dir.file(APP_NAME, false)?.unwrap();
    let blocked = upgrade.install(&dir, &before, |_| Ok(())).unwrap_err();
    assert_eq!(error_key(&blocked), "UpdateStorage");
    drop(locked);
    let failure = upgrade
        .install(&dir, &before, |_| {
            trust::program(&dir, &version, true)?;
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error_key(&failure), "UpdateSignature");
    assert_eq!(digest(&dir.read(APP_NAME, MAX_RELEASE)?), before);
    assert_eq!(dir.read("README.txt", 1024)?, personal);
    assert!(!dir.path.join(&copy).try_exists()?);
    upgrade.install(&dir, &before, |path| {
        ensure!(same(path, &dir.path.join(APP_NAME)));
        trust::program(&dir, &version, false)?;
        Ok(())
    })?;
    for (name, bytes) in upgrade.initial_files() {
        assert_eq!(digest(&dir.read(name, MAX_RELEASE)?), digest(bytes));
        dir.file(name, true)?.unwrap().delete()?;
        let backup = format!("{name}.v{VERSION}.bak");
        if let Some(mut item) = dir.file(&backup, true)? {
            let expected = if name == "README.txt" {
                personal
            } else {
                previous
                    .initial_files()
                    .find(|(n, _)| *n == name)
                    .unwrap()
                    .1
            };
            assert_eq!(item.read(MAX_RELEASE)?, expected);
            item.delete()?;
        } else {
            assert_ne!(name, "README.txt");
        }
    }
    assert_eq!(dir.read("应用笔记.txt", 1024)?, personal);
    dir.file("应用笔记.txt", true)?.unwrap().delete()?;
    ensure!(dir.empty()?);
    Ok(())
}
