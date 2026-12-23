//! What a visitor, an address and a site may do through the line in a time, and how much of it at the same moment.
//!
//! A rate is counted over a window that slides: what was done in the window before counts for the part of it that the last `per` seconds
//! still reach, so nobody gets twice the number by waiting for the border. The number of keys is capped; when there is no room for a new
//! one, all new ones share one count, so a flood of new keys is limited too and pushes nobody out. A key whose count is empty has no place.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// The most different keys that are counted one by one.
const MOST_KEYS: usize = 32_768;

/// Whose count it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    Site,
    /// An address as [`crate::server::address_key`] counts it: IPv6 by its /64.
    Address(IpAddr),
    /// The /48 of an IPv6 address: a line at home has many /64, and nobody has a /48 for each of them.
    Network(IpAddr),
    /// A person who has signed in: a digest, never the token.
    Visitor([u8; 16]),
    /// The receiver of a mail: a digest.
    Receiver([u8; 16]),
    /// Everybody who found no room.
    Rest,
}

/// The /48 that an IPv6 address is in; `None` for IPv4, where each address counts for itself.
#[must_use]
pub fn network_of(ip: IpAddr) -> Option<Who> {
    let IpAddr::V6(v6) = crate::server::address_key(ip) else { return None };
    let mut octets = v6.octets();
    octets[6..].fill(0);
    Some(Who::Network(IpAddr::V6(octets.into())))
}

/// Whose part of the memory of the line it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Site(Arc<str>),
    /// An address or a network, over all sites.
    From(Who),
}

/// What one part has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Use {
    pub bytes: usize,
    pub sockets: usize,
}

/// What the sockets of each site and each address hold. A part goes when its last socket goes, so there are no more of them than sockets.
#[derive(Debug, Default)]
pub struct Shares {
    parts: Mutex<HashMap<Part, Use>>,
}

impl Shares {
    fn parts(&self) -> MutexGuard<'_, HashMap<Part, Use>> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A socket comes.
    pub fn enter(&self, whose: &[Part]) {
        let mut parts = self.parts();
        for part in whose {
            parts.entry(part.clone()).or_default().sockets += 1;
        }
    }

    /// A socket that has `bytes` goes.
    pub fn leave(&self, whose: &[Part], bytes: usize) {
        let mut parts = self.parts();
        for part in whose {
            if let Some(used) = parts.get_mut(part) {
                *used = Use { bytes: used.bytes.saturating_sub(bytes), sockets: used.sockets.saturating_sub(1) };
                if used.sockets == 0 {
                    parts.remove(part);
                }
            }
        }
    }

    /// A socket has `now` bytes and had `before`.
    pub fn change(&self, whose: &[Part], before: usize, now: usize) {
        let mut parts = self.parts();
        for part in whose {
            if let Some(used) = parts.get_mut(part) {
                used.bytes = (used.bytes + now).saturating_sub(before);
            }
        }
    }

    #[must_use]
    pub fn of(&self, part: &Part) -> Use {
        self.parts().get(part).copied().unwrap_or_default()
    }
}

/// So much in so many seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub most: u64,
    pub per_s: u64,
}

impl Rate {
    #[must_use]
    pub const fn new(most: u64, per_s: u64) -> Rate {
        Rate { most, per_s }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Window {
    /// The number of the window since the start, its length, and what was done in it and in the one before.
    number: u64,
    per_ms: u64,
    now: u64,
    before: u64,
}

impl Window {
    /// The window at `now_ms`.
    fn at(mut self, per_ms: u64, now_ms: u64) -> Window {
        let number = now_ms / per_ms;
        if self.per_ms != per_ms || number > self.number + 1 {
            self = Window { number, per_ms, now: 0, before: 0 };
        } else if number > self.number {
            self = Window { number, per_ms, now: 0, before: self.now };
        }
        self
    }

    /// The seconds to wait before `amount` fits, 0 when it fits now.
    fn wait_s(&self, amount: u64, most: u64, now_ms: u64) -> u64 {
        let gone = now_ms % self.per_ms;
        let still = self.before - u64::try_from(u128::from(self.before) * u128::from(gone) / u128::from(self.per_ms)).unwrap_or(0);
        if self.now.saturating_add(still).saturating_add(amount) <= most {
            return 0;
        }
        // The milliseconds until `much` of `count` is out of reach, for a window that is over.
        let until = |much: u64, count: u64| (u128::from(much.min(count)) * u128::from(self.per_ms)).div_ceil(u128::from(count.max(1)));
        let over = self.now.saturating_add(amount).saturating_sub(most);
        let wait_ms = if over > 0 {
            // Not before the next window, whatever was before; and there what is in this one still counts for a part.
            u128::from(self.per_ms - gone) + until(over, self.now)
        } else {
            until(self.now + still + amount - most, self.before)
        };
        u64::try_from(wait_ms.div_ceil(1000)).unwrap_or(u64::MAX).max(1)
    }
}

#[derive(Debug, Default)]
struct State {
    windows: HashMap<(String, Who), Window>,
    held: HashMap<(&'static str, Who), usize>,
    cleaned_ms: u64,
}

/// The first limit that is full, and the seconds after which it makes sense to try again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Full {
    /// Its place in the list that was asked about.
    pub at: usize,
    /// Whose count it is: [`Who::Rest`] for one who found no room.
    pub who: Who,
    pub wait_s: u64,
}

/// What one count was charged, and in which of its windows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Charge {
    key: (String, Who),
    amount: u64,
    per_ms: u64,
    number: u64,
}

/// The counts in which something stands, to take it out again ([`Counts::give_back`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Charged(Vec<Charge>);

/// The counts of one site.
#[derive(Debug)]
pub struct Counts {
    state: Mutex<State>,
    /// How many times the rate of one the count of all who found no room may use.
    rest: u64,
}

impl Default for Counts {
    fn default() -> Counts {
        Counts::with_rest(1)
    }
}

/// Something that is held at the moment; it counts until it is dropped.
#[derive(Debug)]
pub struct Hold {
    counts: Arc<Counts>,
    what: &'static str,
    who: Vec<Who>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = self.counts.state();
        for who in self.who.drain(..) {
            let key = (self.what, who);
            if let Some(count) = state.held.get_mut(&key) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    state.held.remove(&key);
                }
            }
        }
    }
}

impl Counts {
    /// Counts where all who find no room may do together what `rest` of them may.
    #[must_use]
    pub fn with_rest(rest: u64) -> Counts {
        Counts { state: Mutex::default(), rest }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts `amount` of `what` for each of `limits`, or for none of them when one of them is full.
    ///
    /// # Errors
    ///
    /// The seconds after which it makes sense to try again.
    pub fn spend(&self, what: &str, amount: u64, limits: &[(Who, Rate)], now_ms: u64) -> Result<(), u64> {
        self.spend_all(&limits.iter().map(|(who, rate)| (what, amount, who.clone(), *rate)).collect::<Vec<_>>(), now_ms)
    }

    /// Counts several things at once (what, how much, for whom, the limit), or none of them when one is full: who is refused by his own limit
    /// uses up nothing of somebody else's.
    ///
    /// # Errors
    ///
    /// As [`Counts::spend`].
    pub fn spend_all(&self, things: &[(&str, u64, Who, Rate)], now_ms: u64) -> Result<(), u64> {
        self.spend_or_full(things, now_ms).map(|_| ()).map_err(|full| full.wait_s)
    }

    /// [`Counts::spend_all`], for whoever has to know which limit it was, or may give it back.
    ///
    /// # Errors
    ///
    /// The first limit that is full.
    pub fn spend_or_full(&self, things: &[(&str, u64, Who, Rate)], now_ms: u64) -> Result<Charged, Full> {
        let mut state = self.state();
        if state.windows.len() >= MOST_KEYS && now_ms.saturating_sub(state.cleaned_ms) >= 1_000 {
            state.cleaned_ms = now_ms;
            state.windows.retain(|_, window| now_ms / window.per_ms <= window.number + 1);
        }
        let mut next: Vec<((String, Who), Window)> = Vec::with_capacity(things.len());
        let mut charged = Vec::with_capacity(things.len());
        for (at, (what, amount, who, rate)) in things.iter().enumerate() {
            let per_ms = rate.per_s.max(1).saturating_mul(1_000);
            let mut key = ((*what).to_string(), who.clone());
            if !state.windows.contains_key(&key) && state.windows.len() + next.len() >= MOST_KEYS && *who != Who::Site {
                key.1 = Who::Rest;
            }
            let most = self.most_of(&key.1, *rate);
            // An address and its network that both found no room are one count: it is charged once.
            let twice = next.iter().find(|(other, _)| *other == key).map(|(_, window)| *window);
            let whose = key.1.clone();
            let wait = match twice {
                Some(window) => window.wait_s(0, most, now_ms),
                None => {
                    let mut window = state.windows.get(&key).copied().unwrap_or_default().at(per_ms, now_ms);
                    let wait = window.wait_s(*amount, most, now_ms);
                    window.now = window.now.saturating_add(*amount);
                    charged.push(Charge { key: key.clone(), amount: *amount, per_ms, number: window.number });
                    next.push((key, window));
                    wait
                }
            };
            if wait > 0 {
                return Err(Full { at, who: whose, wait_s: wait });
            }
        }
        state.windows.extend(next);
        Ok(Charged(charged))
    }

    fn most_of(&self, who: &Who, rate: Rate) -> u64 {
        match who {
            Who::Rest => rate.most.saturating_mul(self.rest),
            Who::Site | Who::Address(_) | Who::Network(_) | Who::Visitor(_) | Who::Receiver(_) => rate.most,
        }
    }

    /// Takes something out of the counts again: it cost nothing. An empty count gives its place back, so what costs nothing fills no place either.
    pub fn give_back(&self, charged: &Charged) {
        let mut state = self.state();
        for Charge { key, amount, per_ms, number } in &charged.0 {
            let Some(window) = state.windows.get_mut(key).filter(|window| window.per_ms == *per_ms) else { continue };
            // The window may have ended since, or the one after it.
            if window.number == *number {
                window.now = window.now.saturating_sub(*amount);
            } else if window.number == *number + 1 {
                window.before = window.before.saturating_sub(*amount);
            }
            if window.now == 0 && window.before == 0 {
                state.windows.remove(key);
            }
        }
    }

    /// Counts what was done already, whatever the limit says: [`Counts::is_over`] looks at it afterwards.
    pub fn add(&self, what: &str, amount: u64, limits: &[(Who, Rate)], now_ms: u64) -> bool {
        let mut fits = true;
        for (who, rate) in limits {
            let open = Rate { most: u64::MAX, ..*rate };
            let _ = self.spend(what, amount, &[(who.clone(), open)], now_ms);
            fits &= !self.is_over(what, who, *rate, now_ms);
        }
        fits
    }

    /// Whether more than `rate` was done.
    #[must_use]
    pub fn is_over(&self, what: &str, who: &Who, rate: Rate, now_ms: u64) -> bool {
        let state = self.state();
        let found = [who.clone(), Who::Rest].into_iter().find_map(|who| state.windows.get(&(what.to_string(), who.clone())).map(|window| (window, self.most_of(&who, rate))));
        found.is_some_and(|(window, most)| window.at(rate.per_s.max(1).saturating_mul(1_000), now_ms).wait_s(0, most, now_ms) > 0)
    }

    /// Whether not one more fits into `rate`.
    #[must_use]
    pub fn is_full(&self, what: &str, who: &Who, rate: Rate, now_ms: u64) -> bool {
        let state = self.state();
        let window = state.windows.get(&(what.to_string(), who.clone())).or_else(|| state.windows.get(&(what.to_string(), Who::Rest)));
        window.is_some_and(|window| window.at(rate.per_s.max(1).saturating_mul(1_000), now_ms).wait_s(1, rate.most, now_ms) > 0)
    }

    /// Takes one more of `what` for each of `limits`; `None` when one of them has its most.
    #[must_use]
    pub fn hold(self: &Arc<Self>, what: &'static str, limits: &[(Who, usize)]) -> Option<Hold> {
        let mut state = self.state();
        if limits.iter().any(|(who, most)| state.held.get(&(what, who.clone())).copied().unwrap_or(0) >= *most) {
            return None;
        }
        for (who, _) in limits {
            *state.held.entry((what, who.clone())).or_insert(0) += 1;
        }
        drop(state);
        Some(Hold { counts: Arc::clone(self), what, who: limits.iter().map(|(who, _)| who.clone()).collect() })
    }

    /// How many of `what` are held for `who`.
    #[must_use]
    pub fn held(&self, what: &'static str, who: &Who) -> usize {
        self.state().held.get(&(what, who.clone())).copied().unwrap_or(0)
    }
}

#[cfg(test)]
#[path = "counts_test.rs"]
mod tests;
