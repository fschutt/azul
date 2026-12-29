//! Hexadecimal and base64url, the two texts the container uses (ids and hashes in the manifest, the
//! etag). Small and strict: a text that is not exactly these digits is no value.

/// Lower-case hexadecimal.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

/// The characters that turn text around or that nobody sees: the marks of direction, the isolates, the zero-width ones, the byte order
/// mark, the soft hyphen, the fillers and the tags.
#[must_use]
pub fn is_format_mark(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}'
    )
}

/// A text of several lines that somebody else wrote, as it is safe to print or to put into a report. Line ends and tabs stay. Every other
/// control character, and every character that turns or hides text, is written out: `\u{1b}[2J` for the four bytes that empty a terminal.
///
/// Example: a repository has a file whose name colours the rest of the terminal like its background. The lines of the report after that
/// name could not be read.
#[must_use]
pub fn visible_lines(text: &str) -> String {
    visible(&text.replace("\r\n", "\n"), &['\n', '\t'])
}

/// As [`visible_lines`], for a name inside a line: a line end and a tab are written out too, so a name cannot begin a line of its own.
#[must_use]
pub fn visible_line(text: &str) -> String {
    visible(text, &[])
}

fn visible(text: &str, stays: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !stays.contains(&c) && (c.is_control() || is_format_mark(c)) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// What a machine or an authority wrote, as words that are safe to print on a terminal or to keep in a file: a control character (ESC, a
/// line break), a white space and a format mark each end a word, the words are joined by one space, and the line is at most `max` bytes (it
/// ends between two words). Empty when the text holds no word.
#[must_use]
pub fn plain_words(text: &str, max: usize) -> String {
    let mut line = String::new();
    for word in text.split(|c: char| c.is_control() || c.is_whitespace() || is_format_mark(c)).filter(|word| !word.is_empty()) {
        if line.len() + word.len() + 1 > max {
            break;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// The bytes of exactly `N * 2` lower-case hexadecimal digits.
#[must_use]
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (slot, pair) in out.iter_mut().zip(digits.as_chunks::<2>().0) {
        *slot = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(out)
}

/// The bytes of lower-case hexadecimal digits of any even number: a public key of a suite, whose size the caller checks.
#[must_use]
pub fn unhex_vec(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits.as_chunks::<2>().0.iter().map(|pair| Some((nibble(pair[0])? << 4) | nibble(pair[1])?)).collect()
}

/// base64url without padding (RFC 4648, section 5).
#[must_use]
pub fn base64url(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let word = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(DIGITS[((word >> 18) & 63) as usize]));
        out.push(char::from(DIGITS[((word >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(DIGITS[((word >> 6) & 63) as usize]));
        }
        if chunk.len() > 2 {
            out.push(char::from(DIGITS[(word & 63) as usize]));
        }
    }
    out
}

/// Standard base64 with padding (RFC 4648, section 4): the form of a hash in a content security policy (`'sha256-...'`).
#[must_use]
pub fn base64_std(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let word = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(DIGITS[((word >> 18) & 63) as usize]));
        out.push(char::from(DIGITS[((word >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 { char::from(DIGITS[((word >> 6) & 63) as usize]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(DIGITS[(word & 63) as usize]) } else { '=' });
    }
    out
}

/// Whether an `Accept` header names `kind` itself, with a `q` that is not 0. A browser names the kinds of pictures it knows: `*/*` and
/// `image/*` are said by those too that know none of them. One that opens the address as a page says `text/html`: the person may keep the file
/// under its name, so it is the file of the site.
#[must_use]
pub fn accepts(accept: &str, kind: &str) -> bool {
    let named = |wanted: &str| accept.split(',').any(|item| item.split(';').next().is_some_and(|name| name.trim().eq_ignore_ascii_case(wanted)));
    !named("text/html") && accept.split(',').any(|item| {
        let mut parts = item.split(';').map(str::trim);
        parts.next().is_some_and(|name| name.eq_ignore_ascii_case(kind)) && parts.find_map(|part| part.strip_prefix("q=").or_else(|| part.strip_prefix("Q="))).is_none_or(|q| q.trim().parse::<f32>().is_ok_and(|q| q > 0.0))
    })
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;
