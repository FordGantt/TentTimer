//! Windows wake preset library, step editor, visible recorder and emergency-stop panel.
//! Editors own their drafts. Only explicit confirmation can create an approval or
//! launch a real run, and redirected profiles always simulate.
use anyhow::Result;
use std::path::{Path, PathBuf};
use tt_automation::*;
use tt_scheduler::{Schedule, Scheduler};
use tt_store::Settings;
use tt_ui::*;
use uuid::Uuid;

mod controls;
mod history;
mod library;
mod recorder;
mod run;
mod step;

use controls::*;
pub use history::open_history;
pub use library::open_presets;
pub use run::run_scheduled;

fn scheduler(dir: &Path) -> Result<Scheduler> {
    let exe = std::env::current_exe()?;
    Ok(if isolated_profile() {
        Scheduler::isolated(dir, exe)
    } else {
        Scheduler::new(dir, exe)
    })
}

fn simulation(dir: &Path) -> Result<bool> {
    Ok(isolated_profile() || Settings::load(dir)?.dry_run)
}

fn step_label(l: &Locale, step: &AutomationStep) -> String {
    match &step.pointer {
        Some(p) => l.t(&format!("Pointer.{}", p.kind.as_str())),
        None => l.t(&format!("Step.{}", step.kind.as_str())),
    }
}

fn describe(l: &Locale, step: &AutomationStep) -> String {
    if step.kind == StepKind::Delay {
        return l.format("Adv.DelayText", &[&step.delay_ms]);
    }
    let extra = if let Some(p) = &step.pointer {
        l.format("Adv.Position", &[&percent(p.x), &percent(p.y)])
    } else {
        step.arguments.clone()
    };
    if extra.is_empty() {
        step.target.clone()
    } else {
        format!("{}  ·  {extra}", step.target)
    }
}

fn percent(value: f64) -> String {
    ((value * 10000.).round_ties_even() / 100.).to_string()
}

fn reason(l: &Locale, error: &anyhow::Error, fallback: &str) -> String {
    if error.chain().any(|e| {
        matches!(
            e.to_string().as_str(),
            "AuthorityUnavailable" | "UnsafeStorage"
        )
    }) {
        return l.t("UnsafeStorage");
    }
    let key = error.to_string();
    l.t(if l.has(&key) { &key } else { fallback })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryMode {
    Manage,
    Record,
    Choose(Option<Uuid>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetChoice(pub Option<Uuid>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryChanged;

#[cfg(test)]
mod fixtures;
