use std::sync::{Arc, Condvar, Mutex};

use crate::{
    Instant, Scheduler, WakeHealth,
    platform::{Notify, Signal},
};
use chrono::TimeDelta;

#[derive(Default)]
pub(crate) struct MonitorState {
    queue: Arc<Queue>,
    health: Mutex<WakeHealth>,
    work: Mutex<()>,
    update: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct Queue {
    pending: Mutex<Pending>,
    available: Condvar,
}

#[derive(Default)]
struct Pending {
    started: bool,
    disposed: bool,
    resume: bool,
    due: Option<(Instant, Signal)>,
    generation: u64,
    last_awake: Option<Instant>,
    converted: bool,
    sleep_request: Option<u64>,
}

impl Queue {
    fn post(&self, reason: Signal, now: Instant, after: TimeDelta) {
        let mut pending = self.pending.lock().unwrap();
        if pending.disposed || !pending.started {
            return;
        }
        match reason {
            Signal::Awake | Signal::Resume | Signal::Session => {
                pending.generation = pending.generation.wrapping_add(1);
                pending.last_awake = Some(now);
                pending.converted = false;
                pending.sleep_request = None;
                if reason == Signal::Awake {
                    return;
                }
                pending.resume |= reason == Signal::Resume;
            }
            Signal::Edit | Signal::Clock => {
                // Never apply a new calendar or policy to an earlier display-off
                // signal still waiting for a slow Task Scheduler inspection.
                pending.generation = pending.generation.wrapping_add(1);
                pending.sleep_request = None;
            }
            Signal::Sleeping => {
                if !pending.converted
                    && pending
                        .last_awake
                        .is_none_or(|t| now - t >= TimeDelta::seconds(30))
                {
                    pending.sleep_request = Some(pending.generation);
                    self.available.notify_one();
                }
                return;
            }
            _ => (),
        }
        // A relative wait may have stopped counting while the machine slept.
        // Never use a stale wall-clock deadline to suppress an unlock or edit.
        if !matches!(reason, Signal::Resume | Signal::Clock | Signal::Alarm)
            && pending.due.is_some_and(|(at, _)| {
                (at > now || matches!(reason, Signal::Watchdog | Signal::Retry))
                    && at <= now + after
            })
        {
            return;
        }
        pending.due = Some((now + after, reason));
        self.available.notify_one();
    }
}

impl Scheduler {
    pub fn health(&self) -> WakeHealth {
        *self.core.monitor.health.lock().unwrap()
    }

    pub fn refresh(&self) {
        self.core
            .monitor
            .queue
            .post(Signal::Edit, self.now(), TimeDelta::milliseconds(150));
    }

    fn notifier(&self) -> Notify {
        let queue = self.core.monitor.queue.clone();
        let clock = self.core.clock.clone();
        Arc::new(move |signal| {
            let delay = match signal {
                Signal::Resume => TimeDelta::seconds(2),
                Signal::Session | Signal::Power | Signal::Clock | Signal::Alarm => {
                    TimeDelta::seconds(1)
                }
                _ => TimeDelta::zero(),
            };
            queue.post(signal, clock.now(), delay);
        })
    }
}

use crate::{RecoveryReport, RegistrationState, ResumeRequest, TimerEvidence};
use anyhow::{Context, Result, ensure};
use std::{
    cell::OnceCell,
    fs,
    io::ErrorKind,
    thread::{self, JoinHandle},
    time::Duration,
};
use tt_store::{check_plain, lock, read_bytes, write_bytes};

/// Keep this handle alive for the lifetime of the tray. Dropping it stops
/// notifications, waits for the worker and withdraws the supplementary alarm.
#[must_use]
pub struct Monitor {
    scheduler: Scheduler,
    worker: Option<JoinHandle<()>>,
    listener: Option<Box<dyn Send>>,
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let m = &self.scheduler.core.monitor;
        {
            let mut pending = m.queue.pending.lock().unwrap();
            pending.disposed = true;
            pending.started = false;
            pending.generation = pending.generation.wrapping_add(1);
            m.queue.available.notify_all();
        }
        self.listener.take();
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != thread::current().id()
        {
            let _ = worker.join();
        }
        let _work = m.work.lock().unwrap();
        m.update.lock().unwrap().take();
        self.scheduler
            .core
            .platform
            .backup(None, self.scheduler.notifier());
        *m.health.lock().unwrap() = WakeHealth::default();
    }
}

enum Work {
    Audit(Signal),
    Convert(u64),
}

impl Queue {
    fn wait(&self, service: &Scheduler) -> Option<Work> {
        let mut p = self.pending.lock().unwrap();
        loop {
            if p.disposed {
                return None;
            }
            if let Some(generation) = p.sleep_request.take() {
                return Some(Work::Convert(generation));
            }
            let Some((at, reason)) = p.due else {
                p = self.available.wait(p).unwrap();
                continue;
            };
            let now = service.now();
            if now >= at {
                p.due = None;
                let reason = if std::mem::take(&mut p.resume) {
                    Signal::Resume
                } else {
                    reason
                };
                return Some(Work::Audit(reason));
            }
            let delay = (at - now)
                .to_std()
                .unwrap_or_default()
                .min(Duration::from_secs(900));
            p = self.available.wait_timeout(p, delay).unwrap().0;
        }
    }
}

impl Signal {
    fn label(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::Power => "power",
            Self::Resume => "resume",
            Self::Session => "session",
            Self::Clock => "clock",
            Self::Alarm => "signal",
            Self::Edit => "edit",
            Self::Watchdog => "watchdog",
            Self::Retry => "retry",
            Self::Preflight => "preflight",
            Self::Awake => "awake",
            Self::Sleeping => "sleeping",
        }
    }
}

fn review_delay(report: &RecoveryReport, health: WakeHealth, now: Instant) -> Option<TimeDelta> {
    if report.checked == 0 && report.failed == 0 {
        return None;
    }
    let ceiling =
        if health.backup == ResumeRequest::Failed || health.evidence == TimerEvidence::NotListed {
            TimeDelta::minutes(1)
        } else {
            TimeDelta::minutes(15)
        };
    Some(report.review_at.map_or(ceiling, |due| {
        (due - now).clamp(TimeDelta::seconds(1), ceiling)
    }))
}

impl Scheduler {
    pub fn start_monitor(&self, updated: impl Fn() + Send + Sync + 'static) -> Result<Monitor> {
        let m = &self.core.monitor;
        {
            let mut p = m.queue.pending.lock().unwrap();
            ensure!(
                !p.started && !p.disposed,
                "monitor already started or disposed"
            );
            p.started = true;
        }
        *m.update.lock().unwrap() = Some(Arc::new(updated));
        let listener = self
            .core
            .platform
            .listen(self.notifier())
            .map_err(|error| {
                self.log(format!("Wake audit: notifications unavailable ({error})"));
                error
            })
            .ok();
        let service = self.clone();
        let worker = match thread::Builder::new()
            .name("TentTimer monitor".into())
            .spawn(move || service.monitor_work())
        {
            Ok(worker) => worker,
            Err(error) => {
                m.queue.pending.lock().unwrap().started = false;
                m.update.lock().unwrap().take();
                return Err(error.into());
            }
        };
        self.notifier()(Signal::Startup);
        Ok(Monitor {
            scheduler: self.clone(),
            worker: Some(worker),
            listener,
        })
    }

    fn monitor_work(&self) {
        let queue = &self.core.monitor.queue;
        while let Some(work) = queue.wait(self) {
            match work {
                Work::Convert(generation) => {
                    if let Err(error) = self.convert_sleep(generation) {
                        self.log(format!("Sleep catcher: skipped ({error})"));
                    }
                }
                Work::Audit(reason) => {
                    if let Ok(report) = self.audit(reason) {
                        let now = self.now();
                        if let Some(delay) = review_delay(&report, self.health(), now) {
                            queue.post(Signal::Watchdog, now, delay);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn audit(&self, reason: Signal) -> Result<RecoveryReport> {
        let m = &self.core.monitor;
        let work = m.work.lock().unwrap();
        ensure!(
            !m.queue.pending.lock().unwrap().disposed,
            "monitor disposed"
        );
        let old = self.health();
        let (result, status, history_changed) = match self.inspect_health(reason) {
            Ok((report, status, corrected)) => {
                let changed = corrected > 0 || report.missed > 0;
                (Ok(report), status, changed)
            }
            Err(error) => {
                self.log(format!("Wake audit: {} failed ({error})", reason.label()));
                self.core.platform.backup(None, self.notifier());
                m.queue
                    .post(Signal::Retry, self.now(), TimeDelta::minutes(1));
                (
                    Err(error),
                    WakeHealth {
                        repair_failed: true,
                        ..Default::default()
                    },
                    false,
                )
            }
        };
        *m.health.lock().unwrap() = status;
        let notify = m.update.lock().unwrap().clone();
        drop(work);
        if (old != status || history_changed)
            && let Some(update) = notify
        {
            update();
        }
        result
    }

    fn inspect_health(&self, reason: Signal) -> Result<(RecoveryReport, WakeHealth, usize)> {
        let real = self.real();
        let modern = self.settings()?.use_modern_standby;
        let preflight = reason == Signal::Preflight;
        let cached = OnceCell::new();
        let recent = || {
            *cached.get_or_init(|| {
                self.core
                    .platform
                    .latest_resume(false)
                    .ok()
                    .flatten()
                    .and_then(|event| event.facts)
                    .filter(|facts| facts.interval.recent(self.now()))
            })
        };
        let report = self.recover(reason.label(), preflight, !preflight && real, &mut || {
            if real {
                recent().map(|v| v.interval)
            } else {
                None
            }
        })?;
        let mut corrected = 0;
        if matches!(reason, Signal::Startup | Signal::Resume | Signal::Session) || report.missed > 0
        {
            if let Some(facts) = recent() {
                self.log(format!("Windows resume: sleep={} resume={} powerState={} wakeSourceType={} programmedAc={:?} programmedDc={:?}",
                    facts.interval.entered, facts.interval.resumed, facts.state, facts.source_type,
                    facts.requested_ac, facts.requested_dc));
                corrected = self.correct_late_wake_history(facts.interval)?;
                if let Some(due) = report.last_missed_wake {
                    self.log(format!(
                        "Wake missed: due={due} evidence={}",
                        facts.relation(due)
                    ));
                }
            } else if report.missed_wakes > 0 {
                self.log("Wake missed: no recent resume evidence");
            }
        }

        let mut status = WakeHealth {
            next: report.next_wake,
            registration: report.wake_state,
            repair_failed: report.failed > 0,
            ..Default::default()
        };
        let mut allowed = false;
        let mut details = None;
        if let Some(slot) = status.next {
            let caps = self.capabilities();
            details = Some(caps);
            allowed = caps.permits_wake(modern);
            if status.registration == Some(RegistrationState::Ready) {
                status.evidence = self.core.platform.inspect_timer(slot.id);
            }
            // A powercfg query can overlap an edit or a time-zone change.
            if !self.is_next_wake(slot)? {
                status.next = None;
                status.registration = Some(RegistrationState::Unknown);
                status.evidence = TimerEvidence::Unchecked;
                status.repair_failed = true;
                self.refresh();
            }
        }
        let arm = real
            && allowed
            && status.registration == Some(RegistrationState::Ready)
            && !self.core.monitor.queue.pending.lock().unwrap().disposed
            && self
                .settings()
                .is_ok_and(|s| !s.dry_run && s.use_modern_standby == modern);
        status.backup = self
            .core
            .platform
            .backup(if arm { status.next } else { None }, self.notifier());
        if preflight
            || (reason != Signal::Watchdog && report.checked > 0)
            || report.repaired + report.missed + report.failed > 0
            || self.health() != status
        {
            self.log(format!("Wake audit: reason={} checked={} repaired={} missed={} issues={} status={status:?} policy={allowed} capabilities={details:?} nativeSleep={modern}",
                             reason.label(), report.checked, report.repaired, report.missed, report.failed));
        }
        Ok((report, status, corrected))
    }

    /// A scheduled sleep worker must verify the actual earliest wake now.
    /// Idle tray health alone is never sufficient authorization to suspend.
    pub fn prepare_sleep(&self) -> Result<()> {
        self.prepared_wake().map(|_| ())
    }

    fn prepared_wake(&self) -> Result<Option<crate::WakeSlot>> {
        if !self.has_pending_wake()? {
            return Ok(None);
        }
        let modern = self.settings()?.use_modern_standby;
        let report = self.audit(Signal::Preflight).context("WakeRepairFailed")?;
        let current = self.health();
        let slot = current.next.context("WakeRepairFailed")?;
        ensure!(
            report.failed == 0
                && current.registration == Some(RegistrationState::Ready)
                && !current.repair_failed,
            "WakeRepairFailed"
        );
        ensure!(
            slot.due - self.now() >= TimeDelta::seconds(45),
            "WakeTooClose"
        );
        let live = self.settings()?;
        ensure!(
            !live.dry_run
                && live.use_modern_standby == modern
                && self.capabilities().permits_wake(modern),
            "WakePreflightFailed"
        );
        ensure!(
            !self.core.monitor.queue.pending.lock().unwrap().disposed && self.is_next_wake(slot)?,
            "WakeRepairFailed"
        );
        ensure!(
            current.evidence == TimerEvidence::Listed || current.backup == ResumeRequest::Accepted,
            "WakePreflightFailed"
        );
        Ok(Some(slot))
    }

    pub fn sleep_now(&self) -> Result<()> {
        if self.settings()?.dry_run {
            self.log("[dry-run] would sleep");
            return Ok(());
        }
        self.sleep_checked(false, || Ok(true))
    }

    pub fn hibernate_now(&self) -> Result<()> {
        if self.settings()?.dry_run {
            self.log("[dry-run] would hibernate");
            return Ok(());
        }
        self.sleep_checked(true, || Ok(true))
    }

    pub(crate) fn sleep_checked(
        &self,
        force_hibernate: bool,
        still_needed: impl Fn() -> Result<bool>,
    ) -> Result<()> {
        ensure!(still_needed()?, "sleep request superseded");
        let modern = self.settings()?.use_modern_standby;
        let wake = self.prepared_wake()?;
        let live = self.settings()?;
        ensure!(
            !live.dry_run && live.use_modern_standby == modern,
            "WakePreflightFailed"
        );
        let caps = self.capabilities();
        ensure!(caps.sleep_support_known, "WakeCheckUnavailable");
        let hibernate =
            force_hibernate || !(caps.s3_sleep || (modern && caps.supports_modern_standby()));
        ensure!(!hibernate || caps.hibernate, "NoHibernate");
        self.log(if hibernate {
            "Preparing hibernation"
        } else if caps.s3_sleep {
            "Preparing sleep"
        } else {
            "Native sleep requested (Modern Standby, final state selected by Windows)"
        });
        let marker = self.core.dir.join("sleep-request.txt");
        {
            let _write = lock(&marker)?;
            ensure!(still_needed()?, "sleep request superseded");
            let settings = self.settings()?;
            ensure!(
                !settings.dry_run && settings.use_modern_standby == modern,
                "WakePreflightFailed"
            );
            // Account for edits, a changed power supply or time spent logging
            // while waiting to publish the cross-process request marker.
            if let Some(slot) = wake {
                let fresh = self.capabilities();
                ensure!(
                    fresh.permits_wake(modern)
                        && (!hibernate
                            || (fresh.hibernate && fresh.rtc_from_hibernate != Some(false))),
                    "WakePreflightFailed"
                );
                ensure!(
                    self.is_next_wake(slot)?
                        && !self.core.monitor.queue.pending.lock().unwrap().disposed,
                    "WakeRepairFailed"
                );
                ensure!(
                    slot.due - self.now() >= TimeDelta::seconds(45),
                    "WakeTooClose"
                );
            } else {
                ensure!(!self.has_pending_wake()?, "WakeRepairFailed");
            }
            write_bytes(&marker, self.now().to_rfc3339().as_bytes())?;
        }
        self.core.platform.suspend(hibernate)
    }

    fn recent_request(&self) -> Result<bool> {
        let Some(bytes) = read_bytes(&self.core.dir.join("sleep-request.txt"), 512)? else {
            return Ok(false);
        };
        let text = std::str::from_utf8(&bytes)?
            .trim()
            .trim_start_matches('\u{feff}');
        let time = Instant::parse_from_rfc3339(text)?;
        Ok((TimeDelta::zero()..TimeDelta::seconds(30)).contains(&(self.now() - time)))
    }

    fn active_automation(&self) -> Result<bool> {
        let dir = self.core.dir.join("automation").join("runs");
        check_plain(&dir)?;
        let entries = match fs::read_dir(dir) {
            Ok(list) => list,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        for item in entries {
            if item?
                .path()
                .extension()
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("active"))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn convert_sleep(&self, generation: u64) -> Result<()> {
        let permitted = || -> Result<bool> {
            let settings = self.settings()?;
            if settings.dry_run || settings.use_modern_standby {
                return Ok(false);
            }
            let caps = self.capabilities();
            if !caps.supports_modern_standby()
                || !caps.hibernate
                || self.recent_request()?
                || !self.has_pending_wake()?
                || self.active_automation()?
            {
                return Ok(false);
            }
            let pending = self.core.monitor.queue.pending.lock().unwrap();
            Ok(!pending.disposed && pending.generation == generation)
        };
        if !permitted()? {
            return Ok(());
        }
        {
            let mut pending = self.core.monitor.queue.pending.lock().unwrap();
            if pending.converted || pending.generation != generation || pending.disposed {
                return Ok(());
            }
            pending.converted = true;
        }
        self.sleep_checked(true, permitted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_never_delays_an_edit_that_arrived_during_a_long_inspection() {
        let queue = Queue::default();
        queue.pending.lock().unwrap().started = true;
        let now: Instant = "2026-12-22T07:00:00Z".parse().unwrap();
        queue.post(Signal::Edit, now, TimeDelta::milliseconds(150));
        queue.post(
            Signal::Watchdog,
            now + TimeDelta::seconds(5),
            TimeDelta::minutes(15),
        );
        let due = queue.pending.lock().unwrap().due.unwrap();
        assert_eq!(due, (now + TimeDelta::milliseconds(150), Signal::Edit));
    }

    #[test]
    fn pending_notifications_coalesce_and_resume_invalidates_a_sleep_worker() {
        let queue = Queue::default();
        queue.pending.lock().unwrap().started = true;
        let now: Instant = "2026-12-22T07:00:00Z".parse().unwrap();
        queue.post(Signal::Watchdog, now, TimeDelta::minutes(15));
        queue.post(Signal::Sleeping, now, TimeDelta::zero());
        assert_eq!(queue.pending.lock().unwrap().sleep_request, Some(0));
        queue.post(Signal::Resume, now, TimeDelta::seconds(2));
        queue.post(
            Signal::Sleeping,
            now + TimeDelta::seconds(1),
            TimeDelta::zero(),
        );
        {
            let p = queue.pending.lock().unwrap();
            assert!(p.resume && p.sleep_request.is_none());
            assert_eq!(p.due.unwrap().1, Signal::Resume);
            assert_eq!(p.generation, 1);
        }
        queue.post(
            Signal::Edit,
            now + TimeDelta::minutes(20),
            TimeDelta::milliseconds(150),
        );
        assert_eq!(queue.pending.lock().unwrap().due.unwrap().1, Signal::Edit);
        queue.post(
            Signal::Sleeping,
            now + TimeDelta::minutes(21),
            TimeDelta::zero(),
        );
        assert_eq!(queue.pending.lock().unwrap().sleep_request, Some(2));
    }

    #[test]
    fn configuration_changes_and_unlock_discard_sleep_notifications_even_without_resume() {
        let now: Instant = "2026-12-22T07:00:00Z".parse().unwrap();
        for signal in [Signal::Edit, Signal::Clock, Signal::Session] {
            let queue = Queue::default();
            queue.pending.lock().unwrap().started = true;
            queue.post(Signal::Sleeping, now, TimeDelta::zero());
            assert_eq!(queue.pending.lock().unwrap().sleep_request, Some(0));
            queue.post(signal, now, TimeDelta::milliseconds(150));
            {
                let pending = queue.pending.lock().unwrap();
                assert_eq!(pending.generation, 1);
                assert!(pending.sleep_request.is_none());
            }
            if signal == Signal::Session {
                queue.post(
                    Signal::Sleeping,
                    now + TimeDelta::seconds(1),
                    TimeDelta::zero(),
                );
                assert!(queue.pending.lock().unwrap().sleep_request.is_none());
            }
            queue.post(
                Signal::Sleeping,
                now + TimeDelta::minutes(1),
                TimeDelta::zero(),
            );
            assert_eq!(queue.pending.lock().unwrap().sleep_request, Some(1));
        }
    }

    #[test]
    fn watchdog_cadence_suspends_with_no_work_and_bounds_timer_failures() {
        let now: Instant = "2026-12-22T07:00:00Z".parse().unwrap();
        let mut report = RecoveryReport::default();
        let mut health = WakeHealth::default();
        assert_eq!(review_delay(&report, health, now), None);
        report.checked = 1;
        assert_eq!(
            review_delay(&report, health, now),
            Some(TimeDelta::minutes(15))
        );
        health.backup = ResumeRequest::Failed;
        assert_eq!(
            review_delay(&report, health, now),
            Some(TimeDelta::minutes(1))
        );
        report.review_at = Some(now - TimeDelta::seconds(1));
        assert_eq!(
            review_delay(&report, health, now),
            Some(TimeDelta::seconds(1))
        );
    }
}
