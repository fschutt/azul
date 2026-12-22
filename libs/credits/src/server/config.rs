//! The server's settings for credits: the prices of each currency, the machines of Azlin that may
//! settle holds and report storage, and what a refund costs. One JSON text; without it a server
//! has no credits.

use std::collections::BTreeMap;

use azlin_contract::{credits::CURRENCIES, Currency};
use serde::{Deserialize, Serialize};

use super::request::is_device_id;
use crate::{amount::Micros, price::Prices};

/// What a service of Azlin may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// A cloud node: settles and releases holds.
    Node,
    /// The storage service: reports the bytes of the namespaces.
    Storage,
}

/// A service of Azlin and its public keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub id: String,
    pub role: Role,
    pub suite: u16,
    /// Hex.
    pub keys: String,
}

/// What the provider keeps of a refunded payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefundFee {
    /// Thousandths of the refunded amount.
    pub permille: u32,
    pub fixed_micros: u64,
}

impl RefundFee {
    /// The fee on `amount`, rounded up to the currency's smallest unit; at most the amount.
    #[must_use]
    pub fn on(&self, amount: Micros, digits: u32) -> Micros {
        let part = (u128::from(amount.0) * u128::from(self.permille)).div_ceil(1000);
        let fee = u64::try_from(part).unwrap_or(u64::MAX).saturating_add(self.fixed_micros);
        let minor = Micros(fee).to_minor(digits, crate::Round::Up);
        Micros::from_minor(minor, digits).unwrap_or(amount).min(amount)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The price table of each currency an account may have, by its code.
    pub prices: BTreeMap<String, Prices>,
    /// The currency of an account before its first top-up.
    pub currency: String,
    #[serde(default)]
    pub services: Vec<Service>,
    #[serde(default)]
    pub refund_fee: RefundFee,
}

/// The longest lease of a hold, and the time a receipt may take after its end.
pub const MAX_LEASE_S: u64 = 24 * 3600;
pub const RECEIPT_S: u64 = 3600;

impl Config {
    /// Reads and checks the settings.
    ///
    /// # Errors
    /// The line for the operator.
    pub fn parse(text: &str) -> Result<Config, String> {
        let c: Config = serde_json::from_str(text).map_err(|e| format!("the credits settings do not read: {e}"))?;
        for (code, prices) in &c.prices {
            if !CURRENCIES.contains(&code.as_str()) {
                return Err(format!("the credits settings have prices in {code:?}; an account is in EUR or USD"));
            }
            if prices.classes.is_empty() || prices.classes.iter().any(|k| k.nanos_per_cpu_s == 0) {
                return Err(format!("the {code} prices name no class of nodes, or one without a price"));
            }
            if prices.min_hold().0 == 0 || prices.storage_micros_per_gib_month == 0 {
                return Err(format!("the {code} prices need min_hold_cpu_s and storage_micros_per_gib_month"));
            }
        }
        if !c.prices.contains_key(&c.currency) {
            return Err(format!("the credits settings have no prices in {:?}, the currency of a new account", c.currency));
        }
        for (i, s) in c.services.iter().enumerate() {
            if !is_device_id(&s.id) || c.services[..i].iter().any(|o| o.id == s.id) {
                return Err(format!("service {} of the credits settings has no id of its own (64 hex digits)", i + 1));
            }
        }
        if c.refund_fee.permille > 1000 {
            return Err("the refund fee is more than the refund".to_string());
        }
        Ok(c)
    }

    #[must_use]
    pub fn service(&self, id: &str) -> Option<&Service> {
        self.services.iter().find(|s| s.id == id)
    }

    /// The prices of an account's currency.
    #[must_use]
    pub fn prices_in(&self, currency: &Currency) -> Option<&Prices> {
        self.prices.get(currency.as_str())
    }

    /// The currency of an account before its first top-up.
    #[must_use]
    pub fn first_currency(&self) -> Option<Currency> {
        Currency::parse(&self.currency).ok()
    }
}
