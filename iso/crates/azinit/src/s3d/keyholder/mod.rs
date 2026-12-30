//! The keys of the metadata group on one server: who holds them, what they sign, and what the server remembers about them.
//!
//! - [`here::Keys`]: what the rest of the node sees. Typed questions only: a credential with these facts, the next step of the group's
//!   keys. A question that gives a key out, or signs any bytes, does not exist.
//! - [`holder`]: opens and seals with the node's own key, for the servers that the newest signed map names as voters.
//! - [`pins`]: the numbers of the keys in a file beside the database, so that a database of last week brings no old key back.
//! - [`identity`]: a new identity key until the signed map names it.
//!
//! All of it runs in the process of the node now.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod here;
pub mod holder;
pub mod identity;
pub mod pins;

pub use here::{Keys, NoStep, Step};
pub use pins::{Before, NotKept, Pins};
