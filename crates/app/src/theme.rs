//! Theme documents preserve 1.x IDs, logical geometry and original wallpaper
//! references. Only the active revision pointer lives in power settings.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use tt_store::{Settings, read_bytes, write_bytes};
use tt_ui::{Fit, Rect, Theme, Wallpaper, system_dark};
use uuid::Uuid;
#[derive(
    Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub enum Page {
    #[default]
    Home,
    Settings,
    About,
    Navigation,
    Editor,
    Upcoming,
    History,
    Advanced,
}
impl Page {
    pub const CUSTOM: [Self; 7] = [
        Self::Home,
        Self::Upcoming,
        Self::History,
        Self::Settings,
        Self::About,
        Self::Navigation,
        Self::Editor,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "AllSchedules",
            Self::Settings => "Settings",
            Self::About => "About",
            Self::Navigation => "Navigation",
            Self::Editor => "EditorPage",
            Self::Upcoming => "UpcomingSchedules",
            Self::History => "History",
            Self::Advanced => "Advanced",
        }
    }
    pub fn name(self) -> &'static str {
        if self == Self::Home {
            "HomePage"
        } else {
            self.label()
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Module {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub page: Page,
    pub span: i32,
    pub min_span: i32,
    pub template: &'static str,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Slot {
    pub id: String,
    pub page: Page,
    #[serde(default = "full")]
    pub span: i32,
    #[serde(default = "normal")]
    pub size: i32,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub frame: Option<BoxFrame>,
}
fn full() -> i32 {
    3
}
fn normal() -> i32 {
    2
}
impl Module {
    pub fn slot(&self) -> Slot {
        Slot {
            id: self.id.into(),
            page: self.page,
            span: self.span,
            size: 2,
            group: None,
            hidden: false,
            frame: None,
        }
    }
    pub fn can_place(&self, page: Page) -> bool {
        use Page::*;
        match self.page {
            Home => matches!(page, Home | Settings | About),
            Settings | About => matches!(page, Home | Settings | About | Upcoming | History),
            _ => self.page == page,
        }
    }
    pub fn minimum(&self) -> f32 {
        match self.template {
            "schedules" => 296.,
            "filter" => 216.,
            "theme" | "language" | "warning" | "idle" => 198.,
            "clock" | "updates" | "version" | "advanced" => 184.,
            "edit.action" | "edit.time" | "edit.when" => 274.,
            "edit.quick" => 210.,
            "edit.name" => 140.,
            t if t.starts_with("nav.") || t.starts_with("quick.") => 128.,
            _ => 158.,
        }
    }
}
impl Slot {
    pub fn module(&self) -> &'static Module {
        definition(&self.id).expect("normalized layout")
    }
    pub fn block(&self) -> &str {
        self.group.as_deref().unwrap_or(&self.id)
    }
}
pub fn definition(id: &str) -> Option<&'static Module> {
    DEFS.iter().find(|m| m.id == id)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BoxFrame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub reference_width: f32,
}
impl BoxFrame {
    pub fn new(rect: Rect, width: f32) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.w,
            height: rect.h,
            reference_width: width,
        }
    }
    fn sanitize(self) -> Option<Self> {
        let mut v = self;
        if !(1.0..=32768.).contains(&v.reference_width)
            || ![v.x, v.y, v.width, v.height].iter().all(|n| n.is_finite())
            || v.width <= 0.
            || v.height <= 0.
        {
            return None;
        }
        v.width = v.width.min(v.reference_width);
        v.height = v.height.min(16_384.);
        v.x = v.x.clamp(0., v.reference_width - v.width);
        v.y = v.y.clamp(0., 16_384. - v.height);
        Some(v)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Background {
    pub path: Option<PathBuf>,
    pub fit: String,
    pub opacity: f32,
    pub blur: f32,
    pub overlay: f32,
}
impl Default for Background {
    fn default() -> Self {
        Self {
            path: None,
            fit: "Fill".into(),
            opacity: 0.65,
            blur: 0.,
            overlay: 0.25,
        }
    }
}
pub const FITS: [&str; 5] = ["Fill", "Fit", "Stretch", "Center", "Tile"];
impl Background {
    // v1 moved the old product directory. It did not always rewrite absolute
    // references inside the serialized theme. Never copy or delete a wallpaper.
    fn relink_after_upgrade(&mut self, dir: &Path) {
        let Some(old) = self.path.as_ref() else {
            return;
        };
        let Some(previous) = dir.parent().filter(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("TentTimer"))
        }) else {
            return;
        };
        let Some(roaming) = previous.parent() else {
            return;
        };
        let legacy = roaming.join("NapPilot");
        let Ok(relative) = old.strip_prefix(&legacy) else {
            return;
        };
        if !relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
            || old.exists()
        {
            return;
        }
        let moved = previous.join(relative);
        if moved.is_file() {
            self.path = Some(moved);
        }
    }
    pub fn settings(&self, revision: u64) -> Option<Wallpaper> {
        let file = self.path.clone()?;
        let fit = match self.fit.as_str() {
            "Tile" => Fit::Tile,
            "Fit" => Fit::Fit,
            "Center" => Fit::Center,
            "Stretch" => Fit::Stretch,
            _ => Fit::Fill,
        };
        Some(Wallpaper {
            file,
            revision,
            fit,
            opacity: self.opacity,
            blur: self.blur,
            shade: self.overlay,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Custom {
    pub base_theme: String,
    pub wallpaper: Background,
    pub modules: Vec<Slot>,
    #[serde(default = "yes")]
    pub snap_to_grid: bool,
}
fn yes() -> bool {
    true
}
impl Default for Custom {
    fn default() -> Self {
        let mut result = Self {
            base_theme: "System".into(),
            wallpaper: Background::default(),
            modules: DEFS.iter().map(Module::slot).collect(),
            snap_to_grid: true,
        };
        result.modules.sort_by_key(|s| s.page);
        result
    }
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Document {
    version: u32,
    profile: Custom,
}

const MAX_THEME_BYTES: u64 = 256 * 1024;
fn read_document(file: &Path) -> Result<Document> {
    let Some(raw) = read_bytes(file, MAX_THEME_BYTES)? else {
        anyhow::bail!("Profile not found")
    };
    Ok(serde_json::from_slice(
        raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw),
    )?)
}

impl Custom {
    pub fn read(dir: &Path, s: &Settings) -> (Self, bool) {
        let Some(id) = s.custom_theme_id.as_deref() else {
            return (Self::default(), s.theme == "Custom");
        };
        let load = || -> Result<Self> {
            ensure!(
                id.len() == 32 && Uuid::parse_str(id).is_ok(),
                "Invalid theme ID"
            );
            let file = dir.join(format!("appearance/theme-{id}.json"));
            let doc = read_document(&file)?;
            ensure!(
                doc.version == 1
                    && !doc.profile.modules.is_empty()
                    && doc.profile.modules.len() <= 512,
                "Unsupported layout"
            );
            let mut profile = doc.profile.normalized();
            profile.wallpaper.relink_after_upgrade(dir);
            Ok(profile)
        };
        load().map_or_else(|_| (Self::default(), true), |p| (p, false))
    }
    pub fn save(&self, dir: &Path) -> Result<Settings> {
        let document = Document {
            version: 1,
            profile: self.clone().normalized(),
        };
        let id = Uuid::new_v4().simple().to_string();
        let dest = dir.join(format!("appearance/theme-{id}.json"));
        let bytes = serde_json::to_vec(&document)?;
        ensure!(
            bytes.len() <= MAX_THEME_BYTES as usize,
            "Theme is too large"
        );
        let _gate = tt_store::lock(&dir.join("settings.json"))?;
        ensure!(!dest.try_exists()?, "Theme ID already in use");
        write_bytes(&dest, &bytes)?;
        let mut previous = None;
        let result = Settings::edit(dir, |s| {
            s.theme = "Custom".into();
            previous = s.custom_theme_id.replace(id);
        });
        if result.is_err() {
            let _ = std::fs::remove_file(dest);
        } else if let Some(id) = previous.filter(|v| v.len() == 32 && Uuid::parse_str(v).is_ok()) {
            let old = dir.join(format!("appearance/theme-{id}.json"));
            // Only retire a validated previous revision after the new settings
            // pointer is durable. Leave damaged and future documents alone.
            if read_document(&old).is_ok_and(|d| d.version == 1 && !d.profile.modules.is_empty()) {
                let _ = std::fs::remove_file(old);
            }
        }
        result
    }
    pub fn slots(&self, page: Page) -> impl Iterator<Item = &Slot> {
        self.modules.iter().filter(move |s| s.page == page)
    }
    pub fn changed(&self, page: Page) -> bool {
        !self
            .slots(page)
            .cloned()
            .eq(DEFS.iter().filter(|m| m.page == page).map(Module::slot))
    }
    pub fn normalized(mut self) -> Self {
        if !matches!(self.base_theme.as_str(), "Light" | "Dark" | "System") {
            self.base_theme = "System".into();
        }
        self.wallpaper.path = self
            .wallpaper
            .path
            .filter(|p| !p.to_string_lossy().trim().is_empty());
        self.wallpaper.opacity = self.wallpaper.opacity.clamp(0., 1.);
        self.wallpaper.blur = self.wallpaper.blur.clamp(0., 32.);
        self.wallpaper.overlay = self.wallpaper.overlay.clamp(0., 1.);
        if !FITS.contains(&self.wallpaper.fit.as_str()) {
            self.wallpaper.fit = "Fill".into();
        }
        let mut seen = HashSet::new();
        self.modules.retain_mut(|s| {
            if s.id == "parental" {
                s.id = "advanced".into();
            }
            let Some(m) = definition(&s.id) else {
                return false;
            };
            if !seen.insert(m.id) {
                return false;
            }
            if !m.can_place(s.page) {
                s.page = m.page;
                s.frame = None;
            }
            if s.hidden || s.group.as_deref().is_some_and(|s| s.trim().is_empty()) {
                s.group = None;
            }
            s.span = s.span.clamp(m.min_span, 3);
            s.size = s.size.clamp(1, 3);
            s.frame = s.frame.and_then(BoxFrame::sanitize);
            true
        });
        // A versioned default About page can lack newer entries in the
        // middle. Preserve its built-in renderer without reordering a page
        // whose owner moved, hid, resized or grouped even one existing item.
        if seen.len() < DEFS.len() {
            let about = || DEFS.iter().filter(|m| m.page == Page::About);
            let untouched = self
                .slots(Page::About)
                .cloned()
                .eq(about().filter(|m| seen.contains(m.id)).map(Module::slot));
            if untouched {
                self.modules.retain(|slot| slot.page != Page::About);
                self.modules.extend(about().map(Module::slot));
                seen.extend(about().map(|m| m.id));
            }
        }
        self.modules.extend(
            DEFS.iter()
                .filter(|m| !seen.contains(m.id))
                .map(Module::slot),
        );
        self.modules.sort_by_key(|s| s.page);
        let mut i = 0;
        while i < self.modules.len() {
            let first = self.modules[i].clone();
            if first.group.is_none() {
                i += 1;
                continue;
            }
            let mut end = i + 1;
            let mut span = first.span;
            for (k, s) in self.modules.iter().enumerate().skip(i + 1) {
                if s.page != first.page {
                    break;
                }
                if s.hidden {
                    continue;
                }
                if s.group != first.group {
                    break;
                }
                span = span.max(s.module().min_span);
                end = k + 1;
            }
            for s in self.modules[i..end].iter_mut().filter(|s| !s.hidden) {
                s.group = (end > i + 1).then(|| first.id.clone());
                s.span = span;
                s.frame = first.frame;
            }
            i = end;
        }
        self
    }
}
pub fn resolve_theme(s: &Settings, profile: &Custom, editing: bool) -> Theme {
    let requested = if editing || s.theme == "Custom" {
        &profile.base_theme
    } else {
        &s.theme
    };
    match requested.as_str() {
        "Dark" => Theme::Dark,
        "Light" => Theme::Light,
        "Space" if s.space_unlocked => Theme::Space,
        _ if system_dark() => Theme::Dark,
        _ => Theme::Light,
    }
}

pub const DEFS: &[Module] = &[
    Module {
        id: "clock",
        label: "ClockModule",
        icon: "Clock",
        page: Page::Home,
        span: 3,
        min_span: 1,
        template: "clock",
    },
    Module {
        id: "quick.wake",
        label: "Wake",
        icon: "Wake",
        page: Page::Home,
        span: 1,
        min_span: 1,
        template: "quick.wake",
    },
    Module {
        id: "quick.sleep",
        label: "Sleep",
        icon: "Sleep",
        page: Page::Home,
        span: 1,
        min_span: 1,
        template: "quick.sleep",
    },
    Module {
        id: "quick.restart",
        label: "Restart",
        icon: "Restart",
        page: Page::Home,
        span: 1,
        min_span: 1,
        template: "quick.restart",
    },
    Module {
        id: "quick.shutdown",
        label: "Shutdown",
        icon: "Shutdown",
        page: Page::Home,
        span: 1,
        min_span: 1,
        template: "quick.shutdown",
    },
    Module {
        id: "filter",
        label: "AllActions",
        icon: "Filter",
        page: Page::Home,
        span: 2,
        min_span: 1,
        template: "filter",
    },
    Module {
        id: "schedules",
        label: "Schedules",
        icon: "Calendar",
        page: Page::Home,
        span: 3,
        min_span: 2,
        template: "schedules",
    },
    Module {
        id: "language",
        label: "Language",
        icon: "Globe",
        page: Page::Settings,
        span: 1,
        min_span: 1,
        template: "language",
    },
    Module {
        id: "theme",
        label: "Theme",
        icon: "System",
        page: Page::Settings,
        span: 2,
        min_span: 1,
        template: "theme",
    },
    Module {
        id: "simulation",
        label: "DryMode",
        icon: "Info",
        page: Page::Settings,
        span: 3,
        min_span: 1,
        template: "simulation",
    },
    Module {
        id: "warning",
        label: "WarningSeconds",
        icon: "Clock",
        page: Page::Settings,
        span: 2,
        min_span: 1,
        template: "warning",
    },
    Module {
        id: "active",
        label: "ActiveProtection",
        icon: "Shield",
        page: Page::Settings,
        span: 2,
        min_span: 1,
        template: "active",
    },
    Module {
        id: "idle",
        label: "IdleThreshold",
        icon: "Clock",
        page: Page::Settings,
        span: 1,
        min_span: 1,
        template: "idle",
    },
    Module {
        id: "wakeInfo",
        label: "WakeInfo",
        icon: "Wake",
        page: Page::Settings,
        span: 3,
        min_span: 1,
        template: "wakeInfo",
    },
    Module {
        id: "advanced",
        label: "Advanced",
        icon: "Tune",
        page: Page::Settings,
        span: 3,
        min_span: 1,
        template: "advanced",
    },
    Module {
        id: "startup",
        label: "Startup",
        icon: "Settings",
        page: Page::Settings,
        span: 2,
        min_span: 1,
        template: "startup",
    },
    Module {
        id: "updates",
        label: "Updates",
        icon: "Restart",
        page: Page::Settings,
        span: 1,
        min_span: 1,
        template: "updates",
    },
    Module {
        id: "version",
        label: "About",
        icon: "Info",
        page: Page::About,
        span: 3,
        min_span: 1,
        template: "version",
    },
    Module {
        id: "about.guide",
        label: "Guide",
        icon: "Guide",
        page: Page::About,
        span: 3,
        min_span: 2,
        template: "about.guide",
    },
    Module {
        id: "about.updates",
        label: "Updates",
        icon: "Restart",
        page: Page::About,
        span: 3,
        min_span: 1,
        template: "updates",
    },
    Module {
        id: "about.project",
        label: "ProjectHome",
        icon: "Globe",
        page: Page::About,
        span: 1,
        min_span: 1,
        template: "about.project",
    },
    Module {
        id: "website",
        label: "Attribution",
        icon: "Open",
        page: Page::About,
        span: 1,
        min_span: 1,
        template: "website",
    },
    Module {
        id: "feedback",
        label: "ReportBug",
        icon: "Open",
        page: Page::About,
        span: 1,
        min_span: 1,
        template: "feedback",
    },
    Module {
        id: "data",
        label: "OpenData",
        icon: "Folder",
        page: Page::About,
        span: 1,
        min_span: 1,
        template: "data",
    },
    Module {
        id: "nav.create",
        label: "NewShort",
        icon: "Add",
        page: Page::Navigation,
        span: 3,
        min_span: 3,
        template: "nav.create",
    },
    Module {
        id: "nav.all",
        label: "AllSchedules",
        icon: "Calendar",
        page: Page::Navigation,
        span: 3,
        min_span: 3,
        template: "nav.all",
    },
    Module {
        id: "nav.upcoming",
        label: "UpcomingSchedules",
        icon: "Clock",
        page: Page::Navigation,
        span: 3,
        min_span: 3,
        template: "nav.upcoming",
    },
    Module {
        id: "nav.past",
        label: "History",
        icon: "History",
        page: Page::Navigation,
        span: 3,
        min_span: 3,
        template: "nav.past",
    },
    Module {
        id: "nav.about",
        label: "About",
        icon: "Info",
        page: Page::Navigation,
        span: 3,
        min_span: 3,
        template: "nav.about",
    },
    Module {
        id: "edit.action",
        label: "Action",
        icon: "Edit",
        page: Page::Editor,
        span: 3,
        min_span: 3,
        template: "edit.action",
    },
    Module {
        id: "edit.name",
        label: "Name",
        icon: "Edit",
        page: Page::Editor,
        span: 3,
        min_span: 3,
        template: "edit.name",
    },
    Module {
        id: "edit.time",
        label: "Time",
        icon: "Clock",
        page: Page::Editor,
        span: 3,
        min_span: 3,
        template: "edit.time",
    },
    Module {
        id: "edit.quick",
        label: "QuickTime",
        icon: "Clock",
        page: Page::Editor,
        span: 3,
        min_span: 3,
        template: "edit.quick",
    },
    Module {
        id: "edit.when",
        label: "When",
        icon: "Calendar",
        page: Page::Editor,
        span: 3,
        min_span: 3,
        template: "edit.when",
    },
    Module {
        id: "upcoming.clock",
        label: "ClockModule",
        icon: "Clock",
        page: Page::Upcoming,
        span: 3,
        min_span: 1,
        template: "clock",
    },
    Module {
        id: "upcoming.wake",
        label: "Wake",
        icon: "Wake",
        page: Page::Upcoming,
        span: 1,
        min_span: 1,
        template: "quick.wake",
    },
    Module {
        id: "upcoming.sleep",
        label: "Sleep",
        icon: "Sleep",
        page: Page::Upcoming,
        span: 1,
        min_span: 1,
        template: "quick.sleep",
    },
    Module {
        id: "upcoming.restart",
        label: "Restart",
        icon: "Restart",
        page: Page::Upcoming,
        span: 1,
        min_span: 1,
        template: "quick.restart",
    },
    Module {
        id: "upcoming.shutdown",
        label: "Shutdown",
        icon: "Shutdown",
        page: Page::Upcoming,
        span: 1,
        min_span: 1,
        template: "quick.shutdown",
    },
    Module {
        id: "upcoming.filter",
        label: "AllActions",
        icon: "Filter",
        page: Page::Upcoming,
        span: 2,
        min_span: 1,
        template: "filter",
    },
    Module {
        id: "upcoming.schedules",
        label: "UpcomingSchedules",
        icon: "Clock",
        page: Page::Upcoming,
        span: 3,
        min_span: 2,
        template: "schedules",
    },
    Module {
        id: "history.filter",
        label: "AllActions",
        icon: "Filter",
        page: Page::History,
        span: 2,
        min_span: 1,
        template: "filter",
    },
    Module {
        id: "history.clear",
        label: "ClearPast",
        icon: "Delete",
        page: Page::History,
        span: 1,
        min_span: 1,
        template: "clear",
    },
    Module {
        id: "history.list",
        label: "History",
        icon: "History",
        page: Page::History,
        span: 3,
        min_span: 2,
        template: "schedules",
    },
];
