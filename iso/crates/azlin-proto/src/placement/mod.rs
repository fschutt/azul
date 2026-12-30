//! Where every shard lives: the cluster map and the placement function.
//!
//! A chunk of 4 MiB is coded into 6 shards (4 data, 2 parity). Its id hashes to one of 16,384
//! placement groups ([`pg_of`]), and [`place`] computes from the map alone which 6 disks hold
//! that group, one per shard position. Every server, every client and the token server run the
//! same integer-only code, so they agree on every platform without asking anybody where a chunk
//! is.
//!
//! - [`map`]: the map (datacenter > server > disk, weights, disk states, the rule) and its checks. It and
//!   [`sign`] are the crate `azlin-cluster-map`, which the apps read the map with as well.
//! - [`draw`]: the straw2 draw, in integer math only.
//! - [`place`]: the placement, the candidate lists readers try, the substitutes writers use.
//! - [`diff`]: what moves between two maps, and what a layout survives.
//! - [`liveness`]: up, down, out and maintenance, and the out set a placement can leave out.
//! - [`balance`]: the fill thresholds.
//! - [`sign`]: the signature, the hash chain, the operator's map key and what a node accepts.
//! - [`open`], [`seeds`]: the signed map as an app reads it, and the list that somebody without a credential gets.
//! - [`address`]: the `azlin://` text and the DNS records of the servers that a new device asks first.
//! - [`rows`]: the tables `cluster_maps` and `map_keys` as a database answers them.
//! - [`gate`]: the burn-in gate a disk passes before it becomes `In`.
//!
//! Everything here is pure: no clock, no I/O. Callers pass the time in.

pub mod balance;
pub mod diff;
pub mod draw;
pub mod gate;
pub mod liveness;
pub mod locate;
pub mod place;
pub mod rows;

/// Keys and maps made up for tests.
#[cfg(any(test, feature = "pins"))]
pub use azlin_cluster_map::fixture;
pub use azlin_cluster_map::{
    address, endpoints, map, mark, names, open, pay_at, prices, seeds, sign, time_servers,
    DATA_SHARDS, PARITY_SHARDS, PG_BITS, PG_COUNT, SHARDS,
};
pub use map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, MapError, Rule, Server, ServerId, ServerState,
};
pub use place::{candidates, place, substitutes, PlaceError, Placement, Placer};

/// The placement group of a chunk: the low 14 bits of the first four bytes (little endian) of
/// BLAKE3 over a fixed prefix and the chunk id. The prefix keeps this hash apart from the other
/// BLAKE3 uses of the same id (the needle checksums).
pub fn pg_of(chunk_id: &[u8; 16]) -> u32 {
    let mut input = [0u8; 27];
    let (prefix, id) = input.split_at_mut(11);
    prefix.copy_from_slice(b"azlin-pg-v1");
    id.copy_from_slice(chunk_id);
    let h = blake3::hash(&input);
    let b = h.as_bytes();
    let first = [b[0], b[1], b[2], b[3]];
    u32::from_le_bytes(first) & (PG_COUNT - 1)
}

#[cfg(test)]
#[path = "tests/locate_tests.rs"]
mod locate_tests;
#[cfg(test)]
#[path = "tests/place_tests.rs"]
mod place_tests;
#[cfg(test)]
#[path = "tests/sim_tests.rs"]
mod sim_tests;
#[cfg(test)]
#[path = "tests/vectors.rs"]
mod vectors;
