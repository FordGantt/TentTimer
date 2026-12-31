use super::*;
use chrono::Local;
use std::collections::HashMap;

pub fn open_history(ctx: &mut Context, style: Style, dir: &Path) {
    let history = History::new(style, dir);
    ctx.open(history.spec(), history);
}
pub(super) fn show_result(ctx: &mut Context, style: Style, run: AutomationRun, preset: WakePreset) {
    let result = Results {
        style,
        run,
        preset,
        scroll: Scroll::default(),
    };
    ctx.open(result.spec(), result);
}

pub(super) fn schedule_name(l: &Locale, schedule: &Schedule) -> String {
    if schedule.use_action_name || schedule.name.trim().is_empty() {
        l.t(&format!("{:?}", schedule.action))
    } else {
        schedule.name.clone()
    }
}

fn short(id: Uuid) -> String {
    format!("#{}", &id.simple().to_string()[..8])
}
fn status(l: &Locale, run: &AutomationRun) -> String {
    l.t(&format!("State.{}", run.status.as_str()))
}
fn summary(l: &Locale, run: &AutomationRun) -> String {
    let started = run
        .started
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let mode = l.t(&format!("Mode.{}", run.mode.as_str()));
    format!("{started}  ·  {mode}  ·  {}", status(l, run))
}

// tt-ui deliberately skips caching DirectWrite layouts larger than 4 KiB.
// Split only between events, remeasure on width changes and paint visible blocks.
#[derive(Default)]
struct ExpandedLog {
    blocks: Vec<(String, f32)>,
    width: f32,
    height: f32,
}

impl ExpandedLog {
    fn new(events: &[StepReport], l: &Locale) -> Self {
        let mut log = Self::default();
        let mut text = String::new();
        for event in events {
            let at = event.at.with_timezone(&Local);
            let time = at.format("%H:%M:%S");
            let prefix = if let Some(k) = event.kind {
                let name = l.t(&format!("Step.{}", k.as_str()));
                format!("{} · ", l.format("Adv.Plan", &[&event.number, &name]))
            } else {
                String::new()
            };
            let line = format!("{time}   {prefix}{}", l.get(&event.message));
            if !text.is_empty() && text.len() + line.len() + 1 > 2048 {
                log.blocks.push((std::mem::take(&mut text), 0.));
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&line);
        }
        if !text.is_empty() {
            log.blocks.push((text, 0.));
        }
        log
    }

    fn measure(&mut self, ui: &Ui, width: f32) -> f32 {
        if self.width != width {
            self.width = width;
            self.height = 0.;
            for (text, h) in &mut self.blocks {
                *h = ui.measure(text, 13., width).1.ceil();
                self.height += *h;
            }
        }
        self.height + 3. + 14. // text overhang and bottom padding
    }

    fn draw(&self, ui: &mut Ui, area: Rect, viewport: Rect) {
        let mut details = area.pad(16., 0.);
        ui.rule(details.x, details.y - 5., details.w);
        for (text, h) in &self.blocks {
            if details.y >= viewport.bottom() {
                break;
            }
            if details.y + h > viewport.y {
                ui.wrap(details.top(*h + 3.), text, 13., ui.p.muted);
            }
            details.y += h;
        }
    }
}

struct Entry {
    id: Uuid,
    label: String,
    summary: String,
    details: Vec<StepReport>,
    expanded: Option<ExpandedLog>,
}
impl Entry {
    fn new(
        l: &Locale,
        run: AutomationRun,
        presets: &HashMap<Uuid, String>,
        schedules: &HashMap<Uuid, String>,
    ) -> Self {
        let mut label = presets
            .get(&run.preset_id)
            .cloned()
            .unwrap_or_else(|| short(run.preset_id));
        if let Some(id) = run.schedule_id {
            let schedule = schedules.get(&id).cloned().unwrap_or_else(|| short(id));
            label.push_str(" · ");
            label.push_str(&schedule);
        }
        let summary = summary(l, &run);
        // Retired event codes and unknown strings from imported journals stay hidden.
        let details = run
            .events
            .into_iter()
            .filter(|e| l.has(&e.message))
            .collect();
        Self {
            id: run.id,
            label,
            summary,
            details,
            expanded: None,
        }
    }
    fn toggle(&mut self, l: &Locale) {
        self.expanded = (self.expanded.is_none() && !self.details.is_empty())
            .then(|| ExpandedLog::new(&self.details, l));
    }
}

struct Clear;

struct History {
    style: Style,
    dir: PathBuf,
    entries: Vec<Entry>,
    scroll: Scroll,
    error: String,
}
impl History {
    fn new(style: Style, dir: &Path) -> Self {
        Self {
            style,
            dir: dir.into(),
            entries: Vec::new(),
            scroll: Scroll::default(),
            error: String::new(),
        }
    }
    fn spec(&self) -> WindowSpec {
        WindowSpec::new(self.style.lang.t("Adv.Log"), 680., 640.).min(350., 355.)
    }
    fn load(&mut self) -> Result<()> {
        let l = &self.style.lang;
        let runs = AutomationJournal::new(&self.dir).read()?;
        // Resolve names at display time. A lost, locked or unreadable preset
        // file must not make the independent history inaccessible.
        let presets = AutomationStore::new(&self.dir)
            .load()
            .unwrap_or_default()
            .presets
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let schedules = scheduler(&self.dir)
            .and_then(|s| s.all())
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.id, schedule_name(l, &s)))
            .collect();
        self.entries = runs
            .into_iter()
            .map(|run| Entry::new(l, run, &presets, &schedules))
            .collect();
        self.error.clear();
        Ok(())
    }
    fn handle(&mut self, ctx: &mut Context, e: Event) -> Result<()> {
        if self.scroll.event(&e) {
            return Ok(());
        }
        match e {
            Event::Opened => self.load()?,
            Event::Click(id) if id == "ClearAutomationLog" && !self.entries.is_empty() => {
                confirm(
                    ctx,
                    &self.style,
                    "Adv.ClearLog",
                    self.style.lang.t("Adv.ClearAsk"),
                    "Clear",
                    true,
                    Clear,
                );
            }
            Event::Click(id) if id == "HistoryClose" => ctx.request_close(),
            Event::Click(id) => {
                if let Some(uuid) = id
                    .strip_prefix("RunDetails")
                    .and_then(|s| Uuid::parse_str(s).ok())
                    && let Some(entry) = self.entries.iter_mut().find(|e| e.id == uuid)
                {
                    entry.toggle(&self.style.lang);
                }
            }
            Event::Key(k) if k.code == 27 => ctx.request_close(),
            Event::Message(msg) if msg.is::<Clear>() => {
                if AutomationJournal::new(&self.dir).clear()? {
                    self.scroll.offset = 0.;
                    self.load()?;
                } else {
                    self.error = self.style.lang.t("Adv.InUse");
                }
            }
            _ => {}
        }
        Ok(())
    }
}
impl View for History {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        let Page { body, footer } = Page::draw(ui, &ui.t("Adv.Log"), false, &self.error);
        let close = button_width(ui, &ui.t("Close"), false).min(footer.w / 3.);
        let style = if self.entries.is_empty() {
            Button::Disabled
        } else {
            Button::Danger
        };
        let action = footer.cut(close + GAP);
        let clear = if button_width(ui, &ui.t("Adv.ClearLog"), false) <= action.w {
            "Adv.ClearLog"
        } else {
            "Clear"
        };
        button(ui, action, "ClearAutomationLog", clear, "", style);
        button(
            ui,
            footer.end(close),
            "HistoryClose",
            "Close",
            "",
            Button::Plain,
        );
        let tip = ui.t("Adv.LogTip");
        let h = ui.paragraph(body, &tip, 13., ui.p.muted) + 14.;
        let viewport = body.shift(0., h).top(body.h - h);
        if self.entries.is_empty() {
            ui.text(
                viewport.top(38.),
                ui.t("Adv.NoLog"),
                15.,
                ui.p.ink,
                600,
                Align::Start,
            );
            return;
        }
        let w = Scroll::content(viewport).w;
        let heights: Vec<_> = self
            .entries
            .iter_mut()
            .map(|entry| {
                let cap = lines(ui, &entry.summary, w - 100., 13.) + 54.;
                let extra = entry
                    .expanded
                    .as_mut()
                    .map_or(0., |log| log.measure(ui, w - 32.));
                (cap, extra)
            })
            .collect();
        let total: f32 = heights.iter().map(|(a, b)| a + b + 10.).sum();
        let mut row = self.scroll.begin(ui, viewport, total, None);
        for (entry, (heading_h, extra)) in self.entries.iter().zip(heights) {
            let area = row.top(heading_h + extra);
            row.y = area.bottom() + 10.;
            if viewport.intersect(area).empty() {
                continue;
            }
            card(ui, area, false);
            let head = area.top(heading_h);
            let inner = head.pad(14., 12.);
            ui.icon(inner.left(26.).mid(20., 20.), "History", ui.p.primary);
            let caption = inner.skip(36.).cut(36.);
            ui.text(
                caption.top(22.),
                &entry.label,
                15.,
                ui.p.ink,
                600,
                Align::Start,
            );
            ui.wrap(
                caption.shift(0., 27.).top(caption.h - 27.),
                &entry.summary,
                13.,
                ui.p.muted,
            );
            let id = format!("RunDetails{}", entry.id.simple());
            if !entry.details.is_empty() {
                ui.hit(&id, head);
                ui.state(&id, head, 17.);
                ui.icon(
                    inner.end(24.).mid(18., 18.),
                    if entry.expanded.is_some() {
                        "Up"
                    } else {
                        "Down"
                    },
                    ui.p.muted,
                );
            } else {
                ui.cover(&id, head);
            }
            ui.tip(&id, format!("{} · {}", entry.label, entry.summary));
            if let Some(log) = &entry.expanded {
                log.draw(ui, area.last(extra), viewport);
            }
        }
        self.scroll.end(ui);
    }
    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        if let Err(e) = self.handle(ctx, event) {
            self.error = reason(&self.style.lang, &e, "Adv.SaveFailed");
        }
        Ok(())
    }
}

/// Full targets are only available in the transient results, from the draft
/// that the user chose to preview or play. They are never copied to the journal.
struct Results {
    style: Style,
    run: AutomationRun,
    preset: WakePreset,
    scroll: Scroll,
}
impl Results {
    fn spec(&self) -> WindowSpec {
        WindowSpec::new(status(&self.style.lang, &self.run), 640., 530.).min(350., 350.)
    }
    fn step(&self, entry: &StepReport) -> Option<&AutomationStep> {
        self.preset.steps.get(entry.number.checked_sub(1)?)
    }
}
impl View for Results {
    fn style(&self) -> Style {
        self.style.clone()
    }
    fn draw(&mut self, ui: &mut Ui) {
        let Page { body, footer } = Page::draw(ui, &status(&ui.l, &self.run), false, "");
        let width = button_width(ui, &ui.t("Close"), false).min(footer.w);
        button(
            ui,
            footer.end(width),
            "ResultsClose",
            "Close",
            "",
            Button::Primary,
        );
        let width = Scroll::content(body).w;
        let hint = if self.run.mode == RunMode::Preview {
            ui.t("Adv.PreviewHint")
        } else if self.run.simulation {
            ui.t("Adv.Dry")
        } else {
            String::new()
        };
        let hint_h = if hint.is_empty() {
            0.
        } else {
            lines(ui, &hint, width, 13.) + 10.
        };
        let rows: Vec<_> = self
            .run
            .events
            .iter()
            .filter(|e| e.message != "StepStarted" && ui.l.has(&e.message))
            .map(|entry| {
                let message = ui.t(&entry.message);
                let mut h = 28. + lines(ui, &message, width - 28., 13.);
                let details = self.step(entry).map(|step| {
                    let title = ui.fmt("Adv.Plan", &[&entry.number, &step_label(&ui.l, step)]);
                    let description = describe(&ui.l, step);
                    let text_h = lines(ui, &description, width - 28., 14.);
                    h += 30. + text_h;
                    (title, description, text_h)
                });
                (message, details, h)
            })
            .collect();
        let total = rows.iter().map(|(_, _, h)| h + 9.).sum::<f32>() + hint_h;
        let mut row = self.scroll.begin(ui, body, total, None);
        if !hint.is_empty() {
            ui.wrap(row.top(hint_h - 10.), hint, 13., ui.p.muted);
            row.y += hint_h;
        }
        for (message, details, h) in rows {
            let area = row.top(h);
            row.y = area.bottom() + 9.;
            if body.intersect(area).empty() {
                continue;
            }
            card(ui, area, false);
            let mut text = area.inset(14.);
            if let Some((title, description, text_h)) = details {
                ui.text(text.top(20.), title, 14., ui.p.ink, 600, Align::Start);
                ui.wrap(text.shift(0., 25.).top(text_h), description, 14., ui.p.ink);
                text = text.last(text.h - text_h - 30.);
            }
            ui.wrap(text, message, 13., ui.p.muted);
        }
        self.scroll.end(ui);
    }
    fn event(&mut self, ctx: &mut Context, e: Event) -> Result<()> {
        if self.scroll.event(&e) {
            return Ok(());
        }
        match e {
            Event::Opened => ctx.focus("ResultsClose"),
            Event::Click(id) if id == "ResultsClose" => ctx.request_close(),
            Event::Key(k) if k.code == 27 => ctx.request_close(),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;

    #[test]
    fn history_uses_only_current_names_or_short_ids_and_recognized_codes() {
        let preset = sample();
        let mut run = run(&preset);
        let schedule = Uuid::new_v4();
        run.schedule_id = Some(schedule);
        run.events[0].message = "retired event".into();
        let lang = Locale::new("en");
        let mut row = Entry::new(&lang, run.clone(), &HashMap::new(), &HashMap::new());
        assert_eq!(
            row.label,
            format!("{} · {}", short(preset.id), short(schedule))
        );
        row.toggle(&lang);
        let text = &row.expanded.as_ref().unwrap().blocks[0].0;
        assert!(text.contains(lang.get("SimulatedStep")));
        assert!(!text.contains("retired event"));
        assert!(!text.contains("github"));
        row.toggle(&lang);
        assert!(row.expanded.is_none());
        let row = Entry::new(
            &lang,
            run,
            &HashMap::from([(preset.id, "Today".into())]),
            &HashMap::from([(schedule, "Morning".into())]),
        );
        assert_eq!(row.label, "Today · Morning");
    }

    #[test]
    fn long_history_scrolls_and_reflows_without_losing_the_tail() {
        let fixture = sample();
        let mut history = History::new(style(), Path::new(""));
        let mut spec = history.spec();
        for count in [400, 3072] {
            let mut log = run(&fixture);
            log.events = log.events.iter().cycle().take(count).cloned().collect();
            for (i, event) in log.events.iter_mut().enumerate() {
                event.number = i / 2 % 200 + 1;
                event.at += chrono::TimeDelta::seconds(i as i64);
            }
            let last = log
                .events
                .last()
                .unwrap()
                .at
                .with_timezone(&Local)
                .format("%H:%M:%S")
                .to_string();
            let mut row = Entry::new(&history.style.lang, log, &HashMap::new(), &HashMap::new());
            row.toggle(&history.style.lang);
            history.entries = vec![row];
            for width in [680., 350.] {
                spec.w = width;
                history.scroll.offset = 0.;
                check(&spec, &mut history);
                let expanded = history.entries[0].expanded.as_ref().unwrap();
                assert!(expanded.blocks.len() > 1);
                assert!(
                    expanded
                        .blocks
                        .iter()
                        .all(|(t, h)| t.len() <= 2048 && *h > 0.)
                );
                assert_eq!(
                    expanded
                        .blocks
                        .iter()
                        .map(|(t, _)| t.lines().count())
                        .sum::<usize>(),
                    count
                );
                assert!(expanded.blocks.last().unwrap().0.contains(&last));
                for _ in 0..12 {
                    history.scroll.scroll_by(56.);
                    check(&spec, &mut history);
                }
                history.scroll.scroll_by(f32::MAX);
                check(&spec, &mut history);
                assert!(history.scroll.offset > 5000.);
                if count == 3072 && width == 350. {
                    preview("history-end", &spec, &mut history, 144);
                }
            }
        }
    }

    #[test]
    fn history_and_results_use_different_information() {
        let preset = sample();
        let run = run(&preset);
        let mut history = History::new(style(), Path::new(""));
        let mut row = Entry::new(
            &history.style.lang,
            run.clone(),
            &HashMap::from([(preset.id, preset.name.clone())]),
            &HashMap::new(),
        );
        row.toggle(&history.style.lang);
        history.entries.push(row);
        let mut other = run.clone();
        other.id = Uuid::new_v4();
        other.status = RunStatus::Partial;
        other.mode = RunMode::Scheduled;
        other.schedule_id = Some(Uuid::new_v4());
        history.entries.push(Entry::new(
            &history.style.lang,
            other,
            &HashMap::new(),
            &HashMap::new(),
        ));
        let mut spec = history.spec();
        preview("preset-history", &spec, &mut history, 96);
        let action = format!("RunDetails{}", run.id.simple());
        assert!(has(&check(&spec, &mut history), &action));
        let mut result = Results {
            style: style(),
            run,
            preset,
            scroll: Scroll::default(),
        };
        assert!(
            describe(
                &result.style.lang,
                result.step(&result.run.events[0]).unwrap()
            )
            .contains("github")
        );
        let mut detail = result.spec();
        preview("preset-results", &detail, &mut result, 96);
        spec.w = 350.;
        spec.h = 355.;
        detail.w = 350.;
        detail.h = 350.;
        for &(language, _, _) in &LANGUAGES[1..] {
            history.style.lang = Locale::new(language);
            result.style.lang = Locale::new(language);
            assert!(has(&check(&spec, &mut history), "ClearAutomationLog"));
            assert!(has(&check(&detail, &mut result), "ResultsClose"));
        }
    }
}
