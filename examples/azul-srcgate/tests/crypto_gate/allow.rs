//! The allow-list of `crypto_gate.rs`: where a primitive crate is still named outside `azul-crypto`.
//!
//! One line per file and rule, with the exact count and the ledger row of the audit
//! (`crypto_audit_2026-12-09.md`) that moves it. The counts only go down. A line that no longer
//! holds fails the gate, so a migrated site must be struck here. Rows of class D (fixed by an
//! outside protocol) stay for good and say so.
//!
//! The rule is the crate as a path names it (`sha2`), or `dep:<crate>` for a manifest.

use azul_srcgate::Allow;

pub static ALLOWED: [Allow; 55] = [
    Allow::file("examples/azul-crypto/", "CRYPTO-G1: the crate that wraps the primitives"),
    Allow::exactly("examples/azcloud-kit/Cargo.toml", "dep:ed25519_dalek", 1, "CRYPTO-27: a dev-dependency, final. The tests check the signatures of the device and recovery keys with the crate itself, as an oracle. No shipped code names it."),
    Allow::exactly("examples/azcloud-kit/Cargo.toml", "dep:rsa", 1, "CRYPTO-62: class D, final. RFC 9474 fixes blind RSA for the period tokens, and no post-quantum blind signature is standardised."),
    Allow::exactly("examples/azcloud-kit/Cargo.toml", "dep:sha2", 1, "CRYPTO-62: a dev-dependency, final. The tests check the SHA-256 and SHA-384 of the cash codes, the folder blobs and the period token with the crate itself, as an oracle. No shipped code names it."),
    Allow::exactly("examples/azcloud-kit/src/period.rs", "rsa", 1, "CRYPTO-62: class D, final. RFC 9474 fixes blind RSA for the period tokens, and no post-quantum blind signature is standardised. The hashes of the check are the hash role."),
    Allow::exactly("examples/azlin-keys/Cargo.toml", "dep:ed25519_dalek", 1, "CRYPTO-30: a test oracle, a dev-dependency that no shipped code names. The tests of sign.rs use it as the independent control for what the role cannot show with fixed bytes: the small-order encodings are weak keys, its permissive verify accepts the forged signatures (so the vectors are real attacks), and y = 2 is not a point. A known-answer byte string cannot make that crate answer those three questions"),
    Allow::exactly("examples/azul-bridge/Cargo.toml", "dep:md_5", 1, "CRYPTO-54: the bridge login uses the digest scheme the protocol names; stays, loopback only"),
    Allow::exactly("examples/azul-bridge/src/digest.rs", "md5", 1, "CRYPTO-54: the bridge login uses the digest scheme the protocol names; stays, loopback only"),
    Allow::exactly("examples/azul-mail-core/Cargo.toml", "dep:rsa", 1, "CRYPTO-52: DKIM signing is fixed by RFC 6376 (RSA); stays, named here"),
    Allow::exactly("examples/azul-mail-core/src/dkim.rs", "rsa", 3, "CRYPTO-52: DKIM signing is fixed by RFC 6376 (RSA); stays, named here"),
    Allow::exactly("examples/azul-mail/Cargo.toml", "dep:rsa", 1, "CRYPTO-52: DKIM signing is fixed by RFC 6376 (RSA); stays, named here"),
    Allow::exactly("examples/azul-office-core/Cargo.toml", "dep:md_5", 1, "CRYPTO-51: legacy Office decryption is fixed by the file format; decrypt only, stays"),
    Allow::exactly("examples/azul-office-core/Cargo.toml", "dep:sha1", 1, "CRYPTO-51: legacy Office decryption is fixed by the file format; decrypt only, stays"),
    Allow::exactly("examples/azul-office-core/src/xls_crypt.rs", "md5", 1, "CRYPTO-51: legacy Office decryption is fixed by the file format; decrypt only, stays"),
    Allow::exactly("examples/azul-office-core/src/xls_crypt.rs", "sha1", 1, "CRYPTO-51: legacy Office decryption is fixed by the file format; decrypt only, stays"),
    Allow::exactly("examples/azul-password-core/Cargo.toml", "dep:argon2", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/Cargo.toml", "dep:chacha20poly1305", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/Cargo.toml", "dep:sha2", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/src/container.rs", "sha2", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/src/crypto.rs", "argon2", 4, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/src/crypto.rs", "chacha20poly1305", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/src/crypto.rs", "sha2", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-core/src/db.rs", "sha2", 1, "CRYPTO-49: the .azvault container; moves to the kdf, pwhash and aead roles"),
    Allow::exactly("examples/azul-password-manager/Cargo.toml", "dep:hmac", 1, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-password-manager/Cargo.toml", "dep:sha1", 1, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-password-manager/Cargo.toml", "dep:sha2", 1, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-password-manager/src/clipboard.rs", "sha2", 1, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-password-manager/src/totp.rs", "hmac", 1, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-password-manager/src/totp.rs", "sha1", 1, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-password-manager/src/totp.rs", "sha2", 2, "CRYPTO-50: TOTP and HOTP are fixed by RFC 4226 and 6238; stays, named here"),
    Allow::exactly("examples/azul-pay-sandbox/Cargo.toml", "dep:hmac", 1, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/Cargo.toml", "dep:rsa", 1, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/Cargo.toml", "dep:sha1", 1, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/Cargo.toml", "dep:sha2", 1, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/src/util.rs", "hmac", 1, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/src/util.rs", "rsa", 9, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/src/util.rs", "sha1", 1, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-pay-sandbox/src/util.rs", "sha2", 2, "CRYPTO-57: payment webhook checks and the sandbox are fixed by the providers; stay"),
    Allow::exactly("examples/azul-review-link/Cargo.toml", "dep:hmac", 1, "CRYPTO-47: AzReview pairing; moves to the kdf and mac roles"),
    Allow::exactly("examples/azul-review-link/Cargo.toml", "dep:sha2", 1, "CRYPTO-47: AzReview pairing; moves to the kdf and mac roles"),
    Allow::exactly("examples/azul-review-link/src/advert.rs", "sha2", 1, "CRYPTO-47: AzReview pairing; moves to the kdf and mac roles"),
    Allow::exactly("examples/azul-review-link/src/pairing.rs", "hmac", 1, "CRYPTO-47: AzReview pairing; moves to the kdf and mac roles"),
    Allow::exactly("examples/azul-review-link/src/pairing.rs", "sha2", 1, "CRYPTO-47: AzReview pairing; moves to the kdf and mac roles"),
    Allow::exactly("examples/azul-review/Cargo.toml", "dep:sha2", 1, "CRYPTO-37: hash and key-derivation uses; move to hash(role, data) and kdf, SHA-384 for public ids"),
    Allow::exactly("examples/azul-review/src/whiteboard_hash.rs", "sha2", 1, "CRYPTO-37: hash and key-derivation uses; move to hash(role, data) and kdf, SHA-384 for public ids"),
    Allow::exactly("examples/azul-storage/Cargo.toml", "dep:hmac", 1, "CRYPTO-56: S3 request signing is fixed by the S3 protocol (SigV4 is HMAC-SHA-256); stays"),
    Allow::exactly("examples/azul-storage/Cargo.toml", "dep:md_5", 1, "CRYPTO-56: S3 request signing and Content-MD5 are fixed by the S3 protocol; stay"),
    Allow::exactly("examples/azul-storage/Cargo.toml", "dep:sha2", 1, "CRYPTO-56: S3 request signing and Content-MD5 are fixed by the S3 protocol; stay"),
    Allow::exactly("examples/azul-storage/src/s3.rs", "md5", 2, "CRYPTO-56: S3 request signing and Content-MD5 are fixed by the S3 protocol; stay"),
    Allow::exactly("examples/azul-storage/src/sigv4.rs", "hmac", 1, "CRYPTO-56: S3 request signing and Content-MD5 are fixed by the S3 protocol; stay"),
    Allow::exactly("examples/azul-storage/src/sigv4.rs", "sha2", 1, "CRYPTO-56: S3 request signing and Content-MD5 are fixed by the S3 protocol; stay"),
    Allow::exactly("layout/Cargo.toml", "dep:sha2", 1, "CRYPTO-73: the update chain and its digests; moves to the RootBundle with SHA-384"),
    Allow::exactly("layout/examples/verify_update_manifest.rs", "sha2", 2, "CRYPTO-73: the update chain and its digests; moves to the RootBundle with SHA-384"),
    Allow::exactly("layout/src/auth_session.rs", "sha2", 1, "CRYPTO-73: the update chain and its digests; moves to the RootBundle with SHA-384"),
    Allow::exactly("layout/src/updater.rs", "sha2", 8, "CRYPTO-73: the update chain and its digests; moves to the RootBundle with SHA-384"),
];
