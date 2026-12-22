//! What a changed text must not do: have the hash of the text before.

use alloc::{collections::BTreeMap, format, string::String};
use core::hash::{Hash, Hasher};

use crate::hash::FastHasher;

fn hash_of(value: &impl Hash) -> u64 {
    let mut h = FastHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// Numbers that count up behind a word of any length: the digits stand across every edge of the eight bytes the hasher
/// takes at once. ("Volume 12" had the hash of "Volume 99", and the old number stayed on the screen.)
#[test]
fn texts_that_differ_in_two_neighbouring_letters_have_different_hashes() {
    for length in 0..24 {
        let word: String = core::iter::repeat_n('v', length).collect();
        let mut seen: BTreeMap<u64, String> = BTreeMap::new();
        for number in 0..1000 {
            for text in [format!("{word}{number:03}"), format!("{word}{number:03} of 1000"), format!("{word} {number}")] {
                // As the content of a text node is hashed: the kind of the node, then its text.
                if let Some(other) = seen.insert(hash_of(&(177_usize, text.as_str())), text.clone()) {
                    assert_eq!(other, text, "two texts, one hash");
                }
            }
        }
    }
}

/// Every pair of letters at every place of a short text.
#[test]
fn no_two_letters_cancel_each_other() {
    let letters = "0123456789abcdefghijklmnopqrstuvwxyz";
    for at in 0..12 {
        let mut seen = BTreeMap::new();
        for a in letters.chars() {
            for b in letters.chars() {
                let mut text: String = "................".into();
                text.replace_range(at..at + 2, &format!("{a}{b}"));
                assert_eq!(seen.insert(hash_of(&text), text.clone()), None, "{text} at {at}");
            }
        }
    }
}

/// One empty value more or less in front is another value.
#[test]
fn what_is_zero_counts() {
    let zeros: [&[u64]; 4] = [&[], &[0], &[0, 0], &[0, 0, 0]];
    let hashes: BTreeMap<u64, usize> = zeros
        .iter()
        .map(|words| {
            let mut h = FastHasher::new();
            words.iter().for_each(|word| h.write_u64(*word));
            (h.finish(), words.len())
        })
        .collect();
    assert_eq!(hashes.len(), zeros.len());
    assert_ne!(hash_of(&"a"), hash_of(&"a\0"));
}
