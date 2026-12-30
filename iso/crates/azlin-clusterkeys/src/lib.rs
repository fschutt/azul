//! The keys of a storage cluster: what each one is for, what it means when it is gone, and what brings the cluster back.
//!
//! - [`keys`]: every kind of key that a cluster has, what its loss means, and where its second copy lies.
//! - [`root`]: the founding of a cluster, and a new map key from the root key when the old one is lost.
//! - [`kit`]: the recovery kit, one text for a sheet of paper in a safe. With it and an empty computer the operator opens the off-site
//!   copy, reads the export of the databases and signs the next map.
//! - [`shares`]: the payments key as three texts, any two of which give it back.
//! - [`identity`]: how the keys of the metadata groups and the payments keys may change from one map to the next.
//! - [`version`], [`finalize`], [`rollback`]: which formats the servers may write, when a newer one begins, and when a server may still
//!   go back to the release before.
//!
//! An example of the whole: the office burns down, with the three servers and the only laptop. The operator takes the kit out of the
//! safe, types it into AzCtl on a new laptop, and rents three servers. The kit opens the copy at the other provider. The root key in it
//! vouches for a new map key, so the apps of the customers accept the new servers, and nobody gets a new connection text.
//!
//! The crate reads no clock, no file and no network. The time and the random source are passed in.

#![forbid(unsafe_code)]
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

pub mod finalize;
pub mod identity;
pub mod keys;
pub mod kit;
mod kit_text;
pub mod rollback;
pub mod root;
pub mod shares;
pub mod version;
