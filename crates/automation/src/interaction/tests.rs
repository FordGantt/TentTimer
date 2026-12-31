//! All windows, applications and deliveries here are inert values.
use super::*;
use crate::{StepKind, WakePreset, fixtures::*};
use control::{sensitive, stable_id, supported, unique_index, window_restricted};
use dispatch::{Message, Recipient, dispatch, pack};
use sequence::{Gesture, MAX_ACTIONS, Sequence};
use std::time::Duration;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn app() -> RecorderApplication {
    RecorderApplication {
        path: identity().canonical_path,
        process_id: 45,
        creation: 9200,
    }
}
fn canvas() -> TargetWindow {
    TargetWindow {
        app: app(),
        foreground: 77,
        root: 77,
        class: "Studio".into(),
        bounds: Bounds {
            left: -1600,
            top: 40,
            right: -299,
            bottom: 841,
        },
    }
}
fn button() -> ControlKey {
    ControlKey {
        kind: 50000,
        id: "OpenProject".into(),
    }
}
const A: Point = Point { x: -950, y: 440 };
const B: Point = Point { x: -690, y: 600 };

fn gesture(kind: PointerKind, down: i32, up: i32) -> Gesture {
    Gesture {
        control: button(),
        destination: None,
        start: A,
        end: A,
        down,
        up,
        kind,
        wheel: 0,
    }
}

#[test]
fn physical_fallback_is_last_and_only_for_a_named_verified_control() {
    let mut probes = vec![];
    let mut probe = |point, relocate| {
        probes.push((point, relocate));
        if point != A {
            return Err(Fault::new("Interaction.Control"));
        }
        Ok(Located {
            key: button(),
            point,
            child: 1,
            can_invoke: false,
        })
    };
    let result =
        locate_before_dispatch(canvas().bounds, B, Some(A), &button(), &mut probe).unwrap();
    assert_eq!(result.point, A);
    assert_eq!(probes, [(B, true), (B, false), (A, false)]);
    for (key, total) in [
        (button(), 2),
        (
            ControlKey {
                kind: 50000,
                id: String::new(),
            },
            1,
        ),
    ] {
        let mut n = 0;
        let result = locate_before_dispatch(
            canvas().bounds,
            B,
            Some(Point { x: 300, y: 400 }),
            &key,
            |_, _| {
                n += 1;
                Err(Fault::new("Interaction.Control"))
            },
        );
        assert!(result.is_err());
        assert_eq!(n, total);
    }
}

#[test]
fn no_coordinate_fallback_after_denial_occlusion_ambiguity_or_timeout() {
    for code in [
        "Interaction.Restricted",
        "Interaction.Ambiguous",
        "Interaction.Target",
        "Interaction.Busy",
    ] {
        let mut probes = 0;
        let err = locate_before_dispatch(canvas().bounds, B, Some(A), &button(), |_, _| {
            probes += 1;
            Err(Fault::new(code))
        })
        .unwrap_err();
        assert_eq!(err.code, code);
        assert_eq!(probes, 1);
    }
}

#[test]
fn launch_wait_focus_and_recorded_delays_keep_order_and_identity() {
    let mut seq = Sequence::new(500, 4, 4);
    let other = RecorderApplication {
        path: r"C:\Apps\Reader.exe".into(),
        process_id: 51,
        creation: 9500,
    };
    seq.launch(&app(), identity());
    seq.focus(&app(), 77, 1200);
    seq.focus(&app(), 77, 1300);
    assert!(seq.record(&canvas(), gesture(PointerKind::LeftClick, 2000, 2030)));
    seq.focus(&other, 78, 2032);
    assert!(!seq.record(&canvas(), gesture(PointerKind::LeftClick, 2050, 2080)));
    seq.focus(&app(), 77, 2232);
    let kinds: Vec<_> = seq.steps.iter().map(|s| s.kind).collect();
    use StepKind::*;
    assert_eq!(
        kinds,
        [
            Launch,
            Delay,
            WaitForWindow,
            Focus,
            Delay,
            Pointer,
            Delay,
            WaitForWindow,
            Focus,
            Delay,
            Focus
        ]
    );
    assert_eq!(
        seq.steps
            .iter()
            .filter(|s| s.kind == Delay)
            .map(|s| s.delay_ms)
            .collect::<Vec<_>>(),
        [1200, 800, 2, 200]
    );
    assert_eq!(seq.steps[0].launch_identity, Some(identity()));
    let p = seq.steps[5].pointer.as_ref().unwrap();
    assert_eq!(p.automation_id, "OpenProject");
    assert_eq!(p.original_point, Some(A));
    assert!(seq.steps.iter().all(|s| s.validate().is_ok()));
}

#[test]
fn editable_double_click_wheel_drag_and_right_click() {
    use PointerKind::*;
    let mut seq = Sequence::new(500, 4, 4);
    seq.focus(&app(), 77, 0);
    for action in [
        gesture(LeftClick, 100, 148),
        gesture(LeftClick, 170, 180),
        gesture(RightClick, 380, 385),
        Gesture {
            end: B,
            destination: Some(ControlKey {
                kind: 50007,
                id: "Destination".into(),
            }),
            ..gesture(LeftClick, 500, 619)
        },
        Gesture {
            wheel: -120,
            ..gesture(Wheel, 990, 990)
        },
        Gesture {
            wheel: -120,
            ..gesture(Wheel, 1020, 1020)
        },
        Gesture {
            wheel: 120,
            ..gesture(Wheel, 1030, 1030)
        },
    ] {
        assert!(seq.record(&canvas(), action));
    }
    let gestures: Vec<_> = seq.steps.iter().filter_map(|s| s.pointer.clone()).collect();
    assert_eq!(
        gestures.iter().map(|g| g.kind).collect::<Vec<_>>(),
        [DoubleClick, RightClick, Drag, Wheel, Wheel]
    );
    assert_eq!(gestures[2].duration_ms, 119);
    assert_eq!(gestures[2].original_end, Some(B));
    assert_eq!(gestures[3].wheel_delta, -240);
    assert_eq!(gestures[4].wheel_delta, 120);
    assert!(gestures.iter().all(PointerAction::can_play));
    assert_eq!(
        serde_json::from_slice::<Vec<PointerAction>>(&serde_json::to_vec(&gestures).unwrap())
            .unwrap(),
        gestures
    );
}

#[test]
fn negative_monitor_coordinates_and_scaled_client_bounds() {
    let origin = canvas().bounds;
    for dpi in [1., 1.25, 1.5, 1.75, 2.] {
        let bounds = Bounds {
            left: -135,
            top: -180,
            right: -134 + (1300. * dpi) as i32,
            bottom: -179 + (800. * dpi) as i32,
        };
        assert_eq!(origin.point(origin.x(A), origin.y(A)), A);
        assert_eq!(
            bounds.point(origin.x(A), origin.y(A)),
            Point {
                x: -135 + (650_f64 * dpi).round_ties_even() as i32,
                y: -180 + (400. * dpi) as i32
            }
        );
        let start = bounds.point(0., 0.);
        assert_eq!(start, Point { x: -135, y: -180 });
        assert_eq!(
            bounds.point(1., 1.),
            Point {
                x: bounds.right - 1,
                y: bounds.bottom - 1
            }
        );
        let packed = pack(start).unwrap();
        assert_eq!(packed as i16, -135);
        assert_eq!((packed >> 16) as i16, -180);
        assert!(pack(Point { x: 50000, y: 50 }).is_err());
    }
}

#[test]
fn foreign_unsafe_unknown_and_out_of_bounds_controls_never_enter_draft() {
    let mut seq = Sequence::new(500, 4, 4);
    assert!(!seq.record(&canvas(), gesture(PointerKind::LeftClick, 5, 7)));
    seq.focus(&app(), 77, 0);
    for action in [
        Gesture {
            end: Point { x: -20, y: 110 },
            ..gesture(PointerKind::LeftClick, 8, 10)
        },
        Gesture {
            end: B,
            destination: Some(button()),
            ..gesture(PointerKind::RightClick, 8, 10)
        },
        Gesture {
            control: ControlKey {
                kind: 50004,
                id: "Account".into(),
            },
            ..gesture(PointerKind::LeftClick, 8, 10)
        },
        Gesture {
            control: ControlKey {
                kind: 50030,
                id: "Web".into(),
            },
            wheel: 120,
            ..gesture(PointerKind::Wheel, 8, 10)
        },
        gesture(PointerKind::LeftClick, 0, 33000),
        gesture(PointerKind::Wheel, 20, 20),
    ] {
        assert!(!seq.record(&canvas(), action));
    }
    assert!(!seq.steps.iter().any(|s| s.pointer.is_some()));
}

#[test]
fn reused_pid_elevated_tools_and_untrusted_paths_are_ineligible() {
    assert!(app().same(&RecorderApplication {
        path: app().path.to_lowercase(),
        ..app()
    }));
    assert!(!app().same(&RecorderApplication {
        creation: 9300,
        ..app()
    }));
    assert!(!app().same(&RecorderApplication {
        path: r"C:\Apps\Other.exe".into(),
        ..app()
    }));
    assert!(allowed_path(&app().path));
    for name in [
        r"\\server\share\app.exe",
        r"C:\Windows\explorer.exe",
        r"C:\Windows\System32\LogonUI.exe",
        r"C:\Apps\Powershell.EXE",
        r"C:\Apps\Bitwarden.exe",
        r"C:\Apps\TentTimer.exe",
        r"..\temp\app.exe",
        r"C:\Apps\App.exe:data.exe",
        r"C:\Apps\app.lnk",
        r"C:\Apps\CredentialUIBroker.exe",
    ] {
        assert!(!allowed_path(name), "{name}");
    }
}

#[test]
fn sensitive_window_siblings_numeric_pads_and_unsafe_ids_are_rejected() {
    assert!(!window_restricted(false, "RootPanel", "Spinner"));
    assert!(window_restricted(true, "", ""));
    for id in [
        "PIN",
        "Pin_Entry",
        "otp.input",
        "card-number",
        "Sign_In",
        "Two-Factor",
        "PaymentDialog",
        "creditCard",
        "SecurityKey",
        "验证",
        "認証",
        "ÜberweisungZahlung",
        "결제",
        "password",
        "Checkout",
        "Login",
    ] {
        assert!(window_restricted(false, id, ""), "{id}");
        assert!(window_restricted(false, "", id), "{id}");
    }
    for id in [
        "1",
        "0064",
        "btn_3",
        "Key4",
        "Digit5",
        "NumberButton8",
        "7Button",
        "NumPad2",
        "१२३",
    ] {
        assert!(sensitive(50000, false, id, "Button"));
        assert!(
            !ControlKey {
                kind: 50000,
                id: id.to_owned()
            }
            .valid(false)
        );
    }
    for id in [
        "123456",
        "a@domain",
        r"C:\path",
        "https://local",
        "1234",
        "Tab888888",
    ] {
        assert!(stable_id(id).is_empty());
    }
    for kind in [50003, 50004, 50029, 50030] {
        assert!(sensitive(kind, false, "", ""));
    }
    assert!(supported(50011, false));
    assert!(supported(50008, true));
    assert!(!supported(50008, false));
    assert!(!supported(50025, false));
    assert!(!supported(50033, false));
    assert!(button().valid(false));
}

#[test]
fn anonymous_controls_must_be_unique_even_when_metadata_was_redacted() {
    let anonymous = ControlKey {
        kind: button().kind,
        id: String::new(),
    };
    let named = ControlKey {
        kind: button().kind,
        id: "Cancel".into(),
    };
    let track = ControlKey {
        kind: 50015,
        id: String::new(),
    };
    assert_eq!(unique_index(&[track, anonymous.clone()], &anonymous), Ok(1));
    assert_eq!(unique_index(&[button(), named], &button()), Ok(0));
    assert_eq!(
        unique_index(&[button()], &anonymous).unwrap_err().code,
        "Interaction.Control"
    );
    assert_eq!(
        unique_index(&[button(), button()], &button())
            .unwrap_err()
            .code,
        "Interaction.Ambiguous"
    );
    assert_eq!(
        unique_index(&[button(), anonymous.clone()], &anonymous)
            .unwrap_err()
            .code,
        "Interaction.Ambiguous"
    );
}

#[test]
fn pauses_never_merge_clicks_and_90_actions_fit_a_preset() {
    let mut seq = Sequence::new(500, 4, 4);
    seq.focus(&app(), 77, 0);
    assert!(seq.record(&canvas(), gesture(PointerKind::LeftClick, 100, 130)));
    seq.end_focus();
    assert!(!seq.record(&canvas(), gesture(PointerKind::LeftClick, 135, 160)));
    seq.focus(&app(), 77, 140);
    assert!(seq.record(&canvas(), gesture(PointerKind::LeftClick, 150, 180)));
    assert_eq!(seq.steps.iter().filter(|s| s.pointer.is_some()).count(), 2);
    for i in 1..130 {
        seq.record(
            &canvas(),
            gesture(PointerKind::LeftClick, i * 1000, i * 1000 + 5),
        );
    }
    assert!(seq.full());
    assert_eq!(seq.count(), MAX_ACTIONS);
    assert!(
        WakePreset {
            steps: seq.steps,
            ..preset()
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn recorder_limit_keeps_gestures_intact_in_an_existing_draft() {
    for room in 2..=12 {
        let mut seq = Sequence::new(500, 4, 4).with_step_limit(room);
        seq.focus(&app(), 77, 0);
        for i in 1..=12 {
            seq.record(
                &canvas(),
                gesture(PointerKind::LeftClick, 1000 * i, 1000 * i + 60),
            );
        }
        assert!(seq.full());
        assert!(seq.steps.len() <= room);
        assert_eq!(seq.steps.len(), room - room % 2);
        for pair in seq.steps[2..].as_chunks::<2>().0 {
            assert_eq!(pair[0].kind, StepKind::Delay);
            assert_eq!(pair[1].kind, StepKind::Pointer);
        }
        let mut draft = preset();
        draft.steps = vec![seq.steps[0].clone(); crate::STEP_LIMIT - room];
        draft.append_steps(seq.steps).unwrap();
        draft.validate().unwrap();
    }
    // No dangling delay or initial wait if the next application won't fit.
    let mut seq = Sequence::new(500, 4, 4).with_step_limit(4);
    seq.focus(&app(), 77, 0);
    let other = RecorderApplication {
        path: r"C:\Apps\Second.exe".into(),
        process_id: 78,
        creation: 99,
    };
    seq.focus(&other, 78, 1200);
    assert!(seq.full());
    assert_eq!(seq.steps.len(), 2);
}

#[test]
fn legacy_drag_readable_but_only_verified_endpoints_play() {
    let mut seq = Sequence::new(500, 4, 4);
    seq.focus(&app(), 77, 0);
    let track = ControlKey {
        kind: 50015,
        id: "Volume".into(),
    };
    let drag = || Gesture {
        control: track.clone(),
        end: B,
        ..gesture(PointerKind::LeftClick, 20, 100)
    };
    assert!(!seq.record(&canvas(), drag()));
    assert!(!seq.record(
        &canvas(),
        Gesture {
            destination: Some(ControlKey {
                kind: 50004,
                id: String::new()
            }),
            ..drag()
        }
    ));
    assert!(seq.record(
        &canvas(),
        Gesture {
            destination: Some(track.clone()),
            ..drag()
        }
    ));
    let action = seq.steps.last().unwrap().pointer.clone().unwrap();
    assert!(action.can_play());
    let legacy = PointerAction {
        end_automation_id: String::new(),
        end_control_type: 0,
        original_point: None,
        original_end: None,
        ..action.clone()
    };
    assert!(legacy.is_valid());
    assert!(!legacy.can_play());
    assert!(
        !PointerAction {
            end_automation_id: "CardNumber".into(),
            ..action.clone()
        }
        .can_play()
    );
    assert!(
        !PointerAction {
            end_control_type: 50004,
            ..action.clone()
        }
        .can_play()
    );
    assert!(
        PointerAction {
            end_automation_id: String::new(),
            original_end: None,
            ..action
        }
        .can_play()
    );
}

#[test]
fn invalid_pointer_fields_block_initial_playback() {
    for action in [
        PointerAction {
            x: f64::NAN,
            ..pointer()
        },
        PointerAction {
            y: -1.,
            ..pointer()
        },
        PointerAction {
            end_y: f64::INFINITY,
            ..pointer()
        },
        PointerAction {
            duration_ms: 31000,
            ..pointer()
        },
        PointerAction {
            wheel_delta: 1,
            ..pointer()
        },
        PointerAction {
            window_class: String::new(),
            ..pointer()
        },
        PointerAction {
            control_type: 70002,
            ..pointer()
        },
        PointerAction {
            automation_id: "x\nx".into(),
            ..pointer()
        },
    ] {
        assert!(!action.can_play());
    }
}

#[derive(Default)]
struct FakeRecipient {
    sent: Vec<Message>,
    aborted: usize,
    recheck: Option<Point>,
    fail_recheck: bool,
    fail_press: bool,
    cancel: bool,
    delay: Duration,
}

impl Recipient for FakeRecipient {
    fn pause(&mut self, duration: Duration) -> StepResult<()> {
        self.delay += duration;
        if self.cancel {
            Err(Fault::new("UserStop"))
        } else {
            Ok(())
        }
    }
    fn send(&mut self, message: Message) -> StepResult<()> {
        self.sent.push(message);
        if self.fail_press {
            Err(Fault::uncertain("Interaction.Busy"))
        } else {
            Ok(())
        }
    }
    fn recheck(&mut self, point: Point) -> StepResult<()> {
        self.recheck = Some(point);
        if self.fail_recheck {
            Err(Fault::new("Interaction.Control"))
        } else {
            Ok(())
        }
    }
    fn abort(&mut self) {
        self.aborted += 1;
    }
}

#[test]
fn simulated_delivery_keeps_order_and_duration() {
    for (kind, messages) in [
        (PointerKind::LeftClick, vec![WM_LBUTTONDOWN, WM_LBUTTONUP]),
        (
            PointerKind::DoubleClick,
            vec![WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        ),
        (PointerKind::RightClick, vec![WM_RBUTTONDOWN, WM_RBUTTONUP]),
        (PointerKind::Wheel, vec![WM_MOUSEWHEEL]),
        (
            PointerKind::Drag,
            vec![
                WM_LBUTTONDOWN,
                WM_MOUSEMOVE,
                WM_MOUSEMOVE,
                WM_MOUSEMOVE,
                WM_LBUTTONUP,
            ],
        ),
    ] {
        let mut target = FakeRecipient::default();
        let action = PointerAction {
            kind,
            duration_ms: 70,
            wheel_delta: 120,
            ..pointer()
        };
        dispatch(&action, A, B, &mut target).unwrap();
        assert_eq!(
            target.sent.iter().map(|m| m.code).collect::<Vec<_>>(),
            messages
        );
        assert_eq!(target.aborted, 0);
        if kind == PointerKind::Wheel {
            assert_eq!(target.sent[0].flags, 120 << 16);
        }
        if kind == PointerKind::Drag {
            assert_eq!(target.delay, Duration::from_millis(70));
            assert_eq!(target.sent[0].point, A);
            assert_eq!(target.sent.last().unwrap().point, B);
            assert!(target.sent.iter().any(|m| m.point != A && m.point != B));
        }
    }
}

#[test]
fn drag_and_double_click_recheck_and_abort_without_a_blind_button_up() {
    for kind in [PointerKind::Drag, PointerKind::DoubleClick] {
        let mut target = FakeRecipient {
            fail_recheck: true,
            ..Default::default()
        };
        let action = PointerAction { kind, ..pointer() };
        assert!(dispatch(&action, A, B, &mut target).is_err());
        if kind == PointerKind::Drag {
            assert_eq!(target.recheck, Some(B));
            assert!(!target.sent.iter().any(|m| m.code == WM_LBUTTONUP));
            assert_eq!(target.aborted, 1);
        } else {
            assert_eq!(target.recheck, Some(A));
            assert_eq!(target.sent.len(), 2);
            assert_eq!(target.aborted, 0);
        }
    }
    for fail_press in [false, true] {
        let mut target = FakeRecipient {
            cancel: true,
            fail_press,
            ..Default::default()
        };
        let action = PointerAction {
            kind: PointerKind::Drag,
            duration_ms: 6000,
            ..pointer()
        };
        assert!(dispatch(&action, A, B, &mut target).is_err());
        assert_eq!(target.aborted, 1);
        assert_eq!(target.sent.len(), 1);
        assert_eq!(target.sent[0].code, WM_LBUTTONDOWN);
    }
}
