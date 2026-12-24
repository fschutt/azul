//! What merges: the set of the changes that were made to a thing.
//!
//! A field has the value of its newest change. Two copies merge by taking the changes of both, and it does not matter in which order, or how
//! often. The older changes of a field stay, up to a number: they are the history.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::stamp::Stamp;

/// Who did something, or who is to do it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Person {
    /// A person of the team, by the id that the team gives out once.
    Member(String),
    /// Somebody who is only known by a name: from an import.
    Outside(String),
}

/// One field with its value.
pub trait Cell: Debug + Clone + Ord + Serialize + DeserializeOwned {
    /// Which field it is.
    type Field: Debug + Clone + Ord;

    /// The field.
    fn field(&self) -> Self::Field;

    /// How many changes of a field are kept, the newest first. At least 1.
    fn keep(field: &Self::Field) -> usize;

    /// What came before this value of the field is not kept.
    fn is_last_word(&self) -> bool;
}

/// One change of one field.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(bound = "C: Cell")]
pub struct Change<C: Cell> {
    /// When, so that all devices agree on the order.
    pub at: Stamp,
    /// The new value.
    pub set: C,
    /// Who did it.
    pub by: Person,
    /// When by the clock of whoever did it, where that is not the time of the stamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<u64>,
    /// The change whose value was there when this one was made. Where that is not the one before it, the two were made without knowing of each
    /// other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<Stamp>,
}

impl<C: Cell> Change<C> {
    /// When it was made, by the clock of whoever made it: milliseconds since 1970.
    #[must_use]
    pub fn when(&self) -> u64 {
        self.clock.unwrap_or(self.at.ms)
    }
}

/// The changes of a thing, the oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "C: Cell", transparent)]
pub struct Sheet<C: Cell>(Vec<Change<C>>);

impl<C: Cell> Default for Sheet<C> {
    fn default() -> Self {
        Sheet(Vec::new())
    }
}

/// What a merge found.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Merged {
    /// This copy has got something from the other one.
    pub got: bool,
    /// The other copy lacks something that this one has.
    pub lacks: bool,
}

impl<C: Cell> Sheet<C> {
    /// The changes, the oldest first.
    #[must_use]
    pub fn changes(&self) -> &[Change<C>] {
        &self.0
    }

    /// The change that a field has its value from.
    #[must_use]
    pub fn newest(&self, field: &C::Field) -> Option<&Change<C>> {
        self.0.iter().rev().find(|change| change.set.field() == *field)
    }

    /// The newest stamp of all.
    #[must_use]
    pub fn last(&self) -> Option<Stamp> {
        self.0.last().map(|change| change.at)
    }

    /// Adds one change.
    pub fn add(&mut self, change: Change<C>) {
        self.0.push(change);
        self.settle();
    }

    /// Takes the changes of `other` that this copy does not have.
    pub fn merge(&mut self, other: &Sheet<C>) -> Merged {
        if self.0 == other.0 {
            return Merged { got: false, lacks: false };
        }
        let mut both = self.clone();
        both.0.extend(other.0.iter().cloned());
        both.settle();
        let merged = Merged { got: both != *self, lacks: both != *other };
        *self = both;
        merged
    }

    /// The changes in the one form that they have in a file, so that two copies with the same changes are the same text. A copy that was read
    /// from a file is settled first.
    pub fn settle(&mut self) {
        self.0.sort();
        self.0.dedup();
        let mut kept: BTreeMap<C::Field, usize> = BTreeMap::new();
        let mut ended: BTreeSet<C::Field> = BTreeSet::new();
        let mut stays: Vec<bool> = self
            .0
            .iter()
            .rev()
            .map(|change| {
                let field = change.set.field();
                let most = C::keep(&field).max(1);
                let count = kept.entry(field.clone()).or_default();
                let stays = *count < most && !ended.contains(&field);
                *count += 1;
                if change.set.is_last_word() {
                    ended.insert(field);
                }
                stays
            })
            .collect();
        self.0.retain(|_| stays.pop().unwrap_or(true));
    }
}

#[cfg(test)]
#[path = "sheet_test.rs"]
mod tests;
