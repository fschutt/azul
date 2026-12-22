//! How often a function may be called: each key (a visitor or an address, for one function) has its own measure, which fills again evenly. No
//! clock: the caller passes the time.

use std::collections::HashMap;

use azlin_sdt::sitemeta_run::Rate;

/// The most keys that are counted one by one; what comes beyond shares one measure for each function, so a flood of new keys is held back too
/// and takes nothing from the other functions.
const MOST_KEYS: usize = 16_384;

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
        let key = format!("{function} {key}");
        let window = rate.per_seconds.saturating_mul(1000);
        let step = (window / rate.count.saturating_mul(times).max(1)).max(1);
        if self.full_at.len() >= MOST_KEYS && !self.full_at.contains_key(&key) && now_ms.saturating_sub(self.swept) > 1000 {
            self.swept = now_ms;
            self.full_at.retain(|_, full| *full > now_ms);
        }
        let key = if self.full_at.len() >= MOST_KEYS && !self.full_at.contains_key(&key) { function.to_string() } else { key };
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
