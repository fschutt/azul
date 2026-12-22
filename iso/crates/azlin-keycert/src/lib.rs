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
//! - [`Cert`] and [`Revocation`]: the two statements a map key signs, as strict canonical text
//!   ([`Statement`], [`Role`], [`Name`], [`TextError`]); domains [`CERT_DOMAIN`] and [`REVOKE_DOMAIN`].
//! - [`Directory`]: the bounded, pure set of verified statements; [`Directory::check`], [`Directory::windows`]
//!   and [`Directory::verify`], which is the only way to a [`Vouched`] (a witness: no `Clone`, no `Default`).
//! - [`MapKeys`]: what the directory needs of the map key chain (implemented in S42-INT over
//!   `azlin_proto::placement::sign`).
//! - [`KeySigner`] and [`MemorySigner`]: whoever holds a private half, and the in-memory one; [`signing_input`]:
//!   the one signing rule, a signature covers `domain || 0x00 || message` (COMMON-W1R R4).
//! - [`KeyId`], [`MapKeyId`], [`PublicKey`], [`Signature`]: the value types. This crate's 8-byte `KeyId` is not
//!   `azlin_keys::KeyId`: import it by its qualified path (COMMON-W1R R3 g).
//!
//! Every public item is a seam of a later unit and says which in its `Seam:` line; nothing in this crate reads a
//! clock, draws randomness or touches a file or a socket.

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

pub use directory::{
    CertRefusal, Directory, KeyRefusal, MapKeyRefusal, MapKeys, Vouched, Window,
    MAX_CERTS_PER_ROLE, MAX_REVOCATIONS,
};
pub use ids::{IdError, KeyId, MapKeyId, PublicKey, Signature, MAX_MAP_KEY_ID};
pub use signer::{signing_input, BadDomain, KeySigner, MemorySigner, SignError, MAX_DOMAIN};
pub use statement::{
    Cert, IssueError, Name, NameError, Revocation, Role, Statement, TextError, CERT_DOMAIN,
    MAX_NAME, MAX_TEXT, REVOKE_DOMAIN,
};
