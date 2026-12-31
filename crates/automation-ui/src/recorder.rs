use super::*;
use anyhow::{anyhow, ensure};
use std::{collections::HashSet, time::Duration};

mod layout;

pub(super) fn choose(ctx: &mut Context, style: Style, allow_launch: bool, available: usize) {
    if isolated_profile() {
        return;
    }
    let picker = Picker::new(style, allow_launch, available);
    ctx.open(picker.spec(), picker);
}
pub(super) fn record(
    ctx: &mut Context,
    style: Style,
    store: AutomationStore,
    revision: Uuid,
    choice: Choice,
) {
    if isolated_profile() {
        return;
    }
    let toolbar = Toolbar::new(style, store, revision, choice);
    ctx.open(toolbar.spec(), toolbar);
}

pub(super) struct Choice {
    selected: Vec<RecorderApplication>,
    launch: Option<LaunchIdentity>,
    minutes: u32,
    available: usize,
}
pub(super) struct Recorded(pub Result<Vec<AutomationStep>>);
struct Found(Vec<RecorderApplication>);
struct Authorized(Result<LaunchIdentity>);
const MINUTES: [u32; 3] = [1, 2, 5];

struct Picker {
    style: Style,
    allow_launch: bool,
    available: usize,
    apps: Vec<RecorderApplication>,
    selected: HashSet<u32>,
    launch: Option<LaunchIdentity>,
    minutes: u32,
    loading: bool,
    authorizing: bool,
    scroll: Scroll,
    error: String,
}
impl Picker {
    fn new(style: Style, allow_launch: bool, available: usize) -> Self {
        Self {
            style,
            allow_launch,
            available,
            apps: Vec::new(),
            selected: HashSet::new(),
            launch: None,
            minutes: 2,
            loading: false,
            authorizing: false,
            scroll: Scroll::default(),
            error: String::new(),
        }
    }
    fn spec(&self) -> WindowSpec {
        WindowSpec::new(self.style.lang.t("Interaction.Title"), 610., 700.).min(355., 390.)
    }
    fn clear(&mut self) {
        self.apps.clear();
        self.selected.clear();
        self.error.clear();
        self.scroll.offset = 0.;
    }
    fn refresh(&mut self, ctx: &Context) -> Result<()> {
        if self.loading {
            return Ok(());
        }
        self.clear();
        ensure!(!isolated_profile(), "Interaction.Unavailable");
        let tx = ctx.sender();
        std::thread::Builder::new()
            .name("eligible apps".into())
            .spawn(move || {
                tx.send(Found(recorder_applications()));
            })?;
        self.loading = true;
        Ok(())
    }
    fn choose_file(&mut self, ctx: &Context) -> Result<()> {
        if self.authorizing || !self.allow_launch {
            return Ok(());
        }
        ensure!(!isolated_profile(), "Interaction.Unavailable");
        let Some(path) = pick_file(ctx.hwnd, FileKind::Application) else {
            return Ok(());
        };
        self.launch = None;
        self.error.clear();
        let target = path
            .to_str()
            .ok_or_else(|| anyhow!("BadProgram"))?
            .to_owned();
        AutomationStep {
            target: target.clone(),
            ..Default::default()
        }
        .validate()?;
        let tx = ctx.sender();
        std::thread::Builder::new()
            .name("approve recorder app".into())
            .spawn(move || {
                tx.send(Authorized(authorize_launch(&target)));
            })?;
        self.authorizing = true;
        Ok(())
    }
    fn ready(&self) -> bool {
        !self.loading
            && !self.authorizing
            && ((self.allow_launch && self.launch.is_some())
                || self
                    .apps
                    .iter()
                    .any(|a| self.selected.contains(&a.process_id)))
    }
    fn choice(&self) -> Result<Choice> {
        ensure!(
            self.ready() && MINUTES.contains(&self.minutes),
            "Interaction.Select"
        );
        let selected = self
            .apps
            .iter()
            .filter(|a| self.selected.contains(&a.process_id))
            .cloned()
            .collect();
        let launch = if self.allow_launch {
            self.launch.clone()
        } else {
            None
        };
        Ok(Choice {
            selected,
            launch,
            minutes: self.minutes,
            available: self.available,
        })
    }
    fn status(&self) -> String {
        let l = &self.style.lang;
        if !self.error.is_empty() {
            self.error.clone()
        } else if self
            .launch
            .as_ref()
            .is_some_and(|id| id.shared_access_hash.is_some())
        {
            l.t("SharedLaunchWarning")
        } else if !self.ready() {
            l.t("Interaction.Select")
        } else {
            String::new()
        }
    }
    fn click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        match id {
            "CancelRecorder" => ctx.request_close(),
            "RefreshRecorder" => self.refresh(ctx)?,
            "ChooseRecorderExe" => self.choose_file(ctx)?,
            "ForgetLaunch" => {
                self.launch = None;
                self.error.clear();
            }
            "StartRecorder" if self.ready() => {
                ensure!(!isolated_profile(), "Interaction.Unavailable");
                ctx.reply(self.choice()?);
                ctx.request_close();
            }
            _ => {
                if let Some(pid) = id
                    .strip_prefix("RecorderTarget")
                    .and_then(|s| s.parse::<u32>().ok())
                    && self.apps.iter().any(|a| a.process_id == pid)
                {
                    if !self.selected.remove(&pid) {
                        self.selected.insert(pid);
                    }
                    self.error.clear();
                }
                if let Some(n) = id
                    .strip_prefix("RecorderDuration")
                    .and_then(|s| s.parse().ok())
                    && MINUTES.contains(&n)
                {
                    self.minutes = n;
                }
            }
        }
        Ok(())
    }
}
impl View for Picker {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        self.draw_picker(ui);
    }
    fn event(&mut self, ctx: &mut Context, e: Event) -> Result<()> {
        if self.scroll.event(&e) {
            return Ok(());
        }
        let response = match e {
            Event::Opened => self.refresh(ctx),
            Event::Click(id) => self.click(ctx, &id),
            Event::Key(k) if k.code == 27 => {
                ctx.request_close();
                Ok(())
            }
            Event::Message(msg) if msg.is::<Found>() => {
                self.apps = msg.downcast::<Found>().unwrap().0;
                self.loading = false;
                Ok(())
            }
            Event::Message(msg) if msg.is::<Authorized>() => {
                self.authorizing = false;
                let Authorized(result) = *msg.downcast::<Authorized>().unwrap();
                result.map(|identity| self.launch = Some(identity))
            }
            _ => Ok(()),
        };
        if let Err(e) = response {
            self.error = reason(&self.style.lang, &e, "Interaction.Unavailable");
        }
        Ok(())
    }
}

const PULSE: usize = 1;
struct Toolbar {
    style: Style,
    store: AutomationStore,
    revision: Uuid,
    choice: Option<Choice>,
    session: Option<Recorder>,
    status: RecorderStatus,
    painted: bool,
}
impl Toolbar {
    fn new(style: Style, store: AutomationStore, revision: Uuid, choice: Choice) -> Self {
        let status = RecorderStatus {
            state: RecorderState::Waiting,
            remaining: Duration::from_secs(u64::from(choice.minutes) * 60),
            application_name: None,
            count: 0,
            skipped: 0,
            error: None,
        };
        Self {
            style,
            store,
            revision,
            choice: Some(choice),
            session: None,
            status,
            painted: false,
        }
    }
    fn spec(&self) -> WindowSpec {
        let mut spec = WindowSpec::new(
            format!("TentTimer · {}", self.style.lang.get("Interaction.Title")),
            416.,
            158.,
        )
        .fixed()
        .topmost()
        .no_activate();
        spec.tool = true;
        spec
    }
    fn done(&self) -> bool {
        matches!(
            self.status.state,
            RecorderState::Failed | RecorderState::Complete
        )
    }
    fn pulse(&mut self, ctx: &mut Context) -> Result<()> {
        if self.done() {
            return Ok(());
        }
        if !self.painted {
            ctx.after(PULSE, 100);
            return Ok(());
        }
        if let Some(Choice {
            selected,
            launch,
            minutes,
            available,
        }) = self.choice.take()
        {
            ensure!(
                ctx.visible && ctx.hwnd != 0 && !isolated_profile(),
                "Interaction.Unavailable"
            );
            self.session = Some(self.store.start_recording(
                self.revision,
                ctx.hwnd,
                selected,
                minutes,
                launch,
                available,
            )?);
        }
        keep_visible(ctx);
        if let Some(recorder) = self.session.as_mut() {
            self.status = recorder.pulse();
            if !self.done() {
                ctx.after(PULSE, 100);
            }
        }
        Ok(())
    }
    fn pause(&mut self, ctx: &mut Context, toggle: bool) {
        if self.done() {
            return;
        }
        if let Some(recorder) = &mut self.session {
            if toggle && self.status.state == RecorderState::Paused && ctx.visible {
                recorder.resume();
            } else {
                recorder.pause();
            }
            self.status = recorder.pulse();
            if !self.done() {
                ctx.after(PULSE, 100);
            }
        }
    }
    fn discard(&mut self, ctx: &mut Context) {
        ctx.cancel_timer(PULSE);
        self.choice = None;
        self.session = None;
        ctx.request_close();
    }
    fn finish(&mut self, ctx: &mut Context) {
        if let Some(recorder) = self.session.take() {
            ctx.cancel_timer(PULSE);
            let result = recorder.finish();
            ctx.reply(Recorded(result));
            ctx.request_close();
        }
    }
}
impl View for Toolbar {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        self.draw_toolbar(ui);
        self.painted = true;
    }
    fn event(&mut self, ctx: &mut Context, e: Event) -> Result<()> {
        match e {
            Event::Opened => ctx.after(PULSE, 100),
            Event::Timer(PULSE) => {
                if let Err(e) = self.pulse(ctx) {
                    self.session = None;
                    self.choice = None;
                    self.status.state = RecorderState::Failed;
                    self.status.remaining = Duration::ZERO;
                    let code = e.to_string();
                    self.status.error = Some(if self.style.lang.has(&code) {
                        code
                    } else {
                        "Interaction.Unavailable".into()
                    });
                }
            }
            Event::Click(id) if id == "PauseRecorder" => self.pause(ctx, true),
            Event::Click(id) if id == "FinishRecorder" => self.finish(ctx),
            Event::Click(id) if id == "DiscardRecording" => self.discard(ctx),
            Event::Close | Event::EndSession => self.discard(ctx),
            Event::Key(k) if k.code == 27 => self.discard(ctx),
            // The first pulse may also launch a file. Never leave it armed
            // across a hide/show cycle before a session exists to pause.
            Event::Visible(false) if self.choice.is_some() => self.discard(ctx),
            Event::Visible(false) => self.pause(ctx, false),
            Event::Drag(id, DragPhase::Move, start, point) if id == "RecorderGrip" => {
                move_toolbar(ctx, self.style.lang.rtl, start, point)
            }
            Event::Drag(id, DragPhase::End | DragPhase::Cancel, _, _) if id == "RecorderGrip" => {
                keep_visible(ctx)
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
