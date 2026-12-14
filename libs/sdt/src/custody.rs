//! Where the owner's keys are kept. The keys are the secret of every page of the owner: the key that
//! signs a build and the key that opens it again. They are one small text ([`OwnerKeys::to_text`]),
//! versioned by its first line and by its suite number, and an app keeps that text on a shelf of its
//! own choosing: the system keyring behind the gate of the app, or, where the system has none, a file.
//!
//! This module is what AzDrive and the azproxy command line share. It knows no keyring and no file: the
//! app hands in a [`KeyShelf`], and the module reads the keys from it, or makes them once and puts them
//! there. It asks the shelf nothing until a function here is called, so the start of an app that holds
//! a shelf asks the system for nothing.
//!
//! The text is read back after it is put, and a shelf that does not return what was put is an error
//! (the keys are not lost silently). Two programs that make the keys at the same moment hold the shelf
//! ([`KeyShelf::hold`]) and the second one finds the keys of the first.

use std::{any::Any, fmt};

use azul_crypto::rng::Rng;
pub use zeroize::Zeroizing;

use crate::{error::SdtError, keys::OwnerKeys, suite::Suite};

/// The keyring service the owner's keys live in. The same for every program that reads them.
pub const OWNER_SERVICE: &str = "io.azlin.azproxy";
/// The name of the entry that holds the text of the owner's keys.
pub const OWNER_ITEM: &str = "owner-key";

/// Why a shelf could not answer. It is what a keyring says, in the words of this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShelfError {
    /// The gate of the app is closed: nothing was asked of the system.
    Deferred,
    /// The person refused the system's prompt.
    Denied,
    /// This system has no keyring (none installed, none running).
    Unavailable,
    /// The shelf failed. The sentence holds no secret.
    Failed(String),
}

impl fmt::Display for ShelfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShelfError::Deferred => f.write_str("the keyring is not open yet: nothing was asked of it"),
            ShelfError::Denied => f.write_str("the keyring was not opened: the prompt was declined"),
            ShelfError::Unavailable => f.write_str("this system has no keyring"),
            ShelfError::Failed(why) => write!(f, "the keyring failed: {why}"),
        }
    }
}

/// One place that holds the text of the owner's keys.
pub trait KeyShelf {
    /// The text on the shelf, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// What the shelf says when it cannot be read.
    fn get(&self) -> Result<Option<Zeroizing<String>>, ShelfError>;

    /// Puts `text` on the shelf and replaces what was there.
    ///
    /// # Errors
    ///
    /// What the shelf says when it does not take the text.
    fn put(&self, text: &str) -> Result<(), ShelfError>;

    /// Holds the shelf while a caller reads it, decides and writes it back. Dropped, the hold ends.
    /// The default holds nothing: a shelf shared by several programs holds it among them.
    ///
    /// # Errors
    ///
    /// When another program keeps the shelf for too long.
    fn hold(&self) -> Result<Box<dyn Any>, ShelfError> {
        Ok(Box::new(()))
    }
}

/// Why the keys could not be had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Custody {
    /// There are no keys on the shelf and the caller did not ask for them to be made.
    Missing,
    /// The shelf could not answer.
    Shelf(ShelfError),
    /// What is on the shelf is no owner's key file (the sentence names the line, not a value).
    Damaged(SdtError),
    /// The random source did not answer.
    Entropy(SdtError),
    /// The shelf took the text and did not return it: the keys that were made are not kept.
    NotKept,
}

impl fmt::Display for Custody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Custody::Missing => f.write_str("there are no owner keys on this computer yet: they are made when the first page is packaged"),
            Custody::Shelf(error) => write!(f, "{error}"),
            Custody::Damaged(error) => write!(f, "the owner keys on the shelf are damaged: {}", error.detail),
            Custody::Entropy(error) => write!(f, "the random source did not answer: {}", error.detail),
            Custody::NotKept => f.write_str("the keyring took the owner keys and did not give them back, so they were not kept"),
        }
    }
}

impl std::error::Error for Custody {}

fn read(shelf: &dyn KeyShelf) -> Result<Option<OwnerKeys>, Custody> {
    match shelf.get().map_err(Custody::Shelf)? {
        None => Ok(None),
        Some(text) => OwnerKeys::from_text(&text).map(Some).map_err(Custody::Damaged),
    }
}

/// The owner's keys from `shelf`. With `create` they are made, under the newest suite, when there are
/// none, and put on the shelf.
///
/// # Errors
///
/// [`Custody::Missing`] when there are none and `create` is false, the other variants when the shelf
/// does not answer, holds something that is no key file, or does not keep what is put on it.
pub fn owner_keys(shelf: &dyn KeyShelf, create: bool, rng: &mut dyn Rng) -> Result<OwnerKeys, Custody> {
    if let Some(keys) = read(shelf)? {
        return Ok(keys);
    }
    if !create {
        return Err(Custody::Missing);
    }
    let _held = shelf.hold().map_err(Custody::Shelf)?;
    // Another program may have made them while this one waited for the hold.
    if let Some(keys) = read(shelf)? {
        return Ok(keys);
    }
    let keys = OwnerKeys::generate(Suite::DEFAULT, rng).map_err(Custody::Entropy)?;
    keep(shelf, &keys)?;
    Ok(keys)
}

/// Puts `keys` on the shelf and reads them back.
///
/// # Errors
///
/// [`Custody::Shelf`] when the shelf does not take them, [`Custody::NotKept`] when it returns something else.
pub fn keep(shelf: &dyn KeyShelf, keys: &OwnerKeys) -> Result<(), Custody> {
    let text = keys.to_text();
    shelf.put(&text).map_err(Custody::Shelf)?;
    match shelf.get().map_err(Custody::Shelf)? {
        Some(back) if *back == *text => Ok(()),
        _ => Err(Custody::NotKept),
    }
}

#[cfg(test)]
#[path = "custody_test.rs"]
mod tests;
