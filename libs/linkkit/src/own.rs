//! What whoever manages a link keeps of it: its keys, sealed with the key of the space.
//!
//! The key of a link stands in its address and nowhere else, and the storage never sees it. Without this copy nobody could
//! copy the link again on another computer, read its title in "My links", or write the next list of a live folder. The
//! storage keeps the copy beside the link and gives it back with `link_list`.
//!
//! ```text
//! the number of the key of the space (4, the highest byte first) | nonce (24) | sealed:
//!     which keys follow (1): 1 the password, 2 the people, 3 both
//!     the key of the address (32)
//!     the key that comes out of the password (32)
//!     the key that is sealed to the named people (32)
//! bound to  "azlin-link-own-v1" | the space (16) | that number (4) | the id of the link (8)
//! ```
//!
//! The password itself is not in it. Whoever has the key of the space can read what the link shows, so he learns nothing
//! more here. A copy of another link does not open, because the id is bound to it.

use azlin_content::pack::{SealKey, SealedPack};
use azlin_keys::{Entropy, Epoch, SpaceId};
use azlin_links::PublicLinkId;
use azlin_wire::values::SealedLinkKey;
use azul_crypto::kdf::Context;
use zeroize::Zeroizing;

use crate::{
    list::{NotMade, NotRead, SharedList},
    open_key,
    sealed::{open, seal, NotSealed},
    LinkUrl, UrlError,
};

const OWN: Context = Context("azlin-linkkit own copy of the keys v1");
/// What the copy is bound to, before the space.
const BOUND: &[u8] = b"azlin-link-own-v1";
const NUMBER: usize = 4;
const KEY: usize = 32;
const HAS_PASSWORD: u8 = 1;
const HAS_PEOPLE: u8 = 2;

type Key = Zeroizing<[u8; KEY]>;

/// The keys of a link.
#[derive(Clone)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct Own {
    /// The one in the address.
    pub(crate) address: Key,
    /// The one that comes out of the password, when the link has one.
    pub(crate) password: Option<Key>,
    /// The one that is sealed to the named people, when the link is for some.
    pub(crate) people: Option<Key>,
}

/// Not the keys: only which there are.
impl core::fmt::Debug for Own {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Own")
            .field("password", &self.password.is_some())
            .field("people", &self.people.is_some())
            .finish_non_exhaustive()
    }
}

fn bound(space: &SpaceId, number: Epoch, link: PublicLinkId) -> Vec<u8> {
    let number = number.get().to_be_bytes();
    [BOUND, space.as_bytes(), &number, link.as_bytes()].concat()
}

impl Own {
    /// The copy for `LinkParts::own`, sealed with the newest key of the space.
    pub(crate) fn seal(
        &self,
        space: &SpaceId,
        link: PublicLinkId,
        key: &SealKey,
        entropy: &mut dyn Entropy,
    ) -> Result<SealedLinkKey, NotSealed> {
        let which = [
            (HAS_PASSWORD, self.password.as_ref()),
            (HAS_PEOPLE, self.people.as_ref()),
        ];
        let mut plain = Zeroizing::new(Vec::with_capacity(1 + 3 * KEY));
        plain.push(
            which
                .iter()
                .filter(|(_, key)| key.is_some())
                .map(|(bit, _)| bit)
                .sum(),
        );
        plain.extend_from_slice(self.address.as_slice());
        for key in which.into_iter().filter_map(|(_, key)| key) {
            plain.extend_from_slice(key.as_slice());
        }
        let mut copy = key.epoch.get().to_be_bytes().to_vec();
        let bound = bound(space, key.epoch, link);
        copy.extend(seal(&OWN, key.key.expose(), &bound, &plain, entropy)?);
        SealedLinkKey::new(copy).ok_or(NotSealed)
    }

    /// Which key of the space opens the copy. `None`: it is no such copy.
    #[must_use]
    pub fn sealed_with(copy: &SealedLinkKey) -> Option<Epoch> {
        let number = copy.as_bytes().first_chunk::<NUMBER>()?;
        Epoch::new(u32::from_be_bytes(*number))
    }

    /// Opens the copy of the link `link`. `None`: it is not the one of this link, or it was sealed with another key.
    #[must_use]
    pub fn open(
        copy: &SealedLinkKey,
        space: &SpaceId,
        link: PublicLinkId,
        key: &SealKey,
    ) -> Option<Own> {
        if Own::sealed_with(copy)? != key.epoch {
            return None;
        }
        let sealed = copy.as_bytes().get(NUMBER..)?;
        let bound = bound(space, key.epoch, link);
        let plain = open(&OWN, key.key.expose(), &bound, sealed)?;
        let (which, mut keys) = plain.split_first()?;
        let mut take = || -> Option<Key> {
            let (key, rest) = keys.split_first_chunk::<KEY>()?;
            keys = rest;
            Some(Zeroizing::new(*key))
        };
        let address = take()?;
        let (password, people) = match *which {
            0 => (None, None),
            HAS_PASSWORD => (Some(take()?), None),
            HAS_PEOPLE => (None, Some(take()?)),
            3 => (Some(take()?), Some(take()?)),
            _ => return None,
        };
        keys.is_empty().then_some(Own {
            address,
            password,
            people,
        })
    }

    /// The link itself, of the service `base`: what "Copy link" copies.
    ///
    /// # Errors
    ///
    /// [`UrlError::BadBase`].
    pub fn address(&self, base: &str, link: PublicLinkId) -> Result<LinkUrl, UrlError> {
        LinkUrl::new(base, link, *self.address)
    }

    /// The key for the named people. Each of them gets it in an envelope of his own (`LinkWrap`). `None` for a link that
    /// the address alone opens, with or without a password.
    #[must_use]
    pub fn for_people(&self) -> Option<&[u8; KEY]> {
        self.people.as_deref()
    }

    /// What opens the list and the texts.
    pub(crate) fn opens(&self) -> Result<Key, NotSealed> {
        let (password, people) = (self.password.as_deref(), self.people.as_deref());
        open_key(&self.address, password, people).map_err(|_| NotSealed)
    }

    /// The sealed list of what the link shows, for the storage: the first one, and each new one of a live folder.
    ///
    /// # Errors
    ///
    /// See [`NotMade`].
    pub fn seal_list(
        &self,
        list: &SharedList,
        entropy: &mut dyn Entropy,
    ) -> Result<SealedPack, NotMade> {
        let key = self.opens().map_err(|NotSealed| NotMade::Crypto)?;
        list.seal(&key, entropy)
    }

    /// Opens the list again, for a link that gets another address while its files stay.
    ///
    /// # Errors
    ///
    /// See [`NotRead`].
    pub fn open_list(&self, sealed: &[u8], space: &SpaceId) -> Result<SharedList, NotRead> {
        let key = self.opens().map_err(|NotSealed| NotRead::Closed)?;
        SharedList::open(sealed, space, &key)
    }
}

#[cfg(test)]
#[path = "own_test.rs"]
mod own_test;
