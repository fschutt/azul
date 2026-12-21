//! Percent-encoding for the paths and query values we build from names (a branch `feature/x`, a
//! file `docs/My File.md`). A request path must hold no space and no control character
//! ([`crate::transport::ApiRequest::validate`]); this makes it so without changing what it names.

/// Whether `b` stays as it is: the unreserved characters of RFC 3986.
const fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

fn push_encoded(out: &mut String, bytes: &[u8], keep_slash: bool) {
    for &b in bytes {
        if unreserved(b) || (keep_slash && b == b'/') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[usize::from(b >> 4)]));
            out.push(char::from(b"0123456789ABCDEF"[usize::from(b & 15)]));
        }
    }
}

/// A path inside a repository (`docs/My File.md`): `/` stays, everything else that is not
/// unreserved is encoded.
#[must_use]
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    push_encoded(&mut out, path.as_bytes(), true);
    out
}

/// A single value (a query value, a project path as one GitLab path segment): `/` is encoded too.
#[must_use]
pub fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    push_encoded(&mut out, text.as_bytes(), false);
    out
}

/// The text behind a percent-encoded one. What is no encoding stays as it is; bytes that are no
/// UTF-8 become replacement characters.
#[must_use]
pub fn decode(text: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        let pair = tail
            .get(..2)
            .filter(|p| *first == b'%' && p.iter().all(u8::is_ascii_hexdigit))
            .and_then(|p| std::str::from_utf8(p).ok())
            .and_then(|p| u8::from_str_radix(p, 16).ok());
        match pair {
            Some(byte) => {
                out.push(byte);
                rest = tail.get(2..).unwrap_or_default();
            }
            None => {
                out.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
#[path = "urlenc_test.rs"]
mod urlenc_test;
