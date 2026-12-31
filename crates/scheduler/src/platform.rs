use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Result, bail, ensure};
use uuid::Uuid;

use crate::evidence::Observation;
use crate::task_xml::RegisteredTask;
use crate::{
    DesktopState, Instant, PowerCapabilities, ResumeRequest, Schedule, TimerEvidence, WakeSlot,
};

/// A short-lived connection to the root task folder. The production COM
/// apartment and all of its handles stay on the initiating thread.
pub(crate) trait Tasks {
    fn account(&self) -> &str;
    fn sid(&self) -> Option<&str>;
    /// Recovery during an explicit uninstall only. Never used by the timer,
    /// repair monitor or normal v1/v2 migration.
    fn v2_ids(&self) -> Result<Vec<Uuid>>;
    fn read(&self, name: &str) -> Result<Option<RegisteredTask>>;
    fn exists(&self, name: &str) -> Result<bool> {
        Ok(self.read(name)?.is_some())
    }
    fn read_for_dispatch(&self, name: &str) -> Result<Option<RegisteredTask>> {
        self.read(name)
    }
    fn create(&self, name: &str, task: &RegisteredTask) -> Result<()>;
    fn update(&self, name: &str, task: &RegisteredTask) -> Result<()>;
    fn enable(&self, name: &str, enabled: bool) -> Result<()>;
    fn delete(&self, name: &str) -> Result<()>;

    /// Never resolve arbitrary network paths, unknown binaries, access errors
    /// or another working installation as a moved copy of this installation.
    fn can_redirect(&self, _from: &str, _to: &str) -> bool {
        false
    }
    fn can_import(&self, _from: &str, _to: &str) -> bool {
        false
    }
    /// Explicit setup may take over a verified, still-present v2 portable
    /// host. Automatic recovery and legacy-only removal have no such authority.
    fn can_take_over(&self, _from: &str, _to: &str) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Signal {
    Startup,
    Edit,
    Power,
    Clock,
    Session,
    Resume,
    Awake,
    Sleeping,
    Alarm,
    Watchdog,
    Retry,
    Preflight,
}

pub(crate) type Notify = Arc<dyn Fn(Signal) + Send + Sync>;

/// The dispatch, preflight and recovery logic shares this boundary. The
/// isolated adapter inherits only fail-closed defaults for machine operations.
pub(crate) trait Platform: Send + Sync {
    fn tasks(&self) -> Result<Box<dyn Tasks + '_>>;
    fn capabilities(&self) -> PowerCapabilities {
        PowerCapabilities::default()
    }
    fn desktop(&self) -> DesktopState {
        DesktopState::Unavailable
    }
    fn sign_in(&self) -> Option<Instant> {
        None
    }
    fn idle(&self) -> Option<Duration> {
        None
    }
    fn latest_resume(&self, _source: bool) -> Result<Option<Observation>> {
        Ok(None)
    }
    fn inspect_timer(&self, _id: Uuid) -> TimerEvidence {
        TimerEvidence::Unavailable
    }
    fn backup(&self, slot: Option<WakeSlot>, _signal: Notify) -> ResumeRequest {
        if slot.is_none() {
            ResumeRequest::Off
        } else {
            ResumeRequest::Unsupported
        }
    }
    fn listen(&self, _signal: Notify) -> Result<Box<dyn Send>> {
        Ok(Box::new(()))
    }
    fn submit_wake(&self, _host: &Path, _plan: &Schedule, _at: Instant) -> Result<()> {
        bail!("wake helper unavailable")
    }
    fn power(&self, _restart: bool) -> Result<i32> {
        bail!("power request unavailable")
    }
    fn retry_locked(&self, _restart: bool) -> Result<i32> {
        bail!("locked request unavailable")
    }
    fn suspend(&self, _hibernate: bool) -> Result<()> {
        bail!("suspend unavailable")
    }
    fn display(&self) -> Result<bool> {
        bail!("display request unavailable")
    }
    fn wait(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

#[derive(Default)]
pub(crate) struct Isolated {
    pub entries: Mutex<HashMap<String, RegisteredTask>>,
}

impl Platform for Isolated {
    fn tasks(&self) -> Result<Box<dyn Tasks + '_>> {
        Ok(Box::new(self))
    }
    fn desktop(&self) -> DesktopState {
        DesktopState::Ready
    }
    fn idle(&self) -> Option<Duration> {
        Some(Duration::MAX)
    }
    fn wait(&self, _delay: Duration) {}
}

impl Tasks for &Isolated {
    fn account(&self) -> &str {
        r"LOCAL\Isolated"
    }
    fn sid(&self) -> Option<&str> {
        None
    }
    fn v2_ids(&self) -> Result<Vec<Uuid>> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .keys()
            .filter_map(|name| crate::task_xml::v2_id(name))
            .collect())
    }
    fn read(&self, name: &str) -> Result<Option<RegisteredTask>> {
        Ok(self.entries.lock().unwrap().get(name).cloned())
    }
    fn create(&self, name: &str, task: &RegisteredTask) -> Result<()> {
        let mut tasks = self.entries.lock().unwrap();
        ensure!(!tasks.contains_key(name), "task already exists");
        tasks.insert(name.to_owned(), task.clone());
        Ok(())
    }
    fn update(&self, name: &str, task: &RegisteredTask) -> Result<()> {
        let mut tasks = self.entries.lock().unwrap();
        ensure!(tasks.contains_key(name), "missing task");
        tasks.insert(name.to_owned(), task.clone());
        Ok(())
    }
    fn enable(&self, name: &str, enabled: bool) -> Result<()> {
        let mut tasks = self.entries.lock().unwrap();
        let Some(task) = tasks.get_mut(name) else {
            bail!("missing task");
        };
        task.enabled = enabled;
        task.state = if enabled { 3 } else { 1 };
        task.xml = crate::migration::toggle(&task.xml, enabled)?;
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<()> {
        self.entries.lock().unwrap().remove(name);
        Ok(())
    }
}
