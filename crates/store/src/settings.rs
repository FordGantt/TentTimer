use crate::{lock, read_json, write_json};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

/// Visual metadata is optional, power decisions are not. Malformed switches must
/// never downgrade simulation or bypass the activity prompt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    #[serde(deserialize_with = "theme")]
    pub theme: String,
    #[serde(deserialize_with = "unlocked")]
    pub space_unlocked: bool,
    #[serde(deserialize_with = "theme_id", skip_serializing_if = "Option::is_none")]
    pub custom_theme_id: Option<String>,
    pub language: String,
    pub dry_run: bool,
    pub use_modern_standby: bool,
    #[serde(alias = "ShutdownGraceSeconds")]
    pub reminder_seconds: u32,
    pub check_for_updates: bool,
    pub start_at_sign_in_default_applied: bool,
    pub pause_for_active_use: bool,
    pub idle_threshold_seconds: u32,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "System".into(),
            space_unlocked: false,
            custom_theme_id: None,
            language: String::new(),
            dry_run: cfg!(debug_assertions),
            use_modern_standby: false,
            reminder_seconds: 60,
            check_for_updates: true,
            start_at_sign_in_default_applied: false,
            pause_for_active_use: true,
            idle_threshold_seconds: 120,
            additional: Default::default(),
        }
    }
}

fn unlocked<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(d)? == Value::Bool(true))
}
fn theme_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Value::deserialize(d)?.as_str().map(str::to_owned))
}
fn theme<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(theme_id(d)?.unwrap_or_else(|| "System".into()))
}

impl Settings {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("settings.json");
        let raw: Value = read_json(&path)?.context("Missing settings.json")?;
        ensure!(
            raw.get("DryRun").is_some_and(Value::is_boolean),
            "Missing DryRun setting"
        );
        let mut settings: Self = serde_json::from_value(raw)?;
        if settings.theme == "Space" && !settings.space_unlocked {
            settings.theme = "System".into();
        }
        settings.reminder_seconds = settings.reminder_seconds.min(600);
        Ok(settings)
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        write_json(&dir.join("settings.json"), self)
    }
    pub fn edit(dir: &Path, f: impl FnOnce(&mut Self)) -> Result<Self> {
        let path = dir.join("settings.json");
        let _txn = lock(&path)?;
        let mut settings = Self::load(dir)?;
        let old = settings.clone();
        f(&mut settings);
        if settings != old {
            settings.save(dir)?;
        }
        Ok(settings)
    }
}
