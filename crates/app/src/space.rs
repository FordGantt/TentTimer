//! Local discovery state. No hook or event retention outside the About view.
use std::f32::consts::TAU;
use tt_ui::{Align, Button, Key, SPACE, Ui, ease, opacity, pt, r};
const CODE: [u32; 11] = [38, 38, 40, 40, 37, 39, 37, 39, 66, 65, 13];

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
    dismiss: Option<f64>,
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
    pub fn release(&mut self, code: u32) {
        if let Some(i) = CODE.iter().position(|n| *n == code) {
            self.held &= !(1 << i);
        }
    }
    pub fn active(&self) -> bool {
        self.invite.is_some()
    }
    pub fn in_progress(&self, now: f64) -> bool {
        self.progress > 0 && now - self.last < 3. || now < self.retry
    }
    pub fn suspend(&mut self) {
        self.held = 0;
        self.progress = 0;
        self.retry = 0.;
        if self.invite.is_none() {
            self.anim = None;
        }
    }
    fn pose(&self, now: f64) -> Option<Pose> {
        let (key, start, origin) = self.anim?;
        let t = ((now - start) as f32
            / match key {
                13 => 0.20,
                0 => 0.19,
                _ => 0.10,
            })
        .max(0.);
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
                    angle: TAU * ease(t),
                    ..origin.toward(Pose::default(), ease(t * 5.))
                });
            }
            _ => {
                return Some(Pose {
                    x: 9. * (2. * TAU * t).sin() * (1. - t),
                    ..Default::default()
                });
            }
        };
        Some(if t < 0.5 {
            origin.toward(peak, ease(2. * t))
        } else {
            peak.toward(Pose::default(), ease(2. * t - 1.))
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
        if motion {
            self.anim = Some((if matched { key.code } else { 0 }, now, prev));
        }
        if !matched {
            self.progress = 0;
            self.retry = now + 3.;
            return Reaction::Handled;
        }
        self.last = now;
        self.progress += 1;
        if self.progress == CODE.len() {
            self.progress = 0;
            self.invite = Some(if motion { now + 0.18 } else { now - 1. });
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
    pub fn dismiss(&mut self, now: f64, motion: bool) {
        if motion {
            self.dismiss = Some(now);
        } else {
            self.reset();
        }
    }
    pub fn invitation(&mut self, ui: &mut Ui) {
        let Some(at) = self.invite else {
            return;
        };
        let t = (ui.now - at) as f32;
        let leaving = self
            .dismiss
            .map_or(1., |start| 1. - ease((ui.now - start) as f32 / 0.24));
        if leaving <= 0. {
            self.reset();
            return;
        }
        ui.modal();
        ui.cover("", ui.bounds());
        if t < 0.9 || self.dismiss.is_some() {
            ui.animate();
        }
        let glow = ease(t / 0.46) * leaving;
        let a = (255. * glow) as u8;
        ui.fill(ui.bounds(), 0., opacity(0xff080e20, a));
        ui.sky(ui.bounds(), true, glow);
        if t <= 0.05 {
            return;
        }
        let e = ease((t - 0.05) / 0.58) * leaving;
        let c = |color| opacity(color, (255. * e) as u8);
        let x = ui.w * 0.5;
        let y = ui.h * 0.5 + (1. - e) * 38.;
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
        if t >= 0.21 {
            let old = (ui.p, ui.theme);
            ui.p = SPACE;
            ui.theme = tt_ui::Theme::Space;
            let width = ((ui.w - 58.) * 0.5).min(176.);
            ui.button(
                "space.enable",
                r(x - width - 7., y + 76., width, 48.),
                ui.t("SpaceEnable"),
                "Space",
                Button::Primary,
            );
            ui.button(
                "space.later",
                r(x + 7., y + 76., width, 48.),
                ui.t("SpaceLater"),
                "",
                Button::Outline,
            );
            (ui.p, ui.theme) = old;
            ui.fill(
                r(x - width - 10., y + 74., 2. * width + 20., 52.),
                27.,
                opacity(0xff080e20, ((1. - ease((t - 0.21) / 0.36)) * 255.) as _),
            );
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
        d.dismiss(8., false);
        assert!(!d.active());
    }
}
