//! Types shared by the storage node, the token server, `ctl` and the Cloudflare Workers.
//!
//! Everything here compiles for `wasm32-unknown-unknown` as well: no tokio, no filesystem, no clock.
//! Callers pass the time in (`now`, unix seconds) and the HTTP transport (`HttpPost`).

#![forbid(unsafe_code)]
// RCONTROL17 RC20: no panic in production code (the node, the token server and the Workers run
// it); the few invariants that stay carry an `allow` with their proof
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]
// ARCH30-3: the one place the test targets are excused (scripts/lints.py counts every other call): a test asks the file system it just
// built, and a failed stat fails its assertion. Production code is not under it: the lib built without `cfg(test)` still reports.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "a test asserts on the files it made: a failed stat fails the assertion"
    )
)]

pub mod acme;
pub mod admin_doc;
pub mod admin_token;
pub mod age;
pub mod alerts;
pub mod announce;
#[cfg(feature = "approvals")]
pub mod approval;
pub mod authority;
pub mod backup;
pub mod bucket;
pub mod budget;
pub mod cadence;
pub mod claim;
pub mod contract4;
pub mod control;
pub mod creds;
pub mod ct;
pub mod dbs;
pub mod der;
pub mod disklife;
pub mod errors;
pub mod events;
pub mod fill;
pub mod hrana;
pub mod hwcheck;
pub mod image;
pub mod ingest;
pub mod interfaces;
pub mod inventory;
pub mod iso_start;
pub mod kernel_needs;
pub mod keys;
pub mod ladder;
pub mod lease;
pub mod master;
pub mod memory;
pub mod mutants;
pub mod needle;
pub mod netops;
pub mod node_json;
pub mod node_toml;
pub mod nodesig;
pub mod order;
pub mod outcome;
pub mod page;
pub mod paging;
pub mod payment_events;
pub mod pghealth;
// the tests' pins (ARCH27 RF12): files of the checkout, never in a build that ships
#[cfg(any(test, feature = "pins"))]
#[allow(
    clippy::disallowed_methods,
    reason = "the tests' kit is test code that the other crates' dev-dependencies compile into this lib (feature `pins`): its stats are the gates' own, and a gate that finds too few files fails its own minimum; the one allowance beside the unit tests' (ARCH30-3)"
)]
pub mod pins;
pub mod placement;
pub mod prices;
pub mod private;
pub mod profile;
// the typed control-database reads: a const Select of bounded columns, strict rows, NodeWritten / Verified (ARCH31-5)
pub mod q;
// the statement registry's harness: every registered statement prepared on every schema it keeps (azlin-proto has no SQLite:
// a crate that tests with one implements `q_registry::Sql`), compiled in with the feature `pins` as the other tests' kit is
#[cfg(any(test, feature = "pins"))]
pub mod q_registry;
pub mod raft;
pub mod receipt;
pub mod release;
#[cfg(feature = "approvals")]
pub mod relkey;
pub mod restore_latch;
// the shape matrix of `restore_requests` (X-DELTA-OFFSITE5): data for the tests of the crates that read the table,
// compiled in with the feature `pins` as the other tests' kit is, never in a build that ships
#[cfg(any(test, feature = "pins"))]
pub mod restore_matrix;
pub mod restore_status;
pub mod retry;
pub mod rowsig;
pub mod rpc;
pub mod s3req;
pub mod schema;
pub mod sealed_file;
pub mod scrub;
pub mod secret;
pub mod server_word;
#[cfg(feature = "shares")]
pub mod shamir;
pub mod shape;
pub mod shard;
pub mod share;
pub mod sigv4;
pub mod stamps;
pub mod stmts;
pub mod time;
pub mod time_doc;
pub mod units;
pub mod upgrade_mark;
pub mod usage;
pub mod voucher;
pub mod watcher;
// question 1 of the ten (ARCH29 9.4) as a compile error: `witness!` and the one list of the crate's witness types (ARCH31-6)
pub mod witness;

pub use errors::AzlinError;
pub use secret::Secret;

#[cfg(test)]
#[path = "tests/acme_tests.rs"]
mod acme_tests;
#[cfg(test)]
#[path = "tests/admin_doc_tests.rs"]
mod admin_doc_tests;
#[cfg(test)]
#[path = "tests/ar3_gates_tests.rs"]
mod ar3_gates_tests;
#[cfg(test)]
#[path = "tests/boundary_tests.rs"]
mod boundary_tests;
#[cfg(test)]
#[path = "tests/contract_tests.rs"]
mod contract_tests;
#[cfg(test)]
#[path = "tests/facts_tests.rs"]
mod facts_tests;
#[cfg(test)]
#[path = "tests/ingest_tests.rs"]
mod ingest_tests;
#[cfg(test)]
#[path = "tests/inventory_tests.rs"]
mod inventory_tests;
#[cfg(test)]
#[path = "tests/ladder_tests.rs"]
mod ladder_tests;
#[cfg(test)]
#[path = "tests/md5_tests.rs"]
mod md5_tests;
#[cfg(test)]
#[path = "tests/outcome_tests.rs"]
mod outcome_tests;
#[cfg(test)]
#[path = "tests/prices_tests.rs"]
mod prices_tests;
#[cfg(test)]
#[path = "tests/private_gates_tests.rs"]
mod private_gates_tests;
#[cfg(test)]
#[path = "tests/raft_golden_tests.rs"]
mod raft_golden_tests;
#[cfg(test)]
#[path = "tests/restore_keys_gate_tests.rs"]
mod restore_keys_gate_tests;
#[cfg(test)]
#[path = "tests/retry_tests.rs"]
mod retry_tests;
#[cfg(test)]
#[path = "tests/revocation_gate_tests.rs"]
mod revocation_gate_tests;
#[cfg(test)]
#[path = "tests/secret_gate_tests.rs"]
mod secret_gate_tests;
#[cfg(test)]
#[path = "tests/secret_tests.rs"]
mod secret_tests;
#[cfg(test)]
#[path = "tests/stmts_tests.rs"]
mod stmts_tests;
#[cfg(test)]
#[path = "tests/time_twins_tests.rs"]
mod time_twins_tests;
#[cfg(test)]
#[path = "tests/units_gate_tests.rs"]
mod units_gate_tests;
#[cfg(test)]
#[path = "tests/usage_tests.rs"]
mod usage_tests;

/// The release that this node program is. Inside an image it is the image's version (`v1.2.0`), which
/// `azctl build` gives to the compiler as `AZLIN_IMAGE_VERSION`. A developer's build has no release and says
/// `dev`; `image/build.sh` puts no such program into an image.
///
/// A node compares it with the release that its row asks for. With the crate's version here (`0.1.0`,
/// whatever the release was) a node never found itself on the release it had just taken: it took the same
/// one again every day, and a rollout waited for it without end.
pub fn version() -> &'static str {
    match option_env!("AZLIN_IMAGE_VERSION") {
        Some(image) if !image.is_empty() => image,
        _ => "dev",
    }
}

/// Fills `buf` from the OS random source (on wasm32: `crypto.getRandomValues`). It does not fail
/// on our targets (Linux getrandom(2) blocks until seeded; the Workers' crypto does not fail), and
/// a process without randomness must not make keys, so the one panic stays.
#[allow(clippy::expect_used)]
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

/// `HMAC-SHA256(key, data)`. HMAC takes a key of any length (`new_from_slice` never fails for
/// it), and a made-up MAC must never stand in for a real one, so the one invariant stays.
#[allow(clippy::expect_used)]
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
