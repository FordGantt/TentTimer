//! Main window chrome and the three schedule views.
use super::*;
use crate::format::{action_icon, action_key};
use chrono::{Local, Timelike};
use std::f32::consts::TAU;

pub fn icon_for(theme: &str) -> &'static str {
    match theme {
        "Dark" => "Sleep",
        "Light" => "Wake",
        "Custom" => "Palette",
        "Space" => "Space",
        _ => "System",
    }
}
fn nav(page: Page) -> (&'static str, &'static str) {
    match page {
        Page::Home => ("all", "Calendar"),
        Page::Upcoming => ("upcoming", "Clock"),
        Page::History => ("past", "History"),
        Page::Settings => ("settings", "Settings"),
        Page::Advanced => ("advanced", "Tune"),
        Page::About => ("about", "Info"),
        _ => ("", ""),
    }
}
pub fn nav_page(key: &str) -> Option<Page> {
    [
        Page::Home,
        Page::Upcoming,
        Page::History,
        Page::Settings,
        Page::Advanced,
        Page::About,
    ]
    .into_iter()
    .find(|p| nav(*p).0 == key)
}
pub fn action_index(key: &str) -> Option<PowerAction> {
    ACTIONS
        .into_iter()
        .find(|a| key.eq_ignore_ascii_case(action_key(*a)))
}
fn page_range(page: Page, entry: &ScheduleEntry) -> bool {
    match page {
        Page::Upcoming => entry.kind != EntryKind::Past,
        Page::History => entry.kind == EntryKind::Past,
        _ => true,
    }
}
impl Desktop {
    fn shown(&self) -> Page {
        self.studio.as_ref().map_or(self.page, |s| {
            if matches!(s.page, Page::Editor | Page::Navigation) {
                Page::Home
            } else {
                s.page
            }
        })
    }
    pub fn editing(&self, page: Page) -> bool {
        self.studio.as_ref().is_some_and(|s| s.page == page)
    }
    pub fn paint(&mut self, ui: &mut Ui) {
        self.anchors.clear();
        // The wallpaper and star field stay anchored to the window. Only the
        // shell moves with input, so shrinking or spinning cannot expose gaps.
        self.background(ui);
        if self.discovery.covered(ui) {
            self.paint_popups(ui);
            return;
        }
        let prior = self.discovery.begin(ui);
        let editing = self.studio.is_some();
        if editing {
            ui.passive();
        }
        if self.studio.as_ref().is_some_and(|s| s.wallpaper_only) {
            ui.interactive();
            self.paint_studio(ui);
            if prior {
                ui.reset_transform();
            }
            self.paint_popups(ui);
            return;
        }
        let page = self.shown();
        let phone = ui.w < 680.;
        let rail = ui.w < 1010.;
        let nav_w = if phone {
            0.
        } else if rail {
            82.
        } else {
            238.
        };
        let header = if phone { 66. } else { 76. };
        let padding = if phone { 8. } else { 16. };
        let start = nav_w + if phone { padding } else { 0. };
        let stage = r(
            start,
            header,
            ui.w - start - padding,
            ui.h - header - padding,
        );
        if !phone {
            self.navigation(ui, r(0., 0., nav_w, ui.h), rail, page);
        }
        self.topbar(ui, r(nav_w, 0., ui.w - nav_w - padding, header), phone);
        self.page_body(ui, page, stage, phone);
        if let Some(notice) = &self.notice
            && !editing
            && self.editor.is_none()
        {
            notice.paint(ui, stage);
        }
        if phone && (self.phone_open || self.editing(Page::Navigation)) {
            ui.modal();
            ui.fill(ui.bounds(), 0., ui.p.scrim);
            ui.cover("nav.dismiss", ui.bounds());
            let panel = r(0., 0., 248., ui.h);
            ui.fill(panel, 18., ui.p.canvas);
            ui.cover("", panel);
            self.navigation(ui, panel, false, page);
        }
        if self.editor.is_some() {
            self.paint_editor(ui);
        }
        if editing {
            ui.interactive();
            self.paint_studio(ui);
        }
        if prior {
            ui.reset_transform();
            // The shell is briefly in motion. Its resting hit rectangles
            // no longer match; only the stationary layer above can be clicked.
            ui.modal();
            ui.cover("", ui.bounds());
        }
        self.paint_popups(ui);
    }
    fn paint_popups(&mut self, ui: &mut Ui) {
        self.discovery.invitation(ui);
        if let Some(m) = &mut self.menu {
            if let Some(&anchor) = self.anchors.get(&m.key) {
                m.paint(ui, anchor);
            } else {
                self.menu = None;
            }
        }
        if let Some(d) = &mut self.dialog {
            d.paint(ui);
        }
    }
    fn background(&self, ui: &mut Ui) {
        let t = if ui.motion {
            ease((ui.now - self.theme_since) as f32 / 0.23)
        } else {
            1.
        };
        let full = ui.bounds();
        if t < 1. && self.theme != self.last_theme {
            ui.fill(
                full,
                0.,
                mix(self.last_theme.palette().canvas, ui.p.canvas, t),
            );
            ui.animate();
        }
        if self.custom_active()
            && let Some(wallpaper) = self
                .appearance()
                .wallpaper
                .settings(self.wallpaper_revision)
        {
            ui.wallpaper(wallpaper);
        }
        let strength = if ui.space() {
            t
        } else if self.last_theme == Theme::Space {
            1. - t
        } else {
            0.
        };
        if strength > 0. {
            ui.sky(full, false, strength);
        }
    }
    fn topbar(&mut self, ui: &mut Ui, bar: Rect, phone: bool) {
        let mut begin = bar.x;
        if phone {
            ui.icon_button(
                "nav.menu",
                bar.left(54.).mid(44., 44.),
                "Menu",
                ui.t("Navigation"),
            );
            begin += 56.;
        }
        let h = if phone { 42. } else { 48. };
        let theme = bar.end(44.).mid(40., 40.);
        let theme_id = &self.settings.theme;
        ui.icon_button("theme", theme, icon_for(theme_id), ui.t("Theme"));
        self.anchors.insert("theme".into(), theme);
        let language = if self.settings.language.is_empty() {
            ui.t("SystemLanguage")
        } else {
            self.lang.name.into()
        };
        let wide = bar.w >= 655.;
        let w = if wide {
            (ui.width(&language, 14.) + 84.).clamp(126., 212.)
        } else {
            44.
        };
        let lang = r(theme.x - w - 6., bar.cy() - h * 0.5, w, h);
        ui.hit("language", lang);
        ui.tip("language", ui.t("Language"));
        ui.state("language", lang, 23.);
        ui.icon(lang.left(44.).mid(21., 21.), "Globe", ui.p.ink);
        if wide {
            ui.label(lang.skip(42.).cut(28.), language, 14., ui.p.ink);
            ui.icon(lang.end(30.).mid(13., 13.), "Down", ui.p.muted);
        }
        self.anchors.insert("language".into(), lang);
        let search = r(begin, lang.y, (lang.x - begin - 10.).min(548.), h);
        let shortcut = self.query.is_empty() && search.w > 330. && !ui.focused("search");
        ui.field(
            "search",
            search,
            &self.query,
            &ui.t("Search"),
            Input::SearchWithSuffix(if shortcut { 65 } else { 32 }),
        );
        if ui.space() && !ui.focused("search") {
            ui.outline(search.inset(0.5), search.h * 0.5, ui.p.outline, 1.);
        }
        if shortcut {
            ui.text(
                search.end(78.).cut(19.),
                "Ctrl K",
                12.,
                ui.p.muted,
                400,
                Align::End,
            );
        }
        if !self.query.is_empty() {
            ui.icon_button(
                "search.clear",
                search.end(45.).mid(34., 34.),
                "Close",
                ui.t("Clear"),
            );
        }
    }
    fn navigation(&mut self, ui: &mut Ui, bar: Rect, rail: bool, page: Page) {
        let size = if rail { 33. } else { 36. };
        let logo = r(
            if rail {
                bar.cx() - size * 0.5
            } else {
                bar.x + 24.
            },
            38. - size * 0.5,
            size,
            size,
        );
        ui.logo(logo);
        if !rail {
            ui.text(
                r(logo.right() + 10., 16., bar.w - 74., 44.),
                "TentTimer",
                22.,
                if ui.space() { ui.p.on_soft } else { ui.p.ink },
                600,
                Align::Start,
            );
        }
        if self.customized(Page::Navigation) {
            let main = r(bar.x + 8., 82., bar.w - 16., bar.h - 202.);
            self.free_section(ui, Page::Navigation, main);
            self.nav_row(
                ui,
                bar.inset(12.).last(100.).top(48.),
                Page::Settings,
                page,
                rail,
            );
            self.nav_row(ui, bar.inset(12.).last(48.), Page::Advanced, page, rail);
            return;
        }
        let compact = bar.h < 584.;
        let line = if compact { 41. } else { 50. };
        let x = if rail { 11. } else { 12. };
        let inner = bar.pad(x, 0.);
        let w = if rail {
            54.
        } else {
            (ui.width(&ui.t("NewSchedule"), 15.) + 74.).clamp(160., inner.w - 8.)
        };
        let top = r(
            bar.x + if rail { 14. } else { 16. },
            if compact { 74. } else { 88. },
            w,
            if compact { 45. } else { 54. },
        );
        self.create_button(ui, top, rail);
        let mut y = top.bottom() + if compact { 8. } else { 20. };
        for nav in [
            Page::Home,
            Page::Upcoming,
            Page::History,
            Page::Settings,
            Page::Advanced,
        ] {
            if nav == Page::Settings {
                ui.rule(
                    inner.x + 14.,
                    y + if compact { 5. } else { 12. },
                    inner.w - 28.,
                );
                y += if compact { 10. } else { 24. };
            }
            self.nav_row(ui, r(inner.x, y, inner.w, line - 2.), nav, page, rail);
            y += line;
        }
        self.nav_row(
            ui,
            r(inner.x, bar.bottom() - line - 13., inner.w, line - 2.),
            Page::About,
            page,
            rail,
        );
    }
    pub fn create_button(&self, ui: &mut Ui, area: Rect, rail: bool) {
        if ui.space() {
            ui.gradient(
                area,
                17.,
                [0xff83e2ff, 0xff93c4ff, 0xffa9a4ff],
                Gradient::Diagonal,
            );
        } else {
            ui.fill(area, 17., ui.p.primary);
        }
        ui.hit("new", area);
        ui.state("new", area, 17.);
        let label = ui.t("NewSchedule");
        ui.tip("new", label.clone());
        let w = (ui.width(&label, 15.) + 36.).min(area.w - 16.);
        let group = area.mid(w, area.h);
        ui.icon(
            if rail {
                area.mid(25., 25.)
            } else {
                group.left(28.).mid(23., 23.)
            },
            "Add",
            ui.p.on_primary,
        );
        if !rail {
            ui.text(
                group.skip(32.),
                label,
                15.,
                ui.p.on_primary,
                600,
                Align::Center,
            );
        }
    }
    pub fn nav_row(&self, ui: &mut Ui, rect: Rect, target: Page, page: Page, rail: bool) {
        let (code, icon) = nav(target);
        let id = format!("nav.{code}");
        ui.hit(&id, rect);
        let label = ui.t(target.label());
        ui.tip(&id, label.clone());
        let selected = target == page;
        let c = if selected { ui.p.on_soft } else { ui.p.muted };
        if selected {
            if ui.space() {
                ui.gradient(
                    rect,
                    rect.h * 0.5,
                    [0xd9245278, 0xd82b446c, 0xd3342b62],
                    Gradient::Diagonal,
                );
                ui.outline(rect.inset(0.6), rect.h * 0.5, ui.p.outline, 1.);
            } else {
                ui.fill(rect, rect.h * 0.5, ui.p.primary_soft);
            }
        }
        ui.state(&id, rect, rect.h * 0.5);
        let icon_rect = if rail { rect } else { rect.left(60.) };
        ui.icon(icon_rect.mid(22., 22.), icon, c);
        if rail {
            return;
        }
        let end = match target {
            Page::Home | Page::Upcoming | Page::History => self
                .plans
                .iter()
                .filter(|v| page_range(target, v))
                .count()
                .to_string(),
            Page::About => VERSION.to_string(),
            _ => String::new(),
        };
        let right = if end.is_empty() || rect.w < 163. {
            7.
        } else {
            ui.width(&end, 12.) + 20.
        };
        ui.text(
            rect.skip(56.).cut(right),
            label,
            14.,
            c,
            if selected { 600 } else { 400 },
            Align::Start,
        );
        if right > 7. {
            ui.text(rect.end(right).cut(18.), end, 12., c, 400, Align::End);
        }
    }
    fn page_body(&mut self, ui: &mut Ui, page: Page, stage: Rect, phone: bool) {
        let p = ui.p;
        let tint = if self.custom_active() && self.appearance().wallpaper.path.is_some() {
            213
        } else {
            255
        };
        ui.fill(
            stage,
            if phone { 21. } else { 26. },
            opacity(p.surface, tint),
        );
        if ui.space() {
            ui.outline(stage, 26., opacity(p.outline, 165), 1.);
        }
        let pad = if phone {
            16.
        } else if stage.w < 700. {
            22.
        } else {
            32.
        };
        let head_h = if phone { 68. } else { 82. };
        let header = stage.top(head_h).pad(pad, 0.).shift(0., 2.);
        let mut right = header.right();
        let warning =
            matches!(page, Page::Home | Page::Upcoming | Page::Settings) && self.has_warnings();
        // A moved or hidden wake card still needs a single help entry in Settings.
        let help = !warning && self.wake_settings_fallback(page);
        let badges = [
            (
                warning || help,
                "wake.info",
                if help { "Info" } else { "Warning" },
                self.wake_title(),
            ),
            (self.settings.dry_run, "dry.info", "Info", "DryMode"),
        ];
        let title = ui.t(page.label());
        let title_size = if phone { 22. } else { 26. };
        let labels = badges.map(|(visible, .., key)| {
            visible.then(|| {
                let text = ui.t(key);
                let width = ui.width(&text, 13.) + 54.;
                (text, width)
            })
        });
        // Collapse the pair together. The compact badge and icon share one
        // centre in both reading directions, including after DPI changes.
        let needed: f32 = labels.iter().flatten().map(|(_, w)| w + 8.).sum();
        let compact = header.w < 510.
            || header.w - needed < ui.width(&title, title_size) + 32.
            || labels.iter().flatten().any(|(_, w)| *w > 218.);
        for ((_, id, icon, _), label) in badges.into_iter().zip(labels) {
            let Some((text, width)) = label else { continue };
            let height = 36.;
            let width = if compact { height } else { width };
            let area = r(right - width, header.cy() - height / 2., width, height);
            let (fill, ink) = if help && id == "wake.info" {
                (p.primary_soft, p.primary)
            } else {
                (p.warning_soft, p.warning)
            };
            ui.fill(area, height / 2., fill);
            ui.hit(id, area);
            ui.tip(id, &text);
            ui.state(id, area, height / 2.);
            let slot = if compact { area } else { area.left(42.) };
            ui.icon(slot.mid(18., 18.), icon, ink);
            if !compact {
                ui.label(area.skip(37.).cut(10.), text, 13., ink);
            }
            right -= width + 8.;
        }
        ui.text(
            header.left(right - header.x),
            title,
            title_size,
            p.ink,
            600,
            Align::Start,
        );
        let view = r(
            stage.x + pad,
            stage.y + head_h,
            stage.w - 2. * pad,
            stage.h - head_h - if phone { 14. } else { 21. },
        );
        let age = (ui.now - self.page_since) as f32;
        let enter = if ui.motion && self.studio.is_none() {
            ease(age / 0.17)
        } else {
            1.
        };
        let view = view.shift(0., (1. - enter) * 8.);
        if enter < 1. {
            ui.animate();
        }
        ui.wheel("page", stage);
        ui.clip(r(view.x - 3., view.y - 3., view.w + 6., view.h + 6.));
        if self.customized(page) {
            self.free_section(ui, page, view);
        } else if page == Page::Settings {
            self.settings_page(ui, view);
        } else if page == Page::Advanced {
            self.advanced_page(ui, view);
        } else if page == Page::About {
            self.about_page(ui, view);
        } else {
            self.schedules_page(ui, page, view);
        }
        ui.unclip();
        if ui.space() && ui.motion {
            let t = (ui.now - self.completed_at) as f32 / 0.78;
            if (0.0..1.).contains(&t) {
                let center = pt(view.x + 16., stage.y + 38.);
                for n in 0..12 {
                    let a = TAU * (n as f32 / 12.);
                    let d = 18. + t * 36.;
                    ui.dot(
                        pt(center.x + a.cos() * d, center.y + a.sin() * d),
                        2.3 * (1. - t),
                        opacity(0xff99e7ff, (233. * (1. - t)) as u8),
                    );
                }
                ui.animate();
            }
        }
        let track = r(stage.right() - pad.min(23.), view.y, 15., view.h);
        self.scroll.bar(ui, "page.scroll", track);
    }
    pub fn visible_rows(&self, page: Page) -> Vec<usize> {
        let search = self.query.trim().to_lowercase();
        self.plans
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let pass = page_range(page, e)
                    && self.filter.is_none_or(|a| a == e.action)
                    && (search.is_empty()
                        || format::name(&self.lang, e).to_lowercase().contains(&search));
                pass.then_some(i)
            })
            .collect()
    }
    fn schedules_page(&mut self, ui: &mut Ui, page: Page, view: Rect) {
        let history = page == Page::History;
        let hero = if history {
            0.
        } else if view.w < 480. {
            146.
        } else {
            178.
        };
        let quick =
            self.plans.is_empty() && !history && self.query.is_empty() && self.filter.is_none();
        let rows = self.visible_rows(page);
        let columns = if view.w < 510. { 2 } else { 4 };
        let tools_h = if history && view.w < 470. { 90. } else { 46. };
        let body_h = if quick {
            76. + (4 / columns) as f32 * 136.
        } else {
            tools_h
                + self.row_height(view.w) * rows.len() as f32
                + if rows.is_empty() { 146. } else { 0. }
        };
        self.scroll.fit(view.h, hero + body_h + 8.);
        let start = view.y - self.scroll.offset;
        if !history {
            self.clock(ui, r(view.x, start, view.w, hero - 16.));
        }
        let y = start + hero;
        if quick {
            ui.text(
                r(view.x, y, view.w, 32.),
                ui.t("QuickCreate"),
                18.,
                ui.p.ink,
                600,
                Align::Start,
            );
            ui.label(
                r(view.x, y + 32., view.w, 24.),
                ui.t("StartHint"),
                14.,
                ui.p.muted,
            );
            let w = (view.w + 10.) / columns as f32 - 10.;
            for (i, a) in ACTIONS.into_iter().enumerate() {
                let b = r(
                    view.x + (i % columns) as f32 * (w + 10.),
                    y + 72. + (i / columns) as f32 * 136.,
                    w,
                    126.,
                );
                self.quick(ui, b, a);
            }
        } else {
            let heads = r(view.x, y, view.w, tools_h);
            let clear = history && self.plans.iter().any(|e| e.kind == EntryKind::Past);
            let w = if clear {
                (ui.width(&ui.t("ClearPast"), 14.) + 66.).clamp(115., 201.)
            } else {
                0.
            };
            let wrap = clear && view.w < w + 240.;
            self.filters(
                ui,
                heads.top(44.).cut(if wrap || !clear { 0. } else { w + 7. }),
                page,
            );
            if clear {
                ui.button(
                    "history.clear",
                    heads.end(w).last(40.),
                    ui.t("ClearPast"),
                    "Delete",
                    Button::Danger,
                );
            }
            self.rows(
                ui,
                r(view.x, y + tools_h, view.w, body_h - tools_h),
                &rows,
                page,
                view,
            );
        }
    }
    pub fn filters(&mut self, ui: &mut Ui, area: Rect, page: Page) {
        let in_use = !self.query.trim().is_empty() || self.filter.is_some();
        let label = ui.t(self.filter.map_or("AllActions", action_key));
        let width = (ui.width(&label, 14.) + 84.)
            .clamp(138., 196.)
            .min(area.w - if in_use { 46. } else { 0. });
        let button = area.end(width).mid(width, 40.);
        controls::chip(ui, "filter", button, &label, "Filter");
        self.anchors.insert("filter".into(), button);
        let remaining = area.cut(width + 8.);
        let heading = ui.t(if page == Page::History {
            "History"
        } else {
            "Schedules"
        });
        if remaining.w > ui.width(&heading, 18.) + if in_use { 46. } else { 0. } {
            ui.text(remaining, heading, 18., ui.p.ink, 600, Align::Start);
        }
        if in_use {
            ui.icon_button(
                "clear",
                remaining.end(40.).mid(38., 38.),
                "Close",
                ui.t("ClearFilters"),
            );
        }
    }
    pub fn quick(&self, ui: &mut Ui, area: Rect, a: PowerAction) {
        let key = action_key(a);
        let id = format!("new.{key}");
        ui.hit(&id, area);
        ui.fill(area, 19., ui.p.subtle);
        if ui.space() {
            ui.outline(area.inset(0.5), 19., ui.p.outline, 1.);
        }
        ui.state(&id, area, 19.);
        if area.h > 98. {
            action_icon(ui, a, r(area.x + 18., area.y + 20., 50., 50.), 50.);
            ui.text(
                area.last(58.).pad(19., 0.),
                ui.t(key),
                16.,
                ui.p.ink,
                600,
                Align::Start,
            );
            ui.icon(
                r(area.right() - 42., area.y + 22., 24., 24.),
                "Add",
                ui.p.muted,
            );
        } else {
            action_icon(ui, a, area.left(55.), 35.);
            ui.label(area.skip(54.).cut(30.), ui.t(key), 14., ui.p.ink);
            ui.icon(area.end(33.).mid(17., 17.), "Add", ui.p.ink);
        }
    }

    pub fn row_height(&self, width: f32) -> f32 {
        if width < 500. { 129. } else { 91. }
    }
    pub fn rows(&mut self, ui: &mut Ui, rect: Rect, rows: &[usize], page: Page, view: Rect) {
        if rows.is_empty() {
            self.plan_motion = Default::default();
            let filter = self.filter.is_some() || !self.query.trim().is_empty();
            let key = if filter {
                "NoMatches"
            } else if page == Page::History {
                "NoHistory"
            } else if self.plans.is_empty() {
                "StartHint"
            } else {
                "NoUpcoming"
            };
            ui.icon(
                rect.top(84.).mid(42., 42.),
                if filter { "Search" } else { "History" },
                ui.p.muted,
            );
            ui.text(
                rect.top(36.).shift(0., 75.),
                ui.t(key),
                14.,
                ui.p.muted,
                400,
                Align::Center,
            );
            return;
        }
        let layout = plan_motion::Layout {
            page,
            rect,
            view,
            height: self.row_height(rect.w),
            count: rows.len(),
        };
        if self
            .plan_motion
            .arrange(layout, ui.motion.then_some(ui.now), |slot| {
                let entry = &self.plans[rows[slot]];
                entry
                    .run
                    .as_ref()
                    .map(|r| r.id)
                    .or_else(|| entry.schedule.as_ref().map(|p| p.id))
                    .expect("entry id")
            })
        {
            ui.animate();
        }
        for (slot, key, row, clip) in self.plan_motion.visible(layout) {
            if let Some(clip) = clip {
                ui.clip(clip);
            }
            let item = &self.plans[rows[slot]];
            let name = format::name(&self.lang, item);
            let (when, date, description) = format::label(&self.lang, item, self.time.date_naive());
            let past = item.kind == EntryKind::Past;
            let enabled = item.kind == EntryKind::Upcoming;
            let compact = row.w < 500.;
            let edit = format!("plan.edit.{key}");
            let del = format!("plan.delete.{key}");
            let toggle = format!("plan.toggle.{key}");
            let caption = format!("{} · {when} · {name} · {description}", date);
            if !past {
                ui.hit(&edit, row.inset(1.));
                ui.state(&edit, row.pad(0., 3.), 15.);
                ui.tip(&edit, caption);
            } else {
                let tip = format!("plan.hint.{key}");
                ui.cover(&tip, row);
                ui.tip(&tip, caption);
            }
            ui.rule(row.x, row.y, row.w);
            let body = row.top(if compact { 66. } else { 80. });
            let symbol = if compact { 52. } else { 69. };
            action_icon(
                ui,
                item.action,
                body.left(symbol),
                if compact { 42. } else { 48. },
            );
            let width = if compact {
                (row.w - 170.).max(98.)
            } else {
                (row.w * 0.186).clamp(101., 180.)
            };
            let digits = body
                .skip(symbol + if compact { 3. } else { 10. })
                .left(width);
            ui.digits(
                digits.top(36.).shift(0., if compact { 2. } else { 11. }),
                when,
                if compact { 22. } else { 26. },
                ui.p.ink,
                600,
                Align::Start,
            );
            ui.label(
                digits.top(21.).shift(0., if compact { 37. } else { 46. }),
                date,
                13.,
                ui.p.muted,
            );
            let title = if compact {
                row.last(63.).pad(9., 0.)
            } else {
                body.skip(symbol + width + 10.)
                    .cut(if past { 62. } else { 187. })
                    .last(64.)
            };
            ui.text(
                title.top(29.),
                name,
                16.,
                ui.p.ink,
                if compact { 400 } else { 500 },
                Align::Start,
            );
            ui.label(title.top(25.).shift(0., 28.), description, 13., ui.p.muted);
            let button = if compact { 34. } else { 44. };
            let mut end = body.right();
            let b = r(end - button, body.cy() - button / 2., button, button);
            ui.icon_button(&del, b, "Delete", ui.t("Delete"));
            if !past {
                end -= button + if compact { 0. } else { 8. };
                let edit_icon = format!("plan.button.{key}");
                ui.icon_button(
                    &edit_icon,
                    r(end - button, body.cy() - button / 2., button, button),
                    "Edit",
                    ui.t("Edit"),
                );
                end -= button + if compact { 2. } else { 20. };
                let area = r(end - 51., body.cy() - 20., 51., 40.);
                ui.toggle(&toggle, area, enabled, true);
                ui.tip(&toggle, ui.t(if enabled { "Pause" } else { "Resume" }));
            }
            if clip.is_some() {
                ui.unclip();
            }
        }
    }
    pub fn clock(&self, ui: &mut Ui, area: Rect) {
        let p = ui.p;
        if ui.space() {
            ui.gradient(
                area,
                24.,
                [p.hero, 0xca253966, 0xb4362d63],
                Gradient::Diagonal,
            );
            ui.outline(area.inset(0.5), 24., p.outline, 1.);
        } else {
            ui.fill(area, 24., p.hero);
        }
        let compact = area.w < 465.;
        let next = self.plans.iter().find(|v| v.kind == EntryKind::Upcoming);
        let at = next
            .and_then(|row| row.when)
            .unwrap_or(self.time)
            .with_timezone(&Local);
        let display = at.format("%H:%M").to_string();
        let detail = if let Some(row) = next {
            let due = at.fixed_offset();
            format!(
                "{}   ·   {}   ·   {}",
                format::name(&self.lang, row),
                format::day_label(&self.lang, at.date_naive(), self.time.date_naive()),
                format::relative(&self.lang, due - self.time)
            )
        } else {
            format::date(&self.lang, at.date_naive(), "long")
        };
        let diameter = (area.h - 16.).min(if compact { 91. } else { 144. });
        let dial = area.w > 300.;
        let show_clouds = area.w > 590.;
        let x = area.right() - diameter * 0.5 - if show_clouds { 65. } else { 16. };
        let y = if compact {
            area.y + 10. + diameter * 0.5
        } else {
            area.cy()
        };
        let pad = if compact { 18. } else { 28. };
        let body = area.pad(pad, 0.).cut(if dial {
            diameter + if show_clouds { 100. } else { 18. }
        } else {
            0.
        });
        let size = if compact { 42. } else { 54. };
        let top = area.cy() - if compact { 53. } else { 60. };
        ui.text(
            r(body.x, top, body.w, 27.),
            ui.t(if next.is_some() {
                "NextEvent"
            } else {
                "LocalTime"
            }),
            14.,
            p.hero_ink,
            500,
            Align::Start,
        );
        ui.digits(
            r(body.x, top + 22., body.w, size * 1.38),
            display,
            size,
            p.hero_ink,
            600,
            Align::Start,
        );
        let line = r(
            body.x,
            area.bottom() - if compact { 35. } else { 48. },
            if compact { area.w - 2. * pad } else { body.w },
            24.,
        );
        ui.label(line, &detail, 14., p.hero_ink);
        if self.studio.is_none() && ui.width(&detail, 14.) > line.w {
            ui.cover("clock.detail", line);
            ui.tip("clock.detail", detail);
        }
        if !dial {
            return;
        }
        let radius = diameter * 0.5;
        let center = pt(x, y);
        if ui.space() {
            space::orbit(ui, center, radius, show_clouds);
        } else {
            if show_clouds {
                let cloud_x = x - radius - 31.;
                ui.dot(pt(cloud_x, y - 18.), 15., p.sun);
                ui.fill(r(cloud_x - 20., y - 12., 43., 10.), 5., p.cloud);
                ui.fill(r(x + radius + 5., y + 25., 34., 9.), 5., p.cloud);
            }
            ui.dot(center, radius, p.clock_ring);
            ui.dot(center, radius * 0.84, p.clock_face);
        }
        let polar = |fraction: f32, length: f32| {
            pt(
                x + (fraction * TAU).sin() * length * radius,
                y - (fraction * TAU).cos() * length * radius,
            )
        };
        for i in 0..12 {
            ui.dot(polar(i as f32 / 12., 0.68), radius * 0.028, p.clock_ticks);
        }
        let hour = (at.hour() % 12) as f32 / 12. + at.minute() as f32 / 720.;
        let finger = |ui: &mut Ui, end: Point, radius: f32| {
            ui.line(center, end, p.clock_hand, radius * 2.);
            ui.dot(end, radius, p.clock_hand);
        };
        finger(ui, polar(hour, 0.42), diameter * 0.019);
        finger(ui, polar(at.minute() as f32 / 60., 0.58), diameter * 0.013);
        ui.dot(center, radius * 0.067, p.clock_hand);
    }
}
