//! Types shared by the storage node, the token server, `ctl` and the Cloudflare Workers.
//!
//! Everything here compiles for `wasm32-unknown-unknown` as well: no tokio, no filesystem, no clock.
//! Callers pass the time in (`now`, unix seconds) and the HTTP transport (`HttpPost`).

#![forbid(unsafe_code)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]

pub mod claim;
pub mod control;
pub mod creds;
pub mod errors;
pub mod hrana;
pub mod keys;
pub mod master;
pub mod needle;
pub mod node_toml;
pub mod paging;
pub mod raft;
pub mod release;
pub mod retry;
pub mod rowsig;
pub mod rpc;
pub mod s3req;
pub mod schema;
pub mod share;
pub mod sigv4;
pub mod stmts;
pub mod time;
pub mod voucher;
pub mod watcher;

pub use errors::AzlinError;

#[cfg(test)]
#[path = "tests/retry_tests.rs"]
mod retry_tests;
#[cfg(test)]
#[path = "tests/stmts_tests.rs"]
mod stmts_tests;
#[cfg(test)]
#[path = "tests/time_twins_tests.rs"]
mod time_twins_tests;
#[cfg(test)]
#[path = "tests/md5_tests.rs"]
mod md5_tests;
#[cfg(test)]
#[path = "tests/schema_tests.rs"]
mod schema_tests;

/// The crate version, which is also the node release version in phase 0.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Fills `buf` from the OS random source (on wasm32: `crypto.getRandomValues`).
pub fn random_bytes(buf: &mut [u8]) {
    getrandom::fill(buf).expect("the OS random source is required");
}

/// `n` random bytes.
pub fn random_vec(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    random_bytes(&mut v);
    v
}

/// A random 128-bit identifier as 26 lowercase base32 characters, with a prefix (`d_`, `ck_`).
pub fn random_id(prefix: &str) -> String {
    let mut b = [0u8; 16];
    random_bytes(&mut b);
    format!("{prefix}{}", b32(&b))
}

/// Lowercase, unpadded base32 (RFC 4648 alphabet).
pub fn b32(bytes: &[u8]) -> String {
    data_encoding::BASE32_NOPAD
        .encode(bytes)
        .to_ascii_lowercase()
}

/// Standard base64 with padding.
pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes standard base64 (padding optional).
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let s = s.trim_end_matches('=');
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(s)
        .ok()
}

/// URL-safe base64 without padding.
pub fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes URL-safe base64 without padding.
pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .ok()
}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

/// Decodes hex of either case.
pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    hex::decode(s).ok()
}

/// `HMAC-SHA256(key, data)`.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(key).expect("any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// SHA-256.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(data).into()
}

/// Constant-time equality.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.ct_eq(b))
}
