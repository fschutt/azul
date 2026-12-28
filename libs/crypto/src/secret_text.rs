//! The one secret text of the code base: a password, a token, a pasted key, a recovery code.
//!
//! The text is lent to a closure and to nothing else ([`SecretText::with`]), it is wiped when the value goes, and there is no way to print,
//! save or silently copy it: these do not compile.
//!
//! ```compile_fail,E0277
//! let key = azul_crypto::SecretText::copied("k");
//! println!("{key}");
//! ```
//!
//! ```compile_fail,E0277
//! fn saves<T: serde::Serialize>(_: &T) {}
//! saves(&azul_crypto::SecretText::copied("k"));
//! ```
//!
//! ```compile_fail,E0599
//! let key = azul_crypto::SecretText::copied("k");
//! let second = key.clone();
//! ```
//!
//! The text does not leave the closure as a reference:
//!
//! ```compile_fail
//! let key = azul_crypto::SecretText::copied("k");
//! let text: &str = key.with(|text| text);
//! ```
//!
//! What the closure makes of it, it may:
//!
//! ```
//! let key = azul_crypto::SecretText::copied("k");
//! assert_eq!(key.with(str::len), 1);
//! ```

use core::fmt;

use zeroize::{Zeroize, Zeroizing};

use crate::ct::ct_eq;

/// A secret text. See the module.
#[derive(Default)]
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    /// Takes the text itself: there is no second copy of it.
    #[must_use]
    pub fn new(text: String) -> SecretText {
        SecretText(Zeroizing::new(text))
    }

    /// Copies `text`. The copy of the caller is his to wipe.
    #[must_use]
    pub fn copied(text: &str) -> SecretText {
        SecretText::new(text.to_string())
    }

    /// Takes the text out of `field`, which is wiped and empty then: for the field somebody typed into.
    #[must_use]
    pub fn taken(field: &mut String) -> SecretText {
        let secret = SecretText::new(core::mem::take(field));
        field.zeroize();
        secret
    }

    /// Lends the text to `use_it`. A text that `use_it` makes of it is a secret too: keep it in a `Zeroizing` or in another [`SecretText`].
    pub fn with<R>(&self, use_it: impl FnOnce(&str) -> R) -> R {
        use_it(&self.0)
    }

    /// A second one, made on purpose. It is wiped on its own.
    #[must_use]
    pub fn duplicate(&self) -> SecretText {
        SecretText(self.0.clone())
    }

    /// The same without the white space around it.
    #[must_use]
    pub fn trimmed(&self) -> SecretText {
        self.with(|text| SecretText::copied(text.trim()))
    }

    /// Whether there is no text in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Zeroizing<String>> for SecretText {
    fn from(text: Zeroizing<String>) -> SecretText {
        SecretText(text)
    }
}

/// Without the text, its length or whether there is one.
impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(..)")
    }
}

/// In a time that depends on the lengths alone.
impl PartialEq for SecretText {
    fn eq(&self, other: &SecretText) -> bool {
        ct_eq(self.0.as_bytes(), other.0.as_bytes())
    }
}

impl Eq for SecretText {}

#[cfg(test)]
#[path = "secret_text_test.rs"]
mod secret_text_test;
