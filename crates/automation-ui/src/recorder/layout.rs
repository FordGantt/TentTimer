use super::*;

impl Picker {
    pub(super) fn draw_picker(&mut self, ui: &mut Ui) {
        let Page { mut body, footer } =
            Page::draw(ui, &ui.t("Interaction.Title"), false, &self.error);
        actions(
            ui,
            footer,
            "CancelRecorder",
            "StartRecorder",
            "Interaction.Start",
            if self.ready() {
                Button::Primary
            } else {
                Button::Disabled
            },
        );
        let status = self.status();
        if self.error.is_empty() && !status.is_empty() {
            let h = lines(ui, &status, body.w, 13.);
            let color = if self.launch.is_some() {
                ui.p.warning
            } else {
                ui.p.muted
            };
            ui.wrap(body.last(h), status, 13., color);
            body.h -= h + 10.;
        }
        let width = Scroll::content(body).w;
        let intro = ui.t("Interaction.Permission");
        let privacy = ui.t("Interaction.Privacy");
        let intro_h = lines(ui, &intro, width - 44., 14.);
        let privacy_h = lines(ui, &privacy, width, 13.);
        let empty = ui.t("Interaction.Empty");
        let empty_h = lines(ui, &empty, width - 32., 13.);
        let app_h = if self.apps.is_empty() {
            empty_h + 32.
        } else {
            self.apps.len() as f32 * 57. + 20.
        };
        let launch = ui.t(if self.allow_launch {
            "Interaction.AddLaunch"
        } else {
            "Interaction.LaunchOff"
        });
        let launch_h = lines(ui, &launch, width, 13.);
        let path_h = self
            .launch
            .as_ref()
            .map_or(0., |id| lines(ui, &id.canonical_path, width, 13.) + GAP);
        let limits_h = if width < 460. { 76. } else { 40. };
        let mut count = ui.t("Interaction.CountLimit");
        if self.available < STEP_LIMIT {
            let used = format!("{}/{STEP_LIMIT}", STEP_LIMIT - self.available);
            count.push_str("  ·  ");
            count.push_str(&ui.fmt("Adv.Steps", &[&used]));
        }
        let count_h = lines(ui, &count, width, 13.);
        let total = intro_h
            + 9.
            + privacy_h
            + 14.
            + 50.
            + app_h
            + 14.
            + if self.allow_launch { 48. } else { 0. }
            + path_h
            + launch_h
            + 30.
            + limits_h
            + GAP
            + count_h
            + GAP;
        let mut row = self.scroll.begin(ui, body, total, None);
        ui.fill(row.top(34.).left(34.), 11., ui.p.primary_soft);
        ui.icon(row.top(34.).left(34.).mid(20., 20.), "Shield", ui.p.primary);
        ui.wrap(row.skip(44.).top(intro_h), intro, 14., ui.p.ink);
        row.y += intro_h + 9.;
        ui.wrap(row.top(privacy_h), privacy, 13., ui.p.muted);
        row.y += privacy_h + 14.;
        let refresh_w = button_width(ui, &ui.t("Interaction.Refresh"), true).min(width * 0.48);
        let head = row.top(BUTTON_H);
        ui.text(
            head.cut(refresh_w + GAP),
            ui.t("Interaction.Choose"),
            14.,
            ui.p.ink,
            600,
            Align::Start,
        );
        button(
            ui,
            head.end(refresh_w),
            "RefreshRecorder",
            "Interaction.Refresh",
            "Restart",
            if self.loading {
                Button::Disabled
            } else {
                Button::Tonal
            },
        );
        row.y += 50.;
        let area = row.top(app_h);
        card(ui, area, false);
        if self.apps.is_empty() {
            if !self.loading {
                ui.wrap(area.inset(16.), empty, 13., ui.p.muted);
            }
        } else {
            for (i, app) in self.apps.iter().enumerate() {
                let rect = area.inset(10.).shift(0., i as f32 * 57.).top(54.);
                if !rect.intersect(body).empty() {
                    app_row(ui, rect, app, self.selected.contains(&app.process_id));
                }
            }
        }
        row.y = area.bottom() + 14.;
        if self.allow_launch {
            let choice = row.top(BUTTON_H);
            button(
                ui,
                choice.cut(48.),
                "ChooseRecorderExe",
                "Interaction.Browse",
                "Folder",
                if self.authorizing {
                    Button::Disabled
                } else {
                    Button::Tonal
                },
            );
            row.y += 48.;
            if let Some(id) = &self.launch {
                ui.icon_button(
                    "ForgetLaunch",
                    choice.end(BUTTON_H),
                    "Close",
                    ui.t("Interaction.Remove"),
                );
                ui.wrap(row.top(path_h - GAP), &id.canonical_path, 13., ui.p.ink);
                row.y += path_h;
            }
        }
        ui.wrap(row.top(launch_h), launch, 13., ui.p.muted);
        row.y += launch_h + 14.;
        ui.rule(row.x, row.y, row.w);
        row.y += 16.;
        let limits = row.top(limits_h);
        let buttons = if width < 460. {
            ui.text(
                limits.top(26.),
                ui.t("Interaction.Limit"),
                14.,
                ui.p.ink,
                600,
                Align::Start,
            );
            limits.last(BUTTON_H)
        } else {
            ui.text(
                limits.cut(254.),
                ui.t("Interaction.Limit"),
                14.,
                ui.p.ink,
                600,
                Align::Start,
            );
            limits.end(246.)
        };
        let pitch = (buttons.w + 6.) / 3.;
        for (i, n) in MINUTES.into_iter().enumerate() {
            let rect = buttons.shift(i as f32 * pitch, 0.).left(pitch - 6.);
            let id = format!("RecorderDuration{n}");
            let label = ui.fmt("Interaction.Minute", &[&n]);
            ui.button(
                &id,
                rect,
                &label,
                "",
                if n == self.minutes {
                    Button::Primary
                } else {
                    Button::Plain
                },
            );
            ui.tip(&id, label);
        }
        ui.wrap(
            limits.shift(0., limits_h + GAP).top(count_h),
            count,
            13.,
            ui.p.muted,
        );
        self.scroll.end(ui);
    }
}

fn app_row(ui: &mut Ui, area: Rect, app: &RecorderApplication, selected: bool) {
    let id = format!("RecorderTarget{}", app.process_id);
    if selected {
        ui.fill(area, 12., ui.p.primary_soft);
    }
    ui.hit(&id, area);
    ui.state(&id, area, 12.);
    ui.tip(&id, &app.path);
    let check = area.left(42.).mid(20., 20.);
    if selected {
        ui.fill(check, 5., ui.p.primary);
        ui.icon(check.inset(2.), "Check", ui.p.on_primary);
    } else {
        ui.outline(check, 5., ui.p.strong_outline, 1.5);
    }
    let file = app.path.rsplit(['\\', '/']).next().unwrap_or(&app.path);
    let text = area.skip(48.).cut(8.).pad(0., 6.);
    ui.text(
        text.top(20.),
        format!("{file}   ·   {}", app.process_id),
        14.,
        ui.p.ink,
        600,
        Align::Start,
    );
    ui.label(text.last(19.), &app.path, 13., ui.p.muted);
}

impl Toolbar {
    pub(super) fn draw_toolbar(&self, ui: &mut Ui) {
        let body = ui.bounds().inset(12.);
        card(ui, ui.bounds().inset(1.), false);
        let head = body.top(57.);
        ui.icon(head.left(19.).mid(18., 18.), "Grip", ui.p.muted);
        let state = self.status.state;
        let key = self.status.error.as_deref().unwrap_or(match state {
            RecorderState::Waiting => "Interaction.Switch",
            RecorderState::Paused => "Interaction.Paused",
            RecorderState::Recording => "Interaction.Recording",
            RecorderState::Complete => "Interaction.Stopped",
            RecorderState::Failed => "Interaction.Registration",
        });
        let color = match state {
            RecorderState::Recording => ui.p.danger,
            RecorderState::Failed => ui.p.warning,
            _ => ui.p.track,
        };
        ui.dot(head.skip(26.).left(12.).center(), 5.5, color);
        let title = head.skip(46.).cut(72.);
        let h = lines(ui, &ui.t(key), title.w, 14.).min(title.h);
        ui.wrap(title.mid(title.w, h), ui.t(key), 14., ui.p.ink);
        let seconds = self.status.remaining.as_secs_f64().ceil() as u64;
        ui.digits(
            head.end(68.),
            format!("{:02}:{:02}", seconds / 60, seconds % 60),
            18.,
            ui.p.ink,
            600,
            Align::End,
        );
        ui.drag("RecorderGrip", head, Cursor::Move);
        ui.tip(
            "RecorderGrip",
            format!("{}\n{}", ui.t(key), ui.t("Interaction.DragBar")),
        );
        let detail = body.shift(0., 59.).top(23.);
        let count = ui.fmt(
            "Interaction.Count",
            &[&self.status.count, &self.status.skipped],
        );
        let count_w = (ui.width(&count, 13.) + 4.).min(body.w * 0.69);
        ui.text(detail.end(count_w), count, 13., ui.p.muted, 400, Align::End);
        ui.label(
            detail.cut(count_w + GAP),
            self.status
                .application_name
                .as_deref()
                .unwrap_or("TentTimer"),
            13.,
            ui.p.muted,
        );
        let row = body.last(BUTTON_H);
        let pitch = (row.w + 6.) / 3.;
        let live = self.session.is_some();
        for (i, (id, key, kind)) in [
            ("DiscardRecording", "Interaction.Cancel", Button::Plain),
            (
                "PauseRecorder",
                if state == RecorderState::Paused {
                    "Interaction.Continue"
                } else {
                    "Interaction.Pause"
                },
                if live && !self.done() {
                    Button::Tonal
                } else {
                    Button::Disabled
                },
            ),
            (
                "FinishRecorder",
                "Interaction.Stop",
                if live && (state != RecorderState::Failed || self.status.count > 0) {
                    Button::Primary
                } else {
                    Button::Disabled
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = row.shift(i as f32 * pitch, 0.).left(pitch - 6.);
            let text = ui.t(key);
            ui.button(id, rect, "", "", kind);
            let color = match kind {
                Button::Plain => ui.p.ink,
                Button::Primary => ui.p.on_primary,
                Button::Tonal => ui.p.on_soft,
                _ => opacity(ui.p.muted, 135),
            };
            let font = (14. * (rect.w - 10.) / ui.width(&text, 14.).max(1.)).clamp(10., 14.);
            ui.text(rect.pad(4., 0.), &text, font, color, 600, Align::Center);
            ui.tip(id, text);
        }
    }
}
