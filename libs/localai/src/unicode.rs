//! The two pieces of Unicode the tokenizer needs and the standard library does not have: which characters are letters (`\p{L}`),
//! and the canonical normal form NFC.
//!
//! The data is generated (`unicode_data.rs`, `bench/py/gen_unicode.py`). The standard library has `is_numeric` (Nd, Nl, No: the same set
//! as `\p{N}`) and `is_whitespace` (White_Space: the same set as `\s`), so only the letters and NFC are here.
//!
//! NFC is the normalizer of the Qwen tokenizers: text is composed before it is split. Text below U+0300 is NFC already, so a
//! plain Latin text (and every German or French text with precomposed letters) takes the fast path and is not copied.

use std::borrow::Cow;

use crate::unicode_data::{CCC, COMPOSE, DECOMP, LETTER_RANGES, UNICODE_VERSION};

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// The Unicode version the tables were made from.
#[must_use]
pub fn unicode_version() -> &'static str {
    UNICODE_VERSION
}

/// Whether `c` is a letter: a code point of the general category Lu, Ll, Lt, Lm or Lo (`\p{L}`).
#[must_use]
pub fn is_letter(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x80 {
        return c.is_ascii_alphabetic();
    }
    LETTER_RANGES
        .binary_search_by(|&(lo, hi)| {
            if cp < lo {
                std::cmp::Ordering::Greater
            } else if cp > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// The canonical combining class of `cp` (0 for most characters).
fn ccc(cp: u32) -> u8 {
    if cp < 0x300 {
        return 0;
    }
    CCC.binary_search_by(|&(lo, hi, _)| {
        if cp < lo {
            std::cmp::Ordering::Greater
        } else if cp > hi {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    })
    .map_or(0, |i| CCC[i].2)
}

/// Appends the full canonical decomposition of `cp` to `out`.
fn decompose(cp: u32, out: &mut Vec<u32>) {
    if (S_BASE..S_BASE + S_COUNT).contains(&cp) {
        let s = cp - S_BASE;
        out.push(L_BASE + s / N_COUNT);
        out.push(V_BASE + (s % N_COUNT) / T_COUNT);
        let t = s % T_COUNT;
        if t != 0 {
            out.push(T_BASE + t);
        }
        return;
    }
    match DECOMP.binary_search_by_key(&cp, |&(c, _, _)| c) {
        Ok(i) => {
            let (_, a, b) = DECOMP[i];
            decompose(a, out);
            if b != 0 {
                decompose(b, out);
            }
        }
        Err(_) => out.push(cp),
    }
}

/// The composite of `a` followed by `b`, if the two compose.
fn compose(a: u32, b: u32) -> Option<u32> {
    // Hangul: leading + vowel, and syllable + trailing
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return Some(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a) && (a - S_BASE).is_multiple_of(T_COUNT) && (T_BASE + 1..T_BASE + T_COUNT).contains(&b) {
        return Some(a + (b - T_BASE));
    }
    COMPOSE.binary_search_by(|&(x, y, _)| (x, y).cmp(&(a, b))).ok().map(|i| COMPOSE[i].2)
}

/// `text` in the normal form NFC. The same text, not copied, when it is already NFC and needs no work to know that (every character
/// below U+0300).
#[must_use]
pub fn nfc(text: &str) -> Cow<'_, str> {
    if text.chars().all(|c| (c as u32) < 0x300) {
        return Cow::Borrowed(text);
    }
    // 1. canonical decomposition
    let mut cps: Vec<u32> = Vec::with_capacity(text.len());
    for c in text.chars() {
        decompose(c as u32, &mut cps);
    }
    // 2. canonical ordering: a run of marks with a class is sorted by class (stable)
    let mut i = 0;
    while i < cps.len() {
        if ccc(cps[i]) == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < cps.len() && ccc(cps[i]) != 0 {
            i += 1;
        }
        cps[start..i].sort_by_key(|&cp| ccc(cp));
    }
    // 3. canonical composition
    let mut out: Vec<u32> = Vec::with_capacity(cps.len());
    let mut starter: Option<usize> = None;
    let mut last_ccc = 0u8;
    for cp in cps {
        let class = ccc(cp);
        if let Some(at) = starter {
            // blocked: a character between the starter and this one has the same or a higher class (or is a starter itself)
            let blocked = last_ccc != 0 && last_ccc >= class;
            if !blocked {
                if let Some(composed) = compose(out[at], cp) {
                    out[at] = composed;
                    continue;
                }
            }
        }
        if class == 0 {
            starter = Some(out.len());
            last_ccc = 0;
        } else {
            last_ccc = class;
        }
        out.push(cp);
    }
    // every value came from a char, a composition table entry or Hangul arithmetic: all scalar values
    Cow::Owned(out.into_iter().filter_map(char::from_u32).collect())
}

#[cfg(test)]
#[path = "unicode_test.rs"]
mod unicode_test;
