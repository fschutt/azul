//! The secret the visitors of a day are counted with. It is what keeps the sketch of the visitors from saying anything about a person.
//!
//! ```text
//! state of day 1 --> state of day 2 --> state of day 3      each one made from the one before, which is then wiped
//!       |                  |
//!       +--> key of a site on day 1                         what the hash of a visitor is made with
//! ```
//!
//! The first state is random. Every server of a network has the same one, so all of them count a visitor as the same one, and each goes on
//! by itself every midnight (UTC). There is no way from a state back to the one before: after midnight nobody can make yesterday's hashes
//! again, also not with everything that is on the server.
//!
//! The state is on no disk. A service of the system keeps it in its folder under `/run`, which is memory: a restart of the program goes on
//! with it, a restart of the machine ends it. Without such a folder it is in the memory of the program only. A server that starts without one
//! gets it from another server of its network, or makes a new one; then a visitor of that day who comes back counts twice.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use azdrive_cli::tools::perm;
use azlin_sdt::{
    text::{hex, unhex},
    Suite,
};
use azul_crypto::Rng;
use zeroize::Zeroizing;

use super::held;
use crate::strict::Lines;

static HEADER: &str = "azproxy-count-key 1";
static FILE: &str = "count.key";
/// The most days a state goes on by itself: a clock that is wrong by years must not walk it far into the future.
const MOST_STEPS: u32 = 400;
const SECONDS: u64 = 86_400;

/// The day of a time, in days since 1970.
#[must_use]
pub fn day_number(now: u64) -> u32 {
    u32::try_from(now / SECONDS).unwrap_or(u32::MAX)
}

/// The key of one site on one day.
#[derive(Clone)]
pub struct SiteKey {
    pub key: Zeroizing<[u8; 32]>,
    /// Tells the sketches of different keys apart. It says nothing about the key.
    pub mark: [u8; 8],
}

impl std::fmt::Debug for SiteKey {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "SiteKey({})", hex(&self.mark))
    }
}

/// The state of a day.
#[derive(Clone, PartialEq, Eq)]
pub struct Seed {
    /// When the first state was made, and which one it was: of two the earlier one is used by all servers.
    pub made: u64,
    pub line: [u8; 8],
    pub day: u32,
    state: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for Seed {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Seed({} of day {}, made {})", hex(&self.line), self.day, self.made)
    }
}

impl Seed {
    /// A new one.
    #[must_use]
    pub fn fresh(now: u64, rng: &mut dyn Rng) -> Option<Seed> {
        let mut state = Zeroizing::new([0u8; 32]);
        Suite::DEFAULT.random(rng, &mut *state).ok()?;
        let mut line = [0u8; 8];
        Suite::DEFAULT.random(rng, &mut line).ok()?;
        Some(Seed { made: now, line, day: day_number(now), state })
    }

    /// The state of a later day; `None` for a day that is over, or too far away.
    #[must_use]
    pub fn on(mut self, day: u32) -> Option<Seed> {
        if day < self.day || day - self.day > MOST_STEPS {
            return None;
        }
        while self.day < day {
            self.state = Suite::DEFAULT.derive(&self.state, b"azproxy count 1 next day", &[]).ok()?;
            self.day += 1;
        }
        Some(self)
    }

    /// The key of a site on the day of this state.
    #[must_use]
    pub fn site_key(&self, host: &str) -> Option<SiteKey> {
        let key = Suite::DEFAULT.derive(&self.state, b"azproxy count 1 site", &[host.as_bytes()]).ok()?;
        let named = Suite::DEFAULT.derive(&self.state, b"azproxy count 1 mark", &[host.as_bytes()]).ok()?;
        Some(SiteKey { key, mark: *named.first_chunk::<8>()? })
    }

    /// Whether all servers use this one and not `other`.
    #[must_use]
    pub fn goes_before(&self, other: &Seed) -> bool {
        (self.made, self.line) < (other.made, other.line)
    }

    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("{HEADER}\nmade {}\nline {}\nday {}\nstate {}\n", self.made, hex(&self.line), self.day, hex(&self.state[..])))
    }

    /// The seed of [`Seed::to_text`]; `None` for a text that is none.
    #[must_use]
    pub fn parse(text: &str) -> Option<Seed> {
        let mut lines = Lines::new("the key the visitors are counted with", text, HEADER).ok()?;
        let made = lines.line("made").ok()?.parse().ok()?;
        let line = unhex::<8>(lines.line("line").ok()?)?;
        let day = lines.line("day").ok()?.parse().ok()?;
        let state = Zeroizing::new(unhex::<32>(lines.line("state").ok()?)?);
        lines.end().ok()?;
        Some(Seed { made, line, day, state })
    }
}

#[derive(Debug, Default)]
struct Held {
    now: Option<Seed>,
    /// The one of the network, which is used from tomorrow on: a change in the middle of the day would count the visitors of the morning
    /// twice.
    next: Option<Seed>,
}

/// The state this server counts with.
#[derive(Debug, Default)]
pub struct Keys {
    /// The file in memory, when the service has such a folder.
    file: Option<PathBuf>,
    held: Mutex<Held>,
}

impl Keys {
    /// Reads what the program had before it started again. `runtime` is the folder the service manager made for it; only one under `/run`
    /// is used, because that is memory and no disk.
    #[must_use]
    pub fn open(runtime: Option<&Path>) -> Keys {
        let file = runtime.filter(|dir| dir.starts_with("/run/")).map(|dir| dir.join(FILE));
        Keys::at(file)
    }

    pub(super) fn at(file: Option<PathBuf>) -> Keys {
        let read = |path: &PathBuf| Seed::parse(std::str::from_utf8(&Zeroizing::new(perm::read_capped(path, 1024).ok()?)).ok()?);
        let now = file.as_ref().and_then(read);
        Keys { file, held: Mutex::new(Held { now, next: None }) }
    }

    /// The state of today. With `make`, a server that has none makes one; without, it waits for one from another server.
    pub fn today(&self, now: u64, make: bool, rng: &mut dyn Rng) -> Option<Seed> {
        let day = day_number(now);
        let mut held = held(&self.held);
        if let Some(seed) = held.now.as_ref().filter(|seed| seed.day == day) {
            return Some(seed.clone());
        }
        // A new day. The state of yesterday is wiped here: it is taken out and not put back.
        let (mine, network) = (held.now.take(), held.next.take());
        let seed = network.and_then(|seed| seed.on(day)).or_else(|| mine.and_then(|seed| seed.on(day))).or_else(|| if make { Seed::fresh(now, rng) } else { None });
        held.now.clone_from(&seed);
        self.write(seed.as_ref());
        seed
    }

    /// Another server counts with `seed`. The earlier one of the two is for all: at once when this server has none, else from tomorrow on.
    pub fn take(&self, seed: Seed, now: u64) {
        let Some(seed) = seed.on(day_number(now)) else { return };
        let mut held = held(&self.held);
        match &held.now {
            None => {
                self.write(Some(&seed));
                held.now = Some(seed);
            }
            Some(mine) if seed.goes_before(mine) && held.next.as_ref().is_none_or(|next| seed.goes_before(next)) => held.next = Some(seed),
            Some(_) => {}
        }
    }

    /// What this server tells another one: the state all of them should use.
    #[must_use]
    pub fn told(&self, now: u64) -> Option<Seed> {
        let held = held(&self.held);
        let best = held.next.as_ref().or(held.now.as_ref())?.clone();
        // Never one of a day that is over.
        best.on(day_number(now))
    }

    fn write(&self, seed: Option<&Seed>) {
        let Some(file) = &self.file else { return };
        // Without the file a restart makes a new key: some visitors of that day count twice, nothing else is wrong.
        let _ = match seed {
            Some(seed) => perm::write_file(file, seed.to_text().as_bytes(), 0o600, true).map_err(|_| ()),
            None => std::fs::remove_file(file).map_err(|_| ()),
        };
    }
}

#[cfg(test)]
#[path = "key_test.rs"]
mod tests;
