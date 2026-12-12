//! A device with the member key of before (X25519, a member wrap of file version 1 in the bucket)
//! rewraps at its first unlock; every wrap a flow makes now is of file version 2. The keys here are
//! test keys: made in the tests, thrown away, used nowhere.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use super::*;
use crate::{
    encrypted::open_encrypted,
    keyring::MemoryKeyring,
    meta::{IndexProfile, MemoryBucket, MetaIndexProvider, MetaRepo},
    ByteRange, ListPage, ObjectInfo,
};

const DRIVE: &str = "d_member_upgrade";

/// A tiny Argon2id cost: the tests run in debug builds too.
fn cheap() -> RecoveryKdf {
    RecoveryKdf::with_cost(64, 1, 1).unwrap()
}

/// A device as a program of before left it: the X25519 key in its keyring (32 bytes, with the pin
/// when `pinned`), its member wrap of file version 1 in the bucket, and the drive key in the keyring
/// when `holds_the_key`. Returns the secret and the member id.
fn old_device(
    bucket: &dyn Drive,
    keyring: &MemoryKeyring,
    drive_key: &DriveKey,
    holds_the_key: bool,
) -> (MemberSecret, String) {
    let secret = MemberSecret::generate().unwrap();
    let id = secret.public().id();
    let wrap = MemberWrap::seal(drive_key, DRIVE, &id, &secret.public()).unwrap();
    assert_eq!(wrap.version(), 1);
    store_member_wrap(bucket, &wrap).unwrap();
    let text = format!(
        "{{\"kind\":\"member-key\",\"key\":\"{}\",\"drive_key_id\":\"{}\"}}",
        to_hex(&secret.to_bytes()[..]),
        drive_key.id().to_hex()
    );
    keyring.set(&member_key_entry(DRIVE), &text).unwrap();
    if holds_the_key {
        store_drive_key(keyring, DRIVE, drive_key).unwrap();
    }
    (secret, id)
}

fn version_of(bucket: &dyn Drive, id: &str) -> u32 {
    load_member_wrap(bucket, id).unwrap().version()
}

/// A drive set up on the laptop with its index opened and its policy made (it names the laptop).
fn drive_with_policy() -> (Arc<MemoryBucket>, MemoryKeyring, DriveKey) {
    let bucket = Arc::new(MemoryBucket::new());
    let laptop = MemoryKeyring::new();
    let (key, _) = setup_new_drive(bucket.as_ref(), &laptop, DRIVE, cheap()).unwrap();
    let plain: Arc<dyn Drive> = bucket.clone();
    let drive = open_encrypted(
        plain,
        &laptop,
        DRIVE,
        &MetaIndexProvider::new(IndexProfile::in_memory("Laptop")),
    )
    .unwrap();
    drive.put("notes/plan.txt", b"the plan").unwrap();
    // The policy comes with the first member change.
    let permit = wraps_permit(Op::Enroll, &laptop, DRIVE).unwrap();
    enroll(&permit, bucket.as_ref(), &laptop, DRIVE, &key).unwrap();
    (bucket, laptop, key)
}

/// The member ids the index's policy names.
fn named(bucket: &Arc<MemoryBucket>, key: &DriveKey) -> Vec<String> {
    let repo = MetaRepo::open(Arc::clone(bucket), key.clone(), "checker", "Checker").unwrap();
    repo.policy().unwrap().unwrap().members.keys().cloned().collect()
}

#[test]
fn a_device_with_the_key_of_before_rewraps_its_wrap_at_the_first_unlock() {
    let bucket = MemoryBucket::new();
    let keyring = MemoryKeyring::new();
    let key = DriveKey::generate().unwrap();
    let (secret, id) = old_device(&bucket, &keyring, &key, true);
    let file = member_key_file(&id).unwrap();

    let unlocked = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert_eq!(unlocked.key, Some(key.clone()));
    assert!(unlocked.rewrapped);
    assert!(unlocked.rewrap_failed.is_none(), "{:?}", unlocked.rewrap_failed);

    // The file at the same name is of version 2 now, under suite 3, for the same member id.
    let bytes = bucket.get(&file).unwrap();
    let wrap = MemberWrap::parse(&bytes).unwrap();
    assert_eq!(wrap.version(), 2);
    assert_eq!(wrap.member, id);
    let files: Vec<String> = crate::ops::list_all(&bucket, KEYS_PREFIX)
        .unwrap()
        .into_iter()
        .map(|object| object.key)
        .collect();
    assert_eq!(files, vec![file.clone()], "no other file was made");
    // The device's key is a suite 3 key under its old id; the X25519 key left the keyring.
    let device_key = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    assert_eq!(device_key.id(), id);
    assert!(device_key.has_strong_key());
    assert!(!device_key.has_legacy_key());
    assert_eq!(wrap.open(DRIVE, &device_key).unwrap(), key);
    assert_eq!(wrap.open(DRIVE, &secret), Err(CryptoError::WrongKey), "the key of before opens nothing now");
    assert_eq!(pinned_drive_key(&keyring, DRIVE).unwrap(), Some(key.id()));
    let entry = keyring.get(&member_key_entry(DRIVE)).unwrap().unwrap();
    assert!(entry.contains(&id), "the keyring keeps the member id");

    // A second unlock has nothing to do and leaves the file as it is.
    let again = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert!(!again.rewrapped);
    assert!(again.rewrap_failed.is_none());
    assert_eq!(bucket.get(&file).unwrap(), bytes);
}

#[test]
fn a_device_without_the_drive_key_opens_the_wrap_of_version_1_and_rewraps_it() {
    let bucket = MemoryBucket::new();
    let keyring = MemoryKeyring::new();
    let key = DriveKey::generate().unwrap();
    let (_, id) = old_device(&bucket, &keyring, &key, false);
    assert_eq!(load_drive_key(&keyring, DRIVE).unwrap(), None);

    // `unlock` is the form the apps call: the same work, and the rewrap is part of it.
    assert_eq!(unlock(&bucket, &keyring, DRIVE).unwrap(), Some(key.clone()));
    assert_eq!(load_drive_key(&keyring, DRIVE).unwrap(), Some(key.clone()));
    assert_eq!(version_of(&bucket, &id), 2);
    let device_key = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    assert!(device_key.has_strong_key() && !device_key.has_legacy_key());

    // And a device that keeps nothing but this member entry unlocks from the file of version 2.
    let only_member = MemoryKeyring::new();
    let entry = member_key_entry(DRIVE);
    only_member.set(&entry, &keyring.get(&entry).unwrap().unwrap()).unwrap();
    assert_eq!(unlock(&bucket, &only_member, DRIVE).unwrap(), Some(key));
}

#[test]
fn nothing_is_rewrapped_without_a_wrap_of_this_key_this_device_may_replace() {
    let key = DriveKey::generate().unwrap();

    // The file is gone: there is nothing to replace, and the key of before stays.
    let bucket = MemoryBucket::new();
    let keyring = MemoryKeyring::new();
    let (_, id) = old_device(&bucket, &keyring, &key, true);
    bucket.delete(&member_key_file(&id).unwrap()).unwrap();
    let unlocked = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert_eq!(unlocked.key, Some(key.clone()));
    assert!(!unlocked.rewrapped);
    assert!(unlocked.rewrap_failed.is_none());
    let kept = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    assert!(kept.has_legacy_key() && !kept.has_strong_key(), "no suite 3 key was made for nothing");

    // The file holds another drive key (the bucket's writer sealed one of its own): it is left alone.
    let bucket = MemoryBucket::new();
    let keyring = MemoryKeyring::new();
    let (secret, id) = old_device(&bucket, &keyring, &key, true);
    let forged = MemberWrap::seal(&DriveKey::generate().unwrap(), DRIVE, &id, &secret.public()).unwrap();
    store_member_wrap(&bucket, &forged).unwrap();
    let unlocked = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert!(!unlocked.rewrapped);
    assert_eq!(load_member_wrap(&bucket, &id).unwrap(), forged);
    assert!(load_member_secret(&keyring, DRIVE).unwrap().unwrap().has_legacy_key());
}

#[test]
fn a_device_the_policy_no_longer_names_does_not_put_itself_back() {
    let (bucket, _laptop, key) = drive_with_policy();
    let phone = MemoryKeyring::new();
    let (_, id) = old_device(bucket.as_ref(), &phone, &key, true);
    let laptop_id = named(&bucket, &key);
    assert_eq!(laptop_id.len(), 1);
    assert!(!laptop_id.contains(&id));

    let unlocked = unlock_reporting(bucket.as_ref(), &phone, DRIVE).unwrap();
    assert_eq!(unlocked.key, Some(key.clone()));
    assert!(!unlocked.rewrapped);
    assert!(unlocked.rewrap_failed.is_none());
    assert_eq!(version_of(bucket.as_ref(), &id), 1, "its file is left as it was");
    assert_eq!(named(&bucket, &key), laptop_id, "and the policy still does not name it");
}

#[test]
fn a_member_the_policy_names_keeps_its_place_and_the_policy_gets_the_new_wrap() {
    let (bucket, laptop, key) = drive_with_policy();
    let phone = MemoryKeyring::new();
    let (_, id) = old_device(bucket.as_ref(), &phone, &key, true);
    let old = load_member_wrap(bucket.as_ref(), &id).unwrap();
    MemberRecord::open(bucket.as_ref(), &key)
        .unwrap()
        .unwrap()
        .record(&[MemberChange::Add {
            member: id.clone(),
            wrap: old.to_bytes(),
        }])
        .unwrap();
    assert!(named(&bucket, &key).contains(&id));

    let unlocked = unlock_reporting(bucket.as_ref(), &phone, DRIVE).unwrap();
    assert!(unlocked.rewrapped, "{:?}", unlocked.rewrap_failed);
    assert_eq!(version_of(bucket.as_ref(), &id), 2);
    // The policy names the same ids as before, and its copy of the wrap is the new one.
    assert_eq!(members(bucket.as_ref(), &key).unwrap().len(), 2);
    assert!(members(bucket.as_ref(), &key).unwrap().contains(&id));
    let repo = MetaRepo::open(Arc::clone(&bucket), key.clone(), "checker", "Checker").unwrap();
    let recorded = repo.member_wraps().unwrap();
    assert_eq!(MemberWrap::parse(&recorded[&id]).unwrap().version(), 2);
    // The laptop, which was set up with the new code, is untouched.
    let laptop_id = load_member_secret(&laptop, DRIVE).unwrap().unwrap().id().to_string();
    assert_eq!(version_of(bucket.as_ref(), &laptop_id), 2);
}

/// A bucket that refuses to write a key file while `refuse` is set, and does everything else.
struct Refuses {
    inner: MemoryBucket,
    refuse: AtomicBool,
}

impl Drive for Refuses {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.inner.list(request)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.inner.get(key)
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.inner.get_range(key, range)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        if key.starts_with(KEYS_PREFIX) && self.refuse.load(Ordering::SeqCst) {
            return Err(DriveError::Io(String::from("the bucket refused the write (a test)")));
        }
        self.inner.put(key, bytes)
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.inner.delete(key)
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.inner.head(key)
    }
}

#[test]
fn a_rewrap_that_fails_is_no_failure_of_the_unlock_and_is_tried_again_at_the_next_one() {
    let key = DriveKey::generate().unwrap();
    let keyring = MemoryKeyring::new();
    let bucket = Refuses {
        inner: MemoryBucket::new(),
        refuse: AtomicBool::new(false),
    };
    let (_, same) = old_device(&bucket, &keyring, &key, true);
    bucket.refuse.store(true, Ordering::SeqCst);
    let before = bucket.get(&member_key_file(&same).unwrap()).unwrap();

    let unlocked = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert_eq!(unlocked.key, Some(key.clone()), "the key is held and the unlock says so");
    assert!(!unlocked.rewrapped);
    assert!(matches!(unlocked.rewrap_failed, Some(DriveError::Io(_))), "{:?}", unlocked.rewrap_failed);
    assert_eq!(bucket.get(&member_key_file(&same).unwrap()).unwrap(), before, "the file is as it was");
    // Between the two steps the device has both keys, under the id it had.
    let between = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    assert!(between.has_strong_key() && between.has_legacy_key());
    assert_eq!(between.id(), same);

    bucket.refuse.store(false, Ordering::SeqCst);
    let again = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert!(again.rewrapped, "{:?}", again.rewrap_failed);
    assert_eq!(version_of(&bucket, &same), 2);
    let after = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    assert!(after.has_strong_key() && !after.has_legacy_key());
    assert_eq!(after.public(), between.public(), "the suite 3 key made in the first try is the one kept");
}

#[test]
fn a_stop_after_the_new_wrap_and_before_the_old_key_is_dropped_is_finished_by_the_next_unlock() {
    let bucket = MemoryBucket::new();
    let keyring = MemoryKeyring::new();
    let key = DriveKey::generate().unwrap();
    let (secret, id) = old_device(&bucket, &keyring, &key, true);
    assert!(unlock_reporting(&bucket, &keyring, DRIVE).unwrap().rewrapped);

    // The state of a stop: the file is of version 2, and the keyring still has the key of before.
    let strong = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    let mut bytes = strong.to_bytes().to_vec();
    bytes.extend_from_slice(&secret.to_bytes()[..]);
    let text = format!(
        "{{\"kind\":\"member-key\",\"key\":\"{}\",\"drive_key_id\":\"{}\",\"member\":\"{}\"}}",
        to_hex(&bytes),
        key.id().to_hex(),
        id
    );
    keyring.set(&member_key_entry(DRIVE), &text).unwrap();
    assert!(load_member_secret(&keyring, DRIVE).unwrap().unwrap().has_legacy_key());

    let unlocked = unlock_reporting(&bucket, &keyring, DRIVE).unwrap();
    assert!(unlocked.rewrapped, "{:?}", unlocked.rewrap_failed);
    let after = load_member_secret(&keyring, DRIVE).unwrap().unwrap();
    assert!(!after.has_legacy_key());
    assert_eq!(after.public(), strong.public(), "the suite 3 key is the one it was");
    assert_eq!(load_member_wrap(&bucket, &id).unwrap().open(DRIVE, &after).unwrap(), key);
}

#[test]
fn the_files_of_members_that_have_not_unlocked_yet_are_listed_and_the_list_shrinks() {
    let bucket = MemoryBucket::new();
    let key = DriveKey::generate().unwrap();
    for member in ["member-a", "member-b"] {
        let wrap = MemberWrap::seal(&key, DRIVE, member, &MemberSecret::generate().unwrap().public()).unwrap();
        assert_eq!(wrap.version(), 1);
        store_member_wrap(&bucket, &wrap).unwrap();
    }
    let new = MemberKey::generate().unwrap();
    store_member_wrap(&bucket, &MemberWrap::seal(&key, DRIVE, new.id(), &new.public()).unwrap()).unwrap();
    assert_eq!(members_on_version_1(&bucket).unwrap(), vec!["member-a".to_string(), "member-b".to_string()]);

    // member-a unlocks on its device and rewraps its file.
    let a = MemberKey::generate().unwrap();
    store_member_wrap(&bucket, &MemberWrap::seal(&key, DRIVE, "member-a", &a.public()).unwrap()).unwrap();
    assert_eq!(members_on_version_1(&bucket).unwrap(), vec!["member-b".to_string()]);
    assert_eq!(load_member_wraps(&bucket).unwrap().len(), 3);
}

#[test]
fn no_flow_writes_a_member_wrap_of_version_1_any_more() {
    let bucket = MemoryBucket::new();
    let laptop = MemoryKeyring::new();
    let (key, code) = setup_new_drive(&bucket, &laptop, DRIVE, cheap()).unwrap();

    // A join code's invite is of version 2, and the joining device's own wrap is.
    let permit = wraps_permit(Op::Invite, &laptop, DRIVE).unwrap();
    let invite = seal_invite(&permit, &bucket, DRIVE, &key).unwrap();
    let invite_file = member_key_file(&invite_member(&invite)).unwrap();
    assert_eq!(MemberWrap::parse(&bucket.get(&invite_file).unwrap()).unwrap().version(), 2);
    let code_text = invite_text(&invite);
    assert_eq!(code_text.len(), 64, "the join code is the 32 bytes it was");
    let phone = MemoryKeyring::new();
    let from_text = invite_from_text(&code_text).unwrap();
    adopt_invite(&bucket, &phone, DRIVE, &from_text, Some(&key.id())).unwrap();

    // The recovery code's device, and an enrolment again.
    let desktop = MemoryKeyring::new();
    recover(&bucket, &desktop, DRIVE, &code).unwrap();
    let permit = wraps_permit(Op::Enroll, &laptop, DRIVE).unwrap();
    enroll(&permit, &bucket, &laptop, DRIVE, &key).unwrap();

    let wraps = load_member_wraps(&bucket).unwrap();
    assert_eq!(wraps.len(), 3, "the laptop, the phone and the desktop; the invite is gone");
    for (member, bytes) in wraps {
        assert_eq!(MemberWrap::parse(&bytes).unwrap().version(), 2, "{member}");
    }
    assert!(members_on_version_1(&bucket).unwrap().is_empty());
}

#[test]
fn an_invite_that_a_program_of_before_sealed_still_joins_and_the_new_device_gets_a_wrap_of_version_2() {
    let bucket = MemoryBucket::new();
    let laptop = MemoryKeyring::new();
    let (key, _code) = setup_new_drive(&bucket, &laptop, DRIVE, cheap()).unwrap();
    let invite = MemberSecret::generate().unwrap();
    let old = MemberWrap::seal(&key, DRIVE, &invite_member(&invite), &invite.public()).unwrap();
    assert_eq!(old.version(), 1);
    store_member_wrap(&bucket, &old).unwrap();

    let phone = MemoryKeyring::new();
    assert_eq!(adopt_invite(&bucket, &phone, DRIVE, &invite, Some(&key.id())).unwrap(), key);
    let phone_key = load_member_secret(&phone, DRIVE).unwrap().unwrap();
    assert_eq!(version_of(&bucket, phone_key.id()), 2);
    assert!(matches!(
        load_member_wrap(&bucket, &invite_member(&invite)),
        Err(DriveError::NotFound { .. })
    ));
}

#[test]
fn the_keyring_entry_of_a_new_member_key_carries_the_suite_the_id_and_the_pin() {
    let bucket = MemoryBucket::new();
    let keyring = MemoryKeyring::new();
    let (key, _) = setup_new_drive(&bucket, &keyring, DRIVE, cheap()).unwrap();
    let text = keyring.get(&member_key_entry(DRIVE)).unwrap().unwrap();
    let entry: serde_json::Value = serde_json::from_str(&text).unwrap();
    let id = load_member_secret(&keyring, DRIVE).unwrap().unwrap().id().to_string();
    assert_eq!(entry["kind"], "member-key");
    assert_eq!(entry["member"], id.as_str());
    assert_eq!(entry["drive_key_id"], key.id().to_hex().as_str());
    let hex = entry["key"].as_str().unwrap();
    assert_eq!(hex.len(), 2 * (2 + 48 + 64), "the suite's id, then the seeds");
    assert!(hex.starts_with("0003"), "suite 3");
}

#[test]
fn the_biggest_member_entry_fits_the_smallest_keyring_a_system_has() {
    // Windows' Credential Manager holds 2560 bytes per entry (the dll's `CREDENTIAL_BLOB_MAX`; it
    // refuses a bigger one with a sentence of its own). The biggest entry: both keys, the pin, a
    // commitment and the id.
    let keyring = MemoryKeyring::new();
    let both = MemberKey::from_legacy(MemberSecret::generate().unwrap()).with_strong_key().unwrap();
    let key = DriveKey::generate().unwrap();
    store_member(
        &keyring,
        DRIVE,
        &Member {
            secret: both,
            pin: Some(key.id()),
            committed: Some(key.id()),
        },
    )
    .unwrap();
    let text = keyring.get(&member_key_entry(DRIVE)).unwrap().unwrap();
    assert!(text.len() < 2560 / 3, "the entry has {} bytes", text.len());
}

#[test]
fn a_keyring_entry_this_build_cannot_read_is_refused_with_a_sentence_and_never_as_a_new_key() {
    let keyring = MemoryKeyring::new();
    let entry = member_key_entry(DRIVE);
    // A key of a suite this build does not use: named.
    let mut other = vec![0x00, 0x63];
    other.extend_from_slice(&[7u8; 112]);
    keyring
        .set(&entry, &format!("{{\"kind\":\"member-key\",\"key\":\"{}\"}}", to_hex(&other)))
        .unwrap();
    match load_member_secret(&keyring, DRIVE) {
        Err(DriveError::Unsupported(why)) => assert!(why.contains("99"), "{why}"),
        other => panic!("expected Unsupported, got {other:?}"),
    }
    // A key cut short: damaged. The reason is not passed on.
    keyring
        .set(&entry, "{\"kind\":\"member-key\",\"key\":\"0003aa\"}")
        .unwrap();
    assert!(matches!(load_member_secret(&keyring, DRIVE), Err(DriveError::InvalidConfig(_))));
    // And neither is replaced by a key made on the spot: the entry is still what it was.
    assert!(member_secret(&keyring, DRIVE).is_err());
    assert!(keyring.get(&entry).unwrap().unwrap().contains("0003aa"));
}
