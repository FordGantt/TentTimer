use super::*;
use crate::fixtures::*;
fn picker() -> Picker {
    let mut picker = Picker::new(style(), true, STEP_LIMIT);
    picker.apps = vec![
        RecorderApplication::sample(r"C:\Apps\DocumentViewer\Reader.exe", 1100),
        RecorderApplication::sample(r"C:\Apps\TextEditor\Draft.exe", 1101),
    ];
    picker
}

#[test]
fn chooser_requires_explicit_consent_for_each_session_and_refresh() {
    let mut picker = picker();
    let mut ctx = test_context(&picker.spec());
    assert_eq!(picker.minutes, 2);
    assert!(picker.choice().is_err());
    picker.click(&mut ctx, "RecorderTarget9999").unwrap();
    assert!(!picker.ready());
    picker.click(&mut ctx, "RecorderTarget1101").unwrap();
    picker.click(&mut ctx, "RecorderDuration1").unwrap();
    let choice = picker.choice().unwrap();
    assert_eq!(choice.selected, vec![picker.apps[1].clone()]);
    assert_eq!(choice.minutes, 1);
    assert_eq!(choice.available, STEP_LIMIT);
    picker.click(&mut ctx, "RecorderDuration6").unwrap();
    assert_eq!(picker.minutes, 1);
    picker.click(&mut ctx, "RecorderTarget1101").unwrap();
    assert!(!picker.ready());
    picker.click(&mut ctx, "RecorderTarget1100").unwrap();
    picker.clear();
    assert!(picker.choice().is_err());
    assert!(picker.selected.is_empty());
}

#[test]
fn optional_launch_requires_permission_and_shows_shared_grant_warning() {
    let mut picker = picker();
    let mut ctx = test_context(&picker.spec());
    picker.launch = Some(LaunchIdentity {
        version: 1,
        canonical_path: r"C:\Apps\Reader.exe".into(),
        volume_serial_number: 1,
        file_id: 88,
        sha256: "A".repeat(64),
        shared_access_hash: Some("B".repeat(64)),
    });
    assert_eq!(picker.status(), picker.style.lang.t("SharedLaunchWarning"));
    assert!(picker.choice().unwrap().launch.is_some());
    picker.authorizing = true;
    assert!(picker.choice().is_err());
    picker.authorizing = false;
    picker.allow_launch = false;
    assert!(picker.choice().is_err());
    picker.allow_launch = true;
    picker.click(&mut ctx, "ForgetLaunch").unwrap();
    assert!(picker.launch.is_none());
    assert!(!picker.ready());
}

fn toolbar() -> Toolbar {
    let mut picker = picker();
    picker.selected.insert(1100);
    Toolbar::new(
        style(),
        AutomationStore::new(""),
        Uuid::new_v4(),
        picker.choice().unwrap(),
    )
}

#[test]
fn toolbar_cannot_attach_before_first_paint_or_to_an_invalid_window() {
    let mut toolbar = toolbar();
    let spec = toolbar.spec();
    assert!(spec.no_activate && spec.topmost && spec.tool && !spec.resize);
    let mut ctx = test_context(&spec);
    assert_eq!(ctx.hwnd, 0);
    toolbar.event(&mut ctx, Event::Timer(PULSE)).unwrap();
    assert!(toolbar.choice.is_some());
    assert!(toolbar.session.is_none());
    check(&spec, &mut toolbar);
    toolbar.event(&mut ctx, Event::Timer(PULSE)).unwrap();
    assert!(toolbar.session.is_none());
    assert!(toolbar.choice.is_none());
    assert_eq!(toolbar.status.state, RecorderState::Failed);
    assert_eq!(
        toolbar.status.error.as_deref(),
        Some("Interaction.Unavailable")
    );
    assert!(!has(&check(&spec, &mut toolbar), "FinishRecorder"));
}

#[test]
fn hiding_the_toolbar_before_the_first_pulse_retracts_the_launch_request() {
    let mut toolbar = toolbar();
    let spec = toolbar.spec();
    let mut ctx = test_context(&spec);
    check(&spec, &mut toolbar);
    toolbar.event(&mut ctx, Event::Visible(false)).unwrap();
    toolbar.event(&mut ctx, Event::Visible(true)).unwrap();
    toolbar.event(&mut ctx, Event::Timer(PULSE)).unwrap();
    assert!(toolbar.choice.is_none());
    assert!(toolbar.session.is_none());
    assert!(toolbar.status.error.is_none());
}

#[test]
fn picker_and_toolbar_render_synthetic_apps_without_acquiring_input() {
    let mut picker = picker();
    picker.selected.insert(1100);
    let mut spec = picker.spec();
    let list = check(&spec, &mut picker);
    assert!(has(&list, "StartRecorder"));
    assert!(has(&list, "RecorderTarget1100"));
    preview("recorder-choose", &spec, &mut picker, 96);
    let mut toolbar = toolbar();
    let panel = toolbar.spec();
    toolbar.status.state = RecorderState::Recording;
    toolbar.status.count = 22;
    toolbar.status.skipped = 1;
    toolbar.status.application_name = Some("Reader.exe".into());
    preview("recorder-toolbar", &panel, &mut toolbar, 144);
    spec.w = 355.;
    spec.h = 390.;
    for &(language, _, _) in &LANGUAGES[1..] {
        picker.style.lang = Locale::new(language);
        toolbar.style.lang = Locale::new(language);
        picker.scroll.offset = 0.;
        let first = check(&spec, &mut picker);
        assert!(has(&first, "StartRecorder"));
        picker.scroll.scroll_by(10000.);
        let bottom = check(&spec, &mut picker);
        assert!(has(&bottom, "RecorderDuration2"));
        assert!(has(&bottom, "CancelRecorder"));
        let bar = check(&panel, &mut toolbar);
        assert!(has(&bar, "DiscardRecording"));
        assert!(has(&bar, "RecorderGrip"));
    }
    assert!(toolbar.session.is_none());
}
