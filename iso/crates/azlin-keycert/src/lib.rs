//! The operator's word that a key below the map keys has ended (`azlin-key-revoke-v1`).
//!
//! Example: the disk of the payments service was stolen on Tuesday. The operator signs "the payments key `3f..` signs nothing that counts
//! since Monday evening" with his map key, and from then on no server takes a paper of that key that says it was made later.
//!
//! The keys themselves need no certificate: the signed map names them, the payments key and the identity key of each metadata group. The
//! regular change of a key needs no such word either, there the old key ends on the day that the map says.

#![forbid(unsafe_code)]
// no panic in production code: the store and azctl run it; tests may unwrap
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

mod revocation;

pub use azlin_regbase::SignerId;
pub use revocation::{NotIssued, Role, SignerRevocation, TextError, FORMAT, MAX_TEXT};
