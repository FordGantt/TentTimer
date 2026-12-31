use super::*;
use crate::fixtures::*;

fn library() -> Library {
    let mut view = Library::new(style(), Path::new(""), LibraryMode::Manage);
    view.ready = true;
    view.dry_run = false;
    view.config.options.wake_enabled = true;
    view.config.options.allow_launch = true;
    view.draft = Some(Draft::new(sample()));
    view
}

#[test]
fn direct_record_opens_once_after_show_and_keeps_the_editor_on_cancel() {
    for (visible, active) in [(true, true), (false, false), (true, false)] {
        let mut view = library();
        view.dry_run = true;
        view.mode = LibraryMode::Record;
        view.config.options.record_enabled = true;
        let mut ctx = test_context(&view.spec());
        ctx.visible = visible;
        ctx.active = active;
        let draft = view.current().unwrap().clone();
        assert_eq!(
            view.take_direct_record(&ctx),
            visible && active && !isolated_profile()
        );
        assert_eq!(view.mode, LibraryMode::Manage);
        // Cancel has no reply. Restoring the parent cannot reopen the picker.
        view.handle(&mut ctx, Event::Visible(true)).unwrap();
        assert!(!view.take_direct_record(&ctx));
        view.handle(&mut ctx, Event::Timer(RECORD_ONCE)).unwrap();
        assert_eq!(view.current().unwrap(), &draft);
        assert!(!view.dirty());
    }
}

#[test]
fn temporary_vault_errors_report_unavailable_storage_in_every_language() {
    let error = anyhow::anyhow!("AuthorityUnavailable").context("Read approval");
    for &(language, _, _) in &LANGUAGES[1..] {
        let l = Locale::new(language);
        assert!(l.has("UnsafeStorage"));
        assert_eq!(reason(&l, &error, "ConfigInvalid"), l.t("UnsafeStorage"));
    }
}

#[test]
fn translated_editor_all_controls_are_reachable_and_clipped() {
    for &(language, _, _) in &LANGUAGES[1..] {
        let mut view = library();
        view.style.lang = Locale::new(language);
        let mut spec = view.spec();
        let rows = check(&spec, &mut view);
        for key in [
            "PresetName",
            "CaptureActions",
            "AddStep",
            "PreviewPreset",
            "PlayPreset",
            "SavePreset",
            "Step0Edit",
            "Step2Test",
        ] {
            assert!(has(&rows, key), "{language} {key}");
        }
        spec.w = 355.;
        spec.h = 360.;
        let small = check(&spec, &mut view);
        for key in [
            "PresetName",
            "AddStep",
            "PreviewPreset",
            "PlayPreset",
            "SavePreset",
        ] {
            assert!(has(&small, key), "{language} {key}");
        }
        view.reveal = Some(2);
        let last = check(&spec, &mut view);
        for key in [
            "Step2Edit",
            "Step2Copy",
            "Step2Delete",
            "Step2Test",
            "Step2Grip",
            "Step2Enabled",
        ] {
            assert!(has(&last, key), "{language} {key}");
        }
        view.draft = None;
        let mut p = sample();
        p.requires_review = true;
        view.mode = LibraryMode::Choose(Some(p.id));
        view.config.presets = vec![p];
        let choose = check(&spec, &mut view);
        assert!(has(&choose, "UnbindPreset"));
        assert!(choose.iter().any(|(id, _)| id.starts_with("UsePreset")));
        assert!(view.style.lang.has("Adv.BoundEdit") && view.style.lang.has("Adv.BoundEditBody"));
    }
}

#[test]
fn preset_editor_previews_and_quick_choices() {
    let mut view = library();
    let mut spec = view.spec();
    spec.h = 585.;
    preview("presets-zh", &spec, &mut view, 144);
    view.style = Style::new(Theme::Dark, Locale::new("en"));
    view.config.options.record_enabled = true;
    view.draft = Some(Draft::new(WakePreset::default()));
    let regions = check(&spec, &mut view);
    for k in StepKind::ALL {
        assert_eq!(
            has(&regions, &format!("Add{}", k.as_str())),
            *k != StepKind::Pointer
        );
    }
    preview("preset-new-en", &spec, &mut view, 96);
    view.style = Style::new(Theme::Light, Locale::new("zh-Hans"));
    let mut p = sample();
    view.mode = LibraryMode::Choose(Some(p.id));
    view.config.presets.push(p.clone());
    p.id = Uuid::new_v4();
    p.name = "工作前准备".into();
    p.requires_review = true;
    view.config.presets.push(p);
    view.draft = None;
    preview("preset-choose", &spec, &mut view, 96);
    view.draft = Some(Draft::new(sample()));
    view.style = Style::new(Theme::Space, Locale::new("ar"));
    spec.w = 370.;
    spec.h = 410.;
    view.reveal = Some(1);
    preview("preset-compact-rtl", &spec, &mut view, 120);
}

#[test]
fn bilingual_reading_example_renders_the_saved_editor_and_permissions() {
    for (language, title, image) in [
        ("zh-Hans", "早间阅读", "reading-zh"),
        ("en", "Morning reading", "reading-en"),
    ] {
        let mut view = library();
        view.style = Style::new(Theme::Light, Locale::new(language));
        view.dry_run = true;
        view.config.options.record_enabled = true;
        let example = WakePreset {
            name: title.into(),
            steps: vec![
                AutomationStep {
                    kind: StepKind::OpenFile,
                    target: r"C:\Reading\Today.pdf".into(),
                    ..Default::default()
                },
                AutomationStep {
                    kind: StepKind::Delay,
                    delay_ms: 2000,
                    ..Default::default()
                },
                AutomationStep {
                    kind: StepKind::OpenFolder,
                    target: r"C:\Reading\Notes".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        view.config.upsert(example.clone()).unwrap();
        view.config.validate().unwrap();
        let mut spec = view.spec();
        spec.h = 585.;
        let mut ctx = test_context(&spec);
        view.start_draft(&mut ctx, Some(example.id)).unwrap();
        assert!(!view.dirty());
        let regions = check(&spec, &mut view);
        for n in 0..3 {
            for action in ["Edit", "Enabled", "Test", "Grip"] {
                assert!(has(&regions, &format!("Step{n}{action}")));
            }
        }
        preview(image, &spec, &mut view, 144);
    }
}

#[test]
fn draft_copy_edit_delete_toggle_and_move_never_change_the_saved_library() {
    let mut view = library();
    let mut ctx = test_context(&view.spec());
    let initial = view.current().unwrap().clone();
    view.config.presets.push(initial.clone());
    assert!(!view.dirty());
    view.handle(
        &mut ctx,
        Event::Change("PresetName".into(), "Edited".into()),
    )
    .unwrap();
    view.click(&mut ctx, "Step1Copy").unwrap();
    view.click(&mut ctx, "Step2Enabled").unwrap();
    view.click(&mut ctx, "Step1Up").unwrap();
    view.click(&mut ctx, "Step2Down").unwrap();
    view.click(&mut ctx, "Step1Delete").unwrap();
    let steps = &view.current().unwrap().steps;
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0], initial.steps[1]);
    assert_eq!(steps[1], initial.steps[2]);
    assert!(!steps[2].enabled);
    assert!(view.dirty());
    assert!(view.request(RunMode::Test, Some(2), true).is_err());
    let single = view.request(RunMode::Test, Some(1), true).unwrap();
    assert!(single.simulation());
    assert_eq!(single.preset.steps, vec![initial.steps[2].clone()]);
    assert_eq!(view.config.presets, vec![initial]);
    assert!(
        view.saved_step(step::SavedStep {
            index: Some(100),
            step: AutomationStep::default()
        })
        .is_err()
    );
    assert!(view.step_action(&mut ctx, 999, "Delete").is_err());
}

#[test]
fn save_needs_plain_ctrl_s_and_a_finished_drag() {
    let mut view = library();
    let tmp = Temp::new();
    view.dir = tmp.path().into();
    view.current_mut().unwrap().name.clear();
    let mut ctx = test_context(&view.spec());
    let save = Key {
        code: 'S' as u32,
        ctrl: true,
        ..Default::default()
    };
    for other in [
        Key { alt: true, ..save },
        Key {
            shift: true,
            ..save
        },
        Key {
            repeat: true,
            ..save
        },
        Key {
            ctrl: false,
            ..save
        },
    ] {
        view.handle(&mut ctx, Event::Key(other)).unwrap();
    }
    let origin = pt(10., 10.);
    view.drag(&mut ctx, "Step0Grip", DragPhase::Begin, origin)
        .unwrap();
    assert!(view.dragging.is_some());
    view.handle(&mut ctx, Event::Key(save)).unwrap();
    view.drag(&mut ctx, "Step0Grip", DragPhase::Cancel, origin)
        .unwrap();
    // A real save command validates this deliberately invalid draft.
    assert!(view.handle(&mut ctx, Event::Key(save)).is_err());
    assert!(!view.store().exists());
}

#[test]
fn drag_clamps_landing_autoscrolls_and_escape_aborts() {
    let mut view = library();
    let spec = view.spec();
    let mut ctx = test_context(&spec);
    let regions = check(&spec, &mut view);
    let grip = |s: &str| regions.iter().find(|(id, _)| id == s).unwrap().1.center();
    let start = grip("Step0Grip");
    let end = grip("Step2Grip");
    view.drag(&mut ctx, "Step0Grip", DragPhase::Begin, start)
        .unwrap();
    view.drag(&mut ctx, "Step0Grip", DragPhase::Move, end)
        .unwrap();
    assert_eq!(view.dragging.unwrap().landing, Some(2));
    view.handle(
        &mut ctx,
        Event::Key(Key {
            code: 27,
            ..Default::default()
        }),
    )
    .unwrap();
    view.drag(&mut ctx, "Step0Grip", DragPhase::End, end)
        .unwrap();
    assert!(!view.dirty());
    view.drag(&mut ctx, "Step0Grip", DragPhase::Begin, start)
        .unwrap();
    view.drag(&mut ctx, "Step0Grip", DragPhase::End, pt(-10., 45.))
        .unwrap();
    assert!(!view.dirty());
    view.drag(&mut ctx, "Step0Grip", DragPhase::Begin, start)
        .unwrap();
    view.drag(&mut ctx, "Step0Grip", DragPhase::End, end)
        .unwrap();
    assert_eq!(view.current().unwrap().steps[2], sample().steps[0]);
    let step = sample().steps[1].clone();
    view.current_mut().unwrap().steps.extend(vec![step; 100]);
    check(&spec, &mut view);
    let last = view.scroll.viewport.last(4.).center();
    view.drag(&mut ctx, "Step0Grip", DragPhase::Begin, start)
        .unwrap();
    view.drag(&mut ctx, "Step0Grip", DragPhase::Move, last)
        .unwrap();
    let off = view.scroll.offset;
    assert!(off > 0.);
    view.handle(&mut ctx, Event::Timer(DRAG_TIMER)).unwrap();
    assert!(view.scroll.offset > off);
}

#[test]
fn disabled_master_and_imported_drafts_allow_only_preview() {
    let mut view = library();
    view.config.options.wake_enabled = false;
    view.current_mut().unwrap().name.clear();
    assert!(view.request(RunMode::Play, None, true).is_err());
    let preview = view.request(RunMode::Preview, None, false).unwrap();
    assert_eq!(preview.preset.name, view.style.lang.t("Adv.New"));
    assert!(preview.simulation());
    view.config.options.wake_enabled = true;
    view.current_mut().unwrap().requires_review = true;
    assert!(view.request(RunMode::Play, None, false).is_err());
    assert!(view.request(RunMode::Test, Some(0), true).is_err());
    assert!(view.request(RunMode::Preview, None, false).is_ok());
    assert!(view.request(RunMode::Scheduled, None, false).is_err());
    view.current_mut().unwrap().steps.clear();
    assert!(view.request(RunMode::Preview, None, false).is_err());
}

#[test]
fn keyboard_delete_cannot_remove_a_saved_preset_without_confirmation() {
    let tmp = Temp::new();
    let mut view = library();
    view.dir = tmp.path().into();
    let preset = view.current().unwrap().clone();
    view.draft = None;
    view.config.presets.push(preset.clone());
    let id = format!("DeletePreset{}", preset.id.simple());
    let mut ctx = test_context(&view.spec());
    ctx.focused = id.clone();
    for code in [46, 13, 32, 8] {
        view.handle(
            &mut ctx,
            Event::Key(Key {
                code,
                ..Default::default()
            }),
        )
        .unwrap();
    }
    view.handle(&mut ctx, Event::Click(id)).unwrap();
    assert_eq!(view.config.presets, vec![preset]);
    assert!(!view.store().exists());
}

#[test]
fn draft_binding_blocks_preset_removal_until_the_picker_is_cleared() {
    let tmp = Temp::new();
    let mut view = library();
    view.dir = tmp.path().into();
    let preset = view.current().unwrap().clone();
    view.draft = None;
    view.config.presets.push(preset.clone());
    view.mode = LibraryMode::Choose(Some(preset.id));
    let mut ctx = test_context(&view.spec());
    assert!(view.links(preset.id).unwrap().is_empty());
    view.ask_delete(&mut ctx, preset.id).unwrap();
    assert_eq!(view.error, view.style.lang.format("Adv.Bound", &[&1]));
    view.error.clear();
    view.delete(&mut ctx, preset.id).unwrap();
    assert!(!view.error.is_empty());
    assert!(!view.store().exists());
    assert_eq!(view.config.presets, vec![preset.clone()]);
    view.mode = LibraryMode::Choose(None);
    assert!(!view.warn_bound(preset.id).unwrap());
}

#[test]
fn linked_schedule_guard_includes_disabled_schedules_and_rechecks_after_consent() {
    let tmp = Temp::new();
    let mut view = library();
    view.dir = tmp.path().into();
    let preset = view.current().unwrap().clone();
    view.config.presets.push(preset.clone());
    let mut linked = Schedule {
        action: tt_scheduler::PowerAction::Wake,
        enabled: false,
        wake_preset_id: Some(preset.id),
        ..Default::default()
    };
    let path = tmp.path().join("schedules.json");
    tt_store::write_json(&path, &[linked.clone()]).unwrap();
    assert!(view.warn_bound(preset.id).unwrap());
    assert_eq!(view.error, view.style.lang.format("Adv.Bound", &[&1]));
    let old = view.links(preset.id).unwrap();
    assert_eq!(old, vec![linked.clone()]);
    linked.enabled = true;
    tt_store::write_json(&path, &[linked]).unwrap();
    let mut ctx = test_context(&view.spec());
    let err = view
        .save(&mut ctx, Some((preset.clone(), old)))
        .unwrap_err();
    assert_eq!(err.to_string(), "Changed");
    assert!(!view.dirty());
    assert_eq!(view.config.presets, vec![preset]);
    assert!(!view.store().exists());
}
