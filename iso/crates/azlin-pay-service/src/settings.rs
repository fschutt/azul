//! The settings of a call: the variables that the function has in `env` of `azproxy.json`.
//!
//! Each function has its own, and a function that lacks one that it needs fails before it does anything. Which function has
//! which one stands in [`crate::functions`], and a test holds the file to it.

use std::collections::BTreeMap;

use azlin_fn::{Call, Failed, Wrong};

/// The settings of the function that was called.
pub struct Settings {
    all: BTreeMap<&'static str, String>,
}

macro_rules! settings {
    ($($name:literal),+ $(,)?) => {
        /// Every setting that this program knows.
        pub static NAMES: &[&str] = &[$($name),+];

        impl Settings {
            /// Those of the called function.
            #[must_use]
            pub fn of(call: &Call) -> Settings {
                let mut all = BTreeMap::new();
                $(
                    if let Ok(value) = azlin_fn::variable!(call, $name) {
                        all.insert($name, value.to_string());
                    }
                )+
                Settings { all }
            }
        }
    };
}

settings![
    // The database of the operator, with the prices and the map.
    "CTL_URL",
    "CTL_TOKEN",
    // The one of the orders and of what the accounts have. They lie in one, because an order and the month that it pays
    // change in one step.
    //
    // `BOOKS_URL` has to name the same address as `CTL_URL`. The daily backup and `azctl` ask only that one: orders in a
    // database of their own would be in no backup, and `azctl payments` would not find them. `azlin-pay check` tells it.
    "BOOKS_URL",
    "BOOKS_TOKEN",
    // The database of the deliveries that nobody has read yet.
    "INBOX_URL",
    "INBOX_TOKEN",
    // The keys that seal the rows about money, the newest first.
    "SEAL_KEYS",
    // The keys that sign the token of a paid month without seeing it, and only their names.
    "ISSUER_KEYS",
    "ISSUER_KEY_NAMES",
    // The root key of the map, which vouches for the prices, and the name of the cluster.
    "MAP_ROOT",
    "CLUSTER",
    // Where an account may keep its files: the numbers of the regions, `1,2`.
    "REGIONS",
    // The address of this site.
    "BASE_URL",
    // The payment companies: `stripe:test,gocardless:test`; what may be seen of their settings; and their keys.
    "PROVIDERS",
    "PROVIDER_SETTINGS",
    "PROVIDER_KEYS",
    // Payment by a letter with cash: the key of the codes, and where the letter goes.
    "CASH_KEY",
    "CASH_MAIL_TO",
    // Seals what the operator tells about such a letter.
    "CASH_SECRET",
    // The credits of the machines that build.
    "CREDITS",
    "CREDITS_TICKET_KEY",
    // The hosts that still lack the hybrid key exchange, each with the reason why it is asked all the same.
    "WITHOUT_HYBRID",
    // What two programs of the operator share, one key for each step.
    "SETTLE_KEY",
    "OWED_KEY",
    "INVITE_KEY",
    // The key that signs the entitlements.
    "PAYMENTS_KEY",
];

impl Settings {
    #[cfg(test)]
    pub(crate) fn these(list: &[(&'static str, &str)]) -> Settings {
        let all = list
            .iter()
            .map(|(name, value)| (*name, (*value).to_string()));
        Settings { all: all.collect() }
    }

    /// The setting `name`, when it is there and not empty.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.all
            .get(name)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    /// The setting `name`.
    ///
    /// # Errors
    ///
    /// The function has no such setting. The visitor only hears that it failed, the log says which one it is.
    pub fn need(&self, name: &str) -> Result<&str, Wrong> {
        self.get(name)
            .ok_or_else(|| Failed(format!("the setting {name} is missing")))
    }

    /// The setting `name`, a JSON object of texts. Without it: an empty one.
    ///
    /// # Errors
    ///
    /// It is something else. The message does not show it, because it may have keys.
    pub fn table(&self, name: &str) -> Result<BTreeMap<String, String>, Wrong> {
        let Some(text) = self.get(name) else {
            return Ok(BTreeMap::new());
        };
        serde_json::from_str(text).map_err(|_| {
            Failed(format!(
                "the setting {name} is no JSON object of texts, as {{\"name\": \"value\"}}"
            ))
        })
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
