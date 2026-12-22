//! The public keys of the contacts, and what the person decided about them.
//!
//! - The first key of a contact is taken (trust on first use) and stays until the person says otherwise.
//! - Another key for the same address is never used by itself. It is kept beside the first as `changed`,
//!   the window shows it, and the person takes it or keeps the old one. A key that was turned
//!   down is not offered again.
//! - A newer copy of the same key (a new expiry time, a revocation) replaces the old copy.
//! - `verified` means that the person compared the fingerprint. It belongs to one key: a taken new key
//!   starts without it.
//!
//! Nothing in the book is secret. A program that can write the file can put a key into it, as it can
//! into the address book.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    address,
    autocrypt::{Header, Peer},
    engine::{Cert, Certs, Engine, Fingerprint, KeyId, Validity},
    error::{cap, Error},
    limits::Limits,
};

/// Where a key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// An `Autocrypt` field of a message.
    Autocrypt,
    /// An `Autocrypt-Gossip` field: somebody else says that this is the key. It is only taken where there is
    /// none, and never counts as a change.
    Gossip,
    /// The directory of the domain.
    Wkd,
    /// A file, or a key attached to a message, that the person took.
    Import,
}

/// A key as the book keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub cert: Cert,
    pub source: Source,
    /// When it was first seen, seconds since 1970.
    pub since: i64,
    /// When the person compared the fingerprint.
    pub verified: Option<i64>,
}

/// One contact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contact {
    pub key: Option<Held>,
    /// Another key that waits for the person.
    pub changed: Option<Held>,
    /// Keys the person turned down.
    pub refused: Vec<Fingerprint>,
    pub autocrypt: Peer,
    /// The line of a key that this AzMail cannot read: it stays in the file, and another key waits for the person as if the
    /// first were there.
    unread: Option<HeldFile>,
}

/// What became of a key that was offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// The first key of the contact: it is used from now on.
    First,
    /// The key the contact has, with something new in it.
    Updated,
    /// Nothing new.
    Known,
    /// Another key: it waits for the person.
    Changed,
    /// The person turned it down before, or a gossiped key met a contact who has one.
    Ignored,
}

/// Whether a message to an address can be encrypted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// With this key.
    Use {
        cert: Cert,
        verified: bool,
    },
    /// Another key waits: the person decides first ([`KeyBook::take_changed`], [`KeyBook::keep_old`]).
    Ask {
        changed: Cert,
    },
    Missing,
    /// The key there is expired at this time.
    Expired(i64),
    Revoked,
}

/// The book.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyBook {
    contacts: BTreeMap<String, Contact>,
}

/// How many turned-down keys are remembered for a contact.
const REFUSED_MAX: usize = 16;

impl KeyBook {
    /// The contact with this address.
    #[must_use]
    pub fn contact(&self, address: &str) -> Option<&Contact> {
        self.contacts.get(&address::normal(address)?)
    }

    /// Every contact with its address, in order.
    pub fn contacts(&self) -> impl Iterator<Item = (&str, &Contact)> {
        self.contacts.iter().map(|(address, contact)| (address.as_str(), contact))
    }

    fn entry(&mut self, address: &str, limits: &Limits) -> Result<&mut Contact, Error> {
        let address = address::normal(address).ok_or(Error::Refused("address"))?;
        if !self.contacts.contains_key(&address) {
            cap("contacts", self.contacts.len() + 1, limits.contacts)?;
        }
        Ok(self.contacts.entry(address).or_default())
    }

    /// Offers a key for an address. `cert` must have the address in its user IDs.
    ///
    /// # Errors
    ///
    /// `Refused` for a key without the address or one that cannot encrypt; the engine's.
    pub fn offer(&mut self, address: &str, cert: &Cert, source: Source, now: i64, engine: &dyn Engine, limits: &Limits) -> Result<Offer, Error> {
        if !cert.has_address(address) {
            return Err(Error::Refused("user-id"));
        }
        cap("cert", cert.data.len(), limits.cert)?;
        let known = self.contact(address).and_then(|c| c.key.as_ref()).is_some_and(|held| held.cert.fingerprint == cert.fingerprint);
        // A copy of a known key counts even when it is of no use any more: that is how a revocation arrives.
        if !known && cert.for_encryption(now) != Validity::Valid {
            return Err(Error::Refused("key-not-usable"));
        }
        let contact = self.entry(address, limits)?;
        let fresh = || Held { cert: cert.clone(), source, since: now, verified: None };
        for held in [contact.key.as_mut(), contact.changed.as_mut()].into_iter().flatten() {
            if held.cert.fingerprint == cert.fingerprint {
                let merged = engine.merge(&held.cert, cert, limits)?;
                cap("cert", merged.data.len(), limits.cert)?;
                let news = merged != held.cert;
                held.cert = merged;
                return Ok(if news { Offer::Updated } else { Offer::Known });
            }
        }
        if contact.refused.contains(&cert.fingerprint) && source != Source::Import {
            return Ok(Offer::Ignored);
        }
        match (&contact.key, source) {
            (None, _) => {
                let is_same = contact.unread.as_ref().is_none_or(|line| Fingerprint::parse(&line.fingerprint).as_ref() == Some(&cert.fingerprint));
                if !is_same {
                    if source == Source::Gossip {
                        return Ok(Offer::Ignored);
                    }
                    contact.changed = Some(fresh());
                    return Ok(Offer::Changed);
                }
                contact.unread = None;
                contact.key = Some(fresh());
                Ok(Offer::First)
            }
            (Some(_), Source::Gossip) => Ok(Offer::Ignored),
            (Some(_), _) => {
                contact.changed = Some(fresh());
                Ok(Offer::Changed)
            }
        }
    }

    /// Takes note of a received message: its sender, its date and its valid `Autocrypt` field
    /// ([`crate::autocrypt::of_message`]). `None` when there was nothing to take.
    ///
    /// `from` is the sender the window shows. A field for another address is not taken: programs can read two different
    /// senders in one header, and nobody would see whose key was learnt. The caller leaves out spam, and its own mail.
    ///
    /// # Errors
    ///
    /// As [`KeyBook::offer`].
    pub fn saw_message(
        &mut self,
        from: &str,
        sent: i64,
        header: Option<&Header>,
        now: i64,
        engine: &dyn Engine,
        limits: &Limits,
    ) -> Result<Option<Offer>, Error> {
        let header = header.filter(|header| address::same(&header.address, from));
        // A contact who never had a key gets no line in the book for every mail.
        if header.is_none() && self.contact(from).is_none() {
            return Ok(None);
        }
        let Some(header) = header else {
            self.entry(from, limits)?.autocrypt.saw(sent, now, None);
            return Ok(None);
        };
        let certs = engine.public_keys(&header.key, limits)?;
        let cert = certs.into_iter().find(|cert| cert.has_address(&header.address)).ok_or(Error::Refused("user-id"))?;
        let cert = engine.only_address(&cert, &header.address, limits)?;
        let mut peer = self.contact(&header.address).map(|c| c.autocrypt.clone()).unwrap_or_default();
        if !peer.saw(sent, now, Some(header)) {
            return Ok(None);
        }
        let offer = self.offer(&header.address, &cert, Source::Autocrypt, now, engine, limits)?;
        self.entry(&header.address, limits)?.autocrypt = peer;
        Ok(Some(offer))
    }

    /// The changed key `seen` that waits at a contact, taken out. Nothing when another one waits by now.
    fn waiting(&mut self, address: &str, seen: &Fingerprint) -> Option<(&mut Contact, Held)> {
        let contact = self.contacts.get_mut(&address::normal(address)?)?;
        let new = contact.changed.take_if(|held| held.cert.fingerprint == *seen)?;
        Some((contact, new))
    }

    /// The person takes the changed key `seen`; the old one is turned down.
    pub fn take_changed(&mut self, address: &str, seen: &Fingerprint) -> bool {
        let Some((contact, new)) = self.waiting(address, seen) else {
            return false;
        };
        contact.unread = None;
        contact.refused.retain(|f| *f != new.cert.fingerprint);
        if let Some(old) = contact.key.replace(new) {
            refuse(contact, old.cert.fingerprint);
        }
        true
    }

    /// The person keeps the old key; the changed one, `seen`, is turned down.
    pub fn keep_old(&mut self, address: &str, seen: &Fingerprint) -> bool {
        let Some((contact, new)) = self.waiting(address, seen) else {
            return false;
        };
        refuse(contact, new.cert.fingerprint);
        true
    }

    /// The person compared the fingerprint `seen` of the contact's key. Nothing happens when the contact has
    /// another key by now.
    pub fn verify(&mut self, address: &str, seen: &Fingerprint, now: i64) -> bool {
        let held = address::normal(address).and_then(|a| self.contacts.get_mut(&a)).and_then(|c| c.key.as_mut());
        match held {
            Some(held) if held.cert.fingerprint == *seen => {
                held.verified = Some(now);
                true
            }
            _ => false,
        }
    }

    /// Takes the mark of [`KeyBook::verify`] off.
    pub fn unverify(&mut self, address: &str) {
        if let Some(held) = address::normal(address).and_then(|a| self.contacts.get_mut(&a)).and_then(|c| c.key.as_mut()) {
            held.verified = None;
        }
    }

    /// Removes the contact with its keys. A later message starts from the beginning.
    pub fn remove(&mut self, address: &str) -> bool {
        address::normal(address).is_some_and(|a| self.contacts.remove(&a).is_some())
    }

    /// Whether and how a message to `address` can be encrypted now.
    #[must_use]
    pub fn choose(&self, address: &str, now: i64) -> Choice {
        let Some(contact) = self.contact(address) else {
            return Choice::Missing;
        };
        if let Some(changed) = contact.changed.as_ref().filter(|held| held.cert.for_encryption(now) == Validity::Valid) {
            return Choice::Ask { changed: changed.cert.clone() };
        }
        let Some(held) = &contact.key else {
            return Choice::Missing;
        };
        match held.cert.for_encryption(now) {
            Validity::Valid => Choice::Use { cert: held.cert.clone(), verified: held.verified.is_some() },
            Validity::Expired(at) => Choice::Expired(at),
            Validity::Revoked => Choice::Revoked,
            Validity::NotForThis => Choice::Missing,
        }
    }

    /// The book as a file.
    ///
    /// # Errors
    ///
    /// `TooLarge` above the cap; the old file stays then.
    pub fn to_json(&self, limits: &Limits) -> Result<Vec<u8>, Error> {
        let file = BookFile {
            format: FORMAT.to_string(),
            version: VERSION,
            contacts: self
                .contacts
                .iter()
                .map(|(address, c)| ContactFile {
                    address: address.clone(),
                    key: c.key.as_ref().map(HeldFile::of).or_else(|| c.unread.clone()),
                    changed: c.changed.as_ref().map(HeldFile::of),
                    refused: c.refused.iter().map(Fingerprint::hex).collect(),
                    autocrypt: c.autocrypt.clone(),
                })
                .collect(),
        };
        let json = serde_json::to_vec_pretty(&file).map_err(|_| Error::Malformed("key-book"))?;
        cap("key-book", json.len(), limits.key_book)?;
        Ok(json)
    }

    /// Reads the file. A key that the engine does not read any more is of no use and counted; its line stays.
    ///
    /// # Errors
    ///
    /// `Malformed` for a file that is not this format, `Refused("key-book-version")` for one of a newer
    /// AzMail. The caller must not write over the file then: it holds the person's decisions.
    pub fn from_json(bytes: &[u8], engine: &dyn Engine, limits: &Limits) -> Result<(KeyBook, usize), Error> {
        cap("key-book", bytes.len(), limits.key_book)?;
        let version: VersionFile = serde_json::from_slice(bytes).map_err(|_| Error::Malformed("key-book"))?;
        if version.format != FORMAT {
            return Err(Error::Malformed("key-book"));
        }
        if version.version > VERSION {
            return Err(Error::Refused("key-book-version"));
        }
        let file: BookFile = serde_json::from_slice(bytes).map_err(|_| Error::Malformed("key-book"))?;
        cap("contacts", file.contacts.len(), limits.contacts)?;
        let mut lost = 0usize;
        let mut read = |held: &Option<HeldFile>| {
            let read = held.as_ref().and_then(|h| h.read(engine, limits));
            lost += usize::from(held.is_some() && read.is_none());
            read
        };
        let mut contacts = BTreeMap::new();
        for c in file.contacts {
            let Some(address) = address::normal(&c.address) else {
                continue;
            };
            let key = read(&c.key);
            let contact = Contact {
                changed: read(&c.changed),
                unread: c.key.filter(|_| key.is_none()),
                key,
                refused: c.refused.iter().filter_map(|f| Fingerprint::parse(f)).take(REFUSED_MAX).collect(),
                autocrypt: c.autocrypt,
            };
            contacts.insert(address, contact);
        }
        Ok((KeyBook { contacts }, lost))
    }
}

fn refuse(contact: &mut Contact, fingerprint: Fingerprint) {
    contact.refused.retain(|f| *f != fingerprint);
    if contact.refused.len() >= REFUSED_MAX {
        contact.refused.remove(0);
    }
    contact.refused.push(fingerprint);
}

/// The keys a signature is checked with: the ones in use and the ones that wait, so the window can say
/// "Key changed" and not "Unknown key".
impl Certs for KeyBook {
    fn with_id(&self, id: KeyId) -> Vec<Cert> {
        let mut found: Vec<Cert> = Vec::new();
        for held in self.contacts.values().flat_map(|c| c.key.iter().chain(&c.changed)).filter(|held| held.cert.has_id(id)) {
            if found.len() < Limits::default().same_id && found.iter().all(|cert| cert.fingerprint != held.cert.fingerprint) {
                found.push(held.cert.clone());
            }
        }
        found
    }

    fn is_of(&self, cert: &Cert, address: &str) -> bool {
        let held = |contact: &Contact| contact.key.iter().chain(&contact.changed).any(|held| held.cert.fingerprint == cert.fingerprint);
        cert.has_address(address) || self.contact(address).is_some_and(held)
    }
}

const FORMAT: &str = "azmail.keys";
const VERSION: u64 = 1;

#[derive(Deserialize)]
struct VersionFile {
    format: String,
    version: u64,
}

#[derive(Serialize, Deserialize)]
struct BookFile {
    format: String,
    version: u64,
    contacts: Vec<ContactFile>,
}

#[derive(Serialize, Deserialize)]
struct ContactFile {
    address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<HeldFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    changed: Option<HeldFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refused: Vec<String>,
    #[serde(default)]
    autocrypt: Peer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct HeldFile {
    /// For a person who reads the file; the key itself says it again.
    fingerprint: String,
    source: Source,
    since: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verified: Option<i64>,
    key: String,
}

impl HeldFile {
    fn of(held: &Held) -> HeldFile {
        HeldFile {
            fingerprint: held.cert.fingerprint.hex(),
            source: held.source,
            since: held.since,
            verified: held.verified,
            key: STANDARD.encode(&held.cert.data),
        }
    }

    /// The key, when it reads and is the one the line names: `verified` belongs to that fingerprint.
    fn read(&self, engine: &dyn Engine, limits: &Limits) -> Option<Held> {
        let data = STANDARD.decode(&self.key).ok()?;
        let cert = engine.public_keys(&data, limits).ok()?.into_iter().next()?;
        let named = Fingerprint::parse(&self.fingerprint)?;
        (cert.fingerprint == named).then_some(Held { cert, source: self.source, since: self.since, verified: self.verified })
    }
}

#[cfg(test)]
#[path = "keybook_test.rs"]
mod keybook_test;
