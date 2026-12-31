use super::*;

const CHOICES: [(StepKind, &str); 7] = [
    (StepKind::Launch, "System"),
    (StepKind::OpenFile, "Open"),
    (StepKind::OpenFolder, "Folder"),
    (StepKind::Website, "Globe"),
    (StepKind::Delay, "Clock"),
    (StepKind::WaitForWindow, "History"),
    (StepKind::Focus, "Free"),
];

impl Library {
    pub(super) fn list(&mut self, ui: &mut Ui, Page { body, footer }: Page) {
        let create = button(ui, footer, "NewPreset", "Adv.New", "Add", Button::Primary);
        if self.choose() {
            button(
                ui,
                footer.skip(create + GAP),
                "UnbindPreset",
                "Adv.Unbound",
                "",
                Button::Plain,
            );
        }
        let items = &self.config.presets;
        let hint = if !self.config.options.wake_enabled {
            Some(ui.t("Adv.DisabledPreset"))
        } else if self.dry_run {
            Some(ui.t("Adv.Dry"))
        } else {
            None
        };
        let width = Scroll::content(body).w;
        let note_h = hint
            .as_ref()
            .map_or(0., |s| note_height(ui, width, s) + 12.);
        let empty_h = if items.is_empty() {
            70. + lines(ui, &ui.t("Adv.EmptyHelp"), width - 40., 13.)
        } else {
            0.
        };
        let review_h = lines(ui, &ui.t("PresetReview"), width - 32., 13.) + GAP;
        let choose = self.choose();
        let height = |p: &WakePreset| {
            78. + if choose { 52. } else { 0. } + if p.requires_review { review_h } else { 0. }
        };
        let total_h = note_h + empty_h + items.iter().map(|p| height(p) + 12.).sum::<f32>();
        let mut row = self.scroll.begin(ui, body, total_h, None);
        if let Some(hint) = hint {
            note(ui, row.top(note_h - 12.), &hint, false);
            row.y += note_h;
        }
        if items.is_empty() {
            let empty = row.top(empty_h);
            card(ui, empty, false);
            let content = empty.inset(20.);
            ui.icon(content.top(22.).left(22.), "Library", ui.p.primary);
            ui.text(
                content.top(22.).skip(34.),
                ui.t("Adv.Empty"),
                16.,
                ui.p.ink,
                600,
                Align::Start,
            );
            ui.wrap(
                content.shift(0., 30.).top(content.h - 30.),
                ui.t("Adv.EmptyHelp"),
                13.,
                ui.p.muted,
            );
        }
        for preset in items {
            let area = row.top(height(preset));
            row.y = area.bottom() + 12.;
            if area.intersect(body).empty() {
                continue;
            }
            let active = self.selected(preset.id);
            let id = preset.id.simple();
            card(ui, area, active);
            let mut inner = area.inset(16.);
            let top = inner.top(46.);
            ui.icon(
                top.left(26.).mid(20., 20.),
                if active { "Check" } else { "Play" },
                ui.p.primary,
            );
            let summary = top.skip(38.).cut(92.);
            ui.text(
                summary.top(22.),
                &preset.name,
                15.,
                ui.p.ink,
                600,
                Align::Start,
            );
            ui.label(
                summary.last(20.),
                ui.fmt("Adv.Steps", &[&preset.steps.len()]),
                13.,
                ui.p.muted,
            );
            let caption = format!("Preset{id}");
            ui.cover(&caption, summary);
            ui.tip(&caption, &preset.name);
            ui.icon_button(
                &format!("EditPreset{id}"),
                top.cut(44.).end(40.),
                "Edit",
                ui.t("Adv.Edit"),
            );
            ui.icon_button(
                &format!("DeletePreset{id}"),
                top.end(40.),
                "Delete",
                ui.t("Delete"),
            );
            inner.y += 46.;
            if preset.requires_review {
                ui.wrap(
                    inner.shift(0., GAP).top(review_h - GAP),
                    ui.t("PresetReview"),
                    13.,
                    ui.p.warning,
                );
                inner.y += review_h;
            }
            if self.choose() {
                button(
                    ui,
                    inner.shift(0., 12.).top(BUTTON_H),
                    &format!("UsePreset{id}"),
                    "Adv.Use",
                    "Check",
                    if active {
                        Button::Tonal
                    } else {
                        Button::Primary
                    },
                );
            }
        }
        self.scroll.end(ui);
    }

    fn footer(&self, ui: &mut Ui, area: Rect) {
        let preview = button_width(ui, &ui.t("Adv.Preview"), true);
        let play = button_width(ui, &ui.t("Adv.Play"), true);
        let save = button(
            ui,
            area.cut(2. * (BUTTON_H + GAP)),
            "SavePreset",
            "Adv.Save",
            "Check",
            Button::Primary,
        );
        let mut rest = area.skip(save + GAP);
        let compact = area.w < 565. || rest.w < preview + GAP + play;
        for (id, key, icon, w, enabled) in [
            ("PreviewPreset", "Adv.Preview", "Preview", preview, true),
            (
                "PlayPreset",
                "Adv.Play",
                "Play",
                play,
                self.config.options.wake_enabled,
            ),
        ] {
            let width = if compact { BUTTON_H } else { w };
            let label = if compact { String::new() } else { ui.t(key) };
            let style = if enabled {
                Button::Tonal
            } else {
                Button::Disabled
            };
            ui.button(id, rest.left(width), label, icon, style);
            if !enabled {
                ui.cover(id, rest.left(width));
            }
            ui.tip(id, ui.t(if enabled { key } else { "Adv.NeedWake" }));
            rest = rest.skip(width + GAP);
        }
    }
    fn fields(&self, ui: &mut Ui, area: Rect, preset: &WakePreset, hints: &[(String, f32)]) {
        ui.field_style(
            "PresetName",
            area.top(44.),
            &preset.name,
            &ui.t("Adv.Name"),
            Input::Text,
            14.,
            Align::Start,
            80,
        );
        let toolbar = area.shift(0., 52.).top(BUTTON_H);
        let w = button(
            ui,
            toolbar.cut(BUTTON_H + GAP),
            "AddStep",
            "Adv.Add",
            "Add",
            Button::Tonal,
        );
        let capture = toolbar.skip(w + GAP);
        let button_style = if self.can_record() {
            Button::Tonal
        } else {
            Button::Disabled
        };
        let width = button(
            ui,
            capture,
            "CaptureActions",
            "Interaction.Start",
            "Record",
            button_style,
        );
        if !self.can_record() {
            ui.cover("CaptureActions", capture.left(width));
            ui.tip("CaptureActions", ui.t("Adv.NeedRecord"));
        }
        let mut y = toolbar.bottom() + GAP;
        for (s, h) in hints {
            ui.wrap(r(area.x, y, area.w, *h), s, 13., ui.p.muted);
            y += *h + 4.;
        }
    }
    pub(super) fn editor(&mut self, ui: &mut Ui, Page { body, footer }: Page) {
        self.footer(ui, footer);
        let preset = &self.draft.as_ref().unwrap().edit;
        let options = &self.config.options;
        let hint = if !options.wake_enabled {
            Some("Adv.EnableHint")
        } else if self.dry_run {
            Some("Adv.Dry")
        } else {
            None
        };
        let hints: Vec<_> = [
            hint,
            (!self.can_record() && options.wake_enabled).then_some("Adv.NeedRecord"),
            preset.requires_review.then_some("PresetReview"),
        ]
        .into_iter()
        .flatten()
        .map(|key| {
            let text = ui.t(key);
            let h = lines(ui, &text, Scroll::content(body).w, 13.);
            (text, h)
        })
        .collect();
        let header_h = 104. + hints.iter().map(|(_, h)| h + 4.).sum::<f32>();
        let pinned = body.w >= 510. && body.h >= header_h + 176.;
        let viewport = if pinned {
            self.fields(ui, body.top(header_h), preset, &hints);
            body.shift(0., header_h).top(body.h - header_h)
        } else {
            body
        };
        self.rows_start = if pinned { 0. } else { header_h };
        let width = Scroll::content(viewport).w;
        let wide = width > 680.;
        let row_h = if wide { 83. } else { 131. };
        self.row_pitch = row_h + GAP;
        let suggestions = if preset.steps.is_empty() {
            suggestions(ui, width)
        } else {
            Vec::new()
        };
        let height = if let Some((_, _, last)) = suggestions.last() {
            last.bottom() + 20.
        } else {
            self.row_pitch * preset.steps.len() as f32
        };
        let reveal = self
            .reveal
            .take()
            .map(|i| (self.rows_start + i as f32 * self.row_pitch, row_h));
        let area = self
            .scroll
            .begin(ui, viewport, height + self.rows_start, reveal);
        if !pinned {
            self.fields(ui, area.top(header_h), preset, &hints);
        }
        let rows = area.shift(0., self.rows_start);
        if preset.steps.is_empty() {
            card(ui, rows.top(height), false);
            ui.text(
                rows.shift(20., 16.).top(24.).cut(40.),
                ui.t("Adv.Choose"),
                16.,
                ui.p.on_soft,
                600,
                Align::Start,
            );
            for (kind, icon, location) in suggestions {
                let key = kind.as_str();
                ui.button(
                    &format!("Add{key}"),
                    location.shift(rows.x, rows.y),
                    ui.t(&format!("Step.{key}")),
                    icon,
                    Button::Tonal,
                );
            }
        }
        for (i, step) in preset.steps.iter().enumerate() {
            let row = rows.shift(0., i as f32 * self.row_pitch).top(row_h);
            if row.intersect(viewport).empty() {
                continue;
            }
            self.row(ui, row, i, step, i + 1 == preset.steps.len(), wide);
        }
        self.scroll.end(ui);
    }
    fn row(&self, ui: &mut Ui, row: Rect, i: usize, step: &AutomationStep, last: bool, wide: bool) {
        let name = format!("Step{i}");
        let start = self.dragging.is_some_and(|d| d.start == i);
        let highlight = self.dragging.is_some_and(|d| d.landing == Some(i));
        card(ui, row, highlight);
        if start {
            ui.outline(row.inset(1.), 16., ui.p.focus, 1.5);
        }
        let area = row.inset(12.);
        let label = ui.t("Adv.Try");
        let test_w = button_width(ui, &label, true);
        let action_w = 5. * (BUTTON_H + GAP) + test_w;
        let (header, tools) = if wide {
            (
                area.cut(action_w + 12.),
                area.end(action_w).mid(action_w, BUTTON_H),
            )
        } else {
            (area.top(59.), area.last(BUTTON_H))
        };
        let grip = header.left(40.).mid(40., 40.);
        let handle = format!("{name}Grip");
        ui.drag(&handle, grip, Cursor::Move);
        ui.state(&handle, grip, 20.);
        ui.icon(grip.mid(20., 20.), "Grip", ui.p.muted);
        ui.tip(&handle, ui.t("Adv.Move"));
        let meta = header.skip(46.).cut(58.);
        let dim = |color| {
            if step.enabled && !start {
                color
            } else {
                opacity(color, 140)
            }
        };
        let title = format!("{:02}   {}", i + 1, step_label(&ui.l, step));
        ui.text(meta.top(20.), title, 14., dim(ui.p.ink), 600, Align::Start);
        let description = describe(&ui.l, step);
        ui.label(
            meta.shift(0., 21.).top(18.),
            &description,
            13.,
            dim(ui.p.muted),
        );
        ui.cover(&name, meta);
        ui.tip(&name, description);
        let (key, ink) = match step.classify(&self.config.options) {
            SessionRequirement::Background => ("WakeAuth.Background", ui.p.on_soft),
            SessionRequirement::Interactive => ("WakeAuth.Desktop", ui.p.on_soft),
            SessionRequirement::PermissionMissing => ("WakeAuth.Grant", ui.p.warning),
        };
        let access = format!("{name}Access");
        ui.label(meta.last(18.), ui.t(key), 12., dim(ink));
        ui.cover(&access, meta.last(18.));
        ui.tip(&access, ui.t(key));
        let toggle = format!("{name}Enabled");
        ui.toggle(&toggle, header.end(48.), step.enabled, true);
        ui.tip(&toggle, ui.t("Adv.Enable"));
        let pitch = ((tools.w - BUTTON_H) / 5.).clamp(30., BUTTON_H + GAP);
        let w = (pitch - 4.).min(BUTTON_H);
        for (n, (icon, key, enabled)) in [
            ("Up", "Adv.Up", i > 0),
            ("Down", "Adv.Down", !last),
            ("Edit", "Adv.EditStep", true),
            ("Copy", "Adv.Copy", true),
            ("Delete", "Delete", true),
        ]
        .into_iter()
        .enumerate()
        {
            let slot = tools.shift(pitch * n as f32, 0.).left(w);
            if enabled {
                ui.icon_button(&format!("{name}{icon}"), slot, icon, ui.t(key));
            } else {
                ui.icon(slot.mid(20., 20.), icon, opacity(ui.p.muted, 115));
            }
        }
        let test = format!("{name}Test");
        let compact = tools.w < action_w;
        let rect = tools
            .skip(5. * pitch)
            .left(if compact { BUTTON_H } else { test_w });
        let enabled = step.enabled && self.config.options.wake_enabled;
        ui.button(
            &test,
            rect,
            if compact { "" } else { &label },
            "Play",
            if enabled {
                Button::Tonal
            } else {
                Button::Disabled
            },
        );
        if !enabled {
            ui.cover(&test, rect);
        }
        let key = if !step.enabled {
            "Adv.StepOff"
        } else if !enabled {
            "Adv.NeedWake"
        } else {
            "Adv.Try"
        };
        ui.tip(&test, ui.t(key));
    }
}

fn suggestions(ui: &Ui, width: f32) -> Vec<(StepKind, &'static str, Rect)> {
    let mut x = 20.;
    let mut y = 55.;
    CHOICES
        .into_iter()
        .map(|(kind, icon)| {
            let label = ui.t(&format!("Step.{}", kind.as_str()));
            let w = button_width(ui, &label, true).min(width - 40.);
            if x > 20. && x + w > width - 20. {
                x = 20.;
                y += BUTTON_H + GAP;
            }
            let rect = r(x, y, w, BUTTON_H);
            x += w + GAP;
            (kind, icon, rect)
        })
        .collect()
}
