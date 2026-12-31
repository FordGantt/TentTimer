//! Standalone scheduler-process prompt. It returns a decision to the runner
//! and never submits a power request or starts the resident tray.
use anyhow::{Result, ensure};
use chrono::Local;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant as Monotonic},
};
use tt_scheduler::{
    DecisionSource, Instant, PostponeChoice, PostponeDecision, PowerAction, PowerReminder, Schedule,
};
use tt_ui::*;

const TICK: usize = 0x4711;

pub fn ask(
    plan: &Schedule,
    due: Instant,
    reminder: PowerReminder,
    dry_run: bool,
    style: Style,
) -> Result<PostponeDecision> {
    ensure!(
        plan.action != PowerAction::Wake
            && reminder.dry_run == dry_run
            && !reminder.duration.is_zero()
            && reminder.duration <= Duration::from_secs(u64::from(PowerReminder::MAX_SECONDS)),
        "Invalid power reminder"
    );
    let dialog = Prompt::new(plan, due, reminder, dry_run, style);
    let result = dialog.result.clone();
    tt_ui::show(dialog.spec(), dialog)?;
    Ok(result.get())
}

struct Prompt {
    style: Style,
    due: Instant,
    action: PowerAction,
    name: String,
    reminder: PowerReminder,
    dry_run: bool,
    choosing: bool,
    started: Option<Monotonic>,
    remaining: u64,
    scroll: crate::cards::Scroll,
    result: Rc<Cell<PostponeDecision>>,
}

impl Prompt {
    fn new(
        plan: &Schedule,
        due: Instant,
        reminder: PowerReminder,
        dry_run: bool,
        style: Style,
    ) -> Self {
        Self {
            style,
            due,
            action: plan.action,
            name: if plan.use_action_name {
                String::new()
            } else {
                plan.name.trim().to_owned()
            },
            reminder,
            dry_run,
            choosing: false,
            started: None,
            remaining: ceiling(reminder.duration),
            scroll: crate::cards::Scroll::default(),
            result: Rc::new(Cell::new(PostponeDecision::defer(
                DecisionSource::Dismissed,
            ))),
        }
    }

    fn spec(&self) -> WindowSpec {
        // Leave room for a wrapped translation and the simulation notice without
        // shrinking the schedule name below the scrollbar's minimum height.
        let height = if self.dry_run { 404. } else { 364. };
        WindowSpec::new("TentTimer", 480., height)
            .frameless()
            .topmost()
    }

    fn description(&mut self, ui: &mut Ui, box_: Rect) {
        let action = ui.t(&format!("{:?}", self.action));
        let named = !self.name.is_empty() && self.name != action;
        let heading = if self.choosing {
            ui.t("HowLong")
        } else if self.reminder.active_use {
            ui.t("UsingComputer")
        } else {
            action.clone()
        };
        let detail = if self.choosing || self.reminder.active_use {
            if named {
                // Keep the action visible even when the task name fills the scroller.
                format!("{action}  ·  {}", self.name)
            } else {
                action
            }
        } else if named {
            self.name.clone()
        } else {
            String::new()
        };
        // DirectWrite measurement uses normal weight. Reserve the extra
        // width of a semibold heading, then wrap longer translations.
        let size = (24. * box_.w / (1.13 * ui.width(&heading, 24.)).max(1.)).min(24.);
        let heading_h = if size >= 17. {
            ui.text(box_.top(36.), heading, size, ui.p.ink, 650, Align::Start);
            36.
        } else {
            ui.paragraph(box_, &heading, 18., ui.p.ink)
        };
        if self.dry_run {
            let flag = r(box_.x, box_.y + heading_h + 4., box_.w, 24.);
            ui.icon(flag.left(16.).mid(16., 16.), "Info", ui.p.warning);
            ui.text(
                flag.skip(23.),
                ui.t("DryOn"),
                13.,
                ui.p.warning,
                600,
                Align::Start,
            );
        }
        let top = heading_h + if self.dry_run { 32. } else { 7. };
        let width = box_.w - 10.;
        let measured = ui.measure(&detail, 15., width).1;
        let content = measured.ceil() + 2.;
        let mut height = (box_.h - top).max(1.);
        if content > height {
            // Avoid showing fragments of the next row at the initial position.
            let line = ui.measure("A", 15., width).1.max(1.);
            let rows = (measured / line).round().max(1.);
            let pitch = measured / rows;
            if height > pitch && pitch >= 1. {
                height = (height / pitch).floor() * pitch;
            }
        }
        let view = r(box_.x, box_.y + top, box_.w, height);
        self.scroll.bar(ui, view, content);
        ui.clip(view);
        ui.wrap(
            r(view.x, view.y - self.scroll.offset, width, content),
            detail,
            15.,
            ui.p.muted,
        );
        ui.unclip();
        ui.wheel("details", view);
    }

    fn countdown(&self) -> &'static str {
        if self.reminder.at_automatic_limit && (self.choosing || self.reminder.active_use) {
            "SkipAtLimitIn"
        } else if self.choosing {
            "DurationLeft"
        } else if self.reminder.active_use {
            "SecondsLeft"
        } else {
            "ProceedIn"
        }
    }

    fn buttons(&self, ui: &mut Ui, area: Rect) {
        let row = area.top(44.);
        let bottom = area.last(44.);
        if self.choosing {
            let w = (row.w - 16.) / 3.;
            for (i, minutes) in [10, 30, 60].into_iter().enumerate() {
                let label = if minutes < 60 {
                    ui.fmt("Minutes", &[&minutes])
                } else {
                    ui.fmt("Hours", &[&1])
                };
                ui.button(
                    &format!("delay-{minutes}"),
                    row.left(w).shift((w + 8.) * i as f32, 0.),
                    label,
                    "",
                    if i == 0 {
                        Button::Primary
                    } else {
                        Button::Tonal
                    },
                );
            }
            ui.button("back", bottom, ui.t("Back"), "", Button::Text);
        } else {
            ui.button("postpone", row, ui.t("Postpone"), "", Button::Primary);
            let w = (bottom.w - 8.) / 2.;
            ui.button(
                "cancel",
                bottom.left(w),
                ui.t("CancelToday"),
                "",
                Button::Plain,
            );
            ui.button(
                "proceed",
                bottom.end(w),
                ui.t(&format!("{:?}Now", self.action)),
                "",
                Button::Danger,
            );
        }
    }

    fn tick(&mut self, ctx: &mut Context, elapsed: Duration) {
        if elapsed >= self.reminder.duration {
            self.finish(ctx, self.reminder.on_timeout(self.choosing));
            return;
        }
        let left = self.reminder.duration - elapsed;
        self.remaining = ceiling(left);
        // The label and progress bar both show whole seconds. Request only
        // their next change; tick() always derives the value from elapsed
        // monotonic time even if a timer arrives late or a chooser opens.
        ctx.after(TICK, next_tick_millis(left));
    }

    fn finish(&mut self, ctx: &mut Context, decision: PostponeDecision) {
        self.result.set(decision);
        self.started = None;
        ctx.cancel_timer(TICK);
        ctx.request_close();
    }

    fn click(&mut self, ctx: &mut Context, id: &str, elapsed: Duration) {
        // A late click can be delivered ahead of the next timer tick. Neither
        // an expired navigation event nor an expired Proceed is authorization.
        if elapsed >= self.reminder.duration || id == "dismiss" {
            self.finish(ctx, PostponeDecision::defer(DecisionSource::Dismissed));
            return;
        }
        let decision = match (self.choosing, id) {
            (false, "postpone") | (true, "back") => {
                self.choosing = !self.choosing;
                self.scroll.offset = 0.;
                ctx.focus(if self.choosing {
                    "delay-10"
                } else {
                    "postpone"
                });
                self.tick(ctx, elapsed);
                return;
            }
            (false, "proceed") => PostponeDecision::user(PostponeChoice::Proceed, None),
            (false, "cancel") => PostponeDecision::user(PostponeChoice::CancelledForToday, None),
            (true, "delay-10" | "delay-30" | "delay-60") => {
                let minutes = match id {
                    "delay-10" => 10,
                    "delay-30" => 30,
                    _ => 60,
                };
                PostponeDecision::user(
                    PostponeChoice::Postpone,
                    Some(Duration::from_secs(minutes * 60)),
                )
            }
            _ => return,
        };
        self.finish(ctx, decision);
    }
}

fn ceiling(d: Duration) -> u64 {
    d.as_secs() + u64::from(d.subsec_nanos() != 0)
}

fn next_tick_millis(left: Duration) -> u64 {
    match left.subsec_nanos() {
        0 => 1_000,
        fraction => u64::from(fraction.div_ceil(1_000_000)),
    }
}

impl View for Prompt {
    fn style(&self) -> Style {
        self.style.clone()
    }

    fn draw(&mut self, ui: &mut Ui) {
        let area = ui.bounds().inset(22.);
        let p = ui.p;
        ui.fill(ui.bounds(), 0., p.surface);
        let top = area.top(40.);
        let symbol = top.left(40.);
        ui.fill(symbol, 20., p.primary_soft);
        ui.icon(symbol.mid(23., 23.), "Clock", p.primary);
        ui.text(
            top.skip(52.).cut(110.),
            "TentTimer",
            15.,
            p.ink,
            600,
            Align::Start,
        );
        ui.text(
            top.end(110.).cut(48.),
            self.due.with_timezone(&Local).format("%H:%M").to_string(),
            15.,
            p.muted,
            600,
            Align::End,
        );
        ui.icon_button("dismiss", top.end(40.), "Close", ui.t("Close"));
        ui.caption(top.cut(44.));

        let buttons = area.last(96.);
        let bar = r(area.x, buttons.y - 22., area.w, 5.);
        let notice = ui.fmt(self.countdown(), &[&self.remaining]);
        let notice_h = ui.measure(&notice, 14., area.w).1.ceil() + 3.;
        let status = r(area.x, bar.y - 9. - notice_h, area.w, notice_h);
        let text = r(
            area.x,
            top.bottom() + 14.,
            area.w,
            (status.y - top.bottom() - 24.).max(1.),
        );
        self.description(ui, text);
        ui.wrap(status, notice, 14., p.ink);
        ui.fill(bar, 2.5, p.primary_soft);
        let fraction = self.remaining as f32 / self.reminder.duration.as_secs_f32().max(1.);
        ui.fill(
            bar.left((bar.w * fraction).clamp(2., bar.w)),
            2.5,
            p.primary,
        );
        self.buttons(ui, buttons);
    }

    fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
        if matches!(event, Event::Opened) {
            self.started = Some(Monotonic::now());
            ctx.focus("postpone");
            self.tick(ctx, Duration::ZERO);
            return Ok(());
        }
        let Some(clock) = self.started else {
            return Ok(());
        };
        let elapsed = clock.elapsed();
        match event {
            Event::Timer(TICK) => self.tick(ctx, elapsed),
            Event::Click(id) => self.click(ctx, &id, elapsed),
            Event::Key(key) if key.code == 27 => self.click(ctx, "dismiss", elapsed),
            Event::Key(key) if key.code == 13 && !key.repeat && !key.ctrl && !key.alt => {
                self.click(
                    ctx,
                    if self.choosing {
                        "delay-10"
                    } else {
                        "postpone"
                    },
                    elapsed,
                );
            }
            Event::Close | Event::EndSession => {
                self.started = None;
                ctx.cancel_timer(TICK);
            }
            other => self.scroll.event(&other, 48.),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{now, preview, visible_regions};

    fn dialog(active: bool, at_limit: bool) -> (Prompt, Context) {
        let plan = Schedule {
            name: "Studio".into(),
            ..Schedule::default()
        };
        let mut prompt = Prompt::new(
            &plan,
            now(),
            PowerReminder {
                duration: Duration::from_secs(60),
                active_use: active,
                at_automatic_limit: at_limit,
                dry_run: false,
            },
            false,
            Style::new(Theme::Light, Locale::new("en")),
        );
        let mut ctx = test_context(&prompt.spec());
        prompt.event(&mut ctx, Event::Opened).unwrap();
        (prompt, ctx)
    }

    #[test]
    fn refreshes_only_at_visible_second_boundaries_without_rounding_early() {
        for (left, millis) in [
            (Duration::from_secs(60), 1_000),
            (Duration::from_millis(59_825), 825),
            (Duration::from_millis(1_001), 1),
            (Duration::from_nanos(999_999_999), 1_000),
            (Duration::from_nanos(1), 1),
        ] {
            assert_eq!(next_tick_millis(left), millis);
        }
    }

    #[test]
    fn simulation_mismatch_rejects_the_prompt_before_opening_a_window() {
        let (prompt, _) = dialog(false, false);
        for action in [PowerAction::Shutdown, PowerAction::Restart] {
            let item = Schedule {
                action,
                ..Default::default()
            };
            assert!(ask(&item, now(), prompt.reminder, true, prompt.style.clone()).is_err());
        }
    }

    #[test]
    fn moving_between_pages_never_restarts_the_countdown_or_approves_queued_clicks() {
        let (mut dialog, mut ctx) = dialog(false, false);
        let started = dialog.started;
        dialog.click(&mut ctx, "postpone", Duration::from_millis(34100));
        assert!(dialog.choosing);
        assert_eq!(dialog.remaining, 26);
        assert_eq!(dialog.countdown(), "DurationLeft");
        dialog.click(&mut ctx, "back", Duration::from_millis(59999));
        assert!(!dialog.choosing);
        assert_eq!(dialog.remaining, 1);
        assert_eq!(dialog.started, started);
        dialog.click(&mut ctx, "proceed", Duration::from_secs(60));
        assert_eq!(
            dialog.result.get(),
            PostponeDecision::defer(DecisionSource::Dismissed)
        );
        assert!(dialog.started.is_none());
        dialog.event(&mut ctx, Event::Timer(TICK)).unwrap();
        assert_ne!(dialog.result.get().choice, PostponeChoice::Proceed);
    }

    #[test]
    fn timeout_rules_differ_on_active_passive_and_duration_pages() {
        for active in [true, false] {
            for late in [true, false] {
                for choosing in [true, false] {
                    let (mut d, mut ctx) = dialog(active, late);
                    d.choosing = choosing;
                    let key = if late && (active || choosing) {
                        "SkipAtLimitIn"
                    } else if choosing {
                        "DurationLeft"
                    } else if active {
                        "SecondsLeft"
                    } else {
                        "ProceedIn"
                    };
                    assert_eq!(d.countdown(), key);
                    d.tick(&mut ctx, Duration::from_secs(60));
                    let expected = d.reminder.on_timeout(choosing);
                    assert_eq!(d.result.get(), expected);
                    assert_eq!(
                        expected.choice == PostponeChoice::Proceed,
                        !(active || choosing)
                    );
                }
            }
        }
    }

    #[test]
    fn close_esc_expired_chooser_and_end_session_default_to_safe_deferral() {
        for event in [
            Event::Close,
            Event::Key(Key {
                code: 27,
                ..Key::default()
            }),
            Event::EndSession,
        ] {
            let (mut d, mut ctx) = dialog(false, false);
            d.event(&mut ctx, event).unwrap();
            assert_eq!(d.result.get().source, DecisionSource::Dismissed);
            assert!(d.started.is_none());
        }
        for id in [
            "postpone", "proceed", "cancel", "delay-10", "delay-30", "delay-60", "back",
        ] {
            let (mut d, mut ctx) = dialog(false, false);
            d.choosing = id.starts_with("delay") || id == "back";
            d.click(&mut ctx, id, Duration::from_secs(61));
            assert_eq!(d.result.get().source, DecisionSource::Dismissed);
        }
    }

    #[test]
    fn explicit_actions_and_all_delay_lengths_are_preserved() {
        for (id, minutes) in [("delay-10", 10), ("delay-30", 30), ("delay-60", 60)] {
            let (mut d, mut ctx) = dialog(true, true);
            d.click(&mut ctx, "postpone", Duration::from_secs(1));
            d.click(&mut ctx, id, Duration::from_secs(2));
            assert_eq!(
                d.result.get(),
                PostponeDecision::user(
                    PostponeChoice::Postpone,
                    Some(Duration::from_secs(minutes * 60))
                )
            );
        }
        for (id, answer) in [
            ("proceed", PostponeChoice::Proceed),
            ("cancel", PostponeChoice::CancelledForToday),
        ] {
            let (mut d, mut ctx) = dialog(true, true);
            d.click(&mut ctx, id, Duration::from_secs(1));
            assert_eq!(d.result.get(), PostponeDecision::user(answer, None));
        }
    }

    #[test]
    fn every_language_retains_prompt_actions_with_long_schedule_names() {
        for (code, _, _) in &LANGUAGES[1..] {
            let (mut d, _) = dialog(true, true);
            d.style = Style::new(
                if *code == "ar" {
                    Theme::Space
                } else {
                    Theme::Light
                },
                Locale::new(code),
            );
            d.name = "计划 Example ".repeat(22);
            d.remaining = 24;
            d.dry_run = true;
            let spec = d.spec();
            assert!(spec.frameless && !spec.resize);
            let names = visible_regions(&spec, &mut d);
            for button in ["postpone", "cancel", "proceed", "dismiss", "scrollbar"] {
                assert!(names.iter().any(|n| n == button), "{code}: {button}");
            }
            if matches!(*code, "zh-Hans" | "en" | "ar" | "de") {
                preview(&format!("prompt-{code}"), &spec, &mut d, 96);
            }
            d.choosing = true;
            if matches!(*code, "de" | "fr") {
                preview(&format!("chooser-{code}"), &spec, &mut d, 96);
            }
            let names = visible_regions(&spec, &mut d);
            for button in [
                "delay-10",
                "delay-30",
                "delay-60",
                "back",
                "dismiss",
                "scrollbar",
            ] {
                assert!(names.iter().any(|n| n == button), "{code}: {button}");
            }
            if *code == "zh-Hans" {
                d.name = "工作室".into();
                d.style.theme = Theme::Dark;
                preview("prompt-interval", &spec, &mut d, 144);
            }
        }
        let (mut d, _) = dialog(false, false);
        d.name = "Main studio".into();
        d.remaining = 23;
        preview("prompt-default", &d.spec(), &mut d, 96);
    }
}
