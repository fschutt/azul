use azlin_regbase::new_key_suite;
use azul_crypto::Policy;

use super::*;
use crate::{
    sealed::{open, seal, Head, SentName, What},
    testkit::{drop_id, request_id, Counting},
};

const SPACE: SpaceId = SpaceId::from_bytes([4; 16]);

/// A phone that came later has only the key of the space.
#[test]
fn whoever_has_the_key_of_the_space_opens_the_request() {
    let suite = new_key_suite();
    let (public, _) = request_key(suite, &[1; 32], &SPACE, &request_id(1)).unwrap();
    let head = Head::First {
        what: What::File {
            name: SentName::new("meter.jpg").unwrap(),
        },
        more: None,
    };
    let to = (&request_id(1), &drop_id(2));
    let policy = Policy::strongest();
    let sealed = seal(&policy, &public, to, &head, b"a picture", &mut Counting(0)).unwrap();

    let secret = secret_for(&public, &[1; 32], &SPACE, &request_id(1)).unwrap();

    let opened = open(&policy, &secret, to, &sealed).unwrap();
    assert_eq!(opened.contents(), b"a picture");
}

/// Another key of the space, another space and another request each give another key.
#[test]
fn a_request_has_a_key_of_its_own() {
    let suite = new_key_suite();
    let (public, _) = request_key(suite, &[1; 32], &SPACE, &request_id(1)).unwrap();
    let other_space = SpaceId::from_bytes([5; 16]);
    assert!(secret_for(&public, &[2; 32], &SPACE, &request_id(1)).is_none());
    assert!(secret_for(&public, &[1; 32], &other_space, &request_id(1)).is_none());
    assert!(secret_for(&public, &[1; 32], &SPACE, &request_id(2)).is_none());
}
