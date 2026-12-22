//! The approver list's next version, the groups that signed it, what `approvers` shows, and the
//! pairings kept in the keychain.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use azlin_pair::device::{device_id, DeviceInfo, DeviceKey, Method, Platform, SoftwareKey, Tier};
use azlin_pair::pair::PairedPhone;
use azlin_pair::{DeviceRecord, Secret32};
use azlin_proto::approval::{self, ApproverSet, ListRow};
use azlin_proto::units::UnixSecs;

use super::*;

fn phone_key(n: u8) -> SoftwareKey {
    SoftwareKey::from_seed([n; 32], Method::Face, Tier::Strong).unwrap()
}

fn record(n: u8, name: &str) -> DeviceRecord {
    let key = phone_key(n);
    DeviceRecord {
        device_id: device_id(&key.public_key()),
        info: DeviceInfo::approver(name, Platform::Ios, &key),
        endpoint_id: azlin_proto::hex(&[n; 32]),
        paired_at: azlin_proto::units::UnixSecs::new(1_792_000_000),
    }
}

fn paired_phone(n: u8, name: &str) -> PairedPhone {
    PairedPhone {
        record: record(n, name),
        pair_key: Secret32::from_bytes([n; 32]),
    }
}

fn release(n: u8) -> (azlin_proto::relkey::ReleaseKey, String) {
    azlin_proto::relkey::fixture(azlin_proto::relkey::Purpose::Release, n)
}

/// The genesis naming the phone of `n`, signed by both release keys, and those keys.
fn genesis(n: u8) -> (ListRow, Vec<String>, ApproverSet) {
    let (cur, cur_pk) = release(41);
    let (next, next_pk) = release(42);
    let p = plan(
        None,
        &ApproverEdit::Add(record(n, "Anna's iPhone")),
        UnixSecs::new(1_792_000_000),
    )
    .unwrap();
    let sigs = format!(
        "{}{}",
        approval::sign_approvers_release(&cur, &p.doc),
        approval::sign_approvers_release(&next, &p.doc)
    );
    let set = ApproverSet::parse(&p.doc).unwrap();
    (
        ListRow {
            seq: 1,
            doc: p.doc,
            sigs,
        },
        vec![cur_pk, next_pk],
        set,
    )
}

#[test]
fn the_first_list_is_the_genesis_naming_the_paired_phone() {
    let r = record(7, "Anna's iPhone");
    let p = plan(
        None,
        &ApproverEdit::Add(r.clone()),
        UnixSecs::new(1_792_000_000),
    )
    .unwrap();
    assert_eq!(p.seq, 1);
    assert!(p
        .doc
        .starts_with("azlin-approvers-v1\nseq=1\nprev_sha256=none\n"));
    assert!(p.doc.ends_with(&r.approver_line(1_792_000_000)));
    assert!(p.previous.is_empty());
    assert!(p.before.is_empty());
    assert_eq!(p.after.len(), 1);
    assert_eq!(p.after[0].device_id, r.device_id);
    let set = ApproverSet::parse(&p.doc).unwrap();
    assert_eq!(set.approvers[0].name, "Anna's iPhone");
}

#[test]
fn the_next_list_is_on_top_of_the_current_one_and_keeps_its_lines() {
    let (row, _keys, set) = genesis(7);
    let p = plan(
        Some(&set),
        &ApproverEdit::Add(record(9, "iPad")),
        UnixSecs::new(1_792_100_000),
    )
    .unwrap();
    assert_eq!(p.seq, 2);
    assert!(p.doc.contains(&format!("prev_sha256={}\n", set.sha256())));
    assert!(
        p.doc.contains(set.approvers[0].line().as_str()),
        "the first phone's line is kept byte for byte"
    );
    assert_eq!(p.previous, row.doc);
    assert_eq!((p.before.len(), p.after.len()), (1, 2));
    let next = ApproverSet::parse(&p.doc).unwrap();
    assert_eq!(next.prev_sha256.as_deref(), Some(set.sha256().as_str()));
}

#[test]
fn an_approver_is_not_added_twice_and_a_stranger_is_not_removed() {
    let (_row, _keys, set) = genesis(7);
    assert!(plan(
        Some(&set),
        &ApproverEdit::Add(record(7, "again")),
        UnixSecs::new(1)
    )
    .is_err());
    assert!(plan(
        Some(&set),
        &ApproverEdit::Remove("nobody".into()),
        UnixSecs::new(1)
    )
    .is_err());
}

#[test]
fn the_last_approver_is_never_removed_but_can_be_replaced() {
    let (_row, _keys, set) = genesis(7);
    let only = set.approvers[0].device_id.clone();
    let why = plan(
        Some(&set),
        &ApproverEdit::Remove(only.clone()),
        UnixSecs::new(1),
    )
    .unwrap_err();
    assert!(why.contains("no approver"), "{why}");
    let p = plan(
        Some(&set),
        &ApproverEdit::Replace {
            remove: only.clone(),
            add: record(9, "the new phone"),
        },
        UnixSecs::new(1),
    )
    .unwrap();
    assert_eq!(p.after.len(), 1);
    assert_eq!(p.after[0].name, "the new phone");
    assert!(!p.doc.contains(&only));
}

#[test]
fn a_record_whose_id_is_not_its_keys_or_whose_name_spans_lines_is_refused() {
    let mut r = record(7, "Phone");
    r.device_id = "0".repeat(32);
    assert!(plan(None, &ApproverEdit::Add(r), UnixSecs::new(1)).is_err());
    let mut r = record(7, "Phone");
    r.info.name = "Phone\napprover=evil".into();
    assert!(plan(None, &ApproverEdit::Add(r), UnixSecs::new(1)).is_err());
}

#[test]
fn a_kept_list_must_still_be_the_next_one_and_make_the_change() {
    let (_row, _keys, set) = genesis(7);
    let edit = ApproverEdit::Add(record(9, "iPad"));
    let p = plan(Some(&set), &edit, UnixSecs::new(1_792_100_000)).unwrap();
    assert_eq!(plan_of_doc(Some(&set), &edit, &p.doc).unwrap().doc, p.doc);
    // the list moved on meanwhile: the kept document is no longer the next one
    let moved = ApproverSet::parse(&p.doc).unwrap();
    assert!(plan_of_doc(Some(&moved), &edit, &p.doc).is_err());
    // a document that does not make this change
    assert!(plan_of_doc(Some(&set), &ApproverEdit::Add(record(11, "other")), &p.doc).is_err());
}

#[test]
fn two_groups_are_needed_and_two_approvers_are_one() {
    let (_row, keys, set) = genesis(7);
    let (cur, _) = release(41);
    let (next, _) = release(42);
    let p = plan(
        Some(&set),
        &ApproverEdit::Add(record(9, "iPad")),
        UnixSecs::new(1),
    )
    .unwrap();
    let mac = approval::sign_approvers_release(&cur, &p.doc);
    let phone = approval::sign_approvers_device(
        &approval::approval_key_from_seed([7; 32]).unwrap(),
        &set.approvers[0].device_id,
        &p.doc,
    );
    let offline = approval::sign_approvers_release(&next, &p.doc);
    assert_eq!(groups_of(&p.doc, &mac, &keys, Some(&set)).len(), 1);
    assert_eq!(approval::groups(&p.doc, &mac, &keys, Some(&set)), 1);
    let both = format!("{mac}{phone}");
    assert_eq!(approval::groups(&p.doc, &both, &keys, Some(&set)), 2);
    let named = groups_of(&p.doc, &both, &keys, Some(&set));
    assert_eq!(named.len(), 2);
    assert!(
        named.iter().any(|g| g.contains("Anna's iPhone")),
        "{named:?}"
    );
    assert!(
        named.iter().any(|g| g.starts_with("release key ")),
        "{named:?}"
    );
    let keys_only = format!("{mac}{offline}");
    assert_eq!(approval::groups(&p.doc, &keys_only, &keys, Some(&set)), 2);
    // a signature over another document names no group
    let other = plan(
        Some(&set),
        &ApproverEdit::Add(record(11, "other")),
        UnixSecs::new(1),
    )
    .unwrap();
    let wrong = approval::sign_approvers_release(&next, &other.doc);
    assert_eq!(
        groups_of(&p.doc, &format!("{mac}{wrong}"), &keys, Some(&set)).len(),
        1
    );
}

/// TESTREVIEW27 (approvers_tests.rs:157): no test had two phones sign, or one line repeated, so
/// "two approvers are one group" could break unnoticed: then two paired phones alone (one
/// person's) would change the list without a release key.
#[test]
fn two_device_signatures_count_one_group() {
    let (_row, keys, set) = genesis(7);
    let (cur, _) = release(41);
    // list 2 names two phones, 7 and 9; list 3 is signed on top of it
    let two = plan(
        Some(&set),
        &ApproverEdit::Add(record(9, "iPad")),
        UnixSecs::new(1),
    )
    .unwrap();
    let set2 = ApproverSet::parse(&two.doc).unwrap();
    assert_eq!(set2.approvers.len(), 2);
    let p = plan(
        Some(&set2),
        &ApproverEdit::Add(record(11, "Mac")),
        UnixSecs::new(2),
    )
    .unwrap();
    let phone = |n: u8| {
        approval::sign_approvers_device(
            &approval::approval_key_from_seed([n; 32]).unwrap(),
            &device_id(&phone_key(n).public_key()),
            &p.doc,
        )
    };
    let (p7, p9) = (phone(7), phone(9));
    // each phone's signature holds on its own
    assert_eq!(approval::groups(&p.doc, &p7, &keys, Some(&set2)), 1);
    assert_eq!(approval::groups(&p.doc, &p9, &keys, Some(&set2)), 1);
    // both phones are one group: never enough without a release key
    let phones = format!("{p7}{p9}");
    assert_eq!(approval::groups(&p.doc, &phones, &keys, Some(&set2)), 1);
    assert_eq!(groups_of(&p.doc, &phones, &keys, Some(&set2)).len(), 1);
    // one line twice is one group too
    let mac = approval::sign_approvers_release(&cur, &p.doc);
    assert_eq!(
        approval::groups(&p.doc, &format!("{mac}{mac}"), &keys, Some(&set2)),
        1
    );
    assert_eq!(
        approval::groups(&p.doc, &format!("{p7}{p7}"), &keys, Some(&set2)),
        1
    );
    // a phone and a release key are two
    assert_eq!(
        approval::groups(&p.doc, &format!("{mac}{p9}"), &keys, Some(&set2)),
        2
    );
}

#[test]
fn the_view_shows_the_list_the_chain_reaches_and_which_paired_phones_approve() {
    let (row, keys, set) = genesis(7);
    let (cur, _) = release(41);
    let p = plan(
        Some(&set),
        &ApproverEdit::Add(record(9, "iPad")),
        UnixSecs::new(1),
    )
    .unwrap();
    // list 2 carries one group only: the chain stops at list 1
    let weak = ListRow {
        seq: 2,
        doc: p.doc.clone(),
        sigs: approval::sign_approvers_release(&cur, &p.doc),
    };
    let phones = vec![paired_phone(7, "Anna's iPhone"), paired_phone(9, "iPad")];
    let v = view(
        &[row, weak],
        &keys,
        &phones,
        ("mac-id".into(), "AzCtl".into()),
    );
    let current = v.current.unwrap();
    assert_eq!(current.seq, 1);
    assert_eq!(current.sha256, set.sha256());
    assert_eq!(current.approvers.len(), 1);
    assert!(current.approvers[0].paired);
    assert!(v.problem.unwrap().contains("list 2"));
    let in_list: Vec<(String, bool)> = v
        .paired
        .iter()
        .map(|p| (p.name.clone(), p.in_list))
        .collect();
    assert_eq!(
        in_list,
        vec![
            ("Anna's iPhone".to_string(), true),
            ("iPad".to_string(), false)
        ]
    );
    assert_eq!(
        (v.this_computer.as_str(), v.this_name.as_str()),
        ("mac-id", "AzCtl")
    );
}

#[test]
fn before_the_genesis_there_is_no_list_and_no_problem() {
    let v = view(
        &[],
        &[],
        &[paired_phone(7, "Phone")],
        ("m".into(), "AzCtl".into()),
    );
    assert!(v.current.is_none());
    assert!(v.problem.is_none());
    assert_eq!(v.paired.len(), 1);
    assert!(!v.paired[0].in_list);
}

#[test]
fn a_genesis_without_both_release_keys_is_a_problem() {
    let (mut row, keys, _set) = genesis(7);
    let (cur, _) = release(41);
    row.sigs = approval::sign_approvers_release(&cur, &row.doc);
    let v = view(&[row], &keys, &[], ("m".into(), "AzCtl".into()));
    assert!(v.current.is_none());
    assert!(v.problem.is_some());
}

#[test]
fn only_paired_phones_in_the_list_with_the_same_key_are_asked() {
    let (_row, _keys, set) = genesis(7);
    let mut stolen_id = paired_phone(9, "impostor");
    stolen_id.record.device_id = set.approvers[0].device_id.clone();
    let phones = vec![
        paired_phone(7, "Anna's iPhone"),
        paired_phone(11, "not in the list"),
        stolen_id,
    ];
    assert_eq!(
        eligible_in(&set, &phones),
        vec![set.approvers[0].device_id.clone()]
    );
    assert!(eligible_or_refuse(&set, &[]).is_err());
}

/// A key store in memory for the pairings.
#[derive(Default)]
struct Memory(Mutex<BTreeMap<String, String>>);

impl super::super::keychain::KeyStore for Memory {
    fn get(&self, name: &str) -> Option<String> {
        self.0.lock().unwrap().get(name).cloned()
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), value.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
    fn confirm(&self, _reason: &str) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_pairing_is_kept_in_the_keychain_replaced_by_a_new_one_and_forgotten_on_request() {
    let k = Arc::new(super::super::keychain::Keyring::new(Arc::new(
        Memory::default(),
    )));
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_keyring(k);
    let (_run, _entered) = crate::ctx::begin(io);
    assert!(paired().is_empty());
    keep_paired(paired_phone(7, "Phone")).unwrap();
    keep_paired(paired_phone(9, "iPad")).unwrap();
    // pairing the same phone again replaces its record and key
    let mut again = paired_phone(7, "Phone, renamed");
    again.pair_key = Secret32::from_bytes([1; 32]);
    keep_paired(again.clone()).unwrap();
    let all = paired();
    assert_eq!(all.len(), 2);
    assert!(all.contains(&again));
    assert!(forget(&again.record.device_id).unwrap());
    assert!(!forget(&again.record.device_id).unwrap());
    assert_eq!(paired().len(), 1);
    // this computer's key is made once and kept
    let key = endpoint_key().unwrap();
    assert_eq!(endpoint_key().unwrap(), key);
    assert_eq!(device_id_of(&key).len(), 32);
    assert_eq!(this_name(), DEFAULT_NAME);
}

#[test]
fn the_endpoint_id_is_the_ed25519_key_iroh_derives() {
    let key = Secret32::from_bytes([3; 32]);
    let id = endpoint_id_of(&key);
    assert_eq!(
        id,
        ed25519_dalek::SigningKey::from_bytes(&[3; 32])
            .verifying_key()
            .to_bytes()
    );
    assert_eq!(device_id_of(&key), device_id(&id));
}

#[test]
fn a_wait_that_ends_without_an_answer_says_so_in_plain_words() {
    use azlin_pair::approve::Verdict;
    assert_eq!(
        AskOutcome::of(Err(PairError::Timeout), false),
        AskOutcome::TimedOut {
            phone_connected: false
        }
    );
    assert_eq!(
        AskOutcome::of(Err(PairError::RefusedHere), true),
        AskOutcome::Cancelled
    );
    assert!(matches!(
        AskOutcome::of(Err(PairError::BadSignature), true),
        AskOutcome::Unverified { .. }
    ));
    let refused = Verdict::Refused {
        device_id: "d".into(),
        name: "Phone".into(),
        text: String::new(),
    };
    assert_eq!(
        AskOutcome::of(Ok(refused), true),
        AskOutcome::Refused { by: "Phone".into() }
    );
}

#[test]
fn the_activation_fields_are_the_statements_image_lines_in_order() {
    use azlin_proto::image::{Artifact, Channel, CoveredProfile, ImageManifest, FORMAT};
    let m = ImageManifest {
        format: FORMAT.into(),
        image_slug: "generic-x86-v1".into(),
        version: "v1.2.0".into(),
        arch: "x86".into(),
        cpu_baseline: "v1".into(),
        commit: "c0ffee".into(),
        source_date_epoch: 1,
        inputs: Default::default(),
        channel: Channel::Release,
        approvers_min: 1,
        trust: None,
        floor: Some("v1.1.0".into()),
        min_from: Some("v1.0.0".into()),
        drivers: vec![],
        firmware: vec![],
        profiles: vec![CoveredProfile {
            slug: "qemu-x86-v1-virtio".into(),
            devices_sha256: "0".repeat(64),
        }],
        artifacts: vec![Artifact::of("kernel", b"kernel")],
    };
    let bytes = m.to_bytes();
    let f = super::super::image::activation_fields(&m, &bytes, "5c1e0000", 1_800_000_000);
    let keys: Vec<&str> = f.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, azlin_pair::approve::IMAGE_KEYS);
    assert_eq!(f[3].1, "release");
    assert_eq!(f[5].1, ImageManifest::sha256_of(&bytes));
    assert_eq!(f[7].1, "1800000000");
}

/// ARCH28 AR3-2 / REVIEW28 C1-12: `endpoint_key` read the pairing key with `keychain::get`, which
/// says none for a keychain that could not be read (locked, a cancelled prompt): it made a new
/// key and stored it over the one there, and every paired phone dialled a public half this
/// computer no longer had. A keychain that cannot say stops the call with its reason; a stored
/// value that does not read as a key is kept as it is, never replaced.
#[test]
fn c1_12_the_pairing_key_is_never_replaced_when_the_keychain_cannot_say_what_it_holds() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::keychain::KeyStore;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    // the keychain holds none: the key is made on first use
    let key = endpoint_key().expect("the first use makes the key");
    let held = store.held(ENDPOINT_KEY).expect("the key is stored");
    let writes = store.writes();

    store.lock_up(true);
    let e = endpoint_key().expect_err(
        "C1-12: a keychain that could not be read was taken for one without a pairing key",
    );
    let said = format!("{e:#}");
    assert!(said.contains(LOCKED), "{said}");
    assert_eq!(
        super::super::out::kind_of(&e),
        super::super::out::FAILED,
        "{said}"
    );
    assert_eq!(
        store.held(ENDPOINT_KEY).as_deref(),
        Some(held.as_str()),
        "C1-12: the pairing key was written over"
    );
    assert_eq!(store.writes(), writes);

    store.lock_up(false);
    assert_eq!(endpoint_key().unwrap(), key, "still the first key");

    // a value that is no key is the owner's to look at, not ours to replace
    store.set(ENDPOINT_KEY, "not a key").unwrap();
    let writes = store.writes();
    let e = endpoint_key().expect_err("a stored value that does not read as a key");
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    assert_eq!(store.held(ENDPOINT_KEY).as_deref(), Some("not a key"));
    assert_eq!(store.writes(), writes);
}

/// C1-12, `keep_paired`: the paired phones read as an empty list when the keychain could not be
/// read (or the value did not parse), and the list written back held the new phone alone.
#[test]
fn c1_12_a_pairing_joins_the_stored_ones_or_is_refused_never_replacing_them() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::keychain::KeyStore;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    keep_paired(paired_phone(7, "Phone")).unwrap();
    keep_paired(paired_phone(9, "iPad")).unwrap();
    let held = store.held(PHONES).expect("the pairings are stored");
    let writes = store.writes();

    store.lock_up(true);
    let r = keep_paired(paired_phone(11, "New phone"));
    let e =
        r.expect_err("C1-12: the stored pairings read as none, and the new phone replaced them");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(
        store.held(PHONES).as_deref(),
        Some(held.as_str()),
        "C1-12: the pairings were written over"
    );
    assert_eq!(store.writes(), writes);
    // forgetting one reads the list too: refused, not "it was not paired"
    let e = forget(&paired_phone(7, "Phone").record.device_id)
        .expect_err("a list that cannot be read has no phone to forget");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");

    store.lock_up(false);
    keep_paired(paired_phone(11, "New phone")).unwrap();
    assert_eq!(paired().len(), 3, "the new phone joined the two");

    // a stored list that does not parse is kept as it is
    store.set(PHONES, "{not json").unwrap();
    let writes = store.writes();
    let e = keep_paired(paired_phone(13, "Another"))
        .expect_err("a list that does not read is no empty list");
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    assert_eq!(store.held(PHONES).as_deref(), Some("{not json"));
    assert_eq!(store.writes(), writes);
}

/// ARCH29 C4 (W4b): this computer's name is written after a strict read of its entry: a keychain
/// that cannot read it keeps the name it holds (the blind `set` wrote over it).
#[test]
fn arch29_c4_a_name_is_written_only_after_the_keychain_read_its_entry() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::keychain::KeyStore;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    store.set(NAME, "Old name").unwrap();
    store.lock_up_item(Some(NAME));
    let writes = store.writes();
    let e = set_name("New name").expect_err("the entry did not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(store.held(NAME).as_deref(), Some("Old name"));
    assert_eq!(store.writes(), writes);
    store.lock_up_item(None);
    set_name("New name").unwrap();
    assert_eq!(store.held(NAME).as_deref(), Some("New name"));
}

/// X-DELTA-STRUCT-KIT-8 at the paired phones. `keep_paired` read the list, added a phone and wrote
/// the whole list back after a second read it threw away: a phone that another azctl (the window's
/// job and a terminal) paired in between was lost. The write goes through the witness of the read
/// now, so a list that changed since is refused with the other run's phones in place; `forget`
/// is the same read-modify-write.
#[test]
fn x_delta_struct_kit_8_a_phone_another_azctl_paired_meanwhile_is_not_lost_by_keep_paired_or_forget(
) {
    use super::super::keychain::seal_tests::Racing;
    let store = Racing::new();
    let (_run, _entered) = crate::ctx::begin(store.io());
    keep_paired(paired_phone(7, "Phone")).unwrap();
    // the other azctl pairs its phone right after this run read the list
    let theirs =
        serde_json::to_string(&[paired_phone(7, "Phone"), paired_phone(11, "Theirs")]).unwrap();
    store.then_another_run_sets(PHONES, PHONES, &theirs);
    let e = keep_paired(paired_phone(9, "iPad")).expect_err("the list changed since it was read");
    let said = format!("{e:#}");
    assert!(
        said.contains("did not take the paired phones")
            && said.contains("changed in the key store since"),
        "{said}"
    );
    assert_eq!(
        store.held(PHONES).as_deref(),
        Some(theirs.as_str()),
        "the other azctl's phone is not lost"
    );
    // the run again joins the stored ones
    keep_paired(paired_phone(9, "iPad")).unwrap();
    assert_eq!(paired().len(), 3);
    // forgetting reads and writes the list the same way
    let with_another = serde_json::to_string(&[
        paired_phone(7, "Phone"),
        paired_phone(11, "Theirs"),
        paired_phone(9, "iPad"),
        paired_phone(13, "Another"),
    ])
    .unwrap();
    store.then_another_run_sets(PHONES, PHONES, &with_another);
    let e = forget(&paired_phone(9, "iPad").record.device_id)
        .expect_err("the list changed since it was read");
    assert!(
        format!("{e:#}").contains("changed in the key store since"),
        "{e:#}"
    );
    assert_eq!(store.held(PHONES).as_deref(), Some(with_another.as_str()));
    // and with nobody racing the same calls work as they always did
    assert!(forget(&paired_phone(9, "iPad").record.device_id).unwrap());
    assert_eq!(paired().len(), 3, "7, 11 and 13 are left");
}

/// A stand-in for a phone gets into no list of a release build: not by a new plan, and not by a list
/// that a dev build kept and the next key signed in between.
#[test]
fn a_stand_in_gets_into_no_list_of_a_release_build() {
    let mut r = record(7, "Stand-in");
    assert!(no_stand_in(&r, false).is_ok(), "a phone");
    r.info.tier = Tier::Test;
    assert!(no_stand_in(&r, true).is_ok(), "a dev build's drill");
    assert!(no_stand_in(&r, false).is_err());
    let doc = approval::approvers_document(1, None, &[r.approver(1)]);
    let edit = ApproverEdit::Add(r);
    let dev = cfg!(feature = "dev");
    assert_eq!(plan(None, &edit, UnixSecs::new(1)).is_ok(), dev);
    assert_eq!(plan_of_doc(None, &edit, &doc).is_ok(), dev, "the kept list");
}

/// The offline machine shows whom it signs for: number, what it follows, every approver with the id a
/// person finds on the phone.
#[test]
fn a_list_is_shown_whole_before_it_is_signed() {
    let (_, _, set) = genesis(7);
    let p = plan(
        Some(&set),
        &ApproverEdit::Add(record(9, "iPad")),
        UnixSecs::new(1),
    )
    .unwrap();
    let words = list_words(&p.doc).unwrap().join("\n");
    assert!(
        words.contains("approver list 2") && words.contains(&set.sha256()),
        "{words}"
    );
    for r in [record(7, "Anna's iPhone"), record(9, "iPad")] {
        assert!(
            words.contains(&r.device_id) && words.contains(&r.info.name),
            "{words}"
        );
    }
    // the id of one phone beside the key of another, and a name that writes over the screen
    let mut other = record(9, "iPad").approver(1);
    other.device_id = record(7, "x").device_id;
    assert!(list_words(&approval::approvers_document(1, None, &[other])).is_err());
    let mut sly = record(9, "iPad").approver(1);
    sly.name = "iPad\u{1b}[8m".into();
    assert!(list_words(&approval::approvers_document(1, None, &[sly])).is_err());
}

/// A kept list went to another machine and back: one approver more, or another key under the name of
/// the phone that was asked for, and it is not the list of this change.
#[test]
fn a_kept_list_with_anybody_else_on_it_is_refused() {
    let (_, _, set) = genesis(7);
    let new = record(9, "iPad");
    let edit = ApproverEdit::Add(new.clone());
    let with = |more: Vec<approval::Approver>| {
        let mut all = set.approvers.clone();
        all.extend(more);
        approval::approvers_document(2, Some(&set.sha256()), &all)
    };
    assert!(
        plan_of_doc(Some(&set), &edit, &with(vec![new.approver(5)])).is_ok(),
        "another time"
    );
    let thief = record(13, "Backup phone").approver(5);
    let why = plan_of_doc(
        Some(&set),
        &edit,
        &with(vec![new.approver(5), thief.clone()]),
    )
    .unwrap_err();
    assert!(why.contains("Backup phone"), "{why}");
    let mut swapped = new.approver(5);
    swapped.public_key = thief.public_key;
    assert!(
        plan_of_doc(Some(&set), &edit, &with(vec![swapped])).is_err(),
        "another key"
    );
}

/// A list is stored, and an image goes live, only when every server in use can follow. The phone is
/// lost while a rotation from (41, 42) to (42, 43) is on its way: a list with the old pair's
/// signatures strands the servers that are updated, one with the new pair's those that are not.
#[test]
fn a_list_that_strands_a_server_is_not_stored_and_such_an_image_does_not_go_live() {
    use super::super::image::{fixture_manifest, servers_follow};
    use azlin_proto::image::Trust;
    let (g, old_keys, set) = genesis(7);
    let ((k1, _), (k2, k2_pk), (k3, k3_pk)) = (release(41), release(42), release(43));
    let anchor = approval::Anchor::of(&[g.clone()], &set).unwrap().text();
    let image = |version: &str, keys: Vec<String>, lists: Vec<String>| {
        let mut m = fixture_manifest(version);
        m.trust = Some(Trust {
            release_keys: keys,
            approver_lists: lists,
        });
        m
    };
    let old = image("v1.0.0", old_keys, vec![]);
    let new = image("v1.1.0", vec![k2_pk, k3_pk], vec![anchor.clone()]);
    let edit = ApproverEdit::Replace {
        remove: set.approvers[0].device_id.clone(),
        add: record(9, "new"),
    };
    let doc = plan(Some(&set), &edit, UnixSecs::new(2)).unwrap().doc;
    let rows = |keys: &[&azlin_proto::relkey::ReleaseKey]| {
        let sigs = keys
            .iter()
            .map(|k| approval::sign_approvers_release(k, &doc))
            .collect();
        vec![
            g.clone(),
            ListRow {
                seq: 2,
                doc: doc.clone(),
                sigs,
            },
        ]
    };
    let both = [old.clone(), new.clone()];
    let by_old = every_server_follows(&both, &rows(&[&k1, &k2])).unwrap_err();
    assert!(by_old.contains("v1.1.0"), "{by_old}");
    let by_new = every_server_follows(&both, &rows(&[&k2, &k3])).unwrap_err();
    assert!(by_new.contains("v1.0.0"), "{by_new}");
    assert_eq!(every_server_follows(&both, &rows(&[&k1, &k2, &k3])), Ok(()));
    assert_eq!(
        every_server_follows(&[new.clone()], &rows(&[&k2, &k3])),
        Ok(()),
        "all updated"
    );
    assert_eq!(
        every_server_follows(&[fixture_manifest("v0")], &rows(&[&k2])),
        Ok(()),
        "a dev image"
    );
    // the image: with the list it was built with it goes live, without, or with one key, it does not
    let lists = [g];
    assert_eq!(servers_follow(&new, &lists), Ok(()));
    let mut bad = new.clone();
    bad.trust = None;
    assert!(servers_follow(&bad, &lists).is_err());
    let keys = new.trust.clone().unwrap().release_keys;
    assert!(servers_follow(&image("v1.1.0", keys.clone(), vec![]), &lists).is_err());
    assert!(servers_follow(&image("v1.1.0", keys[..1].to_vec(), vec![anchor]), &lists).is_err());
}
