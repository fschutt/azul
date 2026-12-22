//! Numbers that add up: what a server counted in an hour or a day, kept as sums and handed to the other servers of its network. No
//! line of a request or a job is in it.
//!
//! | module | what it holds |
//! |---|---|
//! | [`count`] | the numbers there are: which ones are added over several servers, and which ones are the greatest |
//! | [`hist`] | how long something took, as counts between fixed borders: the median and the 95 % of any sum |
//! | [`top`] | the names that came most often, with the error of their counts |
//! | [`sketch`] | how many different visitors there were, in 4096 registers |
//! | [`cell`] | what one server counted in one hour or one day, and how two copies of it become one |
//! | [`book`] | many cells as bytes: the file, and what one server sends another |
//! | [`shelf`] | the folder: a file for each day, later one for each month, and what changed since a server asked last |
//! | [`exchange`] | how servers hand each other their folders, over any connection that carries a question and an answer |
//! | [`fold`] | cells of several servers and days as one row |
//! | [`view`] | the rows of a graph, as JSON and CSV; an hour nobody counted is a gap and no zero |
//! | [`jobs`] | the jobs of build machines: which cost most, each week of a repository, what got slower |
//!
//! Two kinds of putting together must not be mixed up:
//!
//! - **The same server and the same hour twice** ([`cell::Cell::join`]): two copies of one count. Every number of a cell only grows, so
//!   the greater one is the later one. A copy that comes twice, late or out of order changes nothing.
//! - **Several servers, or several hours** ([`fold::Total::add`]): different visits. Sums are added, visitors of one day are a union.

pub mod book;
pub mod cell;
pub mod count;
pub mod exchange;
pub mod fold;
pub mod hist;
pub mod jobs;
pub mod shelf;
pub mod sketch;
pub mod top;
pub mod view;

pub use book::Book;
pub use cell::{Cell, Key, ServerId, Span};
pub use fold::Total;
pub use shelf::Shelf;
pub use view::{Ask, View};

#[cfg(test)]
mod book_test;
#[cfg(test)]
mod cell_test;
#[cfg(test)]
mod claims_test;
#[cfg(test)]
mod exchange_test;
#[cfg(test)]
mod fold_test;
#[cfg(test)]
mod hist_test;
#[cfg(test)]
mod jobs_test;
#[cfg(test)]
mod shelf_test;
#[cfg(test)]
mod sketch_test;
#[cfg(test)]
mod top_test;
#[cfg(test)]
mod view_test;

/// Pseudo-random numbers for the tests that try many cases: the same ones in every run.
#[cfg(test)]
pub(crate) mod dice {
    pub(crate) struct Dice(pub(crate) u64);

    impl Dice {
        pub(crate) fn next(&mut self) -> u64 {
            // splitmix64
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        pub(crate) fn below(&mut self, end: u64) -> u64 {
            self.next() % end.max(1)
        }
    }
}
