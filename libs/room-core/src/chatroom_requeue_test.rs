//! What a device wrote and could not send before it was closed goes out after the restart, under its own id.

use super::chatroom_key_job_test::{room_with, seed_of, NOW};
use super::*;

/// A second visit to the room of `first`: the same room and link, nothing in the queues.
fn again(first: &ChatRoom, me: &Identity) -> ChatRoom {
    super::chatroom_key_job_test::room_in(&first.room, first.invite.clone().expect("the link"), me, &[])
}

#[test]
fn a_message_that_did_not_go_out_waits_and_goes_out_after_a_restart_under_its_id() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let mut before = room_with(&me, &[]);
    let written = before.send_entry(&me, Entry::message("written offline", None, 0), NOW).expect("a message");
    assert!(before.is_waiting(&written.id), "no service answered: it waits");
    assert!(!before.is_waiting("another"));

    let mut after = again(&before, &me);
    assert!(!after.is_waiting(&written.id), "the queue is not kept by the room");
    assert!(after.requeue(&written.id, written.entry.clone()));
    assert!(after.is_waiting(&written.id));
    assert!(!after.requeue(&written.id, written.entry.clone()), "it waits once");
    assert_eq!(after.outbox.len(), 1);
    assert_eq!(after.outbox[0].id, written.id);
    assert_eq!(after.outbox[0].entry.ts, written.entry.ts, "dated when it was written");
}

#[test]
fn nothing_is_queued_outside_the_room_and_no_empty_record_is() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let mut room = room_with(&me, &[]);
    assert!(!room.requeue("m1", Entry::message("   ", None, NOW)));
    room.state = Membership::Closed;
    assert!(!room.requeue("m1", Entry::message("hello", None, NOW)));
    assert!(room.outbox.is_empty() && room.peer_out.is_empty());
}

/// "Not sent yet" went from a message the service had refused: it stood there as sent, and nobody had it.
#[test]
fn a_message_the_service_refuses_is_not_sent_until_a_device_has_it() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let mut room = room_with(&me, &[]);
    let big = room.send_entry(&me, Entry::message("too large for the service", None, 0), NOW).expect("a message");
    // the message is on its way: an answer nobody asked for is passed over
    room.in_flight = Some((CallKind::PostMessage(big.id.clone()), NOW));
    room.on_answer(&me, &CallKind::PostMessage(big.id.clone()), Some(413), "{}", NOW);
    assert!(room.outbox.is_empty());
    assert!(room.is_waiting(&big.id), "no device has it");
    // a device that is connected gets it, once there is a key: here it was sealed already
    room.sealed.insert(big.id.clone(), ChatRecord { room: room.room.clone(), id: big.id.clone(), sender: me.device().to_string(), key_id: String::new(), body: String::new(), sig: String::new(), handed: Handed::New });
    assert_eq!(room.peer_records(&me).len(), 1);
    assert!(!room.is_waiting(&big.id));
}

#[test]
fn what_waits_when_the_room_is_closed_was_not_sent() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let mut room = room_with(&me, &[]);
    let written = room.send_entry(&me, Entry::message("written offline", None, 0), NOW).expect("a message");
    room.close(&mut Changes::default(), Text::key("azmeet-room-ended"));
    assert!(room.is_waiting(&written.id));
}

/// With connections of its own the app knows who has a record: handing it out is not enough, the word of the other device is.
#[test]
fn a_refused_message_counts_as_sent_once_a_connected_device_says_that_it_has_it() {
    let me = Identity::from_seed_v2(seed_of(1)).unwrap();
    let ben = Identity::from_seed_v2(seed_of(2)).unwrap();
    let mut room = room_with(&me, &[(ben.device().to_string(), &ben)]);
    room.set_linked(BTreeSet::from([ben.device().to_string()]));
    let big = room.send_entry(&me, Entry::message("a picture", None, 0), NOW).expect("a message");
    room.sealed.insert(big.id.clone(), ChatRecord { room: room.room.clone(), id: big.id.clone(), sender: me.device().to_string(), key_id: String::new(), body: String::new(), sig: String::new(), handed: Handed::New });
    assert_eq!(room.peer_records(&me).len(), 1);
    room.in_flight = Some((CallKind::PostMessage(big.id.clone()), NOW));
    room.on_answer(&me, &CallKind::PostMessage(big.id.clone()), Some(413), "{}", NOW);
    assert!(room.outbox.is_empty(), "the service does not get it again");
    assert!(room.is_waiting(&big.id), "handed out, and nobody said that it arrived");
    room.confirm(&me, "a stranger", &[big.id.clone()]);
    assert!(room.is_waiting(&big.id));
    room.confirm(&me, ben.device(), &[big.id.clone()]);
    assert!(!room.is_waiting(&big.id));
}
