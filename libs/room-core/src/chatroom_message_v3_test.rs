//! The signed text of a message, version 3 (CRYPTO-D1-7), between devices and a service. The
//! service lists the versions it checks in its sync answer (`message_texts`). Until it lists 3, a
//! device signs over version 2, which every service reads. A device reads both, always. Test
//! seeds only.

use std::collections::BTreeSet;

use super::chatroom_key_job_test::{room_in, seed_of, NOW};
use super::*;
use crate::crypto::{random_id, Invite};

pub(super) struct Pair {
    pub(super) ada: Identity,
    pub(super) ben: Identity,
    /// Ada's view of the room, and Ben's.
    pub(super) ada_room: ChatRoom,
    pub(super) ben_room: ChatRoom,
}

/// Two devices of one room, both members, both holding one room key sealed to both.
pub(super) fn pair() -> Pair {
    let ada = Identity::from_seed_v2(seed_of(1)).unwrap();
    let ben = Identity::from_seed_v2(seed_of(2)).unwrap();
    let room = random_id().unwrap();
    let invite = Invite::generate(&room).unwrap();
    let mut ada_room = room_in(&room, invite.clone(), &ada, &[(ben.device().to_string(), &ben)]);
    let mut ben_room = room_in(&room, invite, &ben, &[(ada.device().to_string(), &ada)]);
    let key = crypto::RoomKey::generate().unwrap();
    let members: BTreeSet<String> = [ada.device().to_string(), ben.device().to_string()].into();
    for chat in [&mut ada_room, &mut ben_room] {
        chat.new_key = NewKey::NotAsked;
        chat.keys.insert(
            key.id().to_string(),
            HeldKey { key: key.clone(), epoch: 1, sender: ada.device().to_string(), members: members.clone() },
        );
    }
    Pair { ada, ben, ada_room, ben_room }
}

/// A sync answer of the service for `chat`, naming the versions of the message text it checks
/// (`None`: a service that has no such field).
pub(super) fn sync_with(chat: &mut ChatRoom, me: &Identity, texts: Option<&str>, now: u64) {
    let Some(Work::Call(call)) = chat.next_work(me, now, 0, false) else {
        panic!("a sync is due");
    };
    assert_eq!(call.what, CallKind::Sync);
    let invite_key = chat.invite.as_ref().expect("the link").invite_key();
    let listed = texts.map(|t| format!(",\"message_texts\":{t}")).unwrap_or_default();
    let answer = format!(
        "{{\"room\":{{\"room\":\"{}\",\"invite_key\":\"{invite_key}\"}},\"now\":{now},\"members_rev\":1{listed}}}",
        chat.room
    );
    chat.on_answer(me, &call.what, Some(200), &answer, now + 1);
}

/// What `me` posts for one message: its record, as the service gets it.
pub(super) fn posted(chat: &mut ChatRoom, me: &Identity, text: &str, now: u64) -> ChatRecord {
    chat.send(me, text, now).expect("a message");
    let Some(Work::Call(call)) = chat.next_work(me, now + 1, 0, false) else {
        panic!("the message goes out");
    };
    assert!(matches!(call.what, CallKind::PostMessage(_)), "{:?}", call.what);
    let body: serde_json::Value = serde_json::from_slice(&call.body).expect("JSON");
    let field = |name: &str| body[name].as_str().expect("a field").to_string();
    ChatRecord {
        room: chat.room.clone(),
        id: field("id"),
        sender: me.device().to_string(),
        key_id: field("key_id"),
        body: field("body"),
        sig: field("sig"),
        handed: Handed::New,
    }
}

fn signs_v2(record: &ChatRecord, me: &Identity) -> bool {
    let text = strong::message_input(&record.room, &record.id, &record.key_id, &record.body);
    strong::verify_set(me.device(), me.sig_pk(), &record.sig, &text)
}

fn signs_v3(record: &ChatRecord, me: &Identity) -> bool {
    let text = strong::message_input_v3(&record.room, &record.id, &record.key_id, &record.body);
    strong::verify_set(me.device(), me.sig_pk(), &record.sig, &text)
}

#[test]
fn a_service_that_lists_no_message_texts_gets_messages_signed_over_version_2() {
    let mut p = pair();
    sync_with(&mut p.ada_room, &p.ada, None, NOW);
    assert!(!p.ada_room.message_v3);
    let record = posted(&mut p.ada_room, &p.ada, "hello", NOW + 100);
    assert!(signs_v2(&record, &p.ada));
    assert!(!signs_v3(&record, &p.ada));
}

#[test]
fn a_service_that_lists_version_2_only_gets_version_2_too() {
    let mut p = pair();
    sync_with(&mut p.ada_room, &p.ada, Some("[2]"), NOW);
    assert!(!p.ada_room.message_v3);
    let record = posted(&mut p.ada_room, &p.ada, "hello", NOW + 100);
    assert!(signs_v2(&record, &p.ada) && !signs_v3(&record, &p.ada));
}

#[test]
fn a_service_that_lists_version_3_gets_messages_signed_over_version_3() {
    let mut p = pair();
    sync_with(&mut p.ada_room, &p.ada, Some("[2,3]"), NOW);
    assert!(p.ada_room.message_v3);
    let record = posted(&mut p.ada_room, &p.ada, "hello", NOW + 100);
    assert!(signs_v3(&record, &p.ada));
    assert!(!signs_v2(&record, &p.ada));
}

#[test]
fn a_service_that_stops_listing_version_3_is_given_version_2_again() {
    let mut p = pair();
    sync_with(&mut p.ada_room, &p.ada, Some("[2,3]"), NOW);
    assert!(p.ada_room.message_v3);
    // The Worker was rolled back to one that does not know version 3: the next answer has no field.
    sync_with(&mut p.ada_room, &p.ada, None, NOW + 10_000);
    assert!(!p.ada_room.message_v3);
    let record = posted(&mut p.ada_room, &p.ada, "hello again", NOW + 10_100);
    assert!(signs_v2(&record, &p.ada) && !signs_v3(&record, &p.ada));
}

#[test]
fn a_device_reads_a_message_of_either_version_whatever_its_service_lists() {
    let mut p = pair();
    // Ada's service lists version 3, Ben's list says nothing (a service from before).
    sync_with(&mut p.ada_room, &p.ada, Some("[2,3]"), NOW);
    sync_with(&mut p.ben_room, &p.ben, None, NOW);
    assert!(p.ada_room.message_v3 && !p.ben_room.message_v3);
    let v3 = posted(&mut p.ada_room, &p.ada, "signed over version 3", NOW + 100);
    assert!(signs_v3(&v3, &p.ada));
    let (changes, new) = p.ben_room.take_record(&p.ben, v3);
    assert!(new);
    assert_eq!(changes.arrived.len(), 1, "read");
    assert_eq!(p.ben_room.unreadable, 0);

    // And the other way: Ben signs over version 2, Ada reads it though her service lists 3.
    let v2 = posted(&mut p.ben_room, &p.ben, "signed over version 2", NOW + 200);
    assert!(signs_v2(&v2, &p.ben));
    let (changes, new) = p.ada_room.take_record(&p.ada, v2);
    assert!(new);
    assert_eq!(changes.arrived.len(), 1, "read");
    assert_eq!(p.ada_room.unreadable, 0);
}

#[test]
fn a_message_whose_body_changed_after_it_was_signed_is_unreadable_in_both_versions() {
    for texts in [None, Some("[2,3]")] {
        let mut p = pair();
        sync_with(&mut p.ada_room, &p.ada, texts, NOW);
        let mut record = posted(&mut p.ada_room, &p.ada, "as written", NOW + 100);
        record.body.push('A');
        let (changes, _) = p.ben_room.take_record(&p.ben, record);
        assert!(changes.arrived.is_empty(), "{texts:?}");
        assert_eq!(p.ben_room.unreadable, 1, "{texts:?}");
    }
}

#[test]
fn a_signature_over_the_other_room_does_not_read_in_this_one() {
    let mut p = pair();
    sync_with(&mut p.ada_room, &p.ada, Some("[2,3]"), NOW);
    let mut record = posted(&mut p.ada_room, &p.ada, "meant for another room", NOW + 100);
    // The text a v3 signature covers names the room: the same record under another room id fails.
    record.room = random_id().unwrap();
    assert!(!signs_v3(&record, &p.ada));
    let (changes, new) = p.ben_room.take_record(&p.ben, record);
    assert!(changes.arrived.is_empty() && !new, "not this room's");
}

#[test]
fn the_sync_answer_reads_the_list_and_a_service_without_it_reads_as_before() {
    let with: SyncAnswer = serde_json::from_str(
        r#"{"room":{"room":"r"},"now":1,"members_rev":2,"message_texts":[2,3]}"#,
    )
    .expect("an answer");
    assert_eq!(with.message_texts, vec![2, 3]);
    let without: SyncAnswer = serde_json::from_str(r#"{"room":{"room":"r"},"now":1,"members_rev":2}"#).expect("an answer");
    assert!(without.message_texts.is_empty());
}
