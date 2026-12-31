use std::fmt::Write as _;

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, NaiveDateTime, Timelike};
use roxmltree::{Document, Node};
use uuid::Uuid;

use crate::calendar::{Clock, WallClock, legacy_registration, next};
use crate::model::DAYS;
use crate::{
    Instant, PowerAction, PowerReminder, RegistrationState, Schedule, ScheduleRegistration,
    ScheduleTrigger,
};

pub(crate) const PRODUCT: &str = "TentTimer";
pub(crate) const LEGACY: &str = "NapPilot";
pub(crate) const NS: &str = "http://schemas.microsoft.com/windows/2004/02/mit/task";

/// 1.x unregisters the original name by ID, even if a newer binary owns
/// that registration. Keep the current OS key outside the old delete set.
pub fn task_name(id: Uuid) -> String {
    format!("{PRODUCT}-v2-{}", id.simple())
}

/// Decoding a name is only a filter. Ownership still requires validating the
/// account, command, action and parameters before any change.
pub(crate) fn v2_id(name: &str) -> Option<Uuid> {
    let raw = name.strip_prefix(PRODUCT)?.strip_prefix("-v2-")?;
    let id = Uuid::parse_str(raw).ok()?;
    (!id.is_nil() && task_name(id) == name).then_some(id)
}

pub(crate) fn legacy_names(id: Uuid) -> [(&'static str, String); 2] {
    [PRODUCT, LEGACY].map(|product| (product, format!("{product}-{}", id.simple())))
}

pub(crate) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;")
}

/// Derive the entire weekly calendar in one native task. A one-time deferral
/// or a DST gap can add a TimeTrigger without moving the regular wall clock.
pub fn task_xml(
    plan: &Schedule,
    at: Instant,
    exe: &str,
    user: &str,
    following: Option<Instant>,
) -> Result<String> {
    build(plan, at, exe, user, following, &WallClock(Local))
}

pub(crate) fn build(
    plan: &Schedule,
    at: Instant,
    exe: &str,
    user: &str,
    mut following: Option<Instant>,
    clock: &dyn Clock,
) -> Result<String> {
    ensure!(
        !plan.id.is_nil() && !exe.is_empty() && !user.is_empty(),
        "missing task identity"
    );
    let weekly = !plan.recurrence.is_once();
    if weekly && following.is_none() {
        let wall = at.date_naive().and_time(plan.time);
        if clock.resolve(wall).is_some_and(|t| t.naive_local() != wall) {
            following = Some(next(plan, at, clock).context("invalid calendar after clock change")?);
        }
    }
    let mut triggers = String::new();
    if !weekly || following.is_some() {
        write!(
            triggers,
            "<TimeTrigger><StartBoundary>{}</StartBoundary><Enabled>true</Enabled></TimeTrigger>",
            at.format("%Y-%m-%dT%H:%M:%S%:z")
        )?;
    }
    if weekly {
        let first = following.unwrap_or(at).date_naive().and_time(plan.time);
        ensure!(
            !plan.recurrence.days.is_empty() && plan.recurrence.days.iter().all(|&day| day <= 6),
            "invalid weekdays"
        );
        write!(
            triggers,
            "<CalendarTrigger><StartBoundary>{}</StartBoundary><Enabled>true</Enabled>\
            <ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>",
            first.format("%Y-%m-%dT%H:%M:%S")
        )?;
        for (day, name) in DAYS.iter().enumerate() {
            if plan.recurrence.days.contains(&(day as u8)) {
                write!(triggers, "<{name}/>")?;
            }
        }
        triggers.push_str("</DaysOfWeek></ScheduleByWeek></CalendarTrigger>");
    }
    let limit = match plan.action {
        PowerAction::Wake if plan.wake_preset_id.is_some() => "PT35M",
        PowerAction::Shutdown | PowerAction::Restart => "PT15M",
        _ => "PT10M",
    };
    let name = escape(&plan.name);
    let user = escape(user);
    let exe = escape(exe);
    let args = ScheduleTrigger::arguments(plan, at, weekly);
    let wake = plan.action == PowerAction::Wake;
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task xmlns="{NS}" version="1.2">
  <RegistrationInfo>
    <Author>{PRODUCT}</Author>
    <Description>{:?}: {name}</Description>
  </RegistrationInfo>
  <Triggers>{triggers}</Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>false</StartWhenAvailable>
    <WakeToRun>{wake}</WakeToRun>
    <ExecutionTimeLimit>{limit}</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{exe}</Command><Arguments>{args}</Arguments></Exec>
  </Actions>
</Task>"#,
        plan.action
    );
    Document::parse(&xml).context("invalid task XML")?;
    Ok(xml)
}

pub(crate) fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    let mut matches = node.children().filter(|n| n.has_tag_name((NS, name)));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let n = child(node, name)?;
    if n.children().count() != 1 {
        return None;
    }
    n.text()
}

pub(crate) fn owned(root: Node<'_, '_>, product: &str, account: &str, sid: Option<&str>) -> bool {
    let Some(info) = child(root, "RegistrationInfo") else {
        return false;
    };
    let Some(users) = child(root, "Principals") else {
        return false;
    };
    let Some(user) = child(users, "Principal") else {
        return false;
    };
    root.has_tag_name((NS, "Task"))
        && value(info, "Author") == Some(product)
        && users.children().filter(Node::is_element).count() == 1
        && value(user, "UserId").is_some_and(|id| {
            !id.is_empty() && (crate::migration::same(id, account) || Some(id) == sid)
        })
}

/// Check the principal, all actions and the exact task ID. A syntactically
/// legacy command is only recognized here for safe removal or upgrade.
pub(crate) fn verified_command<'a>(
    root: Node<'a, '_>,
    product: &str,
    id: Uuid,
    account: &str,
    sid: Option<&str>,
) -> Result<(&'a str, Option<ScheduleTrigger>)> {
    ensure!(owned(root, product, account, sid), "unverified task owner");
    let user = child(root, "Principals")
        .and_then(|p| child(p, "Principal"))
        .context("no principal")?;
    ensure!(
        value(user, "LogonType") == Some("InteractiveToken")
            && user
                .children()
                .filter(|n| n.has_tag_name((NS, "RunLevel")))
                .all(|n| n.text() == Some("LeastPrivilege"))
            && child(user, "GroupId").is_none(),
        "unverified task principal"
    );
    let actions = child(root, "Actions").context("no actions")?;
    ensure!(
        actions.children().filter(Node::is_element).count() == 1,
        "unexpected task actions"
    );
    let exec = child(actions, "Exec").context("not an exec action")?;
    ensure!(
        exec.children().filter(Node::is_element).count() == 2,
        "unexpected exec fields"
    );
    let command = value(exec, "Command").context("missing task command")?;
    let words = value(exec, "Arguments")
        .unwrap_or_default()
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let parsed = ScheduleTrigger::parse_words(&words);
    ensure!(
        parsed.as_ref().is_some_and(|t| t.schedule_id == id) || legacy_registration(&words, id),
        "unrecognized task arguments"
    );
    Ok((command, parsed))
}

pub(crate) fn flag(parent: Node<'_, '_>, name: &str, default: bool) -> Result<bool> {
    let mut matches = parent.children().filter(|n| n.has_tag_name((NS, name)));
    let Some(element) = matches.next() else {
        return Ok(default);
    };
    ensure!(matches.next().is_none(), "duplicate task flag");
    match element.text() {
        Some("true" | "1") => Ok(true),
        Some("false" | "0") => Ok(false),
        _ => bail!("invalid task flag"),
    }
}

fn sufficient_budget(text: &str) -> bool {
    // Windows may serialize an integral duration as hours/minutes/seconds,
    // including PT0S for unlimited. Reject malformed or short timeouts.
    let Some(duration) = text.strip_prefix('P') else {
        return false;
    };
    let mut digits = String::new();
    let mut time = false;
    let mut count = 0;
    let mut seconds = 0.0;
    for c in duration.chars() {
        if c == 'T' && !time && digits.is_empty() {
            time = true;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            digits.push(c);
            continue;
        }
        let multiplier = match (c, time) {
            ('D', false) => 86400.0,
            ('H', true) => 3600.0,
            ('M', true) => 60.0,
            ('S', true) => 1.0,
            _ => return false,
        };
        let Ok(value) = digits.parse::<f64>() else {
            return false;
        };
        seconds += value * multiplier;
        count += 1;
        digits.clear();
    }
    count > 0
        && digits.is_empty()
        && seconds.is_finite()
        && (seconds == 0.0 || seconds > f64::from(PowerReminder::MAX_SECONDS))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RegisteredTask {
    pub xml: String,
    pub state: i32,
    pub enabled: bool,
    pub next: Option<Instant>,
    pub last_result: Option<i32>,
}

impl RegisteredTask {
    pub(crate) fn inspect(
        &self,
        plan: &Schedule,
        exe: &str,
        account: &str,
        sid: Option<&str>,
    ) -> Result<ScheduleRegistration> {
        use RegistrationState::*;
        let doc = Document::parse(&self.xml)?;
        let root = doc.root_element();
        let command = verified_command(root, PRODUCT, plan.id, account, sid).ok();
        let busy = matches!(self.state, 2 | 4);
        let report = |state, problem: Option<&str>| ScheduleRegistration {
            // A queued/running callback can race a definition change. Busy
            // tasks must not be repaired, but a callback still needs a fully
            // validated trigger. Running alone confers no such authority.
            state: if busy && matches!(state, Ready | Incorrect) {
                Running
            } else {
                state
            },
            trigger: if busy && state == Incorrect {
                None
            } else {
                command.as_ref().and_then(|(_, trigger)| trigger.clone())
            },
            next: self.next,
            last_result: self.last_result,
            problem: problem.map(str::to_owned),
        };
        if !owned(root, PRODUCT, account, sid) {
            return Ok(report(Unknown, Some("ownership")));
        }
        if !self.enabled || self.state == 1 {
            return Ok(report(Disabled, Some("paused")));
        }
        let settings = child(root, "Settings").context("missing task settings")?;
        let triggers = child(root, "Triggers").context("missing task triggers")?;
        if !flag(settings, "Enabled", true)? {
            return Ok(report(Disabled, Some("paused")));
        }
        for trigger in triggers.children().filter(Node::is_element) {
            if !flag(trigger, "Enabled", true)? {
                return Ok(report(Disabled, Some("paused")));
            }
        }
        if !busy && self.state != 3 {
            return Ok(report(Unknown, Some("state")));
        }
        let Some((path, Some(ref parsed))) = command else {
            return Ok(report(Incorrect, Some("action")));
        };
        if !crate::migration::same(path, exe) || !parsed.matches(plan) {
            return Ok(report(Incorrect, Some("action")));
        }
        if flag(settings, "WakeToRun", false)? != (plan.action == PowerAction::Wake)
            || flag(settings, "StartWhenAvailable", false)?
            || flag(settings, "DisallowStartIfOnBatteries", true)?
            || flag(settings, "StopIfGoingOnBatteries", true)?
            || flag(settings, "RunOnlyIfIdle", false)?
            || flag(settings, "RunOnlyIfNetworkAvailable", false)?
            || value(settings, "MultipleInstancesPolicy").is_some_and(|v| v != "IgnoreNew")
        {
            return Ok(report(Incorrect, Some("conditions")));
        }
        if plan.action.is_shutdown_or_restart()
            && value(settings, "ExecutionTimeLimit").is_some_and(|v| !sufficient_budget(v))
        {
            return Ok(report(Incorrect, Some("reminder-timeout")));
        }
        let mut single = false;
        let mut calendar = false;
        for trigger in triggers.children().filter(Node::is_element) {
            if child(trigger, "Repetition").is_some() || child(trigger, "EndBoundary").is_some() {
                return Ok(report(Incorrect, Some("trigger")));
            }
            let boundary = value(trigger, "StartBoundary").unwrap_or_default();
            if !single && trigger.has_tag_name((NS, "TimeTrigger")) {
                single = true;
                if DateTime::parse_from_rfc3339(boundary).ok() != Some(parsed.due) {
                    return Ok(report(Incorrect, Some("one-shot")));
                }
            } else if !calendar && parsed.weekly && trigger.has_tag_name((NS, "CalendarTrigger")) {
                calendar = true;
                let Some(rule) = child(trigger, "ScheduleByWeek") else {
                    return Ok(report(Incorrect, Some("calendar")));
                };
                let mut days: Vec<_> = child(rule, "DaysOfWeek")
                    .into_iter()
                    .flat_map(|n| n.children())
                    .filter(Node::is_element)
                    .map(|n| n.tag_name().name())
                    .collect();
                let mut expected: Vec<_> = DAYS
                    .iter()
                    .copied()
                    .enumerate()
                    .filter_map(|(i, name)| {
                        plan.recurrence.days.contains(&(i as u8)).then_some(name)
                    })
                    .collect();
                expected.sort_unstable();
                days.sort_unstable();
                let start = NaiveDateTime::parse_from_str(boundary, "%Y-%m-%dT%H:%M:%S").ok();
                if value(rule, "WeeksInterval").is_some_and(|v| v != "1")
                    || days != expected
                    || days.is_empty()
                    || start.is_none_or(|d| {
                        d.time().num_seconds_from_midnight()
                            != plan.time.num_seconds_from_midnight()
                    })
                {
                    return Ok(report(Incorrect, Some("weekdays")));
                }
            } else {
                return Ok(report(Incorrect, Some("trigger")));
            }
        }
        if calendar != parsed.weekly || (!calendar && !single) {
            return Ok(report(Incorrect, Some("calendar")));
        }
        Ok(report(Ready, None))
    }
}
