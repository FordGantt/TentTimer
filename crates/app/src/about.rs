use super::*;

const TOPICS: [(&str, &str); 8] = [
    ("Basic", "Info"),
    ("Schedules", "Calendar"),
    ("Wake", "Wake"),
    ("Layout", "Palette"),
    ("Audit", "History"),
    ("Presets", "Play"),
    ("Record", "Record"),
    ("Support", "Settings"),
];
const LINKS: [(&str, &str, &str); 4] = [
    ("about.project", "ProjectHome", "Globe"),
    ("website", "Attribution", "Guide"),
    ("feedback", "ReportBug", "Open"),
    ("data", "OpenData", "Folder"),
];
#[derive(Default)]
pub struct Guide {
    pub query: String,
    expanded: [bool; 8],
}
struct Topic<'a> {
    n: usize,
    title: &'a str,
    height: f32,
    icon: &'static str,
}

impl Guide {
    fn topics<'a>(&self, ui: &'a Ui, width: f32) -> Vec<Topic<'a>> {
        let l = &ui.l;
        let filter = self.query.trim().to_lowercase();
        TOPICS
            .iter()
            .enumerate()
            .filter_map(|(i, &(key, icon))| {
                let a = format!("Guide.{key}");
                let b = format!("{a}Body");
                let title = l.lookup(&a)?;
                let body = l.lookup(&b)?;
                if !filter.is_empty()
                    && !title.to_lowercase().contains(&filter)
                    && !body.to_lowercase().contains(&filter)
                {
                    return None;
                }
                let height = if self.expanded[i] {
                    ui.measure(body, 14., (width - 64.).max(60.)).1 + 22.
                } else {
                    0.
                };
                Some(Topic {
                    n: i,
                    title,
                    height,
                    icon,
                })
            })
            .collect()
    }
    fn height(&self, ui: &Ui, w: f32) -> f32 {
        133. + self
            .topics(ui, w)
            .iter()
            .map(|t| 48. + t.height)
            .sum::<f32>()
            .max(54.)
    }
    fn paint(&self, ui: &mut Ui, rect: Rect) {
        ui.fill(rect, 21., ui.p.subtle);
        let inner = rect.inset(16.);
        ui.icon(
            inner.top(34.).left(36.).mid(22., 22.),
            "Guide",
            ui.p.primary,
        );
        ui.text(
            inner.top(34.).skip(42.),
            ui.t("Guide"),
            18.,
            ui.p.on_soft,
            600,
            Align::Start,
        );
        let field = inner.top(42.).shift(0., 42.);
        ui.field(
            "about.search",
            field,
            &self.query,
            &ui.t("Guide.Find"),
            Input::Search,
        );
        let mut y = field.bottom() + 11.;
        let topics: Vec<_> = self
            .topics(ui, rect.w)
            .into_iter()
            .map(|v| (v.n, v.title.to_owned(), v.height, v.icon))
            .collect();
        if topics.is_empty() {
            ui.text(
                inner.last(45.),
                ui.t("Guide.No"),
                14.,
                ui.p.muted,
                400,
                Align::Center,
            );
        }
        for (i, title, height, icon) in topics {
            let row = r(inner.x, y, inner.w, 43.);
            let id = format!("about.topic.{i}");
            ui.fill(r(row.x, y, row.w, 43. + height), 13., ui.p.surface);
            ui.hit(&id, row);
            ui.state(&id, row, 13.);
            ui.icon(row.left(46.).mid(19., 19.), icon, ui.p.muted);
            ui.tip(&id, &title);
            ui.label(row.skip(45.).cut(35.), title, 14., ui.p.ink);
            ui.icon(
                row.end(43.).mid(14., 14.),
                if self.expanded[i] { "Up" } else { "Down" },
                ui.p.muted,
            );
            if height > 0. {
                let body = r(row.x + 16., row.bottom(), row.w - 32., height - 14.);
                ui.wrap(
                    body,
                    ui.t(&format!("Guide.{}Body", TOPICS[i].0)),
                    14.,
                    ui.p.muted,
                );
            }
            y += 48. + height;
        }
    }
}
impl Desktop {
    pub fn about_page(&mut self, ui: &mut Ui, view: Rect) {
        let ids = [
            "version",
            "about.guide",
            "updates",
            "about.project",
            "website",
            "feedback",
            "data",
        ];
        let heights = ids.map(|key| self.about_height(ui, key, view.w));
        self.scroll.fit(view.h, heights.iter().sum::<f32>() + 126.);
        let mut y = view.y - self.scroll.offset;
        for (key, h) in ids.into_iter().zip(heights) {
            let b = r(view.x, y, view.w, h);
            if !view.intersect(b).empty() {
                self.about_part(ui, key, b);
            }
            y += h + if matches!(key, "version" | "about.guide" | "updates") {
                22.
            } else {
                4.
            };
        }
        ui.label(
            r(view.x + 14., y + 12., view.w - 28., 25.),
            "TentTimer © 2026 FordGantt   ·   MIT",
            13.,
            ui.p.muted,
        );
    }
    pub fn about_height(&self, ui: &Ui, key: &str, w: f32) -> f32 {
        match key {
            "version" => {
                if w < 287. {
                    190.
                } else {
                    134.
                }
            }
            "about.guide" => self.guide.height(ui, w),
            "updates" => self.setting_height(ui, key, w) + 37.,
            "data" => {
                75. + ui
                    .measure(&self.profile.data.to_string_lossy(), 13., w - 28.)
                    .1
            }
            _ => 54.,
        }
    }
    pub fn about_part(&self, ui: &mut Ui, key: &str, b: Rect) {
        match key {
            "version" => {
                ui.fill(b, 22., ui.p.hero);
                let compact = b.w < 287.;
                let logo = if compact {
                    b.top(90.).mid(72., 72.)
                } else {
                    b.left(137.).mid(89., 89.)
                };
                ui.logo(logo);
                let text = if compact {
                    b.last(95.)
                } else {
                    b.skip(135.).mid(b.w - 135., 95.)
                };
                let align = if compact { Align::Center } else { Align::Start };
                ui.text(text.top(38.), "TentTimer", 25., ui.p.hero_ink, 600, align);
                ui.text(
                    text.top(22.).shift(0., 42.),
                    VERSION,
                    15.,
                    ui.p.on_soft,
                    400,
                    align,
                );
                ui.text(
                    text.top(22.).shift(0., 68.),
                    "Author: FordGantt",
                    14.,
                    ui.p.on_soft,
                    400,
                    align,
                );
            }
            "about.guide" => self.guide.paint(ui, b),
            "updates" => {
                controls::section(ui, b.top(34.), &ui.t("Updates"));
                self.updates_panel(ui, b.last(b.h - 37.));
            }
            _ => {
                if let Some(&(_, label, symbol)) = LINKS.iter().find(|v| v.0 == key) {
                    let id = if key.starts_with("about.") {
                        key.to_string()
                    } else {
                        format!("about.{key}")
                    };
                    let row = b.top(53.);
                    ui.hit(&id, row);
                    ui.state(&id, row, 14.);
                    ui.icon(row.left(45.).mid(20., 20.), symbol, ui.p.muted);
                    ui.label(row.skip(48.).cut(44.), ui.t(label), 14., ui.p.ink);
                    ui.icon(row.end(42.).mid(17., 17.), "Open", ui.p.muted);
                    let tip = if key == "data" {
                        self.profile.data.display().to_string()
                    } else {
                        ui.t(label)
                    };
                    ui.tip(&id, tip);
                    if key == "data" {
                        let text = b.last(b.h - 55.).pad(14., 0.);
                        ui.wrap(
                            text,
                            self.profile.data.display().to_string(),
                            13.,
                            ui.p.muted,
                        );
                    } else {
                        ui.rule(b.x + 12., b.bottom(), b.w - 24.);
                    }
                }
            }
        }
    }
    pub fn about_click(&mut self, ctx: &mut Context, id: &str) -> Result<()> {
        if let Some(n) = id
            .strip_prefix("about.topic.")
            .and_then(|v| v.parse::<usize>().ok())
            && n < TOPICS.len()
        {
            self.guide.expanded[n] = !self.guide.expanded[n];
            self.discovery.suspend();
            return Ok(());
        }
        if self.profile.isolated {
            return Ok(());
        }
        match id {
            "about.project" => open_link(ctx.hwnd, "https://github.com/FordGantt/TentTimer")?,
            "about.feedback" => open_link(
                ctx.hwnd,
                "https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml",
            )?,
            "about.website" => {
                let notice = self.exe.with_file_name("NOTICE.txt");
                if notice.is_file() {
                    open_document(ctx.hwnd, &notice)?;
                } else {
                    open_link(
                        ctx.hwnd,
                        "https://github.com/FordGantt/TentTimer/blob/main/NOTICE",
                    )?;
                }
            }
            "about.data" => open_document(ctx.hwnd, &self.profile.data)?,
            _ => {}
        }
        Ok(())
    }
}
