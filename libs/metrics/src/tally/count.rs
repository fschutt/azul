//! The numbers there are. An id is written into files and never changes its meaning; a new number gets a new id. A program that does not
//! know an id keeps it and hands it on: how servers are put together is in the id itself ([`is_greatest`]).

/// The number of a count.
pub type Id = u16;

/// Ids from here on are levels (the most memory, the most open connections): of several servers or hours the greatest one stands. All
/// others are added.
pub const GREATEST: Id = 0x8000;

/// Whether several servers or hours give the greatest of their numbers and not the sum.
#[must_use]
pub const fn is_greatest(id: Id) -> bool {
    id >= GREATEST
}

/// The greatest number that is taken from a file or another server: 2^53, which JSON carries without loss.
pub const MOST: u64 = 1 << 53;

/// The seconds the server was counting. An hour without visitors has them, an hour without a server has no cell.
pub const UP_SECONDS: Id = 1;

// ---- a site ----

pub const REQUESTS: Id = 2;
/// The bytes of the answers.
pub const BYTES: Id = 3;
/// Answers by class: 2xx, 3xx, 4xx, 5xx. The errors of a site are the last ones.
pub const ANSWERED: Id = 4;
pub const REDIRECTED: Id = 5;
pub const REFUSED: Id = 6;
pub const ERRORS: Id = 7;
/// Where an answer came from: a finished page or file in memory, a run of the app on a server, the browser of the visitor.
pub const FROM_MEMORY: Id = 8;
pub const RENDERED: Id = 9;
pub const IN_BROWSER: Id = 10;
/// Pages that people opened (no robots, no pictures and scripts).
pub const PAGES: Id = 11;
/// Requests of robots.
pub const ROBOT_REQUESTS: Id = 12;
pub const SIGN_INS: Id = 13;
pub const SIGN_INS_REFUSED: Id = 14;
pub const FUNCTIONS: Id = 15;
pub const FUNCTIONS_FAILED: Id = 16;
pub const SQL: Id = 17;
pub const SQL_FAILED: Id = 18;
/// Sockets that were opened.
pub const SOCKETS: Id = 19;

pub const MOST_SOCKETS: Id = GREATEST;
pub const MOST_MEMORY: Id = GREATEST + 1;

// ---- a job of a runner ----

pub const RUNS: Id = 100;
pub const PASSED: Id = 101;
pub const FAILED: Id = 102;
pub const WAIT_MS: Id = 105;
pub const RUN_MS: Id = 106;
pub const CPU_MS: Id = 107;
pub const CACHE_HITS: Id = 108;
pub const CACHE_ASKS: Id = 109;
/// Runs that said how much processor time they used: the others are not in [`CPU_MS`].
pub const CPU_KNOWN: Id = 110;
/// The run times of the runs that passed in tenths of a second, and the squares of these: the mean, and how far single runs are from it.
pub const PASSED_TENTHS: Id = 111;
pub const PASSED_SQUARES: Id = 112;

pub const PEAK_MEMORY: Id = GREATEST + 100;

/// Histograms ([`super::hist`]).
pub mod times {
    /// The time a server took to make an answer.
    pub const ANSWER: u8 = 1;
    pub const FUNCTION: u8 = 2;
    pub const SQL: u8 = 3;
    /// The time a job ran, and the time it waited.
    pub const RUN: u8 = 10;
    pub const WAIT: u8 = 11;
}

/// Lists of names ([`super::top`]).
pub mod names {
    pub const PATHS: u8 = 1;
    pub const REFERRERS: u8 = 2;
}

/// Sketches ([`super::sketch`]).
pub mod crowds {
    pub const PEOPLE: u8 = 1;
    pub const ROBOTS: u8 = 2;
}
