//! The six words: the same on both screens, and others as soon as one bit of the code is another one.

use std::collections::BTreeSet;

use azlin_regbase::{bundle_lens, StrongColumns, SuiteId};
use azlin_seams::DeviceId;

use super::{phrase_of, phrase_of_answer, word, BITS, WORDS};
use crate::join_code::JoinCode;

fn code() -> JoinCode {
    let suite = SuiteId(3);
    let (seal, sign) = bundle_lens(suite).unwrap();
    JoinCode {
        device: DeviceId::from_bytes([7; 16]),
        keys: StrongColumns::new(suite, vec![1; seal], vec![2; sign]).unwrap(),
        chip: None,
    }
}

/// A Python program has calculated these words from the same bytes. Two devices with different versions of an app have to show the
/// same ones, so they never change.
#[test]
fn a_known_code_has_these_words() {
    assert_eq!(
        phrase_of(&code()).to_string(),
        "jabo fiso raha reka miso diho"
    );
}

/// Calculated by the same Python program. The words of an answer and of a code are never the same, also when their bytes are.
#[test]
fn a_known_answer_has_these_words() {
    let answer: Vec<u8> = (0..100).collect();
    assert_eq!(
        phrase_of_answer(&answer).to_string(),
        "tero peno nena hovo lolo kapo"
    );
    let laptop = code();
    assert_ne!(phrase_of_answer(&laptop.to_bytes()), phrase_of(&laptop));
}

#[test]
fn both_screens_show_the_same_words() {
    let laptop = code();
    let seen = JoinCode::from_text(&laptop.squares().unwrap().join("\n")).unwrap();
    assert_eq!(phrase_of(&seen), phrase_of(&laptop));
}

/// Mallory shows the code of the laptop with one thing changed: his own number, his own key to seal to, or his own key that checks
/// signatures.
#[test]
fn a_code_with_one_changed_bit_has_other_words() {
    let laptop = code();
    let (seal, sign) = (laptop.keys.kem_pub(), laptop.keys.sig_pub());
    let keys = |seal: &[u8], sign: &[u8]| {
        StrongColumns::new(laptop.keys.suite(), seal.to_vec(), sign.to_vec()).unwrap()
    };
    let flipped = |bytes: &[u8], at: usize| {
        let mut bytes = bytes.to_vec();
        bytes[at] ^= 1;
        bytes
    };
    let mut number = [7; 16];
    number[15] ^= 1;
    let mut others = vec![JoinCode {
        device: DeviceId::from_bytes(number),
        ..laptop.clone()
    }];
    for at in [0, seal.len() / 2, seal.len() - 1] {
        others.push(JoinCode {
            keys: keys(&flipped(seal, at), sign),
            ..laptop.clone()
        });
    }
    for at in [0, sign.len() / 2, sign.len() - 1] {
        others.push(JoinCode {
            keys: keys(seal, &flipped(sign, at)),
            ..laptop.clone()
        });
    }
    let mut seen = BTreeSet::from([phrase_of(&laptop).to_string()]);
    for other in others {
        assert!(seen.insert(phrase_of(&other).to_string()), "{other:?}");
    }
}

/// Two numbers with one word would make the words weaker than 66 bits.
#[test]
fn every_number_has_a_word_of_its_own() {
    let all: BTreeSet<String> = (0..1 << BITS).map(word).collect();
    assert_eq!(all.len(), 2048);
    assert!(all.iter().all(|word| word.len() == 4));
    assert_eq!(WORDS * BITS, 66);
}
