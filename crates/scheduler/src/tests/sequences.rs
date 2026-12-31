//! Exhaustive words of length one through four, including repeated actions.
//! The host model determines when a Windows process can run. Everything from
//! the stamped dispatch onwards uses the real scheduler and a temporary store.
use super::*;
use PowerAction::*;
use std::cell::Cell;

const ACTIONS: [PowerAction; 4] = [Wake, Sleep, Restart, Shutdown];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    Available,
    Unattended,
    Approved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    Ready,
    Locked,
    Asleep,
    Off,
    SignedOut,
}

#[derive(Default)]
struct Warnings(Cell<usize>);

impl Effects for Warnings {
    fn ask(&self, _: &Schedule, _: Instant, reminder: PowerReminder) -> Result<PostponeDecision> {
        self.0.set(self.0.get() + 1);
        assert!(!reminder.active_use && !reminder.dry_run);
        Ok(reminder.on_timeout(false))
    }
}

fn call(action: PowerAction) -> &'static str {
    match action {
        Wake => "display",
        Sleep => "sleep",
        Restart => "restart",
        Shutdown => "shutdown",
    }
}

fn first() -> Instant {
    instant("2026-12-22T23:20:00Z")
}

fn joined(values: &[impl std::fmt::Debug]) -> String {
    values
        .iter()
        .map(|v| format!("{v:?}"))
        .collect::<Vec<_>>()
        .join(">")
}

fn exercise(order: &[PowerAction], scenario: Scenario, daily: bool) -> String {
    let case = format!("{order:?}, {scenario:?}, daily={daily}");
    let f = Fixture::new();
    f.settings(|s| s.reminder_seconds = 60);
    f.fake.set_idle(Some(86_400));
    f.clock.set(first() - TimeDelta::minutes(10));
    f.fake
        .set_event(Some(event(Uuid::new_v4(), first() - TimeDelta::hours(1))));
    let warnings = Warnings::default();
    let mut expected_warnings = 0;
    let mut plans = Vec::new();
    for (i, &action) in order.iter().enumerate() {
        let at = first() + TimeDelta::minutes(i as i64 * 40);
        let mut item = plan(action, at, !daily);
        let paired = i > 0 && order[i - 1] == Wake && action.is_shutdown_or_restart();
        assert_eq!(f.app.follows_wake(&item).unwrap(), paired, "{case} at {i}");
        if paired && scenario == Scenario::Approved {
            item.locked_retry_for = Some(action);
        }
        f.app.save(&item).unwrap();
        plans.push((item, at));
    }
    let mut host = if order[0] == Wake {
        Host::Asleep
    } else {
        Host::Ready
    };
    let mut calls = Vec::new();
    let mut outcomes = Vec::new();
    for (i, (item, at)) in plans.iter().enumerate() {
        let action = item.action;
        f.clock.set(*at);
        // Windows advances its own NextRunTime even when the user is away.
        f.fake
            .mutate_task(item, |t| t.next = daily.then(|| *at + TimeDelta::days(1)));
        if scenario == Scenario::Available {
            host = if action == Wake {
                Host::Asleep
            } else {
                Host::Ready
            };
        }
        if matches!(host, Host::Off | Host::SignedOut) || host == Host::Asleep && action != Wake {
            outcomes.push(RunOutcome::SkippedLate);
            continue;
        }

        if action == Wake && host == Host::Asleep {
            f.fake.set_event(Some(event(item.id, *at)));
        }
        let locked = host == Host::Locked;
        f.fake.set_desktop(if locked {
            DesktopState::Locked
        } else {
            DesktopState::Ready
        });
        f.fake
            .power_code
            .store(if locked { 1271 } else { 0 }, Ordering::SeqCst);
        let power = action.is_shutdown_or_restart();
        expected_warnings += usize::from(power);
        let retry =
            locked && power && scenario == Scenario::Approved && i > 0 && order[i - 1] == Wake;
        calls.push(call(action));
        if retry {
            calls.push(if action == Restart {
                "restart-self"
            } else {
                "off-self"
            });
        }
        let rejected = power && locked && !retry;
        if rejected {
            outcomes.push(RunOutcome::Failed);
        } else {
            // Unlike a mock returning "already awake" from device state,
            // the Windows verifier sees no event in the last ten minutes
            // when two wake slots are forty minutes apart. A later 1271
            // check may still trace this row to the one actual resume.
            outcomes.push(if action == Wake && host != Host::Asleep {
                RunOutcome::WakeUnconfirmed
            } else {
                RunOutcome::Done
            });
            host = match action {
                Restart => Host::SignedOut,
                Shutdown => Host::Off,
                Sleep => Host::Asleep,
                Wake if host == Host::Asleep => Host::Locked,
                Wake => host,
            };
        }
        let command = f.trigger(item);
        let result = f.app.run(command.clone(), &warnings);
        assert_eq!(result.is_err(), rejected, "{case} at {i}: {result:?}");
        f.app.run(command, &warnings).unwrap();
        assert_eq!(f.fake.calls(), calls, "{case} at {i}");
        if action == Wake {
            f.clock.add(TimeDelta::seconds(2));
            assert_eq!(f.app.reconcile("resume").unwrap().failed, 0, "{case}");
        }
    }

    let end = plans.last().unwrap().1;
    f.clock.set(end + TimeDelta::minutes(8));
    assert_eq!(f.app.reconcile("login").unwrap().failed, 0, "{case}");
    assert_eq!(f.app.reconcile("second-check").unwrap().missed, 0, "{case}");
    assert_eq!(warnings.0.get(), expected_warnings, "{case}");
    assert_eq!(f.fake.calls(), calls, "{case}");
    let rows = f.app.history().unwrap();
    assert_eq!(rows.len(), order.len(), "{case}");
    let mut observed = Vec::new();
    for ((item, at), &outcome) in plans.iter().zip(&outcomes) {
        let row = rows.iter().find(|r| r.schedule_id == item.id).expect(&case);
        observed.push(row.outcome);
        assert_eq!(
            (row.scheduled_for, row.action, row.outcome),
            (Some(*at), item.action, outcome),
            "{case}"
        );
        assert_eq!(
            f.app.find(item.id).unwrap().unwrap().enabled,
            daily,
            "{case}"
        );
        if daily {
            assert!(
                f.app
                    .inspect(item)
                    .unwrap()
                    .covers(item, *at + TimeDelta::days(1)),
                "{case}"
            );
        }
    }

    let recorded = f.fake.calls();
    let alerts = warnings.0.get();
    if daily {
        // A previous rejection or absence must not poison the next day.
        f.fake.power_code.store(0, Ordering::SeqCst);
        f.fake.set_desktop(DesktopState::Ready);
        for (item, at) in &plans {
            let tomorrow = *at + TimeDelta::days(1);
            f.clock.set(tomorrow);
            f.fake
                .mutate_task(item, |t| t.next = Some(tomorrow + TimeDelta::days(1)));
            if item.action == Wake {
                f.fake.set_event(Some(event(item.id, tomorrow)));
            }
            let command = f.trigger(item);
            f.app.run(command.clone(), &warnings).unwrap();
            f.app.run(command, &warnings).unwrap();
            calls.push(call(item.action));
            let row = f.last();
            assert_eq!(
                (row.schedule_id, row.scheduled_for, row.outcome),
                (item.id, Some(tomorrow), RunOutcome::Done),
                "{case}"
            );
            assert!(
                f.app
                    .inspect(item)
                    .unwrap()
                    .covers(item, tomorrow + TimeDelta::days(1)),
                "{case}"
            );
        }
        assert_eq!(f.fake.calls(), calls, "{case}");
        assert_eq!(f.app.history().unwrap().len(), order.len() * 2, "{case}");
    }
    format!(
        "{},{},{scenario:?},{daily},{},{},{},{alerts},{},{},{},OK\n",
        order.len(),
        joined(order),
        joined(&outcomes),
        joined(&observed),
        recorded.join(">"),
        recorded.iter().filter(|s| s.ends_with("-self")).count(),
        observed
            .iter()
            .filter(|&&s| s == RunOutcome::SkippedLate)
            .count(),
        if daily { order.len() } else { 0 }
    )
}

#[test]
fn representative_sequences_cross_midnight_and_keep_the_following_day() {
    use Scenario::*;
    for (word, scenario) in [
        ([Sleep, Shutdown, Wake, Restart], Approved),
        ([Wake, Wake, Shutdown, Restart], Unattended),
        ([Wake, Wake, Restart, Sleep], Approved),
        ([Shutdown, Restart, Sleep, Wake], Available),
    ] {
        for daily in [false, true] {
            exercise(&word, scenario, daily);
        }
    }
}

#[test]
fn distinct_plans_with_zero_one_or_two_minutes_between_firings() {
    for minutes in 0..=2 {
        for first_action in ACTIONS {
            for second_action in ACTIONS {
                let f = Fixture::new();
                f.settings(|s| s.dry_run = true);
                f.clock.set(first() - TimeDelta::minutes(5));
                let a = f.add(first_action, first(), false);
                let later = first() + TimeDelta::minutes(minutes);
                let b = plan(second_action, later, false);
                let paired =
                    minutes > 0 && first_action == Wake && second_action.is_shutdown_or_restart();
                assert_eq!(f.app.follows_wake(&b).unwrap(), paired);
                f.app.save(&b).unwrap();
                assert_eq!(f.fake.inner.entries.lock().unwrap().len(), 2);
                let x = f.trigger(&a);
                let y = f.trigger(&b);
                f.clock.set(first());
                f.app.run(x.clone(), &()).unwrap();
                f.clock.set(later);
                f.app.run(y.clone(), &()).unwrap();
                f.app.run(x, &()).unwrap();
                f.app.run(y, &()).unwrap();
                let rows = f.app.history().unwrap();
                assert_eq!(rows.len(), 2);
                for (item, at) in [(a, first()), (b, later)] {
                    assert!(rows.iter().any(|r| r.schedule_id == item.id
                        && r.scheduled_for == Some(at)
                        && r.outcome == RunOutcome::DryRun));
                }
                assert!(f.fake.calls().is_empty());
            }
        }
    }
}

#[test]
#[ignore = "2,040 independent temporary profiles. Run separately per docs/operations.md"]
fn sequence_matrix() -> Result<()> {
    use std::{env, fs::OpenOptions, io::Write, path::PathBuf};
    let mut table = String::from(
        "Length,Sequence,Scenario,Daily,Expected,Observed,Requests,Warnings,LockedRetries,Missed,NextDayRuns,Status\n",
    );
    let mut total = 0;
    for len in 1..=4 {
        for mut code in 0..4usize.pow(len) {
            let word: Vec<_> = (0..len)
                .map(|_| {
                    let action = ACTIONS[code % 4];
                    code /= 4;
                    action
                })
                .collect();
            for scenario in [
                Scenario::Available,
                Scenario::Unattended,
                Scenario::Approved,
            ] {
                for daily in [false, true] {
                    table.push_str(&exercise(&word, scenario, daily));
                    total += 1;
                }
            }
        }
    }
    assert_eq!(total, 2040);
    if let Some(name) = env::var_os("TT_SCHEDULER_QA_MATRIX") {
        let path = PathBuf::from(name);
        assert!(path.is_absolute() && path.extension().is_some_and(|s| s == "csv"));
        let mut output = OpenOptions::new().write(true).create_new(true).open(path)?;
        output.write_all(table.as_bytes())?;
    }
    Ok(())
}
