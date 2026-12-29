//! The safety words of a direct call (CRYPTO-43d): sixteen words, 128 bits of the digest of both
//! endpoint ids, whatever the other side says. And who may be asked about in a call.

use super::*;
use crate::reachable::reachable_test::no_network;

const ADA: &str = "1f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a7988";
const BEN: &str = "a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7";
/// The first 16 bytes of the SHA-384 digest of both ids (`azmeet/v2/direct-call`), computed with
/// Python's hashlib: the index of each word in [`WORDS`].
const ADA_BEN_BYTES: [usize; 16] = [142, 7, 81, 152, 92, 163, 186, 181, 23, 53, 148, 237, 180, 203, 93, 80];

#[test]
fn a_call_shows_sixteen_words_of_eight_bits_each() {
    assert_eq!(SAFETY_WORDS, 16);
    assert_eq!(WORDS.len(), 256, "one word for each value of a byte");
    assert_eq!(SAFETY_WORDS * 8, 128, "128 bits of the digest");
    let words = safety_words(ADA, BEN);
    assert_eq!(words.split(' ').count(), SAFETY_WORDS);
    assert!(words.split(' ').all(|w| WORDS.contains(&w)), "{words:?}");
}

#[test]
fn the_words_are_the_first_sixteen_bytes_of_the_digest_of_both_ids() {
    let expected: Vec<&str> = ADA_BEN_BYTES.iter().map(|i| WORDS[*i]).collect();
    assert_eq!(safety_words(ADA, BEN), expected.join(" "));
}

#[test]
fn both_sides_see_the_same_sixteen_words_whoever_called_and_in_any_case() {
    assert_eq!(safety_words(ADA, BEN), safety_words(BEN, ADA));
    assert_eq!(safety_words(&ADA.to_uppercase(), BEN), safety_words(ADA, BEN));
}

#[test]
fn another_id_gives_other_words_in_most_places() {
    let other = BEN.replace('a', "b");
    let (one, two) = (safety_words(ADA, BEN), safety_words(ADA, &other));
    let same = one.split(' ').zip(two.split(' ')).filter(|(a, b)| a == b).count();
    assert!(same <= 2, "{same} of 16 words stayed the same");
}

/// The bytes of a direct-call message of `version`.
fn message(version: u8, json: &str) -> Vec<u8> {
    let mut bytes = vec![KIND_DIRECT, version];
    bytes.extend_from_slice(json.as_bytes());
    bytes
}

#[test]
fn a_message_of_a_version_with_fewer_words_is_no_call() {
    let hello = r#"{"t":"hello","name":"Ada","ticket":"endpointxyz","safety":1}"#;
    let accept = r#"{"t":"accept","name":"Ben","ticket":"endpointabc"}"#;
    for json in [hello, accept] {
        for version in [0, 1, DIRECT_VERSION + 1] {
            assert_eq!(decode(&message(version, json)), Decoded::OtherVersion, "version {version}: {json}");
        }
    }
    assert_eq!(decode(&message(DIRECT_VERSION, "{")), Decoded::Damaged);
    assert_eq!(decode(&[KIND_DIRECT]), Decoded::Damaged);
    assert_eq!(decode(&[1, DIRECT_VERSION]), Decoded::NotDirect);
}

#[test]
fn what_is_sent_reads_back() {
    let messages = [
        DirectMsg::Hello { name: "Ada".into(), ticket: "endpointxyz".into() },
        DirectMsg::Accept { name: "Ben".into(), ticket: "endpointabc".into() },
        DirectMsg::Decline { busy: true },
        DirectMsg::Roster { peers: vec![person(1)] },
        DirectMsg::Expect { peer: person(2) },
    ];
    for msg in messages {
        let bytes = encode(&msg);
        assert_eq!(&bytes[..2], &[KIND_DIRECT, DIRECT_VERSION]);
        assert_eq!(decode(&bytes), Decoded::Message(msg));
    }
}

fn person(n: usize) -> RosterPeer {
    RosterPeer { id: format!("{n:064x}"), name: format!("Person {n}"), ticket: format!("endpoint{n}") }
}

/// People with endpoint ids that exist (about half of all numbers are none).
fn people(count: usize) -> Vec<Person> {
    let reader = no_network();
    (0..)
        .filter_map(|n: usize| Some(Person { who: Reachable::in_address(&reader, &format!("{n:064x}"))?, name: format!("Person {n}") }))
        .take(count)
        .collect()
}

#[test]
fn a_call_asks_about_a_few_people_and_about_each_once() {
    let mut call = DirectState { in_call: true, ..DirectState::default() };
    let people = people(1001);
    let asked = people[..1000].iter().filter(|person| call.brings("Ben", (*person).clone(), Way::WeDial) == Named::Asked).count();
    assert_eq!(asked, MOST_NEWCOMERS);
    // Who was turned down is not asked about again, and leaves no place for the next one.
    for newcomer in &mut call.newcomers {
        newcomer.answer = Answer::TurnedDown;
    }
    assert_eq!(call.brings("Ben", people[0].clone(), Way::TheyDial), Named::Known);
    assert_eq!(call.brings("Ben", people[1000].clone(), Way::TheyDial), Named::TooMany);
    assert!(call.asks_about().is_none());
}

