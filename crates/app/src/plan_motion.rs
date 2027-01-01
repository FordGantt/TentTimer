//! Animate only the visible schedule rows. The scheduler, clock and list order
//! always use the committed values, even on the first frame after a toggle.
use crate::Page;
use tt_ui::{Rect, r};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Layout {
    pub page: Page,
    pub rect: Rect,
    pub view: Rect,
    pub height: f32,
    pub count: usize,
}

impl Layout {
    fn slots(self) -> std::ops::Range<usize> {
        let first = ((self.view.y - self.rect.y) / self.height).floor() as usize;
        let end = ((self.view.bottom() - self.rect.y) / self.height).ceil() as usize;
        first..end.min(self.count)
    }

    // Don't animate all the way through a long, scrolled list. Stop immediately
    // beyond the visible edge, without moving the user's scroll position.
    fn target(self, slot: usize) -> f32 {
        (self.rect.y + slot as f32 * self.height)
            .clamp(self.view.y - self.height, self.view.bottom())
    }
}

struct Row {
    id: Uuid,
    slot: usize,
    from: f32,
    y: f32,
}

#[derive(Default)]
pub(super) struct PlanMotion {
    layout: Option<Layout>,
    pending: Option<Uuid>,
    rows: Vec<Row>,
    timing: Option<(f64, f64)>,
}

impl PlanMotion {
    pub fn toggled(&mut self, id: Uuid) {
        self.pending = Some(id);
    }

    /// Start timing on the first paint after the successful write. A second
    /// toggle begins at the last *painted* positions, including a departing row.
    fn begin(&mut self, layout: Layout, now: f64, active: Uuid, id: &impl Fn(usize) -> Uuid) {
        self.timing = None;
        let Some(i) = self.rows.iter().position(|row| row.id == active) else {
            return;
        };
        self.rows[..=i].rotate_right(1);
        let origin = self.rows[0].slot;
        for row in &mut self.rows {
            if id(row.slot) != row.id {
                // Only the toggled plan can jump several slots. A neighbour
                // moving further indicates an unrelated change to the list.
                let mut range = if row.id == active {
                    0..layout.count
                } else {
                    row.slot.saturating_sub(1)..(row.slot + 2).min(layout.count)
                };
                let Some(slot) = range.find(|&slot| id(slot) == row.id) else {
                    return; // Filter or external edit invalidated this arrangement.
                };
                row.slot = slot;
            }
            row.from = row.y;
        }
        let down = self.rows[0].slot > origin;
        // A neighbour entering the viewport starts one row beyond its endpoint.
        for slot in layout.slots() {
            if !self.rows.iter().any(|row| row.slot == slot) {
                let from = layout.target(slot) + if down { layout.height } else { -layout.height };
                self.rows.push(Row {
                    id: id(slot),
                    slot,
                    from,
                    y: from,
                });
            }
        }
        let distance = self
            .rows
            .iter()
            .map(|row| (row.from - layout.target(row.slot)).abs())
            .fold(0., f32::max);
        if distance >= 0.5 {
            // Match the original 240–365 ms, distance-sensitive slide.
            self.timing = Some((
                now,
                (0.235 + f64::from(distance) * 0.00038).clamp(0.24, 0.365),
            ));
        }
    }

    pub fn arrange(
        &mut self,
        layout: Layout,
        now: Option<f64>,
        id: impl Fn(usize) -> Uuid,
    ) -> bool {
        let pending = self.pending.take();
        if self.layout.replace(layout) == Some(layout)
            && let Some(now) = now
        {
            if let Some(active) = pending {
                self.begin(layout, now, active, &id);
            }
            if let Some((start, duration)) = self.timing
                && now < start + duration
                && self.rows.iter().all(|row| row.id == id(row.slot))
            {
                let t = ((now - start) / duration).max(0.) as f32;
                let progress = t * t * (3. - 2. * t);
                for row in &mut self.rows {
                    row.y = row.from + (layout.target(row.slot) - row.from) * progress;
                }
                return true;
            }
        }
        self.timing = None;
        self.rows.clear();
        self.rows.extend(layout.slots().map(|slot| {
            let y = layout.target(slot);
            Row {
                id: id(slot),
                slot,
                from: y,
                y,
            }
        }));
        false
    }

    /// Each track has the same height. An overlap can therefore only cut a
    /// strip from the top or bottom. Clip both paint and hit regions instead of
    /// painting an opaque card over the wallpaper while two rows cross.
    pub fn visible(
        &self,
        layout: Layout,
    ) -> impl Iterator<Item = (usize, Uuid, Rect, Option<Rect>)> {
        self.rows.iter().enumerate().filter_map(move |(i, row)| {
            let body = r(layout.rect.x, row.y, layout.rect.w, layout.height);
            let clip = if self.timing.is_some() {
                let mut top = row.y.max(layout.view.y);
                let mut bottom = body.bottom().min(layout.view.bottom());
                for above in &self.rows[..i] {
                    if above.y < row.y {
                        top = top.max(above.y + layout.height);
                    } else {
                        bottom = bottom.min(above.y);
                    }
                }
                if bottom <= top {
                    return None;
                }
                Some(r(body.x, top, body.w, bottom - top))
            } else {
                None
            };
            Some((row.slot, row.id, body, clip))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Sandbox, spec, tap};
    use crate::{Desktop, PowerAction, Schedule};
    use anyhow::Result;
    use tt_ui::{Context, Event, Locale, Style, Theme, Ui, View, WindowSpec, test_regions};

    fn list(count: usize) -> Layout {
        Layout {
            page: Page::Home,
            rect: r(10., 80., 600., count as f32 * 91.),
            view: r(10., 10., 600., 420.),
            height: 91.,
            count,
        }
    }

    #[test]
    fn rapid_reversal_starts_from_last_frame_and_swaps_through_clear_clips() {
        let mut motion = PlanMotion::default();
        let layout = list(3);
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let initial = |i: usize| [a, b, c][i];
        let paused = |i: usize| [a, c, b][i];
        assert!(!motion.arrange(layout, Some(0.), initial));
        motion.toggled(b);
        assert!(motion.arrange(layout, Some(1.), paused));
        assert!(motion.arrange(layout, Some(1.11), paused));
        let before = motion.rows[0].y;
        assert!(before > layout.target(1) && before < layout.target(2));
        let masks = motion
            .visible(layout)
            .map(|(_, _, _, clip)| clip.unwrap())
            .collect::<Vec<_>>();
        assert!((masks[0].h - layout.height).abs() < 0.001);
        assert!(masks[2].h < layout.height);
        assert!(masks[0].intersect(masks[2]).h < 0.001);
        motion.toggled(b);
        assert!(motion.arrange(layout, Some(1.16), initial));
        assert_eq!(motion.rows[0].y, before);
        assert!(motion.arrange(layout, Some(1.26), initial));
        assert!(motion.rows[0].y < before);
        assert!(!motion.arrange(layout, Some(1.60), initial));
        assert_eq!(motion.rows[1].y, layout.target(1));
        assert!(motion.visible(layout).all(|(_, _, _, clip)| clip.is_none()));
    }

    #[test]
    fn alternating_switches_keep_each_plan_at_its_own_position() {
        let mut motion = PlanMotion::default();
        let layout = list(3);
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let idle = [a, b, c];
        motion.arrange(layout, Some(0.), |i| idle[i]);
        let mut now = 1.;
        for (active, order) in [
            (b, [a, c, b]),
            (a, [c, a, b]),
            (b, [b, c, a]),
            (c, [b, a, c]),
            (a, idle),
        ] {
            let before = motion.rows.iter().map(|r| (r.id, r.y)).collect::<Vec<_>>();
            motion.toggled(active);
            motion.arrange(layout, Some(now), |i| order[i]);
            for row in &motion.rows {
                assert!(before.contains(&(row.id, row.y)));
                assert_eq!(order[row.slot], row.id);
            }
            for _ in 0..5 {
                now += 0.020;
                motion.arrange(layout, Some(now), |i| order[i]);
                let mut painted = Vec::new();
                for (_, _, body, clip) in motion.visible(layout) {
                    let part = clip.unwrap_or(body);
                    assert!(painted.iter().all(|&other| part.intersect(other).h < 0.001));
                    painted.push(part);
                }
            }
        }
        assert!(!motion.arrange(layout, Some(now + 0.4), |i| idle[i]));
    }

    #[test]
    fn virtualized_slide_and_interruptions_keep_only_visible_targets() {
        let layout = list(1000);
        let initial = |i: usize| Uuid::from_u128(i as u128);
        let reordered = |i: usize| initial((i + 1) % layout.count);
        for changed in [
            Layout {
                page: Page::Upcoming,
                ..layout
            },
            Layout {
                view: layout.view.shift(0., 15.),
                ..layout
            },
            Layout {
                rect: layout.rect.left(460.),
                height: 129.,
                ..layout
            },
            Layout { count: 2, ..layout },
        ] {
            let mut motion = PlanMotion::default();
            assert!(!motion.arrange(layout, Some(0.), initial));
            motion.toggled(initial(0));
            assert!(motion.arrange(layout, Some(1.), reordered));
            assert_eq!(motion.rows.len(), layout.slots().len() + 1);
            assert_eq!(motion.rows[0].slot, 999);
            assert!(motion.arrange(layout, Some(1.16), reordered));
            assert!(motion.rows[0].y > layout.rect.y && motion.rows[0].y < layout.view.bottom());
            assert!(!motion.arrange(changed, Some(1.20), reordered));
            assert_eq!(motion.rows.len(), changed.slots().len());
        }
    }

    #[test]
    fn reduced_motion_or_unchanged_order_does_not_queue_frames() {
        let mut motion = PlanMotion::default();
        let layout = list(2);
        let id = |i: usize| Uuid::from_u128(i as u128);
        assert!(!motion.arrange(layout, Some(0.), id));
        motion.toggled(id(0));
        assert!(!motion.arrange(layout, Some(1.), id));
        motion.toggled(id(0));
        assert!(!motion.arrange(layout, None, |i| id(1 - i)));
        assert_eq!(motion.rows[1].id, id(0));
        assert_eq!(motion.rows[1].y, layout.target(1));
    }

    struct Animated(Desktop, f64);
    impl View for Animated {
        fn style(&self) -> Style {
            self.0.style()
        }
        fn draw(&mut self, ui: &mut Ui) {
            ui.now = self.1;
            ui.motion = true;
            self.0.paint(ui);
        }
        fn event(&mut self, ctx: &mut Context, event: Event) -> Result<()> {
            self.0.event(ctx, event)
        }
    }

    // Recreate the host's reversed hit test at the centre of the moving switch.
    fn switch_y(view: &mut Animated, window: &WindowSpec, id: &str, time: f64) -> f32 {
        view.1 = time;
        let hits = test_regions(window, view);
        let track = hits.iter().find(|(key, _)| key == id).unwrap().1;
        assert!((track.h - 28.).abs() < 0.001);
        let topmost = hits
            .iter()
            .rev()
            .find(|(_, area)| area.contains(track.center()))
            .unwrap();
        assert_eq!(topmost.0, id);
        track.cy()
    }

    #[test]
    fn schedule_switch_follows_live_rows_in_both_directions() -> Result<()> {
        let (_root, mut app, mut ctx) = Sandbox::desktop()?;
        ctx.motion = true;
        for hour in [7, 12, 19] {
            app.scheduler.save(&Schedule {
                action: PowerAction::Sleep,
                name: format!("Plan {hour}"),
                time: chrono::NaiveTime::from_hms_opt(hour, 0, 0).unwrap(),
                ..Default::default()
            })?;
        }
        app.reload_schedules()?;
        let id = app.plans[1].schedule.as_ref().unwrap().id;
        let button = format!("plan.toggle.{id}");
        let mut view = Animated(app, 1.);
        for (width, lang, theme, custom) in [
            (1200., "zh-Hans", Theme::Light, false),
            (476., "ar", Theme::Dark, false),
            (1000., "en", Theme::Space, false),
            (1200., "zh-Hans", Theme::Light, true),
        ] {
            view.0.lang = Locale::new(lang);
            view.0.theme = theme;
            if custom {
                view.0.settings.theme = "Custom".into();
                view.0.custom.modules.retain(|m| m.id == "schedules");
            }
            let window = spec(width, 1000.);
            let old = switch_y(&mut view, &window, &button, 1.);
            for (start, target) in [(2., 2), (3., 1)] {
                let previous = switch_y(&mut view, &window, &button, start);
                tap(&mut view.0, &mut ctx, &button)?;
                assert_eq!(view.0.plans[target].schedule.as_ref().unwrap().id, id);
                assert_eq!(switch_y(&mut view, &window, &button, start), previous);
                let mut y = previous;
                for step in 1..=16 {
                    let next = switch_y(&mut view, &window, &button, start + step as f64 * 0.02);
                    assert!(if target == 2 { next >= y } else { next <= y });
                    y = next;
                }
                assert!((y - previous).abs() >= 90.);
                assert!(view.0.plan_motion.timing.is_none());
            }
            assert_eq!(switch_y(&mut view, &window, &button, 4.), old);
        }
        Ok(())
    }
}
