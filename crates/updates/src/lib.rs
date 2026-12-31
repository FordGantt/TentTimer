//! Windows login integration and release updates for TentTimer.
mod check;
pub mod files;
mod github;
mod handoff;
pub mod identity;
pub mod location;
pub use location::validate_location;
mod portable;
pub mod registry;
mod release;
mod timing;
pub use timing::error_key;
mod trust;
pub use trust::certificate_offset;
mod worker;
pub use check::check;
pub use worker::{
    InstallUpdate, apply, handle_worker, take_installed_update, verify_portable, worker_notice,
};
mod startup;
pub use startup::{
    StartupState, adopt_startup, is_legacy_login, is_portable_login, login_path, set_startup,
    startup_enabled,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Checking,
    Current,
    Available(String),
    Downloading {
        version: String,
        bytes: u64,
        total: u64,
    },
    Ready(String),
    Deferred {
        until_unix: i64,
    },
    Cancelled,
}
