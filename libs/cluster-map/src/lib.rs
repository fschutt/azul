//! The signed map of a storage cluster: which servers it has, how to reach them, which disks they hold, and the rules by which a
//! file's pieces are spread over them. The operator signs it; every server and every app checks it with this crate.
//!
//! - [`map`]: what stands in a map, and what a map must keep to be used at all.
//! - [`names`]: the hashes that name a server's key, the root key and one state of the map.
//! - [`mark`]: which map is meant, its number and its hash.
//! - [`keys`]: the root key, the map keys it vouches for, and which of them a reader trusts.
//! - [`sign`]: the signature, the chain of the maps, and what a server takes when it is offered new ones.
//! - [`dispute`]: two valid maps with one number, and how the root key settles it.
//! - [`endpoints`]: where a server finds the operator's databases, and with which token.
//! - [`address`]: the `azlin://` text and the DNS records by which a new device finds the cluster.
//! - [`open`]: the same question for a program that holds nothing but bytes: an app that asked a server for the map.
//! - [`pay_at`]: where somebody pays for storage.
//! - [`time_servers`]: whom the servers ask for the time.
//! - [`prices`]: which map keys may sign the prices that an app shows, and which one it has seen before.
//!
//! **What a reader can rely on.** A map counts only when a map key signed it for which the root key vouches, and the reader knows the
//! name of the root key from somewhere else: `node.toml` on a server, the `azlin://` text in an app. Both signatures of suite 3
//! (Ed25519 and ML-DSA-87) must hold. A reader that has seen map 7 takes no map 6, whoever delivers it, and no second map 7.
//! The two answers "this map is newer than this program" and "this is no map of ours" are never mixed up: the first one is given
//! only for a map whose signature holds.
//!
//! **What it cannot know.** That there is a newer map which nobody showed it. A server that holds a map back can do so until the
//! reader asks another one.
//!
//! The crate reads no clock, no file and no network. It builds for the browser as well.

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

pub mod address;
pub mod dispute;
pub mod endpoints;
#[cfg(any(test, feature = "fixtures"))]
#[allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "keys and maps made up for tests: one that cannot be made fails the test"
)]
pub mod fixture;
pub mod keys;
pub mod map;
pub mod mark;
pub mod names;
pub mod open;
pub mod pay_at;
pub mod prices;
pub mod seeds;
pub mod sign;
pub mod time_servers;

/// The placement groups: a piece belongs to the group that the low 14 bits of its hash name. Fixed: another number moves every
/// piece.
pub const PG_BITS: u8 = 14;
/// 16,384 placement groups.
pub const PG_COUNT: u32 = 1 << PG_BITS;
/// The pieces of the class `standard`: 4 with data and 2 spare ones.
pub const SHARDS: usize = 6;
/// The pieces that together give the data back.
pub const DATA_SHARDS: usize = 4;
/// The pieces that may be lost.
pub const PARITY_SHARDS: usize = 2;
