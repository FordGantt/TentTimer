//! All state is inside a unique test profile. Only this in-memory adapter is
//! available to test cases. Native task, desktop, power and event-log adapters
//! are exercised through pure parsers/argument checks only.
use super::*;
use crate::{
    calendar::{Clock, WallClock},
    evidence::Observation,
    platform::{Isolated, Notify, Platform, Signal, Tasks},
    task_xml::RegisteredTask,
};
use anyhow::{Result, bail};
use chrono::{FixedOffset, NaiveDateTime, NaiveTime, TimeDelta};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tempfile::TempDir;
use tt_store::{Settings, write_json};
use uuid::Uuid;

mod calendars;
mod dispatch;
mod migration;
mod sequences;
mod service;
mod verification;

const EXE: &str = r"C:\Test\TentTimer.exe";
const ACCOUNT: &str = r"LOCAL\Isolated";
const SID: &str = "S-1-5-21-1234-5678-9012-1234";

fn instant(text: &str) -> Instant {
    text.parse().unwrap()
}
fn start() -> Instant {
    instant("2026-12-22T06:30:00Z")
}
fn due() -> Instant {
    instant("2026-12-22T07:00:00Z")
}

fn plan(action: PowerAction, at: Instant, once: bool) -> Schedule {
    Schedule {
        action,
        name: format!("{action:?}"),
        time: at.time(),
        recurrence: if once {
            Recurrence::once(at.date_naive())
        } else {
            Recurrence::daily()
        },
        ..Default::default()
    }
}

struct FakeClock {
    at: Mutex<Instant>,
    zone: Mutex<FixedOffset>,
}

impl FakeClock {
    fn set(&self, at: Instant) {
        *self.at.lock().unwrap() = at;
    }
    fn zone(&self, east: i32) {
        *self.zone.lock().unwrap() = FixedOffset::east_opt(east).unwrap();
    }
    fn add(&self, delta: TimeDelta) {
        *self.at.lock().unwrap() += delta;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        *self.at.lock().unwrap()
    }
    fn local(&self, at: Instant) -> Instant {
        at.with_timezone(&*self.zone.lock().unwrap())
    }
    fn resolve(&self, local: NaiveDateTime) -> Option<Instant> {
        WallClock(*self.zone.lock().unwrap()).resolve(local)
    }
}

fn good_caps() -> PowerCapabilities {
    PowerCapabilities {
        s3_sleep: true,
        hibernate: true,
        sleep_support_known: true,
        supply_known: true,
        on_ac_power: true,
        wake_timers_on_ac: true,
        wake_timers_on_battery: true,
        wake_timers_known: true,
        rtc_from_hibernate: Some(true),
        ..PowerCapabilities::default()
    }
}

fn event(id: Uuid, at: Instant) -> Observation {
    let xml = format!(
        r#"<Event xmlns="http://schemas.microsoft.com/win/2004/08/events/event"><EventData>
        <Data Name="SleepTime">{}</Data><Data Name="WakeTime">{}</Data>
        <Data Name="EffectiveState">5</Data><Data Name="WakeSourceType">8</Data>
        <Data Name="WakeTimerContext">SystemEventsBroker</Data>
        <Data Name="WakeSourceText">NT TASK\{}</Data>
        </EventData></Event>"#,
        (at - TimeDelta::hours(2)).to_rfc3339(),
        at.to_rfc3339(),
        task_name(id)
    );
    Observation::parse(&xml, None, Some(at), None)
}

type Hook = Mutex<Option<Box<dyn FnOnce() + Send>>>;

fn fire(hook: &Hook) {
    let hook = hook.lock().unwrap().take();
    if let Some(f) = hook {
        f();
    }
}

struct Fake {
    inner: Isolated,
    clock: Arc<FakeClock>,
    desktop: Mutex<DesktopState>,
    sign_in: Mutex<Option<Instant>>,
    idle: Mutex<Option<Duration>>,
    idle_reads: AtomicUsize,
    calls: Mutex<Vec<&'static str>>,
    power_code: AtomicI32,
    retry_code: AtomicI32,
    reject_sleep: AtomicBool,
    reject_display: AtomicBool,
    on_power: Hook,
    on_read: Hook,
    on_inspect: Hook,
    on_write: Hook,
    evidence: Mutex<Option<Observation>>,
    deferred: Mutex<VecDeque<Option<Observation>>>,
    reads: AtomicUsize,
    writes: AtomicUsize,
    fail_write: AtomicUsize,
    fail_after_write: AtomicUsize,
    corrupt: AtomicBool,
    relocation: AtomicBool,
    takeover: AtomicBool,
    timers: Mutex<TimerEvidence>,
    caps: Mutex<PowerCapabilities>,
    backup: Mutex<ResumeRequest>,
    alarm: Mutex<Option<WakeSlot>>,
    submitted: Mutex<Vec<ScheduleTrigger>>,
    waits: Mutex<Vec<Duration>>,
}

impl Fake {
    fn new(clock: Arc<FakeClock>) -> Self {
        Self {
            inner: Isolated::default(),
            clock,
            desktop: Mutex::new(DesktopState::Ready),
            sign_in: Mutex::new(Some(start() - TimeDelta::hours(12))),
            idle: Mutex::new(Some(Duration::from_secs(120))),
            idle_reads: 0.into(),
            calls: Mutex::default(),
            power_code: 0.into(),
            retry_code: 0.into(),
            reject_sleep: false.into(),
            reject_display: false.into(),
            on_power: Mutex::default(),
            on_read: Mutex::default(),
            on_inspect: Mutex::default(),
            on_write: Mutex::default(),
            evidence: Mutex::default(),
            deferred: Mutex::default(),
            reads: 0.into(),
            writes: 0.into(),
            fail_write: 0.into(),
            fail_after_write: 0.into(),
            corrupt: false.into(),
            relocation: false.into(),
            takeover: false.into(),
            timers: Mutex::new(TimerEvidence::AccessRequired),
            caps: Mutex::new(good_caps()),
            backup: Mutex::new(ResumeRequest::Accepted),
            alarm: Mutex::default(),
            submitted: Mutex::default(),
            waits: Mutex::default(),
        }
    }

    fn call(&self, operation: &'static str) {
        self.calls.lock().unwrap().push(operation);
    }
    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
    fn set_desktop(&self, desktop: DesktopState) {
        *self.desktop.lock().unwrap() = desktop;
    }
    fn set_idle(&self, seconds: Option<u64>) {
        *self.idle.lock().unwrap() = seconds.map(Duration::from_secs);
    }
    fn set_event(&self, sample: Option<Observation>) {
        *self.evidence.lock().unwrap() = sample;
    }
    fn task(&self, plan: &Schedule) -> RegisteredTask {
        self.inner.entries.lock().unwrap()[&task_name(plan.id)].clone()
    }
    fn mutate_task(&self, plan: &Schedule, change: impl FnOnce(&mut RegisteredTask)) {
        change(
            self.inner
                .entries
                .lock()
                .unwrap()
                .get_mut(&task_name(plan.id))
                .unwrap(),
        );
    }
    fn edit(&self) -> Result<usize> {
        let write = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_write.load(Ordering::SeqCst) == write {
            bail!("rejected write {write}");
        }
        Ok(write)
    }
    fn acknowledge(&self, write: usize) -> Result<()> {
        if self.fail_after_write.load(Ordering::SeqCst) == write {
            bail!("lost acknowledgement {write}");
        }
        Ok(())
    }
    fn save(&self, name: &str, task: &RegisteredTask, new: bool) -> Result<()> {
        let write = self.edit()?;
        let mut saved = task.clone();
        if self.corrupt.load(Ordering::SeqCst) {
            saved.next = None;
        }
        if new {
            (&self.inner).create(name, &saved)?;
        } else {
            (&self.inner).update(name, &saved)?;
        }
        fire(&self.on_write);
        self.acknowledge(write)
    }
}

impl Tasks for &Fake {
    fn account(&self) -> &str {
        ACCOUNT
    }
    fn sid(&self) -> Option<&str> {
        Some(SID)
    }
    fn v2_ids(&self) -> Result<Vec<Uuid>> {
        (&self.inner).v2_ids()
    }
    fn read(&self, name: &str) -> Result<Option<RegisteredTask>> {
        let found = (&self.inner).read(name);
        fire(&self.on_read);
        found
    }
    fn create(&self, name: &str, task: &RegisteredTask) -> Result<()> {
        self.save(name, task, true)
    }
    fn update(&self, name: &str, task: &RegisteredTask) -> Result<()> {
        self.save(name, task, false)
    }
    fn enable(&self, name: &str, enabled: bool) -> Result<()> {
        let write = self.edit()?;
        (&self.inner).enable(name, enabled)?;
        self.acknowledge(write)
    }
    fn delete(&self, name: &str) -> Result<()> {
        let write = self.edit()?;
        (&self.inner).delete(name)?;
        self.acknowledge(write)
    }
    fn can_redirect(&self, _from: &str, _to: &str) -> bool {
        self.relocation.load(Ordering::SeqCst)
    }
    fn can_import(&self, from: &str, _to: &str) -> bool {
        matches!(
            from,
            r"C:\Test\NapPilot.exe" | r"C:\Legacy\Resources\current\TentTimer.exe"
        )
    }
    fn can_take_over(&self, _from: &str, _to: &str) -> bool {
        self.takeover.load(Ordering::SeqCst)
    }
}

impl Platform for Fake {
    fn tasks(&self) -> Result<Box<dyn Tasks + '_>> {
        Ok(Box::new(self))
    }
    fn desktop(&self) -> DesktopState {
        *self.desktop.lock().unwrap()
    }
    fn idle(&self) -> Option<Duration> {
        self.idle_reads.fetch_add(1, Ordering::SeqCst);
        *self.idle.lock().unwrap()
    }
    fn sign_in(&self) -> Option<Instant> {
        *self.sign_in.lock().unwrap()
    }
    fn latest_resume(&self, _source: bool) -> Result<Option<Observation>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .deferred
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| self.evidence.lock().unwrap().clone()))
    }
    fn capabilities(&self) -> PowerCapabilities {
        *self.caps.lock().unwrap()
    }
    fn inspect_timer(&self, _: Uuid) -> TimerEvidence {
        fire(&self.on_inspect);
        *self.timers.lock().unwrap()
    }
    fn backup(&self, next: Option<WakeSlot>, _signal: Notify) -> ResumeRequest {
        let status = *self.backup.lock().unwrap();
        *self.alarm.lock().unwrap() = if status == ResumeRequest::Accepted {
            next
        } else {
            None
        };
        if next.is_none() {
            ResumeRequest::Off
        } else {
            status
        }
    }
    fn submit_wake(&self, _: &Path, plan: &Schedule, at: Instant) -> Result<()> {
        assert_eq!(plan.action, PowerAction::Wake);
        self.submitted.lock().unwrap().push(ScheduleTrigger::new(
            plan,
            at,
            !plan.recurrence.is_once(),
        ));
        Ok(())
    }
    fn power(&self, restart: bool) -> Result<i32> {
        self.call(if restart { "restart" } else { "shutdown" });
        fire(&self.on_power);
        Ok(self.power_code.load(Ordering::SeqCst))
    }
    fn retry_locked(&self, restart: bool) -> Result<i32> {
        self.call(if restart { "restart-self" } else { "off-self" });
        Ok(self.retry_code.load(Ordering::SeqCst))
    }
    fn suspend(&self, hibernate: bool) -> Result<()> {
        self.call(if hibernate { "S4" } else { "sleep" });
        if self.reject_sleep.load(Ordering::SeqCst) {
            bail!("suspend rejected");
        }
        Ok(())
    }
    fn display(&self) -> Result<bool> {
        self.call("display");
        Ok(!self.reject_display.load(Ordering::SeqCst))
    }
    fn wait(&self, delay: Duration) {
        self.waits.lock().unwrap().push(delay);
        self.clock.add(TimeDelta::from_std(delay).unwrap());
    }
}

struct Fixture {
    root: TempDir,
    fake: Arc<Fake>,
    clock: Arc<FakeClock>,
    app: Scheduler,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix(".tt-schedule-test-")
            .tempdir()
            .unwrap();
        let clock = Arc::new(FakeClock {
            at: Mutex::new(start()),
            zone: Mutex::new(FixedOffset::east_opt(0).unwrap()),
        });
        let fake = Arc::new(Fake::new(clock.clone()));
        let app = Scheduler::with_platform(root.path(), EXE, fake.clone(), clock.clone(), false);
        Settings {
            dry_run: false,
            reminder_seconds: 0,
            ..Default::default()
        }
        .save(root.path())
        .unwrap();
        Self {
            root,
            fake,
            clock,
            app,
        }
    }

    fn settings(&self, update: impl FnOnce(&mut Settings)) {
        Settings::edit(self.root.path(), update).unwrap();
    }
    fn restart(&self) -> Scheduler {
        Scheduler::with_platform(
            self.root.path(),
            EXE,
            self.fake.clone(),
            self.clock.clone(),
            false,
        )
    }
    fn add(&self, action: PowerAction, at: Instant, once: bool) -> Schedule {
        let item = plan(action, at, once);
        self.app.save(&item).unwrap();
        item
    }
    fn trigger(&self, plan: &Schedule) -> ScheduleTrigger {
        self.app.inspect(plan).unwrap().trigger.unwrap()
    }
    fn run(&self, plan: &Schedule, effects: &dyn Effects) -> Result<bool> {
        self.app.run(self.trigger(plan), effects)
    }
    fn last(&self) -> RunRecord {
        self.app.history().unwrap().pop().unwrap()
    }
    fn activation(&self, at: Instant) {
        write_json(
            &self.root.path().join("activation.json"),
            &serde_json::json!({"NotBefore":at}),
        )
        .unwrap();
    }
    fn audit(&self, reason: Signal) -> Result<RecoveryReport> {
        self.app.audit(reason)
    }
}
