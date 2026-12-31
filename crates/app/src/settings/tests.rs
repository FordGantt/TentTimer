use super::*;
use crate::tests::{Sandbox, change, key, spec, tap};

#[test]
fn zero_idle_interval_stays_disabled_until_the_switch_is_enabled() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.navigate(Page::Settings, c.now);
    a.edit(|s| {
        s.pause_for_active_use = true;
        s.idle_threshold_seconds = 0;
    })?;
    a.inputs = Numbers::from(&a.settings);
    let path = a.profile.data.join("settings.json");
    let old = std::fs::read(&path)?;
    let w = spec(1200., 1200.);
    assert!(!idle_enabled(&a.settings));
    assert_eq!(a.inputs.idle, "120");
    let hits = test_regions(&w, &mut a);
    assert!(hits.iter().any(|(id, _)| id == "settings.active"));
    assert!(!hits.iter().any(|(id, _)| id.starts_with("number.idle")));
    a.handle(&mut c, Event::Focus("number.idle".into()))?;
    change(&mut a, &mut c, "number.idle", "500")?;
    tap(&mut a, &mut c, "number.idle.up")?;
    a.handle(&mut c, Event::Wheel("number.idle".into(), 1.))?;
    a.handle(&mut c, Event::Focus(String::new()))?;
    assert_eq!(a.inputs.idle, "120");
    assert_eq!(std::fs::read(path)?, old);

    tap(&mut a, &mut c, "settings.active")?;
    assert!(idle_enabled(&a.settings));
    assert_eq!(Settings::load(&a.profile.data)?.idle_threshold_seconds, 120);
    let hits = test_regions(&w, &mut a);
    for id in ["number.idle", "number.idle.up", "number.idle.down"] {
        assert!(hits.iter().any(|(k, _)| k == id), "{id}");
    }
    a.handle(&mut c, Event::Focus("number.idle".into()))?;
    change(&mut a, &mut c, "number.idle", "345")?;
    a.handle(&mut c, Event::Focus(String::new()))?;
    tap(&mut a, &mut c, "settings.active")?;
    tap(&mut a, &mut c, "number.idle.down")?;
    let saved = Settings::load(&a.profile.data)?;
    assert_eq!(saved.idle_threshold_seconds, 345);
    assert!(!idle_enabled(&saved));
    Ok(())
}

fn modern_machine() -> PowerCapabilities {
    PowerCapabilities {
        modern_standby: true,
        sleep_support_known: true,
        hibernate: true,
        rtc_from_hibernate: Some(true),
        supply_known: true,
        on_ac_power: true,
        wake_timers_known: true,
        wake_timers_on_ac: true,
        wake_timers_on_battery: true,
        ..Default::default()
    }
}

#[test]
fn removed_or_relocated_wake_info_keeps_one_settings_entry() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.navigate(Page::Settings, c.now);
    a.edit(|s| s.theme = "Custom".into())?;
    a.capabilities = modern_machine();
    assert!(!a.has_warnings(), "{:?}", a.wake_messages());
    assert!(!a.wake_settings_fallback(Page::Settings));
    let wide = spec(1200., 1400.);
    let hits = test_regions(&wide, &mut a);
    for id in ["settings.wake.info", "settings.modern"] {
        assert!(hits.iter().any(|(k, _)| k == id), "{id}");
    }
    assert!(!hits.iter().any(|(k, _)| k == "wake.info"));
    a.show_wake_guide();
    assert!(a.dialog.as_ref().unwrap().standby.is_none());
    key(&mut a, &mut c, 27)?;

    for (hidden, page) in [(true, Page::Settings), (false, Page::Home)] {
        let slot = a
            .custom
            .modules
            .iter_mut()
            .find(|s| s.id == "wakeInfo")
            .unwrap();
        slot.hidden = hidden;
        slot.page = page;
        assert!(a.wake_settings_fallback(Page::Settings));
        assert!(!a.wake_settings_fallback(Page::Home));
        let compact = spec(420., 480.);
        for (hibernate, icon) in [(true, "Info"), (false, "Warning")] {
            a.capabilities.hibernate = hibernate;
            let hits = test_regions(&compact, &mut a);
            let mut badges = hits.iter().filter(|(k, _)| k == "wake.info");
            let (_, badge) = badges.next().expect("missing wake fallback");
            assert!(badges.next().is_none());
            assert!(
                test_icons(&compact, &mut a)
                    .iter()
                    .any(|(name, rect)| name == icon
                        && (rect.cx() - badge.cx()).abs() < 0.01
                        && (rect.cy() - badge.cy()).abs() < 0.01)
            );
            let hits = test_regions(&wide, &mut a);
            assert!(!hits.iter().any(|(k, _)| k == "settings.wake.info"));
        }
    }
    tap(&mut a, &mut c, "wake.info")?;
    assert!(a.dialog.is_some());
    Ok(())
}

#[test]
fn fallback_edits_standby_without_acknowledging_the_guide() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.navigate(Page::Settings, c.now);
    a.edit(|s| {
        s.theme = "Custom".into();
        s.use_modern_standby = false;
    })?;
    a.custom
        .modules
        .iter_mut()
        .find(|s| s.id == "wakeInfo")
        .unwrap()
        .hidden = true;
    a.capabilities = modern_machine();
    assert_eq!(a.setting_text("modern").1, a.t("ModernStandbyOff"));
    a.capabilities.hibernate = false;
    a.show_wake_guide();
    let dialog = a.dialog.as_ref().unwrap();
    let standby = dialog.standby.as_ref().unwrap();
    assert!(!standby.on);
    assert_eq!(standby.description, a.t("NoHibernate"));
    assert!(!dialog.description.contains(&standby.description));
    let hits = test_regions(&spec(1200., 1200.), &mut a);
    assert!(hits.iter().any(|(id, _)| id == "dialog.modern"));
    tap(&mut a, &mut c, "dialog.modern")?;
    assert!(Settings::load(&a.profile.data)?.use_modern_standby);
    let standby = a.dialog.as_ref().unwrap().standby.as_ref().unwrap();
    assert!(standby.on);
    assert_eq!(standby.description, a.t("ModernStandbyOn"));
    assert!(!a.marked_wake && !wake_read(&a.profile.data));
    key(&mut a, &mut c, 27)?;
    assert!(a.dialog.is_none());
    for id in ["dialog.dismiss", "dialog.close"] {
        a.show_wake_guide();
        tap(&mut a, &mut c, id)?;
        assert!(a.dialog.is_none());
        assert!(!a.marked_wake && !wake_read(&a.profile.data));
    }
    a.show_wake_guide();
    tap(&mut a, &mut c, "dialog.0")?;
    assert!(a.marked_wake && wake_read(&a.profile.data));
    a.offer_wake(&mut c, true)?;
    assert!(a.dialog.is_none());
    a.capabilities.s3_sleep = true;
    a.show_wake_guide();
    assert!(a.dialog.as_ref().unwrap().standby.is_none());
    tap(&mut a, &mut c, "dialog.modern")?;
    assert!(Settings::load(&a.profile.data)?.use_modern_standby);
    Ok(())
}

#[test]
fn minimizing_or_deactivating_saves_the_pending_number_even_if_the_host_lost_focus() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.navigate(Page::Settings, c.now);
    a.edit(|s| {
        s.pause_for_active_use = true;
        s.idle_threshold_seconds = 120;
    })?;
    a.inputs = Numbers::from(&a.settings);
    for (value, event) in [
        ("49", Event::Close),
        ("51", Event::Activated(false)),
        ("53", Event::Visible(false)),
    ] {
        c.focused = "number.warning".into();
        a.handle(&mut c, Event::Focus("number.warning".into()))?;
        change(&mut a, &mut c, "number.warning", value)?;
        c.focused.clear();
        a.handle(&mut c, event)?;
        assert_eq!(
            Settings::load(&a.profile.data)?
                .reminder_seconds
                .to_string(),
            value
        );
        a.handle(&mut c, Event::Visible(true))?;
        a.handle(&mut c, Event::Activated(true))?;
    }

    a.handle(&mut c, Event::Close)?;
    a.handle(&mut c, Event::Visible(true))?;
    a.handle(&mut c, Event::Focus("number.idle".into()))?;
    change(&mut a, &mut c, "number.idle", "321")?;
    a.handle(&mut c, Event::Visible(false))?;
    a.handle(&mut c, Event::Close)?;
    let s = Settings::load(&a.profile.data)?;
    assert_eq!((s.reminder_seconds, s.idle_threshold_seconds), (53, 321));
    Ok(())
}

#[test]
fn minimizing_commits_layout_field_only_to_the_draft_before_tray_close() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.navigate(Page::Settings, c.now);
    let saved = a.custom.modules.clone();
    a.open_studio(&mut c);
    test_regions(&spec(c.width, c.height), &mut a);
    a.handle(&mut c, Event::Focus("studio.box.2".into()))?;
    change(&mut a, &mut c, "studio.box.2", "710")?;
    c.focused.clear();
    a.handle(&mut c, Event::Visible(false))?;
    assert!(a.studio.as_ref().is_some_and(|s| s.dirty()));
    a.handle(&mut c, Event::Close)?;
    assert!(a.dialog.is_some());
    assert_eq!(a.custom.modules, saved);
    Ok(())
}
