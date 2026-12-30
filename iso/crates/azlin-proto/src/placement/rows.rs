//! The tables `cluster_maps`, `map_keys` and those of the signed prices as a database answers them. What stands in a row is a claim: [`super::sign`] checks it.
//!
//! Whoever can write into `cluster_maps` can put rows with high numbers above the newest map. So "the newest 16 rows" are not "the newest
//! maps": a reader that finds no map among them reads further down ([`Walk`]).

use super::sign::{KeyRow, MapRow, MAX_BODY};
use crate::hrana::Row;
use crate::prices::SignedRow;
use crate::units::ByteSize;

/// How many rows of `cluster_maps` one page has, the newest ones first.
pub const POLL_ROWS: usize = 16;

/// The most bytes of map bodies that one page has; the newest row comes whatever its size. 16 rows of a megabyte each would be more
/// than the database answers at once, and a poll that is refused for its size would keep a server on its old map for good. The bodies
/// travel as JSON strings, which makes them longer: a quarter more still fits.
pub const POLL_BUDGET: ByteSize = ByteSize::mib(6);

const _: () = assert!(
    POLL_BUDGET.get() / 4 * 5 < crate::release::SQLD_MAX_RESPONSE_BYTES.get()
        && MAX_BODY as u64 <= POLL_BUDGET.get()
);

/// Above every number that a row can have: a page that begins here has the newest rows.
pub const FROM_THE_TOP: i64 = i64::MAX;

/// A page of the maps of one cluster, the newest first. Its arguments: [`MAX_BODY`], the cluster, [`POLL_BUDGET`], and the highest number
/// it may have ([`FROM_THE_TOP`]).
///
/// It has [`POLL_ROWS`] rows as long as their bodies add up to the budget, and its first row whatever its size. A body over [`MAX_BODY`]
/// arrives empty, so it is refused unparsed, and it counts nothing. The first map of a cluster has the number 1, and a row with a lower one
/// is not listed.
#[must_use]
pub fn maps_sql() -> String {
    format!(
        "select cluster, epoch, case when length(body) <= ?1 then body else '' end as body, hash, key_gen, sig, created_at from (\
         select *, row_number() over (order by epoch desc) as n, \
         sum(case when length(body) <= ?1 then length(body) else 0 end) over (order by epoch desc rows between unbounded preceding and current row) as upto \
         from cluster_maps where cluster = ?2 and epoch between 1 and ?4) \
         where n <= {POLL_ROWS} and (n = 1 or upto <= ?3) order by epoch desc"
    )
}

/// The highest number of the page below `page`. None when nothing can stand below it.
#[must_use]
pub fn below(page: &[MapRow]) -> Option<i64> {
    let lowest = page.iter().map(|row| row.epoch).min()?;
    i64::try_from(lowest)
        .ok()?
        .checked_sub(1)
        .filter(|top| *top > 0)
}

/// How a reader that looks again and again finds the newest map below rows that are none. Each look reads the newest page. When no row of
/// it can be the newest map, the look reads one page more, and the next look goes on below that one. When a page has a map, or nothing is
/// left below, the next look begins at the top again.
///
/// Example: forty bad rows lie above map 12. The first look reads the newest page and the second one, the next look the newest and the
/// third, which has map 12. No look reads more than two pages, however many bad rows somebody writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Walk {
    /// The highest number of the page to go on with.
    next: Option<i64>,
}

impl Walk {
    /// After the newest page: the highest number of the second page to read, if one is needed. `found`: whether a row of `newest` can be
    /// the newest map ([`super::sign::may_be_newest`]).
    pub fn second_page(&mut self, newest: &[MapRow], found: bool) -> Option<i64> {
        let under = below(newest).filter(|_| !found);
        // rows were taken away since the last look: the page to go on with may lie among the newest ones now
        self.next = under.map(|under| self.next.map_or(under, |next| next.min(under)));
        self.next
    }

    /// After the second page. `found` as in [`Walk::second_page`].
    pub fn read(&mut self, second: &[MapRow], found: bool) {
        self.next = below(second).filter(|_| !found);
    }
}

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
