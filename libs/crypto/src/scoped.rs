//! A secret together with what it is for: a domain at a company, a provider, a server.
//!
//! The two come out together ([`Scoped::with`]), so a request takes its target from the key it is sent with. There is no second argument
//! that could name another target, and a key for something else is a case of its own ([`Typed::Elsewhere`]) and no empty text.
//!
//! The two are not taken apart from outside. A field that shows what was typed asks for the secret by name ([`Scoped::secret`]). After each
//! example that does not compile comes the same with another line, which does: so the forbidden line is the reason.
//!
//! ```compile_fail,E0616
//! use azul_crypto::{Scoped, SecretText};
//! let key = Scoped::new("kestrel.test", SecretText::new("k"));
//! let secret = &key.secret;
//! ```
//!
//! ```
//! use azul_crypto::{Scoped, SecretText};
//! let key = Scoped::new("kestrel.test", SecretText::new("k"));
//! let secret = key.secret();
//! ```
//!
//! And no case can be forgotten where a field is asked:
//!
//! ```compile_fail,E0004
//! use azul_crypto::scoped::Typed;
//! fn is_there(typed: Typed<'_, String>) -> bool {
//!     match typed {
//!         Typed::Nothing => false,
//!         Typed::Here(_) => true,
//!     }
//! }
//! ```
//!
//! ```
//! use azul_crypto::scoped::Typed;
//! fn is_there(typed: Typed<'_, String>) -> bool {
//!     match typed {
//!         Typed::Nothing => false,
//!         Typed::Here(_) => true,
//!         Typed::Elsewhere(_) => false,
//!     }
//! }
//! ```

use crate::secret_text::SecretText;

/// A secret and its scope. See the module.
#[derive(Debug, PartialEq, Eq)]
pub struct Scoped<S> {
    scope: S,
    secret: SecretText,
}

impl<S> Scoped<S> {
    /// `secret` is for `scope` and for nothing else.
    #[must_use]
    pub fn new(scope: S, secret: SecretText) -> Scoped<S> {
        Scoped { scope, secret }
    }

    /// What it is for.
    #[must_use]
    pub fn scope(&self) -> &S {
        &self.scope
    }

    /// Lends both to `use_it`, which builds the request of them.
    pub fn with<R>(&self, use_it: impl FnOnce(&S, &str) -> R) -> R {
        self.secret.with(|text| use_it(&self.scope, text))
    }

    /// A second one for the same scope, made on purpose.
    #[must_use]
    pub fn duplicate(&self) -> Scoped<S>
    where
        S: Clone,
    {
        Scoped { scope: self.scope.clone(), secret: self.secret.duplicate() }
    }

    /// The secret itself, for the field that shows what was typed.
    #[must_use]
    pub fn secret(&self) -> &SecretText {
        &self.secret
    }

    /// The same key as `make` reads it: checked, and without the white space around it. The scope stays. `None` when `make` finds none.
    ///
    /// # Errors
    ///
    /// What `make` says.
    pub fn try_map<E>(&self, make: impl FnOnce(&S, &str) -> Result<Option<SecretText>, E>) -> Result<Option<Scoped<S>>, E>
    where
        S: Clone,
    {
        Ok(self.with(make)?.map(|secret| Scoped { scope: self.scope.clone(), secret }))
    }
}

/// What a field for a key holds, asked for one scope.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub enum Typed<'a, S> {
    /// Nothing is typed.
    Nothing,
    /// A key for this scope.
    Here(&'a Scoped<S>),
    /// A key for this other one.
    Elsewhere(&'a S),
}

impl<'a, S: PartialEq> Typed<'a, S> {
    /// What `field` holds for `scope`.
    pub fn of(field: Option<&'a Scoped<S>>, scope: &S) -> Typed<'a, S> {
        match field {
            None => Typed::Nothing,
            Some(key) if key.scope == *scope => Typed::Here(key),
            Some(key) => Typed::Elsewhere(&key.scope),
        }
    }
}

#[cfg(test)]
#[path = "scoped_test.rs"]
mod scoped_test;
