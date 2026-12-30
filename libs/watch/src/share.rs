//! A list with a limit, shared out by account. What finds no place in it is counted, and whose it was: nobody reads such a list as "that is all".
//!
//! Example: the account `shop` opens 600 ports, and then somebody with the rights of root opens one. `shop` has 512 places, so 88 of its ports are left
//! out and counted. The port of root has a place of its own and is told. That `shop` has more ports than are looked at is told too.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Whose things they are. When a list has too little room for all accounts, the ones that stand first here keep their places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Whose {
    Root,
    /// The accounts of services have the lower numbers (up to 999), so they stand before those of people.
    Account { number: u32 },
    /// All numbers from 65 536 on together. Somebody who may start containers has thousands of them, and would have as many shares.
    HighNumbers,
    /// It was not seen whose it is.
    #[serde(other)]
    NotKnown,
}

impl Whose {
    #[must_use]
    pub const fn of(number: u32) -> Whose {
        match number {
            0 => Whose::Root,
            1..=65_535 => Whose::Account { number },
            65_536..=u32::MAX => Whose::HighNumbers,
        }
    }

    #[must_use]
    pub fn word(self) -> String {
        match self {
            Whose::Root => "root".to_string(),
            Whose::Account { number } => format!("account {number}"),
            Whose::HighNumbers => "the accounts with numbers from 65536 on".to_string(),
            Whose::NotKnown => "an unknown account".to_string(),
        }
    }
}

/// How many places there are.
#[derive(Clone, Copy, Debug)]
pub struct Shares {
    pub root: usize,
    /// For each other account.
    pub account: usize,
    /// For all accounts without root together. One account alone never fills them.
    pub accounts: usize,
}

impl Shares {
    #[must_use]
    pub const fn of(&self, whose: Whose) -> usize {
        match whose {
            Whose::Root => self.root,
            Whose::Account { .. } | Whose::HighNumbers | Whose::NotKnown => self.account,
        }
    }
}

/// How many things were left out, by account. Of a list that was not read to its end, at least so many.
pub type Left = BTreeMap<Whose, u64>;

/// What a look found.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found<T> {
    /// All there is.
    Whole(T),
    /// What found a place. A thing that is not in `seen` may still be there when its account is in `left`.
    Part { seen: T, left: Left },
}

impl<T> Found<T> {
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Found<U> {
        match self {
            Found::Whole(all) => Found::Whole(change(all)),
            Found::Part { seen, left } => Found::Part { seen: change(seen), left },
        }
    }

    /// The list, and what it left out.
    #[must_use]
    pub fn both(self) -> (T, Left) {
        match self {
            Found::Whole(all) => (all, Left::new()),
            Found::Part { seen, left } => (seen, left),
        }
    }
}

/// Whether something of this account may be there although it is not in the list.
#[must_use]
pub fn is_left_out(left: &Left, whose: Whose) -> bool {
    left.contains_key(&whose) || left.contains_key(&Whose::NotKnown)
}

#[derive(Debug)]
struct Part<K, V> {
    kept: BTreeMap<K, V>,
    left: u64,
}

/// A list while it is made.
#[derive(Debug)]
pub struct Shared<K, V> {
    shares: Shares,
    parts: BTreeMap<Whose, Part<K, V>>,
    /// How many places the accounts without root have taken.
    of_accounts: usize,
}

impl<K: Ord, V> Shared<K, V> {
    #[must_use]
    pub const fn new(shares: Shares) -> Shared<K, V> {
        Shared { shares, parts: BTreeMap::new(), of_accounts: 0 }
    }

    fn part(&mut self, whose: Whose) -> &mut Part<K, V> {
        self.parts.entry(whose).or_insert_with(|| Part { kept: BTreeMap::new(), left: 0 })
    }

    /// Gives a thing a place, or counts it. Of too many things of one account the first ones by name stay, so two looks at the same things keep the same
    /// ones. `value` is asked only for a thing that gets a place; `None` means that it is gone again.
    pub fn put(&mut self, whose: Whose, key: K, value: impl FnOnce() -> Option<V>) {
        let most = self.shares.of(whose);
        let part = self.part(whose);
        let is_new = !part.kept.contains_key(&key);
        let is_full = is_new && part.kept.len() >= most;
        if is_full && part.kept.last_key_value().is_none_or(|(last, _)| *last < key) {
            part.left = part.left.saturating_add(1);
            return;
        }
        let Some(value) = value() else { return };
        part.kept.insert(key, value);
        if is_full {
            part.kept.pop_last();
            part.left = part.left.saturating_add(1);
        } else if is_new && whose != Whose::Root {
            self.of_accounts += 1;
            self.make_room();
        }
    }

    /// Takes a place from the last account that has one, when the accounts have more than there are for all of them.
    fn make_room(&mut self) {
        if self.of_accounts <= self.shares.accounts {
            return;
        }
        let last = self.parts.iter_mut().rev().find(|(whose, part)| **whose != Whose::Root && !part.kept.is_empty());
        if let Some((_, part)) = last {
            part.kept.pop_last();
            part.left = part.left.saturating_add(1);
            self.of_accounts -= 1;
        }
    }

    /// Counts something that was not even read, for example a folder.
    pub fn leave(&mut self, whose: Whose) {
        let part = self.part(whose);
        part.left = part.left.saturating_add(1);
    }

    /// What has a place before the look is over.
    pub fn so_far(&self) -> impl Iterator<Item = (&K, &V)> {
        self.parts.values().flat_map(|part| &part.kept)
    }

    /// The end of the look. When two accounts have a thing with the same name, for example a UDP port that both opened, the one of the later account counts:
    /// it is the one that came to a port of root.
    pub fn end(self) -> Found<BTreeMap<K, V>> {
        let (mut seen, mut left) = (BTreeMap::new(), Left::new());
        for (whose, part) in self.parts {
            seen.extend(part.kept);
            if part.left > 0 {
                left.insert(whose, part.left);
            }
        }
        if left.is_empty() { Found::Whole(seen) } else { Found::Part { seen, left } }
    }
}

#[cfg(test)]
#[path = "share_test.rs"]
mod tests;
