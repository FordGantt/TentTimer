//! Real Windows file and shell transactions. The default run uses a private
//! in-memory registry. The explicit integration run repeats the scenarios with
//! a new volatile HKCU test branch as its root, never the OS registration keys.
use crate::{
    engine::{Choices, Operation, Outcome, Profile, Request, Snapshot, perform},
    files::{Directory, same},
    package::{APP_NAME, Installed, MARKER, Package, SETUP_NAME},
    registry::{APPROVED, ARP, LOGIN, RUN, Registry, Sandbox, Value},
    shell::{Apartment, LINK, Locations, Previous, login_path, read_link},
};
use anyhow::{Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

struct Lab {
    sandbox: Sandbox,
    locations: Locations,
    root: PathBuf,
    _desktop: Directory,
    _start: Directory,
    _temp: Directory,
    _base: Directory,
    _com: Apartment,
}
impl Lab {
    fn new() -> Result<Self> {
        let com = Apartment::enter()?;
        let stage = crate::test_area();
        let base = stage.join(format!("tt-s-{}", Uuid::new_v4().simple()));
        let locations = Locations {
            local: base.join("local"),
            roaming: base.join("roaming"),
            desktop: base.join("Desktop"),
            start: base.join("Start"),
            temp: base.join("Temp"),
        };
        let root = base.join("中文 空格");
        Ok(Self {
            sandbox: Sandbox::new()?,
            _base: Directory::create(&base)?,
            _desktop: Directory::create(&locations.desktop)?,
            _start: Directory::create(&locations.start)?,
            _temp: Directory::create(&locations.temp)?,
            locations,
            root,
            _com: com,
        })
    }
    fn store(&self) -> Registry {
        self.sandbox.registry()
    }
    fn state(&self) -> Result<Snapshot> {
        Snapshot::read(
            self.store(),
            self.locations.clone(),
            &self.locations.temp.join("Setup.exe"),
            Profile::default(),
        )
    }
    fn run(&self, package: &Package, operation: Operation, fail: bool) -> Result<Outcome> {
        let snapshot = self.state()?;
        let mut last = 0;
        let mut invoked = false;
        let result = perform(
            self.store(),
            &snapshot,
            package,
            &Request {
                root: self.root.clone(),
                action: operation,
                automatic: false,
            },
            &mut |percent, _| {
                assert!(percent > last);
                last = percent;
            },
            |action, exe| {
                assert_eq!(action, operation);
                assert!(same(exe, &self.root.join(APP_NAME)));
                assert_eq!(exe.try_exists()?, action.installing());
                assert_eq!(
                    self.store().string(ARP, "DisplayName")?.is_some(),
                    action.installing()
                );
                invoked = true;
                if fail {
                    bail!("simulated lifecycle conflict");
                }
                Ok(())
            },
        );
        if result.is_ok() {
            assert!(invoked);
            assert_eq!(last, 100);
        }
        result
    }
    fn clean(&self, package: &Package) -> Result<()> {
        self.run(package, Operation::Keep, false)?;
        ensure!(self.store().fields()?.is_empty());
        Ok(())
    }
}

fn full() -> Operation {
    Operation::Install(Choices {
        desktop: true,
        start: true,
        login: true,
        launch: false,
        import: true,
    })
}

/// All bytes are read back after an actual install transaction. The registry
/// is in memory, the lifecycle callback is inert, and no installed image runs.
/// Only the randomized, Cargo-owned lab is writable. See scripts/rust/package.ps1 -VerifyInstallation.
#[test]
#[ignore = "requires the exact packaged installation and portable candidates"]
fn measure_installed_size() -> Result<()> {
    use crate::{
        files::digest,
        package::{FILES, VERSION},
    };
    use std::collections::BTreeMap;

    assert!(!crate::registry::VOLATILE_TEST.get());
    let package = Package::candidate()?;
    let lab = Lab::new()?;
    let installation = lab.run(&package, full(), false)?;
    ensure!(
        installation.warnings.is_empty(),
        "{:?}",
        installation.warnings
    );
    let installed = Installed::find(lab.store())?.expect("missing installation record");
    assert_eq!(installed.manifest, package.manifest(&lab.root));
    let mut sizes = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for (name, bytes) in FILES.into_iter().zip(package.bytes()) {
        let path = lab.root.join(name);
        let deployed = fs::read(&path)?;
        ensure!(deployed == bytes, "Deployed content mismatch for {name}");
        sizes.insert(name, deployed.len());
        hashes.insert(name, digest(&deployed));
    }
    let fixed: usize = sizes.values().sum();
    let marker = fs::read(lab.root.join(MARKER))?;
    sizes.insert(MARKER, marker.len());
    hashes.insert(MARKER, digest(&marker));
    assert_eq!(fs::read_dir(&lab.root)?.count(), sizes.len());
    let total: usize = sizes.values().sum();
    let kib = total.div_ceil(1024) as u32;
    assert_eq!(
        installed.registration.get("EstimatedSize"),
        Some(&Value::number(kib))
    );
    let report = serde_json::json!({
        "version": VERSION,
        "files": sizes,
        "sha256": hashes,
        "fixedPayloadBytes": fixed,
        "installDirectoryBytes": total,
        "estimatedSizeKiB": kib,
        "installPathUtf16Units": lab.root.to_string_lossy().encode_utf16().count(),
        "installPathJsonBytes": serde_json::to_vec(&lab.root)?.len(),
        "desktopShortcutBytes": fs::metadata(lab.locations.desktop.join(LINK))?.len(),
        "startMenuShortcutBytes": fs::metadata(lab.locations.start.join(LINK))?.len(),
    });
    // Simulate the scheduling service rejecting removal after the real
    // files, links and private registrations have already been staged.
    let startup = lab.store().read(RUN, LOGIN)?;
    let desktop = fs::read(lab.locations.desktop.join(LINK))?;
    let menu = fs::read(lab.locations.start.join(LINK))?;
    for operation in [Operation::Keep, Operation::Purge] {
        let conflict = lab
            .run(&package, operation, true)
            .err()
            .expect("missing lifecycle fault");
        ensure!(
            conflict.to_string().contains("simulated lifecycle"),
            "{conflict:#}"
        );
        assert_eq!(lab.store().fields()?, installed.registration);
        assert_eq!(lab.store().read(RUN, LOGIN)?, startup);
        assert_eq!(fs::read(lab.locations.desktop.join(LINK))?, desktop);
        assert_eq!(fs::read(lab.locations.start.join(LINK))?, menu);
        assert_eq!(fs::read_dir(&lab.root)?.count(), sizes.len());
        for (name, expected) in &hashes {
            assert_eq!(&digest(&fs::read(lab.root.join(name))?), expected);
        }
    }
    lab.clean(&package)?;
    assert!(!lab.root.try_exists()?);
    assert!(!lab.locations.desktop.join(LINK).try_exists()?);
    assert!(!lab.locations.start.join(LINK).try_exists()?);
    println!("TT_INSTALL_MEASURE={report}");
    Ok(())
}

#[test]
#[ignore = "requires write access to a unique, volatile HKCU test branch"]
fn native_volatile_registry_round_trip() -> Result<()> {
    crate::registry::VOLATILE_TEST.set(true);
    install_upgrade_keep_reinstall_purge_with_guarded_rollback()?;
    automatic_upgrade_is_installed_only_and_preserves_user_shell_settings()?;
    preserve_foreign_links_login_files_and_untrusted_manifest()?;
    disabled_startup_is_preserved_and_an_external_change_is_not_rolled_back()?;
    crate::registry::VOLATILE_TEST.set(false);
    Ok(())
}

#[test]
fn automatic_upgrade_is_installed_only_and_preserves_user_shell_settings() -> Result<()> {
    let lab = Lab::new()?;
    let first = Package::fixture("original");
    let next = Package::fixture("new");
    let store = lab.store();
    let request = Request {
        root: lab.root.clone(),
        action: Operation::Install(Choices {
            desktop: false,
            start: false,
            login: false,
            launch: false,
            import: false,
        }),
        automatic: true,
    };
    let apply = |snapshot: &Snapshot, req: &Request| {
        perform(store, snapshot, &next, req, &mut |_, _| {}, |_, _| Ok(()))
    };
    assert!(apply(&lab.state()?, &request).is_err());
    assert!(!lab.root.try_exists()?);

    lab.run(&first, full(), false)?;
    let state = lab.state()?;
    for action in [Operation::Keep, Operation::Purge] {
        let removal = Request {
            root: lab.root.clone(),
            action,
            automatic: true,
        };
        assert!(apply(&state, &removal).is_err());
    }
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, first.app);
    let desktop = fs::read(lab.locations.desktop.join(LINK))?;
    let start = fs::read(lab.locations.start.join(LINK))?;
    let prior = store.read(RUN, LOGIN)?;
    let disabled = Value::disabled_sample();
    let mut tx = store.transaction()?;
    tx.put(APPROVED, LOGIN, None, Some(&disabled))?;
    tx.commit(false)?;
    assert!(apply(&state, &request)?.warnings.is_empty());
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, next.app);
    assert_eq!(fs::read(lab.locations.desktop.join(LINK))?, desktop);
    assert_eq!(fs::read(lab.locations.start.join(LINK))?, start);
    assert_eq!(store.read(RUN, LOGIN)?, prior);
    assert_eq!(store.read(APPROVED, LOGIN)?, Some(disabled));
    assert!(!lab.state()?.defaults().login);
    lab.clean(&next)
}

#[test]
fn install_upgrade_keep_reinstall_purge_with_guarded_rollback() -> Result<()> {
    let lab = Lab::new()?;
    let first = Package::fixture("first");
    let second = Package::fixture("second");
    let store = lab.store();
    // Failure after the registry and links have changed rolls back *all* of them.
    let failure = lab.run(&first, full(), true).err().unwrap();
    ensure!(
        failure.to_string().contains("simulated lifecycle"),
        "{failure:#}"
    );
    assert!(!lab.root.try_exists()?);
    assert!(store.fields()?.is_empty() && store.read(RUN, LOGIN)?.is_none());
    assert!(!lab.locations.desktop.join(LINK).try_exists()?);
    let outcome = lab.run(&first, full(), false)?;
    assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, first.app);
    assert_eq!(fs::read(lab.root.join(SETUP_NAME))?, first.setup);
    let original = store.fields()?;
    let original_marker = fs::read(lab.root.join(MARKER))?;
    let target = lab.root.join(APP_NAME);
    for folder in [&lab.locations.desktop, &lab.locations.start] {
        assert!(same(&read_link(&fs::read(folder.join(LINK))?)?, &target));
    }
    assert_eq!(
        login_path(&store.string(RUN, LOGIN)?.unwrap()),
        Some(target)
    );
    assert!(lab.state()?.defaults().login);
    assert!(lab.run(&second, full(), true).is_err());
    assert_eq!(store.fields()?, original);
    assert_eq!(fs::read(lab.root.join(MARKER))?, original_marker);
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, first.app);
    lab.run(&second, full(), false)?;
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, second.app);
    assert!(lab.run(&first, Operation::Keep, false).is_err());
    assert!(lab.run(&second, Operation::Purge, true).is_err());
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, second.app);
    assert!(lab.locations.desktop.join(LINK).try_exists()?);
    lab.clean(&second)?;
    assert!(!lab.root.try_exists()?);
    assert!(store.read(RUN, LOGIN)?.is_none());
    assert!(!lab.locations.start.join(LINK).try_exists()?);
    lab.run(&second, full(), false)?;
    let outcome = lab.run(&second, Operation::Purge, false)?;
    assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
    assert!(!lab.root.try_exists()? && store.fields()?.is_empty());
    Ok(())
}

#[test]
fn preserve_foreign_links_login_files_and_untrusted_manifest() -> Result<()> {
    let lab = Lab::new()?;
    let package = Package::fixture("fixture");
    let store = lab.store();
    lab._desktop.create_new(LINK, b"personal shortcut")?;
    let foreign = Value::sz(r#""C:\Other\Program.exe" --tray"#);
    let mut setup = store.transaction()?;
    setup.put(RUN, LOGIN, None, Some(&foreign))?;
    setup.commit(false)?;
    let outcome = lab.run(&package, full(), false)?;
    assert!(outcome.warnings.len() >= 2);
    let marker = lab.root.join(MARKER);
    let original = fs::read(&marker)?;
    fs::write(&marker, b"{}")?;
    assert!(Installed::find(store).is_err());
    assert!(lab.run(&package, Operation::Purge, false).is_err());
    fs::write(&marker, original)?;
    let note = lab.root.join("我的计划.txt");
    fs::write(&note, b"original")?;
    let old_doc = lab.root.join("LICENSE.txt");
    fs::write(&old_doc, b"changed by user")?;
    let copy = old_doc.with_file_name(format!("LICENSE.txt.v{}.bak", env!("CARGO_PKG_VERSION")));
    fs::write(&copy, b"an earlier backup")?;
    assert!(lab.run(&package, full(), false).is_err());
    assert_eq!(fs::read(&copy)?, b"an earlier backup");
    assert_eq!(fs::read(&old_doc)?, b"changed by user");
    fs::remove_file(&copy)?;
    assert!(lab.run(&package, full(), true).is_err());
    assert!(!copy.try_exists()?);
    assert_eq!(fs::read(&old_doc)?, b"changed by user");
    lab.run(&package, full(), false)?;
    assert_eq!(fs::read(&copy)?, b"changed by user");
    assert_eq!(fs::read(&old_doc)?, package.license);
    fs::write(&old_doc, b"edited after upgrade")?;
    lab.clean(&package)?;
    assert_eq!(fs::read(&old_doc)?, b"edited after upgrade");
    assert_eq!(fs::read(&copy)?, b"changed by user");
    fs::remove_file(&copy)?;
    assert_eq!(fs::read(&note)?, b"original");
    assert_eq!(store.read(RUN, LOGIN)?, Some(foreign));
    assert_eq!(
        fs::read(lab.locations.desktop.join(LINK))?,
        b"personal shortcut"
    );
    fs::remove_file(note)?;
    fs::remove_file(old_doc)?;
    fs::remove_dir(&lab.root)?;
    lab._desktop.file(LINK, true)?.unwrap().delete()?;
    Ok(())
}

#[test]
fn setup_reports_and_preserves_unverified_legacy_login_even_during_a_name_collision() -> Result<()>
{
    use crate::registry::TITLE;
    let package = Package::fixture("unknown-login");
    for (old, collision) in [
        (Value::number(7), false),
        (Value::sz("unrecognized"), true),
        (Value::sz(r#""D:\Missing\TentTimer.exe" --tray"#), false),
    ] {
        let lab = Lab::new()?;
        let store = lab.store();
        let approval = Value::disabled_sample();
        let other = collision.then(|| Value::sz("other program"));
        let mut stage = store.transaction()?;
        stage.put(RUN, TITLE, None, Some(&old))?;
        stage.put(APPROVED, TITLE, None, Some(&approval))?;
        stage.put(RUN, LOGIN, None, other.as_ref())?;
        stage.commit(false)?;
        let defaults = lab.state()?.defaults();
        assert!(!defaults.login);
        let report = lab.run(&package, Operation::Install(defaults), false)?;
        assert!(
            report
                .warnings
                .iter()
                .any(|item| item.contains("旧版登录项"))
        );
        lab.clean(&package)?;
        assert_eq!(store.read(RUN, TITLE)?, Some(old));
        assert_eq!(store.read(APPROVED, TITLE)?, Some(approval));
        assert_eq!(store.read(RUN, LOGIN)?, other);
    }
    Ok(())
}

#[test]
fn disabled_startup_is_preserved_and_an_external_change_is_not_rolled_back() -> Result<()> {
    let lab = Lab::new()?;
    let package = Package::fixture("fixture");
    let store = lab.store();
    lab.run(&package, full(), false)?;
    let mut tx = store.transaction()?;
    tx.put(APPROVED, LOGIN, None, Some(&Value::disabled_sample()))?;
    tx.commit(false)?;
    let options = lab.state()?.defaults();
    assert!(!options.login);
    lab.run(&package, Operation::Install(options), false)?;
    assert!(store.read(APPROVED, LOGIN)?.unwrap().disabled());
    assert!(store.read(RUN, LOGIN)?.is_some());
    lab.run(&package, full(), false)?;
    assert!(store.read(APPROVED, LOGIN)?.is_none());
    let state = lab.state()?;
    let prior = store.read(RUN, LOGIN)?;
    let foreign = Value::sz("external command");
    let mut tx = store.transaction()?;
    tx.put(RUN, LOGIN, prior.as_ref(), Some(&foreign))?;
    tx.commit(false)?;
    let result = perform(
        store,
        &state,
        &package,
        &Request {
            root: lab.root.clone(),
            action: Operation::Keep,
            automatic: false,
        },
        &mut |_, _| {},
        |_, _| panic!("unexpected lifecycle call"),
    );
    assert!(result.is_err());
    assert_eq!(store.read(RUN, LOGIN)?, Some(foreign));
    assert_eq!(fs::read(lab.root.join(APP_NAME))?, package.app);
    lab.clean(&package)?;
    Ok(())
}

#[test]
fn clean_path_preflight_and_previous_layout_recognition() -> Result<()> {
    let lab = Lab::new()?;
    let state = lab.state()?;
    assert!(state.probe(&lab.root, 1, true)? > 1);
    assert!(!lab.root.try_exists()?);
    assert!(state.probe(&lab.root, u64::MAX, false).is_err());
    assert!(
        state
            .probe(&lab.locations.roaming.join(r"TentTimer\v2"), 1, false)
            .is_err()
    );
    assert!(state.probe(Path::new(r"C:\"), 1, false).is_err());
    assert!(state.probe(&lab.root.join("%TEMP%"), 1, false).is_err());
    let old = Directory::create(&lab.root)?;
    old.create_new(APP_NAME, b"old app")?;
    old.create_new("TentTimer.portable", b"TentTimer portable v2\n")?;
    assert!(Previous::detect(&lab.root).unwrap().label.contains("便携"));
    let mut prior = lab.state()?;
    prior.previous.push(Previous::detect(&lab.root).unwrap());
    assert!(!prior.prior_target(&lab.root.join(APP_NAME)));
    assert!(state.probe(&lab.root, 1, false).is_err());
    old.file("TentTimer.portable", true)?.unwrap().delete()?;
    let current = Directory::create(&lab.root.join("current"))?;
    current.create_new(APP_NAME, b"legacy")?;
    current.create_new("sq.version",b"<metadata>\n<id>TentTimer</id>\n<mainExe>TentTimer.exe</mainExe>\n<authors>FordGantt</authors>\n</metadata>")?;
    old.create_new("Update.exe", b"updater")?;
    assert!(Previous::detect(&lab.root).unwrap().label.contains("安装"));
    // No registration, shortcut or known old path: the directory itself
    // is still a Velopack tree and may be removed by its uninstaller.
    assert!(
        state
            .probe(&lab.root.join(r"unused\new"), 1, false)
            .is_err()
    );
    prior.previous.push(Previous::detect(&lab.root).unwrap());
    assert!(
        prior
            .probe(&lab.root.join(r"CURRENT\new"), 1, false)
            .is_err()
    );
    assert!(
        prior
            .probe(&lab.root.join(r"packages\new"), 1, false)
            .is_err()
    );
    assert!(prior.probe(&lab.root.join("unrelated"), 1, false).is_err());
    old.create_new(".portable", b"")?;
    assert!(Previous::detect(&lab.root).unwrap().label.contains("便携"));
    for name in [APP_NAME, "sq.version"] {
        current.file(name, true)?.unwrap().delete()?;
    }
    for name in [APP_NAME, "Update.exe", ".portable"] {
        old.file(name, true)?.unwrap().delete()?;
    }
    Ok(())
}

/// A new Run value name protects the v2 copy when Velopack invokes the v1
/// uninstall callback after a successful transfer. Only the fixture can write.
#[test]
#[ignore = "needs TT_SETUP_TEST_FILES with an archived v1 PE and Velopack structure"]
fn v1_shell_handoff_and_cleanup_dont_clobber_v2() -> Result<()> {
    use crate::{
        registry::{OLD_ARP, TITLE},
        shell::make_link,
    };
    let source = PathBuf::from(
        std::env::var_os("TT_SETUP_TEST_FILES")
            .ok_or_else(|| anyhow::anyhow!("Missing isolated v1 archive"))?,
    )
    .join("legacy-copy");
    let old = source.join(r"Resources\current\TentTimer.exe");
    ensure!(tt_updates::is_legacy_login(&old));
    let command = Value::sz(&format!("\"{}\" --tray", old.display()));
    let location = Value::sz(&source.to_string_lossy());
    let package = Package::fixture("handoff");
    for disabled in [false, true] {
        let lab = Lab::new()?;
        let store = lab.store();
        let approval = disabled.then(Value::disabled_sample);
        let mut stage = store.transaction()?;
        stage.put(OLD_ARP, "InstallLocation", None, Some(&location))?;
        stage.put(RUN, TITLE, None, Some(&command))?;
        stage.put(APPROVED, TITLE, None, approval.as_ref())?;
        stage.commit(false)?;
        let prior = make_link(&old)?;
        lab._desktop.create_new(LINK, &prior)?;
        lab._start.create_new(LINK, &prior)?;
        let snapshot = lab.state()?;
        let defaults = snapshot.defaults();
        assert!(defaults.start && defaults.desktop && defaults.login != disabled);
        assert!(snapshot.probe(&source.join("v2"), 1, false).is_err());
        let install = Operation::Install(defaults);
        assert!(lab.run(&package, install, true).is_err());
        assert_eq!(store.read(RUN, TITLE)?.as_ref(), Some(&command));
        assert_eq!(store.read(APPROVED, TITLE)?, approval);
        assert!(store.read(RUN, LOGIN)?.is_none());
        assert!(store.read(APPROVED, LOGIN)?.is_none());
        assert_eq!(fs::read(lab.locations.desktop.join(LINK))?, prior);
        let outcome = lab.run(&package, install, false)?;
        ensure!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
        assert!(store.read(RUN, TITLE)?.is_none() && store.read(APPROVED, TITLE)?.is_none());
        // The legacy registry entry is the v1 uninstaller's responsibility.
        assert_eq!(
            store.read(OLD_ARP, "InstallLocation")?.as_ref(),
            Some(&location)
        );
        let mut v1 = store.transaction()?;
        v1.put(OLD_ARP, "InstallLocation", Some(&location), None)?;
        v1.put(RUN, TITLE, None, None)?;
        v1.put(APPROVED, TITLE, None, None)?;
        v1.commit(false)?;
        let expected = lab.root.join(APP_NAME);
        assert!(lab.state()?.installed.is_some());
        assert_eq!(store.read(APPROVED, LOGIN)?, approval);
        assert_eq!(
            login_path(&store.string(RUN, LOGIN)?.unwrap()).as_ref(),
            Some(&expected)
        );
        for dir in [&lab.locations.desktop, &lab.locations.start] {
            assert_eq!(read_link(&fs::read(dir.join(LINK))?)?, expected);
        }
        lab.clean(&package)?;
        assert!(store.read(RUN, LOGIN)?.is_none() && store.read(APPROVED, LOGIN)?.is_none());
        assert!(tt_updates::is_legacy_login(&old));
    }

    // Reappearance of a previous host must not undo a later v2 opt-out.
    let lab = Lab::new()?;
    let store = lab.store();
    let mut stage = store.transaction()?;
    stage.put(RUN, TITLE, None, Some(&command))?;
    stage.commit(false)?;
    let mut restored = lab.state()?;
    restored.profile.present = true;
    assert!(!restored.defaults().login);
    lab.run(&package, Operation::Install(restored.defaults()), false)?;
    assert!(store.read(RUN, LOGIN)?.is_none() && store.read(RUN, TITLE)?.is_none());
    let mut stale = store.transaction()?;
    stale.put(RUN, TITLE, None, Some(&command))?;
    stale.commit(false)?;
    let repair = lab.state()?.defaults();
    assert!(!repair.login);
    lab.run(&package, Operation::Install(repair), false)?;
    assert!(store.read(RUN, LOGIN)?.is_none() && store.read(RUN, TITLE)?.is_none());
    lab.clean(&package)
}
