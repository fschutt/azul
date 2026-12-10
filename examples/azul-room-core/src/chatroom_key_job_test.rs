//! A new room key is sealed off the thread that asks for it (CRYPTO-43c): the room makes a job
//! that holds the key and the members' keys, and the copies are sealed where the job runs. Test
//! seeds only.

use std::time::Instant;

use super::*;
use crate::crypto::{random_id, Invite};

pub(super) const NOW: u64 = 1_760_000_000_000;

pub(super) fn seed_of(first: u8) -> [u8; 32] {
    let mut seed = [0u8; 32];
    seed[0] = first;
    seed[31] = 0x6b;
    seed
}

fn member_of(keys: &Identity, device: &str) -> Member {
    Member {
        device: device.to_string(),
        dh: String::new(),
        kem: keys.kem().to_string(),
        sig_pk: keys.sig_pk().to_string(),
        name: String::new(),
        safety_code: String::new(),
        ts: 0,
        admitted_by: None,
    }
}

/// A room that `me` is a member of with the link, ready to make a new key for `others`: members
/// that are no real devices but hold the keys of real ones (a room of 100 needs no 100 identities).
pub(super) fn room_with(me: &Identity, others: &[(String, &Identity)]) -> ChatRoom {
    let room = random_id().unwrap();
    let invite = Invite::generate(&room).unwrap();
    room_in(&room, invite, me, others)
}

/// The same for a room that is already named: two devices of one room make theirs with this.
pub(super) fn room_in(room: &str, invite: Invite, me: &Identity, others: &[(String, &Identity)]) -> ChatRoom {
    let mut chat = ChatRoom::new("http://meet.test", room, "", RoomKind::Chat, Some(invite), "Ada");
    chat.state = Membership::Member;
    chat.rotate = true;
    chat.members_read_at = Some(NOW);
    chat.members.insert(me.device().to_string(), member_of(me, me.device()));
    chat.known.insert(me.device().to_string(), member_of(me, me.device()));
    for (device, keys) in others {
        chat.members.insert(device.clone(), member_of(keys, device));
        chat.known.insert(device.clone(), member_of(keys, device));
    }
    chat
}

/// `count - 1` members with made-up device ids that share the keys of three real identities.
fn crowd(count: usize, keys: &[Identity]) -> Vec<(String, &Identity)> {
    (0..count - 1).map(|i| (format!("{:064x}", i + 1), &keys[i % keys.len()])).collect()
}

fn three_identities() -> Vec<Identity> {
    (2..5).map(|i| Identity::from_seed_v2(seed_of(i)).unwrap()).collect()
}

#[test]
fn a_key_for_100_members_is_a_job_that_the_room_does_not_seal() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let keys = three_identities();
    let others = crowd(100, &keys);
    let mut chat = room_with(&me, &others);
    let asked = Instant::now();
    let work = chat.next_work(&me, NOW, 1000, true).expect("a key is due");
    let asked = asked.elapsed();
    let Work::Key(job) = work else {
        panic!("a key job, not a request");
    };
    assert_eq!(job.members(), 100);
    assert_eq!(job.path, format!("/rooms/{}/keys", chat.room));
    // The room keeps the key as the one in flight, as it does when it seals the copies itself.
    assert!(chat.pending_key.is_some(), "the key is held until the answer");
    assert_eq!(chat.in_flight.as_ref().map(|(what, _)| what.clone()), Some(job.what.clone()));
    assert!(chat.next_work(&me, NOW + 1000, 0, true).is_none(), "no other request while the key is out");
    assert!(chat.next_call(&me, NOW + 1000, 0).is_none());

    // The copies are sealed where the job runs: another thread than this one.
    let caller = std::thread::current().id();
    let sealing = Instant::now();
    let (ran_on, built) = std::thread::spawn(move || (std::thread::current().id(), job.build())).join().expect("the thread");
    let sealing = sealing.elapsed();
    assert_ne!(ran_on, caller);
    let call = built.expect("the copies sealed");
    assert!(call.signed && call.method == "POST");
    let body: serde_json::Value = serde_json::from_slice(&call.body).expect("JSON");
    assert_eq!(body["envelopes"].as_array().map(Vec::len), Some(100));
    assert_eq!(body["members"].as_array().map(Vec::len), Some(100));
    // Asking for the key costs one signature and a draw; sealing 100 copies costs 100 of the
    // slow part (P-384 and ML-KEM-1024). A bound that holds in a debug build and in a release one.
    assert!(
        asked * 5 < sealing,
        "asking took {asked:?}, sealing 100 copies took {sealing:?}: the room still does the work"
    );
}

#[test]
fn the_answer_to_a_key_sealed_off_the_thread_is_taken_as_before() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let keys = three_identities();
    let others = crowd(5, &keys);
    let mut chat = room_with(&me, &others);
    let Some(Work::Key(job)) = chat.next_work(&me, NOW, 1000, true) else {
        panic!("a key job");
    };
    let call = job.build().expect("sealed");
    let changes = chat.on_answer(&me, &call.what, Some(201), "{}", NOW + 10);
    assert_eq!(changes.keys.len(), 1);
    assert!(changes.keys[0].made_here);
    assert_eq!(changes.keys[0].members, 5);
    assert!(!chat.rotate, "the rotation is done");
    assert!(chat.pending_key.is_none() && chat.in_flight.is_none());
    assert!(chat.keys.contains_key(&changes.keys[0].key_id), "the key is held now");
}

#[test]
fn a_key_not_asked_to_defer_is_sealed_by_the_room_as_before() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let keys = three_identities();
    let others = crowd(3, &keys);
    let mut chat = room_with(&me, &others);
    let Some(Work::Call(call)) = chat.next_work(&me, NOW, 1000, false) else {
        panic!("a request that is ready");
    };
    assert_eq!(call.path, format!("/rooms/{}/keys", chat.room));
    let body: serde_json::Value = serde_json::from_slice(&call.body).expect("JSON");
    assert_eq!(body["envelopes"].as_array().map(Vec::len), Some(3));
    assert!(chat.pending_key.is_some());

    // `next_call` is the same thing.
    let mut again = room_with(&me, &others);
    let call = again.next_call(&me, NOW, 1000).expect("a request");
    let body: serde_json::Value = serde_json::from_slice(&call.body).expect("JSON");
    assert_eq!(body["envelopes"].as_array().map(Vec::len), Some(3));
}

#[test]
fn a_copy_sealed_off_the_thread_opens_for_its_member_with_the_key_and_the_secret() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let ben = Identity::from_seed_v2(seed_of(2)).unwrap();
    let others = vec![(ben.device().to_string(), &ben)];
    let mut chat = room_with(&me, &others);
    let secret = chat.invite.as_ref().expect("the link").secret().to_string();
    let Some(Work::Key(job)) = chat.next_work(&me, NOW, 1000, true) else {
        panic!("a key job");
    };
    let call = std::thread::spawn(move || job.build()).join().expect("the thread").expect("sealed");
    let body: serde_json::Value = serde_json::from_slice(&call.body).expect("JSON");
    let key_id = body["key_id"].as_str().expect("key id").to_string();
    let epoch = body["epoch"].as_u64().expect("epoch");
    let sealed = body["envelopes"]
        .as_array()
        .and_then(|all| all.iter().find(|e| e["recipient"] == ben.device()))
        .and_then(|e| e["sealed"].as_str())
        .expect("Ben's copy");
    let (key, opened_secret) = crypto::open_key(&ben, &chat.room, &key_id, epoch, me.device(), sealed).expect("Ben opens it");
    assert_eq!(key.id(), key_id);
    assert_eq!(opened_secret.as_str(), secret);
    // The signature of the record of the key is the one the room would have made itself.
    let members = vec![me.device().to_string(), ben.device().to_string()];
    assert!(strong::verify_set(me.device(), me.sig_pk(), body["sig"].as_str().expect("sig"), &strong::key_input(&chat.room, &key_id, epoch, &members)));
}

#[test]
fn a_request_signed_by_the_signer_of_an_identity_has_the_headers_of_the_identity() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let signer = me.request_signer();
    let from_identity = me.request_headers("POST", "/rooms/x/keys", NOW, b"{\"a\":1}");
    let from_signer = signer.headers("POST", "/rooms/x/keys", NOW, b"{\"a\":1}");
    assert_eq!(from_identity, from_signer, "Ed25519 signs the same bytes the same way");
    assert!(crypto::verify(
        &from_signer[0].1,
        &from_signer[2].1,
        &crypto::request_input("POST", "/rooms/x/keys", NOW, b"{\"a\":1}")
    ));
}

#[test]
fn a_sealed_copy_with_a_secret_of_260_bits_is_the_length_the_estimate_counts() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let ben = Identity::from_seed_v2(seed_of(2)).unwrap();
    let others = vec![(ben.device().to_string(), &ben)];
    let mut chat = room_with(&me, &others);
    assert_eq!(chat.invite.as_ref().expect("the link").secret().len(), 52, "a new link has 260 bits");
    let Some(Work::Key(job)) = chat.next_work(&me, NOW, 1000, true) else {
        panic!("a key job");
    };
    let call = job.build().expect("sealed");
    let body: serde_json::Value = serde_json::from_slice(&call.body).expect("JSON");
    for envelope in body["envelopes"].as_array().expect("envelopes") {
        let sealed = envelope["sealed"].as_str().expect("a copy");
        assert_eq!(sealed.len(), strong::base64_chars(strong::sealed_copy_len()));
        assert!(sealed.len() <= limits::SEALED_CHARS, "{} characters", sealed.len());
    }
}

#[test]
fn a_copy_that_carries_a_secret_of_130_bits_still_opens() {
    // A room made before: its key copies carry the old secret, and it is read as it was.
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let ben = Identity::from_seed_v2(seed_of(2)).unwrap();
    let room = random_id().unwrap();
    let key = crypto::RoomKey::generate().unwrap();
    let old_secret = "k7qz2m9x4c8v1b6n3r5t0w2y8p";
    let sealed = crypto::seal_key_v2(&room, &key, 1, me.device(), ben.device(), ben.kem(), old_secret).expect("sealed");
    assert_eq!(sealed.len(), strong::base64_chars(strong::sealed_copy_len() - 26));
    let (opened, secret) = crypto::open_key(&ben, &room, key.id(), 1, me.device(), &sealed).expect("opens");
    assert_eq!(opened.id(), key.id());
    assert_eq!(secret.as_str(), old_secret);
    // A copy with a secret that is none of the two lengths does not open.
    let odd = crypto::seal_key_v2(&room, &key, 1, me.device(), ben.device(), ben.kem(), "k7qz2m9x4c8v1b6n3r5t0w2y8pk").expect("sealed");
    assert!(crypto::open_key(&ben, &room, key.id(), 1, me.device(), &odd).is_err());
}
