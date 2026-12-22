use super::*;

fn set(devices: &[&str]) -> BTreeSet<String> {
    devices.iter().map(|d| d.to_string()).collect()
}

#[test]
fn the_word_that_records_arrived_is_read_back_and_nothing_else_is_taken_for_it() {
    let got = ChatGot { room: "r".to_string(), ids: vec!["a".to_string(), "b".to_string()] };
    assert_eq!(ChatGot::decode(&got.encode()), Some(got.clone()));
    assert_eq!(ChatGot::decode(&[KIND_CHAT_GOT, 2, b'{', b'}']), None);
    assert_eq!(ChatGot::decode(&[8, 1]), None);
    assert_eq!(ChatGot::decode(&[]), None);
    let many = ChatGot { ids: vec!["x".to_string(); MAX_GOT + 1], ..got };
    assert_eq!(ChatGot::decode(&many.encode()), None);
}

#[test]
fn an_app_without_connections_gives_every_record_to_the_service() {
    let mut d = Delivery::default();
    d.got("ben", &["m".to_string()]);
    assert_eq!(d.way("m", ["ben"].into_iter(), Some(0), Some(0)), Way::Service);
}

#[test]
fn a_record_waits_for_the_connected_and_goes_to_the_service_for_the_others() {
    let mut d = Delivery::default();
    d.set_linked(set(&["ben", "cleo"]));
    let both = || ["ben", "cleo"].into_iter();
    // Not handed out yet (no key): the time does not run.
    assert_eq!(d.way("m", both(), None, Some(0)), Way::Wait);
    assert_eq!(d.way("m", both(), Some(0), Some(60_000)), Way::Wait);
    d.got("ben", &["m".to_string(), "unknown".to_string()]);
    assert_eq!(d.way("m", both(), Some(0), Some(60_000 + CONFIRM_MS - 1)), Way::Wait);
    assert_eq!(d.way("m", both(), Some(0), Some(60_000 + CONFIRM_MS)), Way::Service);
    d.got("cleo", &["m".to_string()]);
    assert_eq!(d.way("m", both(), Some(0), Some(90_000)), Way::Done);
    // A stranger's word counts for nobody else, and a member who goes away before the word came gets it from the service at once.
    d.way("n", both(), Some(0), Some(0));
    d.got("mallory", &["n".to_string()]);
    d.got("ben", &["n".to_string()]);
    d.set_linked(set(&["ben"]));
    assert_eq!(d.way("n", both(), Some(0), Some(10)), Way::Service);
    // One who confirmed and went has it.
    d.got("cleo", &["n".to_string()]);
    d.set_linked(set(&[]));
    assert_eq!(d.way("n", both(), Some(0), Some(20)), Way::Done);
    // Nobody else is known in the room.
    assert_eq!(d.way("o", [].into_iter(), Some(0), Some(0)), Way::Service);
}

#[test]
fn a_picture_has_the_time_it_travels_before_the_service_gets_it() {
    let mut d = Delivery::default();
    d.set_linked(BTreeSet::from(["ben".to_string()]));
    assert_eq!(d.way("m", ["ben"].into_iter(), Some(15_000), Some(1_000)), Way::Wait);
    assert_eq!(d.way("m", ["ben"].into_iter(), Some(15_000), Some(1_000 + 15_000 + CONFIRM_MS - 1)), Way::Wait);
    assert_eq!(d.way("m", ["ben"].into_iter(), Some(15_000), Some(1_000 + 15_000 + CONFIRM_MS)), Way::Service);
}
