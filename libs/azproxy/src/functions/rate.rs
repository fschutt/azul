//! How often a function may be called: each key (a visitor or an address, for one function) has its own measure, which fills again evenly. No
//! clock: the caller passes the time.

use std::{collections::HashMap, net::IpAddr};

use azlin_sdt::sitemeta_run::Rate;

/// The most keys that are counted one by one. An address beyond them shares a measure with the addresses of its network ([`network_of`]): a flood
/// from one network holds back that network and nobody else. Beyond as many networks again there is one measure for each function.
const MOST_KEYS: usize = 16_384;

/// The network of an address as [`crate::address::address_text`] writes it: what one customer of a provider can get, a /48 of IPv6, and a /24 of IPv4.
/// `None` for a key that is no address.
fn network_of(key: &str) -> Option<String> {
    // The address of somebody who is signed in has a letter before it.
    let text = key.strip_prefix("a ").unwrap_or(key);
    match text.strip_suffix("/64").unwrap_or(text).parse().ok()? {
        IpAddr::V4(address) => {
            let [a, b, c, _] = address.octets();
            Some(format!("{a}.{b}.{c}.0/24"))
        }
        IpAddr::V6(address) => {
            let [a, b, c, ..] = address.segments();
            Some(format!("{a:x}:{b:x}:{c:x}::/48"))
        }
    }
}

/// The measures of one kind of callers of a site. People who signed in, guests and webhooks have one each: whoever has many addresses fills the
/// table of the guests only.
#[derive(Debug, Default)]
pub struct Rates {
    /// For each key the time at which its measure is full again, in milliseconds.
    full_at: HashMap<String, u64>,
    /// When keys that are full again were thrown away.
    swept: u64,
}

impl Rates {
    /// Counts one call of `function` by `key`. `times` is how many times the rate this key may use.
    ///
    /// # Errors
    ///
    /// The seconds after which the next call has room.
    pub fn take(&mut self, function: &str, key: &str, rate: Rate, times: u64, now_ms: u64) -> Result<(), u64> {
        let network = network_of(key).map(|network| format!("{function} {network}"));
        let key = format!("{function} {key}");
        let window = rate.per_seconds.saturating_mul(1000);
        let step = (window / rate.count.saturating_mul(times).max(1)).max(1);
        if self.full_at.len() >= MOST_KEYS && !self.full_at.contains_key(&key) && now_ms.saturating_sub(self.swept) > 1000 {
            self.swept = now_ms;
            self.full_at.retain(|_, full| *full > now_ms);
        }
        let key = if self.full_at.len() < MOST_KEYS || self.full_at.contains_key(&key) {
            key
        } else {
            network.filter(|network| self.full_at.len() < 2 * MOST_KEYS || self.full_at.contains_key(network)).unwrap_or_else(|| function.to_string())
        };
        let full = self.full_at.get(&key).copied().unwrap_or(0).max(now_ms).saturating_add(step);
        if full - now_ms > window.max(step) {
            return Err((full - now_ms - window).div_ceil(1000).max(1));
        }
        self.full_at.insert(key, full);
        Ok(())
    }
}

#[cfg(test)]
#[path = "rate_test.rs"]
mod tests;
