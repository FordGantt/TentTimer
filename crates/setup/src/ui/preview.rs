//! Explicit opt-in visual QA. The windows stay hidden. Only synthetic profile
//! data and an isolated registry backend are used. The callback discards
//! native task operations. No installed program or real schedule starts.
use super::*;
use crate::{
    engine::Profile,
    registry::Sandbox,
    shell::{Apartment, Locations},
};
use std::path::Path;
use std::{fs, rc::Rc};
use tt_lifecycle::isolated_test::ProfileFixture;
use uuid::Uuid;

pub(super) struct Driver {
    sandbox: Rc<Sandbox>,
    profile: Rc<ProfileFixture>,
    pub(super) allow_purge: bool,
}
impl Driver {
    pub(super) fn run(
        &self,
        state: &Snapshot,
        package: &Package,
        request: &Request,
        progress: &mut crate::engine::Progress<'_>,
    ) -> Result<Outcome> {
        crate::engine::perform(
            self.sandbox.registry(),
            state,
            package,
            request,
            progress,
            |action, _| match action {
                Operation::Install(options) => self.profile.install(options.import),
                Operation::Keep => self.profile.uninstall(false),
                Operation::Purge => self.profile.uninstall(true),
            },
        )
    }
}

// Verify real Win32 client bounds, text metrics and pointer targets. The
// license, summary and path controls scroll by design.
fn verify_control(child: HWND, dc: HDC, dpi: i32, name: &str) -> Result<()> {
    unsafe {
        let id = GetDlgCtrlID(child) as u32;
        if matches!(id, FOLDER | pages::LICENSE_TEXT | pages::SUMMARY) {
            return Ok(());
        }
        let mut rect = RECT::default();
        GetClientRect(child, &mut rect)?;
        let button = matches!(id, NEXT | CANCEL | BACK | BROWSE | NOTICE);
        let option = matches!(
            id,
            ACCEPT | DESKTOP | START | LOGIN | LAUNCH | IMPORT | KEEP | PURGE
        );
        let pad = if option {
            GetSystemMetricsForDpi(SM_CXMENUCHECK, GetDpiForWindow(child)) + 6
        } else if button {
            12 * dpi / 96
        } else {
            0
        };
        let available = rect.right - pad;
        let height = rect.bottom;
        rect.right = available;
        let mut text: Vec<u16> = control_text(child).encode_utf16().collect();
        let font = SendMessageW(child, WM_GETFONT, None, None);
        let previous = SelectObject(dc, HGDIOBJ(font.0 as _));
        let flags = DT_CALCRECT
            | DT_NOPREFIX
            | if button || option {
                DT_SINGLELINE
            } else {
                DT_WORDBREAK
            };
        DrawTextW(dc, &mut text, &mut rect, flags);
        let _ = SelectObject(dc, previous);
        ensure!(
            rect.bottom <= height && rect.right <= available,
            "{name} control {id} needs {}x{}, available {available}x{height}",
            rect.right,
            rect.bottom
        );
    }
    Ok(())
}

fn capture(window: &Window, out: &Directory, name: &str) -> Result<()> {
    let handler = window._state.borrow();
    let (width, height) = (handler.theme.px(WIDTH), handler.theme.px(HEIGHT));
    let dpi = handler.theme.dpi;
    let children: Vec<_> = handler.controls.iter().map(|c| c.window).collect();
    drop(handler);
    unsafe {
        let source = GetDC(Some(window.hwnd));
        let memory = CreateCompatibleDC(Some(source));
        let bitmap = CreateCompatibleBitmap(source, width, height);
        let old = SelectObject(memory, bitmap.into());
        window._state.borrow().print(memory);
        let mut bounds = Vec::<RECT>::new();
        for child in children {
            let mut rect = RECT::default();
            GetWindowRect(child, &mut rect)?;
            let mut origin = POINT {
                x: rect.left,
                y: rect.top,
            };
            let _ = ScreenToClient(window.hwnd, &mut origin);
            assert!(origin.x >= 0 && origin.y >= 0);
            assert!(
                origin.x + rect.right - rect.left <= width + 1
                    && origin.y + rect.bottom - rect.top <= height + 1
            );
            ensure!(
                bounds.iter().all(|r| r.right <= rect.left
                    || rect.right <= r.left
                    || r.bottom <= rect.top
                    || rect.bottom <= r.top),
                "{name}: control overlapping another hit target"
            );
            bounds.push(rect);
            verify_control(child, memory, dpi, name)?;
            let saved = SaveDC(memory);
            let _ = SetViewportOrgEx(memory, origin.x, origin.y, None);
            SendMessageW(
                child,
                WM_PRINT,
                Some(WPARAM(memory.0 as usize)),
                Some(LPARAM(
                    (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
                )),
            );
            let _ = RestoreDC(memory, saved);
        }
        let _ = SelectObject(memory, old);
        if !matches!(dpi, 96 | 144) && !name.ends_with("-Path.bmp") {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            ReleaseDC(Some(window.hwnd), source);
            return Ok(());
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: width,
                biHeight: height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let count = (width * height * 4) as usize;
        let mut data = vec![0u8; 54 + count];
        let lines = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(data[54..].as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(Some(window.hwnd), source);
        ensure!(lines == height, "incomplete hidden window print");
        data[..2].copy_from_slice(b"BM");
        for (offset, value) in [
            (2, (54 + count) as u32),
            (10, 54),
            (14, 40),
            (18, width as u32),
            (22, height as u32),
            (26, 0x200001),
            (34, count as u32),
        ] {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        out.create_new(name, &data)?;
    }
    Ok(())
}

fn test_window(root: &Path, remove: bool, update: bool) -> Result<Window> {
    let sandbox = Sandbox::new()?;
    let paths = Locations {
        local: root.join("模拟账户"),
        roaming: root.join("Roaming"),
        desktop: root.to_owned(),
        start: root.to_owned(),
        temp: root.to_owned(),
    };
    let summary = Profile {
        present: true,
        previous_version: !update,
        schedules: 12,
        presets: 3,
    };
    let mut state = Snapshot::read(sandbox.registry(), paths, &root.join("Test.exe"), summary)?;
    let mut package = Package::fixture("visual");
    package.notice = include_bytes!("../../../../NOTICE").to_vec();
    let destination = root.join("中文 安装路径");
    if update {
        let manifest = package.manifest(&destination);
        state.installed = Some(crate::package::Installed {
            registration: manifest.registration(&serde_json::to_vec(&manifest)?, 1),
            manifest,
        });
    }
    let view = Window::create(Arc::new(state), Arc::new(package), remove)?;
    let mut wizard = view._state.borrow_mut();
    wizard.folder = destination.to_string_lossy().into_owned();
    wizard.percent = 65;
    wizard.status = "更新当前账户的 Windows 注册信息".into();
    drop(wizard);
    Ok(view)
}

#[test]
#[ignore = "manual visual QA on a Windows desktop, renders offscreen"]
fn native_hidden_pages() -> Result<()> {
    let _com = Apartment::enter()?;
    let mut dir =
        Directory::create(&crate::test_area().join(format!("ui-{}", Uuid::new_v4().simple())))?;
    println!("preview directory {}", dir.path.display());
    for (dpi, width, height) in [
        (96, 800, 550),
        (120, 1024, 600),
        (144, 1366, 720),
        (168, 1920, 1020),
        (192, 3840, 2050),
    ] {
        let area = RECT {
            left: -width,
            right: 0,
            top: -height,
            bottom: 0,
        };
        let (scale, w, h) = window_size(dpi, area)?;
        ensure!(
            scale <= dpi && w <= width && h <= height,
            "wizard exceeds work area at {dpi} DPI"
        );
    }
    for mode in ["setup", "update", "uninstall"] {
        let removing = mode == "uninstall";
        let view = test_window(&dir.path, removing, mode == "update")?;
        let sequence = view._state.borrow().sequence();
        for dpi in [72, 96, 120, 144, 168, 192] {
            let mut outer = RECT::default();
            let mut client = RECT::default();
            unsafe {
                GetWindowRect(view.hwnd, &mut outer)?;
                GetClientRect(view.hwnd, &mut client)?;
                SetWindowPos(
                    view.hwnd,
                    None,
                    0,
                    0,
                    (WIDTH * dpi + 48) / 96 + outer.right - outer.left - client.right,
                    (HEIGHT * dpi + 48) / 96 + outer.bottom - outer.top - client.bottom,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE,
                )?;
                GetClientRect(view.hwnd, &mut client)?;
            }
            ensure!(
                client.right >= (WIDTH * dpi + 48) / 96
                    && client.bottom >= (HEIGHT * dpi + 48) / 96,
                "{dpi} DPI: truncated client area"
            );
            for &page in sequence {
                {
                    let mut wizard = view._state.borrow_mut();
                    wizard.clear();
                    wizard.theme = Theme::new(dpi, wizard.theme.icon);
                    wizard.page = page;
                    wizard.purge = false;
                    wizard.render(view.hwnd)?;
                }
                if page == Page::Path {
                    let style = unsafe { GetWindowLongW(control(view.hwnd, FOLDER)?, GWL_STYLE) };
                    let repair = mode == "update";
                    assert_eq!((style & ES_READONLY) != 0, repair);
                    assert_eq!(control(view.hwnd, BROWSE).is_err(), repair);
                    assert!(unsafe { IsWindowEnabled(control(view.hwnd, NEXT)?) }.as_bool());
                }
                if page == Page::License {
                    assert!(!unsafe { IsWindowEnabled(control(view.hwnd, NEXT)?) }.as_bool());
                    click(&view, NOTICE)?;
                    let expected = include_str!("../../../../NOTICE")
                        .trim_start_matches('\u{feff}')
                        .replace("\r\n", "\n")
                        .replace('\n', "\r\n");
                    let actual = control_text(control(view.hwnd, pages::LICENSE_TEXT)?);
                    ensure!(
                        expected == actual,
                        "Notice read-back failed ({} / {} UTF-8 bytes)",
                        actual.len(),
                        expected.len()
                    );
                    println!(
                        "Full NOTICE displayed at {dpi} DPI ({} bytes after CRLF normalization)",
                        actual.len()
                    );
                    capture(&view, &dir, &format!("{mode}-{dpi}-Notice.bmp"))?;
                    click(&view, NOTICE)?;
                }
                if page == Page::Remove {
                    assert!(checked(view.hwnd, KEEP)?);
                    assert!(!checked(view.hwnd, PURGE)?);
                }
                capture(&view, &dir, &format!("{mode}-{dpi}-{page:?}.bmp"))?;
                if removing && matches!(page, Page::Remove | Page::Confirm) {
                    {
                        let mut wizard = view._state.borrow_mut();
                        wizard.purge = true;
                        wizard.render(view.hwnd)?;
                    }
                    capture(&view, &dir, &format!("{mode}-{dpi}-{page:?}-purge.bmp"))?;
                }
            }
        }
    }
    dir.retain();
    Ok(())
}

fn click(view: &Window, id: u32) -> Result<()> {
    let handle = control(view.hwnd, id)?;
    ensure!(
        unsafe { IsWindowEnabled(handle) }.as_bool(),
        "button {id} disabled"
    );
    unsafe {
        SendMessageW(handle, BM_CLICK, None, None);
    }
    Ok(())
}

fn drain_job(view: &Window) -> Result<()> {
    let mut wizard = view._state.borrow_mut();
    assert_eq!(wizard.page, Page::Progress);
    for _ in 0..20 {
        wizard.timer(view.hwnd, TIMER_JOB)?;
        if wizard.page == Page::Done {
            ensure!(wizard.warnings.is_empty(), "{:?}", wizard.warnings);
            assert_eq!(wizard.percent, 100);
            return Ok(());
        }
    }
    anyhow::bail!("wizard failed to complete")
}

struct WizardLab {
    package: Arc<Package>,
    profile: Rc<ProfileFixture>,
    registry: Rc<Sandbox>,
    locations: Locations,
    installation: PathBuf,
}
impl WizardLab {
    fn view(&self, removing: bool) -> Result<Window> {
        let state = Snapshot::read(
            self.registry.registry(),
            self.locations.clone(),
            &self.locations.temp.join("test.exe"),
            self.profile.inspect()?,
        )?;
        let package = if removing && self.package.setup.starts_with(b"MZ") {
            Arc::new(Package::load_uninstaller(
                &self.installation.join(crate::package::SETUP_NAME),
            )?)
        } else {
            self.package.clone()
        };
        if removing {
            state.validate_uninstall(&package)?;
        }
        let view = Window::create(Arc::new(state), package, removing)?;
        view._state.borrow_mut().test_driver = Some(Driver {
            sandbox: self.registry.clone(),
            profile: self.profile.clone(),
            allow_purge: false,
        });
        Ok(view)
    }
    fn install(&self, expect_import: bool, select_import: bool) -> Result<()> {
        let view = self.view(false)?;
        assert_eq!(view._state.borrow().page, Page::Welcome);
        click(&view, NEXT)?;
        assert_eq!(view._state.borrow().page, Page::License);
        assert!(!unsafe { IsWindowEnabled(control(view.hwnd, NEXT)?) }.as_bool());
        click(&view, ACCEPT)?;
        click(&view, NEXT)?;
        assert_eq!(view._state.borrow().page, Page::Path);
        if self.installation == self.locations.default_path() {
            assert_eq!(view._state.borrow().root(), self.installation);
        } else {
            let path = self.installation.to_string_lossy();
            set_text(view.hwnd, FOLDER, &path)?;
        }
        view._state.borrow_mut().timer(view.hwnd, TIMER_PATH)?;
        assert_eq!(view._state.borrow().root(), self.installation);
        click(&view, NEXT)?;
        assert_eq!(view._state.borrow().page, Page::Options);
        assert!(
            checked(view.hwnd, DESKTOP)?
                && checked(view.hwnd, START)?
                && checked(view.hwnd, LAUNCH)?
        );
        assert!(!checked(view.hwnd, LOGIN)?);
        // Login and uninstall registration live below the same private
        // sandbox key. No production Run/StartupApproved key is opened.
        click(&view, LOGIN)?;
        click(&view, LAUNCH)?;
        if expect_import {
            assert!(checked(view.hwnd, IMPORT)?);
            if !select_import {
                click(&view, IMPORT)?;
            }
        } else {
            assert!(control(view.hwnd, IMPORT).is_err());
        }
        click(&view, NEXT)?;
        assert_eq!(view._state.borrow().page, Page::Confirm);
        click(&view, BACK)?;
        assert!(!checked(view.hwnd, LAUNCH)?);
        click(&view, NEXT)?;
        click(&view, NEXT)?;
        drain_job(&view)?;
        assert!(!checked(view.hwnd, LAUNCH)?);
        for (name, bytes) in crate::package::FILES.into_iter().zip(self.package.bytes()) {
            assert_eq!(
                crate::files::digest(&fs::read(self.installation.join(name))?),
                crate::files::digest(bytes)
            );
        }
        for folder in [&self.locations.desktop, &self.locations.start] {
            let shortcut = folder.join("TentTimer.lnk");
            ensure!(shortcut.is_file());
            let link = crate::shell::read_link(&fs::read(&shortcut)?)?;
            assert!(crate::files::same(
                &link,
                &self.installation.join("TentTimer.exe")
            ));
        }
        let login = tt_updates::StartupState::read(self.registry.registry())?;
        assert_eq!(login.path(), Some(self.installation.join("TentTimer.exe")));
        Ok(())
    }
    fn uninstall(&self, purge: bool) -> Result<()> {
        let view = self.view(true)?;
        assert!(checked(view.hwnd, KEEP)? && !checked(view.hwnd, PURGE)?);
        if purge {
            click(&view, PURGE)?;
        }
        click(&view, NEXT)?;
        assert_eq!(view._state.borrow().page, Page::Confirm);
        if purge {
            assert!(view._state.borrow().destructive());
            click(&view, NEXT)?;
            assert_eq!(view._state.borrow().page, Page::Confirm);
            assert!(self.profile.inspect()?.present);
            view._state
                .borrow_mut()
                .test_driver
                .as_mut()
                .unwrap()
                .allow_purge = true;
        }
        click(&view, NEXT)?;
        drain_job(&view)?;
        assert!(!self.installation.try_exists()?);
        assert!(!self.locations.desktop.join("TentTimer.lnk").try_exists()?);
        assert!(!self.locations.start.join("TentTimer.lnk").try_exists()?);
        assert!(!tt_updates::StartupState::read(self.registry.registry())?.present());
        assert!(self.registry.registry().fields()?.is_empty());
        Ok(())
    }
}

#[test]
#[ignore = "native hidden wizard with an isolated volatile registration and a fresh profile fixture"]
fn drive_native_install_import_keep_reinstall_then_confirm_purge() -> Result<()> {
    crate::registry::VOLATILE_TEST.set(true);
    let result = drive_wizard(Arc::new(Package::fixture("wizard-fixture")));
    crate::registry::VOLATILE_TEST.set(false);
    result
}

#[test]
#[ignore = "requires the packaged installer and portable archive; private directories and in-memory registration only"]
fn candidate_install_import_keep_reinstall_then_confirm_purge() -> Result<()> {
    assert!(!crate::registry::VOLATILE_TEST.get());
    drive_wizard(Arc::new(Package::candidate()?))
}

#[test]
#[ignore = "runs the actual paired release files with a unique, volatile HKCU subtree and redirected locations"]
fn volatile_candidate_install_import_keep_reinstall_then_confirm_purge() -> Result<()> {
    let package = Arc::new(Package::candidate()?);
    crate::registry::VOLATILE_TEST.set(true);
    let result = drive_wizard(package);
    crate::registry::VOLATILE_TEST.set(false);
    result
}

fn verify_schedule_floor(
    profile: &ProfileFixture,
    before: chrono::DateTime<chrono::Utc>,
    restored: bool,
) -> Result<()> {
    let barrier: serde_json::Value =
        serde_json::from_slice(&fs::read(profile.v2().join("activation.json"))?)?;
    let floor = chrono::DateTime::parse_from_rfc3339(barrier["NotBefore"].as_str().unwrap())?;
    let grace = if restored {
        chrono::TimeDelta::minutes(2)
    } else {
        chrono::TimeDelta::zero()
    };
    let activated = floor - grace;
    assert!(activated >= before && activated <= chrono::Utc::now());
    Ok(())
}

fn drive_wizard(package: Arc<Package>) -> Result<()> {
    let _com = Apartment::enter()?;
    for import in [true, false] {
        let dir = Directory::create(
            &crate::test_area().join(format!("wizard-{}", Uuid::new_v4().simple())),
        )?;
        let desktop = Directory::create(&dir.path.join("Desktop"))?;
        let start = Directory::create(&dir.path.join("Start"))?;
        let fixture = dir.path.join("Profile");
        let profile = Rc::new(ProfileFixture::new(&fixture)?);
        let locations = Locations {
            local: fixture.join("local"),
            roaming: fixture.join("roaming"),
            desktop: desktop.path.clone(),
            start: start.path.clone(),
            temp: dir.path.clone(),
        };
        let installation = if import {
            dir.path.join("安装 位置")
        } else {
            locations.default_path()
        };
        let lab = WizardLab {
            package: package.clone(),
            profile: profile.clone(),
            registry: Rc::new(Sandbox::new()?),
            locations,
            installation,
        };
        fs::create_dir_all(profile.v1())?;
        let original=br#"{"Language":"zh-Hans","Theme":"Space","SpaceUnlocked":true,"DryRun":true,"PrivatePreference":42}"#;
        fs::write(profile.v1().join("settings.json"), original)?;
        let plan = tt_scheduler::Schedule {
            action: tt_scheduler::PowerAction::Wake,
            enabled: true,
            ..Default::default()
        };
        let plans = serde_json::to_vec(std::slice::from_ref(&plan))?;
        fs::write(profile.v1().join("schedules.json"), &plans)?;
        fs::write(profile.v1().join("history.json"), b"[]")?;
        fs::write(profile.v1().join("personal.txt"), b"keep this")?;
        let before = chrono::Utc::now();
        lab.install(true, import)?;
        verify_schedule_floor(&profile, before, import)?;
        let imported = profile.inspect()?;
        assert!(imported.present && !imported.previous_version);
        assert_eq!(imported.schedules, usize::from(import));
        assert_eq!(fs::read(profile.v1().join("settings.json"))?, original);
        let archive = profile.v1().join(format!(
            "schedules.pre-v2-{}.json",
            crate::files::digest(&plans)
        ));
        assert_eq!(fs::read(&archive)?, plans);
        let paused: Vec<tt_scheduler::Schedule> =
            serde_json::from_slice(&fs::read(profile.v1().join("schedules.json"))?)?;
        assert_eq!(paused.len(), 1);
        assert!(!paused[0].enabled && paused[0].id == plan.id);
        if import {
            let active: Vec<tt_scheduler::Schedule> =
                serde_json::from_slice(&fs::read(profile.v2().join("schedules.json"))?)?;
            assert_eq!(active.as_slice(), std::slice::from_ref(&plan));
        }
        let settings = fs::read(profile.v2().join("settings.json"))?;
        let saved: serde_json::Value = serde_json::from_slice(&settings)?;
        if import {
            assert_eq!(saved["Theme"], "Space");
            assert_eq!(saved["PrivatePreference"], 42);
            assert_eq!(saved["DryRun"], true);
        } else {
            assert!(saved["PrivatePreference"].is_null());
        }
        fs::write(profile.v2().join("original.png"), b"personal original")?;
        fs::create_dir_all(profile.cache().join("updates"))?;
        fs::write(
            profile
                .cache()
                .join("updates")
                .join("TentTimer-v9.1.2-Setup-x64.exe"),
            b"fixture",
        )?;
        lab.uninstall(false)?;
        assert_eq!(fs::read(profile.v2().join("settings.json"))?, settings);
        assert!(profile.v2().join("detached.state").is_file());
        let before = chrono::Utc::now();
        lab.install(false, false)?;
        verify_schedule_floor(&profile, before, import)?;
        assert!(!profile.v2().join("detached.state").try_exists()?);
        assert_eq!(fs::read(profile.v2().join("settings.json"))?, settings);
        assert_eq!(profile.inspect()?.schedules, usize::from(import));
        assert_eq!(fs::read(&archive)?, plans);
        lab.uninstall(true)?;
        assert!(!archive.try_exists()?);
        assert!(!profile.inspect()?.present);
        for root in [profile.v1(), profile.v2()] {
            assert!(!root.join("settings.json").try_exists()?);
            assert!(!root.join("schedules.json").try_exists()?);
        }
        assert_eq!(fs::read(profile.v1().join("personal.txt"))?, b"keep this");
        assert_eq!(
            fs::read(profile.v2().join("original.png"))?,
            b"personal original"
        );
        assert!(
            !profile
                .cache()
                .join("updates")
                .join("TentTimer-v9.1.2-Setup-x64.exe")
                .try_exists()?
        );
        fs::remove_file(profile.v1().join("personal.txt"))?;
        fs::remove_file(profile.v2().join("original.png"))?;
        // After purge, the same installer must create an entirely fresh profile.
        let before = chrono::Utc::now();
        lab.install(false, false)?;
        verify_schedule_floor(&profile, before, false)?;
        assert_eq!(profile.inspect()?.schedules, 0);
        let fresh: serde_json::Value =
            serde_json::from_slice(&fs::read(profile.v2().join("settings.json"))?)?;
        assert!(fresh["PrivatePreference"].is_null());
        lab.uninstall(true)?;
        for candidate in [
            fixture.join("local").join("TentTimer-v2"),
            fixture.join("local").join("Programs"),
            fixture.join("roaming").join("TentTimer"),
            fixture.join("local"),
            fixture.join("roaming"),
            fixture.clone(),
        ] {
            if candidate.try_exists()? {
                fs::remove_dir(candidate)?;
            }
        }
    }
    Ok(())
}
