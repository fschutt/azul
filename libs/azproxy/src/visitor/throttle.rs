//! How often something may be tried. Three counts for each kind of try ([`Action`]), each over [`WINDOW_SECONDS`]: one address on one
//! account, one address on all accounts, and all addresses on one account. A try is counted before the password is looked at, so that
//! many tries at once do not slip through, and a right password takes its own count back.
//!
//! The strict count is the one of an address on an account, so a stranger who guesses does not lock the owner of the account out at once:
//! the count over all addresses is six times as high. And a browser in which the person has signed in before has a count of its own and is
//! not held up by the one over all addresses. An IPv6 address counts by its /64 block. When the address is not known (a front that does not say
//! for whom it asks), all visitors would share one count: then only the one of the account counts. The counts are in memory and of one server.

use std::{collections::HashMap, net::IpAddr};

use azul_crypto::hash::blake3_256;

use crate::address::address_key;

/// The seconds a count goes back.
pub const WINDOW_SECONDS: u64 = 900;

/// A kind of try, with the most there may be in a window: of one address on one account, of one address, on one account.
#[derive(Debug)]
pub struct Action {
    pub(crate) word: &'static str,
    pub pair: u32,
    pub address: u32,
    pub account: u32,
}

/// Wrong passwords.
pub static PASSWORD: Action = Action { word: "password", pair: 5, address: 30, account: 30 };
/// Mails with a link.
pub static MAIL: Action = Action { word: "mail", pair: 5, address: 30, account: 15 };
/// Answers of a passkey or of an app key that did not check.
pub static PROOF: Action = Action { word: "proof", pair: 10, address: 60, account: 100 };
/// Codes of the identity provider that did not check, by address: a count over all of them would let one visitor shut everybody out.
pub static PROVIDER: Action = Action { word: "provider", pair: 10, address: 60, account: u32::MAX };
/// New accounts with a passkey, by address: a class room behind one address signs up at once.
pub static NEW_ACCOUNT: Action = Action { word: "new account", pair: 30, address: 30, account: u32::MAX };
/// Passkeys that a person adds or removes.
pub static DEVICE: Action = Action { word: "device", pair: 10, address: 60, account: 20 };
/// Sign-ins that went well.
pub static SIGN_IN: Action = Action { word: "sign-in", pair: 30, address: 300, account: 100 };

/// The most counts that are kept.
pub const MOST_COUNTS: usize = 60_000;

#[derive(Clone, Copy, Debug)]
struct Count {
    since: u64,
    tries: u32,
}

/// The counts of a site.
#[derive(Debug, Default)]
pub struct Throttle {
    counts: HashMap<[u8; 32], Count>,
}

/// A try that was counted.
#[derive(Clone, Debug)]
pub struct Try {
    keys: Vec<[u8; 32]>,
    /// Whether the first count is the one of one visitor on one account, which starts afresh after a success.
    own: bool,
}

fn key(action: &Action, kind: &str, account: &str, address: Option<IpAddr>) -> [u8; 32] {
    let address = address.map(|ip| address_key(ip).to_string()).unwrap_or_default();
    blake3_256(format!("{}\0{kind}\0{address}\0{account}", action.word).as_bytes())
}

impl Throttle {
    fn wait(&self, key: &[u8; 32], most: u32, now: u64) -> u64 {
        self.counts.get(key).filter(|count| now < count.since.saturating_add(WINDOW_SECONDS) && count.tries >= most).map_or(0, |count| count.since.saturating_add(WINDOW_SECONDS) - now)
    }

    /// Whether `address` may try at all, without counting.
    ///
    /// # Errors
    ///
    /// The seconds to wait.
    pub fn look(&self, action: &Action, address: Option<IpAddr>, now: u64) -> Result<(), u64> {
        if address.is_none() {
            return Ok(());
        }
        match self.wait(&key(action, "address", "", address), action.address, now) {
            0 => Ok(()),
            wait => Err(wait),
        }
    }

    /// Counts one try of `address` on `account`. `device` is a browser in which this very person has signed in before: it has a count of its
    /// own, and the one of the account over all addresses neither holds it up nor counts it.
    ///
    /// # Errors
    ///
    /// The seconds until the count that is full has run out.
    pub fn enter(&mut self, action: &Action, account: &str, address: Option<IpAddr>, device: Option<&str>, now: u64) -> Result<Try, u64> {
        let counts = match device {
            Some(device) => vec![(key(action, "device", &format!("{device}\0{account}"), None), action.pair)],
            None if address.is_none() => vec![(key(action, "account", account, None), action.account)],
            None => vec![(key(action, "pair", account, address), action.pair), (key(action, "address", "", address), action.address), (key(action, "account", account, None), action.account)],
        };
        let wait = counts.iter().map(|(key, most)| self.wait(key, *most, now)).max().unwrap_or(0);
        if wait > 0 {
            return Err(wait);
        }
        self.make_room(now);
        for (key, _) in &counts {
            let count = self.counts.entry(*key).or_insert(Count { since: now, tries: 0 });
            if now >= count.since.saturating_add(WINDOW_SECONDS) {
                *count = Count { since: now, tries: 0 };
            }
            count.tries = count.tries.saturating_add(1);
        }
        Ok(Try { keys: counts.into_iter().map(|(key, _)| key).collect(), own: device.is_some() || address.is_some() })
    }

    /// The password was right: the try is not counted, and the address starts afresh on this account.
    pub fn succeeded(&mut self, done: &Try) {
        if let Some(own) = done.keys.first().filter(|_| done.own) {
            self.counts.remove(own);
        }
        for key in done.keys.iter().skip(usize::from(done.own)) {
            if let Some(count) = self.counts.get_mut(key) {
                count.tries = count.tries.saturating_sub(1);
            }
        }
    }

    /// The try did not get as far as the password (the database was away): it is not counted.
    pub fn undo(&mut self, done: &Try) {
        for key in &done.keys {
            if let Some(count) = self.counts.get_mut(key) {
                count.tries = count.tries.saturating_sub(1);
            }
        }
    }

    fn make_room(&mut self, now: u64) {
        if self.counts.len() + 3 <= MOST_COUNTS {
            return;
        }
        self.counts.retain(|_, count| now < count.since.saturating_add(WINDOW_SECONDS));
        if self.counts.len() + 3 > MOST_COUNTS {
            // The fullest counts are the ones that matter: the ones with a single try go.
            self.counts.retain(|_, count| count.tries > 1);
        }
        if self.counts.len() + 3 > MOST_COUNTS {
            self.counts.clear();
        }
    }
}

#[cfg(test)]
#[path = "throttle_test.rs"]
mod tests;
