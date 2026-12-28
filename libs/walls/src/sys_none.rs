//! A system that this crate has no locks for yet. Nothing starts here.

use std::process::Child;

use crate::{
    lock::{Fault, Locks, NotStarted, Policy, Which},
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

/// Starts nothing on this system.
///
/// # Errors
///
/// Always: [`Fault::NotBuilt`].
pub fn start(_words: Words, _may: &May, _offers: Offers, _policy: Policy) -> Result<Started, NotStarted> {
    Err(NotStarted::Refused(vec![(Which::Files, Fault::NotBuilt)]))
}

pub fn moment(_number: u32) -> std::io::Result<String> {
    Err(std::io::ErrorKind::Unsupported.into())
}

pub fn ended(_process: &Process, _what: crate::process::What) -> crate::process::Ended {
    crate::process::Ended::Failed(std::io::ErrorKind::Unsupported)
}
