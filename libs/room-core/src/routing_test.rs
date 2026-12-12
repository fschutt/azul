use super::{room_of_conn, targets_of};

#[test]
fn a_chat_only_app_has_no_call_and_its_records_go_to_the_room_s_connections_but_the_sender() {
    let conns = [(3, "room-a"), (4, "room-b"), (5, "room-a")];
    assert_eq!(targets_of(None, &[], &conns, "room-a", None), vec![3, 5]);
    assert_eq!(targets_of(None, &[], &conns, "room-a", Some(3)), vec![5]);
    assert!(targets_of(None, &[], &conns, "room-c", None).is_empty());
}

#[test]
fn a_connection_made_for_a_room_carries_that_room_only() {
    let conns = [(3, "room-a"), (4, "room-b")];
    assert_eq!(room_of_conn(None, &[], &conns, 4), Some("room-b"));
    assert_eq!(room_of_conn(None, &[], &conns, 9), None);
}
