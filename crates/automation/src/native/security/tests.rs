use super::*;
use crate::fixtures::Fixture;

#[test]
fn direct_directory_mutation_and_trusted_owners_are_distinct() {
    assert!(!unsafe_access(1, false, false));
    assert!(unsafe_access(2, false, false));
    assert!(!unsafe_access(2, true, false));
    assert!(unsafe_access(2, true, true));
    assert!(unsafe_access(0x40, true, false));
    assert!(unsafe_access(0x40000000, true, false));
    assert!(trusted("S-1-5-18", "user"));
    assert!(trusted("user", "user"));
    assert!(!trusted("S-1-5-11", "user"));
}

#[test]
fn shared_grants_are_scoped_to_the_exact_component() {
    let mut grants = SharedAccess::default();
    grants.begin(true);
    assert!(grants.allow("S-1-5-11", MODIFY));
    assert!(grants.valid());
    let root = grants.fingerprint().unwrap();
    assert_eq!(root, hex(&Sha256::digest(b"1:S-1-5-11:001301BF;")));
    grants.begin(true);
    assert!(!grants.allow("S-1-4-123-456", 0x110156));
    grants.deny("S-1-1-0", 0x40);
    assert!(grants.allow("S-1-4-123-456", 0x110156));
    assert!(!grants.valid());
    assert!(grants.allow("S-1-5-11", MODIFY));
    assert!(grants.valid());
    assert_ne!(grants.fingerprint().unwrap(), root);
    grants.begin(false);
    assert!(grants.allow("S-1-4-123-456", 0x110156));
    assert!(grants.allow("S-1-5-11", 2));
    assert!(!grants.valid());
}

#[test]
fn excessive_and_unrelated_grants_fail_closed() {
    for (sid, mask) in [
        ("S-1-1-0", MODIFY),
        ("S-1-5-32-545", MODIFY),
        ("S-1-5-21-123-123-123-1001", 2),
        ("S-1-5-11", MODIFY | 0x40000),
        ("S-1-5-11", MODIFY | 0x80000),
        ("S-1-5-11", 0x1F01FF),
        ("S-1-5-11", 0x10000000),
    ] {
        let mut grants = SharedAccess::default();
        grants.begin(true);
        assert!(grants.allow("S-1-5-11", MODIFY));
        assert!(!grants.allow(sid, mask));
    }
}

#[test]
fn native_open_rejects_replaced_bytes_and_pins_until_dispatch() {
    let root = Fixture::private_temp();
    let path = root.0.join("InertFixture.exe");
    fs::write(&path, b"first revision - inert test data only").unwrap();
    let name = path.to_str().unwrap();
    let approval = authorize_launch(name).unwrap();
    let pinned = OpenedLaunch::open(name, Some(&approval)).unwrap();
    assert!(fs::write(&path, b"cannot write during dispatch").is_err());
    drop(pinned);
    fs::write(&path, b"second revision").unwrap();
    assert!(OpenedLaunch::open(name, Some(&approval)).is_err());
    let next = authorize_launch(name).unwrap();
    assert_ne!(next.sha256, approval.sha256);
    assert!(OpenedLaunch::open(name, Some(&next)).is_ok());
}
