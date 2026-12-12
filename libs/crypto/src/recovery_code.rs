//! The text of a recovery code of 256 bits: 52 Crockford base32 symbols in 13 groups of four,
//! joined by hyphens (the code, then four zero padding bits, in 260 bits). A 128-bit code keeps
//! about 64 bits against a quantum computer, so a new code has 256 (crypto audit 2026-12-09,
//! rows CRYPTO-14 and CRYPTO-33).
//!
//! The alphabet has no `I`, `L`, `O` or `U`. A person may type the code in any case, with spaces
//! and hyphens anywhere between the symbols, `O` for `0` and `I` or `L` for `1`. A symbol is
//! decoded without a branch or a table indexed by it, so the time says nothing of the code.
//!
//! The functions turn bytes into text and back. Making the bytes (the random source), wiping
//! them and using them as a key are the caller's work.

use subtle::{Choice, ConditionallySelectable, ConstantTimeEq};
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::limits::cap;
use crate::secret::Secret;

/// The bytes of a recovery code: 256 bits.
pub const CODE_BYTES: usize = 32;

/// The symbols of the text of a code: 52, which is 260 bits, the code's 256 and four zero
/// padding bits.
pub const CODE_SYMBOLS: usize = 52;

/// The symbols of one group of the text.
pub const GROUP_SYMBOLS: usize = 4;

/// The most bytes of a text that are read: the symbols, the hyphens and some spaces.
pub const TEXT_MAX: usize = 256;

/// The Crockford symbol of a 5-bit value, by arithmetic: digits for 0 to 9, then the letters A to
/// Z without `I` (skipped after `H`), `L` (after `K`), `O` (after `N`) and `U` (after `T`). No
/// table is indexed by the value and no branch depends on it.
fn symbol(value: u8) -> u8 {
    let v = value & 31;
    let letter = u8::from(v >= 10);
    let skipped = u8::from(v >= 18) + u8::from(v >= 20) + u8::from(v >= 22) + u8::from(v >= 27);
    b'0' + 7 * letter + v + skipped
}

/// The value (0 to 31) of a typed symbol, or `None` for a character that is no symbol. The symbol
/// is compared with all 32 symbols in constant time.
fn decode_symbol(c: char) -> Option<u8> {
    let Ok(byte) = u8::try_from(c) else {
        return None;
    };
    let upper = byte.to_ascii_uppercase();
    let is_o = upper.ct_eq(&b'O');
    let is_i_or_l = upper.ct_eq(&b'I') | upper.ct_eq(&b'L');
    let mut canonical = u8::conditional_select(&upper, &b'0', is_o);
    canonical = u8::conditional_select(&canonical, &b'1', is_i_or_l);
    let mut value = 0u8;
    let mut found = Choice::from(0u8);
    for candidate in 0u8..32 {
        let hit = canonical.ct_eq(&symbol(candidate));
        value = u8::conditional_select(&value, &candidate, hit);
        found |= hit;
    }
    if bool::from(found) {
        Some(value)
    } else {
        None
    }
}

/// The bit `index` of the code followed by its padding: zero beyond the last byte.
fn bit_of(code: &[u8; CODE_BYTES], index: usize) -> u8 {
    match code.get(index / 8) {
        Some(byte) => (*byte >> (7 - index % 8)) & 1,
        None => 0,
    }
}

/// The text of `code`: 52 symbols in 13 groups of four, joined by hyphens, in a buffer that is
/// wiped when it is dropped.
#[must_use]
pub fn code_to_text(code: &[u8; CODE_BYTES]) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(CODE_SYMBOLS + CODE_SYMBOLS / GROUP_SYMBOLS));
    for index in 0..CODE_SYMBOLS {
        if index > 0 && index % GROUP_SYMBOLS == 0 {
            text.push('-');
        }
        let mut value = 0u8;
        for bit in 0..5 {
            value = (value << 1) | bit_of(code, index * 5 + bit);
        }
        text.push(char::from(symbol(value)));
    }
    text
}

/// The code of a text as a person types it back.
///
/// # Errors
///
/// `TooLarge` (`code-text`) for a text of more than 256 bytes, before it is read. `Malformed`
/// with `code-length` for a text of other than 52 symbols, `code-character` for a character that
/// is no symbol (`U`, or any other), and `code-padding` when the last four bits are not zero.
pub fn code_from_text(text: &str) -> Result<Secret<CODE_BYTES>, CryptoError> {
    cap("code-text", text.len(), TEXT_MAX)?;
    let mut code = Zeroizing::new([0u8; CODE_BYTES]);
    let mut padding = 0u8;
    let mut symbols = 0usize;
    for c in text.chars() {
        if c == '-' || c.is_whitespace() {
            continue;
        }
        if symbols == CODE_SYMBOLS {
            return Err(CryptoError::Malformed("code-length"));
        }
        let value = decode_symbol(c).ok_or(CryptoError::Malformed("code-character"))?;
        for bit in 0..5usize {
            let index = symbols * 5 + bit;
            let set = (value >> (4 - bit)) & 1;
            match code.get_mut(index / 8) {
                Some(byte) => *byte |= set << (7 - index % 8),
                None => padding |= set,
            }
        }
        symbols += 1;
    }
    if symbols != CODE_SYMBOLS {
        return Err(CryptoError::Malformed("code-length"));
    }
    if padding != 0 {
        return Err(CryptoError::Malformed("code-padding"));
    }
    Ok(Secret::new(*code))
}

#[cfg(test)]
#[path = "recovery_code_test.rs"]
mod recovery_code_test;
