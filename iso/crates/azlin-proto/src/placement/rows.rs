//! The tables `cluster_maps`, `map_keys` and those of the signed prices as a database answers them. What stands in a row is a claim: [`super::sign`] checks it.

use super::sign::{KeyRow, MapRow, MAX_BODY};
use crate::hrana::Row;
use crate::prices::SignedRow;
use crate::units::ByteSize;

/// How many rows of `cluster_maps` one poll reads, the newest ones.
pub const POLL_ROWS: usize = 16;

/// The most bytes of map bodies that one poll asks for; the newest row comes whatever its size. 16 rows of a megabyte each would be more
/// than the database answers at once, and a poll that is refused for its size would keep a server on its old map for good. The bodies
/// travel as JSON strings, which makes them longer: a quarter more still fits.
pub const POLL_BUDGET: ByteSize = ByteSize::mib(6);

const _: () = assert!(
    POLL_BUDGET.get() / 4 * 5 < crate::release::SQLD_MAX_RESPONSE_BYTES.get()
        && MAX_BODY as u64 <= POLL_BUDGET.get()
);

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

/// A row of `map_keys`; none when one of its generations is no number of a key. The column `vouched_by` is empty: only the root vouches.
#[must_use]
pub fn key_row(r: Row<'_>) -> Option<KeyRow> {
    Some(KeyRow {
        gen: u32::try_from(r.i64("gen")).ok()?,
        cluster: r.str("cluster"),
        uses: r.str("uses"),
        lowest: u32::try_from(r.i64("lowest")).ok()?,
        pubkey: r.str("pubkey"),
        vouch: r.opt_str("vouch").unwrap_or_default(),
        activated_at: r.i64("activated_at"),
    })
}

/// A signed document about prices, whose number the query calls `version`: a price list, or an announced change.
#[must_use]
pub fn price_row(r: Row<'_>) -> SignedRow {
    SignedRow {
        version: u64::try_from(r.i64("version")).unwrap_or(0),
        body: r.str("body"),
        hash: r.str("hash"),
        key_gen: r.opt_i64("key_gen").and_then(|gen| u32::try_from(gen).ok()),
        sig: r.opt_str("sig"),
        created_at: r.i64("created_at"),
    }
}
