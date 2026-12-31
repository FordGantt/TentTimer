use super::{
    locator::ask_focus,
    player,
    security::{OpenedLaunch, drive_type},
    wide,
    window::{foreground, hwnd, identity, pid, visible_main, windows},
};
use crate::{
    AutomationStep, DesktopState, RecorderApplication, StepKind,
    engine::{Desktop, Fault, StepGuard, StepResult},
    model::path_eq,
};
use std::{path::Path, time::Duration};
use tt_scheduler::desktop_state;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::UI::{
    Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
    WindowsAndMessaging::*,
};

pub(crate) struct WindowsDesktop;

fn session_guard(
    step: &AutomationStep,
    guard: &StepGuard,
    dispatch: bool,
    attempted: bool,
) -> StepResult<()> {
    if dispatch {
        guard.verify()?;
    } else {
        guard.check()?;
    }
    if !step.can_execute(desktop_state(), guard.allow_locked) {
        return Err(if attempted {
            Fault::uncertain("SessionStop")
        } else {
            Fault::new("SessionChanged")
        });
    }
    guard.check()
}

impl Desktop for WindowsDesktop {
    fn state(&self) -> DesktopState {
        desktop_state()
    }

    fn execute(&self, step: &AutomationStep, guard: &StepGuard) -> StepResult<()> {
        if step.validate().is_err() {
            return Err(Fault::new("InvalidStep"));
        }
        session_guard(step, guard, false, false)?;
        if !matches!(step.kind, StepKind::Website | StepKind::Launch) {
            if !matches!(drive_type(&step.target), 2 | 3) {
                return Err(Fault::new("BadPath"));
            }
            let path = Path::new(&step.target);
            if !(if step.kind == StepKind::OpenFolder {
                path.is_dir()
            } else {
                path.is_file()
            }) {
                return Err(Fault::new("NotFound"));
            }
        }
        match step.kind {
            StepKind::Launch => {
                let expected = step
                    .launch_identity
                    .as_ref()
                    .ok_or_else(|| Fault::new("LaunchReview"))?;
                let approved = OpenedLaunch::open(&step.target, Some(expected))
                    .map_err(|_| Fault::new("LaunchReview"))?;
                session_guard(step, guard, true, false)?;
                approved
                    .start(&step.arguments, step.run_in_background)
                    .map_err(|_| Fault::new("OpenFailed"))?;
                Ok(())
            }
            StepKind::OpenFile | StepKind::OpenFolder | StepKind::Website => {
                shell_open(step, guard)
            }
            StepKind::Focus | StepKind::WaitForWindow => wait_for_window(step, guard),
            StepKind::Pointer => {
                session_guard(step, guard, true, false)?;
                let action = step
                    .pointer
                    .as_ref()
                    .ok_or_else(|| Fault::new("InvalidGesture"))?;
                player::play(&step.target, action, guard)
            }
            StepKind::Delay => Err(Fault::new("InvalidStep")),
        }
    }
}

fn shell_open(step: &AutomationStep, guard: &StepGuard) -> StepResult<()> {
    let target = wide(&step.target);
    let verb = wide("open");
    let mut params = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: target.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // This worker is dedicated to the step. File associations may require STA.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
        .map_err(|_| Fault::new("OpenFailed"))?;
    let result = session_guard(step, guard, true, false).and_then(|()| {
        // No command-line arguments, shell-selected verbs or elevation flags.
        if unsafe { ShellExecuteExW(&mut params) } == 0 {
            Err(Fault::new("OpenFailed"))
        } else {
            Ok(())
        }
    });
    unsafe {
        CoUninitialize();
    }
    result
}

type Candidate = (isize, RecorderApplication);

fn responsive(id: isize, app: &RecorderApplication) -> bool {
    if pid(id) != app.process_id {
        return false;
    }
    let mut ignored = 0;
    // Check the window's own message loop. Process-wide input-idle status can
    // come from an unrelated thread, including in console-hosted GUIs.
    let responsive = unsafe {
        SendMessageTimeoutW(
            hwnd(id),
            WM_NULL,
            0,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            200,
            &mut ignored,
        ) != 0
    };
    responsive && visible_main(id) && identity(pid(id)).is_some_and(|current| app.same(&current))
}

fn ready(
    candidates: Vec<Candidate>,
    unique: bool,
    front: isize,
    mut probe: impl FnMut(isize, &RecorderApplication) -> bool,
    check: impl Fn() -> StepResult<()>,
) -> StepResult<Option<Candidate>> {
    check()?;
    let need_foreground = unique && candidates.len() > 1;
    if need_foreground && !candidates.iter().any(|(id, _)| *id == front) {
        return Err(Fault::new("Interaction.Ambiguous"));
    }
    for (id, app) in candidates {
        if need_foreground && id != front {
            continue;
        }
        let eligible = probe(id, &app);
        check()?;
        if eligible {
            return Ok(Some((id, app)));
        }
    }
    Ok(None)
}

fn wait_for_window(step: &AutomationStep, guard: &StepGuard) -> StepResult<()> {
    let target = step.target.replace('/', r"\");
    let focus = step.kind == StepKind::Focus;
    loop {
        session_guard(step, guard, false, false)?;
        let mut candidates = Vec::new();
        for id in windows() {
            guard.check()?;
            if visible_main(id)
                && let Some(app) = identity(pid(id))
                && path_eq(&app.path, &target)
            {
                candidates.push((id, app));
            }
        }
        if let Some((id, app)) = ready(candidates, focus, foreground(), responsive, || {
            guard.check()
        })? {
            session_guard(step, guard, false, false)?;
            return if focus {
                focus_window(step, guard, id, app)
            } else {
                Ok(())
            };
        }
        guard.pause(Duration::from_millis(300))?;
    }
}

fn focus_window(
    step: &AutomationStep,
    guard: &StepGuard,
    id: isize,
    app: RecorderApplication,
) -> StepResult<()> {
    let verify = |attempted| {
        session_guard(step, guard, true, attempted)?;
        if !visible_main(id) || !identity(pid(id)).is_some_and(|current| app.same(&current)) {
            return Err(Fault {
                code: "FocusDenied",
                uncertain: attempted,
            });
        }
        guard.check()
    };
    request_focus(
        verify,
        || foreground() == id && unsafe { IsIconic(hwnd(id)) } == 0,
        || {
            let minimized = unsafe { IsIconic(hwnd(id)) } != 0;
            if minimized {
                unsafe {
                    ShowWindowAsync(hwnd(id), SW_RESTORE);
                }
            }
            if foreground() != id {
                verify(minimized)?;
                unsafe {
                    SetForegroundWindow(hwnd(id));
                }
            }
            Ok(())
        },
        || ask_focus(id, app.clone(), guard),
        |duration| guard.pause(duration),
    )
}

fn request_focus(
    verify: impl Fn(bool) -> StepResult<()>,
    foreground: impl Fn() -> bool,
    activate: impl Fn() -> StepResult<()>,
    provider: impl Fn() -> StepResult<()>,
    wait: impl Fn(Duration) -> StepResult<()>,
) -> StepResult<()> {
    let mut attempts = 0;
    loop {
        verify(attempts > 0)?;
        if foreground() {
            return Ok(());
        }
        if attempts == 0 {
            activate()?;
        } else if attempts == 2 {
            provider()?;
        }
        // Provider success is never taken as proof of actual foreground focus.
        attempts += 1;
        wait(Duration::from_millis(150))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn focus_waits_for_the_user_or_windows_and_issues_each_request_at_most_once() {
        for foreground_after in [0, 1, 2, 3, 8] {
            let (checks, native, provider, waits) =
                (Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0));
            request_focus(
                |attempted| {
                    assert_eq!(attempted, waits.get() > 0);
                    checks.set(checks.get() + 1);
                    Ok(())
                },
                || waits.get() >= foreground_after,
                || {
                    native.set(native.get() + 1);
                    Ok(())
                },
                || {
                    provider.set(provider.get() + 1);
                    Ok(())
                },
                |duration| {
                    assert_eq!(duration, Duration::from_millis(150));
                    waits.set(waits.get() + 1);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(checks.get(), foreground_after + 1);
            assert_eq!(native.get(), i32::from(foreground_after > 0));
            assert_eq!(provider.get(), i32::from(foreground_after > 2));
        }
    }

    #[test]
    fn cancellation_and_changed_window_identity_block_further_focus_requests() {
        for cancel in [false, true] {
            let result = request_focus(
                |attempted| {
                    if attempted {
                        Err(Fault::uncertain("FocusDenied"))
                    } else {
                        Ok(())
                    }
                },
                || false,
                || Ok(()),
                || panic!("provider would target a stale window"),
                |_| {
                    if cancel {
                        Err(Fault::new("UserStop"))
                    } else {
                        Ok(())
                    }
                },
            );
            assert_eq!(
                result,
                Err(if cancel {
                    Fault::new("UserStop")
                } else {
                    Fault::uncertain("FocusDenied")
                })
            );
        }
    }

    fn candidates() -> Vec<Candidate> {
        [5, 8]
            .into_iter()
            .map(|id| {
                (
                    id,
                    RecorderApplication {
                        path: r"C:\QA\Example.exe".into(),
                        process_id: 7,
                        creation: 99,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn unresponsive_documents_never_redirect_focus() {
        let probe = |id, _: &RecorderApplication| id == 8;
        assert_eq!(
            ready(candidates(), false, 5, probe, || Ok(()))
                .unwrap()
                .unwrap()
                .0,
            8
        );
        assert!(
            ready(candidates(), true, 5, probe, || Ok(()))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            ready(candidates(), true, 8, probe, || Ok(()))
                .unwrap()
                .unwrap()
                .0,
            8
        );
        assert_eq!(
            ready(candidates(), true, 10, probe, || Ok(()))
                .unwrap_err()
                .code,
            "Interaction.Ambiguous"
        );
    }

    #[test]
    fn cancellation_during_probe_discards_its_result() {
        let probes = Cell::new(0);
        let answer = ready(
            candidates(),
            false,
            0,
            |_, _| {
                probes.set(probes.get() + 1);
                true
            },
            || {
                if probes.get() == 0 {
                    Ok(())
                } else {
                    Err(Fault::new("UserStop"))
                }
            },
        );
        assert_eq!(answer.unwrap_err().code, "UserStop");
        assert_eq!(probes.get(), 1);
    }
}
