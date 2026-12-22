//! The script of the line that the proxy serves itself, for pages and workers: `/_azl/line.<digest>.js` is kept for a year, and
//! `/_azl/line.js` leads to the name of today.

use azlin_sdt::text::hex;
use azul_crypto::hash::sha256_parts;

use crate::relay::{route::Head, RelayHttpResponse};

/// The text of the script.
pub static SOURCE: &str = include_str!("client.js");

/// The path of the script: `/_azl/line.<digest>.js`.
#[must_use]
pub fn path() -> String {
    format!("/_azl/line.{}.js", hex(&sha256_parts(&[SOURCE.as_bytes()])[..8]))
}

/// The answer to a request for the script; `None` for every other path.
#[must_use]
pub fn answer(head: &Head<'_>) -> Option<RelayHttpResponse> {
    let digest = head.path.strip_prefix("/_azl/line.")?.strip_suffix("js")?;
    let text = |status, headers: Vec<(&str, String)>, body: &str| RelayHttpResponse { status, headers: headers.into_iter().map(|(name, value)| (name.to_string(), value)).collect(), body: body.as_bytes().to_vec() };
    let is_digest = digest.strip_suffix('.').is_some_and(|digits| digits.len() == 16 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
    if !digest.is_empty() && !is_digest {
        return None;
    }
    if !matches!(head.method, "GET" | "HEAD") {
        return Some(text(405, vec![("Allow", "GET, HEAD".to_string())], ""));
    }
    if head.path == path() {
        let headers = vec![("Content-Type", "text/javascript; charset=utf-8".to_string()), ("Cache-Control", "public, max-age=31536000, immutable".to_string()), ("X-Content-Type-Options", "nosniff".to_string())];
        return Some(text(200, headers, SOURCE));
    }
    // No name with a digest, or the one of another version of the proxy.
    Some(text(302, vec![("Location", path()), ("Cache-Control", "no-store".to_string())], ""))
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
