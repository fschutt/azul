//! The order in which a server does the work of its customers, so that one of them cannot keep the others waiting.
//!
//! A disk and the leader of a metadata group do one thing after the other. If they took their work in the order in
//! which it came, somebody who sends 20,000 small files would make everybody else wait for 20,000 of them. [`Drr`]
//! keeps a line for each account and goes round the accounts ("deficit round robin"):
//!
//! ```text
//!   account A   [pack 4 MiB] [pack 4 MiB] [pack 4 MiB] ...        in each round everybody gets the same number
//!   account B   [read 4 KiB]                                      of bytes, whoever waits for less is through at
//!   account C   [read 64 KiB] [read 64 KiB]                       once, and A gets everything that is left
//!   the server's own work: repair, the checking of old pieces     at most the share that it was given
//! ```
//!
//! - **Bytes count, not pieces.** Who asks for 1 MiB at a time gets as much as somebody who asks for 4 KiB at a time.
//! - **The account counts, not the connection.** Whoever opens a hundred connections still has one line.
//! - **Nobody saves up.** Who was quiet for a day has no more credit than everybody else.
//! - **Each line has an end.** Behind it the caller gets the work back with the reason ([`Refused`]), so that he can
//!   answer "come back later". One place is always kept free for each account that has none waiting.
//!
//! Example:
//!
//! ```
//! use azlin_drr::{Config, Drr, Weight};
//! use azlin_proto::units::ByteSize;
//!
//! let mut line = Drr::new(
//!     Config {
//!         quantum: ByteSize::mib(1),
//!         least_cost: ByteSize::kib(4),
//!         per_key_cap: 100,
//!         total_cap: 1000,
//!         max_keys: 50,
//!     },
//!     None,
//! )?;
//! for part in 0..50 {
//!     line.push("anna", Weight::EQUAL, ByteSize::mib(1), part).map_err(|refused| refused.limit)?;
//! }
//! line.push("ben", Weight::EQUAL, ByteSize::kib(64), 0).map_err(|refused| refused.limit)?;
//!
//! assert_eq!(line.pop().and_then(|work| work.key), Some("anna"));
//! assert_eq!(line.pop().and_then(|work| work.key), Some("ben"), "49 parts of anna's are still waiting");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The crate has no thread, no lock and no clock. Whoever owns the disk owns the line of the disk. The same calls
//! always give the same order, so a run of the simulation can be repeated.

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
        clippy::indexing_slicing
    )
)]

mod config;
mod drr;
mod stats;

pub use config::{
    Background, BackgroundShare, Config, ConfigError, ShareError, Weight, WeightError,
};
pub use drr::{Drr, Limit, Refused, Served};
pub use stats::{Refusals, Stats};
