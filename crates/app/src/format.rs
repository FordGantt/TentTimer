//! Display-only conversion of local dates, schedule names and persisted outcomes.
use super::*;
use chrono::{Datelike, NaiveDate, TimeDelta};
use tt_scheduler::{Recurrence, RunOutcome, RunRecord};
use windows_sys::Win32::{Foundation::SYSTEMTIME, Globalization::GetDateFormatEx};

pub fn action_key(a: PowerAction) -> &'static str {
    match a {
        PowerAction::Wake => "Wake",
        PowerAction::Sleep => "Sleep",
        PowerAction::Shutdown => "Shutdown",
        PowerAction::Restart => "Restart",
    }
}
pub fn action_color(a: PowerAction, p: Palette) -> (Color, Color) {
    match a {
        PowerAction::Wake => (p.wake, p.wake_soft),
        PowerAction::Sleep => (p.sleep, p.sleep_soft),
        PowerAction::Restart => (p.restart, p.restart_soft),
        PowerAction::Shutdown => (p.danger, p.danger_soft),
    }
}
pub fn action_icon(ui: &mut Ui, action: PowerAction, area: Rect, diameter: f32) {
    let (ink, bg) = action_color(action, ui.p);
    ui.dot(area.center(), diameter / 2., bg);
    ui.icon(
        area.mid(diameter * 0.54, diameter * 0.54),
        action_key(action),
        ink,
    );
}

pub fn date(l: &Locale, date: NaiveDate, pattern: &str) -> String {
    let pattern = match (l.code, pattern) {
        ("zh-Hans" | "zh-Hant", "long") => "yyyy年M月d日dddd",
        ("ja", "long") => "yyyy年M月d日 dddd",
        _ => pattern,
    };
    let loc: Vec<_> = l.culture.encode_utf16().chain([0]).collect();
    let fmt: Vec<_> = pattern.encode_utf16().chain([0]).collect();
    let time = SYSTEMTIME {
        wYear: date.year() as u16,
        wMonth: date.month() as u16,
        wDay: date.day() as u16,
        wDayOfWeek: date.weekday().num_days_from_sunday() as u16,
        ..Default::default()
    };
    let mut out = [0u16; 200];
    let (flag, s) = match pattern {
        "short" => (1, std::ptr::null()),
        "long" => (2, std::ptr::null()),
        "month" => (8, std::ptr::null()),
        _ => (0, fmt.as_ptr()),
    };
    let len = unsafe {
        GetDateFormatEx(
            loc.as_ptr(),
            flag,
            &time,
            s,
            out.as_mut_ptr(),
            out.len() as _,
            std::ptr::null(),
        )
    };
    if len > 0 {
        String::from_utf16_lossy(&out[..len as usize - 1])
    } else {
        date.to_string()
    }
}
pub fn day(l: &Locale, n: u8) -> String {
    date(
        l,
        NaiveDate::from_ymd_opt(2023, 1, u32::from(n % 7) + 1).unwrap(),
        "ddd",
    )
}
pub fn day_label(l: &Locale, at: NaiveDate, now: NaiveDate) -> String {
    match (at - now).num_days() {
        n @ (0 | 1) => {
            let p = if ["zh-Hans", "zh-Hant", "ja", "ko"].contains(&l.code) {
                "M月d日"
            } else if l.code == "en" {
                "MMM d"
            } else {
                "d MMM"
            };
            format!(
                "{} {}",
                l.get(if n == 0 { "Today" } else { "Tomorrow" }),
                date(l, at, if l.code == "ko" { "M월 d일" } else { p })
            )
        }
        _ => date(
            l,
            at,
            l.get(if at.year() == now.year() {
                "DatePattern"
            } else {
                "RowDatePattern"
            }),
        ),
    }
}
pub fn relative(l: &Locale, diff: TimeDelta) -> String {
    let n = diff.num_minutes().abs();
    let text = match n {
        0 => l.t("LessMinute"),
        1..=59 => l.format("Minutes", &[&n]),
        60..=1439 if n % 60 == 0 => l.format("Hours", &[&(n / 60)]),
        60..=1439 => l.format("HourMinute", &[&(n / 60), &(n % 60)]),
        1440..=2879 => l.format("DayHour", &[&((n / 60) % 24)]),
        _ => l.format("Days", &[&(n / 1440)]),
    };
    l.format(
        if diff < TimeDelta::zero() {
            "Ago"
        } else {
            "Future"
        },
        &[&text],
    )
}
pub fn repeat(l: &Locale, recurrence: &Recurrence) -> String {
    if let Some(d) = recurrence.date {
        return l.format("OnceDate", &[&date(l, d, "short")]);
    }
    match recurrence.days.as_slice() {
        [1, 2, 3, 4, 5] => l.t("Weekdays"),
        [0, 6] | [6, 0] => l.t("Weekends"),
        d if d.len() == 7 => l.t("EveryDay"),
        days => (1..=7)
            .map(|n| n % 7)
            .filter(|n| days.contains(n))
            .map(|n| day(l, n))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn postponed(l: &Locale, detail: &str) -> String {
    if let Some(text) = detail.strip_prefix("Postponed ") {
        let short = text.strip_suffix(": you were active").unwrap_or(text);
        for (suffix, key) in [('m', "Minutes"), ('h', "Hours")] {
            if let Some(n) = short
                .strip_suffix(suffix)
                .and_then(|n| n.parse::<u32>().ok())
            {
                return l.format("PostponedBy", &[&l.format(key, &[&n])]);
            }
        }
    }
    l.t("Postponed")
}

pub fn outcome(l: &Locale, record: Option<&RunRecord>) -> String {
    let Some(run) = record else {
        return l.t("NotRun");
    };
    let detail = run.detail.as_deref().unwrap_or("");
    use RunOutcome::*;
    l.t(match run.outcome {
        Done => match detail {
            tt_scheduler::ON_TIME_WAKE_DETAIL => "Woke",
            tt_scheduler::ALREADY_AWAKE_DETAIL => "Awake",
            "Something else woke the computer" => "OtherWake",
            "Could not confirm what woke the computer" => "UnknownWake",
            "" => "Done",
            _ => return detail.into(),
        },
        SkippedLate => match detail {
            "ResumedLate" => "WakeResumedLate",
            "MissedTrigger" => "MissedTrigger",
            _ if run.action == PowerAction::Wake => "WakeMissed",
            _ => "Skipped",
        },
        DryRun => "Logged",
        WakeUnconfirmed => "UnknownWake",
        CancelledForToday => match detail {
            tt_scheduler::AUTOMATIC_LIMIT_DETAIL => "SkipAtLimit",
            tt_scheduler::ACTIVITY_CHANGED_DETAIL => "SkipActivityChanged",
            _ => "CancelledActive",
        },
        Failed => {
            let why = if matches!(
                detail,
                tt_scheduler::LOCKED_REQUEST_DETAIL
                    | "LockedShutdownFailed (1271)"
                    | "LockedRestartFailed (1271)"
            ) && run.action.is_shutdown_or_restart()
            {
                l.get(if run.action == PowerAction::Restart {
                    "LockedRestartFailed"
                } else {
                    "LockedShutdownFailed"
                })
            } else {
                // Stable reason keys are localized at display time. Preserve
                // free-form legacy driver diagnostics that have no mapping.
                l.get(detail)
            };
            return l.format("Failed", &[&why]);
        }
        Postponed => return postponed(l, detail),
    })
}

pub fn name(l: &Locale, entry: &ScheduleEntry) -> String {
    if entry.name.trim().is_empty()
        || entry.schedule.as_ref().is_some_and(|p| p.use_action_name)
        || entry.run.as_ref().is_some_and(|r| r.use_action_name)
    {
        l.t(action_key(entry.action))
    } else {
        entry.name.clone()
    }
}

pub fn label(l: &Locale, entry: &ScheduleEntry, now: NaiveDate) -> (String, String, String) {
    let at = entry.when.map_or_else(
        || {
            entry
                .schedule
                .as_ref()
                .map_or_else(|| "—".into(), |p| p.time.format("%H:%M").to_string())
        },
        |v| v.with_timezone(&chrono::Local).format("%H:%M").to_string(),
    );
    let when = entry.when.map_or_else(String::new, |n| {
        day_label(l, n.with_timezone(&chrono::Local).date_naive(), now)
    });
    let subtitle = if entry.kind == EntryKind::Past || entry.is_postponed {
        when.clone()
    } else {
        entry
            .schedule
            .as_ref()
            .map_or_else(String::new, |p| repeat(l, &p.recurrence))
    };
    let status = match entry.kind {
        EntryKind::Past => outcome(l, entry.run.as_ref()),
        EntryKind::Paused => l.t("Paused"),
        EntryKind::Upcoming if entry.is_postponed => l.t("Postponed"),
        _ => when,
    };
    let mut desc = format!("{}  ·  {status}", l.get(action_key(entry.action)));
    if let Some(p) = &entry.schedule
        && entry.kind != EntryKind::Past
    {
        let tag = if p.wake_preset_id.is_some() && p.action == PowerAction::Wake {
            Some("Adv.Presets")
        } else if p.allows_locked_retry() {
            Some(if p.action == PowerAction::Restart {
                "LockedRestartTag"
            } else {
                "LockedShutdownTag"
            })
        } else {
            None
        };
        if let Some(key) = tag {
            desc.push_str("  ·  ");
            desc.push_str(l.get(key));
        }
    }
    (at, subtitle, desc)
}
