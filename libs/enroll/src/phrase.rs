//! The six words that a new device and the one that lets it in both show (planning/architecture.md section 7.5).
//!
//! *Example:* Mallory shows Anna's phone the code of his own computer in the place of her laptop's. The phone then shows other
//! words than her laptop, and Anna says no.
//!
//! The words are made of the whole code: the number of the device, all its public keys and the key in its chip. For the same six
//! words as one certain laptop Mallory would have to try about 2^65 codes. He can begin years before, because no time stands in a code. With
//! 2^50 codes made in advance he hits once in 65,000 attempts, and at each of the others Anna sees two different phrases.
//!
//! Two codes with the same words can be made on purpose, in about 2^33 tries. So a program never looks anything up by the words, and never
//! keeps them as what a person agreed to: what was compared is the code.
//!
//! A word is two syllables, for example "tamo". It is the same in every language, so a German laptop and an English phone show the
//! same words.

use std::fmt;

use azlin_seams::hash48;

use crate::join_code::JoinCode;

/// The domain of the hash over the code.
const DOMAIN: &str = "azlin 2026-12 six words of a join code v1";

/// The domain of the hash over the answer of somebody who was invited.
const ANSWER_DOMAIN: &str = "azlin 2026-12 six words of an answer to an invitation v1";

/// The words of a phrase.
const WORDS: usize = 6;

/// The bits of one word.
const BITS: usize = 11;

/// The six words of a code. `to_string` gives them with a space between each two, for the screen.
///
/// Implements planning/architecture.md section 7.5 (both devices show the same six words).
///
/// Caller: `phrase_of`, `phrase_of_answer`; the new device or person, and the one that lets them in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phrase([u16; WORDS]);

/// The six words of this code: the first 66 bits of a hash over all its bytes, eleven for each word.
///
/// Implements planning/architecture.md section 7.5 (both devices show the same six words).
///
/// Caller: the new device and the one that lets it in.
#[must_use]
pub fn phrase_of(code: &JoinCode) -> Phrase {
    phrase(DOMAIN, &code.to_bytes())
}

/// The six words of the answer of a person who was invited, over all bytes of it. He reads them aloud to whoever has invited him.
///
/// They are never those of a code with the same bytes, because the hash has another domain.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `azlin_client::enroll::Answer::words`.
#[must_use]
pub fn phrase_of_answer(answer: &[u8]) -> Phrase {
    phrase(ANSWER_DOMAIN, answer)
}

fn phrase(domain: &str, bytes: &[u8]) -> Phrase {
    let hash = hash48(domain, &[bytes]);
    let mut bits = hash
        .as_bytes()
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| u16::from((byte >> bit) & 1)));
    Phrase(std::array::from_fn(|_| {
        bits.by_ref()
            .take(BITS)
            .fold(0, |word, bit| (word << 1) | bit)
    }))
}

impl fmt::Display for Phrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, number) in self.0.iter().enumerate() {
            if at > 0 {
                f.write_str(" ")?;
            }
            f.write_str(&word(*number))?;
        }
        Ok(())
    }
}

/// The word of a number of eleven bits: consonant (4 bits), vowel (2), consonant (4), vowel (1).
fn word(number: u16) -> String {
    let last = if number & 1 == 0 { 'a' } else { 'o' };
    [
        consonant(number >> 7),
        vowel(number >> 5),
        consonant(number >> 1),
        last,
    ]
    .iter()
    .collect()
}

/// The consonant of the last four bits. They sound different from each other when somebody reads the words aloud.
fn consonant(bits: u16) -> char {
    match bits & 15 {
        0 => 'b',
        1 => 'd',
        2 => 'f',
        3 => 'g',
        4 => 'h',
        5 => 'j',
        6 => 'k',
        7 => 'l',
        8 => 'm',
        9 => 'n',
        10 => 'p',
        11 => 'r',
        12 => 's',
        13 => 't',
        14 => 'v',
        _ => 'z',
    }
}

/// The vowel of the last two bits.
fn vowel(bits: u16) -> char {
    match bits & 3 {
        0 => 'a',
        1 => 'e',
        2 => 'i',
        _ => 'o',
    }
}

#[cfg(test)]
#[path = "phrase_test.rs"]
mod tests;
