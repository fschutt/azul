//! The JavaScript client of `/_azl/sql` that the proxy serves itself: one small file under a name with its digest, so that a browser keeps
//! it for a year and a new version of the proxy has a new name. A page that still names an old one (kept by a cache) is sent on.

use azlin_sdt::text::hex;
use azul_crypto::hash::sha256_parts;

/// The text of the client.
pub static SOURCE: &str = include_str!("client.js");

/// The digest in the name of the file.
fn digest() -> String {
    hex(&sha256_parts(&[SOURCE.as_bytes()])[..8])
}

/// The path of the client on every site: `/_azl/client.<digest>.js`.
#[must_use]
pub fn path() -> String {
    format!("/_azl/client.{}.js", digest())
}

/// What a path under `/_azl/client` is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The client under its own name.
    Current,
    /// The client without a digest, or with the one of another version: the visitor is sent to this path.
    Moved(String),
    /// Something else.
    Other,
}

#[must_use]
pub fn asked(path: &str) -> Asked {
    let Some(middle) = path.strip_prefix("/_azl/client").and_then(|rest| rest.strip_suffix(".js")) else { return Asked::Other };
    match middle.strip_prefix('.') {
        Some(found) if found == digest() => Asked::Current,
        Some(found) if found.len() == 16 && found.bytes().all(|byte| byte.is_ascii_hexdigit()) => Asked::Moved(self::path()),
        None if middle.is_empty() => Asked::Moved(self::path()),
        _ => Asked::Other,
    }
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
