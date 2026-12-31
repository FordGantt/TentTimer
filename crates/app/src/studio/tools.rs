use super::*;
use std::collections::HashMap;
type Anchors = HashMap<String, Rect>;

fn centered(ui: &mut Ui, area: Rect, text: &str, size: f32, c: Color) {
    let font = (size * (area.w - 5.) / ui.width(text, size).max(1.)).clamp(10., size);
    ui.text(area, text, font, c, 500, Align::Center);
}
fn icon(ui: &mut Ui, k: &str, area: Rect, symbol: &str, tip: &str, on: bool, active: bool) {
    if active {
        ui.fill(area, 16., ui.p.primary_soft);
    }
    if on {
        ui.hit(k, area);
        ui.state(k, area, 16.);
        ui.tip(k, ui.t(tip));
    }
    ui.icon(
        area.mid(20., 20.),
        symbol,
        if active {
            ui.p.on_soft
        } else if on {
            ui.p.muted
        } else {
            opacity(ui.p.muted, 90)
        },
    );
}
fn label_button(ui: &mut Ui, k: &str, symbol: &str, text: &str, b: Rect) {
    ui.hit(k, b);
    ui.state(k, b, 15.);
    ui.icon(b.left(36.).mid(18., 18.), symbol, ui.p.muted);
    ui.label(b.skip(42.), text, 13., ui.p.ink);
    ui.tip(k, text);
}
fn outline(ui: &mut Ui, rect: Rect) {
    for i in 1..=8 {
        ui.fill(
            rect.inset(-i as f32).shift(0., 1.),
            19. + i as f32,
            0x06051428,
        );
    }
    ui.fill(rect, 19., ui.p.surface);
    ui.outline(rect, 19., ui.p.outline, 1.);
}

impl Desktop {
    pub fn paint_studio(&mut self, ui: &mut Ui) {
        let Some(s) = &mut self.studio else { return };
        ui.modal();
        ui.cover("studio.surface", ui.bounds());
        let edit = s.editing_layout();
        if edit {
            s.refresh_fields(&self.board);
            handles(ui, s, &self.board);
        }
        let max_w = (ui.w - 18.).min(if ui.l.code.starts_with("zh") {
            250.
        } else {
            278.
        });
        let height = if s.collapsed {
            48.
        } else {
            (ui.h - 24.).min(752.)
        };
        s.tools.x = s.tools.x.clamp(5., ui.w - max_w - 5.);
        s.tools.y = s.tools.y.clamp(5., ui.h - height - 5.);
        let card = r(s.tools.x, s.tools.y, max_w, height);
        s.bounds = card;
        outline(ui, card);
        ui.cover("", card);
        ui.wheel("studio.tools", card);
        let head = card.pad(8., 0.).top(48.);
        ui.draggable_handle("studio.grip", head.cut(82.));
        ui.state("studio.grip", head.cut(82.), 12.);
        ui.tip("studio.grip", ui.t("MovePanel"));
        ui.icon(head.left(28.).mid(19., 19.), "Grip", ui.p.muted);
        ui.label(head.skip(30.).cut(89.), ui.t("StudioTitle"), 14., ui.p.ink);
        if s.dirty() {
            ui.dot(pt(head.right() - 87., head.cy()), 3., ui.p.primary);
        }
        icon(
            ui,
            "studio.collapse",
            head.end(78.).left(38.).mid(36., 36.),
            if s.collapsed { "Down" } else { "Up" },
            if s.collapsed {
                "ExpandTools"
            } else {
                "CollapseTools"
            },
            true,
            false,
        );
        ui.icon_button(
            "studio.close",
            head.end(38.).mid(36., 36.),
            "Close",
            ui.t("Close"),
        );
        if s.collapsed {
            return;
        }
        let inside = card.pad(11., 0.);
        let row = inside.top(36.).shift(0., 47.);
        for (i, (cmd, symbol, label, enabled, selected)) in [
            ("undo", "Undo", "Undo", s.can_undo(), false),
            ("redo", "Redo", "Redo", s.can_redo(), false),
            ("reset", "History", "ResetCustom", edit, false),
            if s.preview {
                ("preview", "Edit", "EditMode", true, true)
            } else {
                ("preview", "Preview", "PreviewMode", true, false)
            },
            (
                "more",
                "More",
                "Settings",
                edit || s.has_wallpaper(),
                s.more,
            ),
        ]
        .iter()
        .enumerate()
        {
            let w = row.w / 5.;
            icon(
                ui,
                &format!("studio.{cmd}"),
                r(row.x + i as f32 * w, row.y, w, 36.).mid(36., 36.),
                symbol,
                label,
                *enabled,
                *selected,
            );
        }
        let row = inside.top(38.).shift(0., 89.);
        let picker = if edit { row.cut(95.) } else { row };
        controls::chip(ui, "studio.page", picker, &ui.t(s.page.name()), "");
        self.anchors.insert("studio.page".into(), picker);
        if edit {
            let edit = row.end(89.);
            let color = if s.free { ui.p.primary } else { ui.p.muted };
            ui.fill(
                edit,
                19.,
                if s.free {
                    ui.p.primary_soft
                } else {
                    ui.p.subtle
                },
            );
            ui.outline(edit.inset(0.5), 19., color, 1.);
            ui.hit("studio.free", edit);
            ui.state("studio.free", edit, 19.);
            ui.icon(
                edit.left(25.).mid(14., 14.),
                if s.free { "Check" } else { "Free" },
                color,
            );
            centered(ui, edit.skip(21.).cut(4.), &ui.t("FreeLayout"), 12., color);
            ui.tip("studio.free", ui.t("FreeLayoutTip"));
        }
        let tabs = inside.top(49.).shift(0., 136.);
        for (n, (label, symbol, tab)) in [
            ("Layout", "Layout", Tab::Layout),
            ("Components", "Library", Tab::Library),
            ("Wallpaper", "Image", Tab::Wallpaper),
        ]
        .iter()
        .enumerate()
        {
            let b = r(tabs.x + n as f32 * tabs.w / 3., tabs.y, tabs.w / 3., tabs.h);
            let on = s.tab == *tab;
            let id = format!("studio.tab.{n}");
            if on {
                ui.fill(b, 17., ui.p.primary_soft);
            }
            ui.hit(&id, b);
            ui.state(&id, b, 17.);
            let c = if on { ui.p.on_soft } else { ui.p.muted };
            ui.icon(b.top(29.).mid(19., 19.), symbol, c);
            centered(ui, b.last(25.), &ui.t(label), 12., c);
        }
        let view = r(
            inside.x,
            tabs.bottom() + 6.,
            inside.w,
            card.bottom() - tabs.bottom() - 72.,
        );
        ui.clip(view.inset(-1.));
        let area = view.shift(0., -s.scroll);
        let body_h = match s.tab {
            Tab::Layout | Tab::Library if !edit => {
                let text = ui.t("LockedHint");
                let height = ui.measure(&text, 13., area.w - 16.).1 + 20.;
                ui.wrap(area.top(height).inset(8.), text, 13., ui.p.muted);
                height
            }
            Tab::Layout => layout(ui, s, area, &mut self.anchors),
            Tab::Library => library(ui, s, area),
            Tab::Wallpaper => wallpaper(ui, s, area, &mut self.anchors),
        };
        ui.unclip();
        s.limit = (body_h - view.h).max(0.);
        if s.scroll > s.limit {
            s.scroll = s.limit;
            ui.repaint_in(1);
        }
        if s.limit > 0. {
            let track = r(view.right() + 3., view.y, 6., view.h);
            let h = (track.h * track.h / (s.limit + track.h)).max(36.);
            let b = r(
                track.x,
                track.y + (track.h - h) * s.scroll / s.limit,
                track.w,
                h,
            );
            ui.drag("studio.scroll", b.pad(-2., 0.), Cursor::Normal);
            ui.fill(b, 3., ui.p.track);
            self.anchors.insert("studio.scroll".into(), track);
        }
        let bottom = inside.last(56.).top(40.);
        ui.rule(inside.x, bottom.y - 10., inside.w);
        let cancel = (ui.width(&ui.t("Cancel"), 14.) + 30.).clamp(68., 98.);
        ui.button(
            "studio.cancel",
            bottom.left(cancel),
            ui.t("Cancel"),
            "",
            Button::Text,
        );
        ui.button(
            "studio.save",
            bottom.skip(cancel + 3.),
            ui.t("ApplyCustom"),
            "",
            Button::Primary,
        );
        if s.more && (edit || s.has_wallpaper()) {
            ui.modal();
            ui.cover("studio.more", ui.bounds());
            let opt = r(
                inside.x,
                card.y + 89.,
                inside.w,
                if edit && s.has_wallpaper() { 110. } else { 61. },
            );
            outline(ui, opt);
            ui.cover("", opt);
            if edit {
                label_button(
                    ui,
                    "studio.reset.layout",
                    "History",
                    &ui.t("ResetLayout"),
                    opt.pad(7., 0.).top(45.).shift(0., 8.),
                );
            }
            if s.has_wallpaper() {
                label_button(
                    ui,
                    "studio.only",
                    if s.wallpaper_only { "Layout" } else { "Image" },
                    &ui.t(if s.wallpaper_only {
                        "ShowLayout"
                    } else {
                        "WallpaperOnly"
                    }),
                    opt.pad(7., 0.).last(45.).shift(0., -8.),
                );
            }
        }
    }
}

fn handles(ui: &mut Ui, s: &mut Studio, board: &Board) {
    ui.wheel("studio.surface", board.viewport);
    ui.clip(board.viewport.inset(-5.));
    let edges = if s.free { 5. } else { 0. };
    for block in &board.blocks {
        let b = board.rect(block);
        if b.intersect(board.viewport).empty() {
            continue;
        }
        let selected = block.slots.iter().any(|item| item.id == s.selected);
        let key = if selected { &s.selected } else { &block.id };
        let id = format!("studio.drag.0.{key}");
        let highlighted = ui.hovered(&id);
        let color = if s.invalid { ui.p.danger } else { ui.p.primary };
        let dragging = s.gesture.is_some() && s.pointer.is_some() && selected;
        ui.drag(&id, b, Cursor::Move);
        ui.tip(
            &id,
            ui.t(if s.free {
                "FreeLayoutHint"
            } else {
                "LayoutHint"
            }),
        );
        if dragging {
            ui.fill(b, 15., opacity(color, 45));
        }
        if selected || highlighted {
            ui.outline(b.inset(-0.4), 15., color, if selected { 1.8 } else { 1. });
        }
        if s.free {
            for (edge, cursor, bound) in [
                (LEFT, Cursor::SizeX, b.left(edges).pad(-2., 8.)),
                (RIGHT, Cursor::SizeX, b.end(edges).pad(-2., 8.)),
                (TOP, Cursor::SizeY, b.top(edges).pad(8., -2.)),
                (BOTTOM, Cursor::SizeY, b.last(edges).pad(8., -2.)),
            ] {
                let id = format!("studio.drag.{edge}.{key}");
                ui.drag(&id, bound, cursor);
                ui.tip(&id, ui.t("ResizeHint"));
                if selected || ui.hovered(&id) {
                    let x = if edge == RIGHT {
                        b.right()
                    } else if edge == LEFT {
                        b.x
                    } else {
                        b.cx()
                    };
                    let y = if edge == TOP {
                        b.y
                    } else if edge == BOTTOM {
                        b.bottom()
                    } else {
                        b.cy()
                    };
                    let grip = if cursor == Cursor::SizeX {
                        r(x - 1.6, y - 9., 3.2, 18.)
                    } else {
                        r(x - 9., y - 1.6, 18., 3.2)
                    };
                    ui.fill(grip, 2., color);
                }
            }
            for (edge, c, x, y) in [
                (LEFT | TOP, Cursor::SizeDown, b.x, b.y),
                (RIGHT | TOP, Cursor::SizeUp, b.right(), b.y),
                (LEFT | BOTTOM, Cursor::SizeUp, b.x, b.bottom()),
                (RIGHT | BOTTOM, Cursor::SizeDown, b.right(), b.bottom()),
            ] {
                let id = format!("studio.drag.{edge}.{key}");
                let spot = r(x - 6., y - 6., 12., 12.);
                ui.drag(&id, spot, c);
                if selected || ui.hovered(&id) {
                    ui.dot(pt(x, y), 4.9, color);
                    ui.dot(pt(x, y), 3.4, ui.p.surface);
                }
            }
        }
        if let Some((target, after, group)) = &s.over
            && target == &block.id
        {
            if *group {
                ui.fill(b, 14., opacity(ui.p.primary, 50));
                ui.outline(b, 14., ui.p.primary, 2.);
            } else {
                let y = if *after { b.bottom() } else { b.y };
                ui.line(pt(b.x, y), pt(b.right(), y), ui.p.primary, 3.);
            }
        }
    }
    if let Some(p) = s.pointer
        && (s.invalid || !s.free || s.library_drag.is_some() || s.over.is_some())
    {
        let caption = ui.t(if s.invalid {
            "NotAllowed"
        } else if s.over.as_ref().is_some_and(|t| t.2) {
            "DropGroup"
        } else {
            "DropInsert"
        });
        let b = r(p.x - 55., p.y - 49., 110., 36.);
        ui.fill(
            b,
            16.,
            opacity(if s.invalid { ui.p.danger } else { ui.p.primary }, 235),
        );
        centered(ui, b, &caption, 13., ui.p.on_primary);
    }
    ui.unclip();
}

fn layout(ui: &mut Ui, s: &Studio, area: Rect, anchors: &mut Anchors) -> f32 {
    let mut y = 0.;
    if s.free {
        let b = area.top(40.);
        ui.icon(b.left(24.).mid(19., 19.), "Snap", ui.p.muted);
        ui.label(b.skip(28.).cut(86.), ui.t("SnapGrid"), 13., ui.p.ink);
        ui.text(
            b.end(95.).cut(60.),
            "8 px",
            12.,
            ui.p.muted,
            400,
            Align::End,
        );
        ui.toggle("studio.snap", b.end(51.), s.draft.snap_to_grid, true);
        ui.tip("studio.snap", ui.t("SnapGridTip"));
        y += 44.;
    }
    let mut row = |h: f32| {
        let b = area.top(h).shift(0., y);
        y += h;
        b
    };
    let Some(slot) = s
        .draft
        .slots(s.page)
        .find(|v| v.id == s.selected && !v.hidden)
    else {
        ui.wrap(row(70.), ui.t("LibraryHint"), 14., ui.p.muted);
        return y;
    };
    let selected = row(58.);
    ui.fill(selected, 16., ui.p.subtle);
    ui.icon(
        selected.left(42.).mid(22., 22.),
        slot.module().icon,
        ui.p.primary,
    );
    ui.label(
        selected.skip(49.).top(25.),
        ui.t("ModuleSelected"),
        12.,
        ui.p.muted,
    );
    ui.text(
        selected.skip(49.).last(34.).cut(9.),
        ui.t(slot.module().label),
        14.,
        ui.p.ink,
        600,
        Align::Start,
    );
    if let Some(group) = &slot.group {
        for member in s
            .draft
            .slots(s.page)
            .filter(|m| m.group.as_ref() == Some(group) && !m.hidden)
        {
            let b = row(36.);
            let k = format!("studio.member.{}", member.id);
            if member.id == s.selected {
                ui.fill(b, 14., ui.p.primary_soft);
            }
            label_button(
                ui,
                &k,
                member.module().icon,
                &ui.t(member.module().label),
                b,
            );
        }
    }
    if s.free {
        ui.text(
            row(38.),
            ui.t("FreePosition"),
            13.,
            ui.p.ink,
            600,
            Align::Start,
        );
        for j in 0..2 {
            let b = row(66.);
            let field_w = (b.w - 10.) * 0.5;
            for k in 0..2 {
                let i = 2 * j + k;
                let id = format!("studio.box.{i}");
                let field = r(b.x + k as f32 * (field_w + 10.), b.y, field_w, b.h);
                let caption = ui.t(["CanvasLeft", "CanvasTop", "CanvasWidth", "CanvasHeight"][i]);
                ui.label(field.top(23.), &caption, 12., ui.p.muted);
                ui.field_style(
                    &id,
                    field.last(40.),
                    &s.fields[i],
                    "",
                    Input::Number,
                    14.,
                    Align::Center,
                    5,
                );
                ui.tip(&id, caption);
            }
        }
        let help = ui.t(if s.invalid {
            "NotAllowed"
        } else {
            "FreeSizeHint"
        });
        let h = ui.measure(&help, 12., area.w).1;
        ui.wrap(
            row(h + 18.),
            help,
            12.,
            if s.invalid { ui.p.danger } else { ui.p.muted },
        );
    } else if let first @ 1..=2 = s.min_span(slot) {
        ui.label(row(32.), ui.t("ModuleWidth"), 13., ui.p.ink);
        controls::segment(
            ui,
            "studio.span",
            row(40.),
            &["Narrow", "Medium", "Wide"].map(|key| ui.t(key))[first - 1..],
            slot.span as usize - first,
        );
    }
    ui.label(
        row(34.),
        ui.t(if s.free { "FreeDensity" } else { "ModuleSize" }),
        13.,
        ui.p.ink,
    );
    controls::segment(
        ui,
        "studio.density",
        row(41.),
        &["Compact", "Standard", "Spacious"].map(|key| ui.t(key)),
        slot.size as usize - 1,
    );
    let line = row(20.);
    ui.rule(line.x, line.cy(), line.w);
    let names = block_ids(&s.draft, s.page);
    let pos = names.iter().position(|k| k == slot.block()).unwrap_or(0);
    let next = pos + 1 < names.len();
    if slot.group.is_some() {
        label_button(ui, "studio.split", "Free", &ui.t("SplitModule"), row(39.));
    }
    if next {
        label_button(ui, "studio.group", "Add", &ui.t("GroupWithNext"), row(39.));
    }
    label_button(ui, "studio.hide", "Close", &ui.t("HideModule"), row(39.));
    if !s.free {
        if pos > 0 {
            label_button(ui, "studio.before", "Up", &ui.t("MoveBefore"), row(39.));
        }
        if next {
            label_button(ui, "studio.after", "Down", &ui.t("MoveAfter"), row(39.));
        }
    }
    if Page::CUSTOM
        .into_iter()
        .any(|p| p != s.page && can_move(&s.draft, slot, p))
    {
        let b = row(43.);
        controls::chip(ui, "studio.move", b, &ui.t("MoveToPage"), "");
        anchors.insert("studio.move".to_owned(), b);
    }
    for key in if s.free {
        ["FreeHint", "FreeGroupHint"]
    } else {
        ["LayoutHint", "PinnedSettings"]
    } {
        let hint = ui.t(key);
        let h = ui.measure(&hint, 12., area.w).1;
        ui.wrap(row(h + 14.), hint, 12., ui.p.muted);
    }
    y + 8.
}
fn library(ui: &mut Ui, s: &Studio, b: Rect) -> f32 {
    let help = ui.t("LibraryHint");
    let mut y = ui.measure(&help, 13., b.w).1 + 10.;
    ui.wrap(b.top(y), help, 13., ui.p.muted);
    let mut heading = true;
    for visible in [false, true] {
        for m in s
            .draft
            .modules
            .iter()
            .filter(|m| can_move(&s.draft, m, s.page))
        {
            let here = !m.hidden && m.page == s.page;
            if here != visible {
                continue;
            }
            if heading && here {
                ui.label(
                    b.top(36.).shift(0., y),
                    ui.t("OnThisPage"),
                    13.,
                    ui.p.on_soft,
                );
                y += 36.;
                heading = false;
            }
            let tile = b.top(44.).shift(0., y);
            let label = ui.t(m.module().label);
            ui.fill(tile, 13., ui.p.subtle);
            if here {
                label_button(
                    ui,
                    &format!("studio.member.{}", m.id),
                    m.module().icon,
                    &label,
                    tile,
                );
            } else {
                let id = format!("studio.library.{}", m.id);
                ui.drag(&id, tile.cut(34.), Cursor::Move);
                ui.hit(&id, tile.end(34.));
                ui.state(&id, tile, 13.);
                ui.tip(&id, format!("{} · {}", label, ui.t(m.page.name())));
                ui.icon(tile.left(34.).mid(17., 17.), m.module().icon, ui.p.muted);
                ui.label(tile.skip(37.).cut(32.), label, 13., ui.p.ink);
                ui.icon(tile.end(34.).mid(16., 16.), "Add", ui.p.primary);
            }
            y += 51.;
        }
    }
    y + 6.
}
fn wallpaper(ui: &mut Ui, s: &Studio, b: Rect, anchors: &mut Anchors) -> f32 {
    let w = &s.draft.wallpaper;
    let mut y = 0.;
    let mut row = |h: f32| {
        let v = b.top(h).shift(0., y);
        y += h;
        v
    };
    ui.label(row(32.), ui.t("ColorMode"), 13., ui.p.ink);
    let index = match s.draft.base_theme.as_str() {
        "Light" => 1,
        "Dark" => 2,
        _ => 0,
    };
    controls::segment(
        ui,
        "studio.base",
        row(43.),
        &["ThemeSystem", "ThemeLight", "ThemeDark"].map(|key| ui.t(key)),
        index,
    );
    row(13.);
    let choose = row(42.);
    let has = w.path.is_some();
    let button = if has { choose.cut(46.) } else { choose };
    ui.button(
        "studio.open",
        button,
        ui.t(if has { "ReplaceImage" } else { "ChooseImage" }),
        "Image",
        Button::Tonal,
    );
    if has {
        ui.icon_button(
            "studio.remove",
            choose.end(41.),
            "Delete",
            ui.t("RemoveImage"),
        );
    }
    if let Some(path) = &w.path {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        ui.label(row(33.), &*file, 12., ui.p.muted);
    }
    let help = ui.t("ImageHelp");
    let h = ui.measure(&help, 12., b.w).1;
    ui.wrap(row(h + 12.), help, 12., ui.p.muted);
    ui.label(row(33.), ui.t("WallpaperMode"), 13., ui.p.ink);
    let picker = row(40.);
    controls::chip(
        ui,
        "studio.fit",
        picker,
        &ui.t(&format!("Fit{}", w.fit)),
        "",
    );
    anchors.insert("studio.fit".into(), picker);
    row(12.);
    for (key, label, value, text) in [
        (
            "opacity",
            "Opacity",
            w.opacity,
            format!("{:.0}%", 100. * w.opacity),
        ),
        ("blur", "Blur", w.blur / 32., format!("{:.0} px", w.blur)),
        (
            "overlay",
            "Overlay",
            w.overlay,
            format!("{:.0}%", 100. * w.overlay),
        ),
    ] {
        let title = row(28.);
        ui.label(title.cut(70.), ui.t(label), 13., ui.p.ink);
        ui.text(title.end(70.), text, 13., ui.p.muted, 400, Align::End);
        let region = row(32.);
        let track = region.pad(10., 0.);
        let id = format!("studio.range.{key}");
        let value = value.clamp(0., 1.);
        let bar = track.mid(track.w, 6.);
        ui.fill(bar, 3., ui.p.track);
        ui.fill(bar.left(bar.w * value), 3., ui.p.primary);
        let center = pt(bar.x + bar.w * value, bar.cy());
        if ui.hovered(&id) || ui.pressed(&id) {
            ui.dot(center, 13., ui.p.primary_soft);
        }
        ui.dot(center, 8., ui.p.primary);
        ui.drag(&id, region, Cursor::Hand);
        anchors.insert(id, track);
    }
    label_button(
        ui,
        "studio.only",
        "Preview",
        &ui.t("WallpaperOnly"),
        row(47.),
    );
    y + 10.
}
