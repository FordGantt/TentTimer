use crate::*;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub struct Fixture(pub PathBuf);

impl Fixture {
    pub fn new() -> Self {
        Self::under(std::env::temp_dir())
    }

    // Application-container temp folders may permit unrelated writers.
    // Only test native identity checks in a fresh, private, user-owned directory.
    pub fn private_temp() -> Self {
        Self::under(PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()))
    }

    fn under(parent: PathBuf) -> Self {
        let path = parent.join(format!("TT-Rust-Automation-{}", Uuid::new_v4().simple()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl AsRef<Path> for Fixture {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        if (self.0.parent() == Some(&std::env::temp_dir()) || self.0.parent() == local.as_deref())
            && self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("TT-Rust-Automation-")
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

pub fn identity() -> LaunchIdentity {
    LaunchIdentity {
        version: 1,
        canonical_path: r"C:\QA\Example.exe".to_owned(),
        volume_serial_number: 7,
        file_id: 8,
        sha256: "A".repeat(64),
        shared_access_hash: None,
    }
}

pub fn launch() -> AutomationStep {
    AutomationStep {
        target: identity().canonical_path,
        arguments: "--private-sample".to_owned(),
        run_in_background: true,
        launch_identity: Some(identity()),
        ..Default::default()
    }
}

pub fn all_options() -> AutomationOptions {
    AutomationOptions {
        wake_enabled: true,
        allow_launch: true,
        record_enabled: true,
        auto_replay: true,
        wake_authentication: true,
        when_already_awake: true,
        unlock_timeout_seconds: 95,
    }
}

pub fn preset() -> WakePreset {
    WakePreset {
        name: "Personal example".to_owned(),
        steps: vec![launch()],
        ..Default::default()
    }
}

pub fn sample() -> AutomationConfig {
    AutomationConfig {
        options: all_options(),
        presets: vec![preset()],
        ..Default::default()
    }
}

pub fn pointer() -> PointerAction {
    PointerAction {
        x: 0.3,
        y: 0.5,
        end_x: 0.3,
        end_y: 0.5,
        control_type: 50000,
        automation_id: "OpenProject".to_owned(),
        window_class: "Sample".to_owned(),
        original_point: Some(RecordedPoint { x: -100, y: 64 }),
        ..Default::default()
    }
}
