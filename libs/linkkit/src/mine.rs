//! "My links": a row of `link_list` with what this device can read of it.
//!
//! The storage knows how often a link was opened and until when it works. It knows neither the title nor the address, so
//! the row alone would be a list of twelve letters. The device opens the rest with the key of the space.

use azlin_content::pack::SealKey;
use azlin_keys::Epoch;
use azlin_wire::{values::Setting, verbs::Link};

use crate::{
    own::Own,
    request::SendBack,
    text::{open_message, open_title},
    LinkUrl, UrlError,
};

/// The keys of a link of the list.
#[derive(Clone, Debug)]
pub enum Keys {
    /// They are here: the link can be copied, and a live folder can get its next list.
    Here(Own),
    /// They are sealed with this key of the space, and the device does not have it yet. It is asked for, and then the row
    /// is read once more.
    NotYet { needs: Epoch },
    /// The storage gives them only to whoever may change the link, and this person may not. The link stands in the list
    /// without its title and without "Copy link".
    NotGiven,
    /// The copy of the keys is not the one of this link. "This link cannot be copied. Make a new one."
    Broken,
}

/// Why there is no address to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoAddress {
    /// See [`Keys::NotYet`].
    #[error("the key of this link is not here yet")]
    NotYet,
    /// See [`Keys::NotGiven`].
    #[error("only somebody who may change this link can copy it")]
    NotGiven,
    /// See [`Keys::Broken`].
    #[error("this link cannot be copied")]
    Broken,
    /// The address of the service.
    #[error(transparent)]
    Base(#[from] UrlError),
}

/// A link of the person, or one that he manages.
#[derive(Clone, Debug)]
pub struct Mine {
    /// What the storage says about it.
    pub row: Link,
    /// Its title, as one line to show.
    pub title: Option<String>,
    /// Its message.
    pub message: Option<String>,
    /// Its keys.
    pub keys: Keys,
}

impl Keys {
    fn read(row: &Link, key_of: impl FnOnce(Epoch) -> Option<SealKey>) -> Keys {
        let Setting::Is(copy) = &row.own else {
            return Keys::NotGiven;
        };
        let Some(needs) = Own::sealed_with(copy) else {
            return Keys::Broken;
        };
        let Some(key) = key_of(needs) else {
            return Keys::NotYet { needs };
        };
        Own::open(copy, &row.space, row.link, &key).map_or(Keys::Broken, Keys::Here)
    }
}

impl Mine {
    /// Reads a row. `key_of` gives the key of the space with a number, or `None` when this device does not have it.
    pub fn read(row: Link, key_of: impl FnOnce(Epoch) -> Option<SealKey>) -> Mine {
        let keys = Keys::read(&row, key_of);
        let opens = match &keys {
            Keys::Here(own) => own.opens().ok(),
            Keys::NotYet { .. } | Keys::NotGiven | Keys::Broken => None,
        };
        let title = match (&opens, &row.options.title) {
            (Some(key), Setting::Is(title)) => open_title(key, title),
            (_, Setting::Is(_) | Setting::Unset) => None,
        };
        let message = match (&opens, &row.options.message) {
            (Some(key), Setting::Is(message)) => open_message(key, message),
            (_, Setting::Is(_) | Setting::Unset) => None,
        };
        Mine {
            row,
            title,
            message,
            keys,
        }
    }

    /// The whole link, to copy it. With a readable name when it has one.
    ///
    /// # Errors
    ///
    /// See [`NoAddress`].
    pub fn address(&self, base: &str) -> Result<LinkUrl, NoAddress> {
        let own = match &self.keys {
            Keys::Here(own) => own,
            Keys::NotYet { .. } => return Err(NoAddress::NotYet),
            Keys::NotGiven => return Err(NoAddress::NotGiven),
            Keys::Broken => return Err(NoAddress::Broken),
        };
        let link = own.address(base, self.row.link)?;
        Ok(match &self.row.options.slug {
            Setting::Is(name) => link.named(name.clone()),
            Setting::Unset => link,
        })
    }

    /// The file request of the link, as a visitor sees it. `None`: the keys of the link are not here, so nobody can tell.
    #[must_use]
    pub fn request(&self) -> Option<SendBack> {
        match &self.keys {
            Keys::Here(own) => Some(SendBack::open(&own.address, &self.row.request)),
            Keys::NotYet { .. } | Keys::NotGiven | Keys::Broken => None,
        }
    }
}

#[cfg(test)]
#[path = "mine_test.rs"]
mod mine_test;
