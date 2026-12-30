//! Which orders of the database the leader's server brings into the registry.
//!
//! Example: `ctl` has order 4 and order 5 about Anna's account, and the registry has carried out order 3. Both go, and 4 goes first. A row
//! that somebody else has written stays where it is, and the operator hears of it.
//!
//! It is only a selection. The voters check each order again, and so a leader that leaves this out changes no account by it.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use azlin_proto::placement::sign::{MapTrust, RestoreSigRefusal};
use azlin_regbase::AccountId;

use crate::order::{AccountOrder, TextError};

/// The orders of a table, sorted out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToSend {
    /// They go to the registry, in this order: account by account, the lowest number first.
    pub send: Vec<AccountOrder>,
    /// They do not, and each is worth a line for the operator.
    pub left_out: Vec<LeftOut>,
}

/// A row that does not go to the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    /// Its place among the texts, counted from 0.
    pub row: usize,
    /// Why.
    pub why: WhyNot,
}

/// Why a row does not go to the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WhyNot {
    /// It is no order.
    #[error("it is no order about an account: {0}")]
    Unreadable(TextError),
    /// The operator did not sign it, or signed it with a key that no longer counts.
    #[error("the operator's signature does not count: {0}")]
    NotSigned(RestoreSigRefusal),
    /// The operator signed two different orders with this number. Nobody knows which one he means, so neither goes.
    #[error("there is another order about account {account} with the number {number}")]
    TwoWithThisNumber {
        /// The account.
        account: AccountId,
        /// The number.
        number: NonZeroU64,
    },
}

/// Sorts out the texts of the table of orders. `newest` says which order about an account the registry has carried out last: 0 when it has
/// carried out none, and [`u64::MAX`] when it has no such account. With 0 for an account that is not there, its orders would be refused in every
/// look.
///
/// An order that the registry has carried out is not looked at again, and nobody checks its signature. Example: order 3 is a year old, and its
/// map key has been replaced since. It is no fault for the operator.
///
/// # Errors
/// `newest` could not be read. Then no order goes, because a failed read is no "none yet".
///
/// Caller: the regular work of the leader's server, with the rows of `ctl`.
pub fn to_send<'a, E>(
    texts: impl IntoIterator<Item = &'a str>,
    trust: &MapTrust,
    now: i64,
    newest: impl Fn(&AccountId) -> Result<u64, E>,
) -> Result<ToSend, E> {
    let mut found = ToSend::default();
    let mut by_number: BTreeMap<(AccountId, NonZeroU64), Vec<(usize, AccountOrder)>> =
        BTreeMap::new();
    let mut done: BTreeMap<AccountId, u64> = BTreeMap::new();
    for (row, text) in texts.into_iter().enumerate() {
        let order = match AccountOrder::parse(text).map_err(WhyNot::Unreadable) {
            Ok(order) => order,
            Err(why) => {
                found.left_out.push(LeftOut { row, why });
                continue;
            }
        };
        let (account, number) = (order.claims().account, order.claims().number);
        let last = match done.get(&account) {
            Some(last) => *last,
            None => {
                let last = newest(&account)?;
                done.insert(account, last);
                last
            }
        };
        if number.get() <= last {
            continue;
        }
        match order.check(trust, now).map_err(WhyNot::NotSigned) {
            Ok(_) => by_number
                .entry((account, number))
                .or_default()
                .push((row, order)),
            Err(why) => found.left_out.push(LeftOut { row, why }),
        }
    }
    for ((account, number), rows) in by_number {
        let mut rows = rows.into_iter();
        let Some((first_row, first)) = rows.next() else {
            continue;
        };
        // The signature of a second one can differ although it says the same: signing draws random numbers.
        let others: Vec<usize> = rows
            .filter(|(_, other)| other.claims() != first.claims())
            .map(|(row, _)| row)
            .collect();
        if others.is_empty() {
            found.send.push(first);
            continue;
        }
        let why = WhyNot::TwoWithThisNumber { account, number };
        found.left_out.push(LeftOut {
            row: first_row,
            why,
        });
        let others = others.into_iter().map(|row| LeftOut { row, why });
        found.left_out.extend(others);
    }
    found.left_out.sort_by_key(|left_out| left_out.row);
    Ok(found)
}

#[cfg(test)]
#[path = "waiting_test.rs"]
mod tests;
