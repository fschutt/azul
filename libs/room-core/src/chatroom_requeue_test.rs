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
