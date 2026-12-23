//! The safety words of version 2 of a direct call (CRYPTO-43d): sixteen words, 128 bits of the
//! digest of both endpoint ids, and the four words of version 1 kept for a peer that shows no more.

use super::*;

const ADA: &str = "1f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a7988";
const BEN: &str = "a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7";
/// The first 16 bytes of the SHA-384 digest of both ids (`azmeet/v2/direct-call`), computed with
/// Python's hashlib: the index of each word in [`WORDS`].
const ADA_BEN_BYTES: [usize; 16] = [142, 7, 81, 152, 92, 163, 186, 181, 23, 53, 148, 237, 180, 203, 93, 80];

#[test]
fn the_words_of_version_2_are_sixteen_words_of_eight_bits_each() {
    assert_eq!(SAFETY_WORDS_V2, 16);
    assert_eq!(WORDS.len(), 256, "one word for each value of a byte");
    assert_eq!(SAFETY_WORDS_V2 * 8, 128, "128 bits of the digest");
    let words = safety_words_v2(ADA, BEN);
    assert_eq!(words.len(), SAFETY_WORDS_V2);
    assert!(words.iter().all(|w| WORDS.contains(w)), "{words:?}");
}

#[test]
fn the_words_are_the_first_sixteen_bytes_of_the_digest_of_both_ids() {
    let expected: Vec<&str> = ADA_BEN_BYTES.iter().map(|i| WORDS[*i]).collect();
    assert_eq!(safety_words_v2(ADA, BEN), expected);
}

#[test]
fn both_sides_see_the_same_sixteen_words_whoever_called_and_in_any_case() {
    assert_eq!(safety_words_v2(ADA, BEN), safety_words_v2(BEN, ADA));
    assert_eq!(safety_words_v2(&ADA.to_uppercase(), BEN), safety_words_v2(ADA, BEN));
}

#[test]
fn another_id_gives_other_words_in_most_places() {
    let other = BEN.replace('a', "b");
    let same = safety_words_v2(ADA, BEN)
        .iter()
        .zip(safety_words_v2(ADA, &other))
        .filter(|(a, b)| *a == b)
        .count();
    assert!(same <= 2, "{same} of 16 words stayed the same");
}

#[test]
fn the_words_of_version_2_are_not_the_words_of_version_1_with_more_after_them() {
    let old = safety_words(ADA, BEN);
    let new = safety_words_v2(ADA, BEN);
    assert_ne!(&new[..4], &old[..], "another label and another hash: a version 1 collision does not carry over");
}

#[test]
fn a_peer_of_version_1_gets_four_words_and_a_pair_of_version_2_sixteen() {
    let old = words_for(ADA, BEN, 0);
    assert_eq!(old, words_line(safety_words(ADA, BEN)), "a message with no version reads as 0");
    assert_eq!(old.split(' ').count(), 4);
    assert_eq!(words_for(ADA, BEN, SAFETY_V1), old);
    let new = words_for(ADA, BEN, SAFETY_V2);
    assert_eq!(new.split(' ').count(), 16);
    assert_eq!(new, safety_words_v2(ADA, BEN).join(" "));
    assert_eq!(words_for(ADA, BEN, SAFETY_V2 + 1), new, "a later version is at least as strong as 2");
    assert_eq!(words_for(BEN, ADA, SAFETY_V1), old, "the old words stay the same on both sides");
}

#[test]
fn a_hello_of_version_1_has_no_version_and_reads_as_such() {
    let old = br#"{"t":"hello","name":"Ada","ticket":"endpointxyz"}"#;
    let mut bytes = vec![KIND_DIRECT, DIRECT_VERSION];
    bytes.extend_from_slice(old);
    assert_eq!(
        decode(&bytes),
        Some(DirectMsg::Hello { name: "Ada".into(), ticket: "endpointxyz".into(), safety: 0 })
    );
    let mut accept = vec![KIND_DIRECT, DIRECT_VERSION];
    accept.extend_from_slice(br#"{"t":"accept","name":"Ben","ticket":"endpointabc"}"#);
    assert_eq!(
        decode(&accept),
        Some(DirectMsg::Accept { name: "Ben".into(), ticket: "endpointabc".into(), safety: 0 })
    );
}

/// What a peer of version 1 reads: the messages without the `safety` field, and nothing that
/// denies an unknown one.
#[derive(Debug, PartialEq, serde::Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum OldMsg {
    Hello { name: String, ticket: String },
    Accept { name: String, ticket: String },
}

#[test]
fn a_peer_of_version_1_reads_the_hello_and_the_accept_of_version_2() {
    let hello = encode(&DirectMsg::Hello { name: "Ada".into(), ticket: "endpointxyz".into(), safety: SAFETY_V2 });
    let text = std::str::from_utf8(&hello[2..]).expect("JSON");
    assert!(text.contains("\"safety\":2"), "{text}");
    assert_eq!(
        serde_json::from_str::<OldMsg>(text).ok(),
        Some(OldMsg::Hello { name: "Ada".into(), ticket: "endpointxyz".into() })
    );
    let accept = encode(&DirectMsg::Accept { name: "Ben".into(), ticket: "endpointabc".into(), safety: SAFETY_V2 });
    let text = std::str::from_utf8(&accept[2..]).expect("JSON");
    assert_eq!(
        serde_json::from_str::<OldMsg>(text).ok(),
        Some(OldMsg::Accept { name: "Ben".into(), ticket: "endpointabc".into() })
    );
}

#[test]
fn a_call_goes_on_with_the_words_of_the_version_the_callee_showed() {
    let out = Outgoing {
        address: String::new(),
        handle: Some(1),
        id: Some(BEN.into()),
        words: words_for(ADA, BEN, SAFETY_V2),
        words_v1: words_for(ADA, BEN, SAFETY_V1),
        since_ms: 0,
        accepted_meanwhile: Vec::new(),
    };
    assert_eq!(out.words_after(SAFETY_V2).split(' ').count(), 16);
    assert_eq!(out.words_after(0).split(' ').count(), 4, "an Accept of version 1 has no version");
    assert_eq!(out.words_after(SAFETY_V1), words_line(safety_words(ADA, BEN)));
}
