use super::*;
use anyhow::{anyhow, ensure};
use std::{cell::RefCell, rc::Rc};

/// Called from the scheduler process. Even if the scheduler already disabled
/// the just-completed one-shot, any edit to the original binding cancels work.
pub fn run_scheduled(
    style: Style,
    dir: &Path,
    revision: Uuid,
    request: AutomationRequest,
    schedule: &Schedule,
) -> Result<AutomationRun> {
    ensure!(
        request.is_scheduled()
            && request.schedule_id == Some(schedule.id)
            && schedule.wake_preset_id == Some(request.preset.id)
            && schedule.action == tt_scheduler::PowerAction::Wake,
        "Changed"
    );
    ensure!(request.simulation() || !isolated_profile(), "Disabled");
    let job = Job {
        dir: dir.into(),
        revision,
        request,
        schedule: Some(schedule.clone()),
    };
    if !job.request.needs_panel() {
        return job.run(StopToken::default(), |_| {});
    }
    let slot = Rc::new(RefCell::new(None));
    let panel = Panel::new(style, job, Some(slot.clone()));
    show(panel.spec(), panel)?;
    slot.take().ok_or_else(|| anyhow!("UserStop"))?
}

pub(super) struct Finished {
    pub result: Result<AutomationRun>,
    pub preset: WakePreset,
}
pub(super) fn open_manual(
    ctx: &mut Context,
    style: Style,
    dir: &Path,
    revision: Uuid,
    request: AutomationRequest,
) -> Result<Option<StopToken>> {
    ensure!(!request.is_scheduled(), "Changed");
    ensure!(request.simulation() || !isolated_profile(), "Disabled");
    let job = Job {
        dir: dir.into(),
        revision,
        request,
        schedule: None,
    };
    if job.request.simulation() {
        let stop = StopToken::default();
        let cancel = stop.clone();
        let tx = ctx.sender();
        std::thread::Builder::new()
            .name("preview preset".into())
            .spawn(move || {
                let preset = job.request.preset.clone();
                let result = job.run(cancel, |_| {});
                tx.send(Finished { result, preset });
            })?;
        Ok(Some(stop))
    } else {
        let panel = Panel::new(style, job, None);
        ctx.open(panel.spec(), panel);
        Ok(None)
    }
}

struct Job {
    dir: PathBuf,
    revision: Uuid,
    request: AutomationRequest,
    schedule: Option<Schedule>,
}
impl Job {
    fn run(self, stop: StopToken, report: impl FnMut(&StepReport)) -> Result<AutomationRun> {
        let binding = match self.schedule {
            Some(before) => Some((scheduler(&self.dir)?, before)),
            None => None,
        };
        let still_valid = move || {
            binding.as_ref().is_none_or(|(scheduler, before)| {
                scheduler
                    .find(before.id)
                    .ok()
                    .flatten()
                    .is_some_and(|saved| same_wake_binding(before, &saved))
            })
        };
        AutomationStore::new(&self.dir).run(self.revision, self.request, stop, still_valid, report)
    }
}

const START: usize = 1;
const CLOSE: usize = 2;
struct Complete(Result<AutomationRun>);
type SharedResult = Rc<RefCell<Option<Result<AutomationRun>>>>;

struct Panel {
    style: Style,
    job: Option<Job>,
    preset: WakePreset,
    title: String,
    detail: String,
    stop: StopToken,
    result: Option<Result<AutomationRun>>,
    slot: Option<SharedResult>,
    started: bool,
    painted: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl Panel {
    fn new(style: Style, job: Job, slot: Option<SharedResult>) -> Self {
        let title = style.lang.t("Adv.Live");
        let detail = style.lang.t("Adv.Check");
        Self {
            style,
            title,
            detail,
            preset: job.request.preset.clone(),
            job: Some(job),
            stop: StopToken::default(),
            result: None,
            slot,
            started: false,
            painted: false,
        }
    }
    fn spec(&self) -> WindowSpec {
        let mut spec = WindowSpec::new(
            format!("TentTimer · {}", self.style.lang.get("Adv.Live")),
            420.,
            122.,
        )
        .fixed()
        .topmost()
        .no_activate();
        spec.tool = true;
        spec
    }
    fn start(&mut self, ctx: &mut Context) {
        let Some(job) = self.job.take() else {
            return;
        };
        self.started = true;
        let stop = self.stop.clone();
        let tx = ctx.sender();
        // A paint failure must never result in a run without the stop button.
        if !ctx.visible || !self.painted {
            self.stop();
        }
        let result = std::thread::Builder::new()
            .name("run wake preset".into())
            .spawn(move || {
                let safety = stop.clone();
                let result = job.run(stop, |event| {
                    if !tx.send(event.clone()) {
                        safety.cancel();
                    }
                });
                tx.send(Complete(result));
            });
        if let Err(e) = result {
            self.complete(ctx, Err(e.into()));
        }
    }
    fn progress(&mut self, report: StepReport) {
        if self.result.is_some() || self.stop.is_cancelled() {
            return;
        }
        let l = &self.style.lang;
        if let Some(kind) = report.kind {
            self.title = l.format(
                "Adv.Plan",
                &[&report.number, &l.t(&format!("Step.{}", kind.as_str()))],
            );
        }
        self.detail = l.t(
            if report.kind == Some(StepKind::Focus) && report.message == "StepStarted" {
                "Adv.FocusWait"
            } else {
                &report.message
            },
        );
    }
    fn stop(&mut self) {
        if self.result.is_none() && !self.stop.is_cancelled() {
            self.stop.cancel();
            self.detail = self.style.lang.t("Adv.Stopping");
        }
    }
    fn complete(&mut self, ctx: &mut Context, result: Result<AutomationRun>) {
        let l = &self.style.lang;
        let long = match &result {
            Ok(run) => {
                self.title = l.t(&format!("State.{}", run.status.as_str()));
                self.detail = run
                    .events
                    .last()
                    .map(|e| l.t(&e.message))
                    .unwrap_or_default();
                matches!(run.status, RunStatus::Failed | RunStatus::TimedOut)
            }
            Err(e) => {
                self.title = l.t("State.Failed");
                self.detail = reason(l, e, "Adv.SaveFailed");
                true
            }
        };
        self.result = Some(result);
        ctx.after(CLOSE, if long { 3500 } else { 1000 });
    }
    fn close(&mut self, ctx: &mut Context) {
        if let Some(result) = self.result.take() {
            if let Some(slot) = &self.slot {
                slot.replace(Some(result));
            } else {
                ctx.reply(Finished {
                    result,
                    preset: std::mem::take(&mut self.preset),
                });
            }
            ctx.request_close();
        } else {
            self.stop();
            ctx.prevent_close();
        }
    }
}
impl View for Panel {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        let panel = ui.bounds();
        ui.fill(panel, 0., ui.p.surface);
        let body = panel.pad(14., 6.);
        let stop = ui.t("Adv.Stop");
        let show_icon = button_width(ui, &stop, true) <= 145.;
        let width = button_width(ui, &stop, show_icon).min(body.w * 0.42);
        let info = body.cut(width + 8.);
        ui.icon(info.left(18.).mid(18., 18.), "Grip", ui.p.muted);
        let text = info.skip(26.);
        // Keep Stop and the drag handle stationary while translated step names
        // and instructions change. Long titles can occupy a second line.
        let wrap_title = ui.width(&self.title, 14.) * 1.07 > text.w;
        let mut size = 13.;
        let (heading, height) = loop {
            let heading = if wrap_title {
                lines(ui, &self.title, text.w, size + 1.)
            } else {
                22.
            };
            let height = heading + 4. + lines(ui, &self.detail, text.w, size);
            if height <= text.h || size <= 11.5 {
                break (heading, height.min(text.h));
            }
            size -= 0.5;
        };
        let content = text.mid(text.w, height);
        if wrap_title {
            ui.wrap(content.top(heading), &self.title, size + 1., ui.p.ink);
        } else {
            ui.text(
                content.top(heading),
                &self.title,
                14.,
                ui.p.ink,
                600,
                Align::Start,
            );
        }
        ui.wrap(
            content.last((height - heading - 4.).max(0.)),
            &self.detail,
            size,
            ui.p.muted,
        );
        ui.drag("RunGrip", info, Cursor::Move);
        ui.tip("RunGrip", format!("{}\n{}", self.title, self.detail));
        let style = if self.stop.is_cancelled() || self.result.is_some() {
            Button::Disabled
        } else {
            Button::Danger
        };
        ui.button(
            "EmergencyStop",
            body.end(width).mid(width, BUTTON_H),
            stop,
            if show_icon { "Stop" } else { "" },
            style,
        );
        self.painted = true;
    }
    fn event(&mut self, ctx: &mut Context, e: Event) -> Result<()> {
        match e {
            Event::Opened => ctx.after(START, 60),
            Event::Timer(START) => self.start(ctx),
            Event::Timer(CLOSE) | Event::Close => self.close(ctx),
            Event::EndSession => self.stop(),
            Event::Visible(false) if self.started => self.stop(),
            Event::Click(id) if id == "EmergencyStop" => self.stop(),
            Event::Key(k) if k.code == 27 => self.stop(),
            Event::Drag(id, DragPhase::Move, start, point) if id == "RunGrip" => {
                move_toolbar(ctx, self.style.lang.rtl, start, point)
            }
            Event::Drag(id, DragPhase::End | DragPhase::Cancel, _, _) if id == "RunGrip" => {
                keep_visible(ctx)
            }
            Event::Message(msg) if msg.is::<StepReport>() => {
                self.progress(*msg.downcast::<StepReport>().unwrap())
            }
            Event::Message(msg) if msg.is::<Complete>() => {
                self.complete(ctx, msg.downcast::<Complete>().unwrap().0)
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;

    fn job(dir: &Path) -> Job {
        let request = AutomationRequest {
            preset: sample(),
            options: AutomationOptions {
                wake_enabled: true,
                allow_launch: true,
                ..Default::default()
            },
            mode: RunMode::Preview,
            dry_run: true,
            schedule_id: None,
            due: None,
            wake: None,
        };
        Job {
            dir: dir.into(),
            revision: Uuid::new_v4(),
            request,
            schedule: None,
        }
    }

    #[test]
    fn close_escape_button_and_unexpected_drop_all_cancel() {
        for event in [
            Event::Close,
            Event::Key(Key {
                code: 27,
                ..Default::default()
            }),
            Event::Click("EmergencyStop".into()),
            Event::EndSession,
        ] {
            let mut panel = Panel::new(style(), job(Path::new("")), None);
            let mut ctx = test_context(&panel.spec());
            let token = panel.stop.clone();
            panel.event(&mut ctx, event).unwrap();
            assert!(token.is_cancelled());
            assert_eq!(panel.detail, panel.style.lang.t("Adv.Stopping"));
            panel.progress(run(&sample()).events[0].clone());
            assert_eq!(panel.detail, panel.style.lang.t("Adv.Stopping"));
        }
        let panel = Panel::new(style(), job(Path::new("")), None);
        let token = panel.stop.clone();
        drop(panel);
        assert!(token.is_cancelled());
    }

    #[test]
    fn scheduled_results_are_delivered_only_after_completion() {
        let slot = Rc::new(RefCell::new(None));
        let mut panel = Panel::new(style(), job(Path::new("")), Some(slot.clone()));
        let mut ctx = test_context(&panel.spec());
        panel.close(&mut ctx);
        assert!(slot.borrow().is_none());
        let completed = run(&panel.preset);
        let id = completed.id;
        panel.complete(&mut ctx, Ok(completed));
        assert!(slot.borrow().is_none());
        panel.close(&mut ctx);
        assert_eq!(slot.take().unwrap().unwrap().id, id);
    }

    #[test]
    fn job_preview_uses_real_journal_only_with_synthetic_targets_and_no_dispatch() {
        let tmp = Temp::new();
        let result = job(tmp.path()).run(StopToken::default(), |_| {}).unwrap();
        assert_eq!(result.status, RunStatus::Simulated);
        assert!(result.events.iter().all(|e| e.message == "SimulatedStep"));
        let history = AutomationJournal::new(tmp.path()).read().unwrap();
        assert_eq!(history.len(), 1);
        assert!(history[0].simulation);
        assert_eq!(history[0].id, result.id);
    }

    #[test]
    fn scheduled_callback_keeps_binding_and_deduplicates_simulated_occurrences() {
        let tmp = Temp::new();
        let mut job = job(tmp.path());
        let preset_id = job.request.preset.id;
        let schedule = Schedule {
            action: tt_scheduler::PowerAction::Wake,
            enabled: true,
            wake_preset_id: Some(preset_id),
            ..Default::default()
        };
        let request = &mut job.request;
        request.mode = RunMode::Scheduled;
        request.due = Some(chrono::Local::now().fixed_offset());
        request.schedule_id = Some(schedule.id);
        request.wake = Some(WakeCheck::WokeOnSchedule);
        assert!(request.simulation() && !request.needs_panel());
        let dispatch = |plan: &Schedule| {
            run_scheduled(style(), tmp.path(), job.revision, request.clone(), plan)
        };
        let mut changed = schedule.clone();
        changed.wake_preset_id = Some(Uuid::new_v4());
        assert_eq!(dispatch(&changed).unwrap_err().to_string(), "Changed");
        assert!(
            AutomationJournal::new(tmp.path())
                .read()
                .unwrap()
                .is_empty()
        );
        let completed = dispatch(&schedule).unwrap();
        assert_eq!(completed.status, RunStatus::Simulated);
        assert_eq!(completed.schedule_id, Some(schedule.id));
        assert_eq!(completed.preset_id, preset_id);
        let duplicate = dispatch(&schedule).unwrap();
        assert_eq!(duplicate.status, RunStatus::Skipped);
        assert_eq!(duplicate.events.last().unwrap().message, "Duplicate");
        let log = std::fs::read_to_string(tmp.path().join("tenttimer.log")).unwrap();
        assert!(log.contains(&format!("Wake automation {}: Simulated", schedule.id)));
        assert!(log.contains(&format!("Wake automation {}: Skipped", schedule.id)));
        assert!(!log.contains("https://") && !log.contains(&request.preset.name));
    }

    #[test]
    fn panel_shows_focus_prompt_and_exposes_stop_in_every_language() {
        let mut panel = Panel::new(style(), job(Path::new("")), None);
        let spec = panel.spec();
        assert!(spec.no_activate && spec.tool && spec.topmost && !spec.resize);
        let event = StepReport {
            number: 2,
            kind: Some(StepKind::Focus),
            message: "StepStarted".into(),
            at: chrono::Local::now().fixed_offset(),
        };
        panel.progress(event.clone());
        assert_eq!(panel.detail, panel.style.lang.t("Adv.FocusWait"));
        preview("preset-progress", &spec, &mut panel, 144);
        for &(language, _, _) in &LANGUAGES[1..] {
            panel.style.lang = Locale::new(language);
            panel.progress(event.clone());
            let controls = check(&spec, &mut panel);
            assert!(has(&controls, "EmergencyStop"));
            assert!(has(&controls, "RunGrip"));
            if matches!(language, "ru" | "fr" | "ar" | "hi") {
                preview(&format!("progress-{language}"), &spec, &mut panel, 168);
            }
        }
    }
}
