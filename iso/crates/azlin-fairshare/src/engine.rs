//! Once a second: who is above his part of the line, and how fast may he go.

use std::collections::{BTreeMap, BTreeSet};

use azlin_proto::units::{ByteSize, Millis, Secs, Throughput};

use crate::plan::{Direction, Grant, Pace, Plan, SlowRate, Standing};
use crate::waterfill::{water_fill, Demand};
use crate::weight::{Permille, WeightOf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Above this part of the line it counts as full.
    pub full_above: Permille,
    /// Below this it has room again, when nobody is held back. It is lower than `full_above`, or a line that stands at
    /// the border would change its mind every second.
    pub room_below: Permille,
    /// How often [`FairShare::tick`] is called.
    pub tick: Millis,
    /// The accounts that are watched at the same time.
    pub max_accounts: usize,
    /// Who moved no byte for so long is forgotten.
    pub idle_after: Secs,
    /// Nobody is slowed below this. When even that is too much for the line, everybody still gets it, and the network
    /// itself slows them, as it would without this crate.
    pub least: SlowRate,
    /// An account that used so much of what it was allowed would like more. What it would like cannot be seen, because
    /// it is held back; without this rule it would stay slow for ever.
    pub wants_more_from: Permille,
    /// What an account gets above what it used lately, so that it can grow until the next decision.
    pub headroom: Permille,
    /// How much of what an account used one tick ago still counts now. With 794 of 1000 it is half after three ticks.
    pub memory: Permille,
}

impl Config {
    pub const STANDARD: Config = Config {
        full_above: Permille::fixed(800),
        room_below: Permille::fixed(700),
        tick: Millis::new(1000),
        max_accounts: 65_536,
        idle_after: Secs::new(60),
        least: SlowRate::fixed(Throughput::kib_per_sec(64)),
        wants_more_from: Permille::fixed(900),
        headroom: Permille::fixed(250),
        memory: Permille::fixed(794),
    };

    fn check(self) -> Result<(), ConfigError> {
        let Config {
            full_above,
            room_below,
            ..
        } = self;
        if room_below >= full_above {
            return Err(ConfigError::Borders {
                full_above,
                room_below,
            });
        }
        if self.tick == Millis::ZERO {
            return Err(ConfigError::NoTick);
        }
        if self.max_accounts == 0 {
            return Err(ConfigError::NoAccounts);
        }
        if self.wants_more_from.get() == 0 {
            return Err(ConfigError::EverybodyWantsMore);
        }
        Ok(())
    }
}

/// Numbers that cannot work. They stop the start of the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("the line is full above {full_above:?} and has room below {room_below:?}: the second has to be lower")]
    Borders {
        full_above: Permille,
        room_below: Permille,
    },
    #[error("a tick of 0 ms")]
    NoTick,
    #[error("a table for 0 accounts")]
    NoAccounts,
    #[error("an account that uses 0 of what it may would count as one that wants more")]
    EverybodyWantsMore,
}

/// One direction of the line in the last second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkSample {
    /// What the line can carry. Some network cards say none, or 0. Such a sample counts as [`Reading::NotKnown`]: a line of 0
    /// bytes would always be full, and everybody would get the least of all rates.
    pub capacity: Throughput,
    /// Everything that went over it: customers, the other servers, and what the network adds to each packet.
    pub used: Throughput,
}

/// What the counter of the line said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Known(LinkSample),
    /// It could not be read. That is not "0 bytes": then a full line would count as an empty one.
    NotKnown,
}

/// Whether the bytes of an account were counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Observed {
    Counted,
    /// So many other accounts are at work that this one is not watched. Its bytes still count as a use of the line.
    NoPlace,
}

/// The sums since the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Quiet accounts that made place for new ones.
    pub forgotten_for_others: u64,
    /// How often [`Observed::NoPlace`] was the answer.
    pub no_place: u64,
    /// Decisions without the counter of a direction.
    pub not_known: u64,
    /// Ticks that came too early and decided about no one.
    pub early: u64,
}

/// One account in one direction.
#[derive(Debug, Clone, Copy)]
struct Flow {
    /// Bytes since the last tick.
    moved: u64,
    /// Bytes per second between the last two ticks.
    rate: u64,
    /// The highest rate of the last seconds, sinking slowly.
    lately: u64,
    pace: Pace,
}

impl Flow {
    const NEW: Flow = Flow {
        moved: 0,
        rate: 0,
        lately: 0,
        pace: Pace::Free,
    };

    /// Whether the account is slowed and uses all that it may.
    fn is_held_back(&self, config: &Config) -> bool {
        match self.pace {
            Pace::Free => false,
            Pace::AtMost(allowed) => self.rate >= config.wants_more_from.of(allowed.get()),
        }
    }

    /// What the account would use if it could. `room` is all that there is.
    fn want(&self, room: u64, config: &Config) -> u64 {
        if self.is_held_back(config) {
            return room;
        }
        self.lately
            .saturating_add(config.headroom.of(self.lately))
            .min(room)
    }
}

#[derive(Debug, Clone, Copy)]
struct Account {
    /// The beginning of the last tick in which it moved something.
    seen: Millis,
    download: Flow,
    upload: Flow,
}

impl Account {
    fn flow(&self, direction: Direction) -> &Flow {
        match direction {
            Direction::Download => &self.download,
            Direction::Upload => &self.upload,
        }
    }

    fn flow_mut(&mut self, direction: Direction) -> &mut Flow {
        match direction {
            Direction::Download => &mut self.download,
            Direction::Upload => &mut self.upload,
        }
    }
}

/// What was known last about one direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Load {
    Room,
    Full,
}

impl Load {
    /// `held_back`: how many accounts would like to be faster. As long as there is one, a line that is half empty is
    /// not a line with room: it may be half empty because that account is slowed. If it were let go at once, the line
    /// would be full one second and half empty the next. So it gets faster from second to second instead, and is free
    /// when it is as fast as it wants to be.
    fn after(self, sample: LinkSample, held_back: usize, config: &Config) -> Load {
        let used = u128::from(sample.used.get()) * 1000;
        let border = |part: Permille| u128::from(sample.capacity.get()) * u128::from(part.get());
        match self {
            Load::Room if used > border(config.full_above) => Load::Full,
            Load::Full if used < border(config.room_below) && held_back == 0 => Load::Room,
            Load::Room | Load::Full => self,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Way {
    load: Load,
    said: Standing,
}

impl Way {
    const NEW: Way = Way {
        load: Load::Room,
        said: Standing::Room,
    };
}

/// Watches all accounts of one server. `K` is the account, never a connection or a device.
#[derive(Debug)]
pub struct FairShare<K: Ord + Copy> {
    config: Config,
    accounts: BTreeMap<K, Account>,
    /// The same accounts, those that were quiet longest first.
    by_age: BTreeSet<(Millis, K)>,
    /// The last tick, and the one before it.
    now: Millis,
    before: Millis,
    download: Way,
    upload: Way,
    stats: Stats,
}

impl<K: Ord + Copy> FairShare<K> {
    pub fn new(config: Config) -> Result<FairShare<K>, ConfigError> {
        config.check()?;
        Ok(FairShare {
            config,
            accounts: BTreeMap::new(),
            by_age: BTreeSet::new(),
            now: Millis::ZERO,
            before: Millis::ZERO,
            download: Way::NEW,
            upload: Way::NEW,
            stats: Stats::default(),
        })
    }

    /// The bytes that an account moved since the last call. The node counts them itself while it sends, and brings the
    /// sums here once a tick, not with every packet.
    pub fn observe(&mut self, account: K, direction: Direction, bytes: ByteSize) -> Observed {
        if bytes.is_zero() {
            return Observed::Counted;
        }
        if !self.accounts.contains_key(&account) && !self.make_place() {
            self.stats.no_place = self.stats.no_place.saturating_add(1);
            return Observed::NoPlace;
        }
        let now = self.now;
        let entry = self.accounts.entry(account).or_insert(Account {
            seen: now,
            download: Flow::NEW,
            upload: Flow::NEW,
        });
        self.by_age.remove(&(entry.seen, account));
        self.by_age.insert((now, account));
        entry.seen = now;
        let flow = entry.flow_mut(direction);
        flow.moved = flow.moved.saturating_add(bytes.get());
        Observed::Counted
    }

    /// Decides for the next tick. `now` is the time since the start of the program, from a clock that never goes back.
    ///
    /// A call that comes before half a tick is over decides about no one and gives the last decision again: a rate from
    /// a few milliseconds says too little.
    pub fn tick(
        &mut self,
        now: Millis,
        download: Reading,
        upload: Reading,
        weights: &dyn WeightOf<K>,
    ) -> Plan<K> {
        let elapsed = now.saturating_sub(self.now);
        if elapsed == Millis::ZERO || elapsed.get() < self.config.tick.get() / 2 {
            self.stats.early = self.stats.early.saturating_add(1);
            return self.plan();
        }
        self.forget_the_quiet();
        self.download = self.decide(
            Direction::Download,
            self.download,
            download,
            elapsed,
            weights,
        );
        self.upload = self.decide(Direction::Upload, self.upload, upload, elapsed, weights);
        self.before = self.now;
        self.now = now;
        self.plan()
    }

    /// The accounts that are watched now.
    #[must_use]
    pub fn accounts(&self) -> usize {
        self.accounts.len()
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    fn plan(&self) -> Plan<K> {
        let slowed = self
            .accounts
            .iter()
            .map(|(key, account)| {
                let grant = Grant {
                    download: account.download.pace,
                    upload: account.upload.pace,
                };
                (*key, grant)
            })
            .filter(|(_, grant)| !grant.is_free())
            .collect();
        Plan {
            download: self.download.said,
            upload: self.upload.said,
            slowed,
        }
    }

    /// Whether a new account fits. When the table is full, the one that was quiet longest goes, but only when it moved
    /// no byte for a whole tick: many small accounts that come at once do not push out the one that has to be slowed.
    fn make_place(&mut self) -> bool {
        if self.accounts.len() < self.config.max_accounts {
            return true;
        }
        match self.by_age.first().copied() {
            Some((seen, oldest)) if seen < self.before => {
                self.by_age.remove(&(seen, oldest));
                self.accounts.remove(&oldest);
                self.stats.forgotten_for_others = self.stats.forgotten_for_others.saturating_add(1);
                true
            }
            Some(_) | None => false,
        }
    }

    fn forget_the_quiet(&mut self) {
        while let Some((seen, account)) = self.by_age.first().copied() {
            if self.now.saturating_sub(seen) < self.config.idle_after.to_millis() {
                break;
            }
            self.by_age.remove(&(seen, account));
            self.accounts.remove(&account);
        }
    }

    fn decide(
        &mut self,
        direction: Direction,
        way: Way,
        reading: Reading,
        elapsed: Millis,
        weights: &dyn WeightOf<K>,
    ) -> Way {
        let mut customers = 0_u64;
        let mut held_back = 0;
        for account in self.accounts.values_mut() {
            let flow = account.flow_mut(direction);
            flow.rate = per_second(flow.moved, elapsed);
            flow.moved = 0;
            flow.lately = flow.rate.max(self.config.memory.of(flow.lately));
            customers = customers.saturating_add(flow.rate);
            held_back += usize::from(flow.is_held_back(&self.config));
        }
        let sample = match reading {
            Reading::Known(sample) if sample.capacity.get() > 0 => sample,
            Reading::Known(_) | Reading::NotKnown => {
                self.stats.not_known = self.stats.not_known.saturating_add(1);
                return Way {
                    load: way.load,
                    said: Standing::NotKnown,
                };
            }
        };
        let load = way.load.after(sample, held_back, &self.config);
        let said = match load {
            Load::Room => {
                for account in self.accounts.values_mut() {
                    account.flow_mut(direction).pace = Pace::Free;
                }
                Standing::Room
            }
            Load::Full => {
                self.share(direction, sample, customers, weights);
                Standing::Full
            }
        };
        Way { load, said }
    }

    fn share(
        &mut self,
        direction: Direction,
        sample: LinkSample,
        customers: u64,
        weights: &dyn WeightOf<K>,
    ) {
        // What the servers send to each other, and accounts that are not watched, take room away from the others. Half
        // of the line is for the customers in any case: a repair that takes it all is slowed at its own place.
        let capacity = sample.capacity.get();
        let others = sample.used.get().saturating_sub(customers);
        let room = capacity - others.min(capacity / 2);
        let config = self.config;
        let demands: Vec<Demand> = self
            .accounts
            .iter()
            .map(|(key, account)| Demand {
                want: ByteSize::new(account.flow(direction).want(room, &config)),
                weight: weights.weight(key),
            })
            .collect();
        let gets = water_fill(ByteSize::new(room), &demands);
        for ((account, demand), got) in self.accounts.values_mut().zip(&demands).zip(&gets) {
            account.flow_mut(direction).pace = if *got < demand.want {
                Pace::AtMost(config.least.or_faster(Throughput::bytes_per_sec(got.get())))
            } else {
                Pace::Free
            };
        }
    }
}

fn per_second(bytes: u64, elapsed: Millis) -> u64 {
    let ms = u128::from(elapsed.get().max(1));
    u64::try_from(u128::from(bytes) * 1000 / ms).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod tests;
