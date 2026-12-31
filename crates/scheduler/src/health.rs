use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Instant, RESUME_GRACE, Schedule, ScheduleTrigger};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RegistrationState {
    Ready,
    Missing,
    Incorrect,
    Running,
    Disabled,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleRegistration {
    pub state: RegistrationState,
    pub trigger: Option<ScheduleTrigger>,
    pub next: Option<Instant>,
    pub last_result: Option<i32>,
    pub problem: Option<String>,
}

impl ScheduleRegistration {
    pub fn new(state: RegistrationState) -> Self {
        Self {
            state,
            trigger: None,
            next: None,
            last_result: None,
            problem: None,
        }
    }

    pub fn covers(&self, schedule: &Schedule, due: Instant) -> bool {
        self.state == RegistrationState::Ready
            && self.trigger.as_ref().is_some_and(|t| {
                t.matches(schedule) && t.weekly != schedule.recurrence.is_once() && t.due <= due
            })
            && self.next.is_some_and(|t| t.timestamp() == due.timestamp())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WakeSlot {
    pub id: Uuid,
    pub due: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SleepInterval {
    pub entered: Instant,
    pub resumed: Instant,
}

impl SleepInterval {
    pub fn missed(self, due: Instant) -> bool {
        self.entered <= due && self.resumed - due > RESUME_GRACE
    }

    pub(crate) fn recent(self, now: Instant) -> bool {
        self.entered < self.resumed
            && self.resumed <= now
            && now - self.resumed < TimeDelta::hours(24)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum TimerEvidence {
    #[default]
    Unchecked,
    Listed,
    NotListed,
    AccessRequired,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ResumeRequest {
    #[default]
    Off,
    Accepted,
    Unsupported,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WakeHealth {
    pub next: Option<WakeSlot>,
    pub registration: Option<RegistrationState>,
    pub evidence: TimerEvidence,
    pub backup: ResumeRequest,
    pub repair_failed: bool,
}

impl WakeHealth {
    pub fn registration_problem(self) -> bool {
        self.repair_failed
            || matches!(
                self.registration,
                Some(
                    RegistrationState::Incorrect
                        | RegistrationState::Disabled
                        | RegistrationState::Unknown
                        | RegistrationState::Missing
                )
            )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RecoveryReport {
    pub checked: usize,
    pub repaired: usize,
    pub missed: usize,
    pub missed_wakes: usize,
    pub failed: usize,
    pub review_at: Option<Instant>,
    pub next_wake: Option<WakeSlot>,
    pub wake_state: Option<RegistrationState>,
    pub last_missed_wake: Option<Instant>,
}

impl RecoveryReport {
    pub(crate) fn review(&mut self, when: Instant) {
        self.review_at = Some(self.review_at.map_or(when, |at| when.min(at)));
    }
}

/// Each "known" flag distinguishes a negative result from a failed OS query.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PowerCapabilities {
    pub modern_standby: bool,
    pub s3_sleep: bool,
    pub hibernate: bool,
    pub wake_timers_on_ac: bool,
    pub wake_timers_on_battery: bool,
    pub on_ac_power: bool,
    pub wake_timers_known: bool,
    pub important_timers_only: bool,
    pub sleep_support_known: bool,
    pub supply_known: bool,
    pub rtc_from_hibernate: Option<bool>,
}

/// Message keys are localized by the UI. Routine guidance belongs separately
/// from limitations which must remain visible for as long as they apply.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WakeAssessment {
    pub can_wake: bool,
    pub guidance: Vec<&'static str>,
    pub warnings: Vec<&'static str>,
}

impl PowerCapabilities {
    pub fn timers_enabled(self) -> bool {
        self.wake_timers_known && (self.wake_timers_on_ac || self.wake_timers_on_battery)
    }

    pub fn supports_modern_standby(self) -> bool {
        self.sleep_support_known && self.modern_standby && !self.s3_sleep
    }

    pub fn permits_wake(self, use_modern_standby: bool) -> bool {
        self.wake_timers_known
            && self.supply_known
            && self.sleep_support_known
            && !self.important_timers_only
            && (if self.on_ac_power {
                self.wake_timers_on_ac
            } else {
                self.wake_timers_on_battery
            })
            && (self.s3_sleep
                || (use_modern_standby && self.supports_modern_standby())
                || (self.hibernate && self.rtc_from_hibernate != Some(false)))
    }

    pub fn assess(self, use_modern_standby: bool) -> WakeAssessment {
        let mut warnings = vec![];
        let mut guidance = vec![];
        if !self.wake_timers_known || !self.sleep_support_known || !self.supply_known {
            warnings.push("WakeCheckUnavailable");
        }
        let important = self.wake_timers_known && self.supply_known && self.important_timers_only;
        if important {
            warnings.push("WakeImportantOnly");
        } else if self.wake_timers_known && self.supply_known && !self.timers_enabled() {
            warnings.push("WakeDisabled");
        }
        if self.sleep_support_known && !self.s3_sleep {
            if use_modern_standby && self.supports_modern_standby() {
                guidance.push("ModernStandbyOn");
            } else if !self.hibernate {
                warnings.push("NoHibernate");
            } else if self.rtc_from_hibernate == Some(false) {
                warnings.push("WakeNoRtc");
            } else {
                guidance.push("UseHibernate");
            }
        }
        if self.timers_enabled() && !self.wake_timers_on_battery {
            if self.supply_known && !self.on_ac_power {
                warnings.push("NeedPower");
                if !important {
                    warnings.push("OnBattery");
                }
            } else {
                guidance.push("NeedPower");
            }
        } else if self.timers_enabled() && !self.wake_timers_on_ac {
            if self.supply_known && self.on_ac_power {
                warnings.push("BatteryOnly");
            } else {
                guidance.push("BatteryOnly");
            }
        }
        WakeAssessment {
            can_wake: warnings.is_empty(),
            guidance,
            warnings,
        }
    }
}
