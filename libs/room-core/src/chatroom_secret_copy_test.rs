//! A sealed copy of a room key carries the invite secret of its room (CRYPTO-D1-16): 52
//! characters for a new link, 26 for one made before, and a copy of either opens. Test seeds only.

use super::chatroom_key_job_test::{room_with, seed_of, NOW};
use super::*;
use crate::crypto::random_id;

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
