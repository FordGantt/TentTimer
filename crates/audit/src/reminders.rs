//! Reconfigure the tray's session listener on preference changes. A locked
//! desktop suspends delivery until a session event, never a polling loop.
use crate::{Audit, archive::Archive, history::Popup, model::*};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tt_scheduler::{
    DesktopState, Instant, SessionEvent, SessionWatch, desktop_state, last_sign_in, watch_session,
};
use tt_ui::{Context, Messenger, Style};
use uuid::Uuid;

const SETTLE: Duration = Duration::from_millis(900);
const ATTEMPTS: u32 = 4;

enum Signal {
    Changed(ShutdownAuditOptions),
    Session(SessionEvent),
    Retry(Trigger),
    Visible(Trigger, Uuid, Messenger),
    Closed(Uuid),
    Stop,
}

pub(crate) struct Dismiss;

struct Control {
    tx: mpsc::Sender<Signal>,
    alive: AtomicBool,
}

#[derive(Default)]
pub(crate) struct Hub {
    clients: Mutex<Vec<Weak<Subscription>>>,
}
impl Hub {
    pub(crate) fn changed(&self) {
        let mut clients = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|weak| {
            let Some(subscription) = weak.upgrade() else {
                return false;
            };
            if subscription.refresh(false).is_err() {
                tt_store::log(&subscription.dir, "Shutdown reminder unavailable");
            }
            true
        });
    }
}

pub struct AuditMessage {
    pub(crate) record: Arc<ShutdownLog>,
    trigger: Trigger,
    endpoint: Weak<Control>,
}

impl AuditMessage {
    fn active(&self) -> Option<Arc<Control>> {
        self.endpoint
            .upgrade()
            .filter(|c| c.alive.load(Ordering::Acquire))
    }

    fn ready(&self) -> bool {
        let Some(control) = self.active() else {
            return false;
        };
        if desktop_state() == DesktopState::Ready {
            return true;
        }
        let _ = control.tx.send(Signal::Retry(self.trigger));
        false
    }

    pub(crate) fn opened(&self, audit: &Audit, sender: Messenger) -> bool {
        if audit.isolated || !self.ready() {
            return false;
        }
        match audit.archive.mark_presented(self.trigger, &self.record) {
            Ok(true) => self.active().is_some_and(|control| {
                control
                    .tx
                    .send(Signal::Visible(self.trigger, self.record.id, sender))
                    .is_ok()
            }),
            Ok(false) => false,
            Err(_) => {
                tt_store::log(&audit.dir, "Shutdown reminder unavailable");
                false
            }
        }
    }

    pub(crate) fn closed(&self) {
        if let Some(control) = self.active() {
            let _ = control.tx.send(Signal::Closed(self.record.id));
        }
    }

    #[cfg(test)]
    pub(crate) fn example(record: Arc<ShutdownLog>) -> Self {
        Self {
            record,
            trigger: Trigger::Resume,
            endpoint: Weak::new(),
        }
    }
}

/// The default profile needs no reminder thread, channel or session
/// listener. Retain only this weakly subscribed endpoint until the user
/// opts in. Runtime opt-in never replays the current sign-in.
#[must_use]
pub struct ReminderGuard {
    _subscription: Option<Arc<Subscription>>,
}

struct Subscription {
    archive: Archive,
    tray: Messenger,
    dir: PathBuf,
    worker: Mutex<Option<Running>>,
}

struct Running {
    watching: bool,
    control: Arc<Control>,
    join: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.control.alive.store(false, Ordering::Release);
        let _ = self.control.tx.send(Signal::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Subscription {
    fn refresh(&self, startup: bool) -> Result<()> {
        let mut slot = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        let options = self.archive.options().unwrap_or_else(|_| {
            tt_store::log(&self.dir, "Shutdown reminder unavailable");
            ShutdownAuditOptions::default()
        });
        let running = slot
            .as_ref()
            .filter(|r| r.watching && r.join.as_ref().is_some_and(|j| !j.is_finished()));
        let watch = options.allows(Trigger::Resume)
            || (options.allows(Trigger::SignIn) && (startup || running.is_some()));
        // Detection alone needs a single startup retention pass. Preference
        // writes already perform retention, so no worker is needed then.
        if !(watch || startup && options.detect) {
            slot.take();
            return Ok(());
        }
        if let Some(running) = running
            && running
                .control
                .tx
                .send(Signal::Changed(options.clone()))
                .is_ok()
        {
            return Ok(());
        }
        slot.take();
        let (tx, rx) = mpsc::channel();
        let control = Arc::new(Control {
            tx,
            alive: AtomicBool::new(true),
        });
        let worker = Worker {
            tray: self.tray.clone(),
            archive: self.archive.clone(),
            dir: self.dir.clone(),
            control: control.clone(),
            state: State::default(),
            listener: None,
            visible: None,
        };
        let join = thread::Builder::new()
            .name("shutdown-reminders".into())
            .spawn(move || worker.run(rx, options, startup))?;
        *slot = Some(Running {
            watching: watch,
            control,
            join: Some(join),
        });
        Ok(())
    }
}

impl Audit {
    pub fn attach(&self, tray: Messenger) -> Result<ReminderGuard> {
        if self.isolated {
            return Ok(ReminderGuard {
                _subscription: None,
            });
        }
        let subscription = Arc::new(Subscription {
            tray,
            archive: self.archive.clone(),
            dir: self.dir.clone(),
            worker: Mutex::default(),
        });
        self.hub
            .clients
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::downgrade(&subscription));
        subscription.refresh(true)?;
        Ok(ReminderGuard {
            _subscription: Some(subscription),
        })
    }

    pub fn handle(&self, ctx: &mut Context, message: &AuditMessage, style: Style) -> Result<()> {
        if self.isolated || !message.ready() {
            return Ok(());
        }
        let popup = Popup::new(
            self.clone(),
            AuditMessage {
                record: message.record.clone(),
                trigger: message.trigger,
                endpoint: message.endpoint.clone(),
            },
            style,
        );
        ctx.open(popup.spec(), popup);
        Ok(())
    }
}

#[derive(Default)]
struct State {
    options: ShutdownAuditOptions,
    pending: Option<Trigger>,
    next: Option<u32>,
}

impl State {
    fn configure(&mut self, options: ShutdownAuditOptions, startup: bool) {
        if startup && options.allows(Trigger::SignIn) {
            self.pending = Some(Trigger::SignIn);
        }
        self.pending = self.pending.filter(|&t| options.allows(t));
        self.options = options;
        self.schedule();
    }

    fn schedule(&mut self) {
        self.next = self.pending.map(|_| 1);
    }

    fn watching(&self) -> bool {
        self.options.allows(Trigger::Resume) || self.pending.is_some()
    }

    fn session(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Resume if self.options.allows(Trigger::Resume) => {
                self.pending = Some(Trigger::Resume)
            }
            SessionEvent::DesktopAvailable => {}
            _ => return,
        }
        self.schedule();
    }

    fn delay(&self) -> Option<Duration> {
        self.next.map(|n| SETTLE * n)
    }

    fn probe(&mut self, desktop: DesktopState, signed_in: Option<Instant>) -> Option<Trigger> {
        let which = self.pending?;
        let n = self.next.take()?;
        match desktop {
            DesktopState::Locked | DesktopState::LoggedOut => {}
            DesktopState::Ready if which == Trigger::Resume || signed_in.is_some() => {
                return Some(which);
            }
            _ => self.next = (n < ATTEMPTS).then_some(n + 1),
        }
        None
    }
}

struct Worker {
    tray: Messenger,
    archive: Archive,
    dir: PathBuf,
    control: Arc<Control>,
    state: State,
    listener: Option<SessionWatch>,
    visible: Option<(Trigger, Uuid, Messenger)>,
}

impl Worker {
    fn run(mut self, rx: mpsc::Receiver<Signal>, options: ShutdownAuditOptions, startup: bool) {
        self.configure(options, startup);
        if startup && self.state.options.detect && self.archive.prune().is_err() {
            self.report()
        }
        if !self.state.watching() {
            return;
        }
        while self.control.alive.load(Ordering::Acquire) {
            let next = if let Some(delay) = self.state.delay() {
                match rx.recv_timeout(delay) {
                    Ok(signal) => signal,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if self.check().is_err() {
                            self.report()
                        }
                        self.subscribe();
                        continue;
                    }
                    Err(_) => break,
                }
            } else {
                let Ok(signal) = rx.recv() else { break };
                signal
            };
            match next {
                Signal::Stop => break,
                Signal::Changed(options) => self.configure(options, false),
                Signal::Session(event) => self.state.session(event),
                Signal::Retry(trigger) => {
                    if self.state.options.allows(trigger) {
                        self.state.pending = Some(trigger);
                        self.state.schedule();
                        self.subscribe();
                    }
                }
                Signal::Visible(trigger, id, messenger) => {
                    self.dismiss();
                    self.visible = Some((trigger, id, messenger));
                    if !self.state.options.allows(trigger) {
                        self.dismiss()
                    }
                }
                Signal::Closed(id) => {
                    if self
                        .visible
                        .as_ref()
                        .is_some_and(|(_, shown, _)| *shown == id)
                    {
                        self.visible = None;
                    }
                }
            }
        }
        self.dismiss();
    }

    fn configure(&mut self, options: ShutdownAuditOptions, startup: bool) {
        if self
            .visible
            .as_ref()
            .is_some_and(|(t, _, _)| !options.allows(*t))
        {
            self.dismiss()
        }
        self.state.configure(options, startup);
        self.subscribe();
    }

    fn subscribe(&mut self) {
        if !self.state.watching() {
            self.listener = None;
        } else if self.listener.is_none() {
            let tx = self.control.tx.clone();
            match watch_session(move |signal| {
                let _ = tx.send(Signal::Session(signal));
            }) {
                Ok(listener) => self.listener = Some(listener),
                Err(_) => self.report(),
            }
        }
    }

    fn dismiss(&mut self) {
        if let Some((_, _, sender)) = self.visible.take() {
            sender.send(Dismiss);
        }
    }

    fn report(&self) {
        tt_store::log(&self.dir, "Shutdown reminder unavailable");
    }

    fn check(&mut self) -> Result<()> {
        let desktop = desktop_state();
        let signed_in =
            if desktop == DesktopState::Ready && self.state.pending == Some(Trigger::SignIn) {
                last_sign_in()
            } else {
                None
            };
        let Some(trigger) = self.state.probe(desktop, signed_in) else {
            return Ok(());
        };
        let candidate = self.archive.candidate(trigger, signed_in)?;
        if desktop_state() != DesktopState::Ready {
            return Ok(());
        }
        self.state.pending = None;
        if let Some(log) = candidate
            && !self
                .visible
                .as_ref()
                .is_some_and(|(_, id, _)| *id == log.id)
        {
            self.tray.send(AuditMessage {
                record: Arc::new(log),
                trigger,
                endpoint: Arc::downgrade(&self.control),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{enabled, now};

    #[test]
    fn login_waits_for_a_ready_session_and_releases_watch_after_consumption() {
        let mut state = State::default();
        state.configure(
            ShutdownAuditOptions {
                remind_after_resume: false,
                ..enabled()
            },
            true,
        );
        assert_eq!(state.pending, Some(Trigger::SignIn));
        assert!(state.watching());
        assert_eq!(state.probe(DesktopState::Locked, None), None);
        assert_eq!(state.delay(), None);
        state.session(SessionEvent::Resume);
        assert_eq!(state.delay(), None);
        state.session(SessionEvent::DesktopAvailable);
        assert_eq!(state.delay(), Some(SETTLE));
        assert_eq!(state.probe(DesktopState::Ready, None), None);
        assert_eq!(state.delay(), Some(SETTLE * 2));
        assert_eq!(
            state.probe(DesktopState::Ready, Some(now())),
            Some(Trigger::SignIn)
        );
        state.pending = None;
        assert!(!state.watching());
        state.session(SessionEvent::DesktopAvailable);
        assert_eq!(state.delay(), None);
    }

    #[test]
    fn enabling_at_runtime_does_not_replay_an_old_sign_in() {
        let mut state = State::default();
        state.configure(ShutdownAuditOptions::default(), true);
        assert!(!state.watching());
        state.configure(enabled(), false);
        assert!(state.watching());
        assert_eq!(state.pending, None);
        state.session(SessionEvent::DesktopAvailable);
        assert_eq!(state.pending, None);
        state.session(SessionEvent::Resume);
        state.session(SessionEvent::Resume);
        assert_eq!(state.delay(), Some(SETTLE));
        assert_eq!(state.probe(DesktopState::LoggedOut, None), None);
        assert_eq!(state.delay(), None);
        state.session(SessionEvent::DesktopAvailable);
        assert_eq!(
            state.probe(DesktopState::Ready, None),
            Some(Trigger::Resume)
        );
        state.configure(ShutdownAuditOptions::default(), false);
        assert_eq!(state.pending, None);
        assert!(!state.watching());
    }

    #[test]
    fn unavailable_sessions_retry_four_times_then_wait_for_a_signal() {
        let mut state = State::default();
        state.configure(enabled(), true);
        for attempt in 1..=4 {
            assert_eq!(state.delay(), Some(SETTLE * attempt));
            assert_eq!(state.probe(DesktopState::Unavailable, None), None);
        }
        assert_eq!(state.delay(), None);
        state.session(SessionEvent::Resume);
        assert_eq!(state.pending, Some(Trigger::Resume));
        assert_eq!(state.delay(), Some(SETTLE));
    }

    #[test]
    fn default_and_detection_only_preferences_do_not_leave_a_worker() {
        let temp = tempfile::tempdir().unwrap();
        let audit = Audit::new(temp.path());
        let ctx = tt_ui::test_context(&tt_ui::WindowSpec::new("preview", 400., 400.));
        let guard = audit.attach(ctx.sender()).unwrap();
        let subscription = guard._subscription.as_ref().unwrap();
        assert!(subscription.worker.lock().unwrap().is_none());
        let detect = ShutdownAuditOptions {
            detect: true,
            ..Default::default()
        };
        audit.save_options(&detect).unwrap();
        assert!(subscription.worker.lock().unwrap().is_none());
        audit
            .save_options(&ShutdownAuditOptions {
                remind_at_sign_in: true,
                ..detect.clone()
            })
            .unwrap();
        // Runtime opt-in to next sign-in leaves the present session alone.
        assert!(subscription.worker.lock().unwrap().is_none());
        drop(guard);
        audit.save_options(&detect).unwrap();
        assert!(audit.hub.clients.lock().unwrap().is_empty());

        // On a fresh startup retention runs at most once; disabling the
        // feature joins the one-off job and immediately releases its handle.
        let guard = audit.attach(ctx.sender()).unwrap();
        let subscription = guard._subscription.as_ref().unwrap();
        assert!(
            !subscription
                .worker
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .watching
        );
        audit
            .save_options(&ShutdownAuditOptions::default())
            .unwrap();
        assert!(subscription.worker.lock().unwrap().is_none());
    }

    #[test]
    fn isolated_attach_does_not_open_a_session_listener() {
        let temp = tempfile::tempdir().unwrap();
        let audit = Audit::isolated(temp.path());
        audit.save_options(&enabled()).unwrap();
        let ctx = tt_ui::test_context(&tt_ui::WindowSpec::new("preview", 400., 400.));
        let guard = audit.attach(ctx.sender()).unwrap();
        assert!(guard._subscription.is_none());
        assert!(audit.hub.clients.lock().unwrap().is_empty());
    }
}
