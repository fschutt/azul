//! `azlin-credits`: the prepaid credits of AzCI minutes and Azlin storage.
//!
//! - **Amounts** ([`Micros`]): integer millionths of the account's currency. USDC has six
//!   decimals too, so a stablecoin top-up maps one to one. Charges round up, once per charge.
//! - **Prices** ([`Prices`]): nano-units per CPU-second for each node class, micro-units per
//!   GiB of egress and per GiB-month of storage. The signed price table fills them.
//! - **The ledger** ([`Ledger`]): one account (an AzCI network) with its balance, its open
//!   holds, its spend limit and the limits of its projects. [`Ledger::apply`] takes one
//!   [`Event`] and the day, and answers with journal [`Row`]s, a repeat, or a [`Refusal`].
//!   Each event carries a [`Source`] id and applies once.
//! - **Holds**: before a cloud job starts, the ledger reserves the estimate times the hold
//!   factor, bounded by the available balance and by what is left of the account's and the
//!   project's monthly limit. The node stops the job at its cap, so a run costs at most its
//!   hold. The receipt settles the hold: the cost is charged and the rest is released in the
//!   same row. A hold whose lease ended without a receipt is released in full.
//! - **Spend limits** ([`Limit`]): 5.00 a calendar month (UTC) by default, switched on, for
//!   the account and for every project. Only an owner raises a limit or switches it off; an
//!   app grant (an agent, a pipeline) may lower it.
//! - **Storage**: one charge per namespace and day. While the account has nothing available,
//!   or a limit is used up, writes stop and reads go on; [`Ledger::storage_notice`] names the
//!   notices at 30 and 75 days and the deletion at 90 days.
//!
//! The ledger is pure: the day is a parameter, the caller does the I/O, and the state is a
//! value the caller owns. The payer is outside of it: deposits are redeemed blind tokens.

pub mod amount;
pub mod day;
pub mod ledger;
pub mod price;
pub mod refusal;

pub use amount::{Micros, Round};
pub use day::{Day, Month};
pub use ledger::{
    Actor, Event, Hold, HoldId, Ledger, Limit, LimitView, Notice, NoticeKind, Outcome, Row, RowKind, Scope,
    Source, Status, DEFAULT_LIMIT, DELETE_DAYS, NOTICE_FIRST_DAYS, NOTICE_SECOND_DAYS, HOLD_FACTOR_KNOWN, HOLD_FACTOR_UNKNOWN, MAX_LIMIT, MAX_SEEN,
};
pub use price::{ClassPrice, Prices};
pub use refusal::{Bound, Refusal};
