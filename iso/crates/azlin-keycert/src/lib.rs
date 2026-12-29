//! Keys the map key vouches for: operator and payments key statements, revocations, the directory that checks
//! them, the signer seam and the witness that proves "this signature was checked" (planning/architecture.md
//! 1.2 rule 7, 2.11, 2.19, 4.1, 5.3; COMMANDS2 0.4 and `keys rotate`; PRICES 1; build unit S45, lane W1-S45a).
//!
//! Authority is a signature, never a row (1.2 rule 7). The map key (in AzCtl's Keychain, Touch ID per
//! signature) vouches for the keys below it: the operator key, which signs what takes access away and what
//! the operator asks the services to do, and the payments key, which signs entitlements. This crate is the ONE
//! answer to "is this key one the map key vouches for, in this role, at this time, and not revoked?", for the
//! three lanes that need it: S13a (entitlements), S13c (the payments service's admin requests) and S45d
//! (operator rows).
//!
//! - [`Cert`] and [`SignerRevocation`]: the two statements a map key signs, as strict canonical text
//!   ([`Statement`], [`Role`], [`Name`], [`TextError`]); domains [`CERT_DOMAIN`] and [`REVOKE_DOMAIN`].
//! - [`Directory`]: the bounded, pure set of verified statements; [`Directory::check`], [`Directory::windows`]
//!   and [`Directory::verify`], which is the only way to a [`Vouched`] (a witness: no `Clone`, no `Default`).
//! - [`MapKeys`]: what the directory needs of the map key chain (implemented in S42-INT over
//!   `azlin_proto::placement::sign`).
//! - [`KeySigner`] and [`MemorySigner`]: whoever holds a private half, and the in-memory one.
//! - [`SignerPublic`], [`SignatureSet`], [`SignerId`]: a public key, the signatures of one message and the id of
//!   a key, the types every signed document of the registry uses. A key is a pair (a classical and a
//!   post-quantum one) and so is a signature: one signature of two is refused. They come from azlin-regbase and
//!   are handed on here with [`Domain`], [`signing_input`] and [`document_verifier`], which an implementation of
//!   [`MapKeys`] needs; their text forms are [`key_text`], [`signature_text`] and [`key_id_text`].
//! - [`MapKeyId`]: the name of a map key generation.
//!
//! Every public item is a seam of a later unit and says which in its `Seam:` line; nothing in this crate reads a
//! clock, opens a random source or touches a file or a socket (a [`MemorySigner`] is given its source).

#![forbid(unsafe_code)]
// no panic in production code (the services and AzCtl run it); tests may unwrap
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

mod directory;
mod ids;
mod signer;
mod statement;
#[cfg(test)]
mod tests;

pub use azlin_regbase::{
    document_verifier, signing_input, DocumentKey, Domain, SignatureSet, SignerId, SignerPublic,
};
pub use directory::{
    CertRefusal, Directory, KeyRefusal, MapKeyRefusal, MapKeys, Vouched, Window,
    MAX_CERTS_PER_ROLE, MAX_REVOCATIONS,
};
pub use ids::{
    key_from_text, key_id_from_text, key_id_text, key_text, signature_from_text, signature_text,
    IdError, MapKeyId, MAX_MAP_KEY_ID,
};
pub use signer::{KeySigner, MemorySigner, SignError};
pub use statement::{
    Cert, IssueError, Name, NameError, Role, SignerRevocation, Statement, TextError, CERT_DOMAIN,
    MAX_NAME, MAX_TEXT, REVOKE_DOMAIN,
};
