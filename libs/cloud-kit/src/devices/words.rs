//! The six words that a new computer and the one that lets it in both show.
//!
//! Somebody could put the code of his own computer in the place of the right one. Then the words on the two screens differ. They are made of
//! the whole code, so he would have to try about 2^65 codes to find one with the same six words, while the code lives for a quarter of an
//! hour.
//!
//! A word is two syllables, for example "tamo". It is the same in every language, so a German laptop and an English phone show the same words.

use azlin_enroll::{join_code::JoinCode, Phrase, PHRASE_WORDS};
use azlin_seams::hash32;

/// The domain of the hash over the code.
const DOMAIN: &str = "azlin 2026-12 six words of a join code v1";

/// The bits of one word.
const BITS: u32 = 11;

/// Letters that sound different from each other when somebody reads the words aloud.
const FIRST: [char; 16] = [
    'b', 'd', 'f', 'g', 'h', 'j', 'k', 'l', 'm', 'n', 'p', 'r', 's', 't', 'v', 'z',
];
const MIDDLE: [char; 4] = ['a', 'e', 'i', 'o'];
const LAST: [char; 2] = ['a', 'o'];

/// The six words of a code.
#[must_use]
pub fn words(code: &JoinCode) -> String {
    phrase(code).0.map(word).join(" ")
}

/// The first 66 bits of the hash over the code.
fn phrase(code: &JoinCode) -> Phrase {
    let hash = hash32(DOMAIN, &[&code.to_bytes()]);
    let bits = hash
        .as_bytes()
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| (byte >> bit) & 1));
    let mut words = [0_u16; PHRASE_WORDS];
    for (at, bit) in bits.take(PHRASE_WORDS * BITS as usize).enumerate() {
        if let Some(word) = words.get_mut(at / BITS as usize) {
            *word = (*word << 1) | u16::from(bit);
        }
    }
    Phrase(words)
}

/// Consonant (4 bits), vowel (2), consonant (4), vowel (1).
fn word(number: u16) -> String {
    let number = usize::from(number);
    [
        FIRST[(number >> 7) & 15],
        MIDDLE[(number >> 5) & 3],
        FIRST[(number >> 1) & 15],
        LAST[number & 1],
    ]
    .iter()
    .collect()
}

#[cfg(test)]
#[path = "words_test.rs"]
mod tests;
