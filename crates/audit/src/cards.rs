use crate::{date::local, icon, model::*};
use std::sync::Arc;
use tt_scheduler::PowerAction;
use tt_ui::*;

#[derive(Default)]
pub(crate) struct Scroll {
    pub offset: f32,
    limit: f32,
    scale: f32,
    drag_start: f32,
}

impl Scroll {
    pub fn bar(&mut self, ui: &mut Ui, view: Rect, total: f32) {
        self.limit = (total - view.h).max(0.);
        self.offset = self.offset.clamp(0., self.limit);
        if self.limit <= 0. || view.h < 30. {
            return;
        }
        let h = (view.h * view.h / total).max(28.);
        self.scale = self.limit / (view.h - h);
        let thumb = r(view.right() - 9., view.y + self.offset / self.scale, 12., h);
        ui.drag("scrollbar", thumb, Cursor::Normal);
        ui.fill(
            thumb.pad(3.5, 0.),
            3.,
            if ui.hovered("scrollbar") || ui.pressed("scrollbar") {
                ui.p.muted
            } else {
                ui.p.strong_outline
            },
        );
    }

    pub fn event(&mut self, event: &Event, height: f32) {
        let next = match event {
            Event::Wheel(_, steps) => self.offset - steps * 52.,
            Event::Drag(id, phase, from, to) if id == "scrollbar" => {
                if *phase == DragPhase::Begin {
                    self.drag_start = self.offset
                }
                if *phase == DragPhase::Cancel {
                    self.drag_start
                } else {
                    self.drag_start + (to.y - from.y) * self.scale
                }
            }
            Event::Key(key) if !key.alt && !key.ctrl => match key.code {
                33 => self.offset - height,
                34 => self.offset + height,
                35 => self.limit,
                36 => 0.,
                38 => self.offset - 36.,
                40 => self.offset + 36.,
                _ => return,
            },
            _ => return,
        };
        self.offset = next.clamp(0., self.limit);
    }
}

struct App {
    title: String,
    status: String,
    image: Option<Option<Raster>>,
}

pub(crate) struct Card {
    pub record: Arc<ShutdownLog>,
    pub expanded: bool,
    pub deletion: String,
    pub disclosure: String,
    title: String,
    time: String,
    due: Option<String>,
    apps: Vec<App>,
    popup: bool,
    geometry: Geometry,
}

#[derive(Default)]
struct Geometry {
    width: f32,
    title_h: f32,
    time_h: f32,
    due_h: f32,
    result_h: f32,
    count_h: f32,
    partial_h: f32,
    rows: Vec<(f32, f32)>,
}

fn measured(ui: &Ui, s: &str, w: f32, size: f32) -> f32 {
    ui.measure(s, size, w.max(1.)).1.ceil() + 2.
}

fn label(ui: &mut Ui, rect: Rect, text: &str, size: f32, ink: Color, weight: u16) {
    if rect.h > size * 1.9 {
        ui.wrap(rect, text, size, ink);
    } else {
        ui.text(rect, text, size, ink, weight, Align::Start);
    }
}

impl Card {
    pub fn new(record: Arc<ShutdownLog>, l: &Locale, popup: bool, expanded: bool) -> Self {
        let mut title = l.t(&format!("{:?}", record.action));
        if !record.task_name.is_empty() && record.task_name != title {
            title.push_str(" · ");
            title.push_str(&record.task_name);
        }
        let time = l.format("Audit.Time", &[&local(l, record.detected_at)]);
        let due = record
            .scheduled_for
            .map(|at| l.format("Audit.Due", &[&local(l, at)]));
        let apps = record
            .snapshot
            .applications
            .iter()
            .take(if popup { 5 } else { MAX_APPLICATIONS })
            .map(|app| App {
                title: if app.name.is_empty() {
                    app.process.clone()
                } else {
                    app.name.clone()
                },
                status: format!(
                    "{} · {}",
                    app.process,
                    l.get(&format!("Audit.{:?}", app.status))
                ),
                image: None,
            })
            .collect();
        Self {
            title,
            time,
            due,
            apps,
            popup,
            expanded,
            deletion: format!("delete-{}", record.id.simple()),
            disclosure: format!("expand-{}", record.id.simple()),
            geometry: Geometry::default(),
            record,
        }
    }

    fn measure(&mut self, ui: &Ui, w: f32, summary_w: f32, note: &str, count: &str) {
        if self.geometry.width == w {
            return;
        }
        let mut g = Geometry {
            width: w,
            title_h: measured(ui, &self.title, summary_w, 16.).max(23.),
            time_h: measured(ui, &self.time, summary_w, 13.),
            due_h: self
                .due
                .as_ref()
                .map_or(0., |s| measured(ui, s, summary_w, 13.) + 1.),
            result_h: measured(ui, note, w, 13.),
            ..Geometry::default()
        };
        if self.record.result != ShutdownRequest::Simulated {
            g.count_h = measured(ui, count, w, 14.);
            if self.record.snapshot.incomplete {
                g.partial_h = measured(ui, ui.l.get("Audit.Incomplete"), w, 13.) + 4.;
            }
            g.rows = self
                .apps
                .iter()
                .map(|app| {
                    (
                        measured(ui, &app.title, w - 48., 14.).max(20.),
                        measured(ui, &app.status, w - 48., 12.5).max(18.),
                    )
                })
                .collect();
        }
        self.geometry = g;
    }

    /// Returns vertical extent even when the entire card is off-screen.
    /// Only visible app rows decode their icon, at most once for the page.
    pub fn draw(&mut self, ui: &mut Ui, view: Rect, y: f32) -> f32 {
        let edge = if view.w >= 420. { 16. } else { 12. };
        let w = view.w - 2. * edge;
        let right = if self.popup { 0. } else { 82. };
        let left = if w < 320. && !self.popup { 0. } else { 52. };
        let summary_w = (w - left - right).max(1.);
        let note = ui.t(&format!("Audit.{:?}", self.record.result));
        let count = ui.fmt("Audit.Count", &[&self.record.snapshot.applications.len()]);
        self.measure(ui, w, summary_w, &note, &count);
        let g = &self.geometry;
        let summary_h = (g.title_h + 3. + g.time_h + g.due_h).max(42.);
        let mut h = 2. * edge + summary_h;
        if self.expanded {
            h += 22. + g.result_h;
            if self.record.result != ShutdownRequest::Simulated {
                h += 10. + g.count_h + g.partial_h;
                h += g.rows.iter().map(|(a, b)| a + b + 12.).sum::<f32>();
            }
        }
        let card = r(view.x, y, view.w, h);
        if card.intersect(view).empty() {
            return h;
        }
        let p = ui.p;
        ui.fill(card, 18., p.surface);
        ui.outline(card, 18., p.outline, 1.);
        let content = card.inset(edge);
        let head = content.top(summary_h);
        if left != 0. {
            let badge = head.left(40.).top(40.);
            let (ink, fill) = if self.record.action == PowerAction::Restart {
                (p.restart, p.restart_soft)
            } else {
                (p.primary, p.primary_soft)
            };
            ui.fill(badge, 14., fill);
            ui.icon(
                badge.mid(22., 22.),
                &format!("{:?}", self.record.action),
                ink,
            );
        }
        let meta = head.skip(left).cut(right);
        label(ui, meta.top(g.title_h), &self.title, 16., p.ink, 600);
        label(
            ui,
            meta.top(g.time_h).shift(0., g.title_h + 3.),
            &self.time,
            13.,
            p.muted,
            400,
        );
        if let Some(due) = &self.due {
            label(ui, meta.last(g.due_h), due, 13., p.muted, 400);
        }
        if !self.popup {
            ui.icon_button(
                &self.disclosure,
                head.end(76.).left(36.).top(36.),
                if self.expanded { "Up" } else { "Down" },
                ui.t("Audit.View"),
            );
            let delete = head.end(36.).top(36.);
            ui.hit(&self.deletion, delete);
            ui.state(&self.deletion, delete, 18.);
            ui.icon(delete.mid(18., 18.), "Delete", p.danger);
            ui.tip(&self.deletion, ui.t("Delete"));
        }
        if !self.expanded {
            return h;
        }

        ui.rule(content.x, head.bottom() + 10., w);
        let mut top = head.bottom() + 22.;
        label(
            ui,
            r(content.x, top, w, g.result_h),
            &note,
            13.,
            if self.record.result == ShutdownRequest::Failed {
                p.danger
            } else {
                p.muted
            },
            400,
        );
        if self.record.result == ShutdownRequest::Simulated {
            return h;
        }
        top += g.result_h + 10.;
        label(ui, r(content.x, top, w, g.count_h), &count, 14., p.ink, 600);
        top += g.count_h;
        if g.partial_h > 0. {
            label(
                ui,
                r(content.x, top + 4., w, g.partial_h - 4.),
                &ui.t("Audit.Incomplete"),
                13.,
                p.warning,
                400,
            );
            top += g.partial_h;
        }
        for (i, (title_h, status_h)) in g.rows.iter().copied().enumerate() {
            let row = r(content.x, top + 10., w, title_h + status_h + 2.);
            top = row.bottom();
            if row.intersect(view).empty() {
                continue;
            }
            let app = &mut self.apps[i];
            let emblem = row.left(36.).mid(36., 36.);
            ui.fill(emblem, 12., p.subtle);
            let image = app.image.get_or_insert_with(|| {
                self.record.snapshot.applications[i]
                    .icon_png
                    .as_deref()
                    .and_then(icon::decode)
            });
            if let Some(image) = image {
                ui.raster(emblem.mid(24., 24.), image.clone());
            } else {
                ui.icon(emblem.mid(20., 20.), "System", p.muted);
            }
            label(ui, row.skip(48.).top(title_h), &app.title, 14., p.ink, 600);
            label(
                ui,
                row.skip(48.).last(status_h),
                &app.status,
                12.5,
                p.muted,
                400,
            );
        }
        h
    }
}
