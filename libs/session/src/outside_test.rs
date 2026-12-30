use azlin_creds::RefreshFrom;
use azlin_regbase::{verify_hello_proof, verify_key_proof, AsksFrom, HelloFrom, ProofKeys};

use super::*;
use crate::{
    testkit_test::{connection, device_key, key, laptop, random, Shelf, ACCOUNT, CLIENT, DEVICE},
    Session, Signs,
};

/// The signatures of the halves, as WebCrypto and the memory of the page give them. The key of the tests
/// lies in one piece, so its whole signature is taken apart: 64 bytes of Ed25519, 24 bytes about the next
/// one, and 4,627 bytes of ML-DSA-87 stand at its end.
fn apart(signature: &azlin_regbase::SignatureSet) -> Vec<(AlgId, Vec<u8>)> {
    let bytes = signature.as_bytes();
    let (rest, second) = bytes.split_at(bytes.len() - 4_627);
    let (rest, _) = rest.split_at(rest.len() - 24);
    let (_, first) = rest.split_at(rest.len() - 64);
    let public = device_key().public();
    let asks = laptop().hello_outside(&connection(1), public).unwrap();
    asks.algorithms()
        .zip([first.to_vec(), second.to_vec()])
        .collect()
}

/// The first question of a device that has no credential yet.
fn first_question() -> AsksFrom {
    laptop().who.asks(None, 1)
}

fn halves(made: &[(AlgId, Vec<u8>)]) -> Vec<Half<'_>> {
    made.iter()
        .map(|(alg, signature)| Half {
            alg: *alg,
            signature,
        })
        .collect()
}

#[test]
fn a_browser_says_hello_with_a_key_that_it_cannot_read() {
    let public = device_key().public();
    let asks = laptop().hello_outside(&connection(1), public).unwrap();
    let signs = Signs::Key(device_key());
    let whole = laptop().hello(&connection(1), signs, &mut random());
    let made = apart(&whole.unwrap().signature);
    let proof = asks.signed(&halves(&made)).unwrap();
    let opens = |over| {
        let from = HelloFrom::Device(DEVICE);
        verify_hello_proof(&from, &ACCOUNT, &over, &public.id(), None, &proof).is_ok()
    };
    assert!(opens(connection(1)));
    assert!(!opens(connection(2)));
}

#[test]
fn a_browser_asks_for_a_new_credential() {
    let public = device_key().public();
    let turn = Session::open(laptop(), Shelf::default()).begin().unwrap();
    let asks = turn
        .question_outside(&connection(1), CLIENT, public)
        .unwrap();
    let signs = Signs::Key(device_key());
    let whole = laptop().asks(&first_question(), &connection(1), signs, &mut random());
    let made = apart(&whole.unwrap().signature);
    let request = asks.signed(&halves(&made)).unwrap().request;
    assert_eq!(request.account, ACCOUNT);
    let RefreshFrom::Device {
        device,
        proof,
        last,
        attempt,
    } = request.from
    else {
        panic!("the question of a device");
    };
    assert_eq!((device, last, attempt), (DEVICE, None, 1));
    let keys = ProofKeys {
        public,
        hardware: None,
    };
    let checked = verify_key_proof(&first_question(), &ACCOUNT, &connection(1), &keys, &proof);
    assert_eq!(checked, Ok(()));
}

/// The two halves sign the number of the question too, so a signature for the first question makes no second
/// one.
#[test]
fn a_browser_signs_each_question_anew() {
    let public = device_key().public();
    let turn = Session::open(laptop(), Shelf::default()).begin().unwrap();
    let signs = Signs::Key(device_key());
    let whole = laptop().asks(&first_question(), &connection(1), signs, &mut random());
    let made = apart(&whole.unwrap().signature);
    let first = turn.question_outside(&connection(1), CLIENT, public);
    let second = turn.question_outside(&connection(1), CLIENT, public);
    assert!(first.unwrap().signed(&halves(&made)).is_ok());
    let said = second.unwrap().signed(&halves(&made));
    assert_eq!(said.err(), Some(NotWhole::Wrong));
}

/// Somebody has read everything that the page can read, and has the other half of the key with it.
#[test]
fn nothing_that_the_page_can_read_is_enough_to_ask() {
    let public = device_key().public();
    let signs = Signs::Key(device_key());
    let hello = laptop().hello(&connection(1), signs, &mut random());
    let question = laptop().asks(&first_question(), &connection(1), signs, &mut random());
    let hello = apart(&hello.unwrap().signature);
    let question = apart(&question.unwrap().signature);
    let turn = Session::open(laptop(), Shelf::default()).begin().unwrap();
    for one in 0..hello.len() {
        let mut stolen = hello.clone();
        let (missing, _) = stolen.remove(one);
        let asks = laptop().hello_outside(&connection(1), public).unwrap();
        let said = asks.signed(&halves(&stolen));
        assert_eq!(said, Err(NotWhole::Missing(missing)));

        let mut stolen = question.clone();
        let (missing, _) = stolen.remove(one);
        let asks = turn.question_outside(&connection(1), CLIENT, public);
        let said = asks.unwrap().signed(&halves(&stolen));
        assert_eq!(said.err(), Some(NotWhole::Missing(missing)));
    }
}

/// What the halves have signed for one connection makes no proof for another one.
#[test]
fn a_signature_for_another_connection_is_found_before_it_is_sent() {
    let public = device_key().public();
    let signs = Signs::Key(device_key());
    let whole = laptop().hello(&connection(2), signs, &mut random());
    let asks = laptop().hello_outside(&connection(1), public).unwrap();
    let said = asks.signed(&halves(&apart(&whole.unwrap().signature)));
    assert_eq!(said, Err(NotWhole::Wrong));
}

#[test]
fn another_key_than_the_one_of_the_device_gets_nothing_to_sign() {
    let other = key(12);
    let said = laptop().hello_outside(&connection(1), other.public());
    assert_eq!(said.err(), Some(NotSigned::OtherKey));
    let turn = Session::open(laptop(), Shelf::default()).begin().unwrap();
    let said = turn.question_outside(&connection(1), CLIENT, other.public());
    assert_eq!(said.err(), Some(NotSigned::OtherKey));
}
