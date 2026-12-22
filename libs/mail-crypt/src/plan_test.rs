use super::*;
use crate::fake::FakeEngine;

fn party(seed: u8, address: &str) -> Party {
    Party { address: address.into(), cert: Some(FakeEngine::key(seed, address).cert) }
}

fn keys(copy: &Copy) -> Vec<u8> {
    copy.encrypt_to.iter().map(|c| c.fingerprint.bytes()[0]).collect()
}

#[test]
fn every_bcc_recipient_has_a_copy_of_its_own_and_the_others_do_not_see_it() {
    let own = FakeEngine::key(1, "me@example.org").cert;
    let got = copies(&[party(2, "to@x.org"), party(3, "cc@x.org")], &[party(4, "b1@x.org"), party(5, "b2@x.org")], &own).unwrap();
    let seen: Vec<_> = got.iter().map(|c| (c.purpose, c.deliver_to.join(" "), keys(c))).collect();
    assert_eq!(
        seen,
        [
            (Use::Main, "to@x.org cc@x.org".into(), vec![2, 3, 1]),
            (Use::Bcc, "b1@x.org".into(), vec![4, 1]),
            (Use::Bcc, "b2@x.org".into(), vec![5, 1]),
            (Use::Own, String::new(), vec![1]),
        ]
    );
}

#[test]
fn a_recipient_gets_one_copy_and_a_key_is_named_once() {
    let own = FakeEngine::key(1, "me@example.org").cert;
    let shared = |address: &str| Party { address: address.into(), cert: party(2, "team@x.org").cert };
    let got =
        copies(&[shared("a@x.org"), shared("b@x.org"), shared("A@x.org")], &[shared("a@X.org"), party(3, "c@x.org"), party(3, "C@x.org")], &own)
            .unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!((got[0].deliver_to.len(), keys(&got[0])), (2, vec![2, 1]));
    assert_eq!(got[1].deliver_to, ["c@x.org"]);
}

#[test]
fn a_message_to_bcc_alone_has_no_main_copy() {
    let own = FakeEngine::key(1, "me@example.org").cert;
    let got = copies(&[], &[party(4, "b1@x.org")], &own).unwrap();
    assert_eq!(got.iter().map(|c| c.purpose).collect::<Vec<_>>(), [Use::Bcc, Use::Own]);
}

#[test]
fn one_missing_key_stops_everything_and_is_named() {
    let own = FakeEngine::key(1, "me@example.org").cert;
    let none = |address: &str| Party { address: address.into(), cert: None };
    assert_eq!(copies(&[party(2, "to@x.org"), none("x@x.org")], &[none("y@x.org")], &own), Err(vec!["x@x.org".into(), "y@x.org".into()]));
}
