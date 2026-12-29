//! The price lists under the operator's signature, when the map key is replaced.
//!
//! The map key signs three kinds of lists besides the maps: the prices, the changes of prices, and the prices of other providers that
//! ours are computed from. A list counts as long as the key that signed it. A day after the next key began, a token server that is
//! started again would take none of them: it would sell nothing, and nobody could renew a drive. So `azctl map key rotate` signs
//! them all again. A list stays word for word as it is, and gets a new signature.
//!
//! A list by the thief of the old key gets none. It counts for nobody from then on, but it stays in the database and holds its number
//! ([`super::prices`] gives the next list a number after it).

use std::fmt;

use azlin_proto::args;
use azlin_proto::ladder::Competitors;
use azlin_proto::placement::sign::{MapKey, MapTrust};
use azlin_proto::prices::{self, Ladder, PriceChange, SignedRow};
use azlin_proto::time::rfc3339;
use azlin_proto::units::{OperatorClock, UnixSecs};

use super::control::Ctl;
use super::out;
use super::prices::{money, price_rows, signed_row};

/// The kinds of lists, each with a table of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// Our prices.
    Ladder,
    /// Who bought by an older list pays by a newer one from a day on.
    Change,
    /// The prices of other providers.
    Competitors,
}

impl ListKind {
    const ALL: [ListKind; 3] = [ListKind::Ladder, ListKind::Change, ListKind::Competitors];

    #[must_use]
    pub const fn table(self) -> &'static str {
        match self {
            ListKind::Ladder => "price_ladders",
            ListKind::Change => "price_changes",
            ListKind::Competitors => "competitor_tables",
        }
    }

    /// The column that numbers the lists.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            ListKind::Ladder | ListKind::Competitors => "version",
            ListKind::Change => "id",
        }
    }

    /// The name that this computer remembers list `number` by: `price_ladders:3`.
    #[must_use]
    pub fn name(self, number: u64) -> String {
        format!("{}:{number}", self.table())
    }

    const fn read_sql(self) -> &'static str {
        match self {
            ListKind::Ladder => {
                "select version, body, hash, key_gen, sig, created_at from price_ladders order by version desc limit ?"
            }
            ListKind::Change => {
                "select id, body, hash, key_gen, sig, created_at from price_changes order by id desc limit ?"
            }
            ListKind::Competitors => {
                "select version, body, hash, key_gen, sig, created_at from competitor_tables order by version desc limit ?"
            }
        }
    }

    /// The hash holds the row to the list that was signed.
    const fn sign_sql(self) -> &'static str {
        match self {
            ListKind::Ladder => {
                "update price_ladders set key_gen = ?, sig = ? where version = ? and hash = ?"
            }
            ListKind::Change => {
                "update price_changes set key_gen = ?, sig = ? where id = ? and hash = ?"
            }
            ListKind::Competitors => {
                "update competitor_tables set key_gen = ?, sig = ? where version = ? and hash = ?"
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Doc {
    Ladder(Ladder),
    Change(PriceChange),
    Competitors(Competitors),
}

/// A list that a map key of the cluster has signed.
#[derive(Debug, Clone)]
pub struct SignedList {
    kind: ListKind,
    number: u64,
    hash: String,
    created_at: UnixSecs<OperatorClock>,
    doc: Doc,
    /// The generation of the key that signed it.
    pub key_gen: u32,
}

/// The lists that a map key of `trust` has signed, the replaced keys included: whether such a key still counts is for the caller to
/// decide. A row without a good signature is not among them. It counts for nobody.
///
/// # Errors
/// The database does not answer or lacks a table.
pub async fn read(ctl: &Ctl, trust: &MapTrust) -> anyhow::Result<Vec<SignedList>> {
    let max = i64::try_from(prices::MAX_ROWS).unwrap_or(256);
    let mut lists = Vec::new();
    for kind in ListKind::ALL {
        let rows = price_rows(ctl, kind.read_sql(), args![max]).await?;
        let rows = rows.iter().map(|r| signed_row(&r, kind.id()));
        lists.extend(rows.filter_map(|row| SignedList::of(kind, row, trust)));
    }
    Ok(lists)
}

impl SignedList {
    fn of(kind: ListKind, row: SignedRow, trust: &MapTrust) -> Option<SignedList> {
        // no key has ended at the beginning of time
        let always = i64::MIN;
        let doc = match kind {
            ListKind::Ladder => prices::verify_ladder(trust, &row, always).map(Doc::Ladder),
            ListKind::Change => prices::verify_change(trust, &row, always).map(Doc::Change),
            ListKind::Competitors => {
                prices::verify_competitors(trust, &row, always).map(Doc::Competitors)
            }
        };
        Some(SignedList {
            kind,
            number: row.version,
            created_at: UnixSecs::new(row.created_at),
            doc: doc.ok()?,
            key_gen: row.key_gen?,
            hash: row.hash,
        })
    }

    #[must_use]
    pub fn name(&self) -> String {
        self.kind.name(self.number)
    }

    #[must_use]
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Puts the signature of `key` in the place of the one before. This computer remembers the list from now on as one of its own.
    ///
    /// # Errors
    /// The key does not sign it, another list stands in the row by now, or the database does not answer.
    pub async fn sign_again(&self, ctl: &Ctl, key: &MapKey) -> anyhow::Result<()> {
        let created_at = self.created_at.get();
        let signed = match &self.doc {
            Doc::Ladder(ladder) => prices::sign_ladder(key, ladder, created_at),
            Doc::Change(change) => prices::sign_change(key, change, created_at),
            Doc::Competitors(table) => prices::sign_competitors(key, table, created_at),
        }
        .map_err(|e| out::err(out::REFUSED, format!("{}: {e}", self.name())))?;
        let new = args![signed.key_gen, signed.sig, self.number, self.hash.as_str()];
        if ctl.client.execute(self.kind.sign_sql(), new).await? == 0 {
            return Err(out::err(
                out::REFUSED,
                format!("{} is another list now than a moment ago", self.name()),
            ));
        }
        ctl.seen
            .change(|seen| seen.signed_list(self.name(), &self.hash))
            .await
    }
}

/// What the list says, for a person who has not seen it: `price list 4, sold from 2027-01-01T00:00:00Z: 100GB for 0.99 a month or 9.90 a year, ...`.
impl fmt::Display for SignedList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let number = self.number;
        match &self.doc {
            Doc::Ladder(ladder) => {
                write!(f, "price list {number}")?;
                if let Some(from) = ladder.active_from {
                    write!(f, ", sold from {}", rfc3339(from))?;
                }
                if let Some(until) = ladder.active_until {
                    write!(f, " until {}", rfc3339(until))?;
                }
                let currency = &ladder.currency;
                write!(f, ", in {currency}")?;
                for (i, tier) in ladder.tiers.iter().enumerate() {
                    let before = if i == 0 { ": " } else { ", " };
                    write!(f, "{before}{}", tier.id)?;
                    if let Some(price) = tier.price(currency) {
                        let (month, year) = (money(price.month_cents), money(price.year_cents));
                        write!(f, " for {month} a month or {year} a year")?;
                    }
                }
                Ok(())
            }
            Doc::Change(change) => write!(
                f,
                "price change {number}: who bought by price list {} pays by price list {} from {}",
                change.from_version,
                change.to_version,
                rfc3339(change.effective_at)
            ),
            Doc::Competitors(table) => write!(
                f,
                "table {number} of other providers' prices: {} offers, read on {}",
                table.plans.len(),
                table.read_on
            ),
        }
    }
}
