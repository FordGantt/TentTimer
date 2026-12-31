use super::*;
use crate::calendar::{calendar_stamp, next};
use chrono::{NaiveDate, Utc};
use serde_json::{from_value, json, to_value};

#[test]
fn pascal_case_and_dotnet_timeonly_guid_enum_round_trip() {
    let old = json!({
        "Id":"00000000-0000-4000-8000-000000000123", "Name":"夜间", "Action":"Shutdown",
        "Time":"07:40:00.1234567", "Recurrence":{"Date":null,"Days":["Sunday",1,"Tuesday","Saturday"],"IsOnce":false},
        "LockedRetryFor":"Shutdown",
    });
    let item: Schedule = from_value(old).unwrap();
    assert_eq!(item.recurrence.days, vec![0, 1, 2, 6]);
    assert!(item.enabled && item.allows_locked_retry() && !item.use_action_name);
    let data = to_value(&item).unwrap();
    assert_eq!(data["Time"], "07:40:00.1234567");
    assert_eq!(
        data["Recurrence"]["Days"],
        json!(["Sunday", "Monday", "Tuesday", "Saturday"])
    );
    assert_eq!(data["Recurrence"]["IsOnce"], false);
    assert!(data.get("WakePresetId").is_none());
    assert_eq!(item, from_value(data).unwrap());
    let mut once = plan(PowerAction::Wake, due(), true);
    once.wake_preset_id = Some(Uuid::new_v4());
    let data = to_value(&once).unwrap();
    assert_eq!(data["Time"], "07:00:00");
    assert_eq!(data["Recurrence"]["Date"], "2026-12-22");
    assert_eq!(data["Recurrence"]["IsOnce"], true);
    assert_eq!(once, from_value(data).unwrap());
    let mut row = RunRecord::new(&once, due(), instant("2026-12-22T15:00:11.3333333+08:00"));
    row.initial_wake_detail = Some(ALREADY_AWAKE_DETAIL.into());
    row.outcome = RunOutcome::WakeUnconfirmed;
    let encoded = to_value(&row).unwrap();
    assert_eq!(encoded["Outcome"], "WakeUnconfirmed");
    assert_eq!(row, from_value(encoded).unwrap());
}

#[test]
fn weekly_strict_boundaries_and_non_repeating_dates() {
    let mut item = plan(PowerAction::Wake, due(), false);
    let zone = WallClock(Utc);
    assert_eq!(next(&item, start(), &zone), Some(due()));
    assert_eq!(next(&item, due(), &zone), Some(due() + TimeDelta::days(1)));
    item.recurrence = Recurrence::weekdays();
    assert_eq!(
        next(&item, instant("2026-10-30T20:00:00Z"), &zone),
        Some(instant("2026-11-02T07:00:00Z"))
    );
    item.recurrence = Recurrence::weekly([2, 2]);
    assert_eq!(next(&item, due(), &zone), Some(due() + TimeDelta::days(7)));
    item.recurrence = Recurrence::once(due().date_naive());
    assert_eq!(next(&item, start(), &zone), Some(due()));
    assert_eq!(next(&item, due(), &zone), None);
    item.enabled = false;
    assert_eq!(next(&item, start(), &zone), None);
}

#[test]
fn dst_gap_preserves_minutes_and_ambiguous_slot_fires_only_once() {
    let zone = WallClock(chrono_tz::Europe::London);
    let item = plan(PowerAction::Wake, instant("2026-01-01T01:30:00Z"), false);
    let gap = next(&item, instant("2026-03-28T12:00:00Z"), &zone).unwrap();
    assert_eq!(gap, instant("2026-03-29T01:30:00Z"));
    assert_eq!(gap.time(), NaiveTime::from_hms_opt(2, 30, 0).unwrap());
    let first = next(&item, instant("2026-10-24T12:00:00Z"), &zone).unwrap();
    assert_eq!(first, instant("2026-10-25T00:30:00Z"));
    assert_eq!(
        next(&item, first, &zone),
        Some(instant("2026-10-26T01:30:00Z"))
    );
}

#[test]
fn stamp_exact_v1_vector_binds_consent_but_preserves_consumption() {
    let mut item = plan(PowerAction::Shutdown, due() + TimeDelta::minutes(40), false);
    item.id = "00000000-0000-4000-8000-000000000123".parse().unwrap();
    let at = crate::calendar::from_unix(1797896400).unwrap();
    let trigger = ScheduleTrigger::new(&item, at, true);
    assert_eq!(
        trigger.plan,
        "697FCCA25E03398AC85D5540920702CD752C2CBF7C9500B5F175158F5E695B95"
    );
    let calendar = calendar_stamp(&item);
    item.name = "Renamed".into();
    item.recurrence.days.reverse();
    assert!(trigger.matches(&item));
    item.locked_retry_for = Some(PowerAction::Shutdown);
    assert!(!trigger.matches(&item));
    assert_eq!(calendar_stamp(&item), calendar);
    assert!(!ScheduleTrigger::new(&item, at, true).matches(&Schedule {
        action: PowerAction::Restart,
        ..item.clone()
    }));
}

#[test]
fn arguments_are_strict_stamped_and_never_expose_names_or_presets() {
    let mut item = plan(PowerAction::Wake, due(), false);
    let preset = Uuid::new_v4();
    item.wake_preset_id = Some(preset);
    item.name = "My private routine".into();
    let args = ScheduleTrigger::arguments(&item, due(), true);
    assert!(!args.contains(&item.name) && !args.contains(&preset.to_string()));
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let token = ScheduleTrigger::parse(&words(&args)).unwrap();
    assert_eq!(token.schedule_id, item.id);
    assert!(token.weekly && token.matches(&item));
    let base = format!("--run {}", item.id);
    let at = format!("{base} --at {}", due().timestamp());
    for invalid in [
        "--run".to_owned(),
        base.clone(),
        at.clone(),
        format!("{at} --plan"),
        format!("{at} --plan {}", "G".repeat(64)),
        format!("{args} more"),
        format!(
            "{at} --plan {} --authorization {}",
            token.plan,
            "A".repeat(64)
        ),
        format!("{base} --at 9223372036854775807 --plan {}", token.plan),
        format!("{base} --at +3 --plan {}", token.plan),
        format!("{base} --at -5 --plan {}", token.plan),
        args.replace(&item.id.to_string(), &Uuid::nil().to_string()),
    ] {
        assert!(
            ScheduleTrigger::parse(&words(&invalid)).is_none(),
            "{invalid}"
        );
    }
    assert!(crate::calendar::legacy_registration(
        &base.split(' ').collect::<Vec<_>>(),
        item.id
    ));
    assert!(crate::calendar::legacy_registration(
        &at.split(' ').collect::<Vec<_>>(),
        item.id
    ));
    item.wake_preset_id = None;
    assert!(!token.matches(&item));
}

fn registration(item: &Schedule, at: Instant, following: Option<Instant>) -> RegisteredTask {
    let xml = crate::task_xml::build(item, at, EXE, ACCOUNT, following, &WallClock(Utc)).unwrap();
    RegisteredTask {
        xml,
        state: 3,
        enabled: true,
        next: Some(at),
        last_result: Some(0),
    }
}

#[test]
fn weekly_task_escapes_xml_uses_least_privilege_and_stable_local_anchor() {
    let mut item = plan(PowerAction::Restart, due(), false);
    item.recurrence = Recurrence::weekdays();
    item.name = "Run & wait <30>".into();
    let mut task = registration(&item, due(), None);
    assert!(task.xml.contains("Run &amp; wait &lt;30&gt;"));
    for expected in [
        "<Monday/><Tuesday/><Wednesday/><Thursday/><Friday/>",
        "<RunLevel>LeastPrivilege",
        "<StartBoundary>2026-12-22T07:00:00</StartBoundary>",
        "<ExecutionTimeLimit>PT15M",
        "<StartWhenAvailable>false",
        "<WakeToRun>false",
        "<MultipleInstancesPolicy>IgnoreNew",
    ] {
        assert!(task.xml.contains(expected), "{expected}");
    }
    assert!(!task.xml.contains("TimeTrigger") && !task.xml.contains("EndBoundary"));
    assert!(
        task.inspect(&item, EXE, ACCOUNT, Some(SID))
            .unwrap()
            .covers(&item, due())
    );
    task.xml = task.xml.replace("PT15M", "PT10M");
    assert_eq!(
        task.inspect(&item, EXE, ACCOUNT, None).unwrap().state,
        RegistrationState::Incorrect
    );
    task.state = 4;
    assert_eq!(
        task.inspect(&item, EXE, ACCOUNT, None).unwrap().state,
        RegistrationState::Running
    );
}

#[test]
fn one_time_retry_and_dst_gap_leave_calendar_following_the_wall_clock() {
    let mut item = plan(PowerAction::Sleep, due(), false);
    let retry = due() + TimeDelta::minutes(10);
    let task = registration(&item, retry, Some(due() + TimeDelta::days(1)));
    assert!(task.xml.contains("2026-12-22T07:10:00+00:00"));
    assert!(task.xml.contains("2026-12-23T07:00:00</StartBoundary>"));
    assert!(
        task.inspect(&item, EXE, ACCOUNT, None)
            .unwrap()
            .covers(&item, retry)
    );
    item.time = NaiveTime::from_hms_opt(2, 30, 0).unwrap();
    item.recurrence = Recurrence::weekly([0]);
    let zone = WallClock(chrono_tz::America::New_York);
    let wall = NaiveDate::from_ymd_opt(2026, 3, 8)
        .unwrap()
        .and_time(item.time);
    let gap = zone.resolve(wall).unwrap();
    let body = crate::task_xml::build(&item, gap, EXE, ACCOUNT, None, &zone).unwrap();
    assert!(body.contains("2026-03-08T03:30:00-04:00"));
    assert!(body.contains("2026-03-15T02:30:00</StartBoundary>"));
}

#[test]
fn inspection_distinguishes_pauses_other_accounts_and_malformed_task_definitions() {
    let mut item = plan(PowerAction::Wake, due(), true);
    item.wake_preset_id = Some(Uuid::new_v4());
    let mut task = registration(&item, due(), None);
    assert!(task.xml.contains("PT35M"));
    let inspect = |t: &RegisteredTask| t.inspect(&item, EXE, ACCOUNT, Some(SID)).unwrap().state;
    assert_eq!(inspect(&task), RegistrationState::Ready);
    task.xml = task
        .xml
        .replace("<Enabled>true</Enabled>", "")
        .replace("<StartWhenAvailable>false</StartWhenAvailable>", "");
    assert_eq!(inspect(&task), RegistrationState::Ready);
    for (from, to) in [
        ("<WakeToRun>true</WakeToRun>", ""),
        (EXE, r"C:\Other.exe"),
        (
            "<DisallowStartIfOnBatteries>false",
            "<DisallowStartIfOnBatteries>true",
        ),
        (
            "<StopIfGoingOnBatteries>false",
            "<StopIfGoingOnBatteries>true",
        ),
        (
            "<Settings>",
            "<Settings><RunOnlyIfIdle>true</RunOnlyIfIdle>",
        ),
        ("<TimeTrigger>", "<TimeTrigger><Repetition/>"),
        ("<TimeTrigger>", "<TimeTrigger><EndBoundary/>"),
        ("LeastPrivilege", "HighestAvailable"),
        ("--run", "--run invalid"),
        (
            "</Exec>",
            "<WorkingDirectory>C:\\evil</WorkingDirectory></Exec>",
        ),
        ("</Actions>", "<Exec/></Actions>"),
    ] {
        let bad = RegisteredTask {
            xml: task.xml.replace(from, to),
            ..task.clone()
        };
        assert_eq!(inspect(&bad), RegistrationState::Incorrect, "{to}");
    }
    task.xml = task.xml.replace(ACCOUNT, SID);
    assert_eq!(inspect(&task), RegistrationState::Ready);
    task.state = 1;
    assert_eq!(inspect(&task), RegistrationState::Disabled);
    task.xml = task.xml.replace(SID, "Other");
    assert_eq!(inspect(&task), RegistrationState::Unknown);
}
