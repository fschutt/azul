//! How the network line of a server is shared, so that one customer cannot use it up.
//!
//! As long as there is room, nobody is slowed: a customer with a fast line sends his 500 GB as fast as he can. When
//! the line gets full, only those who use more than their fair part are slowed, and only by as much as the others
//! need:
//!
//! ```text
//!   the line of the server       |=================== 1000 MB/s ====================|
//!   300 people with 1 MB/s each  |######### 300 #########|                             untouched
//!   one backup, as fast as it can                        |######### the rest ########| slowed, a little
//! ```
//!
//! - [`water_fill`] is the arithmetic: who gets how much.
//! - [`FairShare`] is asked once a second. It knows what each account moved, sees whether the line is full, and
//!   answers with a [`Plan`].
//! - [`Pacer`] keeps the accounts to the plan while they send and receive.
//! - [`DownloadBudget`] is about money and not about room: after three times the size of the plan in one month the
//!   downloads of an account become slow, because the provider of the server charges for them.
//!
//! What the public links of an account may give out in a day is not here: `azlin_links` says how much, and the leader of
//! the metadata group counts it for all servers together.
//!
//! **An account counts, never a connection.** A hundred connections of one account are one line in every table here.
//!
//! The crate reads no clock and no counter of the machine. The caller brings both, and says when a counter could not
//! be read ([`Reading::NotKnown`]). There is no floating point in it, so every server and every run of the simulation
//! gets the same numbers.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing,
        clippy::float_arithmetic
    )
)]

mod budget;
mod engine;
mod pacer;
mod plan;
mod waterfill;
mod weight;

pub use budget::{BudgetRules, DownloadBudget, MonthKey};
pub use engine::{Config, ConfigError, FairShare, LinkSample, Observed, Reading, Stats};
pub use pacer::{Admit, Pacer};
pub use plan::{Direction, Grant, Pace, Plan, SlowRate, Standing, Standstill};
pub use waterfill::{water_fill, Demand};
pub use weight::{Permille, PermilleError, PlanWeights, Weight, WeightError, WeightOf};

#[cfg(test)]
#[path = "scenario_test.rs"]
mod scenario_tests;
#[cfg(test)]
#[path = "rng_test.rs"]
mod test_rng;
