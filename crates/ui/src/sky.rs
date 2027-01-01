use crate::{Draw, Gradient, Rect, Ui, opacity, pt, r};

fn noise(mut seed: u32) -> f32 {
    seed = seed.wrapping_mul(0x9e37_79b9);
    seed ^= seed >> 16;
    seed = seed.wrapping_mul(0x21f0_aaad);
    seed ^= seed >> 15;
    (seed & 65535) as f32 / 65535.
}
impl Ui<'_> {
    /// Small, deterministic stars limited to the visible header and nav. The
    /// central panel is opaque. Unlock uses the entire window.
    pub fn sky(&mut self, area: Rect, full: bool, alpha: f32) {
        let opacity_level = (255. * alpha.clamp(0., 1.)) as u8;
        let height = if full {
            area.h
        } else {
            area.h.min((area.h * 0.255).clamp(112., 215.))
        };
        let band = r(area.x, area.y, area.w, height);
        self.gradient(
            band,
            0.,
            [
                opacity(0xed1a1e39, opacity_level),
                opacity(0xaf151b36, opacity_level),
                0x00101931,
            ],
            Gradient::Vertical,
        );
        let elapsed = if self.motion { self.now as f32 } else { 0. };
        let mut offset = pt(0., 0.);
        if self.motion {
            self.frame.parallax = true;
            let p = self.pointer.unwrap_or_else(|| area.center());
            let dx = ((p.x - area.cx()) / area.w.max(1.) * 2.).clamp(-1., 1.);
            let dy = ((p.y - area.cy()) / area.h.max(1.) * 2.).clamp(-1., 1.);
            offset.x = self.tween("sky.x", dx, 0.18);
            offset.y = self.tween("sky.y", dy, 0.18);
        }
        if self.motion {
            self.repaint_in(if self.active { 250 } else { 1000 });
        }
        if !full {
            let mut plane = |near, dx: f32, dy: f32, a: f32| {
                self.frame.cmds.push(Draw::Stars(
                    r(
                        area.x - 10. + dx,
                        area.y - 7. + dy,
                        area.w + 20.,
                        height + 14.,
                    ),
                    near,
                    (a * alpha).clamp(0., 1.),
                ));
            };
            plane(
                false,
                1.65 * offset.x + 2. * (elapsed * 0.095).sin(),
                1.2 * offset.y + (elapsed * 0.13).sin(),
                1.,
            );
            plane(
                true,
                4.2 * offset.x + 3. * (elapsed * 0.165).sin(),
                2.8 * offset.y + 1.8 * (elapsed * 0.17).sin(),
                0.88 + 0.12 * (elapsed * 0.98).cos(),
            );
            return;
        }
        self.clip(area);
        let count = (band.w * height / 440.).clamp(52., 1500.) as u32;
        let colors = [0xffe5eaff, 0xff92c5fb, 0xfff5f4ff, 0xffc0aaff, 0xffb1dcff];
        for i in 0..count {
            let depth = noise(45 + i * 5).powi(3);
            let x = (noise(42 + i * 5) * area.w
                + elapsed * (0.105 + depth * 0.31)
                + offset.x * (2. + depth * 6.))
                .rem_euclid(area.w.max(1.));
            let y = (noise(43 + i * 5) * height + offset.y * (1. + depth * 3.))
                .rem_euclid(height.max(1.));
            let size = 0.38 + depth * (0.53 + noise(44 + i * 5) * 0.68);
            let intensity = 0.26 + noise(39 + i * 5) * 0.46 + depth * 0.13;
            let twinkle = if i % 9 == 0 {
                0.18 * (elapsed * 0.6 + i as f32).cos()
            } else {
                0.
            };

            let a = (opacity_level as f32 * (intensity + twinkle)) as u8;
            let c = colors[i as usize % colors.len()];
            let pos = pt(area.x + x, area.y + y);
            if i % 37 == 0 && a > 90 {
                self.dot(pos, size * 3.4, opacity(c, a / 7));
            }
            self.dot(pos, size, opacity(c, a));
        }
        self.unclip();
    }
}
