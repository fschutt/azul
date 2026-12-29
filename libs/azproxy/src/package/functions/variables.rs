//! The variables that a WebAssembly program asks for, as its file says. `azlin-fn` writes the name of each one into the section `azl.env` of the
//! program (`variable!(call, "PAY_KEY")`), one name in a line, so they are known without a start of the program.

use std::collections::BTreeSet;

/// The name of the section, as in `libs/fn`.
static SECTION: &str = "azl.env";
/// The four letters and the version at the start of a program.
static HEAD: &[u8] = b"\0asm\x01\0\0\0";
/// The most characters of a name, and the most names.
const MOST_NAME: usize = 128;
const MOST_NAMES: usize = 1000;

/// A length in the format: seven bits in a byte, the lowest first, and the eighth says that another one follows. At most 32 bits.
fn length(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let mut value = 0u64;
    for (at, byte) in bytes.iter().take(5).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * at);
        if byte & 0x80 == 0 {
            let value = u32::try_from(value).ok()?;
            return Some((usize::try_from(value).ok()?, &bytes[at + 1..]));
        }
    }
    None
}

fn is_name(text: &str) -> bool {
    !text.is_empty() && text.len() <= MOST_NAME && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The names in the section of the program `bytes`, each once and in order. A file that is no program, or one that ends in the middle of a section, has
/// the names that were read until there: whether it can run is asked elsewhere.
pub fn asked_for(bytes: &[u8]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some(mut rest) = bytes.strip_prefix(HEAD) else { return names };
    while let Some((kind, after)) = rest.split_first() {
        let Some((size, body)) = length(after) else { break };
        let Some((section, next)) = body.split_at_checked(size) else { break };
        rest = next;
        // Kind 0 is a section with a name of its own; the others hold the code.
        let named = (*kind == 0).then(|| length(section)).flatten().and_then(|(size, body)| body.split_at_checked(size));
        let Some((_, text)) = named.filter(|(name, _)| *name == SECTION.as_bytes()) else { continue };
        let lines = text.split(|byte| *byte == b'\n').filter_map(|line| std::str::from_utf8(line).ok());
        names.extend(lines.filter(|line| is_name(line)).take(MOST_NAMES.saturating_sub(names.len())).map(str::to_string));
    }
    names
}

#[cfg(test)]
#[path = "variables_test.rs"]
pub(crate) mod tests;
