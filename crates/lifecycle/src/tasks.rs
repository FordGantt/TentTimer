use anyhow::Result;
use std::path::Path;

pub(crate) trait Registrations {
    fn take_over(&self, source: &Path) -> Result<()>;
    fn detach(&self, source: &Path) -> Result<()>;
    fn arm(&self) -> Result<()>;
    fn unregister(&self) -> Result<()>;
    fn forget_preset_grant(&self, data: &Path) -> Result<()>;
}

pub(crate) struct WindowsTasks(tt_scheduler::Scheduler);
impl WindowsTasks {
    pub fn new(data: &Path, exe: &Path) -> Self {
        Self(tt_scheduler::Scheduler::new(data, exe))
    }
}

impl Registrations for WindowsTasks {
    fn take_over(&self, source: &Path) -> Result<()> {
        self.0.migrate_tasks(source)
    }
    fn detach(&self, source: &Path) -> Result<()> {
        self.0.detach_legacy_tasks(source)
    }
    fn arm(&self) -> Result<()> {
        self.0.arm_all()
    }
    fn unregister(&self) -> Result<()> {
        self.0.unregister_all()
    }
    fn forget_preset_grant(&self, data: &Path) -> Result<()> {
        tt_automation::AutomationStore::new(data).delete_authority_for_uninstall(true)
    }
}
