use super::*;
use std::{fs, path::Path};
use tt_lifecycle::isolated_test::ProfileFixture;
use tt_scheduler::Recurrence;
use uuid::Uuid;

pub(super) struct Sandbox(PathBuf);
impl Sandbox {
    pub(super) fn desktop() -> Result<(Self, Desktop, Context)> {
        let root = Self(std::env::temp_dir().join(format!("TT GUI {}", Uuid::new_v4())));
        let fixture = ProfileFixture::new(&root.0)?;
        let profile = fixture.desktop();
        let exe = root.0.join("TentTimer.exe");
        profile.prepare_app(&exe, false)?;
        Settings::edit(&profile.data, |s| {
            s.theme = "Light".into();
            s.language = "zh-Hans".into();
            s.check_for_updates = false;
        })?;
        let mut app = Desktop::new(profile, exe)?;
        let mut ctx = test_context(&spec(1200., 800.));
        app.handle(&mut ctx, Event::Opened)?;
        assert!(app.profile.isolated && app.settings.dry_run && app.monitor.is_none());
        assert!(app.dialog.is_none());
        Ok((root, app, ctx))
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(super) fn spec(w: f32, h: f32) -> WindowSpec {
    WindowSpec::new("TentTimer", w, h)
}
pub(super) fn tap(a: &mut Desktop, c: &mut Context, id: &str) -> Result<()> {
    a.handle(c, Event::Click(id.into()))
}
pub(super) fn change(a: &mut Desktop, c: &mut Context, id: &str, text: &str) -> Result<()> {
    a.handle(c, Event::Change(id.into(), text.into()))
}
pub(super) fn key(a: &mut Desktop, c: &mut Context, code: u32) -> Result<()> {
    a.handle(
        c,
        Event::Key(Key {
            code,
            ..Default::default()
        }),
    )?;
    a.handle(c, Event::KeyUp(code))
}
fn add_examples(a: &mut Desktop) -> Result<()> {
    for (hour, minute, action) in [
        (7, 0, PowerAction::Wake),
        (7, 40, PowerAction::Shutdown),
        (22, 30, PowerAction::Sleep),
    ] {
        a.scheduler.save(&Schedule {
            action,
            time: chrono::NaiveTime::from_hms_opt(hour, minute, 0).unwrap(),
            recurrence: Recurrence::weekly([1, 2, 3, 4, 5]),
            enabled: true,
            use_action_name: true,
            name: a.t(format::action_key(action)),
            ..Default::default()
        })?;
    }
    a.reload_schedules()
}

#[test]
fn new_and_edit_drawer_exit_methods_consume_clicks_without_losing_changes() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    add_examples(&mut a)?;
    let w = spec(1200., 800.);
    for edit in [false, true] {
        let start = if edit {
            format!("plan.edit.{}", a.plans[0].schedule.as_ref().unwrap().id)
        } else {
            "new".into()
        };
        for action in ["edit.dismiss", "edit.cancel", "edit.close", "esc"] {
            let close = |a: &mut Desktop, c: &mut Context| {
                if action == "esc" {
                    key(a, c, 27)
                } else {
                    tap(a, c, action)
                }
            };
            tap(&mut a, &mut c, &start)?;
            let ids = test_regions(&w, &mut a);
            assert!(ids.iter().any(|(id, _)| id == "edit.dismiss"));
            assert!(
                !ids.iter()
                    .any(|(id, _)| id == "new" || id.starts_with("plan."))
            );
            tap(&mut a, &mut c, "edit.panel")?;
            assert!(a.editor.is_some());
            close(&mut a, &mut c)?;
            assert!(a.editor.is_none() && a.dialog.is_none(), "{edit} {action}");
            tap(&mut a, &mut c, &start)?;
            change(&mut a, &mut c, "edit.name", "Edited")?;
            close(&mut a, &mut c)?;
            assert!(a.dialog.is_some() && a.editor.is_some());
            tap(&mut a, &mut c, "dialog.0")?;
            assert!(a.editor.as_ref().unwrap().dirty());
            close(&mut a, &mut c)?;
            tap(&mut a, &mut c, "dialog.1")?;
            assert!(a.editor.is_none() && a.dialog.is_none());
            assert_eq!(a.plans.len(), 3);
        }
    }
    Ok(())
}

#[test]
fn dismissing_before_the_first_drawer_frame_leaves_no_modal_or_animation() -> Result<()> {
    let (_root, mut app, mut ctx) = Sandbox::desktop()?;
    ctx.motion = true;
    for via_escape in [true, false] {
        app.show_editor(&mut ctx, PowerAction::Wake, None);
        ctx.now += 0.04;
        assert!(app.editor.as_ref().unwrap().fraction(ctx.now) > 0.);
        if via_escape {
            key(&mut app, &mut ctx, 27)?;
        } else {
            app.finish_editor(&mut ctx, Intent::Dismiss, false)?;
        }
        assert!(app.editor.is_none() && app.dialog.is_none());
        let hits = test_regions(&spec(ctx.width, ctx.height), &mut app);
        assert!(hits.iter().any(|(id, _)| id == "new"));
        assert!(!hits.iter().any(|(id, _)| id.starts_with("edit.")));
    }
    Ok(())
}

#[test]
fn only_one_close_animation_can_be_in_flight() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    c.motion = true;
    tap(&mut a, &mut c, "new")?;
    c.now += 0.6;
    let hits = test_regions(&spec(c.width, c.height), &mut a);
    assert!(hits.iter().any(|(id, _)| id == "edit.dismiss"));
    tap(&mut a, &mut c, "edit.dismiss")?;
    let mut visible = 1f32;
    for _ in 0..10 {
        c.now += 0.025;
        tap(&mut a, &mut c, "edit.dismiss")?;
        key(&mut a, &mut c, 27)?;
        let editor = a.editor.as_ref().unwrap();
        assert!(editor.is_closing());
        let fraction = editor.fraction(c.now);
        assert!(fraction <= visible);
        visible = fraction;
    }
    assert!(visible < 0.001);
    a.handle(&mut c, Event::Timer(events::CLOSED))?;
    assert!(a.editor.is_none() && a.dialog.is_none());
    Ok(())
}

#[test]
fn edit_persist_toggle_delete_and_undo() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    tap(&mut a, &mut c, "new")?;
    tap(&mut a, &mut c, "edit.action.sleep")?;
    change(&mut a, &mut c, "edit.name", "Test ✓")?;
    tap(&mut a, &mut c, "edit.at.3")?;
    tap(&mut a, &mut c, "edit.save")?;
    assert_eq!(a.plans.len(), 1);
    let plan = a.plans[0].schedule.clone().unwrap();
    assert_eq!(plan.action, PowerAction::Sleep);
    assert_eq!(plan.name, "Test ✓");
    let id = plan.id;
    tap(&mut a, &mut c, &format!("plan.edit.{id}"))?;
    change(&mut a, &mut c, "edit.name", "Updated")?;
    tap(&mut a, &mut c, "edit.save")?;
    assert_eq!(a.scheduler.find(id)?.unwrap().name, "Updated");
    for enabled in [false, true] {
        tap(&mut a, &mut c, &format!("plan.toggle.{id}"))?;
        assert_eq!(a.scheduler.find(id)?.unwrap().enabled, enabled);
    }
    tap(&mut a, &mut c, &format!("plan.delete.{id}"))?;
    tap(&mut a, &mut c, "dialog.1")?;
    assert!(a.scheduler.find(id)?.is_none());
    tap(&mut a, &mut c, "notice.undo")?;
    let mut b = Desktop::new(a.profile.clone(), a.exe.clone())?;
    b.reload_schedules()?;
    assert_eq!(b.plans.len(), 1);
    assert_eq!(b.plans[0].schedule.as_ref().unwrap().id, id);
    Ok(())
}

#[test]
fn following_wake_requires_fresh_per_plan_consent_for_each_forced_retry() -> Result<()> {
    for action in [PowerAction::Shutdown, PowerAction::Restart] {
        for allow in [false, true] {
            let (_root, mut a, mut c) = Sandbox::desktop()?;
            a.scheduler.save(&Schedule {
                action: PowerAction::Wake,
                name: "Wake".into(),
                time: chrono::NaiveTime::from_hms_opt(7, 0, 0).unwrap(),
                recurrence: Recurrence::weekly([1, 2, 3, 4, 5]),
                enabled: true,
                ..Default::default()
            })?;
            a.show_editor(&mut c, action, None);
            change(&mut a, &mut c, "edit.hour", "07")?;
            change(&mut a, &mut c, "edit.minute", "40")?;
            tap(&mut a, &mut c, "edit.days.1")?;
            tap(&mut a, &mut c, "edit.save")?;
            assert!(a.dialog.is_some());
            tap(&mut a, &mut c, if allow { "dialog.2" } else { "dialog.1" })?;
            let plan = a
                .plans
                .iter()
                .filter_map(|e| e.schedule.clone())
                .find(|p| p.action == action)
                .unwrap();
            assert_eq!(plan.locked_retry_for, allow.then_some(action));
            a.show_editor(&mut c, action, Some(&plan));
            tap(&mut a, &mut c, "edit.save")?;
            assert!(a.dialog.is_some());
            tap(&mut a, &mut c, "dialog.1")?;
            assert!(
                a.scheduler
                    .find(plan.id)?
                    .unwrap()
                    .locked_retry_for
                    .is_none()
            );
        }
    }
    Ok(())
}

#[test]
fn discovery_scopes_to_active_about_resets_and_persists_as_opt_in() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    let play = |a: &mut Desktop, c: &mut Context| -> Result<()> {
        for k in [38, 38, 40, 40, 37, 39, 37, 39, 66, 65, 13] {
            key(a, c, k)?;
        }
        Ok(())
    };
    play(&mut a, &mut c)?;
    assert!(!a.settings.space_unlocked);
    tap(&mut a, &mut c, "nav.about")?;
    c.active = false;
    play(&mut a, &mut c)?;
    assert!(!a.discovery.active());
    c.active = true;
    key(&mut a, &mut c, 38)?;
    c.now += 3.5;
    assert!(!a.discovery.in_progress(c.now));
    a.handle(
        &mut c,
        Event::Key(Key {
            code: 38,
            ..Default::default()
        }),
    )?;
    a.handle(
        &mut c,
        Event::Key(Key {
            code: 38,
            repeat: true,
            ..Default::default()
        }),
    )?;
    a.handle(&mut c, Event::KeyUp(38))?;
    key(&mut a, &mut c, 40)?;
    assert!(!a.settings.space_unlocked);
    play(&mut a, &mut c)?;
    assert!(a.discovery.active());
    assert!(Settings::load(&a.profile.data)?.space_unlocked);
    tap(&mut a, &mut c, "space.later")?;
    assert_ne!(a.theme, Theme::Space);
    c.now += 1.;
    play(&mut a, &mut c)?;
    tap(&mut a, &mut c, "space.enable")?;
    assert_eq!(
        Desktop::new(a.profile.clone(), a.exe.clone())?.theme,
        Theme::Space
    );
    Ok(())
}

#[test]
fn studio_stages_changes_supports_undo_and_never_writes_on_discard() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    let path = a.profile.data.join("settings.json");
    let previous = fs::read(&path)?;
    a.open_studio(&mut c);
    let snap = a.studio.as_ref().unwrap().draft.snap_to_grid;
    tap(&mut a, &mut c, "studio.snap")?;
    assert_ne!(a.studio.as_ref().unwrap().draft.snap_to_grid, snap);
    tap(&mut a, &mut c, "studio.undo")?;
    assert!(!a.studio.as_ref().unwrap().dirty());
    tap(&mut a, &mut c, "studio.redo")?;
    assert!(a.studio.as_ref().unwrap().dirty());
    tap(&mut a, &mut c, "studio.cancel")?;
    assert!(a.dialog.is_some());
    tap(&mut a, &mut c, "dialog.1")?;
    assert!(a.studio.is_none());
    assert_eq!(fs::read(&path)?, previous);
    a.open_studio(&mut c);
    tap(&mut a, &mut c, "studio.snap")?;
    tap(&mut a, &mut c, "studio.base.2")?;
    tap(&mut a, &mut c, "studio.save")?;
    let b = Desktop::new(a.profile.clone(), a.exe.clone())?;
    assert_eq!(b.settings.theme, "Custom");
    assert_eq!(b.theme, Theme::Dark);
    assert_ne!(b.custom.snap_to_grid, snap);
    Ok(())
}

fn capture(path: &Path, name: &str, size: (f32, f32), a: &mut Desktop, dpi: u32) -> Result<()> {
    let spec = spec(size.0, size.1);
    let ids = test_regions(&spec, a);
    assert!(!ids.is_empty(), "{name}");
    if std::env::var_os("TT_QA_IMAGES").is_some() {
        let hits: Vec<_> = ids
            .iter()
            .map(|(key, area)| (key, [area.x, area.y, area.w, area.h]))
            .collect();
        fs::write(
            path.join(format!("{name}.regions.json")),
            serde_json::to_vec(&hits)?,
        )?;
    }
    for (id, r) in ids {
        assert!(
            r.x.is_finite() && r.y.is_finite() && r.w > 0. && r.h > 0.,
            "{name} {id} {r:?}"
        );
    }
    render_scaled(&spec, a, &path.join(format!("{name}.bmp")), dpi)
}

#[test]
fn render_pages_at_multiple_sizes_and_dpi_with_real_dwrite_and_d2d() -> Result<()> {
    let (root, mut a, mut c) = Sandbox::desktop()?;
    add_examples(&mut a)?;
    let export = std::env::var_os("TT_QA_IMAGES").map(PathBuf::from);
    let path = export.as_deref().unwrap_or(&root.0);
    fs::create_dir_all(path)?;
    for (name, size, dpi, lang, theme) in [
        ("light", (1200., 800.), 120, "zh-Hans", Theme::Light),
        ("dark", (800., 580.), 144, "de", Theme::Dark),
        ("phone", (420., 480.), 192, "zh-Hans", Theme::Space),
        ("space", (1200., 800.), 96, "en", Theme::Space),
    ] {
        a.lang = Locale::new(lang);
        a.theme = theme;
        a.settings.space_unlocked = true;
        a.settings.theme = match theme {
            Theme::Light => "Light",
            Theme::Dark => "Dark",
            Theme::Space => "Space",
        }
        .into();
        c.width = size.0;
        c.height = size.1;
        for (part, page) in [
            ("home", Page::Home),
            ("upcoming", Page::Upcoming),
            ("past", Page::History),
            ("settings", Page::Settings),
            ("advanced", Page::Advanced),
            ("about", Page::About),
        ] {
            a.navigate(page, c.now);
            capture(path, &format!("{name}-{part}"), size, &mut a, dpi)?;
        }
        a.navigate(Page::Home, c.now);
        tap(&mut a, &mut c, "new")?;
        capture(path, &format!("{name}-editor"), size, &mut a, dpi)?;
        tap(&mut a, &mut c, "edit.repeat.1")?;
        tap(&mut a, &mut c, "edit.calendar")?;
        capture(path, &format!("{name}-date"), size, &mut a, dpi)?;
        key(&mut a, &mut c, 27)?;
        tap(&mut a, &mut c, "edit.dismiss")?;
        capture(path, &format!("{name}-dialog"), size, &mut a, dpi)?;
        tap(&mut a, &mut c, "dialog.1")?;
        a.open_studio(&mut c);
        for (n, tab) in ["studio.tab.0", "studio.tab.1", "studio.tab.2"]
            .into_iter()
            .enumerate()
        {
            tap(&mut a, &mut c, tab)?;
            capture(path, &format!("{name}-studio{n}"), size, &mut a, dpi)?;
        }
        a.exit_studio(&mut c, false)?;
    }
    Ok(())
}

#[test]
fn studio_toolbar_keyboard_and_auto_layout_shortcuts() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.open_studio(&mut c);
    let w = spec(c.width, c.height);
    let _ = test_regions(&w, &mut a);
    key(&mut a, &mut c, 115)?;
    assert!(a.studio.as_ref().unwrap().collapsed);
    c.focused = "studio.grip".into();
    let left = a.studio.as_ref().unwrap().tools.x;
    key(&mut a, &mut c, 39)?;
    assert!(a.studio.as_ref().unwrap().tools.x > left);
    c.focused.clear();
    key(&mut a, &mut c, 115)?;
    if a.studio.as_ref().unwrap().free {
        tap(&mut a, &mut c, "studio.free")?;
    }
    assert!(a.capture_alt_arrows());
    let old = a.studio.as_ref().unwrap().draft.modules.clone();
    a.handle(
        &mut c,
        Event::Key(Key {
            alt: true,
            code: 40,
            ..Default::default()
        }),
    )?;
    assert_ne!(a.studio.as_ref().unwrap().draft.modules, old);
    tap(&mut a, &mut c, "studio.undo")?;
    assert_eq!(a.studio.as_ref().unwrap().draft.modules, old);
    Ok(())
}

#[test]
fn advanced_jumps_follow_card_geometry_and_unsafe_store_does_not_offer_to_erase() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    tap(&mut a, &mut c, "nav.advanced")?;
    for size in [(1200., 800.), (420., 480.)] {
        let w = spec(size.0, size.1);
        a.scroll = Default::default();
        let _ = test_regions(&w, &mut a);
        tap(&mut a, &mut c, "adv.jump.1")?;
        assert!(a.scroll.offset > 0.);
        assert!(
            test_regions(&w, &mut a)
                .iter()
                .any(|(id, _)| id == "adv.presets")
        );
        tap(&mut a, &mut c, "adv.jump.2")?;
        assert!(
            test_regions(&w, &mut a)
                .iter()
                .any(|(id, _)| id == "adv.recording" || id == "adv.record")
                || a.scroll.offset == a.scroll.limit
        );
    }
    for key in ["UnsafeStorage", "AuthorityUnavailable", "sharing violation"] {
        let error = anyhow::anyhow!(key);
        let mapped = advanced::storage_error(&error);
        assert_eq!(mapped, "UnsafeStorage");
        a.advanced.broken = Some(mapped);
        let w = spec(1150., 2130.);
        assert!(
            !test_regions(&w, &mut a)
                .iter()
                .any(|(id, _)| id == "adv.reset")
        );
    }
    Ok(())
}

#[test]
fn active_theme_revision_is_replaced_without_deleting_wallpapers_or_unknown_files() -> Result<()> {
    let (_root, a, _) = Sandbox::desktop()?;
    let data = &a.profile.data;
    let old = data.parent().unwrap();
    let image = old.join("示例 蓝.png");
    fs::write(&image, b"not app-owned")?;
    let mut doc = Custom::default();
    doc.wallpaper.path = Some(old.parent().unwrap().join("NapPilot/示例 蓝.png"));
    let first = doc.save(data)?;
    let (mut reread, invalid) = Custom::read(data, &first);
    assert!(!invalid);
    assert_eq!(reread.wallpaper.path.as_deref(), Some(image.as_path()));
    let stale = data.join(format!(
        "appearance/theme-{}.json",
        first.custom_theme_id.unwrap()
    ));
    let other = data.join("appearance/example.json");
    fs::write(&other, b"personal")?;
    reread.wallpaper.path = None;
    let second = reread.save(data)?;
    assert!(!stale.exists());
    let latest = data.join(format!(
        "appearance/theme-{}.json",
        second.custom_theme_id.as_deref().unwrap()
    ));
    fs::write(&latest, b"{invalid")?;
    assert!(Custom::read(data, &second).1);
    reread.save(data)?;
    assert_eq!(fs::read(&latest)?, b"{invalid");
    assert_eq!(fs::read(&other)?, b"personal");
    assert_eq!(fs::read(&image)?, b"not app-owned");
    Ok(())
}

#[test]
fn strict_callback_parser_rejects_partial_or_ambiguous_commands() {
    use std::ffi::OsString;
    let mut args = vec![
        OsString::from("--run"),
        Uuid::new_v4().simple().to_string().into(),
        "--at".into(),
        "1800000000".into(),
        "--plan".into(),
        "a".repeat(64).into(),
    ];
    assert!(session::parse_trigger(&args).is_ok());
    for i in 0..args.len() {
        assert!(session::parse_trigger(&args[..i]).is_err());
    }
    args.push("--weekly".into());
    assert!(session::parse_trigger(&args).is_ok());
    args.push("--tray".into());
    assert!(session::parse_trigger(&args).is_err());
    args.remove(6);
    assert!(session::parse_trigger(&args).is_err());
}

// Optional interop check against data generated with the published 1.x
// assemblies. Read only the five known files into a new, isolated profile.
#[test]
#[ignore = "requires synthetic v1.0.2 profile in TT_QA_V1"]
fn released_profile_full_round_trip() -> Result<()> {
    let source = PathBuf::from(std::env::var_os("TT_QA_V1").expect("TT_QA_V1"));
    let root = Sandbox(std::env::temp_dir().join(format!("TT 模拟迁移 {}", Uuid::new_v4())));
    let f = ProfileFixture::new(&root.0)?;
    fs::create_dir_all(f.v1().join("appearance"))?;
    let before = Settings::load(&source)?;
    assert!(before.dry_run);
    let id = Uuid::parse_str(before.custom_theme_id.as_deref().unwrap())?;
    let rel = format!("appearance/theme-{}.json", id.simple());
    for file in ["settings.json", "schedules.json", "history.json", &rel] {
        fs::copy(source.join(file), f.v1().join(file))?;
    }
    let v1: Vec<Schedule> = tt_store::read_json(&source.join("schedules.json"))?.unwrap();
    assert_eq!(v1.len(), 4);
    let archive: Vec<tt_scheduler::RunRecord> =
        tt_store::read_json(&source.join("history.json"))?.unwrap();
    let info = f.inspect()?;
    assert!(info.previous_version && info.schedules == 4);
    f.install(true)?;
    let dir = f.v2();
    let imported = Settings::load(dir)?;
    assert_eq!(before, imported);
    assert_eq!(imported.reminder_seconds, 91);
    assert_eq!(imported.idle_threshold_seconds, 213);
    assert!(imported.space_unlocked && imported.use_modern_standby);
    let (profile, bad) = Custom::read(dir, &imported);
    assert!(!bad);
    assert_eq!(profile.modules.len(), 44);
    assert!(
        profile
            .modules
            .iter()
            .find(|s| s.id == "quick.sleep")
            .unwrap()
            .hidden
    );
    assert!(
        profile
            .modules
            .iter()
            .find(|s| s.id == "quick.shutdown")
            .unwrap()
            .group
            .is_some()
    );
    assert_eq!(
        profile
            .modules
            .iter()
            .find(|s| s.id == "clock")
            .unwrap()
            .frame
            .unwrap()
            .width,
        641.
    );
    assert!(!profile.snap_to_grid);
    assert!(
        profile
            .wallpaper
            .path
            .as_ref()
            .unwrap()
            .ends_with("盛夏 蓝.png")
    );
    assert_eq!(profile.wallpaper.blur, 12.);
    assert_eq!(profile.wallpaper.fit, "Fit");
    assert_eq!(resolve_theme(&imported, &profile, false), Theme::Dark);
    let next = profile.save(dir)?;
    f.uninstall(false)?;
    f.install(true)?;
    assert_eq!(Custom::read(dir, &next), (profile, false));
    assert_eq!(
        tt_store::read_json::<Vec<Schedule>>(&dir.join("schedules.json"))?.unwrap(),
        v1
    );
    assert_eq!(
        tt_store::read_json::<Vec<tt_scheduler::RunRecord>>(&dir.join("history.json"))?.unwrap(),
        archive
    );
    assert_eq!(archive.len(), 1);
    let restored = Desktop::new(f.desktop(), root.0.join("TentTimer.exe"))?;
    assert_eq!(restored.lang.code, "zh-Hans");
    assert_eq!(restored.theme, Theme::Dark);
    drop(restored);
    f.uninstall(true)?;
    assert!(!f.inspect()?.present);
    Ok(())
}

#[test]
fn saved_failure_reasons_are_translated_in_the_selected_language() {
    use tt_scheduler::{RunOutcome, RunRecord};
    let mut run = RunRecord {
        id: Uuid::new_v4(),
        schedule_id: Uuid::new_v4(),
        name: String::new(),
        use_action_name: true,
        action: PowerAction::Sleep,
        scheduled_for: None,
        ran_at: chrono::Local::now().fixed_offset(),
        outcome: RunOutcome::Failed,
        detail: None,
        initial_wake_detail: None,
    };
    for &(language, ..) in &LANGUAGES[1..] {
        let l = Locale::new(language);
        for key in [
            "WakeRepairFailed",
            "WakeCheckUnavailable",
            "WakeTooClose",
            "WakePreflightFailed",
            "NoHibernate",
        ] {
            run.action = PowerAction::Sleep;
            run.detail = Some(key.into());
            let label = format::outcome(&l, Some(&run));
            assert!(
                !label.contains(key) && label.contains(l.get(key)),
                "{language}: {label}"
            );
        }
        for (action, key) in [
            (PowerAction::Restart, "LockedRestartFailed"),
            (PowerAction::Shutdown, "LockedShutdownFailed"),
        ] {
            run.action = action;
            for detail in [
                tt_scheduler::LOCKED_REQUEST_DETAIL.to_owned(),
                format!("{key} (1271)"),
            ] {
                run.detail = Some(detail);
                assert!(
                    format::outcome(&l, Some(&run)).contains(l.get(key)),
                    "{language} {key}"
                );
            }
        }
    }
}

#[test]
fn page_and_drawer_hit_bounds_follow_locale_and_viewport() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    add_examples(&mut a)?;
    let check = |view: &mut Desktop, w: &WindowSpec, lang: &str| {
        let hits = test_regions(w, view);
        assert!(!hits.is_empty());
        for (id, b) in &hits {
            assert!(
                b.w > 0.
                    && b.h > 0.
                    && b.x >= -0.01
                    && b.y >= -0.01
                    && b.right() <= w.w + 0.01
                    && b.bottom() <= w.h + 0.01,
                "{lang} {}x{} {:?} {id} {b:?}",
                w.w,
                w.h,
                view.page
            );
        }
        hits
    };
    for &(language, ..) in &LANGUAGES[1..] {
        a.lang = Locale::new(language);
        for (width, height) in [
            (420., 480.),
            (679., 520.),
            (680., 530.),
            (810., 590.),
            (1010., 690.),
            (1200., 800.),
        ] {
            let w = spec(width, height);
            c.width = width;
            c.height = height;
            for page in [
                Page::Settings,
                Page::Advanced,
                Page::About,
                Page::History,
                Page::Upcoming,
                Page::Home,
            ] {
                a.navigate(page, c.now);
                check(&mut a, &w, language);
            }
            tap(&mut a, &mut c, "new")?;
            let hits = check(&mut a, &w, language);
            let target = |point| {
                hits.iter()
                    .rev()
                    .find(|(_, rect)| rect.contains(point))
                    .map(|(id, _)| id.as_str())
            };
            for id in [
                "edit.save",
                "edit.cancel",
                "edit.close",
                "edit.action.Wake",
                "edit.action.Shutdown",
            ] {
                let r = hits
                    .iter()
                    .find(|(key, _)| key == id)
                    .unwrap_or_else(|| panic!("{language}/{width}/{id}"))
                    .1;
                assert_eq!(
                    target(r.center()),
                    Some(id),
                    "{language}/{width}/{id} {r:?}"
                );
            }
            if width > 680. {
                let inset = if a.lang.rtl { width - 20. } else { 20. };
                assert_eq!(target(pt(inset, 115.)), Some("edit.dismiss"));
            }
            key(&mut a, &mut c, 27)?;
            assert!(a.editor.is_none());
        }
    }
    Ok(())
}

#[test]
fn canvas_resize_drag_and_preview_match_the_saved_click_target() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    let w = spec(c.width, c.height);
    a.open_studio(&mut c);
    let locate = |a: &mut Desktop, id: &str| {
        test_regions(&w, a)
            .into_iter()
            .find(|(k, _)| k == id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .1
    };
    let drag = |a: &mut Desktop,
                c: &mut Context,
                id: &str,
                dx: f32,
                dy: f32,
                complete: bool|
     -> Result<()> {
        let from = locate(a, id).center();
        let to = pt(from.x + dx, from.y + dy);
        for phase in [
            DragPhase::Begin,
            DragPhase::Move,
            if complete {
                DragPhase::End
            } else {
                DragPhase::Cancel
            },
        ] {
            a.handle(
                c,
                Event::Drag(
                    id.into(),
                    phase,
                    from,
                    if phase == DragPhase::Begin { from } else { to },
                ),
            )?;
            test_regions(&w, a);
        }
        Ok(())
    };
    let card = "studio.drag.0.quick.wake";
    let saved = locate(&mut a, card);
    if a.studio.as_ref().unwrap().draft.snap_to_grid {
        tap(&mut a, &mut c, "studio.snap")?;
    }
    drag(&mut a, &mut c, "studio.drag.4.quick.wake", -67., 0., true)?;
    let narrowed = locate(&mut a, card);
    assert!(
        (narrowed.w + 67. - saved.w).abs() < 1.,
        "{saved:?} -> {narrowed:?}"
    );
    drag(&mut a, &mut c, card, 39., 0., false)?;
    assert_eq!(locate(&mut a, card), narrowed);
    drag(&mut a, &mut c, card, 39., 0., true)?;
    let moved = locate(&mut a, card);
    assert!((moved.x - 39. - narrowed.x).abs() < 1.0);
    tap(&mut a, &mut c, "studio.undo")?;
    assert_eq!(locate(&mut a, card), narrowed);
    tap(&mut a, &mut c, "studio.redo")?;
    assert_eq!(locate(&mut a, card), moved);
    tap(&mut a, &mut c, "studio.preview")?;
    assert!(
        test_regions(&w, &mut a)
            .iter()
            .all(|(id, _)| !id.starts_with("new."))
    );
    assert_ne!(a.settings.theme, "Custom");
    tap(&mut a, &mut c, "studio.save")?;
    assert_eq!(a.settings.theme, "Custom");
    let live = locate(&mut a, "new.Wake");
    assert!(live.contains(moved.center()) && !live.contains(pt(saved.x + 10., saved.cy())));
    assert!(
        (moved.x - live.x).abs() <= 3.
            && (moved.y - live.y).abs() <= 3.
            && (moved.cx() - live.cx()).abs() < 1.
    );
    let mut fresh = Desktop::new(a.profile.clone(), a.exe.clone())?;
    assert_eq!(locate(&mut fresh, "new.Wake"), live);
    tap(&mut fresh, &mut c, "new.Wake")?;
    assert!(fresh.editor.is_some());
    Ok(())
}

#[test]
fn closing_title_bar_applies_current_field_before_testing_for_changes() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    let w = spec(c.width, c.height);
    tap(&mut a, &mut c, "nav.settings")?;
    c.focused = "number.warning".into();
    change(&mut a, &mut c, "number.warning", "49")?;
    a.handle(&mut c, Event::Close)?;
    assert_eq!(a.settings.reminder_seconds, 49);
    c.focused.clear();
    a.open_studio(&mut c);
    test_regions(&w, &mut a);
    c.focused = "studio.box.2".into();
    change(&mut a, &mut c, "studio.box.2", "710")?;
    a.handle(&mut c, Event::Close)?;
    assert!(a.dialog.is_some() && a.studio.as_ref().is_some_and(|s| s.dirty()));
    Ok(())
}

#[test]
fn menu_tab_enter_follows_highlight_even_after_scroll_and_keyboard_navigation() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    let w = spec(620., 480.);
    let last = LANGUAGES.len() - 1;
    a.settings.language = LANGUAGES[last].0.to_owned();
    a.dropdown(&c, "language");
    let visible = test_regions(&w, &mut a);
    assert!(
        visible
            .iter()
            .any(|(id, _)| id == &format!("menu.item.{last}"))
    );
    key(&mut a, &mut c, 9)?;
    assert_eq!(a.menu.as_ref().unwrap().cursor, 0);
    key(&mut a, &mut c, 40)?;
    key(&mut a, &mut c, 9)?;
    key(&mut a, &mut c, 13)?;
    assert_eq!(a.settings.language, LANGUAGES[2].0);
    assert!(a.menu.is_none());
    a.phone_open = true;
    a.handle(
        &mut c,
        Event::Key(Key {
            code: 75,
            ctrl: true,
            ..Default::default()
        }),
    )?;
    assert!(!a.phone_open);
    Ok(())
}

#[test]
fn deleted_preset_must_be_unbound_or_replaced_before_saving() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    tap(&mut a, &mut c, "new")?;
    a.editor.as_mut().unwrap().draft.preset = Some(Uuid::new_v4());
    tap(&mut a, &mut c, "edit.save")?;
    assert_eq!(a.editor.as_ref().unwrap().error, a.t("Adv.Missing"));
    assert!(a.plans.is_empty());
    a.editor.as_mut().unwrap().draft.preset = None;
    tap(&mut a, &mut c, "edit.save")?;
    assert_eq!(a.plans.len(), 1);
    Ok(())
}

#[test]
fn compact_status_icons_and_number_controls_match_all_hit_regions() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.navigate(Page::Settings, c.now);
    for language in ["zh-Hans", "en", "ar"] {
        a.lang = Locale::new(language);
        for (width, height) in [(420., 480.), (1200., 1000.)] {
            let w = spec(width, height);
            let hits = test_regions(&w, &mut a);
            let icons = test_icons(&w, &mut a);
            let locate = |name: &str| hits.iter().find(|(k, _)| k == name).map(|(_, r)| *r);
            let centred = |area: Rect, key: &str| {
                assert!(
                    icons.iter().any(|(name, b)| {
                        name == key
                            && (b.cx() - area.cx()).abs() < 0.01
                            && (b.cy() - area.cy()).abs() < 0.01
                    }),
                    "{language}: {key} {area:?}"
                );
            };
            if width < 500. {
                for (id, icon) in [("dry.info", "Info"), ("wake.info", "Warning")] {
                    let area = locate(id).unwrap_or_else(|| panic!("missing {id} for {language}"));
                    assert_eq!((area.w, area.h), (36., 36.));
                    centred(area, icon);
                }
            } else {
                let value = locate("number.warning").unwrap();
                let up = locate("number.warning.up").unwrap();
                let down = locate("number.warning.down").unwrap();
                centred(up, "Up");
                centred(down, "Down");
                assert_eq!(up.w, down.w);
                let touches = |a: Rect, b: Rect| a.right() == b.x || b.right() == a.x;
                assert!(touches(value, up) && touches(up, down));
                let ids = hits.iter().filter(|(id, _)| id == "wake.info").count();
                assert!(ids <= 1);
            }
        }
    }
    tap(&mut a, &mut c, "settings.wake.info")?;
    assert!(a.dialog.is_some());
    Ok(())
}

#[test]
fn default_wake_drawer_fits_all_weekday_presets_and_adjacent_time_buttons() -> Result<()> {
    let (_root, mut desktop, mut ctx) = Sandbox::desktop()?;
    let window = spec(1200., 800.);
    tap(&mut desktop, &mut ctx, "new")?;
    for lang in ["zh-Hans", "en"] {
        desktop.lang = Locale::new(lang);
        for mode in [
            "edit.action.Wake",
            "edit.action.Restart",
            "edit.action.Sleep",
            "edit.action.Shutdown",
        ] {
            tap(&mut desktop, &mut ctx, mode)?;
            let items = test_regions(&window, &mut desktop);
            let find = |id: &str| items.iter().find(|(key, _)| key == id).unwrap().1;
            for i in 0..4 {
                let item = find(&format!("edit.days.{i}"));
                assert_eq!(item.h, 31., "{lang} {mode} {item:?}");
                assert!(item.bottom() < find("edit.save").y);
            }
            assert!(!items.iter().any(|(s, _)| s == "editor.scroll"));
            for id in ["edit.hour", "edit.minute"] {
                let field = find(id);
                let top = find(&format!("{id}.up"));
                let bottom = find(&format!("{id}.down"));
                assert_eq!(top.x, field.right());
                assert_eq!(bottom.x, top.x);
                assert_eq!(top.bottom(), bottom.y);
            }
        }
    }
    Ok(())
}

#[test]
fn about_upgrades_fill_gaps_without_reordering_personalized_modules() {
    let default = Custom::default();
    let mut legacy = default.clone();
    legacy.modules.retain(|m| m.id != "about.project");
    let recovered = legacy.clone().normalized();
    assert!(!recovered.changed(Page::About));
    assert_eq!(recovered, default);

    let position = legacy
        .modules
        .iter()
        .position(|s| s.id == "about.guide")
        .unwrap();
    legacy.modules[position].hidden = true;
    let hidden = legacy.clone().normalized();
    assert!(hidden.changed(Page::About));
    assert!(
        hidden.modules[hidden
            .modules
            .iter()
            .position(|s| s.id == "about.guide")
            .unwrap()]
        .hidden
    );
    assert_eq!(
        hidden.slots(Page::About).last().unwrap().id,
        "about.project"
    );

    let mut moved = legacy;
    moved.modules[position].hidden = false;
    moved.modules[position].page = Page::Home;
    let fixed = moved.normalized();
    assert_eq!(
        fixed
            .modules
            .iter()
            .filter(|s| s.id == "about.guide")
            .count(),
        1
    );
    assert_eq!(
        fixed.modules[fixed
            .modules
            .iter()
            .position(|s| s.id == "about.guide")
            .unwrap()]
        .page,
        Page::Home
    );
    assert_eq!(fixed.clone().normalized(), fixed);
}

#[test]
fn painted_compact_warning_and_info_stay_centered_at_rest_and_on_hover() -> Result<()> {
    // Use the actual Direct2D raster. A centred hit target does not guarantee
    // that a background painted with a separate width is itself centred.
    let (sandbox, mut app, _) = Sandbox::desktop()?;
    let spec = spec(420., 480.);
    let file = sandbox.0.join("badges.bmp");
    for lang in ["zh-Hans", "ar"] {
        app.lang = Locale::new(lang);
        let hits = test_regions(&spec, &mut app);
        for dpi in [96, 120, 144, 168, 192, 240] {
            let scale = dpi as f32 / 96.;
            for hover in ["", "wake.info", "dry.info"] {
                render_hovered(&spec, &mut app, &file, dpi, hover)?;
                let bitmap = fs::read(&file)?;
                if dpi == 144
                    && lang == "zh-Hans"
                    && let Some(parent) = std::env::var_os("TT_QA_IMAGES")
                {
                    let directory = PathBuf::from(parent).join("badges");
                    fs::create_dir_all(&directory)?;
                    fs::write(directory.join(format!("badge-{hover}.bmp")), &bitmap)?;
                }
                let width = (spec.w * scale).round() as usize;
                for badge in ["dry.info", "wake.info"] {
                    let area = hits.iter().find(|(id, _)| id == badge).unwrap().1;
                    let cx = area.cx() * scale;
                    let cy = area.cy() * scale;
                    let radius = (area.w / 2. + 3.) * scale;
                    // The light-theme surface is white, the circular fill is
                    // light amber and the vector glyph is dark amber.
                    let bounds = |channel: usize, maximum: u8| {
                        let mut x0 = width;
                        let mut y0 = width;
                        let mut x1 = 0;
                        let mut y1 = 0;
                        for y in (cy - radius).floor() as usize..(cy + radius).ceil() as usize {
                            for x in (cx - radius).floor() as usize..(cx + radius).ceil() as usize {
                                if bitmap[54 + (y * width + x) * 4 + channel] < maximum {
                                    x0 = x0.min(x);
                                    y0 = y0.min(y);
                                    x1 = x1.max(x + 1);
                                    y1 = y1.max(y + 1);
                                }
                            }
                        }
                        assert!(x0 < x1 && y0 < y1, "{badge} not painted");
                        r(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32)
                    };
                    // Check that hover actually changes only its own fill.
                    // This pixel lies inside the disc and outside the glyph.
                    let offset = cy as usize * width + (cx - 13. * scale) as usize;
                    let red = bitmap[54 + offset * 4 + 2];
                    assert_eq!(red < 250, badge == hover, "{lang} {dpi} {hover} {badge}");
                    let fill = bounds(0, 240);
                    let glyph = bounds(1, 160);
                    let stamp = format!("{badge} {lang} {dpi} {hover} {fill:?} {glyph:?}");
                    assert!(
                        (fill.w - area.w * scale).abs() <= 1.
                            && (fill.h - area.h * scale).abs() <= 1.,
                        "{stamp}"
                    );
                    assert!(
                        (fill.cx() - cx).abs() <= 0.5 && (fill.cy() - cy).abs() <= 0.5,
                        "{stamp}"
                    );
                    assert!(
                        (glyph.cx() - fill.cx()).abs() <= 0.5
                            && (glyph.cy() - fill.cy()).abs() <= 1.,
                        "{stamp}"
                    );
                }
            }
        }
    }
    Ok(())
}
