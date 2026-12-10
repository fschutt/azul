//! "I was hacked" with the real drive index: the key rotation runs through the metadata
//! repository's provider, and afterwards nothing of the index opens with the old key.

use std::sync::Arc;

use super::{
    asked::{enroll, lockdown_needed, rotate},
    faulty::{Fail, Faulty},
    TempDir,
};
use crate::{
    crypto::{
        device::{load_drive_key, load_key_at, rotation_key_entries, setup_new_drive},
        keys::{RecoveryKdf, CHAIN_KEY_FILE},
        DriveKey,
    },
    encrypted::{open_encrypted, IndexEntry, IndexProvider, NameIndex},
    keyring::MemoryKeyring,
    meta::{
        keys, wal::narrow_writable_max, IndexProfile, MemoryBucket, MetaIndexProvider, MetaRepo,
    },
    packing::{PackOptions, JOURNAL_STALE_SECS},
    rotation::{begun, pending, resumable, rewrap_batch, Phase, JOURNAL_FILE},
    time::now_unix,
    BatchPut, Drive, DriveError, ListRequest,
};

const DRIVE: &str = "d_rot_meta";

fn cheap() -> RecoveryKdf {
    RecoveryKdf::with_cost(64, 1, 1).unwrap()
}

/// Whether every object of the repository is sealed with `key`: the AZX header (`"AZX" | kind 4 |
/// version | suite | key id | ...`) or the form before it (`"AZM1" | key id | ...`).
fn repository_sealed_by(bucket: &MemoryBucket, key: &DriveKey) -> bool {
    let objects: Vec<(String, Vec<u8>)> = bucket
        .objects()
        .into_iter()
        .filter(|(name, _)| name.starts_with(keys::ROOT))
        .collect();
    !objects.is_empty()
        && objects
            .iter()
            .all(|(_, bytes)| {
                let new_form = bytes.len() >= 23 && bytes[..4] == *b"AZX\x04" && bytes[7..23] == key.id().0;
                let old_form = bytes.len() >= 20 && bytes[..4] == *b"AZM1" && bytes[4..20] == key.id().0;
                new_form || old_form
            })
}

#[test]
fn a_rotation_through_the_drive_index_seals_the_index_with_the_new_key() {
    let bucket = Arc::new(MemoryBucket::new());
    let keyring = MemoryKeyring::new();
    let (old_key, _code) = setup_new_drive(bucket.as_ref(), &keyring, DRIVE, cheap()).unwrap();
    let provider = MetaIndexProvider::new(IndexProfile::in_memory("Laptop"));
    let plain: Arc<dyn Drive> = bucket.clone();
    let drive = open_encrypted(plain.clone(), &keyring, DRIVE, &provider).unwrap();
    drive.put("notes/plan.txt", b"the plan").unwrap();
    drive.put("photos/a.jpg", b"a photo").unwrap();
    drop(drive);
    assert!(repository_sealed_by(&bucket, &old_key));

    let rotated = rotate(plain.clone(), &keyring, DRIVE, &provider, cheap()).unwrap();
    assert_eq!(rotated.rewrapped, 2);
    let new_key = crate::crypto::device::load_drive_key(&keyring, DRIVE)
        .unwrap()
        .unwrap();
    assert_eq!(new_key.id(), rotated.drive_key);
    assert!(repository_sealed_by(&bucket, &new_key));
    assert!(MetaRepo::open(bucket.clone(), old_key.clone(), "checker", "Checker").is_err());

    let drive = open_encrypted(plain, &keyring, DRIVE, &provider).unwrap();
    assert_eq!(drive.get("notes/plan.txt").unwrap(), b"the plan");
    assert_eq!(drive.get("photos/a.jpg").unwrap(), b"a photo");
}

// ==== X-DELTA-AZDRIVE-KEYS-1: a rotation that stopped after the index was sealed under K2 ====

/// A drive with two files, over a bucket that fails where a test says.
struct World {
    mem: Arc<MemoryBucket>,
    faulty: Arc<Faulty>,
    plain: Arc<dyn Drive>,
    keyring: MemoryKeyring,
    provider: MetaIndexProvider,
    old_key: DriveKey,
}

fn world() -> World {
    let mem = Arc::new(MemoryBucket::new());
    let keyring = MemoryKeyring::new();
    let (old_key, _code) = setup_new_drive(mem.as_ref(), &keyring, DRIVE, cheap()).unwrap();
    let faulty = Arc::new(Faulty::new(mem.clone()));
    let plain: Arc<dyn Drive> = faulty.clone();
    let provider = MetaIndexProvider::new(IndexProfile::in_memory("Laptop"));
    let drive = open_encrypted(plain.clone(), &keyring, DRIVE, &provider).unwrap();
    drive.put("notes/plan.txt", b"the plan").unwrap();
    drive.put("photos/a.jpg", b"a photo").unwrap();
    drop(drive);
    World {
        mem,
        faulty,
        plain,
        keyring,
        provider,
        old_key,
    }
}

impl World {
    /// A rotation that stops with the repository sealed under K2 and nothing else done: the
    /// network goes while K1 is put into the key chain. Returns K2.
    fn stopped_after_the_switch(&self) -> DriveKey {
        self.faulty.fail_write(CHAIN_KEY_FILE, Fail::Refused, 1);
        assert!(rotate(
            self.plain.clone(),
            &self.keyring,
            DRIVE,
            &self.provider,
            cheap()
        )
        .is_err());
        let (_, next) = rotation_key_entries(DRIVE);
        let k2 = load_key_at(&self.keyring, &next)
            .unwrap()
            .expect("K2 is kept in the keyring");
        assert!(
            repository_sealed_by(&self.mem, &k2),
            "the index is K2's now"
        );
        assert_eq!(
            load_drive_key(&self.keyring, DRIVE).unwrap(),
            Some(self.old_key.clone()),
            "the keyring's drive key is K1 until the Members step"
        );
        k2
    }

    fn files_read(&self) {
        let drive = open_encrypted(self.plain.clone(), &self.keyring, DRIVE, &self.provider)
            .expect("the drive opens");
        assert_eq!(drive.get("notes/plan.txt").unwrap(), b"the plan");
        assert_eq!(drive.get("photos/a.jpg").unwrap(), b"a photo");
    }
}

/// X-DELTA-AZDRIVE-KEYS-1: the journal of a rotation that had sealed the index under K2 is gone
/// (a bucket writer deleted `_rotation.key`). `rotate()` made a NEW K2 and overwrote the only
/// copy of the old one in the keyring: the index, sealed under the lost key, was unreadable for
/// good. Now the K2 that is there is the rotation's K2 again, and the drive reads on.
#[test]
fn x_delta_azdrive_keys_1_a_rotation_whose_journal_is_deleted_goes_on_with_the_key_it_made() {
    let w = world();
    let k2 = w.stopped_after_the_switch();
    w.mem.delete(JOURNAL_FILE).unwrap();
    assert!(resumable(w.plain.as_ref(), &w.keyring, DRIVE)
        .unwrap()
        .is_none());

    let rotated = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap())
        .expect("the manifest is K2's: the rotation goes on with K2");
    assert_eq!(rotated.drive_key, k2.id(), "not a second key");
    assert_eq!(load_drive_key(&w.keyring, DRIVE).unwrap(), Some(k2.clone()));
    assert!(repository_sealed_by(&w.mem, &k2));
    w.files_read();
    assert!(pending(w.plain.as_ref()).unwrap().is_none());
}

/// X-DELTA-AZDRIVE-KEYS-1: the journal replaced by one that is not this device's (another
/// device's rotation, or junk) is the same case.
#[test]
fn x_delta_azdrive_keys_1_a_rotation_whose_journal_is_replaced_goes_on_with_the_key_it_made() {
    let w = world();
    let k2 = w.stopped_after_the_switch();
    w.mem
        .put(
            JOURNAL_FILE,
            format!(
                r#"{{"format":"azlin-drive-key","version":1,"kind":"rotation","old":"{}","new":"{}","phase":"members"}}"#,
                w.old_key.id().to_hex(),
                "ab".repeat(16)
            )
            .as_bytes(),
        )
        .unwrap();
    assert!(pending(w.plain.as_ref()).unwrap().is_some(), "it is there");
    assert!(
        resumable(w.plain.as_ref(), &w.keyring, DRIVE)
            .unwrap()
            .is_none(),
        "and it is none of this device's"
    );
    assert!(
        lockdown_needed(w.plain.as_ref(), &w.keyring, DRIVE).unwrap(),
        "so the lockdown runs once more, which is harmless"
    );

    let rotated = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap()).unwrap();
    assert_eq!(rotated.drive_key, k2.id());
    w.files_read();
}

/// X-DELTA-AZDRIVE-KEYS-1: another device rotated the drive; this one still holds K1 and presses
/// "I was hacked". Nothing opens with its key: it is refused BEFORE the lockdown (which would
/// lock the other devices out of a drive whose key it cannot replace), and nothing is written -
/// no K2 in the keyring, no journal in the bucket.
#[test]
fn x_delta_azdrive_keys_1_a_device_whose_key_opens_no_index_is_refused_before_the_lockdown() {
    let w = world();
    // Device B has K1 and rotates the drive; the first keyring (device A) still holds K1.
    let b = MemoryKeyring::new();
    enroll(w.mem.as_ref(), &b, DRIVE, &w.old_key).unwrap();
    rotate(w.plain.clone(), &b, DRIVE, &w.provider, cheap()).unwrap();
    assert_eq!(
        load_drive_key(&w.keyring, DRIVE).unwrap(),
        Some(w.old_key.clone())
    );

    let refused = lockdown_needed(w.plain.as_ref(), &w.keyring, DRIVE);
    assert!(
        matches!(refused, Err(DriveError::Denied { .. })),
        "refused before the lockdown: {refused:?}"
    );
    let again = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap());
    assert!(matches!(again, Err(DriveError::Denied { .. })), "{again:?}");
    // The sentence goes to the dialog as it is: one space between its words (it was once written
    // with a line continuation that left runs of fourteen spaces in it).
    if let Err(DriveError::Denied { message }) = &again {
        assert!(
            !message.contains("  "),
            "runs of spaces in the refusal: {message:?}"
        );
    }
    let (previous, next) = rotation_key_entries(DRIVE);
    assert!(
        load_key_at(&w.keyring, &next).unwrap().is_none(),
        "no K2 was made"
    );
    assert!(load_key_at(&w.keyring, &previous).unwrap().is_none());
    assert!(
        pending(w.plain.as_ref()).unwrap().is_none(),
        "no journal was written"
    );
}

// ==== X-DELTA-KEYS2-2: the re-wrap of a drive over the writer's cap goes in batches ====

/// The writer's cap of these tests (bytes): a drive of 600 files weighs about 270 KB as one change
/// (a pointer is 370 bytes, a folder's tree 60 a file), so its one-commit re-wrap is far over it,
/// and a batch ([`rewrap_batch`]: 45 entries at this cap) is a quarter of it. It stands for the
/// 256 MiB of a drive of some 600,000 files.
const NARROW_CAP: u64 = 96 << 10;

/// Every entry of `index` that holds a file, with its path.
fn files_of(index: &dyn NameIndex) -> Vec<(String, IndexEntry)> {
    let mut found = Vec::new();
    let mut request = ListRequest::recursive("");
    loop {
        let page = index.list(&request).unwrap();
        found.extend(page.entries.into_iter().filter(|(_, e)| e.object.is_some()));
        match page.next {
            Some(token) => request = request.with_continuation(token),
            None => return found,
        }
    }
}

/// How many files of the drive's index (opened with `key`) have their file key wrapped by `wrapper`.
fn wrapped_by(w: &World, key: &DriveKey, wrapper: &DriveKey) -> (usize, usize) {
    let index = w.provider.open_index(DRIVE, w.plain.clone(), key).unwrap();
    let files = files_of(index.as_ref());
    let by = files
        .iter()
        .filter(|(_, e)| {
            e.object
                .as_ref()
                .is_some_and(|o| o.wrapped_key.key_id == wrapper.id())
        })
        .count();
    (by, files.len())
}

impl World {
    /// `folders` folders of `per` files each, on top of the two files of the world: every file is
    /// a put through the encrypted drive (a change of the index of its own).
    fn fill(&self, folders: usize, per: usize) {
        let drive = open_encrypted(self.plain.clone(), &self.keyring, DRIVE, &self.provider)
            .expect("the drive opens");
        for f in 0..folders {
            for n in 0..per {
                drive
                    .put(
                        &format!("f{f:02}/file{n}.txt"),
                        format!("file {f} {n}").as_bytes(),
                    )
                    .unwrap();
            }
        }
    }

    /// What the one-commit re-wrap of the drive's files would weigh at the least: the pointers.
    fn pointer_bytes(&self, key: &DriveKey) -> usize {
        let index = self
            .provider
            .open_index(DRIVE, self.plain.clone(), key)
            .unwrap();
        files_of(index.as_ref())
            .iter()
            .map(|(_, e)| crate::meta::pointer::encode(e).len())
            .sum()
    }

    fn all_read(&self, folders: usize, per: usize) {
        let drive = open_encrypted(self.plain.clone(), &self.keyring, DRIVE, &self.provider)
            .expect("the drive opens");
        assert_eq!(drive.get("notes/plan.txt").unwrap(), b"the plan");
        for f in (0..folders).step_by(7) {
            for n in (0..per).step_by(3) {
                assert_eq!(
                    drive.get(&format!("f{f:02}/file{n}.txt")).unwrap(),
                    format!("file {f} {n}").as_bytes()
                );
            }
        }
    }
}

/// X-DELTA-KEYS2-2 (the batch is sized by the writer's cap, never by the drive): one batch weighs
/// a quarter of the smaller of the cap and a compaction's biggest pack at the most, however many
/// files there are; never none.
#[test]
fn x_delta_keys2_2_a_batch_of_the_rewrap_is_sized_by_the_writers_cap() {
    use crate::meta::wal::{COMPACT_PACK_MAX, ENTRY_PACK_BYTES};
    let shipped = rewrap_batch();
    assert!(
        shipped > 1000,
        "a batch of the shipped cap is thousands of files: {shipped}"
    );
    assert!(
        shipped as u64 * ENTRY_PACK_BYTES <= COMPACT_PACK_MAX / 4,
        "a batch's pack is a quarter of a compaction's biggest at the most"
    );
    {
        let _cap = narrow_writable_max(NARROW_CAP);
        assert_eq!(rewrap_batch(), 45, "96 KiB / 4 / 540 bytes");
    }
    {
        let _cap = narrow_writable_max(1);
        assert_eq!(rewrap_batch(), 1, "never none");
    }
    assert_eq!(rewrap_batch(), shipped, "the guard gave the cap back");
}

/// X-DELTA-KEYS2-2: a rotation of a drive whose one-commit re-wrap is over the writer's cap. The
/// old code applied every entry in ONE index change: `put_sealed_pack` refused that pack AFTER the
/// index was sealed under K2 (`rotate` returned "the change names too many files at once") and
/// every retry stopped there. In batches it goes through, and no pack is over the cap.
#[test]
fn x_delta_keys2_2_a_rotation_of_a_drive_over_the_writers_cap_goes_through_in_batches() {
    let w = world();
    w.fill(60, 10);
    let pointers = w.pointer_bytes(&w.old_key);
    assert!(
        pointers as u64 > NARROW_CAP * 2,
        "premise: the pointers alone ({pointers} bytes) are over the cap, so one change of every file is"
    );

    let rotated = {
        let _cap = narrow_writable_max(NARROW_CAP);
        rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap())
            .expect("batches of the cap's size go through")
    };
    assert_eq!(rotated.rewrapped, 602, "every file of the drive");
    let new_key = load_drive_key(&w.keyring, DRIVE).unwrap().unwrap();
    assert_eq!(new_key.id(), rotated.drive_key);
    assert!(repository_sealed_by(&w.mem, &new_key));
    assert_eq!(
        wrapped_by(&w, &new_key, &new_key),
        (602, 602),
        "nothing is left on K1"
    );
    let repo = MetaRepo::open(w.mem.clone(), new_key.clone(), "checker", "Checker").unwrap();
    let biggest = repo
        .store()
        .state()
        .packs
        .iter()
        .map(|pack| pack.pack_size.max(pack.idx_size))
        .max()
        .unwrap();
    assert!(biggest <= NARROW_CAP, "no pack is over the cap: {biggest}");
    w.all_read(60, 10);
}

/// X-DELTA-KEYS2-2: the network goes between two batches. The index is sealed under K2 and half of
/// its entries are wrapped with K2 (it reads through the key chain); the same call goes on and
/// wraps only what is left.
#[test]
fn x_delta_keys2_2_a_rotation_stopped_between_two_batches_goes_on_with_the_rest() {
    let w = world();
    w.fill(60, 10);
    let k2 = w.stopped_after_the_switch();
    let _cap = narrow_writable_max(NARROW_CAP);

    // The third batch's pack is refused: two batches (90 files) landed.
    w.faulty.fail_nth_write_ending(".pack", 3, Fail::Refused);
    let stopped = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap());
    assert!(stopped.is_err(), "the third batch failed: {stopped:?}");
    let (done, total) = wrapped_by(&w, &k2, &k2);
    assert_eq!(total, 602);
    assert_eq!(done, 90, "the two batches that landed stay");
    assert_eq!(
        pending(w.plain.as_ref()).unwrap().unwrap().phase,
        Phase::Rekeyed
    );
    assert!(
        !lockdown_needed(w.plain.as_ref(), &w.keyring, DRIVE).unwrap(),
        "a rotation of this device that stopped has had its lockdown"
    );

    let rotated = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap())
        .expect("goes on where it stopped");
    assert_eq!(rotated.rewrapped, 602 - done, "only what was left");
    assert_eq!(wrapped_by(&w, &k2, &k2), (602, 602));
    assert_eq!(load_drive_key(&w.keyring, DRIVE).unwrap(), Some(k2.clone()));
    assert!(
        pending(w.plain.as_ref()).unwrap().is_none(),
        "the journal is gone"
    );
    w.all_read(60, 10);
}

/// X-DELTA-KEYS2-2: the state the old code left a drive in at the cap - journal `Rekeyed`, the
/// index sealed under K2, `drive-key` = `drive-key-previous` = K1, `drive-key-next` = K2, not one
/// file re-wrapped - and the drive opened on no device. A build that batches resumes it.
#[test]
fn x_delta_keys2_2_a_drive_stuck_at_the_rewrap_is_resumed_with_batches() {
    let w = world();
    w.fill(60, 10);
    let k2 = w.stopped_after_the_switch();
    let _cap = narrow_writable_max(NARROW_CAP);
    w.faulty.fail_nth_write_ending(".pack", 1, Fail::Refused);
    assert!(rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap()).is_err());

    // The stuck state, as the review wrote it down.
    let (previous, next) = rotation_key_entries(DRIVE);
    assert_eq!(
        pending(w.plain.as_ref()).unwrap().unwrap().phase,
        Phase::Rekeyed
    );
    assert!(repository_sealed_by(&w.mem, &k2), "IDX(K2)");
    assert_eq!(
        load_drive_key(&w.keyring, DRIVE).unwrap(),
        Some(w.old_key.clone()),
        "DK = K1"
    );
    assert_eq!(
        load_key_at(&w.keyring, &previous).unwrap(),
        Some(w.old_key.clone()),
        "P = K1"
    );
    assert_eq!(
        load_key_at(&w.keyring, &next).unwrap(),
        Some(k2.clone()),
        "N = K2"
    );
    assert_eq!(wrapped_by(&w, &k2, &k2).0, 0, "no file re-wrapped");
    assert!(
        MetaRepo::open(w.mem.clone(), w.old_key.clone(), "checker", "Checker").is_err(),
        "the index opens with the key this device holds for the drive: on no device"
    );

    let rotated = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap())
        .expect("resumes with the batched re-wrap");
    assert_eq!(rotated.rewrapped, 602);
    assert_eq!(load_drive_key(&w.keyring, DRIVE).unwrap(), Some(k2));
    w.all_read(60, 10);
}

/// X-DELTA-KEYS2-2 (the pre-flight): a drive whose index holds a pack the writer would refuse to
/// seal again (written before the writer had a cap) is refused BEFORE the lockdown, in words, with
/// nothing changed. The old code said yes to the lockdown and stopped at R4, after the other
/// devices were locked out of a drive whose key was not replaced.
#[test]
fn x_delta_keys2_2_a_pack_the_writer_refuses_is_refused_before_the_lockdown() {
    let w = world();
    assert!(
        lockdown_needed(w.plain.as_ref(), &w.keyring, DRIVE).unwrap(),
        "control: at the shipped cap the drive rotates"
    );
    let cap = narrow_writable_max(64);
    let refused = lockdown_needed(w.plain.as_ref(), &w.keyring, DRIVE);
    let Err(DriveError::Unsupported(why)) = &refused else {
        panic!("refused before the lockdown: {refused:?}");
    };
    assert!(why.contains("Nothing was changed"), "{why}");
    assert!(
        why.contains("more than an index object may be (64 bytes)"),
        "{why}"
    );
    let again = rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap());
    assert!(
        matches!(again, Err(DriveError::Unsupported(_))),
        "{again:?}"
    );

    let (previous, next) = rotation_key_entries(DRIVE);
    assert!(
        load_key_at(&w.keyring, &next).unwrap().is_none(),
        "no K2 was made"
    );
    assert!(load_key_at(&w.keyring, &previous).unwrap().is_none());
    assert!(pending(w.plain.as_ref()).unwrap().is_none(), "no journal");
    assert!(
        repository_sealed_by(&w.mem, &w.old_key),
        "the index is as it was"
    );
    drop(cap);
    w.files_read();
}

/// X-DELTA-KEYS2-1: whether a rotation of this device got as far as its keyring (the previous or the
/// next key is there). AzDrive asks it of a rotation that failed: before it, nothing of the drive
/// changed and the code typed back right stays checked; from it on the wrap may have changed.
#[test]
fn x_delta_keys2_1_a_rotation_has_begun_once_its_keys_are_in_the_keyring() {
    let w = world();
    assert!(!begun(&w.keyring, DRIVE).unwrap(), "no rotation yet");
    // A refusal before anything was written: the key permit says no (a keyring with no key).
    let empty = MemoryKeyring::new();
    assert!(rotate(w.plain.clone(), &empty, DRIVE, &w.provider, cheap()).is_err());
    assert!(
        !begun(&empty, DRIVE).unwrap(),
        "refused before its first write"
    );

    w.stopped_after_the_switch();
    assert!(
        begun(&w.keyring, DRIVE).unwrap(),
        "the keys of the try are there"
    );
    rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap()).unwrap();
    assert!(
        !begun(&w.keyring, DRIVE).unwrap(),
        "a finished rotation took them away"
    );
}

// ==== X-DELTA-KEYS3-8: the device that began a rotation opens its own drive in the window ====

/// X-DELTA-KEYS3-8: a rotation of this device stopped after R4 sealed the index under K2 (the chain step's
/// write refused: the keyring holds DK = P = K1 and N = K2, the member wrap is K1's still). `open_encrypted`
/// took K1, found the index sealed under another key, found nothing to catch up from and answered "does not
/// open with this drive's key": the drive was unreadable on the one device that holds the key it is sealed
/// under, and the other devices were locked out already. It opens with N now - the files read, through the
/// key before it where the chain does not hold it yet - and READ-ONLY: every change is refused with the
/// sentence of the state and nothing reaches the bucket (the manifest and the object list are as they were).
#[test]
fn x_delta_keys3_8_a_device_whose_own_rotation_stopped_after_the_switch_opens_its_drive_read_only()
{
    let w = world();
    let _k2 = w.stopped_after_the_switch();
    assert!(
        w.mem.get(CHAIN_KEY_FILE).is_err(),
        "premise: the chain does not hold K1 yet"
    );

    let drive = open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider)
        .expect("the key the index is sealed under is in this keyring: the drive opens");
    assert_eq!(drive.get("notes/plan.txt").unwrap(), b"the plan");
    assert_eq!(drive.get("photos/a.jpg").unwrap(), b"a photo");
    let listed = drive.list(&ListRequest::recursive("")).unwrap();
    let files: Vec<&str> = listed
        .objects
        .iter()
        .map(|object| object.key.as_str())
        .filter(|key| !key.ends_with('/'))
        .collect();
    assert_eq!(files, ["notes/plan.txt", "photos/a.jpg"], "{listed:?}");

    // Read-only: nothing that changes the drive is let through, and nothing lands.
    let manifest = w.mem.head(keys::MANIFEST).unwrap().etag;
    let names = |w: &World| -> Vec<String> {
        let mut names: Vec<String> = w.mem.objects().into_iter().map(|(name, _)| name).collect();
        names.sort();
        names
    };
    let objects = names(&w);
    for result in [
        drive
            .put("notes/new.txt", b"written in the window")
            .map(|_| ()),
        drive.delete("notes/plan.txt"),
        drive.rename("photos/a.jpg", "photos/b.jpg"),
        drive.copy("photos/a.jpg", "photos/c.jpg"),
        drive.create_folder("later/"),
    ] {
        match &result {
            Err(DriveError::Denied { message }) => {
                assert!(message.contains("not finished"), "{message}");
                assert!(message.contains("I was hacked"), "{message}");
            }
            other => panic!("a change in the window is refused: {other:?}"),
        }
    }
    let many = drive.put_many(&[crate::BatchPut::new("notes/late-1.txt", b"one")]);
    assert!(
        matches!(many[0], Err(DriveError::Denied { .. })),
        "{:?}",
        many[0]
    );
    assert_eq!(
        w.mem.head(keys::MANIFEST).unwrap().etag,
        manifest,
        "the manifest did not move"
    );
    assert_eq!(
        names(&w),
        objects,
        "no object was left behind by a refused change"
    );
    assert_eq!(
        drive.get("notes/plan.txt").unwrap(),
        b"the plan",
        "and the file is still there"
    );

    // The rotation resumes - the same call - and the drive opens as every drive does, and changes.
    rotate(w.plain.clone(), &w.keyring, DRIVE, &w.provider, cheap()).unwrap();
    let drive = open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider).unwrap();
    drive.put("notes/new.txt", b"written after it").unwrap();
    assert_eq!(drive.get("notes/new.txt").unwrap(), b"written after it");
    assert_eq!(drive.get("notes/plan.txt").unwrap(), b"the plan");
}

/// A drive whose own rotation stopped after the switch (the window of X-DELTA-KEYS3-8), as the bridge holds it: one
/// `AutoEncrypted` built once, over a keyring that another handle - AzDrive in another process - shares.
struct WindowWorld {
    mem: Arc<MemoryBucket>,
    plain: Arc<dyn Drive>,
    keyring: Arc<MemoryKeyring>,
    provider: Arc<MetaIndexProvider>,
    auto: crate::encrypted::AutoEncrypted,
}

fn window_world() -> WindowWorld {
    use crate::keyring::KeyringStore;
    let mem = Arc::new(MemoryBucket::new());
    let keyring = Arc::new(MemoryKeyring::new());
    setup_new_drive(mem.as_ref(), keyring.as_ref(), DRIVE, cheap()).unwrap();
    let faulty = Arc::new(Faulty::new(mem.clone()));
    let plain: Arc<dyn Drive> = faulty.clone();
    let provider = Arc::new(MetaIndexProvider::new(IndexProfile::in_memory("Laptop")));
    let drive = open_encrypted(plain.clone(), keyring.as_ref(), DRIVE, provider.as_ref()).unwrap();
    drive.put("notes/plan.txt", b"the plan").unwrap();
    drop(drive);
    // the rotation stops with the index sealed under K2 (the chain step refused)
    faulty.fail_write(CHAIN_KEY_FILE, Fail::Refused, 1);
    assert!(rotate(
        plain.clone(),
        keyring.as_ref(),
        DRIVE,
        provider.as_ref(),
        cheap()
    )
    .is_err());
    let auto = crate::encrypted::AutoEncrypted::new(
        plain.clone(),
        DRIVE,
        keyring.clone() as Arc<dyn KeyringStore>,
        Some(provider.clone() as Arc<dyn IndexProvider>),
    )
    .encrypted_only();
    WindowWorld {
        mem,
        plain,
        keyring,
        provider,
        auto,
    }
}

/// X-DELTA-KEYS4-3: a drive opened in the read-only window stayed that drive for the life of the process - the
/// bridge builds its `AutoEncrypted` once and never reopens it - so a rotation finished meanwhile in AzDrive left
/// every IMAP / WebDAV write refused with "finish it" until the daemon restarted. The first refusal of a change
/// drops the window drive: the rotation is finished through ANOTHER handle of the keyring (the production
/// `rotate`), and the next write lands.
#[test]
fn x_delta_keys4_3_a_window_drive_that_refused_a_write_is_dropped_and_the_next_write_lands_once_the_rotation_is_over(
) {
    let w = window_world();
    // The window: reads work, a change is refused with the sentence of the state.
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    let refused = w.auto.put("notes/new.txt", b"in the window").unwrap_err();
    let DriveError::Denied { message } = &refused else {
        panic!("a change in the window is refused: {refused:?}");
    };
    assert!(
        message.contains("not finished") && message.contains("I was hacked"),
        "{message}"
    );

    // AzDrive finishes the rotation (another process, the same keychain).
    rotate(
        w.plain.clone(),
        w.keyring.as_ref(),
        DRIVE,
        w.provider.as_ref(),
        cheap(),
    )
    .expect("the rotation resumes and ends");

    // The same `AutoEncrypted`, never told to reopen: the next write lands.
    w.auto
        .put("notes/new.txt", b"after the rotation")
        .expect("the window drive was dropped: the drive opens as every drive does");
    assert_eq!(w.auto.get("notes/new.txt").unwrap(), b"after the rotation");
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
}

/// X-DELTA-KEYS4-3: a window drive that has not refused anything yet is the window still when the rotation ended
/// behind its back: its first change is refused ONCE (that refusal is what drops it) and the next lands. Nothing
/// is read for a call that was not refused: the note is a flag in memory.
#[test]
fn x_delta_keys4_3_the_first_change_after_a_rotation_that_ended_behind_a_window_reads_is_refused_once_and_the_next_lands(
) {
    let w = window_world();
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    rotate(
        w.plain.clone(),
        w.keyring.as_ref(),
        DRIVE,
        w.provider.as_ref(),
        cheap(),
    )
    .unwrap();
    assert!(matches!(
        w.auto.put("notes/one.txt", b"1"),
        Err(DriveError::Denied { .. })
    ));
    w.auto
        .put("notes/two.txt", b"2")
        .expect("dropped by that refusal");
    assert_eq!(w.auto.get("notes/two.txt").unwrap(), b"2");
}

/// X-DELTA-KEYS4-3: a rotation that is still not finished keeps refusing with the same sentence - every refusal
/// reopens the window, which refuses again - and reads go on.
#[test]
fn x_delta_keys4_3_a_rotation_that_is_not_finished_keeps_refusing_with_the_same_sentence() {
    let w = window_world();
    let words = |result: Result<(), DriveError>| match result {
        Err(DriveError::Denied { message }) => message,
        other => panic!("a change in the window is refused: {other:?}"),
    };
    let names = |w: &WindowWorld| -> Vec<String> {
        let mut names: Vec<String> = w.mem.objects().into_iter().map(|(name, _)| name).collect();
        names.sort();
        names
    };
    let objects = names(&w);
    let first = words(w.auto.put("notes/a.txt", b"a"));
    let second = words(w.auto.put("notes/b.txt", b"b"));
    let third = words(w.auto.delete("notes/plan.txt"));
    assert_eq!(first, second);
    assert_eq!(second, third);
    assert_eq!(
        w.auto.get("notes/plan.txt").unwrap(),
        b"the plan",
        "and the files read"
    );
    assert_eq!(
        names(&w),
        objects,
        "no object was left behind by a refused change"
    );
}

/// X-DELTA-KEYS4-3: no extra bucket reads once the drive is writable - the cost of a write through the
/// `AutoEncrypted` is the cost of the same write on the drive opened directly, however many calls came before.
#[test]
fn x_delta_keys4_3_once_the_drive_is_writable_a_call_costs_no_more_than_the_drive_opened_directly()
{
    let w = window_world();
    let _ = w.auto.put("notes/refused.txt", b"x");
    rotate(
        w.plain.clone(),
        w.keyring.as_ref(),
        DRIVE,
        w.provider.as_ref(),
        cheap(),
    )
    .unwrap();
    w.auto
        .put("notes/first.txt", b"1")
        .expect("dropped and reopened");
    w.auto.put("notes/warm.txt", b"2").unwrap();
    let cost = |write: &dyn Fn()| {
        let before = w.mem.counts();
        write();
        let after = w.mem.counts();
        (
            after.reads - before.reads,
            after.heads - before.heads,
            after.lists - before.lists,
            after.conditional_reads - before.conditional_reads,
        )
    };
    let through_auto = cost(&|| w.auto.put("notes/third.txt", b"3").unwrap());
    // The same write on a drive opened directly (no window left, nothing to drop).
    let direct = open_encrypted(
        w.plain.clone(),
        w.keyring.as_ref(),
        DRIVE,
        w.provider.as_ref(),
    )
    .unwrap();
    direct.put("notes/warm-too.txt", b"2").unwrap();
    let through_direct = cost(&|| direct.put("notes/fourth.txt", b"4").unwrap());
    assert_eq!(
        through_auto, through_direct,
        "(reads, heads, lists, conditional reads) of one write: the AutoEncrypted adds none"
    );
}

/// X-DELTA-KEYS3-8: the window is the key THIS device made for its own rotation and nothing else. A device
/// that holds only the old key after another device's rotation (no `drive-key-next`) is refused as before,
/// and so is one whose `drive-key-next` is a key the index is not sealed under: the first error stands.
#[test]
fn x_delta_keys3_8_no_window_for_a_device_that_holds_no_key_the_index_is_sealed_under() {
    let w = world();
    let (lagging, a, _) = lagging_behind_a_rotation(&w);
    drop(lagging);
    // The stale device's keyring: K1 as the drive key, nothing of a rotation.
    let refused = open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider);
    assert!(refused.is_err(), "no new key here: no window");
    // A `drive-key-next` that is not the key the index is sealed under opens nothing either.
    let (_, next) = rotation_key_entries(DRIVE);
    crate::crypto::device::store_key_at(&w.keyring, &next, &DriveKey::generate().unwrap()).unwrap();
    let refused = open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider);
    assert!(
        refused.is_err(),
        "a key that does not open the index is no window"
    );
    // The device that holds the new key is not in a window at all.
    assert!(open_encrypted(w.plain.clone(), &a, DRIVE, &w.provider).is_ok());
}

// ==== X-DELTA-EDGE (E16b, T16): a device that lags behind a rotation ====

/// The drive of [`world`] while a device that opened it with K1 is still running and another device,
/// enrolled with K1, rotates it: the lagging device's open drive, the rotating device's keyring, and
/// the manifest's ETag after the rotation.
fn lagging_behind_a_rotation(w: &World) -> (Arc<dyn Drive>, MemoryKeyring, crate::ObjectInfo) {
    // The lagging device opens the drive while it is K1's ...
    let lagging: Arc<dyn Drive> = Arc::new(
        open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider)
            .expect("the drive opens with K1"),
    );
    // ... and another device, enrolled with K1, rotates it.
    let a = MemoryKeyring::new();
    enroll(w.mem.as_ref(), &a, DRIVE, &w.old_key).unwrap();
    rotate(w.plain.clone(), &a, DRIVE, &w.provider, cheap()).expect("the rotation runs");
    let manifest = w.mem.head(keys::MANIFEST).expect("the manifest is there");
    (lagging, a, manifest)
}

/// X-DELTA-EDGE (E16b, T16, the storage half, what the lagging device must NOT do). A device that
/// opened the drive with K1 and is still running when another device rotates it: its `put` and
/// `put_many` write the data object and then meet an index that is K2's. No commit lands - the manifest
/// is as it was, the file is in nobody's index - and the error is no `Transport`, which a pass retries
/// inside its budget as a network fault. A characterization test: green on the first run. What the
/// error IS is the next test's.
#[test]
fn a_device_with_the_old_key_cannot_commit_after_a_rotation() {
    let w = world();
    let (lagging, a, manifest) = lagging_behind_a_rotation(&w);
    let put = lagging.put("notes/late.txt", b"written with the old key");
    assert!(put.is_err(), "a put with the old key lands nowhere");
    assert!(
        !matches!(put, Err(DriveError::Transport(_))),
        "no network fault: {put:?}"
    );
    let items = [
        crate::BatchPut::new("notes/late-1.txt", b"one"),
        crate::BatchPut::new("notes/late-2.txt", b"two"),
    ];
    let many = lagging.put_many(&items);
    assert_eq!(many.len(), 2);
    for result in &many {
        assert!(
            result.is_err(),
            "a put_many with the old key lands nowhere: {result:?}"
        );
        assert!(
            !matches!(result, Err(DriveError::Transport(_))),
            "{result:?}"
        );
    }
    // No commit landed: the manifest is as it was, and the rotated drive lists none of the files.
    assert_eq!(
        w.mem
            .head(keys::MANIFEST)
            .expect("the manifest is there")
            .etag,
        manifest.etag,
        "the manifest did not move"
    );
    let a_drive =
        open_encrypted(w.plain.clone(), &a, DRIVE, &w.provider).expect("A opens the drive");
    for key in ["notes/late.txt", "notes/late-1.txt", "notes/late-2.txt"] {
        assert!(
            matches!(a_drive.get(key), Err(DriveError::NotFound { .. })),
            "{key} is in no index"
        );
    }
    assert_eq!(a_drive.get("notes/plan.txt").unwrap(), b"the plan");
}

/// X-DELTA-EDGE (E16b, T16, the storage half, what the lagging device is TOLD). The same device is told to
/// ask for the key - `KeyRefused`, naming the drive - so the pass says "ask for the new key" and not "a file
/// is damaged". It was red (X-TESTEDGE-A-1, closed with the typed `SealError::of_another_key`): the
/// manifest "does not open with this drive's key: sealed under another drive key" was `MetaError::Sealed`
/// and the index turned every `Sealed` into `DriveError::Corrupt`, which the kit's problem list files under
/// `hash-mismatch` ("the drive's bytes do not match their hash"). A key that opens nothing has its own type
/// now and is carried to `KeyRefused`; a changed byte stays `Corrupt` (`a_changed_byte_in_the_drives_index...`).
#[test]
fn a_device_with_the_old_key_is_told_to_ask_for_the_key_after_a_rotation() {
    let w = world();
    let (lagging, _a, _) = lagging_behind_a_rotation(&w);
    let asks_for_the_key = |result: &Result<(), DriveError>| {
        matches!(
            result,
            Err(DriveError::KeyRefused { drive, reason })
                if drive == DRIVE && reason.contains("sealed under another key")
        )
    };
    let put = lagging
        .put("notes/late.txt", b"written with the old key")
        .map(|_| ());
    assert!(
        asks_for_the_key(&put),
        "put: told to ask for the key, not that a file is damaged: {put:?}"
    );
    let many: Vec<Result<(), DriveError>> = lagging
        .put_many(&[crate::BatchPut::new("notes/late-1.txt", b"one")])
        .into_iter()
        .map(|r| r.map(|_| ()))
        .collect();
    assert!(asks_for_the_key(&many[0]), "put_many: {:?}", many[0]);
}

/// X-TESTEDGE-A-1: the same device, restarted - it OPENS the rotated drive with the key it holds and meets
/// an index sealed under another key - is told the same: the key to ask for, naming the drive, not damage.
#[test]
fn a_device_that_opens_a_rotated_drive_with_its_old_key_is_told_to_ask_for_the_key() {
    let w = world();
    let (_lagging, _a, _) = lagging_behind_a_rotation(&w);
    match open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider) {
        Err(DriveError::KeyRefused { drive, reason }) => {
            assert_eq!(drive, DRIVE);
            assert!(reason.contains("sealed under another key"), "{reason}");
        }
        other => panic!("the key to ask for, not damage: {other:?}"),
    }
}

/// X-TESTEDGE-A-1: what is NOT a wrong key stays damage. A changed byte of the drive's manifest - the key's
/// id in its header untouched - does not authenticate under the right key: `Corrupt`, as before, and no
/// key to ask for (a caller that matches `Corrupt` keeps its meaning).
#[test]
fn a_changed_byte_in_the_drives_index_is_damage_and_no_key_to_ask_for() {
    let w = world();
    let (_lagging, a, _) = lagging_behind_a_rotation(&w);
    open_encrypted(w.plain.clone(), &a, DRIVE, &w.provider)
        .expect("the key of the device that rotated opens the drive");
    let mut bytes = w.mem.get(keys::MANIFEST).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    w.mem.put(keys::MANIFEST, &bytes).unwrap();
    match open_encrypted(w.plain.clone(), &a, DRIVE, &w.provider) {
        Err(DriveError::Corrupt { reason, .. }) => {
            assert!(
                reason.contains("does not open with this drive's key"),
                "{reason}"
            );
        }
        other => panic!("a changed byte is damage: {other:?}"),
    }
}

// ==== X-EDGE-A-3 (E16b, T16, the in-flight half): a device that lags a rotation, while it is cut and after ====

/// Whether `result` is the sentence a device that holds an old key is to read of a rotated drive: the key to
/// ask for, naming the drive - not data, not damage, not a network fault.
fn asks_for_the_key<T: std::fmt::Debug>(result: &Result<T, DriveError>) -> bool {
    matches!(
        result,
        Err(DriveError::KeyRefused { drive, reason })
            if drive == DRIVE && reason.contains("sealed under another key")
    )
}

/// The data objects (the files' own, a pack among them) the bucket holds that `before` did not: their keys.
fn objects_added(bucket: &MemoryBucket, before: &[(String, Vec<u8>)]) -> Vec<String> {
    bucket
        .objects()
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| crate::crypto::ObjectId::from_bucket_key(key).is_some())
        .filter(|key| !before.iter().any(|(old, _)| old == key))
        .collect()
}

/// Every object of `before` is in the bucket as it was: nothing was deleted, nothing was written over.
fn nothing_taken_or_changed(bucket: &MemoryBucket, before: &[(String, Vec<u8>)], what: &str) {
    let now = bucket.objects();
    for (key, bytes) in before {
        match now.iter().find(|(k, _)| k == key) {
            Some((_, same)) if same == bytes => {}
            Some(_) => panic!("{what}: {key} was written over"),
            None => panic!("{what}: {key} was deleted"),
        }
    }
}

/// A rotation by a device enrolled with K1 that is cut after the index was sealed under K2 (the network goes
/// while K1 is put into the key chain), and the rest of it later: [`world`]'s lagging device holds K1 all the
/// while. The keyring of the device that rotates.
fn rotating_device(w: &World) -> MemoryKeyring {
    let a = MemoryKeyring::new();
    enroll(w.mem.as_ref(), &a, DRIVE, &w.old_key).unwrap();
    a
}

fn cut_after_the_switch(w: &World, a: &MemoryKeyring) {
    w.faulty.fail_write(CHAIN_KEY_FILE, Fail::Refused, 1);
    assert!(rotate(w.plain.clone(), a, DRIVE, &w.provider, cheap()).is_err());
    let (_, next) = rotation_key_entries(DRIVE);
    let k2 = load_key_at(a, &next)
        .unwrap()
        .expect("K2 is kept in the rotating device's keyring");
    assert!(
        repository_sealed_by(&w.mem, &k2),
        "the index is K2's now: the rotation is in flight"
    );
}

/// The reads of a device that holds K1 while another rotates the drive. Before the rotation its fresh read
/// lists the files; while the rotation is cut after the index switch, and after it ended, the same read is
/// told the key to ask for - never the listing it read before, which a copy of the index it already holds
/// could hand back; never damage; never a network fault a pass retries - and a read writes nothing and
/// deletes nothing. RED when a refresh that cannot read the drive says nothing and the copy answers.
#[test]
fn x_edge_a_3_a_device_that_lags_a_rotation_is_told_the_key_it_needs_where_it_reads_in_flight_and_after(
) {
    let w = world();
    let lagging = open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider)
        .expect("the drive opens with K1");
    let fresh = ListRequest {
        refresh: true,
        ..ListRequest::recursive("")
    };
    // The control, at the same size: before the rotation the fresh read lists the drive.
    let listed = lagging
        .list(&fresh)
        .expect("before the rotation the drive lists");
    assert!(
        listed.objects.iter().any(|o| o.key == "notes/plan.txt"),
        "{:?}",
        listed.objects.iter().map(|o| &o.key).collect::<Vec<_>>()
    );
    let a = rotating_device(&w);
    cut_after_the_switch(&w, &a);
    let in_flight = w.mem.objects();
    let told = lagging.list(&fresh);
    assert!(
        asks_for_the_key(&told),
        "in flight: the key to ask for, not the listing of the copy: {told:?}"
    );
    nothing_taken_or_changed(&w.mem, &in_flight, "a read of the rotated drive");
    assert_eq!(
        w.mem.objects().len(),
        in_flight.len(),
        "and it wrote nothing"
    );
    // The rotation goes on to its end: the same words.
    rotate(w.plain.clone(), &a, DRIVE, &w.provider, cheap()).expect("the rotation goes on");
    let done = w.mem.objects();
    let told = lagging.list(&fresh);
    assert!(asks_for_the_key(&told), "after: {told:?}");
    nothing_taken_or_changed(&w.mem, &done, "a read after the rotation");
    assert_eq!(w.mem.objects().len(), done.len(), "and it wrote nothing");
}

/// The writes and the upkeep of a device that holds K1 while another rotates the drive. It writes small files:
/// the pack goes up, its commit meets the index that is K2's and every file is told the key to ask for; the
/// pack stays in the bucket and in the device's journal, named by nobody. The upkeep of that journal a stale
/// time later cannot read the drive to prove the pack unnamed: it says so (the same words) and deletes
/// nothing, in flight and after the rotation ended - an unread drive is no empty one. The device that holds
/// the new key, over the same journal, reads the drive and answers: the key was all that was missing (in
/// shadow mode, which this drive is in, nothing is deleted yet). RED when the upkeep takes an index it
/// cannot read for one that names nothing.
#[test]
fn x_edge_a_3_a_device_that_lags_a_rotation_keeps_the_pack_it_could_not_name_and_deletes_nothing() {
    let w = world();
    let journal = TempDir::new("rotation-lagging-packs");
    let options = PackOptions::default().with_journal(journal.path().join("packs"));
    let lagging = open_encrypted(w.plain.clone(), &w.keyring, DRIVE, &w.provider)
        .expect("the drive opens with K1")
        .with_packing(options.clone());
    let a = rotating_device(&w);
    cut_after_the_switch(&w, &a);
    let before = w.mem.objects();
    let files = [("notes/late-1.txt", b"one"), ("notes/late-2.txt", b"two")];
    let items: Vec<BatchPut<'_>> = files.iter().map(|(p, b)| BatchPut::new(p, *b)).collect();
    for result in lagging.put_many(&items) {
        assert!(
            asks_for_the_key(&result),
            "a write told the key to ask for: {result:?}"
        );
    }
    let pack = objects_added(&w.mem, &before);
    assert_eq!(
        pack.len(),
        1,
        "the pack went up, and nothing else: {pack:?}"
    );
    nothing_taken_or_changed(&w.mem, &before, "the refused write");
    // The upkeep, a stale time later: it cannot read the index, so it proves nothing and deletes nothing.
    let later = now_unix() + JOURNAL_STALE_SECS + 60;
    let upkeep = lagging.recover_packs(later);
    assert!(
        asks_for_the_key(&upkeep),
        "in flight: the upkeep says it cannot read the drive and why: {upkeep:?}"
    );
    assert_eq!(objects_added(&w.mem, &before), pack, "the pack stays");
    nothing_taken_or_changed(&w.mem, &before, "the upkeep in flight");
    // The rotation ends: the same.
    rotate(w.plain.clone(), &a, DRIVE, &w.provider, cheap()).expect("the rotation goes on");
    let done = w.mem.objects();
    let upkeep = lagging.recover_packs(later);
    assert!(asks_for_the_key(&upkeep), "after: {upkeep:?}");
    nothing_taken_or_changed(&w.mem, &done, "the upkeep after the rotation");
    // The control: the key is the only thing missing - the same journal, the new key, and the upkeep answers.
    let renewed = open_encrypted(w.plain.clone(), &a, DRIVE, &w.provider)
        .expect("the device that rotated opens the drive")
        .with_packing(options);
    assert!(
        renewed.recover_packs(later).is_ok(),
        "with the new key the upkeep reads the drive"
    );
    nothing_taken_or_changed(&w.mem, &done, "the upkeep with the new key (shadow mode)");
}

// ==== X-DELTA-KEYS5-2: an `AutoEncrypted` that kept a drive past a key change finished in another process ====

/// The provider the apps' `AutoEncrypted` opens a drive with, counting what it opens: the index of a drive
/// (`open_index`, and its window twin). Everything else is the real provider's.
struct Counting {
    inner: Arc<MetaIndexProvider>,
    opens: std::sync::atomic::AtomicUsize,
}

impl Counting {
    fn opens(&self) -> usize {
        self.opens.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl IndexProvider for Counting {
    fn open_index(
        &self,
        drive: &str,
        bucket: Arc<dyn Drive>,
        drive_key: &DriveKey,
    ) -> Result<Arc<dyn NameIndex>, DriveError> {
        self.opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.open_index(drive, bucket, drive_key)
    }

    fn open_index_in_window(
        &self,
        drive: &str,
        bucket: Arc<dyn Drive>,
        drive_key: &DriveKey,
        previous: &DriveKey,
    ) -> Result<Arc<dyn NameIndex>, DriveError> {
        self.opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner
            .open_index_in_window(drive, bucket, drive_key, previous)
    }

    fn rekey(
        &self,
        drive: &str,
        bucket: Arc<dyn Drive>,
        old: &DriveKey,
        new: &DriveKey,
    ) -> Result<(), DriveError> {
        self.inner.rekey(drive, bucket, old, new)
    }

    fn packing(&self, drive: &str) -> Option<PackOptions> {
        self.inner.packing(drive)
    }

    fn reclaim_mode(&self, drive: &str) -> crate::meta::reclaim::ReclaimMode {
        self.inner.reclaim_mode(drive)
    }

    fn reclaim_standing(&self, drive: &str) -> Option<crate::encrypted::ReclaimStanding> {
        self.inner.reclaim_standing(drive)
    }

    fn purge_confirmed(
        &self,
        drive: &str,
        bucket: Arc<dyn Drive>,
        drive_key: &DriveKey,
        confirmation: &crate::meta::reclaim::PurgeConfirmation,
    ) -> Result<crate::meta::reclaim::ReclaimReport, DriveError> {
        self.inner
            .purge_confirmed(drive, bucket, drive_key, confirmation)
    }
}

/// A NORMAL drive (no rotation window) as the bridge holds it: one `AutoEncrypted`, built once over the
/// keyring that AzDrive in another process shares, opened by its first call and kept.
struct NormalWorld {
    mem: Arc<MemoryBucket>,
    plain: Arc<dyn Drive>,
    keyring: Arc<MemoryKeyring>,
    provider: Arc<MetaIndexProvider>,
    counting: Arc<Counting>,
    auto: crate::encrypted::AutoEncrypted,
}

fn normal_world() -> NormalWorld {
    use crate::keyring::KeyringStore;
    let mem = Arc::new(MemoryBucket::new());
    let keyring = Arc::new(MemoryKeyring::new());
    setup_new_drive(mem.as_ref(), keyring.as_ref(), DRIVE, cheap()).unwrap();
    let plain: Arc<dyn Drive> = mem.clone();
    let provider = Arc::new(MetaIndexProvider::new(IndexProfile::in_memory("Laptop")));
    let drive = open_encrypted(plain.clone(), keyring.as_ref(), DRIVE, provider.as_ref()).unwrap();
    drive.put("notes/plan.txt", b"the plan").unwrap();
    drop(drive);
    let counting = Arc::new(Counting {
        inner: provider.clone(),
        opens: std::sync::atomic::AtomicUsize::new(0),
    });
    let auto = crate::encrypted::AutoEncrypted::new(
        plain.clone(),
        DRIVE,
        keyring.clone() as Arc<dyn KeyringStore>,
        Some(counting.clone() as Arc<dyn IndexProvider>),
    )
    .encrypted_only();
    NormalWorld {
        mem,
        plain,
        keyring,
        provider,
        counting,
        auto,
    }
}

impl NormalWorld {
    /// AzDrive's "I was hacked: new keys" in another process with the same keychain: the production
    /// rotation, through the one keyring this world's `AutoEncrypted` reads too.
    fn rotated_through_the_same_keychain(&self) {
        rotate(
            self.plain.clone(),
            self.keyring.as_ref(),
            DRIVE,
            self.provider.as_ref(),
            cheap(),
        )
        .expect("the rotation of the other process runs to its end");
    }

    /// Another device, with a keyring of its own (it holds the key from before), rotates the drive: this
    /// computer's keychain still holds the old key.
    fn rotated_by_another_device(&self) {
        let k1 = load_drive_key(self.keyring.as_ref(), DRIVE)
            .unwrap()
            .expect("this computer's key");
        let other = MemoryKeyring::new();
        enroll(self.mem.as_ref(), &other, DRIVE, &k1).unwrap();
        rotate(
            self.plain.clone(),
            &other,
            DRIVE,
            self.provider.as_ref(),
            cheap(),
        )
        .expect("the rotation of the other device runs to its end");
    }
}

/// X-DELTA-KEYS5-2: `AutoEncrypted` kept the PRE-rotation drive too. 67f861145 drops the cached drive for the
/// read-only window after a refused change; a NORMAL drive opened with K1 stayed K1's for the life of the
/// process, so after AzDrive's rotation (R4 seals the index under K2, R9 puts K2 into the shared keychain)
/// every call answered "join it with a code" until the daemon restarted, while the keychain held the new key.
/// The call that was answered `KeyRefused` is made once more when the keyring's key is no longer the one the
/// drive was opened with: a write and a fresh read land, the drive is kept again, and one more open was made.
#[test]
fn x_delta_keys5_2_an_auto_encrypted_heals_after_a_rotation_finished_through_another_keyring_handle(
) {
    let w = normal_world();
    // The bridge's first call opens the drive with K1 and keeps it.
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    assert_eq!(w.counting.opens(), 1, "premise: opened once, kept");
    // What the kept drive is: a K1 drive. After the rotation it answers the key to ask for.
    let kept = open_encrypted(
        w.plain.clone(),
        w.keyring.as_ref(),
        DRIVE,
        w.provider.as_ref(),
    )
    .unwrap();
    w.rotated_through_the_same_keychain();
    let told = kept
        .put("notes/stale.txt", b"a write of a K1 drive")
        .map(|_| ());
    assert!(
        asks_for_the_key(&told),
        "premise: a drive kept past the rotation is refused: {told:?}"
    );
    // The same AutoEncrypted, never told to reopen:
    w.auto.put("notes/new.txt", b"after the rotation").expect(
        "the call that was refused is made again through a drive opened with the keychain's key",
    );
    let fresh = ListRequest {
        refresh: true,
        ..ListRequest::recursive("")
    };
    let listed = w.auto.list(&fresh).expect("a fresh read lands");
    assert!(
        listed.objects.iter().any(|o| o.key == "notes/new.txt"),
        "{:?}",
        listed.objects.iter().map(|o| &o.key).collect::<Vec<_>>()
    );
    assert_eq!(w.auto.get("notes/new.txt").unwrap(), b"after the rotation");
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    assert_eq!(
        w.counting.opens(),
        2,
        "one open more, and the drive is kept again after it (the later calls open nothing)"
    );
}

/// X-DELTA-KEYS5-2, the control: a refusal whose key IS the one the keyring holds is true - another device
/// rotated, this computer's keychain still holds K1 (the refusal sends it to join again) - and stays a refusal:
/// nothing is reopened for it, however often it comes.
#[test]
fn x_delta_keys5_2_a_refusal_whose_key_is_the_keyrings_stays_a_refusal_and_reopens_nothing() {
    let w = normal_world();
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    w.rotated_by_another_device();
    for round in 0..2 {
        let put = w.auto.put("notes/late.txt", b"x").map(|_| ());
        assert!(
            asks_for_the_key(&put),
            "round {round}: the refusal stands: {put:?}"
        );
    }
    assert_eq!(
        w.counting.opens(),
        1,
        "the keyring still holds the key the drive was opened with: nothing was reopened"
    );
}

/// X-DELTA-KEYS5-2: only a typed `KeyRefused` is looked at. An error that is none - here a key that is no name
/// (`InvalidKey`), answered before the index is asked - reopens nothing, though the keyring holds another key
/// than the drive was opened with; the next call that is refused heals it.
#[test]
fn x_delta_keys5_2_an_error_that_is_no_key_refusal_reopens_nothing() {
    let w = normal_world();
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    w.rotated_through_the_same_keychain();
    let bad = w.auto.put("../escape.txt", b"x").map(|_| ());
    assert!(
        bad.is_err() && !matches!(bad, Err(DriveError::KeyRefused { .. })),
        "an error that is no key refusal: {bad:?}"
    );
    assert_eq!(
        w.counting.opens(),
        1,
        "not reopened for an error that is no KeyRefused"
    );
    w.auto.put("notes/new.txt", b"x").unwrap();
    assert_eq!(w.counting.opens(), 2);
}

/// X-DELTA-KEYS5-2: never a loop. The keychain holds a key that opens nothing (an unrelated one, K3): the call
/// is refused, the drive is dropped, the open that follows is refused too - the refusal is the answer after ONE
/// more open, not another call and not another open.
#[test]
fn x_delta_keys5_2_a_refusal_that_survives_the_reopen_is_the_answer_after_one_more_open() {
    let w = normal_world();
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    w.rotated_by_another_device();
    let k3 = DriveKey::generate().unwrap();
    crate::crypto::device::store_drive_key(w.keyring.as_ref(), DRIVE, &k3).unwrap();
    let put = w.auto.put("notes/late.txt", b"x").map(|_| ());
    assert!(
        matches!(put, Err(DriveError::KeyRefused { .. })),
        "the refusal is the answer: {put:?}"
    );
    assert_eq!(
        w.counting.opens(),
        2,
        "the open of the first call, and ONE more for the call that was refused"
    );
}

/// X-DELTA-KEYS5-2, a batch: the items that were refused - before anything was done - are asked once more
/// through the fresh drive, and the batch lands.
#[test]
fn x_delta_keys5_2_a_batch_refused_by_a_replaced_drive_is_asked_once_more() {
    let w = normal_world();
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    w.rotated_through_the_same_keychain();
    let answers = w.auto.put_many(&[
        crate::BatchPut::new("notes/b1.txt", b"one"),
        crate::BatchPut::new("notes/b2.txt", b"two"),
    ]);
    assert_eq!(answers.len(), 2);
    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
    assert_eq!(w.auto.get("notes/b1.txt").unwrap(), b"one");
    assert_eq!(w.auto.get("notes/b2.txt").unwrap(), b"two");
    assert_eq!(w.counting.opens(), 2);
}

/// X-DELTA-KEYS5-2, a call that cannot be made again: an upload reads its body once, so a refusal of the
/// replaced drive is the answer - but the drive is dropped, and the next call (the caller's retry, with a body
/// of its own) lands through a fresh one.
#[test]
fn x_delta_keys5_2_a_stream_is_not_made_again_but_the_replaced_drive_is_dropped() {
    let w = normal_world();
    assert_eq!(w.auto.get("notes/plan.txt").unwrap(), b"the plan");
    w.rotated_through_the_same_keychain();
    let mut body = std::io::Cursor::new(b"streamed once".to_vec());
    let refused = w.auto.put_from("notes/s.txt", &mut body);
    assert!(
        matches!(refused, Err(DriveError::KeyRefused { .. })),
        "{refused:?}"
    );
    assert_eq!(
        w.counting.opens(),
        1,
        "the stream was read: the call is not made again, nothing was opened for it"
    );
    let mut body = std::io::Cursor::new(b"streamed again".to_vec());
    w.auto
        .put_from("notes/s.txt", &mut body)
        .expect("the retry lands through a drive opened with the keychain's key");
    assert_eq!(w.auto.get("notes/s.txt").unwrap(), b"streamed again");
    assert_eq!(w.counting.opens(), 2);
}

/// A keyring that answers like the one it holds until it is told to break: what a keychain that locks or a prompt
/// the user declines is to a call that already has its drive.
struct Breaks {
    inner: Arc<MemoryKeyring>,
    broken: std::sync::atomic::AtomicBool,
}

impl Breaks {
    fn fails(&self) -> Option<crate::keyring::KeyringError> {
        self.broken
            .load(std::sync::atomic::Ordering::SeqCst)
            .then(|| crate::keyring::KeyringError::Failed(String::from("the keychain is locked")))
    }
}

impl crate::keyring::KeyringStore for Breaks {
    fn get(&self, key: &str) -> Result<Option<String>, crate::keyring::KeyringError> {
        match self.fails() {
            Some(error) => Err(error),
            None => crate::keyring::KeyringStore::get(self.inner.as_ref(), key),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), crate::keyring::KeyringError> {
        match self.fails() {
            Some(error) => Err(error),
            None => crate::keyring::KeyringStore::set(self.inner.as_ref(), key, secret),
        }
    }

    fn delete(&self, key: &str) -> Result<(), crate::keyring::KeyringError> {
        match self.fails() {
            Some(error) => Err(error),
            None => crate::keyring::KeyringStore::delete(self.inner.as_ref(), key),
        }
    }
}

/// X-DELTA-KEYS5-2, the keyring that cannot be read: the one keyring read of the failure path is the only evidence
/// that the drive was replaced, and "unknown" is never "replaced". A refusal whose keychain cannot be read stays the
/// refusal (not the keyring's error, nothing reopened, nothing written); once the keychain answers, the next call
/// is the one that heals.
#[test]
fn x_delta_keys5_2_a_keyring_that_cannot_be_read_on_the_failure_path_leaves_the_refusal_and_reopens_nothing(
) {
    use crate::keyring::KeyringStore;
    let w = normal_world();
    let switch = Arc::new(Breaks {
        inner: w.keyring.clone(),
        broken: std::sync::atomic::AtomicBool::new(false),
    });
    let auto = crate::encrypted::AutoEncrypted::new(
        w.plain.clone(),
        DRIVE,
        switch.clone() as Arc<dyn KeyringStore>,
        Some(w.counting.clone() as Arc<dyn IndexProvider>),
    )
    .encrypted_only();
    assert_eq!(auto.get("notes/plan.txt").unwrap(), b"the plan");
    assert_eq!(w.counting.opens(), 1, "premise: opened once, kept");
    // The rotation of another process (the same keychain, read through the inner keyring).
    w.rotated_through_the_same_keychain();
    let manifest = w.mem.head(keys::MANIFEST).unwrap().etag;
    switch
        .broken
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let put = auto.put("notes/late.txt", b"x").map(|_| ());
    assert!(
        asks_for_the_key(&put),
        "the refusal stands - not the keyring's error: {put:?}"
    );
    assert_eq!(
        w.counting.opens(),
        1,
        "nothing was reopened on a failed read"
    );
    assert_eq!(
        w.mem.head(keys::MANIFEST).unwrap().etag,
        manifest,
        "and the refused call committed nothing: the manifest did not move"
    );
    // The keychain answers again: the next call heals.
    switch
        .broken
        .store(false, std::sync::atomic::Ordering::SeqCst);
    auto.put("notes/late.txt", b"x")
        .expect("the keychain holds the new key: the refused call is made again");
    assert_eq!(w.counting.opens(), 2);
}