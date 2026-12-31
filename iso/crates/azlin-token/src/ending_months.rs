//! The end of an order whose months are on an account of a storage ([`crate::ending`]).
//!
//! A month is a token that was signed blind, so nobody sees which account it went to (D37). The customer's app knows it: it keeps the
//! number of each token that it has given to an account ([`MonthNumber`]). So whoever wants money for a month shows its number, and the
//! month goes back from the account that got it.
//!
//! Why the number of the account is not enough: Mallory buys twelve months for himself and names Anna's account to the operator. Anna
//! would lose twelve months that she has paid for, and Mallory would have his money and his storage. Nobody but Anna's app knows the
//! numbers of Anna's months. With the number of a month that Mallory gave her as a present, she loses that month at most.
//!
//! - A month goes back once. Its row says afterwards that nobody has it.
//! - Only days that nobody has used go back, whole days, and never one that came from a voucher ([`AccountState::paid_left`]). When the
//!   account has changed to another plan since, a month of the old plan is not there any more and counts as used.
//! - Today counts as used. When the period began with this order, the rest of its first day came on top as a gift ([`Rest::BeginsToday`]),
//!   and that day is still there afterwards. Then the account goes the way of every account that nobody pays for, and no file is erased.
//! - A plan that is paid every month has as many months as were paid. A month that the order gave and nobody paid for stays where it is.
//!
//! [`Rest::BeginsToday`]: azlin_entitle::Rest::BeginsToday

use std::collections::BTreeSet;

use azlin_contract::INSTALMENT_SECS;
use azlin_entitle::{AccountId, AccountState, Day};
use azlin_proto::args;
use azlin_proto::hrana::{HttpPost, Stmt, Tx, Value};
use azlin_proto::master::MasterKey;
use azlin_proto::units::{Days, UnixSecs, WorkerClock};

use crate::blind::{spent_name, TOKEN_VALID_YEARS};
use crate::ending::{cost, due, Books, Order, Refused, Settled};
use crate::paid;

/// The days of one month.
const MONTH: i64 = INSTALMENT_SECS / 86_400;
/// The hours of a day: the books count an order in hours.
const HOURS: i64 = 24;
/// Why the transaction is refused when a month was given back in the meantime.
const GONE: &str = "a month of the order went back meanwhile";
/// Why it is refused when the account changed after it was read.
const MOVED: &str = "the account changed meanwhile";

/// The number of a month that an app gave to an account: the 64 hex digits in its token. It buys nothing any more.
///
/// ```
/// use azlin_token::ending_months::MonthNumber;
///
/// let number = "0c".repeat(32);
/// assert_eq!(number.parse::<MonthNumber>().unwrap().as_str(), number);
/// assert!("0c0c".parse::<MonthNumber>().is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MonthNumber(String);

impl MonthNumber {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The text is no number of a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the number of a month has 64 digits from 0 to 9 and a to f")]
pub struct NoNumber;

impl std::str::FromStr for MonthNumber {
    type Err = NoNumber;

    fn from_str(text: &str) -> Result<MonthNumber, NoNumber> {
        let text = text.trim().to_ascii_lowercase();
        match azlin_proto::hex_decode(&text) {
            Some(bytes) if bytes.len() == 32 => Ok(MonthNumber(text)),
            Some(_) | None => Err(NoNumber),
        }
    }
}

/// The months that the customer has shown, and the account that got them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Months {
    pub account: AccountId,
    /// What the account has.
    pub has: AccountState,
    /// Their names in `period_tokens`.
    keys: Vec<String>,
}

/// The names that the month `number` of an order for `tier` can have in `period_tokens`, when it was paid at `paid`. A token says for
/// which year it was signed, and the customer does not know it: an order for two years hands out months in three.
fn names(tier: &str, paid: i64, number: &MonthNumber) -> Vec<String> {
    let (year, ..) = azlin_proto::time::parts(paid);
    // in the first days of a year the keys of the year before may still sign
    (year - 1..=year + TOKEN_VALID_YEARS)
        .map(|year| spent_name(tier, year, number.as_str()))
        .collect()
}

/// The account that has the months `shown` of `order`.
///
/// # Errors
///
/// [`Refused::TooManyMonths`], [`Refused::NoMonth`], [`Refused::MonthGone`], [`Refused::TwoAccounts`], or [`Refused::Unverified`] for an
/// account whose row no server of ours wrote.
pub(crate) async fn find<H: HttpPost>(
    books: Books<'_, H>,
    masters: &[MasterKey],
    order: &Order,
    shown: &[MonthNumber],
) -> Result<Months, Refused> {
    let mut keys = Vec::new();
    let mut owner: Option<String> = None;
    let paid = order.approved_at.map_or(0, UnixSecs::get);
    let shown: BTreeSet<&MonthNumber> = shown.iter().collect();
    if i64::try_from(shown.len()).unwrap_or(i64::MAX) > order.issued {
        return Err(Refused::TooManyMonths);
    }
    for number in shown {
        let names = names(&order.tier, paid, number);
        let places = vec!["?"; names.len()].join(", ");
        let sql =
            format!("select nonce_hash, drive from period_tokens where nonce_hash in ({places})");
        let rows = books
            .accounts
            .query(&sql, names.into_iter().map(Value::from).collect())
            .await?;
        let row = rows.first().ok_or(Refused::NoMonth)?;
        let has = row.opt_str("drive").ok_or(Refused::MonthGone)?;
        match &owner {
            Some(first) if *first != has => return Err(Refused::TwoAccounts),
            Some(_) => {}
            None => owner = Some(has),
        }
        keys.push(row.str("nonce_hash"));
    }
    let account = owner
        .as_deref()
        .and_then(paid::account_in_note)
        .ok_or(Refused::NoMonth)?;
    let has = paid::read_with(books.accounts, masters, &account).await?;
    Ok(Months {
        account,
        has: has.ok_or(Refused::NoMonth)?,
        keys,
    })
}

/// So many days go back to the customer as money when `order` ends on `today`.
fn back(order: &Order, months: &Months, today: Day) -> Days {
    let same_plan = months
        .has
        .tier
        .as_ref()
        .is_some_and(|tier| tier.as_str() == order.tier);
    if !same_plan {
        return Days::new(0);
    }
    let shown = i64::try_from(months.keys.len()).unwrap_or(i64::MAX);
    let handed = order.issued.max(0).min(shown).saturating_mul(MONTH);
    let handed = Days::from_i64(handed).unwrap_or(Days::MAX);
    let there = months.has.paid_left(today).min(handed).to_i64();
    let unpaid = order.issued.saturating_sub(order.paid_months()).max(0);
    let there = there.saturating_sub(unpaid.saturating_mul(MONTH)).max(0);
    Days::from_i64(there).unwrap_or(Days::new(0))
}

/// The day that an order ends on: never before it was paid.
fn day(order: &Order, now: UnixSecs<WorkerClock>) -> Result<Day, Refused> {
    let now = now.max(order.approved_at.unwrap_or(now));
    Day::of(now).ok_or(Refused::Moved)
}

/// The end of `order` at `now` with the months that the customer has shown.
///
/// # Errors
///
/// [`Refused::Moved`] when the clock of the database is before 1970.
pub fn settle(
    order: &Order,
    months: &Months,
    now: UnixSecs<WorkerClock>,
) -> Result<Settled, Refused> {
    let back = back(order, months, day(order, now)?);
    let paid_days = order.paid_months().saturating_mul(MONTH);
    let handed = order.issued.max(0).saturating_mul(MONTH);
    let used = handed.saturating_sub(back.to_i64()).min(paid_days);
    let (used_hours, paid_hours) = (used * HOURS, paid_days * HOURS);
    let value_cents = cost(order, used_hours, paid_hours);
    let until = months
        .has
        .period_until
        .filter(|_| back > Days::new(0))
        .map(|end| i64::from(end.saturating_minus(back).get()) * HOURS * 3_600);
    Ok(Settled {
        used_hours,
        paid_hours,
        back_hours: back.to_i64() * HOURS,
        until: until.map(UnixSecs::new),
        value_cents,
        due_cents: due(order, value_cents),
    })
}

/// Adds to `tx`, which notes the end of `order`: the days go off the account, and nobody has the months that were shown any more.
///
/// # Errors
///
/// [`Refused::Moved`]: the account does not have those days any more.
pub(crate) fn taking(
    tx: &mut Tx,
    order: &Order,
    months: &Months,
    masters: &[MasterKey],
    now: UnixSecs<WorkerClock>,
) -> Result<(), Refused> {
    let today = day(order, now)?;
    let back = back(order, months, today);
    if back > Days::new(0) {
        let master = masters.first().ok_or(Refused::Unverified)?;
        let row = paid::taken_back(master, &months.account, &months.has, back, today)
            .map_err(|_| Refused::Moved)?;
        tx.cas(row, MOVED);
    }
    // also when no day is left: the number of a month counts for one order
    for key in &months.keys {
        let sql =
            "update period_tokens set drive = null where nonce_hash = ? and drive is not null";
        tx.cas(Stmt::new(sql, args![key.clone()]), GONE);
    }
    Ok(())
}

#[cfg(test)]
#[path = "ending_months_test.rs"]
mod tests;
