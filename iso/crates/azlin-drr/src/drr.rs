//! The line itself. The rules, from which `drr_test.rs` builds a second, slow line and compares the two:
//!
//! 1. An account that has no work waiting and brings some goes to the end of the ring, with a deficit of 0.
//! 2. When its turn comes, its deficit grows by the quantum times its weight. It does its oldest work as long as the
//!    deficit covers the cost, and each piece takes its cost away from it.
//! 3. When the deficit does not cover the next piece, the turn is over, the account goes to the end, and keeps what is
//!    left of the deficit.
//! 4. When its work is done, it leaves the ring, and what is left of the deficit is gone.
//! 5. The server's own work earns a part of what the customers cost while it waits, and it is done as soon as it has
//!    earned the cost of its oldest piece, or when no customer waits.

use std::collections::{BTreeMap, VecDeque};

use azlin_proto::units::ByteSize;

use crate::config::{Background, Config, ConfigError, Weight};
use crate::stats::Stats;

/// Why a piece of work was not taken. The line is as it was before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Limit {
    /// It has to be cut into smaller ones. Waiting does not help.
    #[error("one piece of work may cost {most:?} and this one costs {cost:?}")]
    TooBig { cost: ByteSize, most: ByteSize },
    /// This account has as many waiting as it may.
    #[error("{cap} pieces of this account are waiting already")]
    AccountFull { cap: usize },
    /// The line is full, except for the places that are kept for accounts without work.
    #[error("the line has {cap} places and none is free")]
    LineFull { cap: usize },
    #[error("{cap} accounts have work waiting already")]
    TooManyAccounts { cap: usize },
    #[error("{cap} pieces of the server's own work are waiting already")]
    ServerFull { cap: usize },
    /// The line was made without a place for the server's own work.
    #[error("this line takes no work of the server itself")]
    NoBackground,
}

/// The work comes back to whoever brought it, with the reason, so that its client gets an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused<T> {
    pub limit: Limit,
    pub item: T,
}

/// The next piece of work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served<K, T> {
    /// Whose it is. `None`: the server's own.
    pub key: Option<K>,
    /// What was counted for it: its cost, or [`Config::least_cost`] when that is more.
    pub cost: ByteSize,
    pub item: T,
}

#[derive(Debug)]
struct Piece<T> {
    cost: u64,
    item: T,
}

/// The waiting work of one account. It is never empty.
#[derive(Debug)]
struct Line<T> {
    weight: Weight,
    deficit: u64,
    pieces: VecDeque<Piece<T>>,
}

/// Whether the account in front got the quantum of this turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Begins,
    Runs,
}

/// The server's own work.
#[derive(Debug)]
struct Own<T> {
    rules: Background,
    pieces: VecDeque<Piece<T>>,
    /// What it has earned, times 1000. Both sides of rule 5 are kept times 1000, so that no part of a byte is lost.
    earned: u64,
}

/// What an account does when it is asked for its oldest piece.
enum Take<T> {
    Done(Piece<T>),
    /// Its deficit is too small.
    NextRound,
    Empty,
}

/// Deficit round robin over accounts. `K` is the account, `T` what it wants done.
#[derive(Debug)]
pub struct Drr<K, T> {
    config: Config,
    lines: BTreeMap<K, Line<T>>,
    /// Each account of `lines` once. The one in front has its turn.
    ring: VecDeque<K>,
    turn: Turn,
    /// The pieces in all of `lines`.
    waiting: usize,
    own: Option<Own<T>>,
    stats: Stats,
}

impl<K: Ord + Clone, T> Drr<K, T> {
    /// `background`: `None` when the server has no work of its own here.
    pub fn new(config: Config, background: Option<Background>) -> Result<Drr<K, T>, ConfigError> {
        config.check(background)?;
        Ok(Drr {
            config,
            lines: BTreeMap::new(),
            ring: VecDeque::new(),
            turn: Turn::Begins,
            waiting: 0,
            own: background.map(|rules| Own {
                rules,
                pieces: VecDeque::new(),
                earned: 0,
            }),
            stats: Stats::default(),
        })
    }

    /// Work of a customer. `key` is his account and never his connection or his device, or somebody would get more by
    /// opening more of them.
    pub fn push(
        &mut self,
        key: K,
        weight: Weight,
        cost: ByteSize,
        item: T,
    ) -> Result<(), Refused<T>> {
        let cost = self.charged(cost);
        if let Err(limit) = self.place_for(&key, cost) {
            return self.refuse(limit, item);
        }
        let piece = Piece {
            cost: cost.get(),
            item,
        };
        match self.lines.get_mut(&key) {
            Some(line) => {
                line.weight = weight;
                line.pieces.push_back(piece);
            }
            None => {
                self.ring.push_back(key.clone());
                self.lines.insert(
                    key,
                    Line {
                        weight,
                        deficit: 0,
                        pieces: VecDeque::from([piece]),
                    },
                );
            }
        }
        self.waiting += 1;
        Ok(())
    }

    /// Work of the server itself.
    pub fn push_background(&mut self, cost: ByteSize, item: T) -> Result<(), Refused<T>> {
        let cost = self.charged(cost);
        let most = self.config.dearest();
        let limit = match &mut self.own {
            None => Limit::NoBackground,
            Some(_) if cost > most => Limit::TooBig { cost, most },
            Some(own) if own.pieces.len() >= own.rules.cap => {
                Limit::ServerFull { cap: own.rules.cap }
            }
            Some(own) => {
                own.pieces.push_back(Piece {
                    cost: cost.get(),
                    item,
                });
                return Ok(());
            }
        };
        self.refuse(limit, item)
    }

    /// The next piece of work. `None` only when nobody waits.
    ///
    /// One call can go round the ring up to eight times, when everybody waits for something that costs eight quanta.
    /// Over many calls it is a fixed number of steps for each piece, however many accounts there are.
    pub fn pop(&mut self) -> Option<Served<K, T>> {
        if self.own_work_is_due() {
            return self.take_own();
        }
        match self.take_of_the_accounts() {
            Some(served) => Some(served),
            // no customer waits, so the disk would stand still
            None => self.take_own(),
        }
    }

    /// The pieces that wait, with those of the server itself.
    #[must_use]
    pub fn len(&self) -> usize {
        let own = match &self.own {
            Some(own) => own.pieces.len(),
            None => 0,
        };
        self.waiting + own
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many accounts have work waiting.
    #[must_use]
    pub fn accounts(&self) -> usize {
        self.lines.len()
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    fn charged(&self, cost: ByteSize) -> ByteSize {
        cost.max(self.config.least_cost)
    }

    fn refuse(&mut self, limit: Limit, item: T) -> Result<(), Refused<T>> {
        self.stats.refused.count(limit);
        Err(Refused { limit, item })
    }

    /// Whether `key` may bring one more piece.
    ///
    /// The line always has a free place for each account that has none waiting. So a few accounts that fill it cannot
    /// lock out another one: `waiting` stays below `total_cap` by at least the number of accounts that could still
    /// come. A new account takes the place that was kept for it, one that is here already needs a place beyond those.
    fn place_for(&self, key: &K, cost: ByteSize) -> Result<(), Limit> {
        let Config {
            per_key_cap,
            total_cap,
            max_keys,
            ..
        } = self.config;
        let most = self.config.dearest();
        if cost > most {
            return Err(Limit::TooBig { cost, most });
        }
        match self.lines.get(key) {
            Some(line) if line.pieces.len() >= per_key_cap => {
                Err(Limit::AccountFull { cap: per_key_cap })
            }
            Some(_) => {
                let kept = max_keys.saturating_sub(self.lines.len());
                if self.waiting >= total_cap.saturating_sub(kept) {
                    return Err(Limit::LineFull { cap: total_cap });
                }
                Ok(())
            }
            None if self.lines.len() >= max_keys => Err(Limit::TooManyAccounts { cap: max_keys }),
            None => Ok(()),
        }
    }

    /// Rules 2 to 4. Every step gives the account in front its quantum, and no piece costs more than eight of them,
    /// so the loop ends in the eighth round at the latest.
    fn take_of_the_accounts(&mut self) -> Option<Served<K, T>> {
        loop {
            let key = self.ring.front()?.clone();
            let took = match self.lines.get_mut(&key) {
                Some(line) => {
                    if self.turn == Turn::Begins {
                        line.deficit = line.deficit.saturating_add(
                            self.config
                                .quantum
                                .saturating_mul(u64::from(line.weight.get()))
                                .get(),
                        );
                        self.turn = Turn::Runs;
                    }
                    line.take()
                }
                None => Take::Empty,
            };
            match took {
                Take::Done(piece) => {
                    self.waiting = self.waiting.saturating_sub(1);
                    if self.lines.get(&key).is_some_and(|l| l.pieces.is_empty()) {
                        self.leave(&key);
                    }
                    return Some(self.done(key, piece));
                }
                Take::NextRound => {
                    self.ring.rotate_left(1);
                    self.turn = Turn::Begins;
                }
                Take::Empty => self.leave(&key),
            }
        }
    }

    /// The account in front has no work left. Its deficit goes with its line.
    fn leave(&mut self, key: &K) {
        self.lines.remove(key);
        self.ring.pop_front();
        self.turn = Turn::Begins;
    }

    fn done(&mut self, key: K, piece: Piece<T>) -> Served<K, T> {
        let cost = ByteSize::new(piece.cost);
        if let Some(own) = &mut self.own {
            own.earn(piece.cost);
        }
        self.stats.pieces = self.stats.pieces.saturating_add(1);
        self.stats.cost = self.stats.cost.saturating_add(cost);
        Served {
            key: Some(key),
            cost,
            item: piece.item,
        }
    }

    fn own_work_is_due(&self) -> bool {
        self.own.as_ref().is_some_and(Own::is_due)
    }

    fn take_own(&mut self) -> Option<Served<K, T>> {
        let piece = self.own.as_mut()?.take()?;
        let cost = ByteSize::new(piece.cost);
        self.stats.own_pieces = self.stats.own_pieces.saturating_add(1);
        self.stats.own_cost = self.stats.own_cost.saturating_add(cost);
        Some(Served {
            key: None,
            cost,
            item: piece.item,
        })
    }
}

impl<T> Line<T> {
    fn take(&mut self) -> Take<T> {
        let Some(cost) = self.pieces.front().map(|piece| piece.cost) else {
            return Take::Empty;
        };
        let Some(left) = self.deficit.checked_sub(cost) else {
            return Take::NextRound;
        };
        match self.pieces.pop_front() {
            Some(piece) => {
                self.deficit = left;
                Take::Done(piece)
            }
            None => Take::Empty,
        }
    }
}

/// Of each 1000 bytes the server's own work gets `share` and the customers the rest. So it has earned a piece when
/// `share` times what the customers cost is `1000 - share` times the cost of the piece. With a share of 100, a piece of
/// 1 MiB is due after 9 MiB of the customers.
impl<T> Own<T> {
    fn earn(&mut self, cost: u64) {
        // who has no work waiting earns no credit for later
        if !self.pieces.is_empty() {
            let share = u64::from(self.rules.share.get());
            self.earned = self.earned.saturating_add(cost.saturating_mul(share));
        }
    }

    fn price(&self, cost: u64) -> u64 {
        cost.saturating_mul(1000_u64.saturating_sub(u64::from(self.rules.share.get())))
    }

    fn is_due(&self) -> bool {
        self.pieces
            .front()
            .is_some_and(|piece| self.earned >= self.price(piece.cost))
    }

    fn take(&mut self) -> Option<Piece<T>> {
        let piece = self.pieces.pop_front()?;
        // While no customer waits it is done before it is due. Then it takes away what there is and owes no more.
        self.earned = if self.pieces.is_empty() {
            0
        } else {
            self.earned.saturating_sub(self.price(piece.cost))
        };
        Some(piece)
    }
}

#[cfg(test)]
#[path = "drr_test.rs"]
mod tests;
