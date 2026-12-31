use super::*;
use crate::fixtures::*;
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};

/// DPAPI uses only freshly generated data. Credentials and ACL decisions are
/// simulated here so these tests never read, create or delete personal grants.
#[derive(Default)]
struct FixtureProtection {
    grants: Mutex<HashMap<String, Digest32>>,
    unsafe_path: AtomicBool,
    unavailable: AtomicBool,
    no_decryption: AtomicBool,
    no_commit: AtomicBool,
    interrupt: AtomicBool,
}

impl Protection for FixtureProtection {
    fn pin(&self, path: &Path, create: bool) -> Result<Vec<File>> {
        ensure!(!self.unsafe_path.load(SeqCst), "UnsafeStorage");
        if create {
            fs::create_dir_all(path.parent().unwrap())?;
        }
        Ok(vec![])
    }
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>> {
        crate::native::vault::WindowsProtection.protect(plain)
    }
    fn unprotect(&self, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        ensure!(!self.no_decryption.load(SeqCst), "AuthorityUnavailable");
        crate::native::vault::WindowsProtection.unprotect(bytes)
    }
    fn read(&self, profile: &str) -> Result<Option<Digest32>> {
        ensure!(!self.unavailable.load(SeqCst), "AuthorityUnavailable");
        Ok(self.grants.lock().unwrap().get(profile).copied())
    }
    fn commit(&self, profile: &str, digest: Digest32) -> Result<()> {
        ensure!(!self.unavailable.load(SeqCst), "AuthorityUnavailable");
        ensure!(!self.no_commit.load(SeqCst), "AuthorityUnavailable");
        self.grants
            .lock()
            .unwrap()
            .insert(profile.to_owned(), digest);
        ensure!(!self.interrupt.load(SeqCst), "Interrupted");
        Ok(())
    }
    fn remove(&self, profile: &str) -> Result<()> {
        self.grants.lock().unwrap().remove(profile);
        Ok(())
    }
}

impl AutomationStore {
    pub(crate) fn with_test_authority(dir: &Path) -> Self {
        Self::at(dir, Arc::new(FixtureProtection::default()))
    }
}

struct TestStore {
    root: Fixture,
    protection: Arc<FixtureProtection>,
    store: AutomationStore,
}

impl TestStore {
    fn new() -> Self {
        let root = Fixture::new();
        let protection = Arc::new(FixtureProtection::default());
        let store = AutomationStore::at(root.as_ref(), protection.clone());
        Self {
            root,
            protection,
            store,
        }
    }
    fn other(&self) -> AutomationStore {
        AutomationStore::at(&self.root.0.join("v2"), self.protection.clone())
    }
}

#[test]
fn no_implicit_approval_and_no_plaintext() {
    let fixture = TestStore::new();
    let s = &fixture.store;
    assert_eq!(s.load().unwrap(), AutomationConfig::default());
    assert!(!s.exists());
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 0);
    let mut config = sample();
    let saved = s.save(&config).unwrap();
    assert_eq!(s.load().unwrap(), saved);
    assert!(!String::from_utf8_lossy(&fs::read(s.file()).unwrap()).contains("private-sample"));
    assert_eq!(s.save(&config).unwrap_err().to_string(), "Changed");
    config = saved;
    config.options.wake_enabled = false;
    let next = s.save(&config).unwrap();
    assert_eq!(
        next.options,
        AutomationOptions {
            unlock_timeout_seconds: 95,
            ..Default::default()
        }
    );
    assert_eq!(s.load().unwrap(), next);
}

#[test]
fn live_grants_require_fresh_approval_and_all_bytes_without_repeated_decryption() -> Result<()> {
    let fixture = TestStore::new();
    let s = &fixture.store;
    let saved = s.save(&sample())?;
    let require = |c: &AutomationConfig| c.options.wake_enabled && c.presets == saved.presets;
    assert!(s.grant(Uuid::nil(), require).is_err());
    assert!(s.grant(Uuid::new_v4(), require).is_err());
    assert!(s.grant(saved.revision, |_| false).is_err());
    let live = s.grant(saved.revision, require)?;
    fixture.protection.no_decryption.store(true, SeqCst);
    assert!(s.grant(saved.revision, require).is_err());
    assert!(s.verify(&live));
    for flag in [
        &fixture.protection.unavailable,
        &fixture.protection.unsafe_path,
    ] {
        flag.store(true, SeqCst);
        assert!(!s.verify(&live));
        flag.store(false, SeqCst);
        assert!(s.verify(&live));
    }
    let old = fs::read(s.file())?;
    let original_stamp = fs::metadata(s.file())?.modified()?;
    // Identical lengths and timestamps cannot hide a changed encrypted byte.
    for i in [0, old.len() / 2, old.len() - 1] {
        let mut altered = old.clone();
        altered[i] ^= 1;
        fs::write(s.file(), &altered)?;
        OpenOptions::new()
            .write(true)
            .open(s.file())?
            .set_modified(original_stamp)?;
        assert!(!s.verify(&live));
    }
    fs::remove_file(s.file())?;
    assert!(!s.verify(&live));
    fs::write(s.file(), &old)?;
    fixture.protection.no_decryption.store(false, SeqCst);
    let mut updated = saved.clone();
    updated.options.record_enabled = false;
    let next = s.save(&updated)?;
    assert!(!s.verify(&live));
    let new_grant = s.grant(next.revision, |_| true)?;
    assert!(s.verify(&new_grant));
    fs::write(s.file(), &old)?;
    assert!(!s.verify(&live));
    assert!(!s.verify(&new_grant));
    fixture.protection.grants.lock().unwrap().clear();
    assert!(!s.verify(&live));
    let draft = s.inspect()?;
    assert!(s.grant(draft.revision, |_| true).is_err());
    Ok(())
}

#[test]
fn live_grant_rechecks_bytes_in_every_block() -> Result<()> {
    let fixture = TestStore::new();
    let s = &fixture.store;
    let mut config = sample();
    let mut step = launch();
    step.arguments = "x".repeat(2040);
    config.presets[0].steps = vec![step; 80];
    let saved = s.save(&config)?;
    let live = s.grant(saved.revision, |_| true)?;
    let mut data = fs::read(s.file())?;
    assert!(data.len() > 131072);
    assert!(s.verify(&live));
    for i in [32767, 32768, 65536, 131073, data.len() - 1] {
        data[i] ^= 1;
        fs::write(s.file(), &data)?;
        assert!(!s.verify(&live));
        data[i] ^= 1;
    }
    Ok(())
}

#[test]
fn stale_or_restored_ciphertext_cannot_restore_consent() {
    for change in 0..6 {
        let t = TestStore::new();
        let s = &t.store;
        let before = s.save(&sample()).unwrap();
        let original = fs::read(s.file()).unwrap();
        let mut reduced = before.clone();
        match change {
            0 => reduced.presets.clear(),
            1 => reduced.options.wake_enabled = false,
            2 => reduced.options.allow_launch = false,
            3 => reduced.options.auto_replay = false,
            4 => reduced.options.wake_authentication = false,
            _ => (),
        }
        let saved = if change == 5 {
            fs::write(s.file(), b"damaged").unwrap();
            s.reset()
        } else {
            s.save(&reduced)
        }
        .unwrap();
        assert_eq!(s.load().unwrap(), saved);
        assert!(s.save(&before).is_err());
        fs::write(s.file(), original).unwrap();
        assert!(s.load().is_err());
        assert!(s.save(&before).is_err());
        assert!(s.reset().unwrap().presets.is_empty());
        assert!(!s.load().unwrap().options.wake_enabled);
    }
}

#[test]
fn copy_is_an_editable_draft_and_marker_loss_invalidates_editor() {
    let t = TestStore::new();
    let saved = t.store.save(&sample()).unwrap();
    let other = t.other();
    fs::create_dir_all(other.file().parent().unwrap()).unwrap();
    fs::copy(t.store.file(), other.file()).unwrap();
    let mut copy = other.load().unwrap();
    assert_eq!(copy.presets[0].id, saved.presets[0].id);
    assert_ne!(copy.revision, saved.revision);
    assert!(copy.presets[0].requires_review);
    assert!(!copy.presets[0].steps[0].run_in_background);
    assert!(copy.presets[0].steps[0].launch_identity.is_none());
    assert!(!copy.options.wake_enabled);
    copy.options = all_options();
    assert!(other.save(&copy).unwrap().presets[0].requires_review);
    assert_eq!(t.store.load().unwrap(), saved);
    t.protection.grants.lock().unwrap().clear();
    assert!(t.store.save(&saved).is_err());
    assert_eq!(t.store.load().unwrap().revision, copy.revision);
}

#[test]
fn interrupted_publication_can_only_complete_the_committed_revision() {
    let t = TestStore::new();
    let _ = t.store.save(&sample()).unwrap();
    fs::write(t.store.file(), b"damaged").unwrap();
    t.protection.interrupt.store(true, SeqCst);
    assert!(t.store.reset().is_err());
    assert!(t.store.pending().exists());
    fs::write(t.store.file(), []).unwrap();
    let committed = fs::read(t.store.pending()).unwrap();
    assert_eq!(t.store.reset().unwrap_err().to_string(), "Changed");
    assert_eq!(fs::read(t.store.pending()).unwrap(), committed);
    assert!(t.store.load().unwrap().presets.is_empty());
    assert!(!t.store.pending().exists());
    fs::write(t.store.file(), b"another failure").unwrap();
    assert!(t.store.reset().is_err());
    fs::write(t.store.pending(), b"incomplete").unwrap();
    assert!(t.store.load().is_err());
}

#[test]
fn failed_authority_write_keeps_previous_snapshot() {
    let t = TestStore::new();
    let saved = t.store.save(&sample()).unwrap();
    t.protection.no_commit.store(true, SeqCst);
    let mut reduced = saved.clone();
    reduced.options.allow_launch = false;
    assert!(t.store.save(&reduced).is_err());
    t.protection.no_commit.store(false, SeqCst);
    assert_eq!(saved, t.store.load().unwrap());
    assert!(t.store.pending().exists());
    assert_eq!(t.store.reset().unwrap_err().to_string(), "Changed");
    assert!(!t.store.save(&reduced).unwrap().options.allow_launch);
}

#[test]
fn reset_rechecks_after_user_consent_and_preserves_repaired_and_unavailable_stores() {
    let t = TestStore::new();
    let s = &t.store;
    assert_eq!(s.reset().unwrap_err().to_string(), "Changed");
    assert!(fs::read_dir(&t.root).unwrap().next().is_none());
    let saved = s.save(&sample()).unwrap();
    let main = fs::read(s.file()).unwrap();
    let grants = t.protection.grants.lock().unwrap().clone();
    fs::write(s.file(), b"damaged").unwrap();
    assert_eq!(s.load().unwrap_err().to_string(), "ConfigInvalid");
    fs::write(s.file(), &main).unwrap();
    assert_eq!(s.reset().unwrap_err().to_string(), "Changed");
    for unavailable in [&t.protection.unavailable, &t.protection.no_decryption] {
        unavailable.store(true, SeqCst);
        assert_eq!(s.load().unwrap_err().to_string(), "AuthorityUnavailable");
        assert_eq!(s.reset().unwrap_err().to_string(), "AuthorityUnavailable");
        unavailable.store(false, SeqCst);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _exclusive = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(s.file())
            .unwrap();
        assert_eq!(s.load().unwrap_err().to_string(), "UnsafeStorage");
        assert_eq!(s.reset().unwrap_err().to_string(), "UnsafeStorage");
    }
    assert_eq!(*t.protection.grants.lock().unwrap(), grants);
    assert_eq!(fs::read(s.file()).unwrap(), main);
    assert!(!s.pending().exists());
    assert_eq!(s.load().unwrap(), saved);
}

#[test]
fn unsafe_storage_and_missing_approved_data_never_implicitly_reset() {
    let t = TestStore::new();
    t.store.save(&sample()).unwrap();
    t.protection.unsafe_path.store(true, SeqCst);
    assert!(t.store.load().is_err());
    assert!(t.store.reset().is_err());
    t.protection.unsafe_path.store(false, SeqCst);
    fs::remove_file(t.store.file()).unwrap();
    fs::remove_dir(t.store.file().parent().unwrap()).unwrap();
    assert!(t.store.load().is_err());
    assert!(t.store.save(&AutomationConfig::default()).is_err());
    assert!(t.store.reset().unwrap().presets.is_empty());
}

#[test]
fn approved_migration_reanchors_exact_grants_and_never_overwrites_v2() {
    let t = TestStore::new();
    let old = t.store.save(&sample()).unwrap();
    let original = fs::read(t.store.file()).unwrap();
    let next = t.other();
    assert!(next.import_legacy(&t.root).unwrap());
    let imported = next.load().unwrap();
    assert_eq!(old.options, imported.options);
    assert_eq!(old.presets, imported.presets);
    assert_ne!(old.revision, imported.revision);
    assert_eq!(original, fs::read(t.store.file()).unwrap());
    assert_ne!(original, fs::read(next.file()).unwrap());
    assert!(!next.import_legacy(&t.root).unwrap());
    assert!(next.delete_authority_for_uninstall(false).is_err());
    assert_eq!(imported, next.load().unwrap());
    assert_eq!(next.reset().unwrap_err().to_string(), "Changed");
    fs::write(next.file(), b"damaged").unwrap();
    next.reset().unwrap();
    assert!(!next.import_legacy(&t.root).unwrap());
    assert!(next.load().unwrap().presets.is_empty());
    next.delete_authority_for_uninstall(true).unwrap();
    assert_eq!(t.protection.grants.lock().unwrap().len(), 1);
    assert_eq!(old, t.store.load().unwrap());
}

#[test]
fn interrupted_source_import_reads_pending_without_modifying_either_original() {
    let t = TestStore::new();
    let old = t.store.save(&sample()).unwrap();
    let original = fs::read(t.store.file()).unwrap();
    t.protection.interrupt.store(true, SeqCst);
    let mut changed = old.clone();
    changed.options.allow_launch = false;
    assert!(t.store.save(&changed).is_err());
    let pending = fs::read(t.store.pending()).unwrap();
    t.protection.interrupt.store(false, SeqCst);
    let next = t.other();
    assert!(next.import_legacy(&t.root).unwrap());
    assert_eq!(next.load().unwrap().options, changed.options);
    assert_eq!(fs::read(t.store.file()).unwrap(), original);
    assert_eq!(fs::read(t.store.pending()).unwrap(), pending);
}

#[test]
fn unanchored_legacy_profile_and_retired_fields_stay_unapproved() {
    let t = TestStore::new();
    let id = Uuid::new_v4();
    let object = serde_json::json!({
        "Version": 1, "Revision": Uuid::new_v4(),
        "Options": {"WakeEnabled":true, "AllowLaunch":true, "SafetyEnabled":true,
                    "Protection":"PrivacyScreen", "LockOnSuccess":true, "WakeAuthentication":true,
                    "UnlockTimeoutSeconds": 95, "Privacy":{"WindowsVerification":true}},
        "Presets": [{"Id":id, "Name":"Morning", "Steps":[
            {"Kind":"Launch", "Target":r"C:\Tools\Sample.exe", "RunInBackground":true}
        ]}]
    });
    let bytes = t
        .protection
        .protect(&serde_json::to_vec(&object).unwrap())
        .unwrap();
    tt_store::write_bytes(&t.store.file(), &bytes).unwrap();
    let next = t.other();
    assert!(next.import_legacy(&t.root).unwrap());
    let imported = next.load().unwrap();
    assert_eq!(
        imported.options,
        AutomationOptions {
            unlock_timeout_seconds: 95,
            ..Default::default()
        }
    );
    let p = &imported.presets[0];
    assert_eq!(p.id, id);
    assert!(p.requires_review && !p.steps[0].run_in_background);
    let current = t
        .protection
        .unprotect(&fs::read(next.file()).unwrap())
        .unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&current).unwrap();
    for name in [
        "Protection",
        "Privacy",
        "SafetyEnabled",
        "LockOnSuccess",
        "LockOnFailure",
    ] {
        assert!(raw["Options"].get(name).is_none());
    }
    assert_eq!(bytes, fs::read(t.store.file()).unwrap());
}

#[test]
fn broken_source_is_not_imported_or_rewritten() {
    let t = TestStore::new();
    let next = t.other();
    assert!(!next.import_legacy(&t.root).unwrap());
    tt_store::write_bytes(&t.store.file(), b"bad").unwrap();
    assert!(next.import_legacy(&t.root).is_err());
    assert!(!next.exists());
    assert_eq!(fs::read(t.store.file()).unwrap(), b"bad");
}

#[test]
#[cfg(feature = "native-vault-test")]
fn native_credential_round_trip_in_disposable_profiles() -> Result<()> {
    use crate::native::vault::WindowsProtection;
    // Never perform this integration check on an existing profile. The
    // constructor creates a new private child directory with a random UUID.
    let root = Fixture::private_temp();
    let source = AutomationStore::new(root.0.join("TentTimer"));
    let target = AutomationStore::new(source.dir.join("v2"));
    struct Cleanup(AutomationStore);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = self.0.delete_authority_for_uninstall(true);
        }
    }
    let old_key = profile_key(&source.file())?;
    let key = profile_key(&target.file())?;
    ensure!(WindowsProtection.read(&old_key)?.is_none() && WindowsProtection.read(&key)?.is_none());
    let _old = Cleanup(source.clone());
    let _new = Cleanup(target.clone());
    let mut initial = sample();
    initial.presets[0].steps = vec![crate::AutomationStep {
        kind: crate::StepKind::Delay,
        delay_ms: 5,
        ..Default::default()
    }];
    let saved = source.save(&initial)?;
    assert_eq!(source.inspect()?, saved);
    assert_eq!(
        WindowsProtection.read(&old_key)?,
        Some(sha(&fs::read(source.file())?))
    );
    assert!(target.import_legacy(&source.dir)?);
    let imported = target.load()?;
    assert_eq!(imported.presets, saved.presets);
    assert_eq!(imported.options, saved.options);
    assert_ne!(imported.revision, saved.revision);
    assert!(!target.import_legacy(&source.dir)?);
    let sealed = fs::read(target.file())?;
    assert_eq!(WindowsProtection.read(&key)?, Some(sha(&sealed)));
    assert_eq!(target.reset().unwrap_err().to_string(), "Changed");
    fs::write(target.file(), b"damaged")?;
    target.reset()?;
    fs::write(target.file(), sealed)?;
    assert!(target.load().is_err());
    target.delete_authority_for_uninstall(true)?;
    assert!(WindowsProtection.read(&key)?.is_none());
    assert!(target.inspect()?.presets[0].requires_review);
    assert_eq!(source.load()?, saved);
    source.delete_authority_for_uninstall(true)?;
    assert!(WindowsProtection.read(&old_key)?.is_none());
    Ok(())
}

#[test]
fn legacy_profile_name_guid_order_and_pascal_case_match_v1_reference_values() -> Result<()> {
    use crate::{PointerKind, StepKind, WhenLocked};
    // Reference values calculated independently with the v1 invariant casing
    // and mixed-endian Guid.ToByteArray / Guid(byte[]) operations.
    let path = Path::new(r"C:\Users\测试\AppData\Local\TentTimer\automation\presets.dat");
    assert_eq!(
        profile_key(path)?,
        "55ABCEDAFC4FBCF336A928D3A55BD90E05EDD1197B9EE1DF81D15BE27B0EEEC5"
    );
    // This document deliberately does not use the new serializer.
    let text = r#"{
        "Version":1, "Revision":"00112233-4455-6677-8899-aabbccddeeff",
        "Options":{
            "WakeEnabled":true, "AllowLaunch":true, "RecordEnabled":true,
            "AutoReplay":true, "WakeAuthentication":true, "UnlockTimeoutSeconds":65
        },
        "Presets":[{"Id":"c7088a0f-ba5d-48e7-8b8f-e7a39731486b","Name":"启动阅读器","Steps":[
            {"Kind":"Launch", "Target":"C:\\QA\\Reader.exe", "Arguments":"--read", "RunInBackground":true,
             "LaunchIdentity":{"Version":1, "CanonicalPath":"C:\\QA\\Reader.exe", "VolumeSerialNumber":4294967295,
             "FileId":18446744073709551614, "Sha256":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
             "SharedAccessHash":"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"}},
            {"Kind":7, "Target":"C:\\QA\\Reader.exe", "WhenLocked":"Skip", "OnFailure":"Continue",
             "Pointer":{"Kind":"LeftClick","X":0.1247893,"Y":0.25,"ControlType":50000,"AutomationId":"Next",
             "WindowClass":"Reader","OriginalPoint":{"X":-173,"Y":123}}}
        ]}]
    }"#;
    let t = TestStore::new();
    let path = t.store.file();
    let encrypted = t.protection.protect(text.as_bytes())?;
    tt_store::write_bytes(&path, &encrypted)?;
    let unanchored = t.store.inspect()?;
    assert_eq!(
        unanchored.revision.to_string(),
        "ac933fee-4cf4-e73a-0d6f-0a2c05db43c6"
    );
    assert!(unanchored.presets[0].requires_review);
    assert!(unanchored.presets[0].steps[0].launch_identity.is_none());
    t.protection.commit(&profile_key(&path)?, sha(&encrypted))?;
    let legacy = t.store.load()?;
    let dest = t.other();
    assert!(dest.import_legacy(&t.root)?);
    let migrated = dest.inspect()?;
    assert_eq!(legacy.presets, migrated.presets);
    assert_eq!(legacy.options, migrated.options);
    assert!(migrated.options.wake_authentication);
    let steps = &migrated.presets[0].steps;
    assert!(steps[0].run_in_background);
    let id = steps[0].launch_identity.as_ref().unwrap();
    assert_eq!(id.file_id, u64::MAX - 1);
    assert_eq!(id.volume_serial_number, u32::MAX);
    assert_eq!(steps[1].kind, StepKind::Pointer);
    assert_eq!(steps[1].when_locked, WhenLocked::Skip);
    let pointer = steps[1].pointer.as_ref().unwrap();
    assert_eq!(pointer.kind, PointerKind::LeftClick);
    assert_eq!(pointer.original_point.unwrap().x, -173);
    assert_eq!(fs::read(path)?, encrypted);
    Ok(())
}

fn wake_pair(preset_id: Uuid) -> (tt_scheduler::Schedule, tt_scheduler::RunRecord) {
    use chrono::Timelike;
    use tt_scheduler::{PowerAction, RunOutcome, RunRecord, Schedule};
    let now = chrono::Local::now().fixed_offset();
    let due = now.with_second(0).unwrap().with_nanosecond(0).unwrap();
    let schedule = Schedule {
        action: PowerAction::Wake,
        wake_preset_id: Some(preset_id),
        time: due.time(),
        ..Default::default()
    };
    let record = RunRecord {
        id: Uuid::new_v4(),
        schedule_id: schedule.id,
        name: String::new(),
        use_action_name: false,
        action: PowerAction::Wake,
        scheduled_for: Some(due),
        ran_at: now,
        outcome: RunOutcome::Done,
        detail: None,
        initial_wake_detail: None,
    };
    (schedule, record)
}

#[test]
fn wake_evidence_and_simulated_dispatch_share_the_profile_revision() -> Result<()> {
    use crate::{AutomationJournal, RunStatus, StopToken, WakeCheck::*};
    use tt_scheduler::RunOutcome;
    use tt_store::Settings;
    let fixture = TestStore::new();
    let store = &fixture.store;
    let mut config = sample();
    config.options.when_already_awake = false;
    let saved = store.save(&config)?;
    let (plan, mut record) = wake_pair(saved.presets[0].id);
    Settings {
        dry_run: false,
        ..Default::default()
    }
    .save(&store.dir)?;
    assert!(store.wait_for_wake_evidence(&plan, &record)?);
    let (revision, request) = store.after_wake(&plan, &record, Unknown)?.unwrap();
    assert_eq!(revision, saved.revision);
    assert_eq!(request.preset, saved.presets[0]);
    assert!(request.is_scheduled());
    assert!(!request.needs_panel());
    record.outcome = RunOutcome::DryRun;
    assert!(!store.wait_for_wake_evidence(&plan, &record)?);
    record.outcome = RunOutcome::Done;
    Settings {
        dry_run: true,
        ..Default::default()
    }
    .save(&store.dir)?;
    assert!(!store.wait_for_wake_evidence(&plan, &record)?);
    let (revision, request) = store.after_wake(&plan, &record, WokeOnSchedule)?.unwrap();
    assert!(request.simulation() && !request.needs_panel());
    let first = store.run(
        revision,
        request.clone(),
        StopToken::default(),
        || false,
        |_| {},
    )?;
    assert_eq!(first.status, RunStatus::Simulated);
    let second = store.run(revision, request, StopToken::default(), || false, |_| {})?;
    assert_eq!(second.status, RunStatus::Skipped);
    assert_eq!(second.events.last().unwrap().message, "Duplicate");
    assert_eq!(AutomationJournal::new(&store.dir).read()?.len(), 2);
    Ok(())
}

#[test]
fn wake_rejects_edited_failed_late_missing_and_unreviewed_bindings() -> Result<()> {
    use crate::{AutomationJournal, RunStatus, WakeCheck::WokeOnSchedule};
    use tt_scheduler::{PowerAction, RunOutcome};
    let fixture = TestStore::new();
    let store = &fixture.store;
    tt_store::Settings {
        dry_run: true,
        ..Default::default()
    }
    .save(&store.dir)?;
    let mut config = sample();
    config.presets[0].requires_review = true;
    let saved = store.save(&config)?;
    let (plan, record) = wake_pair(saved.presets[0].id);
    assert!(store.after_wake(&plan, &record, WokeOnSchedule)?.is_none());
    let mut approved = saved;
    approved.presets[0].requires_review = false;
    store.save(&approved)?;
    for index in 0..8 {
        let (mut plan, mut record) = (plan.clone(), record.clone());
        match index {
            0 => plan.enabled = false,
            1 => plan.wake_preset_id = None,
            2 => record.schedule_id = Uuid::new_v4(),
            3 => record.action = PowerAction::Restart,
            4 => record.scheduled_for = None,
            5 => record.outcome = RunOutcome::SkippedLate,
            6 => plan.action = PowerAction::Sleep,
            _ => record.scheduled_for = Some(record.ran_at - chrono::TimeDelta::minutes(30)),
        }
        assert!(store.after_wake(&plan, &record, WokeOnSchedule)?.is_none());
    }
    let history = AutomationJournal::new(&store.dir);
    assert!(history.read()?.is_empty());
    let absent = Uuid::new_v4();
    let missing = tt_scheduler::Schedule {
        wake_preset_id: Some(absent),
        ..plan
    };
    assert!(
        store
            .after_wake(&missing, &record, WokeOnSchedule)?
            .is_none()
    );
    let logs = history.read()?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].preset_id, absent);
    assert_eq!(logs[0].status, RunStatus::Skipped);
    assert_eq!(logs[0].events[0].message, "Adv.Missing");
    let text = fs::read_to_string(store.dir.join("tenttimer.log"))?;
    assert!(text.contains("preset requires approval"));
    assert!(text.contains("linked preset missing"));
    assert!(!text.contains("private-sample"));
    Ok(())
}
