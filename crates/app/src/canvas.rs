//! Shared canvas solver for preview, committed pages, drawer and navigation.
//! All coordinates are in logical units. No captured pixel or DPI is persisted.
use crate::theme::{BoxFrame, Custom, Page, Slot};
use std::{collections::BTreeSet, path::PathBuf};
use tt_ui::{Point, Rect, r};
pub const GAP: f32 = 6.;
pub const STEP: f32 = 8.;
pub const LEFT: u8 = 1;
pub const TOP: u8 = 2;
pub const RIGHT: u8 = 4;
pub const BOTTOM: u8 = 8;

#[derive(Clone, Debug)]
pub struct Block {
    pub id: String,
    pub rect: Rect,
    pub slots: Vec<Slot>,
    pub min_w: f32,
    pub min_h: f32,
}
#[derive(Default, Clone, Debug)]
pub struct Board {
    pub blocks: Vec<Block>,
    pub viewport: Rect,
    pub height: f32,
    pub offset: f32,
}

fn clear(rect: Rect, others: &[Rect]) -> bool {
    others.iter().all(|item| {
        item.x + 0.001 >= rect.right() + GAP
            || item.right() + GAP <= rect.x + 0.001
            || item.y + 0.001 >= rect.bottom() + GAP
            || item.bottom() + GAP <= rect.y + 0.001
    })
}
fn clamp(rect: Rect, w: f32, h: f32) -> Rect {
    r(
        rect.x.clamp(0., (w - rect.w).max(0.)),
        rect.y.clamp(0., (h - rect.h).max(0.)),
        rect.w.min(w),
        rect.h,
    )
}

/// A closest valid placement has an axis aligned with a boundary, the desired
/// origin or a neighbour. Search those finite candidates in increasing cost.
fn closest(rect: Rect, others: &[Rect], w: f32, h: f32) -> Option<Rect> {
    if rect.h > h + 0.01 || rect.w > w + 0.01 {
        return None;
    }
    let base = clamp(rect, w, h);
    if clear(base, others) {
        return Some(base);
    }
    let mut xs = vec![base.x, 0., w - base.w];
    let mut ys = vec![base.y, 0.];
    if h.is_finite() {
        ys.push(h - base.h);
    }
    for item in others {
        xs.extend([item.right() + GAP, item.x - base.w - GAP]);
        ys.extend([item.bottom() + GAP, item.y - base.h - GAP]);
    }
    let mut best = f32::INFINITY;
    let mut found = None;
    for y in ys {
        if y < 0. || y + base.h > h + 0.001 {
            continue;
        }
        for &x in &xs {
            if x < 0. || x + base.w > w + 0.001 {
                continue;
            }
            let cost = (x - base.x).powi(2) + (y - base.y).powi(2);
            if cost >= best {
                continue;
            }
            let v = r(x, y, base.w, base.h);
            if clear(v, others) {
                best = cost;
                found = Some(v);
            }
        }
    }
    found
}

fn place(blocks: &mut [Block], width: f32, limit: f32, priority: Option<usize>) -> bool {
    let mut placed = Vec::new();
    let mut displaced = Vec::new();
    for i in priority
        .into_iter()
        .chain((0..blocks.len()).filter(|i| Some(*i) != priority))
    {
        let block = &mut blocks[i];
        let rect = block.rect;
        if (block.slots[0].frame.is_some() || priority.is_some())
            && rect.bottom() <= limit + 0.001
            && clear(rect, &placed)
        {
            placed.push(rect);
        } else {
            displaced.push(i);
        }
    }
    for i in displaced {
        let Some(rect) = closest(blocks[i].rect, &placed, width, limit) else {
            return false;
        };
        placed.push(rect);
        blocks[i].rect = rect;
    }
    true
}
pub fn arrange(
    profile: &Custom,
    page: Page,
    viewport: Rect,
    mut measure: impl FnMut(&[Slot], f32) -> f32,
) -> Board {
    let w = viewport.w.max(1.);
    let mut blocks: Vec<Block> = Vec::new();
    for slot in profile.slots(page).filter(|slot| !slot.hidden) {
        if let Some(last) = blocks.last_mut()
            && last.id == slot.block()
        {
            last.slots.push(slot.clone());
            continue;
        }
        blocks.push(Block {
            id: slot.block().into(),
            slots: vec![slot.clone()],
            rect: Rect::default(),
            min_w: 0.,
            min_h: 0.,
        })
    }
    let mut space = 0.;
    let mut over = false;
    let (mut row_x, mut row_y, mut row_bottom) = (0., 0., 0f32);
    for block in &mut blocks {
        let slot = &block.slots[0];
        let min_w = block
            .slots
            .iter()
            .map(|s| s.module().minimum())
            .fold(1., f32::max)
            .min(w);
        let (x, y, width, preferred_height) = if let Some(f) = slot.frame {
            let fscale = (w + GAP) / (f.reference_width + GAP);
            (
                f.x * fscale,
                f.y,
                (f.width + GAP) * fscale - GAP,
                f.height.min(viewport.h),
            )
        } else {
            (0., 0., (w + GAP) * (slot.span as f32) / 3. - GAP, 0.)
        };
        let width = width.clamp(min_w, w);
        let min_h = measure(&block.slots, width).max(1.);
        let height = preferred_height.max(min_h);
        let (x, y) = if slot.frame.is_none() {
            if row_x + width > w + 0.1 {
                row_x = 0.;
                row_y = row_bottom + GAP;
            }
            let point = (row_x, row_y);
            row_x += width + GAP;
            row_bottom = row_bottom.max(row_y + height);
            point
        } else {
            (x, y)
        };
        block.rect = clamp(r(x, y, width, height), w, 16384.);
        block.min_h = min_h;
        block.min_w = min_w;
        over |= block.rect.bottom() > viewport.h;
        space += width * block.rect.h;
    }
    if over && space <= w * viewport.h {
        let mut trial = blocks.clone();
        if place(&mut trial, w, viewport.h, None) {
            blocks = trial;
        } else {
            place(&mut blocks, w, f32::INFINITY, None);
        }
    } else {
        place(&mut blocks, w, f32::INFINITY, None);
    }
    let top = blocks
        .iter()
        .map(|b| b.rect.y)
        .fold(f32::INFINITY, f32::min);
    if top >= viewport.h {
        for b in &mut blocks {
            b.rect.y -= top;
        }
    }
    let height = blocks.iter().map(|b| b.rect.bottom()).fold(0., f32::max);
    Board {
        blocks,
        viewport,
        height,
        offset: 0.,
    }
}

impl Board {
    pub fn at(&self, id: &str) -> Option<usize> {
        self.blocks
            .iter()
            .position(|b| b.id == id || b.slots.iter().any(|s| s.id == id))
    }
    pub fn store(&self, custom: &mut Custom) {
        for block in &self.blocks {
            for slot in custom.modules.iter_mut().filter(|s| s.block() == block.id) {
                slot.frame = Some(BoxFrame::new(block.rect, self.viewport.w));
            }
        }
    }
    pub fn frame(&self, slot: &str) -> Option<Rect> {
        self.at(slot).map(|i| self.blocks[i].rect)
    }
    pub fn rect(&self, b: &Block) -> Rect {
        b.rect.shift(self.viewport.x, self.viewport.y - self.offset)
    }
    pub fn edit(&self, index: usize, proposal: Rect) -> Option<Self> {
        let mut next = self.clone();
        let block = next.blocks.get_mut(index)?;
        let width = self.viewport.w;
        let height = self.viewport.h.max(self.height);
        block.rect = clamp(
            r(
                proposal.x,
                proposal.y,
                proposal.w.max(block.min_w),
                proposal.h.max(block.min_h),
            ),
            width,
            height,
        );
        if !place(&mut next.blocks, width, height, Some(index)) {
            return None;
        }
        Some(next)
    }
    pub fn drag(&self, index: usize, edge: u8, delta: Point, snap: bool) -> Option<Self> {
        let b = &self.blocks[index];
        let base = b.rect;
        let grid = if snap { STEP } else { 1. };
        let align = |number: f32| (number / grid).round() * grid;
        let (dx, dy) = (delta.x, delta.y);
        let w = self.viewport.w;
        let h = self.height.max(self.viewport.h);
        let mut rect = base;
        if edge == 0 {
            if dx.abs() > 0.01 {
                rect.x = align(base.x + dx);
            }
            if dy.abs() > 0.01 {
                rect.y = align(base.y + dy);
            }
        } else {
            if edge & LEFT != 0 {
                rect.x = align(base.x + dx).clamp(0., (base.right() - b.min_w).max(0.));
                rect.w = base.right() - rect.x;
            }
            if edge & RIGHT != 0 {
                rect.w =
                    (align(base.right() + dx) - base.x).clamp(b.min_w, (w - base.x).max(b.min_w));
            }
            if edge & TOP != 0 {
                rect.y = align(base.y + dy).clamp(0., (base.bottom() - b.min_h).max(0.));
                rect.h = base.bottom() - rect.y;
            }
            if edge & BOTTOM != 0 {
                rect.h =
                    (align(base.bottom() + dy) - base.y).clamp(b.min_h, (h - base.y).max(b.min_h));
            }
        }
        self.edit(index, rect)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Layout,
    Library,
    Wallpaper,
}
// Automatic/free is a page-local editing mode. Undo must restore the tools
// along with the corresponding geometry, without adding UI flags to v1 files.
struct Snapshot {
    draft: Custom,
    automatic: BTreeSet<Page>,
}

pub struct Studio {
    pub draft: Custom,
    original: Custom,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    automatic: BTreeSet<Page>,
    pub gesture: Option<(Custom, Board)>,
    pub selected: String,
    pub page: Page,
    pub tab: Tab,
    pub tools: Point,
    pub collapsed: bool,
    pub preview: bool,
    pub scroll: f32,
    pub limit: f32,
    pub invalid: bool,
    pub fields: [String; 4],
    pub bounds: Rect,
    pub return_page: Page,
    pub tool_origin: Point,
    pub moved: bool,
    pub restore_tools: bool,
    pub failed_wallpaper: Option<PathBuf>,
    pub library_drag: Option<(String, Point)>,
    pub free: bool,
    pub wallpaper_only: bool,
    pub more: bool,
    pub last_click: f64,
    pub over: Option<(String, bool, bool)>,
    pub pointer: Option<Point>,
    pub control: Option<Rect>,
    pub field_owner: String,
    pub invalidated: bool,
    pub scroll_start: f32,
}
impl Studio {
    pub fn new(profile: Custom, from: Page) -> Self {
        // Untouched pages start ready to drag. An existing layout with only
        // spans and no frames was saved using automatic placement.
        let automatic: BTreeSet<Page> = Page::CUSTOM
            .into_iter()
            .filter(|&page| {
                profile.changed(page) && !profile.slots(page).any(|s| s.frame.is_some())
            })
            .collect();
        Self {
            draft: profile.clone(),
            original: profile,
            undo: vec![],
            redo: vec![],
            gesture: None,
            selected: "clock".into(),
            page: Page::Home,
            tab: Tab::Layout,
            tools: tt_ui::pt(12., 12.),
            collapsed: false,
            preview: false,
            scroll: 0.,
            limit: 0.,
            invalid: false,
            fields: Default::default(),
            bounds: Rect::default(),
            return_page: from,
            tool_origin: Default::default(),
            library_drag: None,
            free: !automatic.contains(&Page::Home),
            automatic,
            moved: false,
            restore_tools: false,
            failed_wallpaper: None,
            wallpaper_only: false,
            more: false,
            last_click: -1.,
            over: None,
            pointer: None,
            control: None,
            field_owner: String::new(),
            invalidated: true,
            scroll_start: 0.,
        }
    }
    pub fn dirty(&self) -> bool {
        self.draft != self.original
    }
    fn push(&mut self, old: Custom) {
        if self.undo.len() == 100 {
            self.undo.remove(0);
        }
        self.undo.push(Snapshot {
            draft: old,
            automatic: self.automatic.clone(),
        });
        self.redo.clear();
    }
    pub fn change(&mut self, edit: impl FnOnce(&mut Custom)) {
        let old = self.draft.clone();
        edit(&mut self.draft);
        self.draft = std::mem::take(&mut self.draft).normalized();
        if self.draft != old && self.gesture.is_none() {
            self.push(old);
        }
    }
    pub fn begin(&mut self, board: &Board) {
        self.moved = false;
        self.gesture = Some((self.draft.clone(), board.clone()));
        self.invalid = false;
    }
    pub fn end(&mut self, cancel: bool) {
        self.control = None;
        self.over = None;
        self.pointer = None;
        self.library_drag = None;
        if let Some((before, _)) = self.gesture.take() {
            if cancel || self.invalid {
                self.draft = before;
            } else if before != self.draft {
                self.push(before);
            }
        }
        self.invalid = false;
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        self.free = !self.automatic.contains(&page);
    }
    pub fn reset_modes(&mut self) {
        self.automatic.clear();
        self.free = true;
    }
    pub fn toggle_mode(&mut self) {
        self.free = !self.free;
        if self.free {
            self.automatic.remove(&self.page);
        } else {
            self.automatic.insert(self.page);
        }
    }
    fn restore_snapshot(&mut self, snapshot: Snapshot) -> Snapshot {
        let previous = Snapshot {
            draft: std::mem::replace(&mut self.draft, snapshot.draft),
            automatic: std::mem::replace(&mut self.automatic, snapshot.automatic),
        };
        self.set_page(self.page);
        self.wallpaper_only &= self.has_wallpaper();
        previous
    }
    pub fn has_wallpaper(&self) -> bool {
        self.draft.wallpaper.path.is_some() && self.failed_wallpaper != self.draft.wallpaper.path
    }
    pub fn editing_layout(&self) -> bool {
        !self.preview && !self.wallpaper_only
    }
    pub fn undo(&mut self) {
        self.end(true);
        if let Some(previous) = self.undo.pop() {
            let current = self.restore_snapshot(previous);
            self.redo.push(current);
        }
    }
    pub fn redo(&mut self) {
        self.end(true);
        if let Some(next) = self.redo.pop() {
            let current = self.restore_snapshot(next);
            self.undo.push(current);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tt_ui::pt;
    #[test]
    fn all_modules_restore_and_cannot_collide() {
        let mut p = Custom::default();
        for w in [160., 320., 480., 964., 1440.] {
            let area = r(0., 0., w, 720.);
            let layout = arrange(&p, Page::Home, area, |_, _| 80.);
            layout.store(&mut p);
            for b in &layout.blocks {
                assert!(b.rect.x >= 0. && b.rect.right() <= w + 0.001);
                assert!(clear(
                    b.rect,
                    &layout
                        .blocks
                        .iter()
                        .filter(|other| other.id != b.id)
                        .map(|b| b.rect)
                        .collect::<Vec<_>>()
                ));
            }
            for edge in [0, 1, 2, 4, 8, 5, 10, 9, 6] {
                for delta in [pt(250., -500.), pt(-180., 36.), pt(57., 0.)] {
                    if let Some(changed) = layout.drag(0, edge, delta, true) {
                        let moved = changed.blocks[0].rect;
                        assert!(moved.x >= 0. && moved.y >= 0. && moved.right() <= w + 0.001);
                        assert!(clear(
                            moved,
                            &changed
                                .blocks
                                .iter()
                                .skip(1)
                                .map(|b| b.rect)
                                .collect::<Vec<_>>()
                        ));
                    }
                }
            }
        }
    }
    #[test]
    fn one_drag_is_one_undo_and_cancel_loses_nothing() {
        let mut studio = Studio::new(Custom::default(), Page::Settings);
        studio.begin(&Board::default());
        for i in 0..32 {
            studio.change(|p| p.wallpaper.blur = i as f32);
        }
        studio.end(false);
        assert!(studio.dirty());
        studio.undo();
        assert!(!studio.dirty() && !studio.can_undo());
        studio.redo();
        assert_eq!(studio.draft.wallpaper.blur, 31.);
        studio.begin(&Board::default());
        studio.change(|p| p.modules[0].hidden = true);
        studio.end(true);
        assert!(!studio.draft.modules[0].hidden);
    }
}
