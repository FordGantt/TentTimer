//! The floating studio edits an independent profile. Captured drags work from
//! one immutable initial board. Only an accepted drop contributes an undo entry.
use super::*;
use anyhow::ensure;
use canvas::{BOTTOM, LEFT, RIGHT, TOP, Tab};
use theme::{FITS, Slot};
#[cfg(test)]
mod tests;
mod tools;

fn find(draft: &Custom, id: &str) -> Option<usize> {
    draft.modules.iter().position(|s| s.id == id)
}
fn update_block(draft: &mut Custom, id: &str, operation: impl Fn(&mut Slot)) {
    let Some(i) = find(draft, id) else {
        return;
    };
    let group = draft.modules[i].block().to_owned();
    for m in draft.modules.iter_mut().filter(|m| m.block() == group) {
        operation(m);
    }
}
// A group moves together. Do not offer a page that would reject another
// member after the user has picked the destination or dropped the tile.
fn can_move(draft: &Custom, item: &Slot, page: Page) -> bool {
    item.module().can_place(page)
        && (item.group.is_none()
            || draft
                .modules
                .iter()
                .filter(|slot| slot.group == item.group)
                .all(|slot| slot.module().can_place(page)))
}
fn insert(draft: &mut Custom, id: &str, to: Page, target: Option<(&str, bool, bool)>) {
    let Some(i) = find(draft, id) else { return };
    if !can_move(draft, &draft.modules[i], to) {
        return;
    }
    let source = draft.modules[i].block().to_string();
    let mut moved: Vec<_> = draft
        .modules
        .iter()
        .filter(|s| s.block() == source)
        .cloned()
        .collect();
    let mut group = None;
    let target = target.and_then(|(name, after, join)| {
        let v = &draft.modules[find(draft, name)?];
        if v.page != to {
            return None;
        }
        Some((v.block().to_string(), after, join))
    });
    if target.as_ref().is_some_and(|(v, _, _)| v == &source) {
        return;
    }
    draft.modules.retain(|s| s.block() != source);
    let mut place = draft.modules.len();
    if let Some((dest, after, join)) = target
        && let Some(first) = draft.modules.iter().position(|v| v.block() == dest)
    {
        place = first;
        if after || join {
            place = draft
                .modules
                .iter()
                .rposition(|v| v.block() == dest)
                .unwrap()
                + 1;
        }
        if join {
            let existing = draft.modules[first].frame;
            group = Some((dest.clone(), existing));
            update_block(draft, &dest, |s| s.group = Some(dest.clone()));
        }
    }
    for slot in &mut moved {
        if slot.page != to {
            slot.page = to;
            slot.frame = None;
        }
        slot.hidden = false;
        if let Some((group, frame)) = &group {
            slot.group = Some(group.clone());
            slot.frame = *frame;
        }
    }
    draft.modules.splice(place..place, moved);
}

fn split(draft: &mut Custom, id: &str) {
    let Some(i) = find(draft, id) else { return };
    let old = draft.modules[i].block().to_string();
    let mut item = draft.modules.remove(i);
    item.group = None;
    item.frame = None;
    let end = draft
        .modules
        .iter()
        .rposition(|m| m.block() == old)
        .map_or(i, |i| i + 1);
    draft.modules.insert(end, item);
}
fn block_ids(profile: &Custom, page: Page) -> Vec<String> {
    let mut names: Vec<String> = profile
        .slots(page)
        .filter(|m| !m.hidden)
        .map(|m| m.block().to_owned())
        .collect();
    names.dedup();
    names
}
impl Studio {
    fn preview_mode(&mut self, preview: bool) {
        self.end(true);
        self.wallpaper_only = false;
        self.preview = preview;
        if preview {
            self.restore_tools = !self.collapsed && self.tab != Tab::Wallpaper;
            self.collapsed |= self.restore_tools;
        } else if self.restore_tools {
            self.collapsed = false;
            self.restore_tools = false;
        }
        self.invalidated = true;
    }

    fn accepts_box_input(&self) -> bool {
        self.editing_layout()
            && self.free
            && self.tab == Tab::Layout
            && self.field_owner == self.selected
            && self.gesture.is_none()
    }
    fn select(&mut self, id: &str) {
        self.selected = id.to_owned();
        self.invalidated = true;
    }
    fn refresh_fields(&mut self, board: &Board) {
        if !self.invalidated && self.field_owner == self.selected {
            return;
        }
        if let Some(rect) = board.frame(&self.selected) {
            self.fields = [rect.x, rect.y, rect.w, rect.h].map(|n| format!("{n:.0}"));
            self.field_owner = self.selected.clone();
            self.invalidated = false;
        }
    }
    fn edit_box(&mut self, board: &Board, proposal: Rect) {
        let Some(index) = board.at(&self.selected) else {
            return;
        };
        self.apply_edit(board, index, board.edit(index, proposal));
    }
    fn apply_edit(&mut self, board: &Board, index: usize, next: Option<Board>) {
        self.invalidated = true;
        self.invalid = next.is_none();
        // A blocked movement must not freeze all the auto-placed tiles.
        if let Some(next) = next
            && next.blocks[index].rect != board.blocks[index].rect
        {
            self.change(|c| next.store(c));
        }
    }
    fn hide(&mut self) {
        let Some(i) = find(&self.draft, &self.selected) else {
            return;
        };
        self.change(|c| {
            let m = &mut c.modules[i];
            m.hidden = true;
            m.group = None;
        });
        self.selected.clear();
        self.correct_selection();
    }
    fn correct_selection(&mut self) {
        if !self
            .draft
            .slots(self.page)
            .any(|s| s.id == self.selected && !s.hidden)
        {
            self.selected = self
                .draft
                .slots(self.page)
                .find(|s| !s.hidden)
                .map(|s| s.id.clone())
                .unwrap_or_default();
        }
        self.invalidated = true;
    }
    fn library_item(&self, id: &str) -> bool {
        self.draft.modules.iter().any(|s| {
            s.id == id && (s.hidden || s.page != self.page) && can_move(&self.draft, s, self.page)
        })
    }
    // Width belongs to the entire group, even if the selected tile allows
    // smaller values than one of its neighbours.
    fn min_span(&self, item: &Slot) -> usize {
        self.draft
            .slots(self.page)
            .filter(|slot| slot.block() == item.block())
            .map(|slot| slot.module().min_span as usize)
            .max()
            .unwrap_or(3)
    }
    fn restore(&mut self, id: &str) {
        let page = self.page;
        if !self.library_item(id) {
            return;
        }
        self.change(|c| insert(c, id, page, None));
        self.select(id);
    }
    fn nudge(&mut self, board: &Board, direction: usize, sizing: bool) {
        let Some(index) = board.at(&self.selected) else {
            return;
        };
        let delta = if self.draft.snap_to_grid {
            canvas::STEP
        } else {
            1.
        };
        let edge = if !sizing {
            0
        } else if direction % 2 == 0 {
            RIGHT
        } else {
            BOTTOM
        };
        let movement = [pt(-delta, 0.), pt(0., -delta), pt(delta, 0.), pt(0., delta)][direction];
        let next = board.drag(index, edge, movement, self.draft.snap_to_grid);
        self.apply_edit(board, index, next);
    }
    fn reorder(&mut self, command: &str) {
        let names = block_ids(&self.draft, self.page);
        let Some(m) = self.draft.modules.iter().find(|s| s.id == self.selected) else {
            return;
        };
        let Some(i) = names.iter().position(|name| name == m.block()) else {
            return;
        };
        let id = self.selected.clone();
        let page = self.page;
        if command == "split" {
            self.change(|c| split(c, &id));
        } else if command == "group" {
            if let Some(next) = names.get(i + 1) {
                self.change(|c| insert(c, next, page, Some((&id, true, true))));
            }
        } else {
            let before = command == "before";
            let Some(target) = names.get(if before { i.wrapping_sub(1) } else { i + 1 }) else {
                return;
            };
            self.change(|c| {
                for slot in c.modules.iter_mut().filter(|m| m.page == page) {
                    slot.frame = None;
                }
                insert(c, &id, page, Some((target, !before, false)));
            });
        }
        self.correct_selection();
    }
    fn swap_mode(&mut self, board: &Board) {
        let page = self.page;
        if self.free {
            self.change(|c| {
                for v in c.modules.iter_mut().filter(|m| m.page == page) {
                    v.frame = None;
                }
            });
        } else {
            self.change(|c| board.store(c));
        }
        self.toggle_mode();
        self.invalidated = true;
    }
    fn reset_layout(&mut self) {
        self.change(|c| {
            let standard = Custom::default();
            c.modules = standard.modules;
            c.snap_to_grid = true;
        });
        self.reset_modes();
        self.correct_selection();
    }
}
impl Desktop {
    pub fn open_studio(&mut self, ctx: &mut Context) {
        if self.studio.is_some() || self.editor.is_some() {
            return;
        }
        let mut profile = self.custom.clone();
        if self.settings.custom_theme_id.is_none() {
            profile.base_theme = match self.settings.theme.as_str() {
                "Light" => "Light",
                "Dark" | "Space" => "Dark",
                _ => "System",
            }
            .into();
        }
        let mut studio = Studio::new(profile, self.page);
        studio.correct_selection();
        self.studio = Some(studio);
        self.guide.query.clear();
        self.scroll = Scroll::default();
        self.board = Default::default();
        self.menu = None;
        self.discovery.reset();
        self.notice = None;
        ctx.focus("");
        self.sync_theme(ctx.now);
    }
    pub fn exit_studio(&mut self, ctx: &mut Context, save: bool) -> Result<()> {
        let Some(studio) = &mut self.studio else {
            return Ok(());
        };
        studio.end(true);
        if save {
            self.settings = studio.draft.save(&self.profile.data)?;
            self.custom = studio.draft.clone().normalized();
        }
        let page = studio.return_page;
        self.studio = None;
        self.menu = None;
        self.editor = None;
        self.scroll = Scroll::default();
        self.nav_scroll = Scroll::default();
        self.board = Default::default();
        self.navigate(page, ctx.now);
        self.sync_theme(ctx.now);
        self.reload_schedules()?;
        if save {
            self.notice(ctx, self.t("ThemeApplied"), None);
        }
        ctx.focus("");
        Ok(())
    }
    pub fn studio_resize(&mut self) {
        if let Some(s) = &mut self.studio {
            s.end(true);
            s.invalidated = true;
        }
    }
    fn studio_page(&mut self, page: Page) {
        let Some(s) = &mut self.studio else {
            return;
        };
        s.end(true);
        // Dock opposite the drawer/rail on section change. The user can still
        // drag or collapse the panel; never change the live viewport width.
        if page == Page::Navigation && s.page != page && s.tools.x < 248. {
            s.tools.x = f32::MAX;
        } else if s.page == Page::Navigation && page != s.page {
            s.tools.x = 12.;
        }
        s.set_page(page);
        s.scroll = 0.;
        s.preview_mode(false);
        s.correct_selection();
        self.editor = if page == Page::Editor {
            Some(Editor::new(self.time, None, PowerAction::Wake, -2.))
        } else {
            None
        };
        self.scroll = Scroll::default();
        self.nav_scroll = Scroll::default();
        self.board = Board::default();
    }
    pub(super) fn studio_wallpaper_failed(&mut self) {
        if let Some(s) = &mut self.studio {
            s.failed_wallpaper = s.draft.wallpaper.path.clone();
            s.wallpaper_only = false;
        }
    }
    pub fn replace_wallpaper(&mut self, ctx: &Context, path: PathBuf) -> Result<()> {
        ensure!(check_wallpaper(&path), "{}", self.t("ImageMissing"));
        // The async image service performs decoding. Only the external path is
        // committed; uninstall never receives it as a deletion target.
        if let Some(s) = &mut self.studio {
            self.wallpaper_revision = self.wallpaper_revision.wrapping_add(1);
            s.failed_wallpaper = None;
            s.change(|c| c.wallpaper.path = Some(path));
            s.tab = Tab::Wallpaper;
            s.scroll = 0.;
            s.collapsed = false;
        }
        self.sync_theme(ctx.now);
        Ok(())
    }
    pub fn studio_text(&mut self, id: &str, text: String) {
        if let Some(s) = &mut self.studio
            && s.accepts_box_input()
            && let Some(i) = field_index(id)
        {
            s.fields[i] = text;
        }
    }
    pub fn finish_studio_field(&mut self, _ctx: &mut Context, id: &str) -> Result<()> {
        let Some(i) = field_index(id) else {
            return Ok(());
        };
        let Some(s) = &mut self.studio else {
            return Ok(());
        };
        if !s.accepts_box_input() {
            return Ok(());
        }
        let Some(mut base) = self.board.frame(&s.selected) else {
            return Ok(());
        };
        s.invalidated = true;
        if let Ok(n) = s.fields[i].parse::<u32>() {
            let n = n.min(16_384) as f32;
            let old = [base.x, base.y, base.w, base.h][i];
            if n == old.round() {
                return Ok(());
            }
            let n = if s.draft.snap_to_grid {
                (n / canvas::STEP).round() * canvas::STEP
            } else {
                n
            };
            match i {
                0 => base.x = n,
                1 => base.y = n,
                2 => base.w = n,
                _ => base.h = n,
            }
            s.edit_box(&self.board, base);
        }
        Ok(())
    }
    pub fn studio_key(&mut self, ctx: &mut Context, k: Key) -> Result<()> {
        if k.code == 115 && !k.alt && !k.ctrl && !k.shift && !k.repeat {
            self.finish_studio_field(ctx, &ctx.focused.clone())?;
            if field_index(&ctx.focused).is_some() {
                ctx.focus("");
            }
        }
        let Some(s) = &mut self.studio else {
            return Ok(());
        };
        if k.code == 27 {
            if s.gesture.is_some() {
                s.end(true);
                s.invalidated = true;
            } else if field_index(&ctx.focused).is_some() {
                s.invalidated = true;
                s.refresh_fields(&self.board);
                ctx.focus("");
            } else if s.wallpaper_only {
                s.wallpaper_only = false;
            } else if s.preview {
                s.preview_mode(false);
            } else if s.more {
                s.more = false;
            } else {
                self.request_exit(ctx, Intent::Dismiss)?;
            }
        } else if k.code == 115 && !k.alt && !k.ctrl && !k.shift && !k.repeat {
            s.collapsed = !s.collapsed;
        } else if !s.free
            && k.alt
            && !k.ctrl
            && !k.shift
            && !s.preview
            && !s.wallpaper_only
            && matches!(k.code, 38 | 40)
        {
            s.reorder(if k.code == 38 { "before" } else { "after" });
        } else if ctx.focused == "studio.grip" && !k.alt && (37..=40).contains(&k.code) {
            let step = if k.shift { 1. } else { 12. };
            match k.code {
                37 => s.tools.x -= step,
                38 => s.tools.y -= step,
                39 => s.tools.x += step,
                _ => s.tools.y += step,
            }
        } else if k.shortcut('S') && s.gesture.is_none() {
            self.finish_studio_field(ctx, &ctx.focused.clone())?;
            self.exit_studio(ctx, true)?;
        } else if k.shortcut('Y') || (k.ctrl && !k.alt && k.shift && !k.repeat && k.is('Z')) {
            s.redo();
            s.correct_selection();
            self.sync_theme(ctx.now);
        } else if k.shortcut('Z') {
            s.undo();
            s.correct_selection();
            self.sync_theme(ctx.now);
        } else if field_index(&ctx.focused).is_some() {
            if k.code == 13 {
                self.finish_studio_field(ctx, &ctx.focused.clone())?;
                ctx.focus("");
            }
        } else if !s.preview && !s.wallpaper_only && !s.collapsed {
            if k.code == 46 && s.tab == Tab::Layout {
                s.hide();
            } else if (37..=40).contains(&k.code) && s.free && s.tab == Tab::Layout {
                s.nudge(&self.board, k.code as usize - 37, k.shift);
            }
        }
        Ok(())
    }
}
fn field_index(id: &str) -> Option<usize> {
    id.strip_prefix("studio.box.")?
        .parse::<usize>()
        .ok()
        .filter(|&n| n < 4)
}
fn page_id(page: Page) -> String {
    format!("{page:?}")
}
fn page_from_id(value: &str) -> Option<Page> {
    Page::CUSTOM.into_iter().find(|&p| page_id(p) == value)
}

impl Desktop {
    pub fn studio_click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        let Some(s) = &mut self.studio else {
            return Ok(());
        };
        let Some(cmd) = id.strip_prefix("studio.") else {
            return Ok(());
        };
        if !s.editing_layout()
            && matches!(
                cmd.split('.').next(),
                Some(
                    "free"
                        | "hide"
                        | "group"
                        | "split"
                        | "before"
                        | "after"
                        | "library"
                        | "snap"
                        | "density"
                        | "span"
                        | "move"
                        | "member"
                        | "reset"
                )
            )
        {
            return Ok(());
        }
        if !cmd.starts_with("more") {
            s.more = false;
        }
        match cmd {
            "save" => return self.exit_studio(ctx, true),
            "close" | "cancel" => return self.request_exit(ctx, Intent::Dismiss),
            "collapse" => s.collapsed = !s.collapsed,
            "preview" => s.preview_mode(!s.preview),
            "only" if s.has_wallpaper() => {
                if !s.wallpaper_only
                    && !s
                        .draft
                        .wallpaper
                        .path
                        .as_deref()
                        .is_some_and(check_wallpaper)
                {
                    self.studio_wallpaper_failed();
                    anyhow::bail!("{}", self.t("ImageMissing"));
                }
                s.wallpaper_only = !s.wallpaper_only;
            }
            "more" => s.more = !s.more,
            "reset" => {
                s.change(|c| *c = Custom::default());
                s.correct_selection();
                s.reset_modes();
            }
            "reset.layout" => s.reset_layout(),
            "undo" => {
                s.undo();
                s.correct_selection();
            }
            "redo" => {
                s.redo();
                s.correct_selection();
            }
            "snap" => s.change(|c| c.snap_to_grid = !c.snap_to_grid),
            "free" => s.swap_mode(&self.board),
            "hide" => s.hide(),
            "group" | "before" | "after" | "split" => s.reorder(cmd),
            "page" | "move" => {
                let active = cmd == "page";
                let selected = s.draft.modules.iter().find(|m| m.id == s.selected);
                let options = Page::CUSTOM
                    .into_iter()
                    .filter(|&page| {
                        active || selected.is_some_and(|item| can_move(&s.draft, item, page))
                    })
                    .map(|page| (page_id(page), self.lang.t(page.name())))
                    .collect();
                self.menu = Some(Menu::new(id, options, page_id(s.page), ctx.now));
            }
            "fit" => {
                let fits = FITS
                    .into_iter()
                    .map(|name| (name.to_owned(), self.lang.t(&format!("Fit{name}"))))
                    .collect();
                self.menu = Some(Menu::new(id, fits, s.draft.wallpaper.fit.clone(), ctx.now));
            }
            "open" => {
                if let Some(path) = pick_file(ctx.hwnd, FileKind::Wallpaper) {
                    self.replace_wallpaper(ctx, path)?;
                }
            }
            "remove" => {
                s.wallpaper_only = false;
                s.change(|c| c.wallpaper.path = None);
            }
            "tab.0" | "tab.1" | "tab.2" => {
                s.tab = match cmd {
                    "tab.0" => Tab::Layout,
                    "tab.1" => Tab::Library,
                    _ => Tab::Wallpaper,
                };
                s.scroll = 0.;
                if s.tab != Tab::Wallpaper {
                    s.preview_mode(false);
                }
            }
            _ if cmd.starts_with("base.") => {
                let choice = match cmd {
                    "base.1" => "Light",
                    "base.2" => "Dark",
                    _ => "System",
                };
                s.change(|c| c.base_theme = choice.to_owned());
            }
            _ if cmd.starts_with("density.") || cmd.starts_with("span.") => {
                let Some((key, n)) = cmd.split_once('.') else {
                    return Ok(());
                };
                let Some(i) = find(&s.draft, &s.selected) else {
                    return Ok(());
                };
                let first = if key == "span" {
                    let min = s.min_span(&s.draft.modules[i]);
                    if s.free || min >= 3 {
                        return Ok(());
                    }
                    min
                } else {
                    1
                };
                let size = first + n.parse::<usize>()?.min(2);
                if size > 3 {
                    return Ok(());
                }
                let size = size as i32;
                let id = s.selected.clone();
                s.change(|c| {
                    if key == "density" {
                        if let Some(i) = find(c, &id) {
                            c.modules[i].size = size;
                        }
                    } else {
                        update_block(c, &id, |m| {
                            m.span = size;
                            m.frame = None;
                        });
                    }
                });
                s.invalidated = true;
            }
            _ if cmd.starts_with("member.") => {
                s.select(&cmd[7..]);
            }
            _ if cmd.starts_with("library.") => {
                s.restore(&cmd[8..]);
            }
            _ => {}
        }
        self.sync_theme(ctx.now);
        Ok(())
    }

    pub fn pick_studio(&mut self, ctx: &mut Context, key: &str, value: &str) -> Result<()> {
        let Some(s) = &mut self.studio else {
            return Ok(());
        };
        match key {
            "studio.page" => {
                if let Some(page) = page_from_id(value) {
                    self.studio_page(page);
                }
            }
            "studio.move" if s.editing_layout() => {
                if let Some(page) = page_from_id(value)
                    && s.page != page
                    && s.draft
                        .slots(s.page)
                        .any(|item| item.id == s.selected && can_move(&s.draft, item, page))
                {
                    let name = s.selected.clone();
                    s.change(|c| insert(c, &name, page, None));
                    self.studio_page(page);
                }
            }
            "studio.fit" if FITS.contains(&value) => {
                s.change(|c| c.wallpaper.fit = value.to_owned())
            }
            _ => {}
        }
        self.sync_theme(ctx.now);
        Ok(())
    }
    pub fn studio_drag(
        &mut self,
        ctx: &Context,
        id: &str,
        phase: DragPhase,
        origin: Point,
        p: Point,
    ) -> Result<()> {
        let Some(s) = &mut self.studio else {
            return Ok(());
        };
        let Some(cmd) = id.strip_prefix("studio.") else {
            return Ok(());
        };
        let delta = pt(p.x - origin.x, p.y - origin.y);
        let moved = delta.x.abs().max(delta.y.abs()) > 2.;
        let end = phase == DragPhase::End;
        let cancel = phase == DragPhase::Cancel;
        let begin = phase == DragPhase::Begin;
        if cmd == "grip" {
            if begin {
                s.tool_origin = s.tools;
                s.moved = false;
            }
            if cancel {
                s.tools = s.tool_origin;
                return Ok(());
            }
            s.moved |= moved;
            if s.moved {
                s.tools = pt(s.tool_origin.x + delta.x, s.tool_origin.y + delta.y);
                s.last_click = -1.;
            } else if end {
                if ctx.now - s.last_click < 0.46 {
                    s.collapsed = !s.collapsed;
                    s.last_click = -1.;
                } else {
                    s.last_click = ctx.now;
                }
            }
            return Ok(());
        }
        if cmd == "scroll" {
            if begin {
                s.scroll_start = s.scroll;
            }
            if let Some(track) = self.anchors.get(id) {
                let h = (track.h * track.h / (track.h + s.limit)).max(36.);
                s.scroll = if cancel {
                    s.scroll_start
                } else {
                    (s.scroll_start + delta.y * s.limit / (track.h - h).max(1.)).clamp(0., s.limit)
                };
            }
            return Ok(());
        }
        if let Some(param) = cmd.strip_prefix("range.") {
            if begin {
                s.begin(&self.board);
                s.control = self.anchors.get(id).copied();
            } else if s.gesture.is_none() {
                return Ok(());
            }
            if let Some(track) = s.control
                && !cancel
            {
                let percent = (((p.x - track.x) / track.w).clamp(0., 1.) * 100.).round() / 100.;
                match param {
                    "opacity" => s.draft.wallpaper.opacity = percent,
                    "blur" => s.draft.wallpaper.blur = (32. * percent).round(),
                    "overlay" => s.draft.wallpaper.overlay = percent,
                    _ => {}
                }
            }
            if end || cancel {
                s.end(cancel);
            }
            return Ok(());
        }
        if !s.editing_layout() {
            return Ok(());
        }
        let library = cmd.strip_prefix("library.");
        let (key, edge) = if let Some(k) = library {
            (k, 0)
        } else {
            let Some((edge, k)) = cmd.strip_prefix("drag.").and_then(|s| s.split_once('.')) else {
                return Ok(());
            };
            (k, edge.parse::<u8>()?)
        };
        if begin {
            if library.is_none() {
                s.select(key);
                s.tab = Tab::Layout;
                s.scroll = 0.;
            } else if s.library_item(key) {
                s.library_drag = Some((key.to_owned(), p));
            } else {
                return Ok(());
            }
            s.begin(&self.board);
            return Ok(());
        }
        let Some((original, board)) = &s.gesture else {
            return Ok(());
        };
        let on_canvas = board.viewport.contains(p) && !s.bounds.contains(p);
        let place = pt(
            p.x - board.viewport.x,
            p.y - board.viewport.y + board.offset,
        );
        let shifted =
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(16) < 0 };
        s.pointer = Some(p);
        s.over = None;
        if cancel {
            s.end(true);
            s.invalidated = true;
            return Ok(());
        }
        if moved {
            s.moved = true;
            let initial = original.clone();
            let board = board.clone();
            s.draft = initial;
            s.invalid = false;
            let over = board
                .blocks
                .iter()
                .find(|b| b.rect.contains(place) && !b.slots.iter().any(|m| m.id == key));
            if library.is_some() || !s.free || edge == 0 && shifted {
                if !on_canvas {
                    s.invalid = true;
                } else if let Some(other) = over {
                    let middle = (place.y - other.rect.y) / other.rect.h;
                    let join = shifted || (!s.free && (0.27..0.73).contains(&middle));
                    s.over = Some((other.id.clone(), middle >= 0.5, join));
                }
                if let Some(lib) = &mut s.library_drag {
                    lib.1 = p;
                }
                if end && !s.invalid {
                    insert(
                        &mut s.draft,
                        key,
                        s.page,
                        s.over
                            .as_ref()
                            .map(|(id, after, group)| (id.as_str(), *after, *group)),
                    );
                    s.draft = std::mem::take(&mut s.draft).normalized();
                    if library.is_some()
                        && s.free
                        && !s.over.as_ref().is_some_and(|v| v.2)
                        && let Some(index) = find(&s.draft, key)
                    {
                        let slot = &s.draft.modules[index];
                        let w = slot.module().minimum().max(250.).min(board.viewport.w);
                        let h = 80.;
                        let area = r(
                            (place.x - w / 2.).clamp(0., board.viewport.w - w),
                            (place.y - h / 2.)
                                .clamp(0., (board.height.max(board.viewport.h) - h).max(0.)),
                            w,
                            h,
                        );
                        let frame = theme::BoxFrame::new(area, board.viewport.w);
                        update_block(&mut s.draft, key, |m| m.frame = Some(frame));
                    }
                    s.select(key);
                }
            } else if let Some(index) = board.at(key) {
                if let Some(next) = board.drag(index, edge, delta, s.draft.snap_to_grid) {
                    if next.blocks[index].rect != board.blocks[index].rect {
                        next.store(&mut s.draft);
                    }
                    s.invalidated = true;
                } else {
                    s.invalid = true;
                }
            }
        } else if s.moved {
            // Returning inside the drag threshold must discard the previous
            // preview. A returned library tile is not a click to add it.
            s.draft.clone_from(original);
            s.invalid = false;
            s.invalidated = true;
            s.pointer = None;
        } else if end && library.is_some() {
            s.restore(key);
        }
        if end {
            s.end(false);
            s.invalidated = true;
        }
        Ok(())
    }
}
