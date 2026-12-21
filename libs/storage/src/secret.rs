//! A secret text: a private key as text, a token, a password.
//!
//! [`SecretText`] has no `Display`, no `Debug`, no `Serialize` and no `Clone`, so a format string, a
//! derived `Debug` of a struct that holds one, and a serde document do not compile with it. The text is
//! reached through [`SecretText::expose`] only, which is easy to find in a review, and it is wiped
//! when the value is dropped. Where a secret goes on disk is [`crate::key_file`]'s and the keyring's
//! business (`azlin-srcgate`'s `secrets_at_rest_gate`).

use zeroize::Zeroizing;

/// A secret text. See the module.
///
/// ```compile_fail
/// let key = azul_storage::secret::SecretText::new(String::from("k"));
/// println!("{key:?}");
/// ```
///
/// ```compile_fail
/// let key = azul_storage::secret::SecretText::new(String::from("k"));
/// println!("{key}");
/// ```
///
/// ```compile_fail
/// #[derive(serde::Serialize)]
/// struct Saved {
///     key: azul_storage::secret::SecretText,
/// }
/// ```
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    /// Takes ownership of `text`.
    #[must_use]
    pub fn new(text: String) -> SecretText {
        SecretText(Zeroizing::new(text))
    }

    /// The text. The caller keeps no copy of it longer than needed.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}
