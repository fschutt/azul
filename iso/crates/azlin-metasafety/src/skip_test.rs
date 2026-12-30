use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, Use, Uses, KEY_OVERLAP_SECS};

use super::*;
use crate::testing::{place, record, signed, signed_by, trust, trust_in, NOW};

fn check(signed: &SignedSkip) -> Result<SkipRecord, SkipError> {
    verify_skip(signed, &place(), &trust(), NOW).map(|skip| *skip.record())
}

/// Written by hand from the description, so that a change of the text shows.
#[test]
fn the_text_that_is_signed() {
    let record = record(50, b"x");
    let hash = EntryHash::of(b"x").to_string();
    let text = format!(
        "azlin-meta-skip 1\ncluster eu1\ngroup 0\nindex 50\nentry {hash}\nday 1798675200\n"
    );
    assert_eq!(String::from_utf8(record.to_bytes()), Ok(text.clone()));
    assert_eq!(SkipRecord::from_bytes(text.as_bytes()), Ok(record));
    for (from, to) in [
        ("day 1798675200", "day 1798675201"),
        ("index 50", "index 050"),
        ("group 0", "group 65536"),
        ("cluster eu1", "cluster EU1"),
        ("day ", "extra 1\nday "),
        ("azlin-meta-skip 1", "azlin-meta-skip 2"),
    ] {
        let other = text.replace(from, to);
        assert_ne!(other, text);
        assert_eq!(
            SkipRecord::from_bytes(other.as_bytes()),
            Err(NotASkip),
            "{to}"
        );
    }
}

#[test]
fn a_skip_is_verified_against_the_map_key() {
    let good = signed(&record(50, b"x"));
    assert_eq!(check(&good), Ok(record(50, b"x")));

    // a map key of another root key
    let stranger = fixture::map_key_of(&fixture::root_of(2), 1, 9);
    let by_stranger = signed_by(&stranger, &record(50, b"x"));
    assert!(matches!(
        check(&by_stranger),
        Err(SkipError::Signature(RestoreSigRefusal::UnknownKey { .. }))
    ));
    // the same with the name of the right key on it
    let mut borrowed_name = by_stranger;
    borrowed_name.key = good.key;
    assert!(matches!(
        check(&borrowed_name),
        Err(SkipError::Signature(RestoreSigRefusal::BadSignature { .. }))
    ));
    // one bit of the signature, one letter of the text, a signature that was cut
    let mut bit = good.clone();
    bit.signature[100] ^= 1;
    assert!(check(&bit).is_err());
    let mut other_entry = good.clone();
    other_entry.record = record(51, b"x").to_bytes();
    assert!(check(&other_entry).is_err());
    let mut cut = good;
    cut.signature.truncate(64);
    assert!(check(&cut).is_err());
}

/// The same key signs restores as well. Such a signature must not make the servers skip an entry.
#[test]
fn a_signature_for_something_else_is_no_skip() {
    let key = fixture::map_key(1);
    let text = record(50, b"x").to_bytes();
    let as_restore = SignedSkip {
        signature: key.sign_restore(&text).expect("a signature"),
        key: key.public().map_key_id(),
        record: text,
    };
    assert!(matches!(
        check(&as_restore),
        Err(SkipError::Signature(RestoreSigRefusal::BadSignature { .. }))
    ));
}

/// The root key gave this map key the maps and the prices, and no skips.
#[test]
fn a_key_that_may_not_skip_does_not() {
    let key = fixture::map_key(1);
    let row = fixture::root()
        .vouch(&key, Uses::of(&[Use::Map, Use::Prices]), 0, 0)
        .expect("a row");
    let trust = key_trust(Some(&fixture::issuer()), &[], &[row]);
    let answer = verify_skip(&signed(&record(50, b"x")), &place(), &trust, NOW);
    assert!(matches!(
        answer,
        Err(SkipError::Signature(RestoreSigRefusal::NotItsUse { .. }))
    ));
}

#[test]
fn a_skip_for_another_group_or_cluster_is_refused() {
    let mut group = record(50, b"x");
    group.place.group = MetaGroupId::new(1);
    assert_eq!(
        check(&signed(&group)),
        Err(SkipError::OtherPlace(group.place))
    );
    let mut cluster = record(50, b"x");
    cluster.place.cluster = ClusterName::parse("eu2").expect("a name");
    assert_eq!(
        check(&signed(&cluster)),
        Err(SkipError::OtherPlace(cluster.place))
    );
}

/// Somebody finds the first map key long after the second one began.
#[test]
fn a_key_that_was_replaced_signs_no_new_skip() {
    let (old, new) = (fixture::map_key(1), fixture::map_key(2));
    let begins = i64::try_from(NOW.as_secs()).expect("a time") - 2 * KEY_OVERLAP_SECS;
    let rows = [fixture::vouched(&old, 0), fixture::vouched(&new, begins)];
    let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
    let skip = record(50, b"x");
    assert!(matches!(
        verify_skip(&signed_by(&old, &skip), &place(), &trust, NOW),
        Err(SkipError::Signature(RestoreSigRefusal::RetiredKey { .. }))
    ));
    assert!(verify_skip(&signed_by(&new, &skip), &place(), &trust, NOW).is_ok());
}

#[test]
fn a_signed_skip_has_one_form() {
    let good = signed(&record(50, b"x"));
    let bytes = good.to_bytes();
    assert_eq!(SignedSkip::from_bytes(&bytes), Ok(good));
    for cut in (0..bytes.len()).step_by(97) {
        assert_eq!(SignedSkip::from_bytes(&bytes[..cut]), Err(NotASkip));
    }
    let mut longer = bytes.clone();
    longer.extend_from_slice(b"x\n");
    assert_eq!(SignedSkip::from_bytes(&longer), Err(NotASkip));
    assert_eq!(
        SignedSkip::from_bytes(&vec![b'a'; MAX_SIGNED + 1]),
        Err(NotASkip)
    );
    let upper = String::from_utf8(bytes)
        .expect("a text")
        .replacen("record 6", "record 6A", 1);
    assert_eq!(SignedSkip::from_bytes(upper.as_bytes()), Err(NotASkip));
}

/// Bytes made by chance and changed good ones never panic and never verify.
#[test]
fn what_is_not_signed_never_counts() {
    let good = signed(&record(50, b"x")).to_bytes();
    let trust = trust_in(&[fixture::map_key(1)]);
    let mut dice = crate::testing::Dice::new(7);
    for _ in 0..3_000 {
        let mut bytes = good.clone();
        let at = dice.below(bytes.len() as u64) as usize;
        let old = bytes[at];
        bytes[at] = dice.below(256) as u8;
        if bytes[at] == old {
            continue;
        }
        if let Ok(read) = SignedSkip::from_bytes(&bytes) {
            assert!(verify_skip(&read, &place(), &trust, NOW).is_err());
        }
    }
}
