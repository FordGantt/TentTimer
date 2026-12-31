use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Barrier},
};
use tt_store::*;
use uuid::Uuid;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("TT 数据 {}", Uuid::new_v4())))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn guard_claim_lifetime_and_reentrancy() {
    let dir = Temp::new();
    let path = dir.0.join("x");
    let hold = lock(&path).unwrap();
    assert!(try_lock(&path).unwrap().is_some());
    let p = dir.0.join("X");
    assert!(
        std::thread::spawn(move || try_lock(&p).unwrap().is_none())
            .join()
            .unwrap()
    );
    drop(hold);
    let a = claim(&path).unwrap().unwrap();
    assert!(claim(&path).unwrap().is_none());
    drop(a);
    assert!(claim(&path).unwrap().is_some());
}
#[test]
fn corrupt_or_missing_profile_is_not_a_real_power_authorization() {
    let dir = Temp::new();
    let file = dir.0.join("settings.json");
    assert!(Settings::load(&dir.0).is_err());
    for bad in [b"null".as_slice(), b"{", b"{}", br#"{"DryRun":0}"#] {
        write_bytes(&file, bad).unwrap();
        assert!(Settings::load(&dir.0).is_err());
        assert_eq!(fs::read(&file).unwrap(), bad);
    }
    write_json(&file,&json!({"Theme":55,"DryRun":true,"SpaceUnlocked":"abc","ShutdownGraceSeconds":75,"Future":3})).unwrap();
    let s = Settings::edit(&dir.0, |s| s.language = "zh-Hans".into()).unwrap();
    assert!(s.dry_run && !s.space_unlocked);
    assert_eq!((&s.theme[..], s.reminder_seconds), ("System", 75));
    let v = read_json::<serde_json::Value>(&file).unwrap().unwrap();
    assert_eq!(v["Future"], 3);
    assert_eq!(v["ReminderSeconds"], 75);
    assert!(v.get("ShutdownGraceSeconds").is_none());
    let previous = fs::metadata(&file).unwrap().modified().unwrap();
    s.save(&dir.0).unwrap();
    assert_eq!(previous, fs::metadata(&file).unwrap().modified().unwrap());
}
#[test]
fn atomic_updates_cannot_overwrite_another_thread() {
    let dir = Temp::new();
    let file = dir.0.join("state.json");
    write_json(&file, &0).unwrap();
    let start = Arc::new(Barrier::new(4));
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let barrier = start.clone();
            let path = file.clone();
            std::thread::spawn(move || {
                barrier.wait();
                for _ in 0..8 {
                    let _hold = lock(&path).unwrap();
                    let i = read_json::<u32>(&path).unwrap().unwrap();
                    write_json(&path, &(i + 1)).unwrap();
                }
            })
        })
        .collect();
    for t in workers {
        t.join().unwrap();
    }
    assert_eq!(read_json::<u32>(&file).unwrap(), Some(32));
}
#[test]
fn never_append_to_hardlinked_logs() {
    let dir = Temp::new();
    ensure_dir(&dir.0).unwrap();
    let user_file = dir.0.join("notes");
    let log_name = Path::new("tenttimer.log");
    fs::write(&user_file, "protected").unwrap();
    fs::hard_link(&user_file, dir.0.join(log_name)).unwrap();
    log(&dir.0, "sample");
    assert_eq!(fs::read_to_string(user_file).unwrap(), "protected");
}
