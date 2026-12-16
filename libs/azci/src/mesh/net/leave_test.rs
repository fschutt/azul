use super::*;
use crate::mesh::net::devices::{Device, ROLE_MEMBER};

fn device_of(identity: &Identity) -> Device {
    Device::of(identity, "mac", ROLE_MEMBER)
}

#[test]
fn the_message_of_a_member_for_its_network_opens() {
    let me = Identity::generate().unwrap();
    let message = sign(&me, "net1", 1000).unwrap();
    assert!(open(&message, &device_of(&me), "net1", 1000).is_ok());
    assert!(open(&message, &device_of(&me), "net1", 1000 + VALID_S).is_ok());
}

#[test]
fn a_message_of_another_machine_another_network_or_another_time_is_refused_with_its_reason() {
    let (me, other) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let message = sign(&me, "net1", 1000).unwrap();
    let why = open(&message, &device_of(&me), "net2", 1000).unwrap_err();
    assert!(why.contains("another network"), "{why}");
    let why = open(&message, &device_of(&me), "net1", 1000 + VALID_S + 1).unwrap_err();
    assert!(why.contains("not of this moment"), "{why}");
    let why = open(&message, &device_of(&me), "net1", 100).unwrap_err();
    assert!(why.contains("not of this moment"), "{why}");
    assert!(open(&message, &device_of(&other), "net1", 1000).is_err(), "the signature is of the other keys");
    let mut torn = message.clone();
    torn["sig"] = json!("00");
    assert!(open(&torn, &device_of(&me), "net1", 1000).is_err());
    assert!(open(&json!({"v": 2}), &device_of(&me), "net1", 1000).unwrap_err().contains("version"));
    assert!(open(&json!({"v": 1}), &device_of(&me), "net1", 1000).unwrap_err().contains("no body"));
}
