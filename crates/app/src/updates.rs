//! Checking is cancelable; no worker owns a window or runs on the UI thread.
use super::*;
use chrono::{DateTime, Local};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tt_updates::Status;

pub struct Notification {
    generation: u64,
    outcome: Result<Status>,
    finished: bool,
    manual: bool,
}
#[derive(Default)]
pub struct Updates {
    worker: Option<Arc<AtomicBool>>,
    generation: u64,
    status: Option<Status>,
    last_check: String,
    error: Option<&'static str>,
}
impl Drop for Updates {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl Updates {
    pub fn ready(&self) -> bool {
        matches!(self.status, Some(Status::Ready(_)))
    }
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn version(&self) -> Option<&str> {
        if let Some(Status::Ready(v)) = &self.status {
            Some(v)
        } else {
            None
        }
    }
    pub fn cancel(&mut self) {
        if let Some(running) = self.worker.take() {
            running.store(true, Ordering::Release);
            self.generation = self.generation.wrapping_add(1);
            self.status = None;
        }
    }
    pub fn label(&self, l: &Locale) -> String {
        if let Some(key) = self.error {
            return l.t(key);
        }
        match &self.status {
            Some(Status::Checking) => l.t("Checking"),
            Some(Status::Current) => l.format("UpToDate", &[&self.last_check]),
            Some(Status::Available(v)) => l.format("UpdateAvailable", &[v]),
            Some(Status::Downloading {
                version,
                bytes,
                total,
            }) => l.format(
                "Downloading",
                &[version, &(bytes.saturating_mul(100) / total.max(&1))],
            ),
            Some(Status::Ready(v)) => l.format("UpdateReady", &[v]),
            Some(Status::Deferred { until_unix }) => {
                let next = DateTime::from_timestamp(*until_unix, 0)
                    .map(|v| v.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default();
                l.format("UpdateBusy", &[&next])
            }
            _ => String::new(),
        }
    }
}

impl Desktop {
    pub fn apply_update(&self, restart: bool) -> Result<bool> {
        tt_updates::apply(&self.exe, restart)
            .map_err(|err| anyhow::anyhow!("{}", self.t(tt_updates::error_key(&err))))
    }

    pub fn check_updates(&mut self, ctx: &mut Context, manual: bool) -> Result<()> {
        if self.profile.isolated {
            if manual {
                self.notice(ctx, self.t("UpdateDev"), None);
            }
            return Ok(());
        }
        if self.updates.ready() || self.updates.busy() {
            return Ok(());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let generation = self.updates.generation.wrapping_add(1);
        self.updates.generation = generation;
        self.updates.worker = Some(cancel.clone());
        self.updates.status = Some(Status::Checking);
        self.updates.error = None;
        let tx = ctx.sender();
        let exe = self.exe.clone();
        let download = manual || self.settings.check_for_updates;
        std::thread::spawn(move || {
            let mut percent = None;
            let outcome = tt_updates::check(&exe, manual, download, &cancel, |status| {
                if let Status::Downloading { bytes, total, .. } = status {
                    let n = bytes.saturating_mul(100) / total.max(1);
                    if percent == Some(n) {
                        return;
                    }
                    percent = Some(n);
                }
                if !tx.send(Notification {
                    generation,
                    outcome: Ok(status),
                    finished: false,
                    manual,
                }) {
                    cancel.store(true, Ordering::Release);
                }
            });
            tx.send(Notification {
                generation,
                outcome,
                finished: true,
                manual,
            });
        });
        Ok(())
    }
    pub fn update_changed(&mut self, ctx: &mut Context, msg: Notification) -> Result<()> {
        if msg.generation != self.updates.generation {
            return Ok(());
        }
        if msg.finished {
            self.updates.worker = None;
        }
        let mut delay = 6 * 3600;
        match msg.outcome {
            Ok(status) => {
                if let Status::Deferred { until_unix } = status {
                    delay = (until_unix - Local::now().timestamp()).clamp(60, 86400) as u64;
                }
                self.updates.status = Some(status);
                self.updates.last_check = Local::now().format("%H:%M").to_string();
            }
            Err(e) => {
                let key = tt_updates::error_key(&e);
                log(&self.profile.data, &format!("Update failed: {key}"));
                self.updates.error = Some(key);
                self.updates.status = None;
                delay = 30 * 60;
            }
        }
        if msg.finished && self.settings.check_for_updates && !self.updates.ready() {
            ctx.after(events::UPDATES, delay * 1000);
        }
        if msg.finished && self.updates.ready() {
            ctx.refresh_tray();
        }
        if msg.manual && msg.finished {
            let text = self.updates.label(&self.lang);
            if !text.is_empty() {
                self.notice(ctx, text, None);
            }
        }
        Ok(())
    }
    pub fn updates_height(&self, ui: &Ui, width: f32) -> f32 {
        self.updates.panel(ui, r(0., 0., width, 0.)).height
    }
    pub fn updates_panel(&self, ui: &mut Ui, b: Rect) {
        let panel = self.updates.panel(ui, b);
        ui.wrap(panel.title, ui.t("AutoUpdate"), 14., ui.p.ink);
        ui.toggle(
            "settings.update",
            panel.switch,
            self.settings.check_for_updates,
            !self.profile.isolated,
        );
        let ready = self.updates.ready();
        ui.button(
            if ready {
                "updates.restart"
            } else {
                "updates.check"
            },
            panel.action,
            ui.t(if ready { "UpdateNow" } else { "CheckNow" }),
            "",
            if self.updates.busy() {
                Button::Disabled
            } else {
                Button::Tonal
            },
        );
        ui.wrap(
            panel.info,
            panel.message,
            13.,
            if self.updates.error.is_some() {
                ui.p.danger
            } else {
                ui.p.muted
            },
        );
    }
}

// Both Settings and About use this measurement, including in narrow
// user-defined layouts. Keep long translations and errors clear of buttons.
struct Panel {
    title: Rect,
    switch: Rect,
    action: Rect,
    info: Rect,
    message: String,
    height: f32,
}
impl Updates {
    fn panel(&self, ui: &Ui, bounds: Rect) -> Panel {
        let title_width = bounds.cut(66.).w;
        let title_height = ui
            .measure(ui.l.get("AutoUpdate"), 14., title_width)
            .1
            .ceil()
            + 2.;
        let header = bounds.top((title_height + 4.).max(45.));
        let title = header.left(title_width).mid(title_width, title_height);
        let label = ui.l.get(if self.ready() {
            "UpdateNow"
        } else {
            "CheckNow"
        });
        let width = (ui.width(label, 14.) + 52.).max(132.).min(bounds.w);
        let row = r(bounds.x, header.bottom() + 9., bounds.w, 42.);
        let message = self.label(&ui.l);
        let fit = |w| ui.measure(&message, 13., w).1.ceil() + 2.;
        let side = row.skip(width + 14.);
        let (info, bottom) = if bounds.w < 420. || side.w < 151. || fit(side.w) > row.h {
            let below = row.shift(0., 49.).top(fit(row.w).max(54.));
            (below, below.bottom())
        } else {
            (side, row.bottom() + 14.)
        };
        Panel {
            title,
            switch: header.end(50.).mid(50., 45.),
            action: row.left(width),
            info,
            message,
            height: bottom - bounds.y,
        }
    }
}

#[cfg(test)]
#[test]
fn localized_update_messages_fit_without_overlapping_actions() {
    struct Probe(Locale);
    impl View for Probe {
        fn style(&self) -> Style {
            Style::new(Theme::Light, self.0.clone())
        }
        fn event(&mut self, _: &mut Context, _: Event) -> Result<()> {
            Ok(())
        }
        fn draw(&mut self, ui: &mut Ui) {
            let mut updates = Updates::default();
            for width in [184., 236., 360., 420., 475., 640., 900.] {
                for error in [
                    None,
                    Some("UpdateDenied"),
                    Some("UpdateSignature"),
                    Some("UpdateStorage"),
                ] {
                    updates.error = error;
                    updates.status = if error.is_none() {
                        Some(Status::Ready("2.1.0".into()))
                    } else {
                        None
                    };
                    let p = updates.panel(ui, r(10., 0., width, 0.));
                    assert!(p.title.intersect(p.switch).empty());
                    assert!(p.action.intersect(p.info).empty());
                    assert!(p.title.bottom() <= p.action.y && p.switch.bottom() <= p.action.y);
                    assert!(p.action.right() <= width + 10. && p.info.bottom() <= p.height);
                    assert!(ui.measure(&p.message, 13., p.info.w).1 <= p.info.h);
                }
            }
        }
    }
    for &(code, _, _) in &LANGUAGES[1..] {
        test_regions(
            &WindowSpec::new("test", 922., 450.),
            &mut Probe(Locale::new(code)),
        );
    }
}
