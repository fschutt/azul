//! The operator's prices as a node sees them, for the answer to `price_list`. A node sells nothing: it hands on what the operator signed,
//! and an app checks the signatures itself (`azlin_cluster_map::prices`).
//!
//! Every few minutes the node reads the signed price lists and the announced changes, checks them with the map keys that it believes, and
//! keeps the rows that count beside its map. A list that it took stays: a database that was put back to last week, or a deleted row,
//! brings no older price back, also not after a restart.
//!
//! **"No price list" and "the prices were not read" are two answers.** An app that heard "none" for both would show a cluster without
//! prices while the database is away.

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use azlin_known::{Read as Known, Why};
use azlin_proto::args;
use azlin_proto::outcome::Read;
use azlin_proto::placement::map::SignUp as InTheMap;
use azlin_proto::placement::rows::{price_row, POLL_BUDGET};
use azlin_proto::placement::sign::MapTrust;
use azlin_proto::prices::{verify_change, verify_ladder, Book, SignedRow, MAX_BODY, MAX_ROWS};
use azlin_proto::units::{Secs, UnixSecs};
use azlin_wire::ids::PricesNumber;
use azlin_wire::verbs::SignUp;
use serde::{Deserialize, Serialize};

use super::{write_json, KeysFile};
use crate::s3d::control::{read_json_state, Control};
use crate::s3d::native::pay::{Listed, Prices};
use crate::util::http::ControlClient;

/// The signed price lists and changes that this node took last, in the state home.
pub const PRICES_FILE: &str = "prices.json";
/// So often a node reads the prices. The payments service takes a new list within ten minutes as well.
const EVERY: Secs = Secs::mins(5);

/// The operator's prices, as the database lists them or as this node keeps them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PriceRows {
    pub(super) lists: Vec<SignedRow>,
    pub(super) changes: Vec<SignedRow>,
}

/// What the database said last about the price lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// Not a word yet, or it could not be reached.
    NoAnswer,
    /// It has none.
    NoList,
    /// It has some. Whether one of them counts is another question.
    Lists,
}

struct Inner {
    kept: PriceRows,
    file: KeysFile,
    said: Said,
    /// When the database answered last.
    read_at: Option<UnixSecs>,
    answer: Known<Listed>,
}

/// What this node knows of the prices.
pub(super) struct PriceState {
    dir: Option<PathBuf>,
    inner: RwLock<Inner>,
}

impl PriceState {
    /// The prices from the state home, checked again with `trust` like new ones. A file that does not read is not a reason to stand
    /// still, unlike the one of the map: the next read of the database brings the rows again.
    pub(super) fn load(dir: Option<PathBuf>, trust: &MapTrust, now: UnixSecs) -> PriceState {
        let kept = match dir
            .as_ref()
            .map(|dir| read_json_state(&dir.join(PRICES_FILE)))
        {
            Some(Read::Found(rows)) => rows,
            None | Some(Read::Absent) => PriceRows::default(),
            Some(Read::Failed(why)) => {
                log::error!(target: "azlin::map", "the kept prices do not read ({why}); the next poll brings them again");
                PriceRows::default()
            }
        };
        let said = Said::NoAnswer;
        let answer = answer(trust, &kept, said, now);
        PriceState {
            dir,
            inner: RwLock::new(Inner {
                kept,
                file: KeysFile::Same,
                said,
                read_at: None,
                answer,
            }),
        }
    }

    pub(super) fn listed(&self) -> Known<Listed> {
        let inner = self.inner.read().unwrap_or_else(|p| p.into_inner());
        inner.answer.clone()
    }

    /// Whether the prices are to be read again at `now`.
    fn is_due(&self, now: UnixSecs) -> bool {
        let inner = self.inner.read().unwrap_or_else(|p| p.into_inner());
        // a time in the future is one of a clock that was set back: read again
        let age = inner.read_at.and_then(|at| now.since(at));
        age.is_none_or(|age| age >= EVERY)
    }

    /// Reads the prices when it is time, and says in words what did not count.
    pub(super) async fn poll(
        &self,
        c: &ControlClient,
        trust: &MapTrust,
        now: UnixSecs,
    ) -> Vec<String> {
        if !self.is_due(now) {
            return Vec::new();
        }
        let ask = || args![MAX_BODY as i64, MAX_ROWS as i64, POLL_BUDGET.to_i64()];
        let lists = c.query(LISTS_SQL, ask()).await;
        let changes = c.query(CHANGES_SQL, ask()).await;
        match (lists, changes) {
            (Ok(lists), Ok(changes)) => {
                let offered = PriceRows {
                    lists: lists.iter().map(price_row).collect(),
                    changes: changes.iter().map(price_row).collect(),
                };
                self.take(trust, &offered, now)
            }
            (Err(why), _) | (_, Err(why)) => {
                self.not_read(trust, now);
                vec![format!("the prices were not read: {why}")]
            }
        }
    }

    /// The database did not answer. What is kept stays, and a list whose time has come is sold from now on.
    fn not_read(&self, trust: &MapTrust, now: UnixSecs) {
        let mut inner = self.inner.write().unwrap_or_else(|p| p.into_inner());
        inner.answer = answer(trust, &inner.kept, inner.said, now);
    }

    /// Takes the rows of `offered` that count, and says in words which ones do not.
    pub(super) fn take(&self, trust: &MapTrust, offered: &PriceRows, now: UnixSecs) -> Vec<String> {
        let mut said = Vec::new();
        let mut inner = self.inner.write().unwrap_or_else(|p| p.into_inner());
        inner.said = if offered.lists.is_empty() {
            Said::NoList
        } else {
            Said::Lists
        };
        inner.read_at = Some(now);
        // without a key that it believes, a node can judge neither the rows it has nor the new ones
        if !trust.trusted().is_empty() {
            let at = now.get();
            let (_, refused) = Book::from_rows(trust, &offered.lists, &offered.changes, at);
            said.extend(
                refused
                    .iter()
                    .map(|r| format!("{} {} does not count: {}", r.table, r.id, r.refusal)),
            );
            let kept = PriceRows {
                lists: joined(
                    &inner.kept.lists,
                    &offered.lists,
                    |row| verify_ladder(trust, row, at).is_ok(),
                    |number| said.push(another("price list", number)),
                ),
                changes: joined(
                    &inner.kept.changes,
                    &offered.changes,
                    |row| verify_change(trust, row, at).is_ok(),
                    |number| said.push(another("price change", number)),
                ),
            };
            if kept != inner.kept || inner.file == KeysFile::Behind {
                inner.file = self.write(&kept, &mut said);
                inner.kept = kept;
            }
        }
        inner.answer = answer(trust, &inner.kept, inner.said, now);
        said
    }

    fn write(&self, rows: &PriceRows, said: &mut Vec<String>) -> KeysFile {
        let Some(dir) = &self.dir else {
            return KeysFile::Same;
        };
        match write_json(&dir.join(PRICES_FILE), rows) {
            Ok(()) => KeysFile::Same,
            Err(why) => {
                said.push(format!(
                    "the prices could not be written down ({why}); the next poll writes them again"
                ));
                KeysFile::Behind
            }
        }
    }
}

fn another(what: &str, number: u64) -> String {
    format!("{what} {number} is signed twice with other words; the one that was seen first stays")
}

/// For every number the one row that counts, by number. A row that is kept stays when the database has it no more. The same document
/// signed by a later map key takes its place, and another document with the same number does not: `is_another` hears of it.
fn joined(
    kept: &[SignedRow],
    offered: &[SignedRow],
    counts: impl Fn(&SignedRow) -> bool,
    mut is_another: impl FnMut(u64),
) -> Vec<SignedRow> {
    let mut rows: BTreeMap<u64, SignedRow> = BTreeMap::new();
    for row in kept.iter().chain(offered).filter(|row| counts(row)) {
        match rows.entry(row.version) {
            Entry::Vacant(place) => {
                place.insert(row.clone());
            }
            Entry::Occupied(place) if place.get().hash != row.hash => is_another(row.version),
            Entry::Occupied(mut place) => {
                if place.get().key_gen < row.key_gen {
                    place.insert(row.clone());
                }
            }
        }
    }
    rows.into_values().collect()
}

/// What a node that keeps `rows` says about the prices at `now`.
fn answer(trust: &MapTrust, rows: &PriceRows, said: Said, now: UnixSecs) -> Known<Listed> {
    let (book, _) = Book::from_rows(trust, &rows.lists, &rows.changes, now.get());
    let Some(on_sale) = book.active(now.get()) else {
        if !book.ladders.is_empty() {
            // the lists that are signed are sold later
            return Known::Known(Listed::NotSigned);
        }
        if !rows.lists.is_empty() {
            return Known::NotKnown(Why::Unreadable);
        }
        return match said {
            Said::NoList => Known::Known(Listed::NotSigned),
            Said::NoAnswer => Known::NotKnown(Why::NoAnswer),
            Said::Lists => Known::NotKnown(Why::Unreadable),
        };
    };
    let signed = azlin_priceview::signed_rows(&book, &rows.lists);
    // the words about a price that cannot be written are for the payments service, which makes them
    let (_, coming) =
        azlin_priceview::scheduled_changes(&book, &signed, now.get(), &mut Vec::new());
    let bytes = azlin_priceview::signed_prices(on_sale, coming, &signed, trust.rows())
        .and_then(|prices| prices.to_bytes().ok());
    match (PricesNumber::new(on_sale.version), bytes) {
        (Some(number), Some(bytes)) => Known::Known(Listed::Signed {
            number,
            bytes: bytes.into(),
        }),
        (None, _) | (_, None) => Known::NotKnown(Why::Unreadable),
    }
}

/// The word of the answer for what the signed map says. How large a free account is, a client reads in the map itself.
const fn sign_up(signed: &InTheMap) -> SignUp {
    match signed {
        InTheMap::Paid => SignUp::Paid,
        InTheMap::Free(_) => SignUp::Free,
        InTheMap::Invited => SignUp::Invited,
    }
}

/// What this server says about its prices, for `price_list`. How somebody gets an account stands in the map that this server took, so
/// a server without a map says so, and nobody can turn `Invited` into `Free` with a row in the database.
pub fn prices_of(control: &Control) -> Known<Arc<Prices>> {
    let Some(state) = control.map() else {
        return Known::NotThere;
    };
    let Some(held) = state.current() else {
        return Known::NotKnown(Why::NoAnswer);
    };
    let sign_up = sign_up(&held.map.sign_up);
    let prices = |list| Arc::new(Prices { sign_up, list });
    state.prices().map(prices)
}

/// The newest price lists (args: [`MAX_BODY`], [`MAX_ROWS`], [`POLL_BUDGET`]), as long as their texts add up to the budget. A text that is
/// too long arrives empty and does not count.
pub(crate) const LISTS_SQL: &str = "select version, case when length(body) <= ?1 then body else '' end as body, hash, key_gen, sig, created_at from (\
     select *, row_number() over (order by version desc) as n, \
     sum(case when length(body) <= ?1 then length(body) else 0 end) over (order by version desc rows between unbounded preceding and current row) as upto \
     from price_ladders) \
     where n <= ?2 and upto <= ?3 order by version desc";

/// The same for the announced changes.
pub(crate) const CHANGES_SQL: &str = "select id as version, case when length(body) <= ?1 then body else '' end as body, hash, key_gen, sig, created_at from (\
     select *, row_number() over (order by id desc) as n, \
     sum(case when length(body) <= ?1 then length(body) else 0 end) over (order by id desc rows between unbounded preceding and current row) as upto \
     from price_changes) \
     where n <= ?2 and upto <= ?3 order by id desc";

#[cfg(test)]
#[path = "prices_test.rs"]
mod tests;
