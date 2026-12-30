//! The faults that a simulation plants in a group, as values.

use std::collections::BTreeSet;

use azlin_regbase::{LogIndex, VoterId};

use crate::applyloop::{Applier, Died};
use crate::guard::PassOver;

/// One planted fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaFault {
    /// The entry with this number kills every server that applies it.
    PoisonEntry { index: LogIndex },
    /// It kills this server only: another release, a broken memory.
    PoisonAtOne { index: LogIndex, server: VoterId },
    /// The clock of this server jumps by so many seconds (`azlin_timeguard` holds against it).
    ClockJump { server: VoterId, seconds: i64 },
}

/// An [`Applier`] that dies at the entries that are poisoned for it.
#[derive(Debug)]
pub struct Poisoned<A> {
    inner: A,
    deadly: BTreeSet<LogIndex>,
}

impl<A> Poisoned<A> {
    /// `inner` on the server `server`, with these faults.
    pub fn new(inner: A, server: VoterId, faults: &[MetaFault]) -> Poisoned<A> {
        let deadly = faults
            .iter()
            .filter_map(|fault| match fault {
                MetaFault::PoisonEntry { index } => Some(*index),
                MetaFault::PoisonAtOne { index, server: at } if *at == server => Some(*index),
                MetaFault::PoisonAtOne { .. } | MetaFault::ClockJump { .. } => None,
            })
            .collect();
        Poisoned { inner, deadly }
    }

    /// The applier inside.
    pub const fn inner(&self) -> &A {
        &self.inner
    }

    /// Another release that can apply everything.
    pub fn cure(&mut self) {
        self.deadly.clear();
    }
}

impl<A: Applier> Applier for Poisoned<A> {
    fn applied(&self) -> LogIndex {
        self.inner.applied()
    }

    fn apply(&mut self, index: LogIndex, entry: &[u8]) -> Result<(), Died> {
        if self.deadly.contains(&index) {
            return Err(Died);
        }
        self.inner.apply(index, entry)
    }

    fn pass_over(&mut self, skip: &PassOver) {
        self.inner.pass_over(skip);
    }
}
