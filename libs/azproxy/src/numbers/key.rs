//! The secret the visitors of a day are counted with. It is what keeps the sketch of the visitors from saying anything about a person.
//!
//! ```text
//! state of day 1 (random)      state of day 2 (random)      state of day 3 (random)      nothing leads from one to another
//!       |
//!       +--> key of a site on day 1                         what the hash of a visitor is made with
//! ```
//!
//! Every day (UTC) has a state of its own, and the one before is wiped. After midnight nobody can make yesterday's hashes again, also not with
//! everything that is on the server; and who saw the state of one day (a server that left the network, a copy of its memory) knows nothing
//! about the days that follow.
//!
//! All servers of a network have the same state, so that all of them count a visitor as the same one. In the last three hours of a day each
//! makes one for the next day, they tell each other, and the earliest is for all. Servers that did not hear of each other in these hours have
//! different ones, and a visitor of both counts twice that day.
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
const SECONDS: u64 = 86_400;
/// The last seconds of a day, in which the servers agree on the state of the next one.
const AGREE_SECONDS: u64 = 3 * 3_600;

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
    /// When it was made, and which one it is: of two for the same day the earlier one is used by all servers.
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
    /// A new one for `day`, made at `now`.
    #[must_use]
    pub fn fresh(now: u64, day: u32, rng: &mut dyn Rng) -> Option<Seed> {
        let mut state = Zeroizing::new([0u8; 32]);
        Suite::DEFAULT.random(rng, &mut *state).ok()?;
        let mut line = [0u8; 8];
        Suite::DEFAULT.random(rng, &mut line).ok()?;
        Some(Seed { made: now, line, day, state })
    }

    /// The key of a site on the day of this state.
    #[must_use]
    pub fn site_key(&self, host: &str) -> Option<SiteKey> {
        let key = Suite::DEFAULT.derive(&self.state, b"azproxy count 1 site", &[host.as_bytes()]).ok()?;
        let named = Suite::DEFAULT.derive(&self.state, b"azproxy count 1 mark", &[host.as_bytes()]).ok()?;
        Some(SiteKey { key, mark: *named.first_chunk::<8>()? })
    }

    /// Whether all servers use this one and not `other`, which is for the same day.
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
    /// The one of tomorrow, in the last hours of the day.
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
        let (day, tomorrow) = (day_number(now), day_number(now).saturating_add(1));
        let mut held = held(&self.held);
        if held.now.as_ref().is_none_or(|seed| seed.day != day) {
            // A new day. The state of yesterday is wiped here, and the new one has nothing of it.
            let agreed = held.next.take_if(|seed| seed.day == day);
            held.now = agreed.or_else(|| if make { Seed::fresh(now, day, rng) } else { None });
            self.write(held.now.as_ref());
        }
        // One of another day is of a clock that was wrong.
        let _ = held.next.take_if(|seed| seed.day != tomorrow);
        if held.now.is_some() && held.next.is_none() && now % SECONDS >= SECONDS - AGREE_SECONDS {
            held.next = Seed::fresh(now, tomorrow, rng);
        }
        held.now.clone()
    }

    /// Another server has `seed`. One for today is taken when this server has none: a change in the middle of the day would count the visitors
    /// of the morning twice. Of two for tomorrow the earlier one is for all.
    pub fn take(&self, seed: Seed, now: u64) {
        let day = day_number(now);
        let mut held = held(&self.held);
        if seed.day == day && held.now.as_ref().is_none_or(|mine| mine.day != day) {
            self.write(Some(&seed));
            held.now = Some(seed);
        } else if seed.day == day.saturating_add(1) && held.next.as_ref().is_none_or(|next| next.day != seed.day || seed.goes_before(next)) {
            held.next = Some(seed);
        }
    }

    /// What this server tells another one: the state it counts with today, or with `next` the one for tomorrow once there is one. Never one of
    /// a day that is over.
    #[must_use]
    pub fn told(&self, now: u64, next: bool) -> Option<Seed> {
        let day = day_number(now).saturating_add(u32::from(next));
        let held = held(&self.held);
        let found = [&held.now, &held.next].into_iter().flatten().find(|seed| seed.day == day);
        found.cloned()
    }

    fn write(&self, seed: Option<&Seed>) {
        let Some(file) = &self.file else { return };
        // Without the file a restart makes a new key: some visitors of that day count twice, nothing else is wrong. A file that cannot be
        // written goes, or the state of yesterday would stay in it.
        let is_written = seed.is_some_and(|seed| perm::write_file(file, seed.to_text().as_bytes(), 0o600, true).is_ok());
        if !is_written {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
#[path = "key_test.rs"]
mod tests;
