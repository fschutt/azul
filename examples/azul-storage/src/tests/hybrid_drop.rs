//! The hybrid drop of the drive's own mail server: the key pair in the bucket sealed with the drive key,
//! what a key change does to it, and ingestion next to the Worker's AZD1 drops.

use azlin_drop::{handover, plain, seal, DropMeta, DropPublicRecord, Folder, Seeded};

use super::mem_bucket::MemBucket;
use crate::{
    crypto::{
        device::{drop_key_permit, store_drive_key},
        drops::{self, DropFolder, DropSecret, DROP_KEY_FILE},
        hybrid_drop::{
            context_of, disable, enable, forget_previous, ingest, load_key, load_previous_keys,
            previous_file, public_record, HYBRID_DROP_KEY_FILE, MAX_PREVIOUS,
        },
        keystate::Permit,
        DriveKey,
    },
    keyring::MemoryKeyring,
    Drive, DriveError,
};

const DRIVE: &str = "d_hybrid";

fn message(n: u32) -> Vec<u8> {
    format!("From: a@example.com\r\nSubject: message {n}\r\n\r\nbody {n}\r\n").into_bytes()
}

fn permit(bucket: &dyn Drive, key: &DriveKey) -> Permit {
    let keyring = MemoryKeyring::new();
    store_drive_key(&keyring, DRIVE, key).unwrap();
    drop_key_permit(bucket, &keyring, DRIVE, key)
        .expect("the permit of a device that holds the key")
}

/// What `azdrive deliver` does: a message sealed to the drive's public record, for the object `name`.
fn sealed_for(
    record: &DropPublicRecord,
    name: &str,
    meta: &DropMeta,
    raw: &[u8],
    seed: &str,
) -> Vec<u8> {
    let public = record.to_public().unwrap();
    let plain = plain::encode(meta, raw).unwrap();
    seal::seal(
        &public,
        &context_of(name),
        &plain,
        &mut Seeded::new(seed.as_bytes()),
    )
    .unwrap()
}

fn drop_name(seed: &str) -> String {
    handover::new_name(&mut Seeded::new(seed.as_bytes())).unwrap()
}

fn put_drop(
    bucket: &MemBucket,
    record: &DropPublicRecord,
    seed: &str,
    meta: &DropMeta,
    raw: &[u8],
) -> String {
    let name = drop_name(seed);
    let key = handover::object_key(&name).unwrap();
    bucket
        .put(&key, &sealed_for(record, &name, meta, raw, seed))
        .unwrap();
    key
}

#[test]
fn the_hybrid_key_lives_in_the_bucket_sealed_with_the_drive_key() {
    let bucket = MemBucket::new();
    let k1 = DriveKey::generate().unwrap();
    let record = enable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
    assert_eq!(
        enable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap(),
        record,
        "the same key again"
    );
    assert_eq!(record.suite, 5);
    assert!(
        bucket.object(DROP_KEY_FILE).is_none(),
        "the Worker's drop key file is not made"
    );
    let file_bytes = bucket.object(HYBRID_DROP_KEY_FILE).unwrap();
    let secret = load_key(&bucket, &k1, DRIVE).unwrap().unwrap();
    assert_eq!(DropPublicRecord::of(&secret.public().unwrap()), record);
    assert_eq!(
        public_record(&bucket, &k1, DRIVE).unwrap(),
        Some(record.clone())
    );
    let text = String::from_utf8(file_bytes.clone()).unwrap();
    assert!(
        !text.contains(&handover::to_hex(secret.expose())),
        "no secret in the clear"
    );

    // Another drive key is NOT "no key here, make one": the file is not its to read.
    let k2 = DriveKey::generate().unwrap();
    let refused = load_key(&bucket, &k2, DRIVE);
    assert!(
        matches!(refused, Err(DriveError::KeyRefused { .. })),
        "{refused:?}"
    );
    assert_eq!(
        bucket.object(HYBRID_DROP_KEY_FILE).unwrap(),
        file_bytes,
        "nothing was written"
    );
    // Another drive does not open it either (the context of the file).
    let moved = load_key(&bucket, &k1, "d_other");
    assert!(
        matches!(moved, Err(DriveError::Corrupt { .. })),
        "{moved:?}"
    );

    disable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
    assert!(load_key(&bucket, &k1, DRIVE).unwrap().is_none());
    assert_eq!(public_record(&bucket, &k1, DRIVE).unwrap(), None);
    disable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
}

#[test]
fn a_key_change_makes_a_new_pair_and_keeps_the_old_one_for_the_waiting_mail() {
    let bucket = MemBucket::new();
    let (k1, k2) = (DriveKey::generate().unwrap(), DriveKey::generate().unwrap());
    let first = enable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
    let waiting = put_drop(
        &bucket,
        &first,
        "waiting",
        &DropMeta::new(100, Folder::Inbox, &[]),
        &message(1),
    );

    // The step of the drive key's change: no result for the Worker's key (there is none), the hybrid one is
    // changed with it.
    let step = drops::rotate_drop_key(&bucket, &k1, &k2, DRIVE).unwrap();
    assert!(step.is_none(), "the drive has no Worker drop key");
    let second = public_record(&bucket, &k2, DRIVE).unwrap().unwrap();
    assert_ne!(second, first, "a new pair, not the old one sealed again");
    let previous = load_previous_keys(&bucket, &k2, DRIVE).unwrap();
    assert_eq!(previous.len(), 1);
    assert_eq!(DropPublicRecord::of(&previous[0].public().unwrap()), first);

    // The old drive key opens nothing any more, and never writes over what the new one sealed.
    let before = bucket.object(HYBRID_DROP_KEY_FILE).unwrap();
    let refused = enable(&permit(&MemBucket::new(), &k1), &bucket, &k1, DRIVE);
    assert!(
        matches!(refused, Err(DriveError::KeyRefused { .. })),
        "{refused:?}"
    );
    let keyring = MemoryKeyring::new();
    store_drive_key(&keyring, DRIVE, &k1).unwrap();
    let asked = drop_key_permit(&bucket, &keyring, DRIVE, &k1);
    assert!(
        matches!(asked, Err(DriveError::KeyRefused { .. })),
        "the key permit refuses a hybrid drop key file of another key: {asked:?}"
    );
    assert_eq!(bucket.object(HYBRID_DROP_KEY_FILE).unwrap(), before);

    // The same step again (a change that was stopped and is run again) changes nothing.
    drops::rotate_drop_key(&bucket, &k1, &k2, DRIVE).unwrap();
    assert_eq!(bucket.object(HYBRID_DROP_KEY_FILE).unwrap(), before);
    assert_eq!(load_previous_keys(&bucket, &k2, DRIVE).unwrap().len(), 1);

    // The mail sealed to the first pair is opened with the previous key, not the new one.
    let current = load_key(&bucket, &k2, DRIVE).unwrap().unwrap();
    let mut delivered = 0;
    let report = ingest(&bucket, &current, &mut |_| {
        delivered += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!((report.delivered, delivered), (0, 0));
    assert_eq!(report.left.len(), 1);
    assert_eq!(report.left[0].0, waiting);
    assert_eq!(report.left[0].1, "wrong-key");
    let report = ingest(&bucket, &previous[0], &mut |_| Ok(())).unwrap();
    assert_eq!(report.delivered, 1);
    assert!(bucket.object(&waiting).is_none());

    // The previous keys are forgotten once the mail is in.
    forget_previous(&bucket).unwrap();
    assert!(load_previous_keys(&bucket, &k2, DRIVE).unwrap().is_empty());
}

#[test]
fn a_drive_keeps_at_most_eight_previous_hybrid_keys() {
    let bucket = MemBucket::new();
    let mut key = DriveKey::generate().unwrap();
    enable(&permit(&bucket, &key), &bucket, &key, DRIVE).unwrap();
    let mut records = vec![public_record(&bucket, &key, DRIVE).unwrap().unwrap()];
    for _ in 0..MAX_PREVIOUS + 2 {
        let next = DriveKey::generate().unwrap();
        drops::rotate_drop_key(&bucket, &key, &next, DRIVE).unwrap();
        key = next;
        records.push(public_record(&bucket, &key, DRIVE).unwrap().unwrap());
    }
    let previous = load_previous_keys(&bucket, &key, DRIVE).unwrap();
    assert_eq!(previous.len(), MAX_PREVIOUS);
    // Newest first: the pair before the current one is first.
    let ids: Vec<DropPublicRecord> = previous
        .iter()
        .map(|k| DropPublicRecord::of(&k.public().unwrap()))
        .collect();
    let expected: Vec<DropPublicRecord> = records
        .iter()
        .rev()
        .skip(1)
        .take(MAX_PREVIOUS)
        .cloned()
        .collect();
    assert_eq!(ids, expected);
    assert!(bucket.object(&previous_file(MAX_PREVIOUS + 1)).is_none());
}

#[test]
fn a_damaged_file_is_never_replaced_and_junk_is() {
    let bucket = MemBucket::new();
    let k1 = DriveKey::generate().unwrap();
    enable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
    let good = bucket.object(HYBRID_DROP_KEY_FILE).unwrap();

    // One byte of the sealed secret changed: the file names this key and does not open.
    let mut text = String::from_utf8(good.clone()).unwrap();
    let at = text.find("\"sealed\": \"").unwrap() + "\"sealed\": \"".len();
    let flipped = if text.as_bytes()[at] == b'A' {
        "B"
    } else {
        "A"
    };
    text.replace_range(at..at + 1, flipped);
    bucket.set(HYBRID_DROP_KEY_FILE, text.clone().into_bytes());
    let loaded = load_key(&bucket, &k1, DRIVE);
    assert!(
        matches!(loaded, Err(DriveError::Corrupt { .. })),
        "{loaded:?}"
    );
    let enabled = enable(&permit(&MemBucket::new(), &k1), &bucket, &k1, DRIVE);
    assert!(
        matches!(enabled, Err(DriveError::Corrupt { .. })),
        "{enabled:?}"
    );
    let off = disable(&permit(&MemBucket::new(), &k1), &bucket, &k1, DRIVE);
    assert!(matches!(off, Err(DriveError::Corrupt { .. })), "{off:?}");
    assert_eq!(
        bucket.object(HYBRID_DROP_KEY_FILE).unwrap(),
        text.into_bytes(),
        "never written over"
    );

    // A file that is no hybrid drop key file at all is no key, and a new one takes its place.
    bucket.set(HYBRID_DROP_KEY_FILE, b"planted".to_vec());
    assert!(load_key(&bucket, &k1, DRIVE).unwrap().is_none());
    let record = enable(&permit(&MemBucket::new(), &k1), &bucket, &k1, DRIVE).unwrap();
    assert_eq!(public_record(&bucket, &k1, DRIVE).unwrap(), Some(record));

    // A file of a newer version or an unknown suite is not understood and is not written over either.
    let newer = String::from_utf8(bucket.object(HYBRID_DROP_KEY_FILE).unwrap())
        .unwrap()
        .replacen("\"version\": 1", "\"version\": 2", 1);
    bucket.set(HYBRID_DROP_KEY_FILE, newer.clone().into_bytes());
    assert!(load_key(&bucket, &k1, DRIVE).is_err());
    assert!(enable(&permit(&MemBucket::new(), &k1), &bucket, &k1, DRIVE).is_err());
    assert_eq!(
        bucket.object(HYBRID_DROP_KEY_FILE).unwrap(),
        newer.into_bytes()
    );
}

#[test]
fn ingest_files_every_hybrid_drop_once_and_leaves_what_it_cannot_open() {
    let bucket = MemBucket::new();
    let k1 = DriveKey::generate().unwrap();
    let record = enable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
    let secret = load_key(&bucket, &k1, DRIVE).unwrap().unwrap();

    let seen = vec![String::from("$seen"), String::from("$flagged")];
    let one = put_drop(
        &bucket,
        &record,
        "one",
        &DropMeta::new(100, Folder::Inbox, &seen),
        &message(1),
    );
    let two = put_drop(
        &bucket,
        &record,
        "two",
        &DropMeta::new(101, Folder::Spam, &[]),
        &message(2),
    );
    // Sealed to another key, moved to another name, and plain junk that starts like one.
    let other_record = DropPublicRecord::of(
        &azlin_drop::DropSecret::generate(&mut Seeded::new(b"other"))
            .unwrap()
            .1,
    );
    let foreign = put_drop(
        &bucket,
        &other_record,
        "foreign",
        &DropMeta::new(5, Folder::Inbox, &[]),
        &message(3),
    );
    let moved_from = drop_name("moved");
    let moved_to = handover::object_key(&drop_name("moved-to")).unwrap();
    bucket
        .put(
            &moved_to,
            &sealed_for(
                &record,
                &moved_from,
                &DropMeta::new(6, Folder::Inbox, &[]),
                &message(4),
                "moved",
            ),
        )
        .unwrap();
    let junk = handover::object_key(&drop_name("junk")).unwrap();
    bucket.put(&junk, b"AZX but not a drop").unwrap();
    // The Worker's AZD1 drop is not ours, and is left alone without a word.
    let worker = drops::new_drop_key().unwrap();
    let worker_public = DropSecret::generate().unwrap().public();
    bucket
        .put(
            &worker,
            &drops::seal_drop(
                &worker_public,
                DRIVE,
                &worker,
                9,
                DropFolder::Inbox,
                &message(5),
            )
            .unwrap(),
        )
        .unwrap();
    bucket
        .put(".azlin/drop/notes.txt", b"not a drop name")
        .unwrap();

    let mut delivered = Vec::new();
    let report = ingest(&bucket, &secret, &mut |dropped| {
        delivered.push((
            dropped.received,
            dropped.folder,
            dropped.raw.to_vec(),
            dropped.keywords.clone(),
        ));
        Ok(())
    })
    .unwrap();
    assert_eq!(report.delivered, 2);
    delivered.sort_by_key(|d| d.0);
    assert_eq!(
        delivered,
        vec![
            (100, DropFolder::Inbox, message(1), seen.clone()),
            (101, DropFolder::Spam, message(2), Vec::new()),
        ]
    );
    let mut left: Vec<(String, String)> = report.left.clone();
    left.sort();
    let mut expected = vec![
        (foreign.clone(), String::from("wrong-key")),
        (moved_to.clone(), String::from("auth")),
        (junk.clone(), String::from("truncated")),
    ];
    expected.sort();
    assert_eq!(left, expected);
    assert!(
        bucket.object(&one).is_none() && bucket.object(&two).is_none(),
        "an ingested drop is deleted"
    );
    for kept in [&foreign, &moved_to, &junk, &worker] {
        assert!(bucket.object(kept).is_some(), "{kept} stays");
    }

    // The Worker's opener leaves the hybrid drops where they are, too.
    let worker_secret = DropSecret::generate().unwrap();
    let one_more = put_drop(
        &bucket,
        &record,
        "three",
        &DropMeta::new(7, Folder::Inbox, &[]),
        &message(6),
    );
    let report = drops::ingest(&bucket, &worker_secret, DRIVE, &mut |_| Ok(())).unwrap();
    assert_eq!(report.delivered, 0);
    assert!(bucket.object(&one_more).is_some());

    // A delivery that fails stops the run and keeps the drop for the next one.
    let failed = ingest(&bucket, &secret, &mut |_| {
        Err(DriveError::Io(String::from("the drive is offline")))
    });
    assert!(matches!(failed, Err(DriveError::Io(_))));
    assert!(bucket.object(&one_more).is_some());
    let again = ingest(&bucket, &secret, &mut |_| Ok(())).unwrap();
    assert_eq!(again.delivered, 1);
    assert!(bucket.object(&one_more).is_none());
}

#[test]
fn a_drop_over_the_size_a_message_can_be_is_left_unread() {
    let bucket = MemBucket::new();
    let k1 = DriveKey::generate().unwrap();
    enable(&permit(&bucket, &k1), &bucket, &k1, DRIVE).unwrap();
    let secret = load_key(&bucket, &k1, DRIVE).unwrap().unwrap();
    let key = handover::object_key(&drop_name("big")).unwrap();
    bucket
        .put(&key, &vec![b'A'; (drops::MAX_DROP_LEN + 1) as usize])
        .unwrap();
    let gets = bucket.gets();
    let report = ingest(&bucket, &secret, &mut |_| Ok(())).unwrap();
    assert_eq!(report.delivered, 0);
    assert_eq!(
        report.left,
        vec![(key.clone(), String::from("bigger than a message can be"))]
    );
    assert_eq!(bucket.gets(), gets, "the object is not even fetched");
    assert!(bucket.object(&key).is_some());
}
