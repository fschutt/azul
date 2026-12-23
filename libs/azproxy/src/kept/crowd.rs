//! How many different visitors ask for an address, so that a page many ask for is ready before the next one does.
//!
//! **What is kept of a visitor: nothing.** His address goes through a hash with a key that this process drew by lot and never tells
//! ([`Lot`]). Of the hash a count keeps the length of a row of zeros in one of 64 places ([`Crowd`], as in HyperLogLog), or one of 64 bits
//! ([`Strangers`]). Both are shared by everybody whose hash falls there, and both are gone after an hour.
//!
//! **Asking often is not being many.** One visitor falls into the same place each time, whatever he asks for and however often: he counts
//! once. Addresses that somebody makes up fill nothing: what is not a page yet is counted in a sketch of a fixed size, a visitor brings in so
//! many new addresses in a time ([`MOST_OF_A_VISITOR`]), and all of them together so many ([`MOST_NEW`]).

use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    net::IpAddr,
    sync::atomic::{AtomicU64, AtomicU8, Ordering},
};

/// Who asked in this time and in the one before counts: a page is as popular as its last half to whole hour.
pub const WINDOW_SECONDS: u64 = 1_800;
/// From so many visitors on an address is one that people share.
pub const SHARED_FROM: u32 = 5;
/// From so many on its page is made again before anybody asks.
pub const POPULAR_FROM: u32 = 20;
const PLACES: usize = 64;

/// How much an address is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    /// By nobody, or by a few.
    Rare,
    /// By several visitors ([`SHARED_FROM`]).
    Shared,
    /// By many ([`POPULAR_FROM`]).
    Popular,
}

impl Standing {
    #[must_use]
    pub const fn of(visitors: u32) -> Standing {
        if visitors >= POPULAR_FROM {
            Standing::Popular
        } else if visitors >= SHARED_FROM {
            Standing::Shared
        } else {
            Standing::Rare
        }
    }

    /// The word in the JSON of the status.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Standing::Rare => "rare",
            Standing::Shared => "shared",
            Standing::Popular => "popular",
        }
    }
}

/// A visitor as the counts see him: a number that nobody can turn back into his address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visitor(u64);

impl Visitor {
    fn place(self) -> usize {
        usize::try_from(self.0 % PLACES as u64).unwrap_or(0)
    }

    /// The zeros at the end of the rest of the number, and one: half of all visitors have 1, a quarter 2, and so on.
    fn rank(self) -> u8 {
        u8::try_from((self.0 / PLACES as u64).trailing_zeros().min(57)).unwrap_or(0) + 1
    }
}

/// The key that turns visitors and addresses into numbers, drawn for each site when it starts.
#[derive(Clone, Debug, Default)]
pub struct Lot(RandomState);

impl Lot {
    /// The visitor at `address`: a whole IPv4 address, or what one customer of a provider has of IPv6.
    #[must_use]
    pub fn visitor(&self, address: IpAddr) -> Visitor {
        Visitor(self.0.hash_one(crate::traffic::visitor_of(address)))
    }

    fn address(&self, root: &[u8; 32], text: &str) -> u64 {
        self.0.hash_one((root, text))
    }
}

/// The window of a time in seconds since 1970.
const fn window_of(now: u64) -> u64 {
    now / WINDOW_SECONDS
}

/// The visitors of one address. The threads that answer write it, and nearly always they find that it says so already.
#[derive(Debug)]
pub struct Crowd {
    places: [[AtomicU8; PLACES]; 2],
    /// The newest window, whose places are at its number modulo two.
    window: AtomicU64,
}

impl Crowd {
    /// Nobody yet.
    #[must_use]
    pub fn new(now: u64) -> Crowd {
        Crowd { places: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU8::new(0))), window: AtomicU64::new(window_of(now)) }
    }

    /// The visitors behind the bits of a sketch ([`Strangers::saw`]).
    #[must_use]
    pub fn of(bits: u64, now: u64) -> Crowd {
        let crowd = Crowd::new(now);
        let at = usize::try_from(window_of(now) % 2).unwrap_or(0);
        crowd.places[at].iter().enumerate().filter(|(place, _)| bits >> place & 1 == 1).for_each(|(_, cell)| cell.store(1, Ordering::Relaxed));
        crowd
    }

    /// As many as make an address one that people share: a page that had them before a restart, or that another server of the network keeps for them.
    #[must_use]
    pub fn vouched(now: u64) -> Crowd {
        let crowd = Crowd::new(now);
        crowd.vouch(now);
        crowd
    }

    /// The same for one that is counted already.
    pub fn vouch(&self, now: u64) {
        self.turn(now).iter().take(SHARED_FROM as usize).for_each(|cell| _ = cell.fetch_max(1, Ordering::Relaxed));
    }

    /// The places of the window of `now`, emptied when it has just begun, and when the clock was far ahead before.
    fn turn(&self, now: u64) -> &[AtomicU8; PLACES] {
        let window = window_of(now);
        let have = self.window.load(Ordering::Relaxed);
        if (window > have || window + 1 < have) && self.window.compare_exchange(have, window, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            // Whoever is counted in this very moment may be lost: he is one of many.
            let old = if window == have + 1 { 1 } else { 2 };
            (0..old).for_each(|back| self.places[usize::try_from((window - back) % 2).unwrap_or(0)].iter().for_each(|cell| cell.store(0, Ordering::Relaxed)));
        }
        &self.places[usize::try_from(self.window.load(Ordering::Relaxed) % 2).unwrap_or(0)]
    }

    /// A visitor asked.
    pub fn saw(&self, visitor: Visitor, now: u64) {
        let cell = &self.turn(now)[visitor.place()];
        if cell.load(Ordering::Relaxed) < visitor.rank() {
            cell.fetch_max(visitor.rank(), Ordering::Relaxed);
        }
    }

    /// About how many different visitors asked in this window and the one before.
    #[must_use]
    pub fn visitors(&self, now: u64) -> u32 {
        let (window, have) = (window_of(now), self.window.load(Ordering::Relaxed));
        let places = |of: u64| self.places[usize::try_from(of % 2).unwrap_or(0)].iter().map(|cell| cell.load(Ordering::Relaxed));
        if window > have + 1 || window + 1 < have {
            return 0;
        }
        let mut all = [0u8; PLACES];
        all.iter_mut().zip(places(have)).for_each(|(place, rank)| *place = rank);
        if window <= have {
            all.iter_mut().zip(places(have + 1)).for_each(|(place, rank)| *place = rank.max(*place));
        }
        count(&all)
    }

    #[must_use]
    pub fn standing(&self, now: u64) -> Standing {
        Standing::of(self.visitors(now))
    }
}

/// How many visitors leave such ranks: by the places that are empty while many are, and by the ranks then (HyperLogLog with 64 places, about one
/// in eight off).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
fn count(ranks: &[u8; PLACES]) -> u32 {
    let places = PLACES as f64;
    let empty = ranks.iter().filter(|rank| **rank == 0).count();
    let sum: f64 = ranks.iter().map(|rank| 0.5f64.powi(i32::from(*rank))).sum();
    let by_rank = 0.709 * places * places / sum;
    let found = if empty > 0 && by_rank <= 2.5 * places { places * (places / empty as f64).ln() } else { by_rank };
    found.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// The addresses that a visitor brings into the sketch in one window: more than anybody opens who reads.
pub const MOST_OF_A_VISITOR: u8 = 64;
/// The ones of all visitors together. After so many the sketch forgets its older half at once and does not fill up. What a visitor brought stays counted.
pub const MOST_NEW: u32 = 2_048;
const ROWS: usize = 3;
const WIDTH: usize = 4_096;
const HALF: usize = ROWS * WIDTH;
/// The places in which the visitors are counted that bring addresses.
const GIVERS: usize = 1_024;

/// The visitors of the addresses that have no page: 64 bits of visitors in each cell, and three cells for an address. An address has the visitors that
/// all three cells know. What falls together by chance is seldom the same in three cells, and nobody can aim at it without the key.
#[derive(Debug, Default)]
pub struct Strangers {
    /// Two windows after each other; empty until somebody asks for such an address.
    cells: Vec<u64>,
    givers: Vec<u8>,
    half: usize,
    /// When the newer half began, and when the count of the givers did.
    began: u64,
    counted: u64,
    new: u32,
}

impl Strangers {
    /// Empties the older half and goes on there.
    fn turn(&mut self, now: u64) {
        self.half = 1 - self.half;
        self.cells[self.half * HALF..][..HALF].fill(0);
        (self.began, self.new) = (now, 0);
    }

    /// `visitor` asked for an address, whose number is `address`. Returns the bits of everybody who did in this window and the one before.
    #[must_use]
    pub fn saw(&mut self, address: u64, visitor: Visitor, now: u64) -> u64 {
        if self.cells.is_empty() {
            self.cells = vec![0; 2 * HALF];
            self.givers = vec![0; GIVERS];
            (self.began, self.counted) = (now, now);
        }
        if now >= self.counted.saturating_add(WINDOW_SECONDS) || now < self.counted {
            self.givers.fill(0);
            self.counted = now;
        }
        let windows = now.saturating_sub(self.began) / WINDOW_SECONDS;
        // A clock that was set back begins a window as well: it would last until the old time comes again.
        let turns = if windows >= 2 { 2 } else { u8::from(windows == 1 || now < self.began || self.new >= MOST_NEW) };
        (0..turns).for_each(|_| self.turn(now));
        let cells: [usize; ROWS] = std::array::from_fn(|row| row * WIDTH + usize::try_from(address >> (12 * row) & (WIDTH as u64 - 1)).unwrap_or(0));
        let bit = 1u64 << visitor.place();
        let here = self.half * HALF;
        if cells.iter().any(|cell| self.cells[here + cell] & bit == 0) {
            let giver = &mut self.givers[usize::try_from(visitor.0 >> 32).unwrap_or(0) % GIVERS];
            if *giver < MOST_OF_A_VISITOR {
                *giver += 1;
                self.new += 1;
                cells.iter().for_each(|cell| self.cells[here + cell] |= bit);
            }
        }
        cells.iter().fold(u64::MAX, |bits, cell| bits & (self.cells[*cell] | self.cells[HALF + cell]))
    }
}

/// About how many visitors these bits are.
#[must_use]
pub fn visitors_of(bits: u64) -> u32 {
    count(&std::array::from_fn(|place| u8::from(bits >> place & 1 == 1)))
}

impl Strangers {
    /// [`Strangers::saw`] for an address of a version.
    pub(super) fn asked(&mut self, lot: &Lot, (root, text): (&[u8; 32], &str), visitor: Visitor, now: u64) -> u64 {
        self.saw(lot.address(root, text), visitor, now)
    }
}

#[cfg(test)]
#[path = "crowd_test.rs"]
mod tests;
