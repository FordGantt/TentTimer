//! The layout editor previews the same widgets and viewport as the live page.
//! A single packing pass supplies rectangles to painting, input and snapping.
use super::*;
use crate::theme::Slot;
use canvas::GAP;

fn inset(slot: &Slot) -> f32 {
    match slot.module().template {
        template if template.starts_with("nav.") || template.starts_with("quick.") => 2.,
        "clock" => 0.,
        _ => match slot.size {
            1 => 7.,
            3 => 18.,
            _ => 12.,
        },
    }
}
impl Desktop {
    fn slot_height(&self, ui: &Ui, slot: &Slot, width: f32) -> f32 {
        let pad = inset(slot);
        let w = (width - 2. * pad).max(1.);
        let key = slot.module().template;
        let density = slot.size as f32 - 2.;
        let body = match key {
            "clock" => {
                if w < 410. {
                    142. + density * 16.
                } else {
                    166. + density * 21.
                }
            }
            "schedules" => self.row_height(w) * self.visible_rows(slot.page).len() as f32,
            "filter" | "clear" => 44.,
            t if t.starts_with("quick.") => 60. + density * 8.,
            t if t.starts_with("nav.") => 48. + density * 6.,
            t if t.starts_with("edit.") => self
                .editor
                .as_ref()
                .map_or(48., |e| e.part_height(ui, t, w)),
            _ if slot.module().page == Page::About => self.about_height(ui, key, w),
            _ => {
                self.setting_height(ui, key, w)
                    + if key == "wakeInfo" && self.capabilities.supports_modern_standby() {
                        self.setting_height(ui, "modern", w)
                    } else {
                        0.
                    }
            }
        };
        (if key == "schedules" {
            body.max(112.)
        } else {
            body
        }) + pad * 2.
    }
    pub fn board_for(&self, ui: &Ui, profile: &Custom, page: Page, view: Rect) -> Board {
        canvas::arrange(profile, page, view, |slots, w| {
            slots
                .iter()
                .map(|s| self.slot_height(ui, s, w))
                .sum::<f32>()
                + GAP * (slots.len() - 1) as f32
        })
    }
    pub fn free_section(&mut self, ui: &mut Ui, page: Page, view: Rect) {
        let mut board = self.board_for(ui, self.appearance(), page, view);
        let edit = self.editing(page);
        let scroll = match page {
            Page::Editor => &mut self.editor.as_mut().expect("editor viewport").scroll,
            Page::Navigation => &mut self.nav_scroll,
            _ => &mut self.scroll,
        };
        scroll.fit(view.h, board.height);
        board.offset = scroll.offset;
        if page == Page::Navigation {
            ui.wheel("nav.wheel", view);
            scroll.bar(ui, "nav.scroll", view.shift(8., 0.));
        }
        ui.clip(view.inset(-2.));
        if edit && self.studio.as_ref().is_some_and(|s| !s.preview && s.free) {
            let base = opacity(ui.p.primary, 34);
            let light = opacity(ui.p.primary, 13);
            for col in 0..=(view.w / canvas::STEP) as usize {
                let x = view.x + canvas::STEP * col as f32;
                ui.line(
                    pt(x, view.y),
                    pt(x, view.bottom()),
                    if col % 4 == 0 { base } else { light },
                    0.8,
                );
            }
            let start = (board.offset / canvas::STEP) as usize;
            for row in start..=start + (view.h / canvas::STEP) as usize + 1 {
                let y = view.y + canvas::STEP * row as f32 - board.offset;
                ui.line(
                    pt(view.x, y),
                    pt(view.right(), y),
                    if row % 4 == 0 { base } else { light },
                    0.8,
                );
            }
        }
        if board.blocks.is_empty() {
            ui.text(
                view.top(122.),
                ui.t("EmptyBoard"),
                15.,
                ui.p.muted,
                400,
                Align::Center,
            );
        }
        for block in &board.blocks {
            let card = board.rect(block);
            if card.intersect(view).empty() {
                continue;
            }
            let mut y = card.y;
            let group = block.slots.len() > 1;
            let kind = block.slots[0].module().template;
            let framed = group
                || !matches!(kind, "clock" | "version" | "about.guide")
                    && !kind.starts_with("nav.")
                    && !kind.starts_with("quick.");
            if framed {
                ui.fill(card, 19., ui.p.surface);
                ui.outline(card.inset(0.45), 19., ui.p.outline, 0.9);
            }
            ui.clip(card);
            for (i, s) in block.slots.iter().enumerate() {
                let h = if i + 1 == block.slots.len() {
                    (card.bottom() - y).max(0.)
                } else {
                    self.slot_height(ui, s, card.w)
                };
                let b = r(card.x, y, card.w, h).inset(inset(s));
                if !b.intersect(view).empty() {
                    if i > 0 {
                        ui.rule(card.x + 10., y - GAP / 2., card.w - 20.);
                    }
                    self.draw_slot(ui, s, b, view);
                }
                y += h + GAP;
            }
            ui.unclip();
        }
        ui.unclip();
        if edit {
            self.board = board;
        }
    }
    fn draw_slot(&mut self, ui: &mut Ui, s: &Slot, b: Rect, view: Rect) {
        let key = s.module().template;
        match key {
            "clock" => self.clock(ui, b),
            "filter" => self.filters(ui, b.mid(b.w, 44.), s.page),
            "schedules" => self.rows(ui, b, &self.visible_rows(s.page), s.page, view),
            "clear" => {
                let enabled = self.plans.iter().any(|e| e.kind == EntryKind::Past);
                ui.button(
                    "history.clear",
                    b.mid(b.w, 43.),
                    ui.t("ClearPast"),
                    "Delete",
                    if enabled {
                        Button::Danger
                    } else {
                        Button::Disabled
                    },
                );
            }
            "nav.create" => self.create_button(ui, b, b.w < 114.),
            "wakeInfo" if self.capabilities.supports_modern_standby() => {
                let h = self.setting_height(ui, key, b.w);
                self.setting_part(ui, key, b.top(h));
                self.setting_part(ui, "modern", b.last(b.h - h));
            }
            _ if key.starts_with("nav.") => {
                if let Some(target) = dashboard::nav_page(&key[4..]) {
                    self.nav_row(ui, b, target, self.page, b.w < 114.);
                }
            }
            _ if key.starts_with("quick.") => {
                if let Some(a) = dashboard::action_index(&key[6..]) {
                    self.quick(ui, b, a);
                }
            }
            _ if key.starts_with("edit.") => self.edit_part(ui, key, b),
            _ if s.module().page == Page::About => self.about_part(ui, key, b),
            _ => self.setting_part(ui, key, b),
        }
    }
}
