//! The hits of the entries of cache.azlin.io, for `azci cache evict`. The Worker has no write path to the cache database, so it
//! counts in a SECOND Turso database that holds counters and no cache: for each entry that is asked for and found it adds one to the row
//! of (day, key) of the table `hits` (`hits-schema.sql`): the key of the entry and the UTC day, no address and no name of a visitor. The
//! Worker holds the write token of that database (a leak of it can only edit counters); this reads it with a READ token on the
//! machine of the owner, as the sum of the last [`DAYS`] days for each key. Rows older than that are taken out by the Worker once a day.

use std::collections::HashMap;

use crate::{
    cache,
    cache_db::{Arg, Db},
    cache_meta,
};

/// How far back the hits count.
pub const DAYS: u64 = 90;
/// The schema of the counter database, as the repository holds it; `azci cache init-hits-db` runs this text.
pub const SCHEMA: &str = include_str!("../../azci-cache/hits-schema.sql");
/// More rows than this are not read: the cache holds a few thousand entries.
pub const MOST_ROWS: usize = 200_000;

const QUERY: &str = "SELECT key, SUM(n) FROM hits WHERE day >= ?1 GROUP BY key";

/// The first day that counts when it is `now_s`.
pub fn first_day(now_s: u64) -> String {
    cache_meta::day_of(now_s.saturating_sub(DAYS * 86_400))
}

/// The hits of each entry key in the last [`DAYS`] days. An error says why (the token is refused, the table is not there): the caller
/// falls back to the ranking by the saved time and the lock files.
pub fn read(db: &Db, now_s: u64) -> Result<HashMap<String, u64>, String> {
    let answer = db.one(QUERY, vec![Arg::text(&first_day(now_s))]).map_err(|why| {
        if why.contains("no such table") {
            format!("{why} (azci cache init-hits-db makes the table)")
        } else {
            why
        }
    })?;
    if answer.rows.len() > MOST_ROWS {
        return Err(format!("the counter database has {} keys, at most {MOST_ROWS} are read", answer.rows.len()));
    }
    let mut hits: HashMap<String, u64> = HashMap::new();
    for row in &answer.rows {
        let key = row[0].text();
        if !cache::valid_id(&key) {
            continue;
        }
        let total = hits.entry(key).or_insert(0);
        *total = total.saturating_add(row[1].int().max(0) as u64);
    }
    Ok(hits)
}

#[cfg(test)]
#[path = "cache_hits_test.rs"]
mod tests;
