//! What the operator has set about taxes, and the proof that it is all there.
//!
//! The settings are rows of `tax_settings`, and most of them say something by not being there: a country without a
//! `policy:` row is sold to, one without a `registered:` row is charged no tax of its own. Whoever could delete one row
//! would sell to a country that the operator blocked. So the operator's command seals the whole set at once, under a
//! token master, and the server reads the set or nothing:
//!
//! ```text
//!  oss_since       2027-01-01  \
//!  policy:CH       block        |  sealed together in the row `seal`
//!  registered:NO   250         /
//! ```
//!
//! Take away `policy:CH`, and the seal does not fit any more: nothing is sold, and nothing is booked, until the operator
//! has looked. A server on which nobody has set anything sells nothing either.
//!
//! The card of the operator lies in the same table. It has a signature of its own and is not part of the set.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Rows, Stmt, Tx};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{mac_ok, row_mac, Msg};
use azlin_tax::{Country, Day};

use crate::tax::{OSS_SINCE, POLICY_PREFIX, REGISTERED_PREFIX, S3_PERMISSION_PREFIX};
use crate::tiers::OPERATOR_CARD_KEY;
use crate::{log_err, Response};

/// The key of the row that holds the seal of all the others.
pub const SEAL_KEY: &str = "seal";

/// Every row of the table, the seal and the card too.
pub(crate) const ALL_SQL: &str = "select key, value from tax_settings";

/// Whose seal counts.
#[derive(Clone)]
pub enum Trust {
    /// One made by any of these token masters.
    Masters(Vec<MasterKey>),
    /// None is asked for: rows that a test of this crate wrote by hand.
    #[cfg(test)]
    Anything,
}

impl Trust {
    fn holds(&self, rows: &BTreeMap<String, String>, seal: Option<&str>) -> bool {
        match self {
            Trust::Masters(masters) => mac_ok(masters, &message(rows), seal),
            #[cfg(test)]
            Trust::Anything => true,
        }
    }
}

/// The settings of the operator, all of them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings(BTreeMap<String, String>);

/// What was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Known(Settings),
    /// The operator has set nothing yet.
    NotThere,
    /// Rows are there, and the seal does not fit them: one is missing, was added or was changed.
    NotOurs,
}

impl Settings {
    /// Settings from `rows`, for whoever is about to seal them.
    #[must_use]
    pub fn of(rows: BTreeMap<String, String>) -> Settings {
        Settings(rows)
    }

    #[must_use]
    pub fn rows(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    /// The first day of the registration for sales in the whole EU.
    #[must_use]
    pub fn oss_since(&self) -> Option<Day> {
        self.0.get(OSS_SINCE).and_then(|v| Day::parse(v))
    }

    /// What the operator said about selling to `country`.
    #[must_use]
    pub fn policy(&self, country: Country) -> Option<&str> {
        self.0
            .get(&format!("{POLICY_PREFIX}{country}"))
            .map(String::as_str)
    }

    /// The countries outside the EU that the operator is registered in, with their rates per mille.
    #[must_use]
    pub fn registrations(&self) -> Vec<(Country, u32)> {
        self.0
            .iter()
            .filter_map(|(key, value)| {
                let country = Country::parse(key.strip_prefix(REGISTERED_PREFIX)?)?;
                let rate = value.trim().parse::<u32>().ok()?;
                // a rate of 0 is how a registration ends
                (rate > 0).then_some((country, rate))
            })
            .collect()
    }

    /// The currencies without an official rate that the tax office permitted.
    pub fn s3_permitted(&self) -> impl Iterator<Item = String> + '_ {
        self.0
            .keys()
            .filter_map(|key| key.strip_prefix(S3_PERMISSION_PREFIX))
            .map(str::to_ascii_uppercase)
    }

    /// The seal of these settings.
    #[must_use]
    pub fn seal(&self, master: &MasterKey) -> String {
        row_mac(master, &message(&self.0))
    }

    /// The transaction that puts these settings, sealed by `master`, in the place of whatever is there.
    #[must_use]
    pub fn replace(&self, master: &MasterKey, day: Day) -> Tx {
        let mut tx = Tx::new();
        tx.push(Stmt::new(
            "delete from tax_settings where key != ?",
            args![OPERATOR_CARD_KEY],
        ));
        let seal = self.seal(master);
        let rows = self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()));
        for (key, value) in rows.chain([(SEAL_KEY, seal.as_str())]) {
            tx.push(Stmt::new(
                "insert into tax_settings(key, value, day) values(?, ?, ?)",
                args![key, value, day.0],
            ));
        }
        tx
    }
}

/// What the seal covers. The number of the rows comes first, so the end of one set is never the beginning of another.
fn message(rows: &BTreeMap<String, String>) -> Vec<u8> {
    let count = i64::try_from(rows.len()).unwrap_or(i64::MAX);
    let mut msg = Msg::new("tax_settings.all").int(count);
    for (key, value) in rows {
        msg = msg.text(key).text(value);
    }
    msg.bytes()
}

/// The settings in `rows`, which [`ALL_SQL`] read.
#[must_use]
pub fn of_rows(rows: &Rows, trust: &Trust) -> Reading {
    let mut kept: BTreeMap<String, String> = rows
        .iter()
        .map(|r| (r.str("key"), r.str("value")))
        .collect();
    kept.remove(OPERATOR_CARD_KEY);
    let seal = kept.remove(SEAL_KEY);
    if trust.holds(&kept, seal.as_deref()) {
        Reading::Known(Settings(kept))
    } else if seal.is_none() && kept.is_empty() {
        Reading::NotThere
    } else {
        Reading::NotOurs
    }
}

/// Reads the settings.
///
/// # Errors
/// The database did not answer, or has no such table.
pub async fn read<H: HttpPost>(db: &Client<H>, trust: &Trust) -> Result<Reading, HranaError> {
    Ok(of_rows(&db.query(ALL_SQL, args![]).await?, trust))
}

/// The settings for a sale.
///
/// # Errors
/// 503 `no_tax_settings`: they are not there or not all there, so nothing is sold.
pub async fn to_sell<H: HttpPost>(db: &Client<H>, trust: &Trust) -> Result<Settings, Response> {
    let why = match read(db, trust).await.map_err(crate::db_err)? {
        Reading::Known(settings) => return Ok(settings),
        Reading::NotThere => "nobody has set them yet (`azctl finance settings`)",
        Reading::NotOurs => "a row was taken away, added or changed, and not by the operator",
    };
    log_err(&format!("tax settings: {why}; nothing is sold"));
    Err(Response::error(
        503,
        "no_tax_settings",
        "nothing is for sale right now; try again later",
    ))
}

/// The settings for the books.
///
/// # Errors
/// They are not there or not all there, so nothing is booked: a sale that is booked wrongly cannot be booked again.
pub async fn to_book<H: HttpPost>(db: &Client<H>, trust: &Trust) -> Result<Settings, HranaError> {
    match read(db, trust).await? {
        Reading::Known(settings) => Ok(settings),
        Reading::NotThere => Err(HranaError::Protocol(
            "the tax settings are not set: `azctl finance settings`".into(),
        )),
        Reading::NotOurs => Err(HranaError::Protocol(
            "the tax settings do not carry the operator's seal: `azctl finance settings` shows them".into(),
        )),
    }
}

#[cfg(test)]
#[path = "tax_settings_test.rs"]
mod tests;
