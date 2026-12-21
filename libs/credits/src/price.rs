//! What a run and a day of storage cost. The signed price table fills [`Prices`]; own, team
//! and external nodes are free and are absent from it.

use crate::amount::Micros;

/// The price of one class of Azlin cloud nodes ("linux-x86-64", "linux-arm64", ...).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "server", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "server", serde(deny_unknown_fields))]
pub struct ClassPrice {
    pub class: String,
    /// Billionths of a unit per CPU-second (GitHub's Linux 2-core list price of 0.006 USD a
    /// minute is 50_000 per CPU-second).
    pub nanos_per_cpu_s: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "server", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "server", serde(deny_unknown_fields))]
pub struct Prices {
    pub classes: Vec<ClassPrice>,
    /// Micro-units per GiB a job sends out of the cloud.
    pub egress_micros_per_gib: u64,
    /// Micro-units per GiB-month of metered storage (tools store, cache namespaces).
    pub storage_micros_per_gib_month: u64,
    /// The smallest hold, in CPU-seconds of the cheapest class: a hold below it is refused.
    pub min_hold_cpu_s: u64,
}

const GIB: u128 = 1 << 30;

impl Prices {
    #[must_use]
    pub fn class(&self, class: &str) -> Option<&ClassPrice> {
        self.classes.iter().find(|c| c.class == class)
    }

    /// The cost of a run on `class`: CPU-seconds times the price plus egress, rounded up to a
    /// micro-unit. `None` for a class outside the table or on overflow.
    #[must_use]
    pub fn run_cost(&self, class: &str, cpu_s: u64, egress_bytes: u64) -> Option<Micros> {
        let price = self.class(class)?;
        let cpu = ceil_div(u128::from(cpu_s) * u128::from(price.nanos_per_cpu_s), 1000);
        let egress = ceil_div(u128::from(egress_bytes) * u128::from(self.egress_micros_per_gib), GIB);
        u64::try_from(cpu.checked_add(egress)?).ok().map(Micros)
    }

    /// The smallest hold a job may get: `min_hold_cpu_s` on the cheapest class.
    #[must_use]
    pub fn min_hold(&self) -> Micros {
        let cheapest = self.classes.iter().map(|c| c.nanos_per_cpu_s).min().unwrap_or(0);
        let micros = ceil_div(u128::from(self.min_hold_cpu_s) * u128::from(cheapest), 1000);
        Micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }

    /// The CPU-seconds a hold of `cap` buys on `class`: the node's limit for the job.
    #[must_use]
    pub fn cpu_s_for(&self, class: &str, cap: Micros) -> Option<u64> {
        let price = self.class(class)?;
        if price.nanos_per_cpu_s == 0 {
            return Some(u64::MAX);
        }
        let s = u128::from(cap.0) * 1000 / u128::from(price.nanos_per_cpu_s);
        Some(u64::try_from(s).unwrap_or(u64::MAX))
    }

    /// One day of storage: the day's largest size in bytes, times the GiB-month price, over the
    /// days of the month; rounded up to a micro-unit.
    #[must_use]
    pub fn storage_day(&self, bytes: u64, days_in_month: u32) -> Micros {
        let days = u128::from(days_in_month.max(1));
        let micros = ceil_div(u128::from(bytes) * u128::from(self.storage_micros_per_gib_month), GIB * days);
        Micros(u64::try_from(micros).unwrap_or(u64::MAX))
    }
}

fn ceil_div(a: u128, b: u128) -> u128 {
    if b == 0 {
        0
    } else {
        a.div_ceil(b)
    }
}

#[cfg(test)]
#[path = "price_test.rs"]
mod tests;
