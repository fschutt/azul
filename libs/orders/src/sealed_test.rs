use std::io::ErrorKind;

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    testing::{keys, HOSTILE},
    testkit::Toy,
    SecretText, SetName,
};

const HERE: ServerId = ServerId([7; 32]);

fn sealed(keys: &SigningKeys, act: Toy) -> Vec<u8> {
    seal(keys, HERE, Number::new(4), &Act::Own(act), &mut OsRng).unwrap().to_vec()
}

fn name(name: &str) -> Toy {
    Toy::Name { name: name.to_string() }
}

#[test]
fn a_value_arrives_as_it_was_written_whatever_a_shell_would_make_of_it() {
    let keys = keys();
    for text in HOSTILE {
        let bytes = sealed(&keys, name(text));
        let checked = Sealed::read(&mut &bytes[..]).unwrap().check(&keys.verify_keys()).unwrap();
        let head = checked.head().unwrap();
        assert_eq!((head.server, head.number), (HERE, Number::new(4)));
        let Act::Own(order) = checked.act::<Toy>(&head).unwrap() else { panic!("an order of the frame") };
        assert_eq!(order, name(text));
    }
}

#[test]
fn an_attached_file_begins_right_behind_the_order() {
    let keys = keys();
    let mut bytes = sealed(&keys, name("a"));
    bytes.extend_from_slice(b"the file");
    let mut from = &bytes[..];
    let _ = Sealed::read(&mut from).unwrap();
    assert_eq!(from, b"the file");
}

#[test]
fn no_changed_byte_passes() {
    let keys = keys();
    let whole = sealed(&keys, name("clara"));
    let signed = 20 + 200;
    for at in (0..whole.len()).filter(|at| *at < signed || at % 101 == 0) {
        let mut bytes = whole.clone();
        bytes[at] ^= 1;
        // it does not read, or it is not signed
        if let Ok(sealed) = Sealed::read(&mut &bytes[..]) {
            assert!(sealed.check(&keys.verify_keys()).is_err(), "byte {at}");
        }
    }
}

#[test]
fn no_byte_moves_from_the_address_into_the_order() {
    let keys = keys();
    let mut bytes = sealed(&keys, name("clara"));
    let length = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    let (head, act) = (length(&bytes, 8), length(&bytes, 12));
    bytes[8..12].copy_from_slice(&(head - 1).to_be_bytes());
    bytes[12..16].copy_from_slice(&(act + 1).to_be_bytes());
    assert!(Sealed::read(&mut &bytes[..]).unwrap().check(&keys.verify_keys()).is_err());
}

#[test]
fn another_key_and_a_signature_for_something_else_are_none() {
    let (owner, other) = (keys(), keys());
    let bytes = sealed(&other, name("clara"));
    assert!(Sealed::read(&mut &bytes[..]).unwrap().check(&owner.verify_keys()).is_err());

    // the owner signed the same bytes, for a list of servers
    let mut sealed = Sealed::read(&mut &sealed(&owner, name("clara"))[..]).unwrap();
    let text = signed_bytes(&sealed.head, &sealed.act);
    sealed.signature = Zeroizing::new(sig::sign(&Policy::strongest(), &owner, "azlin-servers/1", &text, &mut OsRng).unwrap().to_bytes());
    assert!(sealed.check(&owner.verify_keys()).is_err());
}

#[test]
fn the_signature_of_an_order_is_none_for_something_else() {
    let owner = keys();
    let sealed = Sealed::read(&mut &sealed(&owner, name("clara"))[..]).unwrap();
    let (text, set) = (signed_bytes(&sealed.head, &sealed.act), SigSet::from_bytes(&sealed.signature, &Limits::default()).unwrap());
    let good = |domain| matches!(sig::verify(&Policy::strongest(), &owner.verify_keys(), domain, &text, &set), sig::Verdict::Verified(_));
    assert!(good(DOMAIN));
    for other in ["azlin-servers/1", "azlin-orders-new-owner/1", "azlin-orders", ""] {
        assert!(!good(other), "{other:?}");
    }
}

#[test]
fn an_order_that_ends_too_early_or_is_too_long_is_not_read() {
    let whole = sealed(&keys(), name("clara"));
    for end in [0, 7, 8, 19, 20, 50, whole.len() - 1] {
        assert_eq!(Sealed::read(&mut &whole[..end]).err(), Some(NotRead::Cut(ErrorKind::UnexpectedEof)), "{end}");
    }
    for (at, most) in [(8, HEAD_MOST), (12, ACT_MOST), (16, SIGNATURE_MOST)] {
        for length in [u32::try_from(most + 1).unwrap(), u32::MAX] {
            let mut bytes = whole.clone();
            bytes[at..at + 4].copy_from_slice(&length.to_be_bytes());
            assert_eq!(Sealed::read(&mut &bytes[..]).err(), Some(NotRead::TooLong));
        }
    }
    assert_eq!(Sealed::read(&mut &b"echo hello; reboot\n"[..]).err(), Some(NotRead::NoOrder));
}

#[test]
fn too_long_an_order_is_not_sent() {
    let long = Act::Own(name(&"a".repeat(ACT_MOST)));
    assert_eq!(seal(&keys(), HERE, Number::new(1), &long, &mut OsRng).err(), Some(NotSealed::TooLong));
}

#[test]
fn another_program_another_version_and_an_unknown_order_are_told_apart() {
    let act = |set: SetName, act: &str| {
        let head = Head { server: HERE, number: Number::new(1), set };
        let checked = Checked { head: Zeroizing::new(serde_json::to_vec(&head).unwrap()), act: Zeroizing::new(act.as_bytes().to_vec()) };
        checked.act::<Toy>(&checked.head().unwrap()).err()
    };
    let set = |name: &str, version| SetName { name: name.to_string(), version };
    let good = r#"{"name":{"name":"clara"}}"#;
    assert_eq!(act(set("toy", 7), good), None);
    assert_eq!(act(set("toy", 6), good), Some(Refusal::OtherVersion { have: 7 }));
    assert_eq!(act(set("frame", 2), good), Some(Refusal::OtherVersion { have: 1 }));
    assert_eq!(act(set("azproxy", 7), good), Some(Refusal::OtherProgram { have: "toy".to_string() }));
    for bad in [r#"{"run":"reboot"}"#, r#"{"name":{"name":"clara","run":"reboot"}}"#, r#"{"name":{}}"#, "", "[]"] {
        assert_eq!(act(set("toy", 7), bad), Some(Refusal::Unreadable(Part::Order)), "{bad}");
    }
}

#[test]
fn a_password_is_in_no_debug_output() {
    let order = Toy::Password { password: SecretText::new("correct horse".into()) };
    assert!(!format!("{order:?}").contains("horse"));
}
