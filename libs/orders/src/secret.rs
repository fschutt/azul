//! A password in an order.
//!
//! ```
//! use azlin_orders::SecretText;
//!
//! #[derive(serde::Serialize, serde::Deserialize)]
//! enum Orders {
//!     AddMailbox { name: String, #[serde(with = "azlin_orders::secret")] password: SecretText },
//! }
//! ```

use std::fmt;

use serde::{Deserialize as _, Deserializer, Serializer};
use zeroize::Zeroizing;

/// A text that is wiped from the memory when it goes, and that no debug output shows. It travels inside of the SSH connection and lies in no file,
/// in no argument of a program and in no record of the orders.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    #[must_use]
    pub fn new(text: String) -> SecretText {
        SecretText(Zeroizing::new(text))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(..)")
    }
}

/// For `#[serde(with = "azlin_orders::secret")]` at a field of an order. The type itself has no form for a file or a log, so each field that travels
/// says so.
///
/// # Errors
///
/// Those of the serializer.
pub fn serialize<S: Serializer>(text: &SecretText, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&text.0)
}

/// As [`serialize`].
///
/// # Errors
///
/// It is no text.
pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<SecretText, D::Error> {
    String::deserialize(from).map(SecretText::new)
}
