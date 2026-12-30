//! Monitoring for AzWorkspace: the metrics of the servers, the mail, the mail to the drive, the
//! domains, the pages, the runners and the storage; the dashboards that draw them; the alerts that
//! turn them into lines of the one check list.
//!
//! | module | what it holds |
//! |---|---|
//! | [`num`] | a finite number that can be compared (thresholds in saved data) |
//! | [`source`] | the [`source::Source`] trait, what a look gives, and the gaps (what could not be measured and why) |
//! | [`source_server`] | a server that takes orders, and the check and the backfill of its history timer |
//! | [`source_mail`] | Stalwart: the queue, the certificate, the mail ports from outside |
//! | [`source_drive`] | the mail to the drive: the storage link, the sync lag, the files that are stuck |
//! | [`source_domains`] | the records of the domains, and the days until a name expires |
//! | [`source_reputation`] | the reputation of the mail server as history: the reverse name, the block lists, the bounce rate, the DMARC pass rate |
//! | [`source_other`] | pages, runners, the storage account (seams with a "not set up" stand-in) and the counters of the workspace |
//! | [`dashboard`] | dashboards as data: rows of panels with a query, a kind, thresholds and a unit |
//! | [`defaults`] | the dashboards that ship, one per part of the Workspace |
//! | [`alerts`] | rules, the state machine, silences, the history, and the lines: one for each cause |
//! | [`condition`] | what a rule asks, what it is about, and for which of them it holds |
//! | [`rules`] | the rules that ship |
//! | [`saved`] | what the workspace file keeps, and the edits of dashboards |
//! | [`own_rules`] | the rules a person makes or changes: their check, a rehearsal over the last week, and the keep times with their cost |
//! | [`engine`] | what the app holds: the history in its file, the alerts, the gaps; record, backfill, judge |
//! | [`export`] | CSV of one panel, a dashboard as JSON and back |
//! | [`gather`] | the sources of a workspace, and which are due |
//! | [`words`] | the words of the refusals of the store |
//!
//! The store, the query and the ring file are `azlin-metrics` (also the code of `azdrive monitor`);
//! this module re-exports them. No global state: every owner is a struct. No clock: callers pass the
//! time.

pub mod alerts;
pub mod condition;
pub mod dashboard;
pub mod defaults;
pub mod engine;
pub mod export;
pub mod gather;
pub mod num;
pub mod own_rules;
pub mod rules;
pub mod saved;
pub mod source;
pub mod source_domains;
pub mod source_drive;
pub mod source_mail;
pub mod source_other;
pub mod source_reputation;
pub mod source_server;
pub mod words;

pub use azlin_metrics::{
    dump, host, journal, limits, model, query, retention, store, Agg, Answer, Filter, Key, Kind, Limits, Query, Range, Refusal, Retention, Sample, Store, Time, Unit,
};

#[cfg(test)]
mod alerts_test;
#[cfg(test)]
mod dashboard_test;
#[cfg(test)]
mod engine_test;
#[cfg(test)]
mod export_test;
#[cfg(test)]
mod gather_test;
#[cfg(test)]
mod num_test;
#[cfg(test)]
mod saved_test;
#[cfg(test)]
mod source_test;
#[cfg(test)]
pub(crate) mod testkit;
#[cfg(test)]
mod words_test;
