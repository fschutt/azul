//! A system that this crate has no locks for yet. Nothing starts here.

pub use std::process::Child;

use crate::{
    lock::{Fault, Lock, Locks, NotStarted, Policy, Which},
    may::{May, Words},
    offers::{Filter, Landlock, Offers},
    process::Process,
};

pub fn landlock() -> Landlock {
    Landlock::NotBuilt
}

pub fn filter() -> Filter {
    Filter::NotThere
}

/// A program that runs behind its locks. Nobody makes one here.
#[derive(Debug)]
pub struct Started {
    pub child: Child,
    pub process: Process,
    pub locks: Locks,
}

/// Each lock says that it is not built.
pub fn locks(_may: &May, _offers: Offers) -> Locks {
    let none = || Lock::Refused(Fault::NotBuilt);
    Locks {
        files: none(),
        attributes: none(),
        ports: none(),
        datagrams: none(),
        streams: none(),
        services: none(),
        calls: none(),
        processes: none(),
        words_of_others: none(),
        rights: none(),
        handles: none(),
        user: none(),
        limits: none(),
    }
}

/// Starts nothing on this system.
///
/// # Errors
///
/// Always: [`Fault::NotBuilt`].
pub fn start(_words: Words, _may: &May, _offers: Offers, _policy: Policy) -> Result<Started, NotStarted> {
    Err(NotStarted::Refused(vec![(Which::Files, Fault::NotBuilt)]))
}
