//! Local wake presets, protected consent and attended pointer recordings.
//!
//! All effects go through the same cancellable engine. Run it off the UI thread.
#![forbid(unsafe_op_in_unsafe_fn)]

mod model;
mod storage;
pub use storage::AutomationStore;
mod journal;
pub use journal::{AutomationJournal, AutomationRun, StepReport};
mod engine;
pub use engine::{AutomationRequest, StopToken, same_wake_binding};
mod interaction;
pub use interaction::RecorderApplication;
pub use model::*;
#[cfg(test)]
mod fixtures;
pub use tt_scheduler::{DesktopState, WakeCheck};

/// Redirected data directories are for isolated testing and simulation.
/// Their contents must never authorize actions on the user's desktop.
pub fn isolated_profile() -> bool {
    std::env::var_os("TENTTIMER_DATA_DIR").is_some()
        || std::env::var_os("NAPPILOT_DATA_DIR").is_some()
}

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::recorder::{Recorder, RecorderStatus};
#[cfg(windows)]
pub use native::security::authorize_launch;
#[cfg(windows)]
pub use native::window::recorder_applications;

#[cfg(not(windows))]
pub fn authorize_launch(_: &str) -> anyhow::Result<LaunchIdentity> {
    anyhow::bail!("UnsafeProgram")
}
