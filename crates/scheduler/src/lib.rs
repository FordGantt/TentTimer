//! TentTimer schedules and per-occurrence dispatch. Only the platform adapter
//! may interact with the OS scheduler and submit power actions.
#![forbid(unsafe_op_in_unsafe_fn)]

mod calendar;
mod evidence;
mod health;
mod migration;
mod model;
mod monitor;
mod native;
mod pairing;
mod platform;
mod recovery;
mod registration;
mod runner;
mod service;
mod task_xml;
#[cfg(test)]
mod tests;

pub use calendar::{
    EARLY_LIMIT, LATE_LIMIT, RESUME_GRACE, ScheduleTrigger, is_due, next_occurrence,
};
pub use health::*;
pub use model::*;
pub use monitor::Monitor;
pub use native::{SessionEvent, SessionWatch, desktop_state, last_sign_in, watch_session};
pub use native::{is_legacy_host, is_portable_host, version_description};
pub use pairing::{ALREADY_AWAKE_DETAIL, ON_TIME_WAKE_DETAIL};
pub use service::{HISTORY_LIMIT, Scheduler, validate_checkpoints};
pub use task_xml::{task_name, task_xml};
