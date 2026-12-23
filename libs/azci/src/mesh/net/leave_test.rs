use super::*;
use crate::mesh::net::members::Role;

fn read(message: &Value, from: &Identity, net: &str, now: u64) -> Result<(), String> {
    open(message, &Member::of(from, "mac", Role::Member), &from.verify, net, now)
}

#[test]
fn the_message_of_a_member_for_its_network_opens() {
    let me = Identity::generate().unwrap();
    let message = sign(&me, "net1", 1000).unwrap();
    assert!(read(&message, &me, "net1", 1000).is_ok());
    assert!(read(&message, &me, "net1", 1000 + VALID_S).is_ok());
}

#[test]
fn a_message_of_another_machine_another_network_or_another_time_is_refused_with_its_reason() {
    let (me, other) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let message = sign(&me, "net1", 1000).unwrap();
    let why = read(&message, &me, "net2", 1000).unwrap_err();
    assert!(why.contains("another network"), "{why}");
    let why = read(&message, &me, "net1", 1000 + VALID_S + 1).unwrap_err();
    assert!(why.contains("not of this moment"), "{why}");
    let why = read(&message, &me, "net1", 100).unwrap_err();
    assert!(why.contains("not of this moment"), "{why}");
    assert!(read(&message, &other, "net1", 1000).is_err(), "the signature is of the other keys");
    assert!(open(&message, &Member::of(&other, "mac", Role::Member), &me.verify, "net1", 1000).unwrap_err().contains("another machine"));
    let mut torn = message.clone();
    torn["sig"] = json!("00");
    assert!(read(&torn, &me, "net1", 1000).is_err());
    assert!(read(&json!({"v": 2}), &me, "net1", 1000).unwrap_err().contains("version"));
    assert!(read(&json!({"v": 1}), &me, "net1", 1000).unwrap_err().contains("no body"));
}
