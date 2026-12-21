use super::*;
use crate::{
    build::{compile, Source},
    dict::Dictionary,
    suggest::SuggestLimits,
    testkit::{Dice, DE_AFF, DE_DIC},
};

fn compiled() -> Vec<u8> {
    compile(&Source { lang: "de_DE", version: "1", aff: DE_AFF, dic: DE_DIC }).expect("the fixture").0
}

fn why(bytes: Vec<u8>) -> SpellError {
    Dictionary::from_bytes(bytes).expect_err("no dictionary")
}

/// Makes the digest fit again: what somebody does who changes the file on purpose.
fn sign(bytes: &mut [u8]) {
    let digest = hash(HashRole::Content.alg(), &bytes[HEADER..]);
    bytes[12..HEADER - 4].copy_from_slice(&digest.bytes);
}

#[test]
fn a_damaged_file_is_told_from_an_old_one() {
    let good = compiled();
    assert!(Dictionary::from_bytes(good.clone()).is_ok());
    for at in [0, 20, HEADER, good.len() / 2, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert!(matches!(why(bad), SpellError::Damaged(_)), "byte {at}");
    }
    for len in [0, 7, HEADER - 1, HEADER, good.len() - 1] {
        assert!(matches!(why(good[..len].to_vec()), SpellError::Damaged(_)), "{len} bytes");
    }
    let mut old = good.clone();
    old[8] = 9;
    assert_eq!(why(old), SpellError::OtherVersion(9));
    // a hash that is not for ids (32 is SHA-256)
    let mut weak = good;
    weak[10] = 32;
    assert!(matches!(why(weak), SpellError::Damaged(_)));
}

#[test]
fn a_file_changed_on_purpose_never_ends_the_program() {
    let good = compiled();
    let limits = SuggestLimits { candidates: 50, ..SuggestLimits::default() };
    let mut dice = Dice(0xf11e);
    let mut loaded = 0;
    for _ in 0..400 {
        let mut bad = good.clone();
        for _ in 0..1 + dice.roll(8) {
            // the numbers in front and the rules behind are hit as often as the words
            let at = match dice.roll(3) {
                0 => HEADER + dice.roll(SECTIONS * 8 + 200),
                1 => bad.len() - 1 - dice.roll(5_000),
                _ => HEADER + dice.roll(bad.len() - HEADER),
            };
            bad[at] = dice.roll(256) as u8;
        }
        sign(&mut bad);
        if let Ok(d) = Dictionary::from_bytes(bad) {
            loaded += 1;
            for word in ["Haustürschlüssel", "gespielt", "Hausstür", "US-Arbeit"] {
                let _ = d.check(word);
            }
            let _ = d.suggest("Hausstür", &limits);
            assert!(d.file.words().count() < 1_000_000);
        }
    }
    assert!(loaded > 50, "only {loaded} of 400 were loaded: the test reads headers and no words");
}

#[test]
fn a_count_that_is_too_big_takes_no_memory() {
    let mut r = Reader(&[0xff, 0xff, 0xff, 0xff, 1, 2]);
    assert_eq!(r.count(usize::MAX, 1), None);
    let mut r = Reader(&[2, 0, 0, 0, 1, 2]);
    assert_eq!(r.count(1, 1), None);
    let mut r = Reader(&[2, 0, 0, 0, 1, 2]);
    assert_eq!(r.count(9, 1), Some(2));
}
