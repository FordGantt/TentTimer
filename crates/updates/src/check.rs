//! Check and stage only. A downloaded package can be applied only while the
//! matching, server-verified asset is still held in memory in this process.
use crate::{
    Status,
    files::{Changes, Directory, same},
    github::{GitHub, Remote},
    identity::{Edition, VERSION, current},
    release::{self, Asset, MAX_RELEASE},
    timing::{Failure, Kind, TIMER, Timing},
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
pub struct Ready {
    pub exe: PathBuf,
    pub asset: Asset,
}
pub static READY: Mutex<Option<Ready>> = Mutex::new(None);

fn staged(cache: &Directory, asset: &Asset) -> Result<bool> {
    let Some(mut file) = cache.file(&asset.filename(), false)? else {
        return Ok(false);
    };
    ensure!(
        file.hash(MAX_RELEASE)? == asset.hash,
        Failure::new(Kind::Invalid)
    );
    Ok(true)
}

fn cached(cache: &Directory, asset: &Asset) -> Result<bool> {
    // Windows storage cleanup may remove the complete updates folder while
    // the tray process is running. A missing cache can be rebuilt. A modified
    // or redirected cache must be left intact and reported to the user.
    let path = cache.path.join("updates");
    let dir = Directory::nearest(&path)?;
    if !same(&dir.path, &path) {
        return Ok(false);
    }
    staged(&dir, asset)
}

struct Check<'a> {
    edition: Edition,
    cache: &'a Directory,
    remote: &'a dyn Remote,
    cancel: &'a AtomicBool,
    report: &'a mut dyn FnMut(Status),
}
impl Check<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    fn request(&mut self, running: &str, download: bool) -> Result<(Status, Option<Asset>)> {
        (self.report)(Status::Checking);
        let metadata = self
            .remote
            .metadata(self.cancel)
            .map_err(|e| Failure::annotate(e, Kind::Network))?;
        let Some(asset) = release::parse(&metadata, running, self.edition)
            .map_err(|error| Failure::annotate(error, Kind::Invalid))?
        else {
            return Ok((Status::Current, None));
        };
        if self.cancelled() {
            return Ok((Status::Cancelled, None));
        }
        if !download {
            return Ok((Status::Available(asset.version), None));
        }
        let mut folder = Directory::create(&self.cache.path.join("updates"))?;
        if !staged(&folder, &asset)? {
            ensure!(
                folder.free_bytes()? > asset.size + (1 << 20),
                "更新缓存磁盘空间不足。"
            );
            let bytes = self
                .remote
                .download(&asset, self.cancel, &mut |bytes| {
                    (self.report)(Status::Downloading {
                        version: asset.version.clone(),
                        bytes,
                        total: asset.size,
                    });
                })
                .map_err(|e| Failure::annotate(e, Kind::Network))?;
            if self.cancelled() {
                return Ok((Status::Cancelled, None));
            }
            asset.verify(&bytes).map_err(|_| Failure {
                kind: Kind::Invalid,
                delay: 0,
            })?;
            let mut publication = Changes::default();
            publication.replace(&folder, &asset.filename(), None, Some(&bytes))?;
            if self.cancelled() {
                return Ok((Status::Cancelled, None));
            }
            publication.commit(&mut vec![]);
            ensure!(staged(&folder, &asset)?, "发布更新文件失败。");
        }
        folder.retain();
        Ok((Status::Ready(asset.version.clone()), Some(asset)))
    }
    fn run(
        &mut self,
        manual: bool,
        download: bool,
        now: impl Fn() -> i64,
    ) -> Result<(Status, Option<Asset>)> {
        if self.cancelled() {
            return Ok((Status::Cancelled, None));
        }
        let previous = Timing::load(self.cache, now());
        if let Some(old) = &previous
            && now() < old.until(manual)
        {
            // Repeated manual checks should explain the original failure.
            // Reserve the rate-limit message for actual server backoff.
            if manual && !matches!(old.kind, Kind::Current | Kind::Limited | Kind::Busy) {
                return Err(Failure::new(old.kind).into());
            }
            let status = if old.kind == Kind::Current && manual {
                Status::Current
            } else {
                Status::Deferred {
                    until_unix: old.until(manual),
                }
            };
            return Ok((status, None));
        }
        let result = self.request(VERSION, download);
        if self.cancelled() {
            return Ok((Status::Cancelled, None));
        }
        let (kind, delay) = match &result {
            Ok((Status::Current, _)) => (Kind::Current, 0),
            Ok(_) => return result,
            Err(e) => e
                .downcast_ref::<Failure>()
                .map_or((Kind::Storage, 0), |f| (f.kind, f.delay)),
        };
        let state = Timing::after(now(), kind, delay, previous.as_ref());
        state.save(self.cache).context("无法保存更新检查时间。")?;
        if matches!(kind, Kind::Limited | Kind::Busy) {
            return Ok((
                Status::Deferred {
                    until_unix: state.until(manual),
                },
                None,
            ));
        }
        result
    }
}

pub fn check(
    exe: &Path,
    manual: bool,
    download: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Status),
) -> Result<Status> {
    if cancel.load(Ordering::Acquire) {
        return Ok(Status::Cancelled);
    }
    let edition = current(exe)?;
    let profile = tt_lifecycle::Profile::user()?;
    let Some(_lease) = tt_store::try_lock(&profile.cache.join(TIMER))? else {
        return Ok(Status::Deferred {
            until_unix: Utc::now().timestamp() + 30,
        });
    };
    let mut cache = Directory::create(&profile.cache)?;
    cache.retain();
    if let Ok(folder) = Directory::open(&cache.path.join("updates")) {
        let _ = crate::worker::clean_helper(&folder);
    }
    let ready = READY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(pending) = ready {
        let result = if same(exe, &pending.exe) && edition == pending.asset.edition {
            cached(&cache, &pending.asset)
        } else {
            Ok(false)
        };
        if matches!(result, Ok(true)) {
            return Ok(Status::Ready(pending.asset.version));
        }
        *READY.lock().unwrap_or_else(|e| e.into_inner()) = None;
        result?;
    }
    let mut query = Check {
        edition,
        cache: &cache,
        remote: &GitHub,
        cancel,
        report: &mut progress,
    };
    let (status, asset) = query.run(manual, download, || Utc::now().timestamp())?;
    if let Some(asset) = asset {
        *READY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Ready {
            exe: exe.to_owned(),
            asset,
        });
    }
    Ok(status)
}

#[cfg(test)]
mod paired;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::release::tests::sample;
    struct Mock {
        version: &'static str,
        payload: &'static [u8],
        stop: bool,
    }
    impl Remote for Mock {
        fn metadata(&self, _: &AtomicBool) -> Result<Vec<u8>> {
            Ok(sample()
                .to_string()
                .replace("2.1.0", self.version)
                .into_bytes())
        }
        fn download(
            &self,
            _: &Asset,
            cancel: &AtomicBool,
            notify: &mut dyn FnMut(u64),
        ) -> Result<Vec<u8>> {
            notify(self.payload.len() as u64);
            if self.stop {
                cancel.store(true, Ordering::Release);
            }
            Ok(self.payload.into())
        }
    }
    pub(crate) fn area() -> Result<Directory> {
        let exe = std::env::current_exe()?;
        let base: PathBuf = exe.parent().unwrap().components().collect();
        Directory::create(&base.join(format!("mock-{}", uuid::Uuid::new_v4().simple())))
    }
    #[test]
    fn stages_authentic_payload_without_persisting_authorization() -> Result<()> {
        let cache = area()?;
        let current = Mock {
            version: VERSION,
            payload: b"demo",
            stop: false,
        };
        let fresh = Mock {
            version: "99.0.0",
            ..current
        };
        let cancel = AtomicBool::new(false);
        let mut history = vec![];
        let mut report = |s| history.push(s);
        let mut query = Check {
            edition: Edition::Installed,
            cache: &cache,
            remote: &current,
            cancel: &cancel,
            report: &mut report,
        };
        assert_eq!(query.run(false, true, || 100)?.0, Status::Current);
        query.remote = &fresh;
        assert_eq!(
            query.run(false, true, || 150)?.0,
            Status::Deferred { until_unix: 21700 }
        );
        assert_eq!(query.run(true, true, || 125)?.0, Status::Current);
        let (status, asset) = query.run(true, true, || 150)?;
        assert_eq!(status, Status::Ready("99.0.0".into()));
        assert!(history.iter().any(|s| matches!(
            s,
            Status::Downloading {
                bytes: 4,
                total: 4,
                ..
            }
        )));
        let asset = asset.unwrap();
        let contents = String::from_utf8(cache.read(TIMER, 4096)?)?;
        assert!(!contents.contains(&asset.hash) && !contents.contains("https"));
        let mut updates = Directory::open(&cache.path.join("updates"))?;
        assert!(staged(&updates, &asset)?);
        assert!(cached(&cache, &asset)?);
        updates.file(&asset.filename(), true)?.unwrap().delete()?;
        assert!(!cached(&cache, &asset)?);
        updates.create_new(&asset.filename(), b"edited")?;
        assert!(cached(&cache, &asset).is_err());
        assert_eq!(updates.read(&asset.filename(), 32)?, b"edited");
        updates.file(&asset.filename(), true)?.unwrap().delete()?;
        updates.remove_empty()?;
        assert!(!cached(&cache, &asset)?);
        cache.file(TIMER, true)?.unwrap().delete()?;
        Ok(())
    }
    #[test]
    fn cancellation_or_bad_digest_never_publishes() -> Result<()> {
        for stop in [false, true] {
            let cache = area()?;
            let mock = Mock {
                version: "99.0.0",
                payload: b"fake",
                stop,
            };
            let cancel = AtomicBool::new(false);
            let mut query = Check {
                edition: Edition::Installed,
                cache: &cache,
                remote: &mock,
                cancel: &cancel,
                report: &mut |_| {},
            };
            let result = query.run(true, true, || 100);
            if stop {
                assert_eq!(result?.0, Status::Cancelled);
            } else {
                assert!(result.is_err());
                cache.file(TIMER, true)?.unwrap().delete()?;
            }
            assert!(!cache.path.join("updates").try_exists()?);
        }
        Ok(())
    }
}
