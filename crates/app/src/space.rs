//! Local discovery state. No hook or event retention outside the About view.
use std::f32::consts::TAU;
use tt_ui::{Align, Button, Key, SPACE, Ui, opacity, pt, r};
const CODE: [u32; 11] = [38, 38, 40, 40, 37, 39, 37, 39, 66, 65, 13];
const TAP: f64 = 0.10;
const SPIN: f64 = 0.20;
const SHAKE: f64 = 0.19;
const BACKDROP_READY: f64 = SPIN + 0.29;
const ACTIONS_READY: f64 = 0.71;

// The original page impulse uses cubic-bezier(.25, .1, .25, 1) on both legs.
// Invert the time coordinate before evaluating the distance, so an early
// frame on the return leg doesn't jump most of the way back to the centre.
fn impulse(t: f32) -> f32 {
    let mut u = t;
    for _ in 0..5 {
        let x = u * (0.75 + u * (u - 0.75));
        let slope = 0.75 + u * (3. * u - 1.5);
        u -= (x - t) / slope;
    }
    (u * (0.3 + u * (2.4 - 1.7 * u))).clamp(0., 1.)
}

fn smooth(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Pose {
    x: f32,
    y: f32,
    shrink: f32,
    angle: f32,
}
impl Pose {
    fn toward(self, other: Self, amount: f32) -> Self {
        let at = |a: f32, b: f32| a + (b - a) * amount;
        Self {
            x: at(self.x, other.x),
            y: at(self.y, other.y),
            shrink: at(self.shrink, other.shrink),
            angle: at(self.angle, other.angle),
        }
    }
}
#[derive(Default)]
pub struct Discovery {
    progress: usize,
    held: u16,
    last: f64,
    retry: f64,
    anim: Option<(u32, f64, Pose)>,
    invite: Option<f64>,
    actions_ready: bool,
    clearing_focus: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reaction {
    Pass,
    Handled,
    Unlocked,
}

impl Discovery {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn dismiss(&mut self, ctx: &mut tt_ui::Context) {
        self.reset();
        if !ctx.focused.is_empty() {
            self.clearing_focus = true;
            ctx.focus("");
        }
    }
    pub fn focus_changed(&mut self, id: &str, now: f64) {
        // The host applies focus after the next paint. A fresh attempt may
        // already be in progress when clearing a dismissed button reports back.
        let clearing = std::mem::take(&mut self.clearing_focus) && id.is_empty();
        if !clearing && !self.active() && self.in_progress(now) {
            self.suspend();
        }
    }
    pub fn release(&mut self, code: u32) {
        if let Some(i) = CODE.iter().position(|n| *n == code) {
            self.held &= !(1 << i);
        }
    }
    pub fn active(&self) -> bool {
        self.invite.is_some()
    }
    pub fn can_confirm(&self) -> bool {
        self.actions_ready
    }
    pub fn in_progress(&self, now: f64) -> bool {
        self.progress > 0 && now - self.last < 3. || now < self.retry
    }
    pub fn suspend(&mut self) {
        self.held = 0;
        self.progress = 0;
        self.retry = 0.;
        self.clearing_focus = false;
        if self.invite.is_none() {
            self.anim = None;
        }
    }
    fn pose(&self, now: f64) -> Option<Pose> {
        let (key, start, origin) = self.anim?;
        let duration = match key {
            13 => SPIN,
            0 => SHAKE,
            _ => TAP,
        };
        let t = ((now - start) / duration).max(0.) as f32;
        if t >= 1. {
            return None;
        }
        let peak = match key {
            38 => Pose {
                y: -50.,
                ..Default::default()
            },
            40 => Pose {
                y: 50.,
                ..Default::default()
            },
            37 => Pose {
                x: -50.,
                ..Default::default()
            },
            39 => Pose {
                x: 50.,
                ..Default::default()
            },
            65 | 66 => Pose {
                shrink: 0.3,
                ..Default::default()
            },
            13 => {
                return Some(Pose {
                    angle: TAU * impulse(t),
                    ..origin.toward(Pose::default(), smooth(t * 5.))
                });
            }
            _ => {
                let shake = Pose {
                    x: 9. * (2. * TAU * t).sin() * (1. - t),
                    ..Default::default()
                };
                return Some(origin.toward(shake, smooth(t * 5.)));
            }
        };
        Some(if t < 0.5 {
            origin.toward(peak, impulse(2. * t))
        } else {
            peak.toward(Pose::default(), impulse(2. * t - 1.))
        })
    }
    pub fn press(&mut self, key: Key, now: f64, motion: bool) -> Reaction {
        if self.active() {
            return Reaction::Handled;
        }
        if key.ctrl || key.alt || key.code == 9 {
            self.suspend();
            return Reaction::Pass;
        }
        if self.progress > 0 && now - self.last >= 3. {
            self.progress = 0;
        }
        if matches!(key.code, 16 | 20 | 160 | 161) {
            return Reaction::Pass;
        }
        if let Some(i) = CODE.iter().position(|&n| n == key.code) {
            if key.repeat || self.held & (1 << i) != 0 {
                return Reaction::Handled;
            }
            self.held |= 1 << i;
        }
        let matched = key.code == CODE[self.progress];
        if !matched && self.progress == 0 {
            return if now < self.retry && (CODE.contains(&key.code) || matches!(key.code, 27 | 32))
            {
                Reaction::Handled
            } else {
                Reaction::Pass
            };
        }
        let prev = self.pose(now).unwrap_or_default();
        self.anim = motion.then_some((if matched { key.code } else { 0 }, now, prev));
        if !matched {
            self.progress = 0;
            self.retry = now + 3.;
            return Reaction::Handled;
        }
        self.retry = 0.;
        self.last = now;
        self.progress += 1;
        if self.progress == CODE.len() {
            self.progress = 0;
            self.invite = Some(if motion { now } else { now - ACTIONS_READY });
            return Reaction::Unlocked;
        }
        Reaction::Handled
    }
    pub fn begin(&mut self, ui: &mut Ui) -> bool {
        if !ui.motion {
            self.anim = None;
        }
        if let Some(pose) = self.pose(ui.now) {
            let s = (ui.w / 620.).min(ui.h / 750.).min(1.);
            ui.transform(
                pt(ui.w * 0.5, ui.h * 0.5),
                1. - pose.shrink,
                pose.angle,
                pose.x * s,
                pose.y * s,
            );
            ui.animate();
            return true;
        }
        self.anim = None;
        false
    }
    pub fn covered(&self, ui: &Ui) -> bool {
        self.invite
            .is_some_and(|at| !ui.motion || ui.now - at >= BACKDROP_READY)
    }
    pub fn invitation(&mut self, ui: &mut Ui) {
        let Some(at) = self.invite else {
            return;
        };
        ui.modal();
        ui.cover("", ui.bounds());
        // The spin owns the entire scene until it finishes. Only then reveal
        // the stars, headline and actions in the original staggered order.
        let t = if ui.motion {
            ui.now - at
        } else {
            ACTIONS_READY
        };
        // A second Enter during the spin must not apply a theme the user
        // hasn't seen. Arm the default action only after drawing the reveal.
        self.actions_ready = t >= ACTIONS_READY;
        if !self.actions_ready {
            ui.animate();
        }
        if t < SPIN {
            return;
        }
        let glow = smooth(((t - SPIN) / (BACKDROP_READY - SPIN)) as f32);
        let a = (255. * glow) as u8;
        ui.fill(ui.bounds(), 0., opacity(0xff080e20, a));
        ui.sky(ui.bounds(), true, glow);
        if t <= 0.28 {
            return;
        }
        let e = smooth(((t - 0.28) / 0.31) as f32);
        let c = |color| opacity(color, (255. * e) as u8);
        let x = ui.w * 0.5;
        let y = ui.h * 0.5 + (1. - e) * 14.;
        let text_w = (ui.w - 48.).min(720.);
        let word = "S P A C E   M O D E   U N L O C K E D";
        let h = ui.width(word, 12.);
        ui.line(
            pt(x - h * 0.5 - 86., y - 106.),
            pt(x - h * 0.5 - 40., y - 106.),
            c(0xff6c92b9),
            1.,
        );
        ui.line(
            pt(x + h * 0.5 + 24., y - 106.),
            pt(x + h * 0.5 + 70., y - 106.),
            c(0xff6c92b9),
            1.,
        );
        ui.icon(
            r(x - h * 0.5 - 24., y - 114., 16., 16.),
            "Space",
            c(0xffa2e7ff),
        );
        ui.text(
            r(0., y - 121., ui.w, 30.),
            word,
            12.,
            c(0xffa2e7ff),
            600,
            Align::Center,
        );
        let title = ui.t("SpaceUnlocked");
        let size = (44. * text_w / ui.width(&title, 44.).max(1.)).clamp(20., 44.);
        ui.text(
            r(x - text_w * 0.5, y - 80., text_w, 76.),
            title,
            size,
            c(0xfff2f6ff),
            600,
            Align::Center,
        );
        ui.text(
            r(0., y + 6., ui.w, 32.),
            "Welcome to the universe.",
            17.,
            c(0xffb4c8ec),
            400,
            Align::Center,
        );
        if t >= 0.41 {
            let reveal = smooth(((t - 0.41) / (ACTIONS_READY - 0.41)) as f32);
            let old = (ui.p, ui.theme);
            ui.p = SPACE;
            ui.theme = tt_ui::Theme::Space;
            let width = ((ui.w - 58.) * 0.5).min(176.);
            let top = ui.h * 0.5 + 76. + (1. - reveal) * 11.;
            for (id, left, text, icon, kind) in [
                (
                    "space.enable",
                    x - width - 7.,
                    "SpaceEnable",
                    "Space",
                    Button::Primary,
                ),
                ("space.later", x + 7., "SpaceLater", "", Button::Outline),
            ] {
                let rect = r(left, top, width, 48.);
                ui.button(id, rect, ui.t(text), icon, kind);
                if reveal < 1. {
                    ui.fill(rect, 24., opacity(0xff080e20, ((1. - reveal) * 255.) as u8));
                }
            }
            (ui.p, ui.theme) = old;
        }
    }
}
/// The orbital decoration shares the regular schedule clock's minute cadence.
/// Local coordinates are the original 250 by 158 DIP clock at unit scale.
pub fn orbit(ui: &mut Ui, center: tt_ui::Point, radius: f32, wide: bool) {
    use tt_ui::{Gradient, Point};
    let p = ui.p;
    let s = radius / 72.;
    let at = |x: f32, y: f32| pt(center.x + x * s, center.y + y * s);
    let circle = |r0: f32| {
        r(
            center.x - r0 * s,
            center.y - r0 * s,
            2. * r0 * s,
            2. * r0 * s,
        )
    };
    let planet = |ui: &mut Ui, c: u32, point: Point, d: f32| {
        ui.dot(point, d * s * 2.3, opacity(c, 38));
        ui.dot(point, d * s, c);
    };
    let pivot = if ui.l.rtl {
        pt(ui.w - center.x, center.y)
    } else {
        center
    };
    if wide {
        for (angle, rx, ry, color, a, moons) in [
            (
                -0.32,
                112.,
                32.,
                p.sun,
                128,
                [(p.cloud, 112., 0., 3.3), (p.sun, -97., -16., 1.8)],
            ),
            (
                0.44,
                102.,
                48.,
                p.cloud,
                92,
                [(0xff679dff, -102., 0., 4.8), (p.clock_hand, 88., -24., 2.)],
            ),
        ] {
            ui.transform(pivot, 1., if ui.l.rtl { -angle } else { angle }, 0., 0.);
            ui.ellipse(
                r(
                    center.x - rx * s,
                    center.y - ry * s,
                    rx * s * 2.,
                    ry * s * 2.,
                ),
                opacity(color, a),
                s,
            );
            for (c, x, y, d) in moons {
                planet(ui, c, at(x, y), d);
            }
            ui.reset_transform();
        }
        planet(ui, p.clock_hand, at(-111., -11.), 1.4);
        planet(ui, p.cloud, at(-96., 56.), 1.);
        planet(ui, p.sun, at(112., 29.), 1.5);
    }
    ui.dot(center, 76. * s, 0x17679dff);
    ui.ellipse(circle(71.), 0x7b86b5ff, s);
    ui.gradient(
        circle(65.),
        65. * s,
        [0xff78ebff, 0xff679dff, 0xffb395ff],
        Gradient::Diagonal,
    );
    ui.dot(center, 63. * s, p.canvas);
    ui.gradient(
        circle(60.),
        60. * s,
        [0xff26477c, p.clock_face, 0xff0c1634],
        Gradient::Radial,
    );
    planet(ui, p.sun, at(-50.2, -50.2), 2.8);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Sandbox, key, spec, tap};
    use tt_ui::{Event, Theme, View, test_regions};

    fn tap_at(d: &mut Discovery, code: u32, at: f64) {
        d.press(
            Key {
                code,
                ..Default::default()
            },
            at,
            true,
        );
        d.release(code);
    }

    #[test]
    fn page_uses_the_original_outbound_return_and_spin_timing() {
        let mut d = Discovery::default();
        for (i, code) in CODE.into_iter().enumerate() {
            let at = i as f64;
            tap_at(&mut d, code, at);
            if code == 13 {
                let spin = d.pose(at + SPIN / 2.).unwrap();
                assert!((spin.angle / TAU - 0.8024).abs() < 0.0001);
                assert!(d.pose(at + SPIN).is_none());
                continue;
            }
            let peak = d.pose(at + TAP / 2.).unwrap();
            match code {
                38 => assert_eq!(peak.y, -50.),
                40 => assert_eq!(peak.y, 50.),
                37 => assert_eq!(peak.x, -50.),
                39 => assert_eq!(peak.x, 50.),
                65 | 66 => assert_eq!(peak.shrink, 0.3),
                _ => unreachable!(),
            }
            assert!(d.pose(at + TAP).is_none());
        }
    }

    #[test]
    fn interrupted_taps_mistakes_and_immediate_retry_continue_from_the_current_pose() {
        let mut d = Discovery::default();
        tap_at(&mut d, 38, 1.);
        for (at, code) in [(1.034, 38), (1.057, 37), (1.075, 38)] {
            let before = d.pose(at).unwrap();
            tap_at(&mut d, code, at);
            assert_eq!(d.pose(at), Some(before));
        }
        assert_eq!(d.progress, 1);
        assert_eq!(d.retry, 0.);
    }

    #[test]
    fn later_and_escape_restore_about_without_a_closing_frame() -> anyhow::Result<()> {
        let (_root, mut app, mut ctx) = Sandbox::desktop()?;
        tap(&mut app, &mut ctx, "nav.about")?;
        for (motion, escape) in [(true, false), (true, true), (false, false)] {
            ctx.motion = motion;
            for code in CODE {
                ctx.now += 0.08;
                key(&mut app, &mut ctx, code)?;
            }
            assert!(app.discovery.active());
            assert_eq!(app.discovery.pose(ctx.now).is_some(), motion);
            if escape {
                key(&mut app, &mut ctx, 27)?;
            } else {
                ctx.now += 1.;
                tap(&mut app, &mut ctx, "space.later")?;
            }
            assert!(!app.discovery.active());
            assert!(app.discovery.anim.is_none());
            assert_eq!(app.theme, Theme::Light);
            assert!(app.settings.space_unlocked);
            let hits = test_regions(&spec(1200., 800.), &mut app);
            assert!(hits.iter().any(|(id, _)| id == "about.search"));
            assert!(!hits.iter().any(|(id, _)| id.starts_with("space.")));
        }
        Ok(())
    }

    #[test]
    fn enter_cannot_apply_before_the_action_is_presented() -> anyhow::Result<()> {
        let (_root, mut app, mut ctx) = Sandbox::desktop()?;
        tap(&mut app, &mut ctx, "nav.about")?;
        ctx.motion = true;
        for code in CODE {
            key(&mut app, &mut ctx, code)?;
        }
        // A second Enter during rotation or even after a stalled draw is not
        // a choice. The first fully rendered menu arms normal keyboard input.
        for delay in [0.08, 1.] {
            ctx.now += delay;
            key(&mut app, &mut ctx, 13)?;
            assert!(app.discovery.active());
            assert_eq!(app.theme, Theme::Light);
        }
        let hits = test_regions(&spec(1200., 800.), &mut app);
        assert!(hits.iter().any(|(id, _)| id == "space.enable"));
        key(&mut app, &mut ctx, 13)?;
        assert!(!app.discovery.active());
        assert_eq!(app.theme, Theme::Space);
        Ok(())
    }

    #[test]
    fn delayed_focus_clear_does_not_interrupt_an_immediate_replay() -> anyhow::Result<()> {
        let (_root, mut app, mut ctx) = Sandbox::desktop()?;
        tap(&mut app, &mut ctx, "nav.about")?;
        for code in CODE {
            key(&mut app, &mut ctx, code)?;
        }
        ctx.focused = "space.later".into();
        app.handle(&mut ctx, Event::Focus("space.later".into()))?;
        tap(&mut app, &mut ctx, "space.later")?;
        key(&mut app, &mut ctx, CODE[0])?;
        ctx.focused.clear();
        app.handle(&mut ctx, Event::Focus(String::new()))?;
        for &code in &CODE[1..] {
            key(&mut app, &mut ctx, code)?;
        }
        assert!(app.discovery.active());
        key(&mut app, &mut ctx, 27)?;
        key(&mut app, &mut ctx, CODE[0])?;
        app.handle(&mut ctx, Event::Focus("about.search".into()))?;
        assert!(!app.discovery.in_progress(ctx.now));
        Ok(())
    }

    #[test]
    fn failed_unlock_and_apply_leave_only_the_normal_error_dialog() -> anyhow::Result<()> {
        use std::{fs, os::windows::fs::OpenOptionsExt};
        let (_root, mut app, mut ctx) = Sandbox::desktop()?;
        tap(&mut app, &mut ctx, "nav.about")?;
        let path = app.profile.data.join("settings.json");
        for already_unlocked in [false, true] {
            for &code in &CODE[..CODE.len() - 1] {
                key(&mut app, &mut ctx, code)?;
            }
            if already_unlocked {
                key(&mut app, &mut ctx, 13)?;
            }
            let before = fs::read(&path)?;
            // Allow reads but deny atomic replacement of this test profile.
            let guard = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&path)?;
            let action = if already_unlocked {
                Event::Click("space.enable".into())
            } else {
                Event::Key(Key {
                    code: 13,
                    ..Default::default()
                })
            };
            app.event(&mut ctx, action)?;
            drop(guard);
            assert_eq!(fs::read(&path)?, before);
            assert_eq!(app.settings.space_unlocked, already_unlocked);
            assert_eq!(app.theme, Theme::Light);
            assert!(!app.discovery.active());
            assert!(app.dialog.is_some());
            key(&mut app, &mut ctx, 27)?;
            assert!(app.dialog.is_none());
        }
        Ok(())
    }

    #[test]
    fn mistake_timeout_and_hold_can_retry_without_refocusing() {
        let mut d = Discovery::default();
        let k = |code| Key {
            code,
            ..Default::default()
        };
        assert_eq!(d.press(k(38), 1., true), Reaction::Handled);
        d.press(k(38), 1.1, true);
        assert_eq!(d.progress, 1);
        d.release(38);
        d.press(k(37), 1.2, true);
        d.release(37);
        assert_eq!(d.progress, 0);
        d.press(k(38), 2., true);
        d.release(38);
        d.press(k(38), 5.2, true);
        d.release(38);
        assert_eq!(d.progress, 1);
        d.suspend();
        assert_eq!(d.progress, 0);
        for (i, n) in CODE.into_iter().enumerate() {
            let outcome = d.press(k(n), 6. + i as f64 * 0.15, true);
            d.release(n);
            assert_eq!(
                outcome,
                if i == CODE.len() - 1 {
                    Reaction::Unlocked
                } else {
                    Reaction::Handled
                }
            );
        }
        assert!(d.active());
        d.reset();
        assert!(!d.active());
    }
}
