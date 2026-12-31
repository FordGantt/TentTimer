//! History reads are cancellable and paged. A reminder opens a filter scoped
//! to the exact request, even when a later simulation is already present.
use crate::{
    Audit,
    archive::Archive,
    cards::{Card, Scroll},
    date::{Calendar, date, local},
    model::ShutdownLog,
    reminders::{AuditMessage, Dismiss},
};
use anyhow::Result;
use chrono::NaiveDate;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tt_ui::*;
use uuid::Uuid;

const PAGE_SIZE: usize = 8;
const DEBOUNCE: usize = 0x4720;

impl Audit {
    pub fn open_history(&self, ctx: &mut Context, style: Style, focus: Option<Uuid>) {
        let history = History::new(self.clone(), style, focus);
        ctx.open(history.spec(), history);
    }
}

pub(crate) struct Popup {
    audit: Audit,
    message: AuditMessage,
    style: Style,
    card: Card,
    scroll: Scroll,
    visible: bool,
}
struct HistoryClosed;

impl Popup {
    pub(crate) fn new(audit: Audit, message: AuditMessage, style: Style) -> Self {
        let card = Card::new(message.record.clone(), &style.lang, true, true);
        Self {
            audit,
            message,
            style,
            card,
            scroll: Scroll::default(),
            visible: false,
        }
    }

    pub(crate) fn spec(&self) -> WindowSpec {
        let record = &self.message.record;
        let n = record.snapshot.applications.len().min(5);
        let h = 322. + n as f32 * 53. + if record.snapshot.incomplete { 40. } else { 0. };
        WindowSpec::new(self.style.lang.t("Audit.Last"), 484., h.min(628.))
            .min(340., 260.)
            .modeless()
            .show_inactive()
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        if self.visible {
            self.message.closed()
        }
    }
}

impl View for Popup {
    fn style(&self) -> Style {
        self.style.clone()
    }

    fn draw(&mut self, ui: &mut Ui) {
        let b = ui.bounds().inset(20.);
        let footer = b.last(40.);
        ui.text(
            b.top(34.),
            ui.t("Audit.Last"),
            22.,
            ui.p.ink,
            650,
            Align::Start,
        );
        let view = r(b.x, b.y + 48., b.w, b.h - 102.);
        ui.wheel("list", view);
        ui.clip(view);
        let h = self
            .card
            .draw(ui, view.cut(9.), view.y + 1. - self.scroll.offset)
            + 3.;
        ui.unclip();
        self.scroll.bar(ui, view, h);
        let details = ui.t("Audit.View");
        let width = (ui.width(&details, 14.) + 40.).clamp(120., (b.w - 108.).max(120.));
        ui.button("details", footer.end(width), details, "", Button::Primary);
        ui.button(
            "dismiss",
            footer.cut(width + 8.).end(100.),
            ui.t("Close"),
            "",
            Button::Text,
        );
    }

    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        match event {
            Event::Opened => {
                self.visible = self.message.opened(&self.audit, ctx.sender());
                if !self.visible {
                    ctx.request_close()
                }
            }
            Event::Message(msg) if msg.is::<Dismiss>() || msg.is::<HistoryClosed>() => {
                ctx.request_close()
            }
            Event::Click(id) if id == "details" => {
                self.audit
                    .open_history(ctx, self.style.clone(), Some(self.message.record.id));
            }
            Event::Click(id) if id == "dismiss" => ctx.request_close(),
            Event::Key(key) if key.code == 27 => ctx.request_close(),
            other => self.scroll.event(&other, (ctx.height - 154.).max(40.)),
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Filters {
    text: String,
    day: Option<NaiveDate>,
    focus: Option<Uuid>,
}

struct Page {
    index: usize,
    rows: Vec<Arc<ShutdownLog>>,
    more: bool,
}
impl Filters {
    fn read(&self, archive: &Archive, index: usize, cancelled: &AtomicBool) -> Result<Page> {
        let mut page = Page {
            index,
            rows: Vec::new(),
            more: false,
        };
        let mut skip = index * PAGE_SIZE;
        let stop = || cancelled.load(Ordering::Acquire);
        archive.history(self.day, &self.text, self.focus, stop, |log| {
            if skip != 0 {
                skip -= 1;
            } else if page.rows.len() == PAGE_SIZE {
                page.more = true;
                return false;
            } else {
                page.rows.push(Arc::new(log))
            }
            true
        })?;
        if page.rows.is_empty() && index > 0 && !stop() {
            let matched = index * PAGE_SIZE - skip;
            return self.read(archive, matched.saturating_sub(1) / PAGE_SIZE, cancelled);
        }
        Ok(page)
    }
}

enum Delete {
    One(Arc<ShutdownLog>),
    All,
}

impl Delete {
    fn remove(&self, archive: &Archive) -> Result<()> {
        match self {
            Self::One(record) => archive.delete(record),
            Self::All => archive.clear(),
        }
    }

    fn draw(&self, ui: &mut Ui) {
        ui.modal();
        let all = matches!(self, Self::All);
        let title = ui.t(if all {
            "Audit.ClearAll"
        } else {
            "DeleteHistoryTitle"
        });
        let text = match self {
            Self::All => ui.t("Audit.AllWarning"),
            Self::One(entry) => {
                let target = format!(
                    "{} · {}",
                    ui.t(&format!("{:?}", entry.action)),
                    local(&ui.l, entry.detected_at)
                );
                ui.fmt("DeleteHint", &[&target])
            }
        };
        let width = (ui.w - 68.).min(390.);
        let h = ui.measure(&text, 15., width).1.ceil() + 4.;
        let panel = ui.bounds().mid(width + 44., h + 156.);
        ui.fill(ui.bounds(), 0., 0x63000000);
        ui.fill(panel, 22., ui.p.surface);
        ui.outline(panel, 22., ui.p.outline, 1.);
        let body = panel.inset(22.);
        ui.text(body.top(30.), title, 19., ui.p.ink, 600, Align::Start);
        ui.wrap(body.top(h).shift(0., 42.), text, 15., ui.p.muted);
        let row = body.last(42.);
        let half = (row.w - 10.) / 2.;
        ui.button("keep", row.left(half), ui.t("Cancel"), "", Button::Plain);
        ui.button(
            "confirm",
            row.end(half),
            ui.t(if all { "Clear" } else { "Delete" }),
            "",
            Button::Danger,
        );
    }
}

struct Loaded {
    generation: u64,
    value: Result<Page, ()>,
}
struct Removed(Result<bool, ()>);

struct History {
    style: Style,
    audit: Audit,
    filters: Filters,
    page: usize,
    more: bool,
    cards: Vec<Card>,
    scroll: Scroll,
    loading: bool,
    removing: bool,
    error: bool,
    calendar: Option<Calendar>,
    confirm: Option<Delete>,
    generation: u64,
    cancelled: Arc<AtomicBool>,
}

impl Drop for History {
    fn drop(&mut self) {
        self.cancel()
    }
}

impl History {
    fn new(audit: Audit, style: Style, focus: Option<Uuid>) -> Self {
        Self {
            style,
            audit,
            filters: Filters {
                focus,
                ..Filters::default()
            },
            page: 0,
            more: false,
            cards: Vec::new(),
            scroll: Scroll::default(),
            loading: false,
            removing: false,
            error: false,
            calendar: None,
            confirm: None,
            generation: 0,
            cancelled: Arc::default(),
        }
    }

    fn spec(&self) -> WindowSpec {
        WindowSpec::new(self.style.lang.t("Audit.History"), 730., 660.).min(348., 382.)
    }

    fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.generation = self.generation.wrapping_add(1);
    }

    fn changed(&mut self, ctx: &mut Context) {
        self.cancel();
        self.filters.focus = None;
        self.loading = true;
        ctx.after(DEBOUNCE, 200);
    }

    fn load(&mut self, ctx: &mut Context, index: usize, prune: bool) {
        ctx.cancel_timer(DEBOUNCE);
        self.cancel();
        self.loading = true;
        self.error = false;
        let generation = self.generation;
        self.cancelled = Arc::default();
        let cancelled = self.cancelled.clone();
        let archive = self.audit.archive.clone();
        let filters = self.filters.clone();
        let destination = ctx.sender();
        let job = thread::Builder::new()
            .name("shutdown-history".into())
            .spawn(move || {
                let read = || {
                    if prune {
                        archive.prune()?
                    }
                    filters.read(&archive, index, &cancelled)
                };
                let value = read().map_err(|_| ());
                if !cancelled.load(Ordering::Acquire) {
                    destination.send(Loaded { generation, value });
                }
            });
        if job.is_err() {
            self.error = true;
            self.loading = false;
        }
    }

    fn apply(&mut self, loaded: Loaded) {
        if self.generation != loaded.generation {
            return;
        }
        self.loading = false;
        self.error = loaded.value.is_err();
        if let Ok(page) = loaded.value {
            self.page = page.index;
            self.more = page.more;
            self.cards = page
                .rows
                .into_iter()
                .enumerate()
                .map(|(i, entry)| Card::new(entry, &self.style.lang, false, i == 0))
                .collect();
            self.scroll = Scroll::default();
        }
    }

    fn remove(&mut self, ctx: &mut Context, action: Delete) {
        self.cancel();
        ctx.cancel_timer(DEBOUNCE);
        self.loading = false;
        self.removing = true;
        let archive = self.audit.archive.clone();
        let destination = ctx.sender();
        let job = thread::Builder::new()
            .name("shutdown-history-delete".into())
            .spawn(move || {
                let result = action
                    .remove(&archive)
                    .map(|_| matches!(action, Delete::All))
                    .map_err(|_| ());
                destination.send(Removed(result));
            });
        if job.is_err() {
            self.error = true;
            self.removing = false;
        }
    }

    fn click(&mut self, ctx: &mut Context, id: &str) {
        if self.removing {
            return;
        }
        if let Some(calendar) = &mut self.calendar {
            if matches!(id, "date-close" | "date-dismiss") {
                self.dismiss_calendar(ctx);
            } else if let Some(day) = calendar.click(id) {
                self.set_day(ctx, day);
            }
            return;
        }
        if self.confirm.is_some() {
            match id {
                "keep" => self.confirm = None,
                "confirm" => {
                    if let Some(action) = self.confirm.take() {
                        self.remove(ctx, action)
                    }
                }
                _ => {}
            }
            return;
        }
        match id {
            "reset" => {
                self.filters = Filters::default();
                self.load(ctx, 0, false);
                ctx.focus("app");
            }
            "date" => self.calendar = Some(Calendar::new(&self.style.lang, self.filters.day)),
            _ if self.loading => return,
            "previous" if self.page > 0 => self.load(ctx, self.page - 1, false),
            "next" if self.more => self.load(ctx, self.page + 1, false),
            "clear" if !self.cards.is_empty() => self.confirm = Some(Delete::All),
            _ => {
                for card in &mut self.cards {
                    if id == card.disclosure {
                        card.expanded = !card.expanded;
                    }
                    if id == card.deletion {
                        self.confirm = Some(Delete::One(card.record.clone()));
                    }
                }
            }
        }
        if self.confirm.is_some() {
            ctx.focus("keep")
        }
    }

    fn dismiss_calendar(&mut self, ctx: &mut Context) -> bool {
        if self.calendar.take().is_none() {
            return false;
        }
        ctx.focus("date");
        true
    }

    fn set_day(&mut self, ctx: &mut Context, day: Option<NaiveDate>) {
        self.calendar = None;
        self.filters.day = day;
        self.filters.focus = None;
        self.load(ctx, 0, false);
        ctx.focus("date");
    }

    fn close(&mut self, ctx: &mut Context) {
        self.cancel();
        ctx.cancel_timer(DEBOUNCE);
        ctx.reply(HistoryClosed);
    }

    fn key(&mut self, ctx: &mut Context, key: Key) {
        if key.code == 27 {
            if self.dismiss_calendar(ctx) || self.confirm.take().is_some() {
                return;
            }
            if !self.removing {
                self.close(ctx);
                ctx.request_close();
            }
        } else if let Some(calendar) = &mut self.calendar {
            if let Some(day) = calendar.key(key.code) {
                self.set_day(ctx, day)
            }
        } else if self.confirm.is_none() && !self.removing {
            if key.shortcut('F') || key.shortcut('K') {
                ctx.focus_select_all("app")
            } else if ctx.focused != "app" {
                self.scroll.event(&Event::Key(key), ctx.height - 210.)
            }
        }
    }
}

impl View for History {
    fn style(&self) -> Style {
        self.style.clone()
    }

    fn draw(&mut self, ui: &mut Ui) {
        let margin = if ui.w < 500. { 14. } else { 20. };
        let body = ui.bounds().pad(margin, 16.);
        let p = ui.p;
        let heading = body.top(36.);
        let compact = body.w < 520.;
        let clear = ui.t("Audit.ClearAll");
        let reset = ui.t("Audit.Reset");
        let first = heading.shift(0., 48.).top(40.);
        let ready = !self.loading && !self.removing;
        let allow_clear = ready && !self.cards.is_empty();
        let title = ui.t("Audit.History");
        let actions = if compact {
            first.shift(0., 48.)
        } else {
            heading
        };
        let clear_w = (ui.width(&clear, 14.) + 53.).min(245.);
        let reset_w = (ui.width(&reset, 14.) + 32.).min(195.);
        let icons = compact || clear_w + reset_w + ui.width(&title, 22.) + 35. > body.w;
        let button_space = if icons { 90. } else { clear_w + reset_w + 10. };
        let title_space = if compact {
            heading
        } else {
            heading.cut(button_space + 8.)
        };
        ui.text(title_space, title, 22., p.ink, 650, Align::Start);
        if icons {
            let side = actions.h;
            ui.icon_button(
                "reset",
                actions.end(2. * side + 8.).left(side),
                "Undo",
                reset,
            );
            ui.button(
                "clear",
                actions.end(side),
                "",
                "Delete",
                if allow_clear {
                    Button::Danger
                } else {
                    Button::Disabled
                },
            );
            ui.tip("clear", clear);
        } else {
            ui.button(
                "reset",
                actions.end(button_space).left(reset_w),
                reset,
                "",
                Button::Text,
            );
            ui.button(
                "clear",
                actions.end(clear_w),
                clear,
                "Delete",
                if allow_clear {
                    Button::Danger
                } else {
                    Button::Disabled
                },
            );
        }
        let search = if compact { first } else { first.cut(207.) };
        ui.field_style(
            "app",
            search,
            &self.filters.text,
            &ui.t("Audit.Find"),
            Input::Search,
            14.,
            Align::Start,
            256,
        );
        let day = if compact {
            actions.cut(100.)
        } else {
            first.end(196.)
        };
        let day_label = self
            .filters
            .day
            .map_or_else(|| ui.t("Audit.Date"), |d| date(&ui.l, d, false));
        ui.button(
            "date",
            day,
            day_label,
            "Calendar",
            if self.filters.day.is_some() {
                Button::Tonal
            } else {
                Button::Outline
            },
        );

        let mut top = day.bottom() + 14.;
        let footer = body.last(36.);
        if self.error {
            let h = ui.paragraph(
                r(body.x, top, body.w, 52.),
                &ui.t("Audit.Error"),
                13.,
                p.danger,
            );
            top += h + 8.;
        }
        let view = r(body.x, top, body.w, (footer.y - 12. - top).max(1.));
        ui.wheel("list", view);
        ui.clip(view);
        let start = view.y + 3. - self.scroll.offset;
        let mut at = start;
        if self.cards.is_empty() {
            let tile = view.top(view.h.min(135.)).inset(1.);
            ui.fill(tile, 18., p.surface);
            ui.outline(tile, 18., p.outline, 1.);
            let empty = if self.loading {
                "…".into()
            } else {
                ui.t("Audit.Empty")
            };
            ui.icon(tile.mid(28., 28.).shift(0., -15.), "History", p.primary);
            ui.text(
                tile.mid(tile.w - 16., 27.).shift(0., 19.),
                empty,
                14.,
                p.muted,
                400,
                Align::Center,
            );
        }
        for card in &mut self.cards {
            at += card.draw(ui, view.cut(10.), at) + 12.;
        }
        ui.unclip();
        self.scroll.bar(ui, view, (at - start - 6.).max(0.));
        if self.loading || self.removing {
            ui.fill(view, 14., opacity(p.canvas, 102));
            ui.cover("busy", view);
        }
        let pair = footer.mid(footer.w.min(360.), footer.h);
        let w = (pair.w - 54.) / 2.;
        ui.button(
            "previous",
            pair.left(w),
            ui.t("Audit.Previous"),
            "",
            if ready && self.page > 0 {
                Button::Plain
            } else {
                Button::Disabled
            },
        );
        ui.text(
            pair.mid(50., pair.h),
            (self.page + 1).to_string(),
            14.,
            p.ink,
            600,
            Align::Center,
        );
        ui.button(
            "next",
            pair.end(w),
            ui.t("Audit.Next"),
            "",
            if ready && self.more {
                Button::Plain
            } else {
                Button::Disabled
            },
        );
        if let Some(calendar) = &self.calendar {
            calendar.draw(ui)
        }
        if let Some(action) = &self.confirm {
            action.draw(ui)
        }
    }

    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        match event {
            Event::Opened => {
                ctx.focus("app");
                self.load(ctx, 0, true);
            }
            Event::Close => {
                if self.removing || self.confirm.take().is_some() || self.dismiss_calendar(ctx) {
                    ctx.prevent_close();
                } else {
                    self.close(ctx)
                }
            }
            Event::Change(id, value)
                if id == "app" && value != self.filters.text && !self.removing =>
            {
                self.filters.text = value;
                self.changed(ctx);
            }
            Event::Change(id, value) if id == "date-input" => {
                if let Some(calendar) = &mut self.calendar {
                    calendar.input(value)
                }
            }
            Event::Timer(DEBOUNCE) if !self.removing => self.load(ctx, 0, false),
            Event::Message(msg) if msg.is::<Loaded>() => {
                if let Ok(loaded) = msg.downcast::<Loaded>() {
                    self.apply(*loaded)
                }
            }
            Event::Message(msg) if msg.is::<Removed>() => {
                self.removing = false;
                if let Some(Removed(Ok(all))) = msg.downcast_ref::<Removed>() {
                    self.filters.focus = None;
                    self.load(ctx, if *all { 0 } else { self.page }, false);
                } else {
                    self.error = true
                }
            }
            Event::Click(id) => self.click(ctx, &id),
            Event::Key(key) => self.key(ctx, key),
            other if self.calendar.is_none() && self.confirm.is_none() => {
                self.scroll.event(&other, ctx.height - 210.)
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{ApplicationStatus, RunningApplication, ShutdownRequest},
        tests::{enabled, now, preview, sample, visible_regions},
    };
    use chrono::TimeDelta;
    use tt_scheduler::PowerAction;

    fn fixture(code: &str, theme: Theme) -> (tempfile::TempDir, History, Context) {
        let temp = tempfile::tempdir().unwrap();
        let mut audit = Audit::isolated(temp.path());
        audit.archive.clock = Arc::new(now);
        let style = Style::new(theme, Locale::new(code));
        let mut history = History::new(audit, style, None);
        let first = sample();
        let mut second = sample();
        second.result = ShutdownRequest::Simulated;
        second.action = PowerAction::Shutdown;
        second.task_name.clear();
        second.detected_at -= TimeDelta::hours(3);
        let mut third = sample();
        third.result = ShutdownRequest::Failed;
        third.task_name = "Overnight".into();
        third.detected_at -= TimeDelta::days(1);
        history.apply(Loaded {
            generation: history.generation,
            value: Ok(Page {
                index: 0,
                more: true,
                rows: [first, second, third].map(Arc::new).to_vec(),
            }),
        });
        let ctx = test_context(&history.spec());
        (temp, history, ctx)
    }

    #[test]
    fn history_preserves_requested_entry_until_the_first_real_filter_change() {
        let (_temp, mut view, mut ctx) = fixture("zh-Hans", Theme::Light);
        let key = view.cards[0].record.id;
        view.filters.focus = Some(key);
        view.event(&mut ctx, Event::Change("app".into(), String::new()))
            .unwrap();
        assert_eq!(view.filters.focus, Some(key));
        let generation = view.generation;
        view.event(&mut ctx, Event::Change("app".into(), "editor".into()))
            .unwrap();
        assert!(view.filters.focus.is_none() && view.loading);
        view.apply(Loaded {
            generation,
            value: Ok(Page {
                index: 0,
                rows: Vec::new(),
                more: false,
            }),
        });
        assert_eq!(view.cards.len(), 3);
        view.event(&mut ctx, Event::Close).unwrap();
        assert!(view.cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn filters_page_lazily_return_the_previous_page_and_focus_exact_reminder_id() {
        let (_temp, history, _) = fixture("en", Theme::Light);
        let archive = &history.audit.archive;
        archive.save(&enabled()).unwrap();
        let mut logs = Vec::new();
        for index in 0..9 {
            let mut log = sample();
            log.detected_at = now() - TimeDelta::minutes(index);
            if index == 0 {
                log.result = ShutdownRequest::Simulated;
            }
            logs.push(archive.begin(log).unwrap().unwrap());
        }
        let cancelled = AtomicBool::new(false);
        let query = Filters::default();
        let page = query.read(archive, 0, &cancelled).unwrap();
        assert_eq!(page.rows.len(), PAGE_SIZE);
        assert!(page.more);
        assert_eq!(page.rows[0].id, logs[0].id);
        let next = query.read(archive, 1, &cancelled).unwrap();
        assert_eq!(next.rows.len(), 1);
        assert_eq!(next.rows[0].id, logs[8].id);
        let focused = Filters {
            focus: Some(logs[2].id),
            ..Filters::default()
        };
        let chosen = focused.read(archive, 0, &cancelled).unwrap();
        assert_eq!(chosen.rows.len(), 1);
        assert_eq!(chosen.rows[0].id, logs[2].id);
        archive.delete(&logs[8]).unwrap();
        let page = query.read(archive, 1, &cancelled).unwrap();
        assert_eq!(page.index, 0);
        assert_eq!(page.rows.len(), PAGE_SIZE);
        assert!(!page.more);
        cancelled.store(true, Ordering::Release);
        assert!(query.read(archive, 0, &cancelled).unwrap().rows.is_empty());
    }

    #[test]
    fn disclosure_and_both_deletion_paths_require_explicit_confirmation() {
        let (_temp, mut view, mut ctx) = fixture("en", Theme::Light);
        let first = view.cards[0].record.clone();
        let toggle = view.cards[0].disclosure.clone();
        let delete = view.cards[0].deletion.clone();
        let archive = view.audit.archive.clone();
        archive.save(&enabled()).unwrap();
        archive.begin((*first).clone()).unwrap();
        assert!(view.cards[0].expanded);
        view.click(&mut ctx, &toggle);
        assert!(!view.cards[0].expanded);
        for id in [&delete[..], "clear"] {
            view.click(&mut ctx, id);
            let names = visible_regions(&view.spec(), &mut view);
            assert_eq!(names, ["keep", "confirm"]);
            view.click(&mut ctx, "keep");
            assert!(view.confirm.is_none());
            assert!(archive.path(&first).exists());
            view.click(&mut ctx, id);
            view.key(
                &mut ctx,
                Key {
                    code: 27,
                    ..Key::default()
                },
            );
            assert!(view.confirm.is_none());
            assert!(archive.path(&first).exists());
        }
        Delete::One(first.clone()).remove(&archive).unwrap();
        assert!(!archive.path(&first).exists());
        archive.begin((*first).clone()).unwrap();
        Delete::All.remove(&archive).unwrap();
        assert!(!archive.path(&first).exists());
    }

    #[test]
    fn date_arrows_and_compact_actions_remain_symmetric_with_invalid_input_and_rtl() {
        for code in ["zh-Hans", "ar"] {
            let (_temp, mut history, mut ctx) = fixture(code, Theme::Light);
            let mut spec = history.spec();
            spec.w = spec.min_w;
            spec.h = spec.min_h;
            let rects = |history: &mut History| {
                test_regions(&spec, history)
                    .into_iter()
                    .collect::<std::collections::HashMap<_, _>>()
            };
            let actions = rects(&mut history);
            let reset = actions["reset"];
            let clear = actions["clear"];
            assert_eq!(reset.h, reset.w);
            assert_eq!(reset.cy(), clear.cy());
            assert_eq!(reset.w, clear.w);
            assert!(reset.intersect(clear).empty());
            history.click(&mut ctx, "date");
            let calendar = rects(&mut history);
            let prev = calendar["date-back"];
            let next = calendar["date-next"];
            assert_eq!(prev.cy(), next.cy());
            assert_eq!(prev.cx() + next.cx(), spec.w);
            assert_eq!(prev.cx() > next.cx(), code == "ar");
            let ok = calendar["date-apply"];
            assert_eq!(ok.w, ok.h);
            assert_eq!(ok.cy(), calendar["date-input"].cy());
            assert!(ok.intersect(calendar["date-input"]).empty());
            for (input, disabled) in [
                ("0001-01-01", "date-back"),
                ("9999-12-31", "date-next"),
                ("2027-02-29", "date-apply"),
            ] {
                history
                    .event(&mut ctx, Event::Change("date-input".into(), input.into()))
                    .unwrap();
                assert!(!rects(&mut history).contains_key(disabled));
                history.click(&mut ctx, disabled);
                assert!(history.filters.day.is_none() && history.calendar.is_some());
            }
            history.click(&mut ctx, "date-dismiss");
            assert!(history.calendar.is_none() && history.filters.day.is_none());
            history.click(&mut ctx, "date");
            history.event(&mut ctx, Event::Close).unwrap();
            assert!(history.calendar.is_none() && !history.removing);
        }
    }

    #[test]
    fn adaptive_history_calendar_and_popup_keep_controls_visible_in_all_languages() {
        for &(code, _, _) in &LANGUAGES[1..] {
            let theme = match code {
                "ar" => Theme::Space,
                "de" => Theme::Dark,
                _ => Theme::Light,
            };
            let (_temp, mut history, mut ctx) = fixture(code, theme);
            let spec = history.spec();
            let wide = visible_regions(&spec, &mut history);
            assert!(wide.contains(&history.cards[0].deletion));
            assert!(wide.contains(&history.cards[0].disclosure));
            if matches!(code, "zh-Hans" | "en" | "ar" | "de") {
                preview(&format!("history-{code}"), &spec, &mut history, 96);
            }
            let mut narrow = spec.clone();
            narrow.w = narrow.min_w;
            narrow.h = narrow.min_h;
            let names = visible_regions(&narrow, &mut history);
            for id in ["app", "reset", "clear", "date", "next"] {
                assert!(
                    names.iter().any(|s| s == id),
                    "{code}: {id} missing, {names:?}"
                );
            }
            assert!(names.contains(&history.cards[0].deletion));
            if matches!(code, "zh-Hans" | "de") {
                preview(&format!("narrow-{code}"), &narrow, &mut history, 144);
            }
            history.filters.day = Some(now().date_naive());
            history.click(&mut ctx, "date");
            let names = visible_regions(&narrow, &mut history);
            for id in [
                "date-apply",
                "date-today",
                "date-input",
                "date-reset",
                "date-back",
                "date-next",
            ] {
                assert!(names.iter().any(|s| s == id), "{code}: {id} missing");
            }
            assert_eq!(
                names.iter().filter(|s| s.starts_with("date-day-")).count(),
                42
            );
            if matches!(code, "zh-Hans" | "ar") {
                preview(&format!("date-{code}"), &narrow, &mut history, 144);
            }
            history.calendar = None;
            history.click(&mut ctx, "clear");
            if matches!(code, "zh-Hans" | "de") {
                preview(&format!("confirm-{code}"), &narrow, &mut history, 96);
            }
            let mut item = sample();
            item.snapshot.incomplete = true;
            for i in 0..7 {
                item.snapshot.applications.push(RunningApplication {
                    name: format!("Studio {i}"),
                    process: format!("app-{i}.exe"),
                    status: if i % 2 == 0 {
                        ApplicationStatus::Minimized
                    } else {
                        ApplicationStatus::Unresponsive
                    },
                    icon_png: None,
                });
            }
            let mut popup = Popup::new(
                history.audit.clone(),
                AuditMessage::example(Arc::new(item)),
                history.style.clone(),
            );
            let spec = popup.spec();
            assert!(!spec.modal && spec.initially_inactive);
            let names = visible_regions(&spec, &mut popup);
            assert!(names.iter().any(|s| s == "details"));
            assert!(names.iter().any(|s| s == "dismiss"));
            if matches!(code, "zh-Hans" | "en" | "de") {
                preview(&format!("popup-{code}"), &spec, &mut popup, 96);
            }
        }
    }
}
