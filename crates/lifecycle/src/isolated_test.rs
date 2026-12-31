//! Hardware-free installer harness. A new directory is required. Never select
//! real user folders or create a connection to the OS task service here.
use super::*;

struct LocalTasks;
impl Registrations for LocalTasks {
    fn take_over(&self, _: &Path) -> Result<()> {
        Ok(())
    }
    fn detach(&self, _: &Path) -> Result<()> {
        Ok(())
    }
    fn arm(&self) -> Result<()> {
        Ok(())
    }
    fn forget_preset_grant(&self, _: &Path) -> Result<()> {
        Ok(())
    }
    fn unregister(&self) -> Result<()> {
        Ok(())
    }
}

pub struct ProfileFixture(Profile);
impl ProfileFixture {
    pub fn new(base: &Path) -> Result<Self> {
        ensure!(
            base.is_absolute() && base.parent().is_some(),
            "Expected a fresh test directory"
        );
        check_plain(base)?;
        fs::create_dir(base)?;
        let base = base.canonicalize()?;
        Ok(Self(Profile::from_folders(
            &base.join("roaming"),
            &base.join("local"),
        )))
    }
    /// A sandboxed application view on the fixture. Never enable real tasks.
    pub fn desktop(&self) -> Profile {
        let mut profile = self.0.clone();
        profile.isolated = true;
        profile
    }
    pub fn v1(&self) -> &Path {
        &self.0.previous
    }
    pub fn v2(&self) -> &Path {
        &self.0.data
    }
    pub fn cache(&self) -> &Path {
        &self.0.cache
    }
    pub fn inspect(&self) -> Result<ProfileSummary> {
        self.0.inspect()
    }
    pub fn install(&self, import: bool) -> Result<()> {
        self.0.install(import, &LocalTasks)
    }
    pub fn uninstall(&self, purge: bool) -> Result<()> {
        self.0.uninstall(purge, &LocalTasks)
    }
}
