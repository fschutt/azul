//! The metrics of Azlin Workspace: what is measured, where it is kept, how it is asked for.
//!
//! | module | what it holds |
//! |---|---|
//! | [`model`] | a series (name and labels), a sample, the kinds and units, the catalog of metric names, the reasons something is refused |
//! | [`limits`] | the caps: series, label length, points per answer |
//! | [`retention`] | the three tiers and how long each keeps (a static table, with bounds for the settings) |
//! | [`store`] | every series with its tiers, adding points, folding old ones |
//! | [`journal`] | the ring file: records appended, snapshots written whole, damage cut off |
//! | [`query`] | the query: a name, filters, `by`, the aggregation, the range, the step |
//! | [`dump`] | the text `azdrive monitor dump` prints and the app reads |
//! | [`host`] | one look at a Linux machine: what is read and asked, and the parsers of the answers |
//! | [`units`] | the service and the timer of systemd that start `azdrive monitor sample` once a minute |
//! | [`tally`] | numbers that add up: what a server counted in an hour or a day (visitors, requests, jobs), kept as sums and handed to the other servers |
//!
//! No global state: the store and the journal are structs the caller owns. No clock: the caller
//! passes the time. No network. The code is shared by the program on the server and the desktop app.

pub mod dump;
pub mod host;
pub mod journal;
pub mod limits;
pub mod model;
pub mod query;
pub mod retention;
pub mod store;
pub mod tally;
pub mod units;

pub use limits::Limits;
pub use model::{AHEAD_MAX, Key, Kind, Refusal, Sample, Time, Unit};
pub use query::{Agg, Answer, Filter, Query, Range};
pub use retention::Retention;
pub use store::{Bucket, Point, Series, Store};

#[cfg(test)]
mod dump_test;
#[cfg(test)]
mod host_test;
#[cfg(test)]
mod journal_test;
#[cfg(test)]
mod model_test;
#[cfg(test)]
mod query_test;
#[cfg(test)]
mod store_test;
#[cfg(test)]
mod testdir;
