//! What the operator orders about an account: it is locked, banned or archived, its links are off, or an erased account goes once more
//! (planning/architecture.md 4.1; the storage protocol 8.10 and 8.12).
//!
//! ```text
//!  azctl account ban ..  --signs with a map key-->  a row in `ctl`
//!                                                       | the leader's server reads it: to_send
//!                                                       v
//!                                                   an order in the log of the metadata group
//!                                                       | every voter checks the signature again: AccountOrder::check
//!                                                       v
//!                                                   the row of the account
//! ```
//!
//! The row in the database is only the way there. Example: somebody has stolen a token that writes `ctl`, and adds a row that locks Anna's
//! account. No map key has signed it, so no server takes it. He can delete the row of a real order, and that order has reached the registry
//! by then, which keeps what it says.
//!
//! | module | what |
//! |---|---|
//! | [`order`] | [`AccountOrder`]: the text of an order, and who may sign it |
//! | [`waiting`] | [`to_send`]: which rows of the database the leader brings into the registry |
//! | [`watch`] | [`Watch`]: more than 20 such rows in an hour are told to the operator |

#![forbid(unsafe_code)]
// every server and azctl run it: no panic in production code; tests may unwrap
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

pub mod order;
pub mod waiting;
pub mod watch;

pub use order::{AccountOrder, Does, NotIssued, Said, TextError, FORMAT, MAX_TEXT};
pub use waiting::{to_send, LeftOut, ToSend, WhyNot};
pub use watch::{Many, Watch};
