use super::*;
use crate::tests::{Sandbox, key, spec, tap};

fn regions(a: &mut Desktop) -> Vec<String> {
    test_regions(&spec(1200., 800.), a)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

fn framed_settings() -> Custom {
    let mut profile = Custom::default();
    let i = find(&profile, "theme").unwrap();
    profile.modules[i].frame = Some(theme::BoxFrame::new(r(36., 12., 362., 250.), 740.));
    profile.normalized()
}

#[test]
fn legacy_placement_is_per_page_and_undo_restores_it() {
    let mut profile = framed_settings();
    let clock = find(&profile, "clock").unwrap();
    profile.modules[clock].span = 2;
    let mut studio = Studio::new(profile.clone(), Page::Home);
    assert!(!studio.free);
    studio.set_page(Page::Settings);
    assert!(studio.free);
    studio.swap_mode(&Board::default());
    assert!(!studio.free && studio.dirty());
    studio.undo();
    assert!(studio.free);
    assert_eq!(studio.draft, profile);
    studio.redo();
    assert!(!studio.free);
    studio.set_page(Page::Home);
    assert!(!studio.free);
    studio.reset_layout();
    assert!(studio.free);
    studio.undo();
    assert!(!studio.free);
}

#[test]
fn hiding_a_framed_tile_and_restoring_it_preserves_geometry() {
    let profile = framed_settings();
    let frame = profile.modules[find(&profile, "theme").unwrap()].frame;
    assert!(frame.is_some());
    let mut studio = Studio::new(profile, Page::Home);
    studio.set_page(Page::Settings);
    studio.select("theme");
    studio.hide();
    studio.restore("theme");
    let slot = &studio.draft.modules[find(&studio.draft, "theme").unwrap()];
    assert!(!slot.hidden);
    assert_eq!(slot.frame, frame);
}

#[test]
fn mixed_group_does_not_offer_or_accept_a_partial_move() {
    let mut profile = Custom::default();
    insert(
        &mut profile,
        "language",
        Page::Home,
        Some(("clock", true, true)),
    );
    let mut studio = Studio::new(profile.normalized(), Page::Home);
    let language = &studio.draft.modules[find(&studio.draft, "language").unwrap()];
    assert!(language.module().can_place(Page::History));
    assert!(!can_move(&studio.draft, language, Page::History));
    studio.set_page(Page::History);
    studio.restore("language");
    assert!(!studio.dirty());
    studio.set_page(Page::Settings);
    studio.restore("language");
    assert!(studio.dirty());
    for id in ["clock", "language"] {
        let slot = &studio.draft.modules[find(&studio.draft, id).unwrap()];
        assert_eq!(slot.page, Page::Settings);
        assert!(slot.group.is_some());
    }
}

#[test]
fn preview_locks_layout_and_escape_restores_tools() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.settings.theme = "Space".into();
    a.open_studio(&mut c);
    assert_eq!(a.studio.as_ref().unwrap().draft.base_theme, "Dark");
    assert!(
        regions(&mut a)
            .iter()
            .any(|id| id.starts_with("studio.drag."))
    );
    tap(&mut a, &mut c, "studio.preview")?;
    assert!(a.studio.as_ref().unwrap().collapsed);
    tap(&mut a, &mut c, "studio.collapse")?;
    let locked = regions(&mut a);
    assert!(!locked.iter().any(|id| id.starts_with("studio.drag.")
        || id == "studio.free"
        || id.starts_with("studio.box.")));
    for command in [
        "studio.hide",
        "studio.snap",
        "studio.free",
        "studio.span.0",
        "studio.reset",
    ] {
        a.studio_click(&mut c, command)?;
    }
    a.studio_text("studio.box.2", "100".into());
    a.finish_studio_field(&mut c, "studio.box.2")?;
    assert!(!a.studio.as_ref().unwrap().dirty());
    key(&mut a, &mut c, 27)?;
    let s = a.studio.as_ref().unwrap();
    assert!(s.editing_layout() && !s.collapsed && s.free);
    tap(&mut a, &mut c, "studio.more")?;
    assert!(!regions(&mut a).iter().any(|id| id == "studio.only"));
    Ok(())
}

#[test]
fn missing_wallpaper_cannot_hide_layout_and_reselecting_can_retry() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.open_studio(&mut c);
    let path = a.profile.data.join("studio.png");
    std::fs::write(
        &path,
        include_bytes!("../../../../assets/icons/tenttimer.png"),
    )?;
    a.replace_wallpaper(&c, path.clone())?;
    let revision = a.wallpaper_revision;
    tap(&mut a, &mut c, "studio.only")?;
    assert!(a.studio.as_ref().unwrap().wallpaper_only);
    a.studio_wallpaper_failed();
    let s = a.studio.as_ref().unwrap();
    assert!(!s.wallpaper_only && !s.has_wallpaper());
    a.replace_wallpaper(&c, path.clone())?;
    assert!(a.studio.as_ref().unwrap().has_wallpaper());
    assert_ne!(a.wallpaper_revision, revision);
    std::fs::remove_file(path)?;
    assert!(a.studio_click(&mut c, "studio.only").is_err());
    assert!(a.studio.as_ref().unwrap().editing_layout());
    Ok(())
}

#[test]
fn returning_to_drag_origin_does_not_install_preview_or_add_a_library_tile() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.open_studio(&mut c);
    let id = "studio.drag.4.quick.wake";
    let start = test_regions(&spec(c.width, c.height), &mut a)
        .into_iter()
        .find(|(k, _)| k == id)
        .unwrap()
        .1
        .center();
    a.studio_drag(&c, id, DragPhase::Begin, start, start)?;
    a.studio_drag(&c, id, DragPhase::Move, start, pt(start.x - 67., start.y))?;
    assert!(a.studio.as_ref().unwrap().dirty());
    regions(&mut a);
    a.studio_drag(&c, id, DragPhase::End, start, start)?;
    let s = a.studio.as_ref().unwrap();
    assert!(!s.dirty() && !s.can_undo());
    let id = "studio.library.language";
    let start = s.bounds.center();
    let to = a.board.viewport.center();
    a.studio_drag(&c, id, DragPhase::Begin, start, start)?;
    a.studio_drag(&c, id, DragPhase::Move, start, to)?;
    a.studio_drag(&c, id, DragPhase::End, start, start)?;
    let s = a.studio.as_ref().unwrap();
    assert!(!s.dirty() && !s.can_undo() && s.library_drag.is_none());
    a.studio_drag(&c, id, DragPhase::Begin, start, start)?;
    a.studio_drag(&c, id, DragPhase::End, start, start)?;
    let s = a.studio.as_mut().unwrap();
    assert!(s.dirty() && s.can_undo());
    s.undo();
    assert!(!s.dirty() && !s.can_undo());
    Ok(())
}

#[test]
fn blocked_motion_does_not_mark_a_profile_dirty() {
    let mut studio = Studio::new(Custom::default(), Page::Home);
    let board = canvas::arrange(&studio.draft, Page::Home, r(0., 0., 840., 640.), |_, _| 50.);
    studio.nudge(&board, 0, false);
    studio.edit_box(&board, r(0., 0., 1040., 50.));
    assert!(!studio.dirty() && !studio.can_undo());
}

#[test]
fn automatic_width_offers_only_the_supported_group_sizes() -> Result<()> {
    let (_root, mut a, mut c) = Sandbox::desktop()?;
    a.open_studio(&mut c);
    let s = a.studio.as_mut().unwrap();
    s.change(|p| insert(p, "schedules", Page::Home, Some(("clock", true, true))));
    s.select("clock");
    s.swap_mode(&Board::default());
    assert_eq!(
        regions(&mut a)
            .iter()
            .filter(|id| id.starts_with("studio.span."))
            .count(),
        2
    );
    tap(&mut a, &mut c, "studio.span.0")?;
    let draft = &a.studio.as_ref().unwrap().draft;
    for id in ["clock", "schedules"] {
        assert_eq!(draft.modules[find(draft, id).unwrap()].span, 2);
    }
    a.studio_page(Page::Navigation);
    tap(&mut a, &mut c, "studio.free")?;
    assert!(
        !regions(&mut a)
            .iter()
            .any(|id| id.starts_with("studio.span."))
    );
    Ok(())
}
