//! Typed texts that Debug does not give away (REVIEW28 A1-15).
//!
//! The forms keep what a person types in plain `String`s, and the state that holds them derives
//! `Debug`. A secret typed into a field (the IPMI password, a signing passphrase, a Cloudflare
//! token, a payment provider's key) must not reach a `dbg!` of the state, a failed assertion
//! over it or a crash report. [`texts!`] makes the map of one form's texts: it behaves as a
//! `BTreeMap` (it derefs to one, so `get`, `insert` and `remove` stay as they were), and its
//! `Debug` shows a secret field's text as `<redacted>`.

/// A map of a form's texts whose `Debug` redacts the keys `$hidden` (a function of the key)
/// names.
macro_rules! texts {
    ($(#[$meta:meta])* $name:ident, $key:ty, $hidden:expr) => {
        $(#[$meta])*
        #[derive(Clone, Default, PartialEq, Eq)]
        pub struct $name(std::collections::BTreeMap<$key, String>);

        impl std::ops::Deref for $name {
            type Target = std::collections::BTreeMap<$key, String>;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl std::ops::DerefMut for $name {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.0
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let hidden: fn(&$key) -> bool = $hidden;
                f.debug_map()
                    .entries(self.0.iter().map(|(k, v)| (k, if hidden(k) { "<redacted>" } else { v.as_str() })))
                    .finish()
            }
        }
    };
}

pub(crate) use texts;
