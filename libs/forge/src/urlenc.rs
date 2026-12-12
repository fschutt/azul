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

#[cfg(test)]
#[path = "urlenc_test.rs"]
mod urlenc_test;
