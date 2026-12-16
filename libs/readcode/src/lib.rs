//! Readable codes, `abc-defg-hij`: letters and digits that are not mistaken for each other when read aloud or copied by hand
//! (no `0`, `1`, `i`, `l` or `o`), in groups whose sizes the caller names. AzMeet's room codes are three groups of three,
//! AzCI's job codes are 3-4-3.
//!
//! The library reads no random source: [`generate`] takes a function that fills a buffer with random bytes (the operating
//! system's source of azlin-crypto), so that a test can replay a fixed stream.

/// The characters of a code, lower case: 31 of them.
pub static ALPHABET: &str = "23456789abcdefghjkmnpqrstuvwxyz";

/// The most letters a code may have, groups together: a code of up to 12 letters has a number that fits in 63 bits
/// ([`value_of`]).
pub const MOST_LETTERS: usize = 12;

/// The most random bytes asked for one code, over and above the letters themselves, before the source is called broken.
const SPARE_DRAWS: usize = 64;

/// The bytes below this are used (248 is the largest multiple of 31 under 256): the others are drawn again, so that every
/// letter is equally likely.
const FAIR_BELOW: u8 = 248;

fn letters_in(groups: &[usize]) -> Result<usize, String> {
    let letters: usize = groups.iter().sum();
    if groups.is_empty() || groups.contains(&0) {
        return Err("a code needs groups of at least one letter".to_string());
    }
    if letters > MOST_LETTERS {
        return Err(format!("a code has at most {MOST_LETTERS} letters, not {letters}"));
    }
    Ok(letters)
}

fn joined(letters: &str, groups: &[usize]) -> String {
    let mut out = String::with_capacity(letters.len() + groups.len());
    let mut from = 0;
    for (i, size) in groups.iter().enumerate() {
        if i > 0 {
            out.push('-');
        }
        out.push_str(&letters[from..from + size]);
        from += size;
    }
    out
}

/// The shape of a code in words for a message: `xxx-xxxx-xxx` for the groups 3, 4 and 3.
pub fn shape(groups: &[usize]) -> String {
    let letters = "x".repeat(groups.iter().sum());
    joined(&letters, groups)
}

/// A new code with these group sizes, from random bytes of `fill`. The same stream of bytes gives the same code. An error
/// when the sizes are not usable (no group, an empty group, more than [`MOST_LETTERS`] letters) or when `fill` fails or gives
/// bytes that are all unusable.
pub fn generate(groups: &[usize], fill: &mut dyn FnMut(&mut [u8]) -> Result<(), String>) -> Result<String, String> {
    let wanted = letters_in(groups)?;
    let alphabet = ALPHABET.as_bytes();
    let mut letters = String::with_capacity(wanted);
    let mut buffer = vec![0u8; wanted];
    let mut draws = 0;
    while letters.len() < wanted {
        if draws > SPARE_DRAWS {
            return Err("the random source gives no usable bytes".to_string());
        }
        fill(&mut buffer)?;
        draws += 1;
        for byte in buffer.iter().copied().filter(|b| *b < FAIR_BELOW) {
            if letters.len() < wanted {
                letters.push(alphabet[usize::from(byte) % alphabet.len()] as char);
            }
        }
    }
    Ok(joined(&letters, groups))
}

/// The most codes drawn for one call of [`generate_unique`].
const MOST_DRAWS: usize = 32;

/// A new code that `taken` does not know: a code that is taken is drawn again.
pub fn generate_unique(
    groups: &[usize],
    fill: &mut dyn FnMut(&mut [u8]) -> Result<(), String>,
    taken: &dyn Fn(&str) -> bool,
) -> Result<String, String> {
    for _ in 0..MOST_DRAWS {
        let code = generate(groups, fill)?;
        if !taken(&code) {
            return Ok(code);
        }
    }
    Err(format!("{MOST_DRAWS} codes in a row were taken already"))
}

/// What a person typed, as the code with these group sizes: in any case, with or without dashes, with spaces left out. None
/// when it is not a code of this shape.
pub fn normalize(input: &str, groups: &[usize]) -> Option<String> {
    let wanted = letters_in(groups).ok()?;
    let letters: String = input.chars().filter(|c| *c != '-' && !c.is_whitespace()).map(|c| c.to_ascii_lowercase()).collect();
    (letters.len() == wanted && letters.chars().all(|c| ALPHABET.contains(c))).then(|| joined(&letters, groups))
}

/// The code read as a number in base 31, the first letter the highest: every code of at most [`MOST_LETTERS`] letters has
/// one number, and the number gives the same code back ([`code_of`]). For a program that keeps a code in a machine word.
pub fn value_of(code: &str) -> Option<u64> {
    let mut value: u64 = 0;
    let mut count = 0;
    for c in code.chars().filter(|c| *c != '-') {
        let digit = ALPHABET.find(c)? as u64;
        value = value.checked_mul(ALPHABET.len() as u64)?.checked_add(digit)?;
        count += 1;
    }
    (1..=MOST_LETTERS).contains(&count).then_some(value)
}

/// The code with these group sizes that has this number, None when the number is more than the groups have letters for.
pub fn code_of(value: u64, groups: &[usize]) -> Option<String> {
    let wanted = letters_in(groups).ok()?;
    let base = ALPHABET.len() as u64;
    let alphabet = ALPHABET.as_bytes();
    let mut letters = vec![0u8; wanted];
    let mut rest = value;
    for slot in letters.iter_mut().rev() {
        *slot = alphabet[(rest % base) as usize];
        rest /= base;
    }
    if rest != 0 {
        return None;
    }
    Some(joined(std::str::from_utf8(&letters).ok()?, groups))
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
