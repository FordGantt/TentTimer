use super::*;
use crate::fixtures::{check, has, preview, style};

#[test]
fn only_the_explicit_confirm_button_may_consume_the_pending_action() {
    let spec = WindowSpec::new("Test", 340., 240.);
    let mut ctx = test_context(&spec);
    let key = |code| {
        Event::Key(Key {
            code,
            ..Key::default()
        })
    };
    for (key_name, danger) in [
        ("Delete", true),
        ("Adv.ClearLog", true),
        ("Adv.Drop", true),
        ("Adv.YesRun", false),
        ("Adv.Save", false),
    ] {
        let mut view = Confirmation {
            style: style(),
            heading: key_name.into(),
            body: "Check".into(),
            accept: key_name.into(),
            danger,
            operation: Some(key_name),
            scroll: Scroll::default(),
        };
        view.event(&mut ctx, Event::Opened).unwrap();
        let hits = check(&spec, &mut view);
        assert!(has(&hits, "Cancel") && has(&hits, "Confirm"));
        // Bare keys are not confirmations. The host converts deliberate
        // keyboard activation of a focused button into the matching click.
        for code in [13, 32, 46, 8, 89] {
            view.event(&mut ctx, key(code)).unwrap();
            assert_eq!(view.operation, Some(key_name));
        }
        for event in [
            key(27),
            Event::Click("Cancel".into()),
            Event::Close,
            Event::EndSession,
        ] {
            view.operation = Some(key_name);
            view.event(&mut ctx, event).unwrap();
            assert!(view.operation.is_none());
        }
        view.operation = Some(key_name);
        view.event(&mut ctx, Event::Click("Confirm".into()))
            .unwrap();
        assert!(view.operation.is_none());
    }
}

#[test]
fn confirmations_keep_their_actions_at_minimum_size_in_every_language() {
    let spec = WindowSpec::new("Test", 340., 240.);
    for &(language, _, _) in &LANGUAGES[1..] {
        let lang = Locale::new(language);
        for theme in [Theme::Light, Theme::Dark, Theme::Space] {
            for (title, body, accept, danger) in [
                ("Adv.BoundEdit", "Adv.BoundEditBody", "Adv.Save", false),
                ("Adv.Unsaved", "Adv.UnsavedBody", "Adv.Drop", true),
                ("Adv.Check", "Adv.RunAsk", "Adv.YesRun", false),
                ("Adv.ClearLog", "Adv.ClearAsk", "Clear", true),
                ("Adv.DeletePreset", "Adv.DeleteBody", "Delete", true),
            ] {
                let mut message = lang.format(body, &[&3]);
                if title == "Adv.BoundEdit" {
                    message.push_str("\n• 07:00\n• 07:10\n• 07:20");
                }
                let mut view = Confirmation {
                    style: Style::new(theme, lang.clone()),
                    heading: lang.t(title),
                    body: message,
                    accept: accept.into(),
                    danger,
                    operation: Some(()),
                    scroll: Scroll::default(),
                };
                let regions = check(&spec, &mut view);
                assert!(has(&regions, "Cancel") && has(&regions, "Confirm"));
                assert!(view.scroll.viewport.h >= 42.);
                if matches!(
                    (language, title, theme),
                    ("pt-BR", "Adv.BoundEdit", Theme::Space)
                        | ("fr", "Adv.ClearLog", Theme::Dark)
                        | ("ar", "Adv.Unsaved", Theme::Dark)
                        | ("de", "Adv.Check", Theme::Light)
                ) {
                    preview(&format!("confirm-{language}"), &spec, &mut view, 144);
                }
                view.scroll.scroll_by(10000.);
                let end = check(&spec, &mut view);
                for id in ["Cancel", "Confirm"] {
                    assert_eq!(
                        end.iter().find(|v| v.0 == id),
                        regions.iter().find(|v| v.0 == id)
                    );
                }
            }
        }
    }
}
