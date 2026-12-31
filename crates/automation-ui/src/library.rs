use super::*;
use anyhow::ensure;

mod layout;

pub fn open_presets(ctx: &mut Context, style: Style, dir: &Path, mode: LibraryMode) {
    let library = Library::new(style, dir, mode);
    ctx.open(library.spec(), library);
}

#[derive(Clone)]
struct Draft {
    initial: WakePreset,
    edit: WakePreset,
}
impl Draft {
    fn new(preset: WakePreset) -> Self {
        Self {
            edit: preset.clone(),
            initial: preset,
        }
    }
    fn dirty(&self) -> bool {
        self.initial != self.edit
    }
}

#[derive(Clone, Copy)]
struct Drag {
    start: usize,
    landing: Option<usize>,
    point: Point,
}

enum Approved {
    Discard { close: bool },
    Delete(Uuid),
    Save(Box<WakePreset>, Vec<Schedule>),
    Run(Box<AutomationRequest>),
}

struct Library {
    style: Style,
    dir: PathBuf,
    mode: LibraryMode,
    config: AutomationConfig,
    ready: bool,
    dry_run: bool,
    draft: Option<Draft>,
    error: String,
    scroll: Scroll,
    rows_start: f32,
    row_pitch: f32,
    reveal: Option<usize>,
    dragging: Option<Drag>,
    simulation: Option<StopToken>,
}
impl Drop for Library {
    fn drop(&mut self) {
        if let Some(stop) = &self.simulation {
            stop.cancel();
        }
    }
}

const DRAG_TIMER: usize = 1;
const RECORD_ONCE: usize = 2;

impl Library {
    fn new(style: Style, dir: &Path, mode: LibraryMode) -> Self {
        Self {
            style,
            dir: dir.to_path_buf(),
            mode,
            config: AutomationConfig::default(),
            ready: false,
            dry_run: true,
            draft: None,
            error: String::new(),
            scroll: Scroll::default(),
            rows_start: 0.,
            row_pitch: 1.,
            reveal: None,
            dragging: None,
            simulation: None,
        }
    }
    fn spec(&self) -> WindowSpec {
        WindowSpec::new(self.style.lang.t("Adv.Presets"), 850., 744.).min(355., 360.)
    }
    fn store(&self) -> AutomationStore {
        AutomationStore::new(&self.dir)
    }
    fn choose(&self) -> bool {
        matches!(self.mode, LibraryMode::Choose(_))
    }
    fn selected(&self, id: Uuid) -> bool {
        self.mode == LibraryMode::Choose(Some(id))
    }
    fn can_record(&self) -> bool {
        self.config.options.record_enabled && !isolated_profile()
    }
    fn take_direct_record(&mut self, ctx: &Context) -> bool {
        if self.mode != LibraryMode::Record {
            return false;
        }
        self.mode = LibraryMode::Manage;
        ctx.visible
            && ctx.active
            && self.ready
            && self.draft.is_some()
            && !self.dirty()
            && self.can_record()
    }
    fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::dirty)
    }
    fn reload(&mut self, ctx: &mut Context) -> Result<()> {
        self.draft = None;
        self.ready = false;
        self.refresh(None);
        self.scroll = Scroll::default();
        self.dry_run = simulation(&self.dir)?;
        self.config = self.store().load()?;
        self.ready = true;
        ctx.focus("NewPreset");
        Ok(())
    }
    fn opened(&mut self, ctx: &mut Context) {
        if let Err(error) = self.reload(ctx) {
            self.error = reason(&self.style.lang, &error, "ConfigInvalid");
            return;
        }
        if self.mode == LibraryMode::Record && self.can_record() {
            match self.start_draft(ctx, None) {
                // Event::Opened precedes ShowWindow. Opening a modal picker there
                // would disable this editor before Windows can show it.
                Ok(()) => ctx.after(RECORD_ONCE, 1),
                Err(error) => {
                    self.error = reason(&self.style.lang, &error, "Interaction.Unavailable")
                }
            }
        }
    }
    fn start_draft(&mut self, ctx: &mut Context, id: Option<Uuid>) -> Result<()> {
        ensure!(self.ready, "ConfigInvalid");
        ensure!(
            id.is_some() || self.config.presets.len() < PRESET_LIMIT,
            "TooMany"
        );
        let preset = match id {
            Some(id) => self.preset(id)?.clone(),
            None => WakePreset::default(),
        };
        self.draft = Some(Draft::new(preset));
        self.refresh(None);
        self.scroll = Scroll::default();
        ctx.focus("PresetName");
        Ok(())
    }
    fn preset(&self, id: Uuid) -> Result<&WakePreset> {
        self.config
            .presets
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| anyhow::anyhow!("Adv.Missing"))
    }
    fn current(&self) -> Result<&WakePreset> {
        self.draft
            .as_ref()
            .map(|d| &d.edit)
            .ok_or_else(|| anyhow::anyhow!("Adv.Missing"))
    }
    fn current_mut(&mut self) -> Result<&mut WakePreset> {
        self.draft
            .as_mut()
            .map(|d| &mut d.edit)
            .ok_or_else(|| anyhow::anyhow!("Adv.Missing"))
    }
    fn refresh(&mut self, reveal: Option<usize>) {
        self.dragging = None;
        self.error.clear();
        self.reveal = reveal;
    }
    fn leave(&mut self, ctx: &mut Context, close: bool) -> Result<()> {
        if self.dirty() {
            if close {
                ctx.prevent_close();
            }
            confirm(
                ctx,
                &self.style,
                "Adv.Unsaved",
                self.style.lang.t("Adv.UnsavedBody"),
                "Adv.Drop",
                true,
                Approved::Discard { close },
            );
        } else if close || self.draft.is_none() {
            ctx.request_close();
        } else {
            self.reload(ctx)?;
        }
        Ok(())
    }
    fn links(&self, id: Uuid) -> Result<Vec<Schedule>> {
        let mut linked: Vec<_> = scheduler(&self.dir)?
            .all()?
            .into_iter()
            .filter(|s| s.wake_preset_id == Some(id))
            .collect();
        linked.sort_by_key(|s| s.id);
        Ok(linked)
    }
    fn warn_bound(&mut self, id: Uuid) -> Result<bool> {
        // A new or edited wake schedule may already point at this preset in
        // its unsaved draft. Do not leave it holding a deleted identifier.
        // An existing binding can be the very schedule being edited.
        let count = self.links(id)?.len().max(usize::from(self.selected(id)));
        if count > 0 {
            self.error = self.style.lang.format("Adv.Bound", &[&count]);
        }
        Ok(count > 0)
    }
    fn ask_delete(&mut self, ctx: &mut Context, id: Uuid) -> Result<()> {
        if !self.warn_bound(id)? {
            let body = format!(
                "{} · {}",
                self.preset(id)?.name,
                self.style.lang.get("Adv.DeleteBody")
            );
            confirm(
                ctx,
                &self.style,
                "Adv.DeletePreset",
                body,
                "Delete",
                true,
                Approved::Delete(id),
            );
        }
        Ok(())
    }
    fn delete(&mut self, ctx: &mut Context, id: Uuid) -> Result<()> {
        let _lease = tt_store::lock(&self.dir.join("schedules.json"))?;
        if self.warn_bound(id)? {
            return Ok(());
        }
        let mut next = self.config.clone();
        next.delete(id, 0)?;
        self.config = self.store().save(&next)?;
        ctx.reply(LibraryChanged);
        self.reload(ctx)
    }
    fn save(
        &mut self,
        ctx: &mut Context,
        confirmed: Option<(WakePreset, Vec<Schedule>)>,
    ) -> Result<()> {
        let draft = self.current()?.clone();
        let mut next = self.config.clone();
        next.upsert(draft.clone())?;
        // The schedule file is locked only while inspecting or committing.
        // After a confirmation, compare the entire linked schedule snapshot.
        let _lease = tt_store::lock(&self.dir.join("schedules.json"))?;
        let linked = self.links(draft.id)?;
        if let Some((approved, previous)) = confirmed {
            ensure!(approved == draft && previous == linked, "Changed");
        } else if !linked.is_empty() && self.config.presets != next.presets {
            let l = &self.style.lang;
            let mut lines = vec![
                draft.name.clone(),
                l.format("Adv.BoundEditBody", &[&linked.len()]),
            ];
            for schedule in &linked {
                let name = history::schedule_name(l, schedule);
                lines.push(format!("• {name}  ·  {}", schedule.time.format("%H:%M")));
            }
            confirm(
                ctx,
                &self.style,
                "Adv.BoundEdit",
                lines.join("\n"),
                "Adv.Save",
                false,
                Approved::Save(Box::new(draft), linked),
            );
            return Ok(());
        }
        self.config = self.store().save(&next)?;
        ctx.reply(LibraryChanged);
        if self.choose() {
            ctx.reply(PresetChoice(Some(draft.id)));
            ctx.request_close();
            Ok(())
        } else {
            self.reload(ctx)
        }
    }
    fn edit(&self, ctx: &mut Context, index: Option<usize>, kind: StepKind) -> Result<()> {
        let p = self.current()?;
        let initial = match index {
            Some(i) => p
                .steps
                .get(i)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Changed"))?,
            None => {
                ensure!(p.steps.len() < STEP_LIMIT, "BadCount");
                ensure!(kind != StepKind::Pointer, "InvalidGesture");
                AutomationStep {
                    kind,
                    ..Default::default()
                }
            }
        };
        step::open(
            ctx,
            &self.style,
            index,
            initial,
            self.config.options.wake_authentication,
        );
        Ok(())
    }
    fn saved_step(&mut self, result: step::SavedStep) -> Result<()> {
        let p = self.current_mut()?;
        let index = result.index.unwrap_or(p.steps.len());
        if let Some(i) = result.index {
            ensure!(i < p.steps.len(), "Changed");
            result.step.validate()?;
            p.steps[i] = result.step;
        } else {
            p.append_steps(vec![result.step])?;
        }
        self.refresh(Some(index));
        Ok(())
    }
    fn capture(&self, ctx: &mut Context) -> Result<()> {
        ensure!(self.can_record(), "Adv.NeedRecord");
        let available = STEP_LIMIT.saturating_sub(self.current()?.steps.len());
        ensure!(available >= 2, "BadCount");
        let launch = available >= 3
            && self.config.options.allow_launch
            && !self.dry_run
            && !simulation(&self.dir)?;
        recorder::choose(ctx, self.style.clone(), launch, available);
        Ok(())
    }
    fn request(
        &self,
        mode: RunMode,
        index: Option<usize>,
        dry_run: bool,
    ) -> Result<AutomationRequest> {
        ensure!(mode != RunMode::Scheduled, "InvalidStep");
        let mut preset = self.current()?.clone();
        if let Some(i) = index {
            ensure!(i < preset.steps.len(), "Changed");
            preset.steps = vec![preset.steps[i].clone()];
        }
        preset.name = preset.name.trim().into();
        if preset.name.is_empty() {
            preset.name = self.style.lang.t("Adv.New");
        }
        ensure!(preset.steps.iter().any(|s| s.enabled), "Adv.NeedEnabled");
        preset.validate()?;
        if mode != RunMode::Preview {
            ensure!(!preset.requires_review, "PresetReview");
            ensure!(self.config.options.wake_enabled, "Adv.NeedWake");
        }
        Ok(AutomationRequest {
            preset,
            options: self.config.options,
            mode,
            dry_run,
            schedule_id: None,
            due: None,
            wake: None,
        })
    }
    fn ask_run(&mut self, ctx: &mut Context, mode: RunMode, index: Option<usize>) -> Result<()> {
        let dry_run = self.dry_run || simulation(&self.dir)?;
        let request = self.request(mode, index, dry_run)?;
        if request.simulation() {
            self.begin_run(ctx, request)
        } else {
            confirm(
                ctx,
                &self.style,
                "Adv.Check",
                self.style.lang.t("Adv.RunAsk"),
                "Adv.YesRun",
                false,
                Approved::Run(Box::new(request)),
            );
            Ok(())
        }
    }
    fn begin_run(&mut self, ctx: &mut Context, request: AutomationRequest) -> Result<()> {
        self.error.clear();
        self.simulation = run::open_manual(
            ctx,
            self.style.clone(),
            &self.dir,
            self.config.revision,
            request,
        )?;
        Ok(())
    }
    fn confirmed(&mut self, ctx: &mut Context, action: Approved) -> Result<()> {
        match action {
            Approved::Discard { close } if close => {
                ctx.request_close();
                Ok(())
            }
            Approved::Discard { .. } => self.reload(ctx),
            Approved::Delete(id) => self.delete(ctx, id),
            Approved::Save(preset, links) => self.save(ctx, Some((*preset, links))),
            Approved::Run(request) => self.begin_run(ctx, *request),
        }
    }
    fn message(&mut self, ctx: &mut Context, msg: Box<dyn std::any::Any + Send>) -> Result<()> {
        if msg.is::<Approved>() {
            return self.confirmed(ctx, *msg.downcast::<Approved>().unwrap());
        }
        if msg.is::<step::SavedStep>() {
            return self.saved_step(*msg.downcast::<step::SavedStep>().unwrap());
        }
        if msg.is::<recorder::Choice>() {
            ensure!(self.can_record(), "Adv.NeedRecord");
            let choice = *msg.downcast::<recorder::Choice>().unwrap();
            recorder::record(
                ctx,
                self.style.clone(),
                self.store(),
                self.config.revision,
                choice,
            );
        } else if msg.is::<recorder::Recorded>() {
            let result = *msg.downcast::<recorder::Recorded>().unwrap();
            let additions = result.0?;
            if !additions.is_empty() {
                let index = self.current()?.steps.len();
                self.current_mut()?.append_steps(additions)?;
                self.refresh(Some(index));
            }
        } else if let Ok(result) = msg.downcast::<run::Finished>() {
            self.simulation = None;
            history::show_result(ctx, self.style.clone(), result.result?, result.preset);
        }
        Ok(())
    }

    fn step_action(&mut self, ctx: &mut Context, index: usize, action: &str) -> Result<()> {
        let p = self.current_mut()?;
        let last = p
            .steps
            .len()
            .checked_sub(1)
            .ok_or_else(|| anyhow::anyhow!("Changed"))?;
        ensure!(index <= last, "Changed");
        let reveal = match action {
            "Edit" => return self.edit(ctx, Some(index), StepKind::Launch),
            "Test" => return self.ask_run(ctx, RunMode::Test, Some(index)),
            "Copy" => {
                p.duplicate_step(index)?;
                Some(index + 1)
            }
            "Delete" => {
                p.steps.remove(index);
                last.checked_sub(1).map(|i| i.min(index))
            }
            "Up" if index > 0 => {
                p.move_step(index, index - 1)?;
                Some(index - 1)
            }
            "Down" if index < last => {
                p.move_step(index, index + 1)?;
                Some(index + 1)
            }
            "Enabled" => {
                p.steps[index].enabled ^= true;
                Some(index)
            }
            _ => return Ok(()),
        };
        self.refresh(reveal);
        Ok(())
    }
    fn click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        if !self.ready {
            return Ok(());
        }
        if self.draft.is_none() {
            match id {
                "NewPreset" => return self.start_draft(ctx, None),
                "UnbindPreset" if self.choose() => {
                    ctx.reply(PresetChoice(None));
                    ctx.request_close();
                }
                _ => {
                    for prefix in ["EditPreset", "DeletePreset", "UsePreset"] {
                        if let Some(uuid) = id
                            .strip_prefix(prefix)
                            .and_then(|s| Uuid::parse_str(s).ok())
                        {
                            self.preset(uuid)?;
                            match prefix {
                                "EditPreset" => return self.start_draft(ctx, Some(uuid)),
                                "DeletePreset" => return self.ask_delete(ctx, uuid),
                                "UsePreset" if self.choose() => {
                                    ctx.reply(PresetChoice(Some(uuid)));
                                    ctx.request_close();
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            return Ok(());
        }
        match id {
            "PresetBack" => self.leave(ctx, false),
            "SavePreset" => self.save(ctx, None),
            "AddStep" => self.edit(ctx, None, StepKind::Launch),
            "CaptureActions" => self.capture(ctx),
            "PreviewPreset" => self.ask_run(ctx, RunMode::Preview, None),
            "PlayPreset" => self.ask_run(ctx, RunMode::Play, None),
            _ => {
                if let Some(kind) = id
                    .strip_prefix("Add")
                    .and_then(|suffix| StepKind::ALL.iter().find(|k| k.as_str() == suffix))
                {
                    self.edit(ctx, None, *kind)
                } else if let Some((index, action)) = step_action_id(id) {
                    self.step_action(ctx, index, action)
                } else {
                    Ok(())
                }
            }
        }
    }
    fn track(&mut self, ctx: &mut Context, point: Point, allow_scroll: bool) {
        let Some(drag) = &mut self.dragging else {
            return;
        };
        drag.point = point;
        let rect = self.scroll.viewport;
        let count = self.draft.as_ref().map_or(0, |d| d.edit.steps.len());
        if count == 0 || !rect.contains(point) {
            drag.landing = None;
            return;
        }
        if allow_scroll {
            let dy = if point.y - rect.y < 24. {
                -18.
            } else if rect.bottom() - point.y < 24. {
                18.
            } else {
                0.
            };
            let previous = self.scroll.offset;
            self.scroll.scroll_by(dy);
            if previous != self.scroll.offset {
                ctx.after(DRAG_TIMER, 65);
            }
        }
        let relative = point.y - rect.y + self.scroll.offset - self.rows_start + GAP / 2.;
        drag.landing = Some(((relative / self.row_pitch).floor() as usize).min(count - 1));
    }
    fn drag(&mut self, ctx: &mut Context, id: &str, phase: DragPhase, point: Point) -> Result<()> {
        let Some((start, "Grip")) = step_action_id(id) else {
            return Ok(());
        };
        if phase == DragPhase::Begin {
            ensure!(start < self.current()?.steps.len(), "Changed");
            self.dragging = Some(Drag {
                start,
                landing: Some(start),
                point,
            });
            return Ok(());
        }
        if self.dragging.is_none_or(|d| d.start != start) {
            return Ok(());
        }
        match phase {
            DragPhase::Move => self.track(ctx, point, true),
            DragPhase::Cancel => self.dragging = None,
            DragPhase::End => {
                self.track(ctx, point, false);
                if let Some(to) = self.dragging.take().and_then(|d| d.landing)
                    && start != to
                {
                    self.current_mut()?.move_step(start, to)?;
                    self.refresh(Some(to));
                }
            }
            DragPhase::Begin => {}
        }
        Ok(())
    }
    fn handle(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        if let Some(stop) = &self.simulation {
            match event {
                Event::Close => {
                    stop.cancel();
                    ctx.prevent_close();
                    return Ok(());
                }
                Event::Key(k) if k.code == 27 => {
                    stop.cancel();
                    return Ok(());
                }
                Event::Message(_) | Event::EndSession => {}
                _ => return Ok(()),
            }
        }
        if self.scroll.event(&event) {
            return Ok(());
        }
        match event {
            Event::Opened => self.opened(ctx),
            Event::Close if self.dirty() => self.leave(ctx, true)?,
            Event::Key(k) if k.code == 27 => {
                if self.dragging.take().is_none() {
                    self.leave(ctx, false)?;
                }
            }
            Event::Key(k) if k.shortcut('S') && self.draft.is_some() && self.dragging.is_none() => {
                self.save(ctx, None)?
            }
            Event::Change(id, text) if id == "PresetName" && self.draft.is_some() => {
                self.current_mut()?.name = text;
                self.error.clear();
            }
            Event::Click(id) => self.click(ctx, &id)?,
            Event::Drag(id, phase, _, point) => self.drag(ctx, &id, phase, point)?,
            Event::Timer(RECORD_ONCE) if self.take_direct_record(ctx) => self.capture(ctx)?,
            Event::Timer(DRAG_TIMER) => {
                if let Some(drag) = self.dragging {
                    self.track(ctx, drag.point, true);
                }
            }
            Event::Message(msg) => self.message(ctx, msg)?,
            Event::EndSession => {
                if let Some(token) = &self.simulation {
                    token.cancel();
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn step_action_id(id: &str) -> Option<(usize, &str)> {
    let suffix = id.strip_prefix("Step")?;
    let prefix = suffix.find(|c: char| !c.is_ascii_digit())?;
    Some((suffix[..prefix].parse().ok()?, &suffix[prefix..]))
}
impl View for Library {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        let heading = match &self.draft {
            Some(d) if self.config.presets.iter().any(|p| p.id == d.edit.id) => "Adv.Edit",
            Some(_) => "Adv.New",
            None => "Adv.Presets",
        };
        let page = Page::draw(ui, &ui.t(heading), self.draft.is_some(), &self.error);
        if self.ready {
            if self.draft.is_some() {
                self.editor(ui, page);
            } else {
                self.list(ui, page);
            }
        }
    }
    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        if let Err(e) = self.handle(ctx, event) {
            self.error = reason(&self.style.lang, &e, "Adv.SaveFailed");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
