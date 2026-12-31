use super::*;
use std::fs;

pub(super) fn style() -> Style {
    Style::new(Theme::Light, Locale::new("zh-Hans"))
}
pub(super) fn sample() -> WakePreset {
    let link = |target: &str| AutomationStep {
        kind: StepKind::Website,
        target: target.into(),
        ..Default::default()
    };
    WakePreset {
        name: "早间阅读".into(),
        steps: vec![
            link("https://github.com/FordGantt/TentTimer"),
            AutomationStep {
                kind: StepKind::Delay,
                delay_ms: 5000,
                ..Default::default()
            },
            link("https://github.com/FordGantt/TentTimer/releases"),
        ],
        ..Default::default()
    }
}
pub(super) fn run(preset: &WakePreset) -> AutomationRun {
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-31T08:12:00+08:00").unwrap();
    AutomationRun {
        id: Uuid::new_v4(),
        preset_id: preset.id,
        schedule_id: None,
        due: None,
        mode: RunMode::Preview,
        simulation: true,
        status: RunStatus::Simulated,
        started: now,
        finished: Some(now),
        events: preset
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| StepReport {
                kind: Some(step.kind),
                number: i + 1,
                message: "SimulatedStep".into(),
                at: now,
            })
            .collect(),
    }
}

pub(super) struct Temp(PathBuf);
impl Temp {
    pub fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("TT-automation-ui-{}", Uuid::new_v4().simple()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // Every instance owns exactly the fresh directory allocated above.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Render into a unique, empty temporary file with the production D2D code.
/// During a developer visual review an existing output folder can retain copies.
pub(super) fn preview(name: &str, spec: &WindowSpec, view: &mut impl View, dpi: u32) {
    let tmp = Temp::new();
    let path = tmp.path().join("preview.bmp");
    render_scaled(spec, view, &path, dpi).unwrap();
    let bytes = fs::read(path).unwrap();
    assert!(bytes.starts_with(b"BM"));
    let w = u32::from_le_bytes(bytes[18..22].try_into().unwrap());
    let h = i32::from_le_bytes(bytes[22..26].try_into().unwrap()).unsigned_abs();
    assert_eq!(w, (spec.w * dpi as f32 / 96.).round() as u32);
    assert_eq!(h, (spec.h * dpi as f32 / 96.).round() as u32);
    assert!(bytes.len() > (w * h * 2) as usize);
    if let Some(dir) = std::env::var_os("TT_AUTOMATION_PREVIEW_DIR") {
        use std::io::Write;
        let path = PathBuf::from(dir).join(format!("{name}.bmp"));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        file.write_all(&bytes).unwrap();
    }
}

/// Exercise the actual hit-test rectangles after clipping and RTL mirroring.
pub(super) fn check(spec: &WindowSpec, view: &mut impl View) -> Vec<(String, Rect)> {
    let regions = test_regions(spec, view);
    for (i, (id, rect)) in regions.iter().enumerate() {
        assert!(
            !rect.empty()
                && rect.x >= -0.01
                && rect.y >= -0.01
                && rect.right() <= spec.w + 0.01
                && rect.bottom() <= spec.h + 0.01,
            "{id}: {rect:?}"
        );
        for (other, next) in regions.iter().skip(i + 1) {
            // Access is a tooltip inside the parent metadata tooltip.
            if other.ends_with("Access") && other.strip_suffix("Access") == Some(id.as_str()) {
                continue;
            }
            let shared = rect.intersect(*next);
            assert!(
                shared.w < 0.01 || shared.h < 0.01,
                "{id} {rect:?} intersects {other} {next:?} in {}",
                view.style().lang.code
            );
        }
    }
    regions
}

pub(super) fn has(regions: &[(String, Rect)], id: &str) -> bool {
    regions.iter().any(|(name, _)| name == id)
}
