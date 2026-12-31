use super::*;
use crate::fixtures::*;

#[test]
fn child_permissions_are_revoked_together() {
    let mut options = all_options();
    options.wake_enabled = false;
    options.unlock_timeout_seconds = -1;
    options = options.normalize();
    assert_eq!(
        options,
        AutomationOptions {
            unlock_timeout_seconds: 15,
            ..Default::default()
        }
    );
    options.wake_enabled = true;
    options.unlock_timeout_seconds = 1300;
    assert_eq!(
        options.normalize(),
        AutomationOptions {
            wake_enabled: true,
            unlock_timeout_seconds: 1200,
            ..Default::default()
        }
    );
}

#[test]
fn invalid_targets_fail_before_dispatch() {
    use StepKind::*;
    for (kind, target) in [
        (Launch, "cmd.exe"),
        (Launch, r"C:\Windows\System32\shutdown.exe"),
        (Launch, r"\\server\app.exe"),
        (Launch, r"C:\sample.exe:fake.exe"),
        (Launch, r"C:\Temp\program .\ok.exe"),
        (Launch, r"C:\Temp\AUX.exe"),
        (OpenFile, r"C:\Temp\shortcut.lnk"),
        (OpenFile, r"C:\Temp\sample.cmd"),
        (OpenFile, r"C:\Temp\..\test.pdf"),
        (OpenFolder, "my folder"),
        (Website, "javascript:bad"),
        (Website, "file:///C:/app.exe"),
        (Website, "https://sample@example.org"),
        (Website, "https://demo:example@example.org/"),
        (Website, "https://@example.org/"),
        (Website, "https:///no-host"),
        (Website, "https://example.org\\unsafe"),
        (Website, "https://hello world/"),
        (Focus, "example.exe"),
        (Pointer, r"C:\Tools\Example.exe"),
    ] {
        assert!(
            AutomationStep {
                kind,
                target: target.to_owned(),
                ..Default::default()
            }
            .validate()
            .is_err(),
            "{target}"
        );
    }
    for name in BLOCKED_PROGRAMS {
        assert!(!program(&format!(r"C:\Tools\{name}")));
    }
    for ext in DOCUMENTS {
        assert!(
            AutomationStep {
                kind: OpenFile,
                target: format!(r"D:\文档\示例.{ext}"),
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
    }
    assert!(web_address("https://例子.测试/目录?a=1#x"));
}

#[test]
fn malformed_parameters_and_invalid_enums_are_rejected() {
    for item in [
        AutomationStep {
            timeout_seconds: 301,
            ..launch()
        },
        AutomationStep {
            delay_ms: -1,
            ..launch()
        },
        AutomationStep {
            kind: StepKind::Delay,
            delay_ms: 0,
            ..Default::default()
        },
        AutomationStep {
            kind: StepKind::Delay,
            run_in_background: true,
            ..Default::default()
        },
        AutomationStep {
            kind: StepKind::Delay,
            arguments: "x".into(),
            ..Default::default()
        },
        AutomationStep {
            arguments: "a\nb".into(),
            ..launch()
        },
        AutomationStep {
            arguments: "😃".repeat(1025),
            ..launch()
        },
        AutomationStep {
            pointer: Some(pointer()),
            ..launch()
        },
    ] {
        assert!(item.validate().is_err());
    }
    for invalid in ["-1", "8", "\"Unknown\"", "null"] {
        assert!(serde_json::from_str::<StepKind>(invalid).is_err());
    }
    assert_eq!(
        serde_json::from_str::<StepKind>("4").unwrap(),
        StepKind::Delay
    );
    assert_eq!(
        serde_json::from_str::<StepKind>("\"delay\"").unwrap(),
        StepKind::Delay
    );
    let value = serde_json::to_value(launch()).unwrap();
    assert_eq!(value["Kind"], "Launch");
    assert_eq!(value["LaunchIdentity"]["Sha256"], identity().sha256);
    assert_eq!(value["DelayMs"], 2000);
}

#[test]
fn editing_keeps_review_and_binding_guards_atomic() {
    let mut config = sample();
    let existing = config.presets[0].clone();
    let mut other = preset();
    other.name = "  PERSONAL EXAMPLE ".into();
    assert_eq!(
        config.upsert(other.clone()).unwrap_err().to_string(),
        "DuplicateName"
    );
    other.name = "Second".into();
    other.requires_review = true;
    other.steps[0].launch_identity = None;
    assert_eq!(
        config.upsert(other.clone()).unwrap_err().to_string(),
        "LaunchReview"
    );
    assert_eq!(config.presets, vec![existing.clone()]);
    other.steps[0].enabled = false;
    config.upsert(other.clone()).unwrap();
    assert!(!config.presets[1].requires_review);
    assert!(config.delete(existing.id, 1).is_err());
    config.delete(existing.id, 0).unwrap();
    assert_eq!(config.presets[0].id, other.id);
    other.duplicate_step(0).unwrap();
    other.steps[1].enabled = true;
    other.move_step(1, 0).unwrap();
    assert!(other.steps[0].enabled && !other.steps[1].enabled);
    assert!(other.move_step(0, 2).is_err());
    assert!(other.append_steps(vec![launch(); STEP_LIMIT]).is_err());
    assert_eq!(other.steps.len(), 2);
}

#[test]
fn control_metadata_cannot_be_edited_or_fabricated() {
    let p = AutomationStep {
        target: identity().canonical_path,
        kind: StepKind::Pointer,
        pointer: Some(pointer()),
        ..Default::default()
    };
    let mut edited = p.clone();
    let no_exe = |_: &str| -> Result<LaunchIdentity> { panic!("unexpected launch") };
    assert!(prepare_with(None, &mut edited, &mut None, no_exe).is_err());
    edited.pointer.as_mut().unwrap().automation_id = "Other".into();
    prepare_with(Some(&p), &mut edited, &mut None, |_| unreachable!()).unwrap();
    assert_eq!(edited, p);
    edited.pointer.as_mut().unwrap().x = 0.7;
    prepare_with(Some(&p), &mut edited, &mut None, |_| unreachable!()).unwrap();
    assert!(edited.pointer.as_ref().unwrap().original_point.is_none());
    edited.target = r"C:\Apps\Other.exe".into();
    assert!(prepare_with(Some(&p), &mut edited, &mut None, |_| unreachable!()).is_err());
}

#[test]
fn confirming_click_requires_an_unchanged_executable_and_shared_grant() {
    let original = launch();
    let mut step = original.clone();
    let mut reviewed = None;
    let replacement = LaunchIdentity {
        file_id: 99,
        ..identity()
    };
    assert_eq!(
        prepare_with(Some(&original), &mut step, &mut reviewed, |_| Ok(
            replacement.clone()
        ))
        .unwrap_err()
        .to_string(),
        "LaunchReview"
    );
    assert!(!step.run_in_background && step.launch_identity.is_none());
    let shared = LaunchIdentity {
        shared_access_hash: Some("B".repeat(64)),
        ..replacement
    };
    assert_eq!(
        prepare_with(Some(&original), &mut step, &mut reviewed, |_| Ok(
            shared.clone()
        ))
        .unwrap_err()
        .to_string(),
        "SharedLaunchWarning"
    );
    assert!(step.launch_identity.is_none());
    prepare_with(Some(&original), &mut step, &mut reviewed, |_| {
        Ok(shared.clone())
    })
    .unwrap();
    assert_eq!(step.launch_identity, Some(shared.clone()));
    let mut new = launch();
    assert_eq!(
        prepare_with(None, &mut new, &mut reviewed, |_| Ok(shared))
            .unwrap_err()
            .to_string(),
        "SharedLaunchWarning"
    );
}

#[test]
fn approval_identity_compares_every_component() {
    let approved = identity();
    assert!(approved.same_file(&LaunchIdentity {
        canonical_path: approved.canonical_path.to_uppercase(),
        ..identity()
    }));
    for changed in [
        LaunchIdentity {
            file_id: 1,
            ..identity()
        },
        LaunchIdentity {
            volume_serial_number: 0,
            ..identity()
        },
        LaunchIdentity {
            canonical_path: r"C:\QA\Other.exe".to_owned(),
            ..identity()
        },
        LaunchIdentity {
            sha256: "B".repeat(64),
            ..identity()
        },
        LaunchIdentity {
            shared_access_hash: Some("B".repeat(64)),
            ..identity()
        },
    ] {
        assert!(!approved.same_file(&changed));
    }
    assert!(!path_eq(r"C:\ß.exe", r"C:\SS.exe"));
}

#[test]
fn legacy_case_matching_keeps_distinct_non_ascii_names_and_path_components() {
    let mut config = sample();
    config.presets[0].name = "Straße".into();
    let mut other = preset();
    other.name = "STRASSE".into();
    config.presets.push(other);
    assert!(config.validate().is_ok());
    config.presets[1].name = "  STRAßE ".into();
    assert_eq!(config.validate().unwrap_err().to_string(), "DuplicateName");
    assert_eq!(ordinal_upper("abcäıß"), "ABCÄıß");
}
