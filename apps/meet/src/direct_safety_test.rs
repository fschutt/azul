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
        for version in [0, 1, 2, DIRECT_VERSION + 1] {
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
        DirectMsg::Joins { name: "Carl".into(), ticket: "endpointcarl".into() },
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
    let mut people = people(1002);
    let ben = people.pop().expect("somebody who is in the call");
    let brings = |call: &mut DirectState, n: usize, way: Way| call.brings(&ben, people[n].who.clone(), people[n].name.clone(), way);
    let asked = (0..1000).filter(|n| brings(&mut call, *n, Way::WeDial) == Named::Asked).count();
    assert_eq!(asked, MOST_NEWCOMERS);
    // Who was turned down is not asked about again, and leaves no place for the next one.
    for newcomer in &mut call.newcomers {
        newcomer.answer = Answer::TurnedDown;
    }
    assert_eq!(brings(&mut call, 0, Way::TheyDial), Named::Known);
    assert_eq!(brings(&mut call, 1000, Way::TheyDial), Named::TooMany);
    assert!(call.asks_about().is_none());
}

#[test]
fn a_name_is_the_same_in_small_letters_with_a_dot_and_with_somebodys_id_behind_it() {
    let with_brackets = ["Carl (1398f62c6d)", "carl\u{ff08}1398f62c6d\u{ff09}", "Carl \u{2768}1398f62c6d\u{2769}", "Carl [1398f62c6d]"];
    // (U+3164 is a letter that shows nothing)
    let blank = ["Carl\u{3164}", "\u{ffa0}Carl", "Ca\u{115f}rl", "Carl\u{2800}\u{fe0f}"];
    // (a Cyrillic С and а, a capital i, a one, full-width letters)
    let alike = ["Саrl", "CarI", "Car1", "\u{ff23}\u{ff41}\u{ff52}\u{ff4c}", "Car\u{2502}"];
    for other in ["carl", " CARL ", "Carl.", "C a r l", "Carl\u{ad}"].into_iter().chain(with_brackets).chain(blank).chain(alike) {
        assert!(same_name("Carl", other), "{other:?}");
    }
    // (Greek capitals, whose small letters look like an n, a u, a v and a u)
    for (name, other) in [("Hans", "Ηans"), ("Maria", "Μaria"), ("Nina", "Νina"), ("Yvonne", "Υvonne")] {
        assert!(same_name(name, other), "{other:?}");
    }
    for other in ["Carla", "Karl", "", "\u{1f642}"] {
        assert!(!same_name("Carl", other), "{other:?}");
    }
    // names without a letter, and one that is all in brackets
    assert!(same_name("\u{1f642}", "\u{1f642}\u{fe0f}") && !same_name("\u{1f642}", "\u{1f389}"));
    assert!(same_name("(Carl)", "Carl") && !same_name("(Carl)", "(Ben)"));
    // what looks like an id behind a name, a name with room in it that no letter fills, and one that nobody sees never stand alone
    let far = format!("Carl{}x", "\u{2800}".repeat(19));
    assert!(!same_name("Carl", &far), "the comparison alone does not see it");
    for name in with_brackets.into_iter().chain(blank).chain([far.as_str(), "Carl (Sales)", "\u{3164}", "\u{ad}", "\u{2800} \u{200b}"]) {
        assert!(needs_id(name), "{name:?}");
    }
    for name in ["Carl", "Carl O\u{2019}Brien-M\u{fc}ller", "\u{201e}Charly\u{201c}", "\u{1f642}", "Carl\u{ad}"] {
        assert!(!needs_id(name), "{name:?}");
    }
}

/// A name has up to 64 characters, and a tile shows as many as fit.
#[test]
fn a_long_name_pushes_no_id_out_of_sight() {
    let id = "1398f62c6d";
    let blank = "\u{2800}".repeat(50);
    for name in ["Carl".to_string(), format!("Carl{blank}"), format!("Carl{blank}x"), "\u{1f642}".repeat(64), format!("{blank}Carl")] {
        let shown = with_id(&name, ADA);
        assert!(shown.ends_with(" (1f2e3d4c5b)") && shown.chars().count() <= CHARS_BEFORE_ID + 14, "{shown:?}");
        assert_eq!(split_at_id(&shown).map(|(_, rest)| rest), Some("(1f2e3d4c5b)"));
    }
    // two whose beginning is the same show the same there
    assert!(same_name(&format!("Carl{blank}x"), "Carl") && needs_id(&format!("{blank}Carl")));
    let long = "x".repeat(CHARS_BEFORE_ID);
    assert!(same_name(&format!("{long} Ben"), &format!("{long} Carl")) && !same_name(&format!("Ben {long}"), &format!("Carl {long}")));
    // an id in the name itself is the person's own text: the last one counts, also in the middle of a line
    assert_eq!(split_at_id(&format!("{}'s screen", with_id(&format!("Dora ({id})"), ADA))), Some(("Dora (1398f62c6d)", "(1f2e3d4c5b)'s screen")));
    for words in ["Carl", "Carl (Sales)", "Carl (1398f62c6d", "Carl(1398f62c6d)", " (", ""] {
        assert_eq!(split_at_id(words), None, "{words:?}");
    }
}

