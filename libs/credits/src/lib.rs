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
//!   A member of the network has a limit of its own; an owner device has none.
//! - **Storage**: one charge per project and day. While the account has nothing available,
//!   or a limit is used up, writes stop and reads go on. Storage without credit goes to one
//!   offline copy after the days of [`rule::STORAGE_RULE`]; nothing is deleted.
//! - **Reversals**: money the payment provider took back leaves the balance again; what is not
//!   there any more is owed.
//! - **Automatic top-up** ([`AutoRule`]): off by default, with a monthly maximum; one failed
//!   charge switches it off.
//!
//! The ledger is pure: the day is a parameter, the caller does the I/O, and the state is a
//! value the caller owns. The payer is outside of it.
//!
//! With the feature `server`, the module [`server`] holds what the token server and its stand-in
//! in the payment sandbox share.

pub mod amount;
pub mod audit;
pub mod day;
pub mod ledger;
pub mod price;
pub mod refusal;
pub mod rule;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "testlist")]
pub mod testlist;

pub use amount::{Micros, Round};
pub use day::{Day, Month};
pub use ledger::{
    Actor, Auto, AutoCharge, AutoRule, AutoStop, ChargeEnd, Event, Hold, HoldId, Ledger, Limit, LimitView, Outcome, Row, RowKind, Scope, Source,
    Status, StorageDue, StorageMode, DEFAULT_LIMIT, HOLD_FACTOR_KNOWN, HOLD_FACTOR_UNKNOWN, MAX_LIMIT, MAX_SEEN,
};
pub use price::{ClassPrice, Prices};
pub use refusal::{Bound, Refusal};
pub use rule::{StorageRule, STORAGE_RULE};
