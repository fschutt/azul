//! How often somebody may try a password of a link, counted by the server that decides.
//!
//! Two numbers stand beside each other. A visitor has [`GUESSES_OF_ONE`] tries an hour at a link, and
//! all visitors together have [`GUESSES_OF_ALL`]. With one number for all, a stranger who types five
//! wrong passwords an hour at the link of an offer would shut the customer out. With one number for
//! each visitor only, somebody with a thousand computers would guess a thousand times as often.
//!
//! A try is taken **before** the password is looked at ([`Guesses::take`]) and given back when it was
//! right ([`Guesses::right`]). So ten questions at the same moment are ten tries, and a visitor who
//! breaks off after the first message has used one.
//!
//! A link that is not there is counted like any other one, and its password is always wrong
//! ([`crate::Record::of_nobody`]). So nobody learns here which links there are.
//!
//! The table is in the memory of the leader only, and it is bounded. When it is full, the entry with the
//! fewest tries goes first, the older one of two. Links that somebody made up have a table of their own,
//! so nobody makes the server forget the 199 tries at a real one.
//!
//! No clock: each function takes the time, in seconds since 1970.

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};

/// The tries that one visitor has at one link in an hour.
pub const GUESSES_OF_ONE: u32 = 5;
/// The tries that all visitors together have at one link in an hour.
pub const GUESSES_OF_ALL: u32 = 200;
/// How many visitors, and how many links, the table remembers.
pub const GUESSES_REMEMBERED: usize = 65_536;

const HOUR: u64 = 3600;

macro_rules! key {
    ($(#[$about:meta])* $name:ident) => {
        $(#[$about])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; 16]);

        impl $name {
            /// The key with these bytes.
            #[must_use]
            pub const fn from_bytes(bytes: [u8; 16]) -> $name {
                $name(bytes)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                out.write_str(concat!(stringify!($name), "(..)"))
            }
        }
    };
}

key! {
    /// A visitor, as the server tells him apart: a hash of his account, or of his address with a key
    /// that changes each day. Nobody can turn it back into either.
    Visitor
}

key! {
    /// The address at which he stands: a hash of the id or of the readable name in it.
    DoorKey
}

/// What he wants to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Door {
    /// A link.
    Link(DoorKey),
    /// An address without a link. It is counted in the same way and answered in the same way.
    Nowhere(DoorKey),
}

/// Who has used up the tries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// This visitor. Others still get in.
    Yours,
    /// All visitors together. The one who made the link is told.
    Everybodys,
}

/// No try is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooMany {
    /// Who has used them up.
    pub whose: Whose,
    /// When there are some again, in seconds since 1970.
    pub until: u64,
}

/// The tries of one hour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hour {
    /// When it began: with the first try.
    from: u64,
    tries: u32,
}

impl Hour {
    fn end(self) -> u64 {
        self.from.saturating_add(HOUR)
    }

    /// An hour that is over counts for nothing. So does one that begins later than now: the clock was
    /// set back, and nobody waits longer than an hour for that.
    fn now(self, now: u64) -> Option<Hour> {
        (now >= self.from && now < self.end()).then_some(self)
    }
}

/// The hours of many keys, at most `most` of them.
#[derive(Clone, Debug)]
struct Hours<K> {
    hours: BTreeMap<K, Hour>,
    /// The same ones in the order in which they go: the fewest tries first, then the oldest.
    order: BTreeSet<(u32, u64, K)>,
    most: usize,
}

impl<K: Ord + Copy> Hours<K> {
    fn new(most: usize) -> Hours<K> {
        Hours {
            hours: BTreeMap::new(),
            order: BTreeSet::new(),
            most: most.max(1),
        }
    }

    fn get(&self, key: &K, now: u64) -> Option<Hour> {
        self.hours.get(key).and_then(|hour| hour.now(now))
    }

    fn put(&mut self, key: K, hour: Hour) {
        self.remove(&key);
        while self.hours.len() >= self.most {
            let Some((_, _, first)) = self.order.pop_first() else {
                break;
            };
            self.hours.remove(&first);
        }
        self.order.insert((hour.tries, hour.from, key));
        self.hours.insert(key, hour);
    }

    fn remove(&mut self, key: &K) {
        if let Some(hour) = self.hours.remove(key) {
            self.order.remove(&(hour.tries, hour.from, *key));
        }
    }

    fn add(&mut self, key: K, now: u64) {
        let before = self.get(&key, now).unwrap_or(Hour {
            from: now,
            tries: 0,
        });
        let tries = before.tries.saturating_add(1);
        self.put(key, Hour { tries, ..before });
    }

    /// Gives one try back. The hour in which it was taken may be over, and then another one runs.
    fn give_back(&mut self, key: K, from: u64) {
        let Some(hour) = self
            .hours
            .get(&key)
            .copied()
            .filter(|hour| hour.from == from)
        else {
            return;
        };
        match hour.tries.checked_sub(1) {
            None | Some(0) => self.remove(&key),
            Some(tries) => self.put(key, Hour { tries, ..hour }),
        }
    }
}

/// A try that was taken. It is given back when the password was right, and only once.
#[derive(Debug)]
#[must_use = "a password that was right gives its try back"]
pub struct Try {
    visitor: Visitor,
    door: Door,
    /// When the hours began in which it counts.
    his: u64,
    all: u64,
}

/// The tries at links, or the ones at addresses without a link.
#[derive(Clone, Debug)]
struct Table {
    of_one: Hours<(Door, Visitor)>,
    of_all: Hours<Door>,
}

impl Table {
    fn new(most: usize) -> Table {
        Table {
            of_one: Hours::new(most),
            of_all: Hours::new(most),
        }
    }
}

/// The tries of the last hour.
#[derive(Clone, Debug)]
pub struct Guesses {
    links: Table,
    nowhere: Table,
}

impl Guesses {
    /// A table without any. It remembers `most` visitors and `most` links, and as many addresses without a
    /// link.
    #[must_use]
    pub fn new(most: usize) -> Guesses {
        Guesses {
            links: Table::new(most),
            nowhere: Table::new(most),
        }
    }

    fn table(&self, door: Door) -> &Table {
        match door {
            Door::Link(_) => &self.links,
            Door::Nowhere(_) => &self.nowhere,
        }
    }

    fn table_mut(&mut self, door: Door) -> &mut Table {
        match door {
            Door::Link(_) => &mut self.links,
            Door::Nowhere(_) => &mut self.nowhere,
        }
    }

    /// Takes a try, before anybody looks at the password.
    ///
    /// # Errors
    ///
    /// None is left, for him or for everybody. Nothing is counted then: whoever asks again and again does
    /// not make the wait longer.
    pub fn take(&mut self, visitor: Visitor, door: Door, now: u64) -> Result<Try, TooMany> {
        let table = self.table_mut(door);
        let his = table.of_one.get(&(door, visitor), now);
        if let Some(hour) = his.filter(|hour| hour.tries >= GUESSES_OF_ONE) {
            return Err(TooMany {
                whose: Whose::Yours,
                until: hour.end(),
            });
        }
        let all = table.of_all.get(&door, now);
        if let Some(hour) = all.filter(|hour| hour.tries >= GUESSES_OF_ALL) {
            return Err(TooMany {
                whose: Whose::Everybodys,
                until: hour.end(),
            });
        }
        table.of_one.add((door, visitor), now);
        table.of_all.add(door, now);
        Ok(Try {
            visitor,
            door,
            his: his.map_or(now, |hour| hour.from),
            all: all.map_or(now, |hour| hour.from),
        })
    }

    /// The password was right: this try does not count. The wrong ones before it stay, so that a visitor
    /// who knows the password does not make tries free for somebody else.
    pub fn right(&mut self, taken: Try) {
        let table = self.table_mut(taken.door);
        table
            .of_one
            .give_back((taken.door, taken.visitor), taken.his);
        table.of_all.give_back(taken.door, taken.all);
    }

    /// How many tries this visitor has left at this link. All visitors together may have fewer.
    #[must_use]
    pub fn left(&self, visitor: Visitor, door: Door, now: u64) -> u32 {
        let used = |hour: Option<Hour>| hour.map_or(0, |hour| hour.tries);
        let table = self.table(door);
        let his = GUESSES_OF_ONE.saturating_sub(used(table.of_one.get(&(door, visitor), now)));
        his.min(GUESSES_OF_ALL.saturating_sub(used(table.of_all.get(&door, now))))
    }
}

impl Default for Guesses {
    fn default() -> Guesses {
        Guesses::new(GUESSES_REMEMBERED)
    }
}

#[cfg(test)]
#[path = "guesses_test.rs"]
mod tests;
