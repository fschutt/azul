//! What it means when a key is gone.
//!
//! A program that makes keys has one enum of all of them, and a `match` without `_` that gives the [`Loss`] of each. The code that makes the second
//! copies and the code that tells a person which copy is missing read that same enum. So a new kind of key does not compile until somebody has said
//! what its loss means, and no list of its own can forget it:
//!
//! ```
//! use azul_crypto::key_loss::Loss;
//!
//! enum Kept {
//!     /// Opens the server of the person.
//!     Login,
//!     /// The access to the DNS of the domain, from the page of the provider.
//!     Token,
//! }
//!
//! impl Kept {
//!     fn loss(&self) -> Loss {
//!         match self {
//!             Kept::Login => Loss::Final,
//!             Kept::Token => Loss::Renewable,
//!         }
//!     }
//! }
//! assert_ne!(Kept::Login.loss(), Kept::Token.loss());
//! ```

/// Whether the loss of a key can be made good.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Loss {
    /// What the key opened stays closed, or nobody takes what a new key signs: without a second copy it is gone. Example: the only SSH key of a server.
    Final,
    /// A person can make a new one and let it in from elsewhere. Example: a token, on the page of the provider that gave the first one.
    Renewable,
}
