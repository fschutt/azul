//! One way to update everything: an app, azci on a machine, azproxy on a server, the framework of a site.
//!
//! known -> tested before -> copy kept -> put in -> tested after -> done, or back by itself.
//!
//! - [`part`]: what can be updated, where it is, what it has and what is offered; the list behind the command line and the windows.
//! - [`check`]: what a test found, and what is worse than before.
//! - [`flow`]: the order of the steps ([`flow::run`]) and what happens after a break ([`flow::resume`]). What differs from kind to kind is
//!   [`flow::Hands`].
//! - [`journal`]: how far an update got, on the disk before each step.
//! - [`lock`]: one update at a time.
//! - [`rollout`]: one machine first, then the others.
//! - [`policy`]: by itself or with a press.
//!
//! Signatures and serials are checked by the program that fetches a new version, before a flow begins. The flow goes back only to the copy that it
//! kept itself, never to a version that somebody offers.

#![forbid(unsafe_code)]

pub mod check;
pub mod flow;
pub mod journal;
pub mod lock;
pub mod part;
pub mod policy;
pub mod rollout;
