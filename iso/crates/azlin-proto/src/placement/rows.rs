//! The tables `cluster_maps` and `map_keys` as a database answers them. What stands in a row is a claim: [`super::sign`] checks it.

use super::sign::{KeyRow, MapRow};
use crate::hrana::Row;

/// A row of `cluster_maps`. A number that is none becomes one that no map has, so the row is refused with the rest.
#[must_use]
pub fn map_row(r: Row<'_>) -> MapRow {
    MapRow {
        cluster: r.str("cluster"),
        epoch: u64::try_from(r.i64("epoch")).unwrap_or(0),
        body: r.str("body"),
        hash: r.str("hash"),
        key_gen: u32::try_from(r.i64("key_gen")).unwrap_or(u32::MAX),
        sig: r.str("sig"),
        created_at: r.i64("created_at"),
    }
}

/// A row of `map_keys`; none when its generation is no number of a key. The column `vouched_by` is empty: only the root vouches.
#[must_use]
pub fn key_row(r: Row<'_>) -> Option<KeyRow> {
    Some(KeyRow {
        gen: u32::try_from(r.i64("gen")).ok()?,
        pubkey: r.str("pubkey"),
        vouch: r.opt_str("vouch").unwrap_or_default(),
        activated_at: r.i64("activated_at"),
    })
}
