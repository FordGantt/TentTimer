use super::*;
use crate::fixtures::*;

fn gesture(kind: PointerKind) -> AutomationStep {
    AutomationStep {
        kind: StepKind::Pointer,
        target: r"C:\Apps\Reader.exe".into(),
        pointer: Some(PointerAction {
            kind,
            x: 0.123456789,
            y: 0.324987654,
            end_x: 0.90000464,
            end_y: 0.751238,
            duration_ms: 480,
            control_type: 50_000,
            end_control_type: 50_000,
            automation_id: "Control".into(),
            end_automation_id: "Other".into(),
            original_point: Some(RecordedPoint { x: 170, y: 310 }),
            original_end: Some(RecordedPoint { x: 601, y: 720 }),
            window_class: "Reader".into(),
            wheel_delta: 0,
        }),
        ..Default::default()
    }
}
fn identity() -> LaunchIdentity {
    LaunchIdentity {
        version: 1,
        canonical_path: r"C:\Apps\Reader.exe".into(),
        volume_serial_number: 9,
        file_id: 44,
        sha256: "A".repeat(64),
        shared_access_hash: None,
    }
}

#[test]
fn changing_program_arguments_or_kind_revokes_prior_permissions() {
    for id in ["StepTarget", "StepArguments", "StepKind"] {
        let initial = AutomationStep {
            target: identity().canonical_path,
            launch_identity: Some(identity()),
            run_in_background: true,
            ..Default::default()
        };
        let mut form = Form::new(initial, true);
        form.reviewed = Some(identity());
        if id == "StepKind" {
            form.select(Menu::Kind, StepKind::Delay as usize);
            form.select(Menu::Kind, StepKind::Launch as usize);
        } else {
            assert!(form.change(id, "different".into()));
        }
        assert!(!form.edit.run_in_background);
        assert!(form.edit.launch_identity.is_none());
        assert!(form.reviewed.is_none());
    }
}

#[test]
fn changed_fields_discard_pending_review_and_matching_approval() {
    let mut editor = Editor::new(style(), Some(0), AutomationStep::default(), true);
    let mut ctx = test_context(&editor.spec());
    let pending = Checked {
        serial: editor.serial,
        candidate: editor.form.edit.clone(),
        reviewed: Some(identity()),
        error: Some("LaunchReview".into()),
    };
    editor.checking = true;
    editor
        .event(
            &mut ctx,
            Event::Change("StepArguments".into(), "changed".into()),
        )
        .unwrap();
    editor.checked(&mut ctx, pending);
    assert!(editor.form.reviewed.is_none());
    assert!(!editor.checking);
    assert!(editor.error.is_empty());
    let pending = Checked {
        serial: editor.serial,
        candidate: editor.form.edit.clone(),
        reviewed: Some(identity()),
        error: Some("SharedLaunchWarning".into()),
    };
    editor.checked(&mut ctx, pending);
    assert_eq!(editor.form.reviewed, Some(identity()));
    assert!(editor.error.contains(editor.style.lang.get("LaunchReview")));
    assert!(
        editor
            .error
            .contains(editor.style.lang.get("SharedLaunchWarning"))
    );
}

#[test]
fn pointer_identity_and_physical_fallback_preserved_until_that_endpoint_changes() {
    let initial = gesture(PointerKind::Drag);
    let mut form = Form::new(initial.clone(), false);
    form.select(Menu::Kind, StepKind::Launch as usize);
    assert_eq!(form.edit.kind, StepKind::Pointer);
    assert!(!form.change("StepTarget", r"C:\Other\X.exe".into()));
    assert!(form.change("StepTimeout", "28".into()));
    let mut step = form.candidate().unwrap();
    prepare_step(Some(&initial), &mut step, &mut None).unwrap();
    assert_eq!(step.pointer, initial.pointer);
    assert_eq!(step.timeout_seconds, 28);
    form.change("PointerY", "16,25".into());
    form.change("DragDuration", "1080".into());
    let mut step = form.candidate().unwrap();
    prepare_step(Some(&initial), &mut step, &mut None).unwrap();
    let point = step.pointer.unwrap();
    assert_eq!(point.y, 0.1625);
    assert_eq!(point.duration_ms, 1080);
    assert!(point.original_point.is_none());
    assert_eq!(point.original_end, initial.pointer.unwrap().original_end);
    for bad in ["", "101", "1e1", "-2", "NaN", "inf"] {
        form.change("PointerY", bad.into());
        assert!(form.candidate().is_err());
    }
}

#[test]
fn numeric_steps_clamp_spinners_but_refuse_invalid_text() {
    let mut form = Form::new(sample().steps[1].clone(), false);
    assert!(form.change("DelayMs", "1".into()));
    form.spin(Num::Delay, false);
    assert_eq!(form.candidate().unwrap().delay_ms, 1);
    form.change("DelayMs", "299999".into());
    form.spin(Num::Delay, true);
    assert_eq!(form.candidate().unwrap().delay_ms, 300_000);
    for bad in ["0", "1.2", "-1", "300001", ""] {
        form.change("DelayMs", bad.into());
        assert!(form.candidate().is_err());
    }
    let mut step = gesture(PointerKind::Wheel);
    let p = step.pointer.as_mut().unwrap();
    p.end_control_type = 0;
    p.end_automation_id.clear();
    p.original_end = None;
    p.wheel_delta = 120;
    let mut form = Form::new(step, false);
    form.change("WheelDelta", "-480".into());
    let edited = form.candidate().unwrap();
    assert!(edited.validate().is_ok());
    assert_eq!(edited.pointer.unwrap().wheel_delta, -480);
    form.change("WheelDelta", "0".into());
    assert!(form.candidate().unwrap().validate().is_err());
}

#[test]
fn manual_action_picker_excludes_recorded_pointer_and_allows_all_other_types() {
    let mut view = Editor::new(style(), None, AutomationStep::default(), false);
    let spec = view.spec();
    let mut ctx = test_context(&spec);
    view.click(&mut ctx, "StepKind").unwrap();
    let list = check(&spec, &mut view);
    for i in 0..StepKind::ALL.len() {
        assert_eq!(
            has(&list, &format!("StepKind{i}")),
            StepKind::ALL[i] != StepKind::Pointer
        );
    }
    view.click(&mut ctx, "StepKind4").unwrap();
    let delay = check(&spec, &mut view);
    assert!(has(&delay, "DelayMs"));
    assert!(!has(&delay, "StepTarget"));
    assert!(!has(&delay, "StepTimeout"));
    view.click(&mut ctx, "StepKind3").unwrap();
    let url = check(&spec, &mut view);
    assert!(has(&url, "StepTimeout"));
    assert!(has(&url, "StepTarget"));
    assert!(!has(&url, "BrowseStep"));
}

#[test]
fn keyboard_menus_reveal_choices_without_changing_approval_until_enter() {
    let key = |code| Key {
        code,
        ..Key::default()
    };
    for &(language, _, _) in &LANGUAGES[1..] {
        let mut view = Editor::new(
            Style::new(Theme::Dark, Locale::new(language)),
            Some(0),
            AutomationStep {
                launch_identity: Some(identity()),
                run_in_background: true,
                ..AutomationStep::default()
            },
            true,
        );
        let mut spec = view.spec();
        spec.w = 350.;
        spec.h = 365.;
        let mut ctx = test_context(&spec);
        for menu in [Menu::Kind, Menu::Failure, Menu::Locked] {
            ctx.focused = menu.id().into();
            view.click(&mut ctx, menu.id()).unwrap();
            check(&spec, &mut view);
            view.event(&mut ctx, Event::Key(key(38))).unwrap();
            let last = menu.len() - 1;
            assert_eq!(view.form.highlighted, Some(last));
            let regions = check(&spec, &mut view);
            assert!(has(&regions, &format!("{}{last}", menu.id())));
            assert!(view.capture_key(key(13), 0.));
            view.event(
                &mut ctx,
                Event::Key(Key {
                    repeat: true,
                    ..key(13)
                }),
            )
            .unwrap();
            assert_eq!(view.form.menu, Some(menu));
            view.event(&mut ctx, Event::Key(key(27))).unwrap();
            assert!(view.form.menu.is_none());
            assert!(!view.capture_key(key(13), 0.));
            assert_eq!(view.form.edit, view.form.initial);
        }
        ctx.focused = Menu::Kind.id().into();
        view.click(&mut ctx, "StepKind").unwrap();
        view.event(&mut ctx, Event::Key(key(40))).unwrap();
        view.event(&mut ctx, Event::Key(key(13))).unwrap();
        assert_eq!(view.form.edit.kind, StepKind::OpenFile);
        assert!(view.form.edit.launch_identity.is_none());
        assert!(!view.form.edit.run_in_background);
        assert!(has(&check(&spec, &mut view), "StepTarget"));
    }
}

#[test]
fn step_previews_and_localized_layout() {
    let mut view = Editor::new(style(), None, AutomationStep::default(), false);
    let mut spec = view.spec();
    preview("step-launch", &spec, &mut view, 96);
    let mut gesture = Editor::new(
        Style::new(Theme::Dark, Locale::new("en")),
        Some(0),
        gesture(PointerKind::Drag),
        false,
    );
    preview("step-drag", &spec, &mut gesture, 96);
    spec.w = 350.;
    spec.h = 365.;
    for &(language, _, _) in &LANGUAGES[1..] {
        view.style.lang = Locale::new(language);
        gesture.style.lang = Locale::new(language);
        for editor in [&mut view, &mut gesture] {
            editor.scroll.offset = 0.;
            let fields = check(&spec, editor);
            assert!(has(&fields, "SaveStep"));
            editor.scroll.scroll_by(10000.);
            let fields = check(&spec, editor);
            assert!(has(&fields, "StepFailure"));
            assert!(has(&fields, "StepLocked"));
        }
    }
}

#[test]
fn numeric_fields_keep_both_spinner_buttons_aligned_in_compact_editors() {
    let spec = WindowSpec::new("Test", 350., 365.);
    for &(language, _, _) in &LANGUAGES[1..] {
        let lang = Locale::new(language);
        for theme in [Theme::Light, Theme::Dark, Theme::Space] {
            for (step, fields, selected) in [
                (
                    sample().steps[1].clone(),
                    &[Num::Delay][..],
                    ("zh-Hans", Theme::Light),
                ),
                (
                    gesture(PointerKind::Drag),
                    &[
                        Num::X,
                        Num::Y,
                        Num::EndX,
                        Num::EndY,
                        Num::Duration,
                        Num::Timeout,
                    ][..],
                    ("ar", Theme::Dark),
                ),
                (
                    gesture(PointerKind::Wheel),
                    &[Num::Wheel, Num::Timeout][..],
                    ("hi", Theme::Space),
                ),
            ] {
                let mut view = Editor::new(Style::new(theme, lang.clone()), Some(0), step, false);
                let mut seen = std::collections::HashSet::new();
                for i in 0..32 {
                    let regions = check(&spec, &mut view);
                    let find = |id: &str| regions.iter().find(|e| e.0 == id).map(|e| e.1);
                    for n in fields {
                        let id = n.id();
                        let Some(field) = find(id).filter(|r| r.h == 42.) else {
                            continue;
                        };
                        let up = find(&format!("{id}Up")).unwrap();
                        let down = find(&format!("{id}Down")).unwrap();
                        assert_eq!(
                            (up.y, up.bottom(), down.bottom()),
                            (field.y, down.y, field.bottom())
                        );
                        assert_eq!((up.x, up.w), (down.x, down.w));
                        assert!(field.w >= 84. && up.w >= 28.);
                        if seen.insert(id) && (language, theme) == selected && id == fields[0].id()
                        {
                            preview(&format!("numeric-{language}"), &spec, &mut view, 168);
                        }
                    }
                    if i > 0 && seen.len() == fields.len() {
                        break;
                    }
                    view.scroll.scroll_by(36.);
                }
                assert_eq!(seen.len(), fields.len(), "{language}: {seen:?}");
            }
        }
    }
}
#[test]
fn executable_review_remains_legible_above_the_footer() {
    let spec = WindowSpec::new("Test", 350., 365.);
    for &(language, _, _) in &LANGUAGES[1..] {
        let lang = Locale::new(language);
        for theme in [Theme::Light, Theme::Dark, Theme::Space] {
            let mut view = Editor::new(
                Style::new(theme, lang.clone()),
                None,
                AutomationStep::default(),
                false,
            );
            view.checked(
                &mut test_context(&spec),
                Checked {
                    serial: view.serial,
                    candidate: view.form.edit.clone(),
                    reviewed: Some(identity()),
                    error: Some("SharedLaunchWarning".into()),
                },
            );
            let regions = check(&spec, &mut view);
            assert!(has(&regions, "CancelStep") && has(&regions, "SaveStep"));
            assert!(view.scroll.viewport.h > 66.);
            if matches!(
                (language, theme),
                ("tr", Theme::Light) | ("fr", Theme::Space) | ("hi", Theme::Dark)
            ) {
                preview(&format!("warning-{language}"), &spec, &mut view, 192);
            }
        }
    }
}

#[test]
fn compact_failure_policy_wraps_the_full_retry_condition() {
    let spec = WindowSpec::new("Test", 350., 365.);
    let mut view = Editor::new(
        Style::new(Theme::Space, Locale::new("ru")),
        None,
        AutomationStep {
            on_failure: OnFailure::RetryOnce,
            ..AutomationStep::default()
        },
        true,
    );
    view.scroll.offset = 10000.;
    let hit = check(&spec, &mut view);
    assert!(hit.iter().any(|(id, r)| id == "StepFailure" && r.h > 42.));
    view.click(&mut test_context(&spec), "StepFailure").unwrap();
    let retry = format!("StepFailure{}", OnFailure::RetryOnce as usize);
    let hit = check(&spec, &mut view);
    assert!(hit.iter().any(|(id, r)| id == &retry && r.h > 37.));
    preview("compact-policy", &spec, &mut view, 144);
}
