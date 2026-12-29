//! The links that let a browser into the debug server: each works once, and for a minute.
//!
//! The address a program hands to the system's opener stands in the list of programs for a moment, where every account of the computer
//! reads it, and a terminal or a log keeps the address that was printed. So no address carries the key of the run. It carries a word made
//! for this one address: the server trades it for the cookie that holds the key, once, and only within [`LINK_LIFE`]. A word that somebody
//! finds later opens nothing. On Linux the server also asks the system who sends the word, and gives nothing to a program of another account
//! that was faster than the browser.

use std::{
    fmt,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

pub use crate::settings::debug_key::Secret;

/// How long a link works after it was made.
pub const LINK_LIFE: Duration = Duration::from_secs(60);

/// The most links that wait for a browser at once; one more takes the place of the oldest (somebody holds the Copy button down).
const MOST_LINKS: usize = 16;

/// The parameter of the address that holds the word.
pub const LINK_PARAMETER: &str = "enter";

/// What the word of an address was worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trade {
    /// It was a word of this run that nobody had used, made less than [`LINK_LIFE`] ago. It is spent now.
    Entered,
    /// It was used before, it is too old, or this run never made it.
    Refused,
}

/// A word that waits for its browser.
struct Waiting {
    word: Secret,
    made: Instant,
}

/// The links of one run that nobody has used yet.
#[derive(Default)]
pub struct Links(Mutex<Vec<Waiting>>);

impl Links {
    /// The address of the server on `port`, with `word` in it. The word is good from `now` on, once.
    #[must_use]
    pub fn address(&self, port: u16, word: Secret, now: Instant) -> String {
        let address = format!("http://127.0.0.1:{port}/?{LINK_PARAMETER}={}", word.digits());
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.retain(|link| works(link, now));
        if waiting.len() >= MOST_LINKS {
            waiting.remove(0);
        }
        waiting.push(Waiting { word, made: now });
        address
    }

    /// Spends the word `given`, when it is one that still works at `now`.
    #[must_use]
    pub fn trade(&self, given: &str, now: Instant) -> Trade {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.retain(|link| works(link, now));
        match waiting.iter().position(|link| link.word.is(given)) {
            Some(at) => {
                waiting.remove(at);
                Trade::Entered
            }
            None => Trade::Refused,
        }
    }
}

impl fmt::Debug for Links {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Links(..)")
    }
}

/// Whether a link is young enough at `now`.
fn works(link: &Waiting, now: Instant) -> bool {
    now.saturating_duration_since(link.made) < LINK_LIFE
}
