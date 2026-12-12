//! Identities: who an author id in an op pack is (brief section 4.2, `refs/azlin/identities`).
//!
//! An author of a pack is an identity id, a text. A person who works here is a `user`; a person who
//! was only seen on a forge is `imported` (`import:<host>:<numeric id>`); an automation is a `bot`.
//! An imported identity holds a login, the forge's numeric id and a display name, NEVER an email
//! address: the forge's page for a person is public, a mailbox is not ours to copy.
//!
//! The ref `refs/azlin/identities` is a set of immutable records (see [`crate::records`]) in the
//! folder `i/`. A person who changes their display name is a NEW record; the reader takes the
//! newest by the time inside the record (ties by content id), so every device reads the same.
//!
//! Claiming an imported identity (a person says "that was me") and a maintainer's ratification are
//! later records of other folders; this module reads and writes only the identities themselves.

use std::collections::BTreeMap;

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};

use crate::drain::Person;
use crate::limits::{cap_text, MAX_HOST_LEN, MAX_KEY_ID_LEN, MAX_LOGIN_LEN, MAX_TITLE_LEN};
use crate::ops::{OpsError, PackHasher, FORMAT};
use crate::store::{AppendReport, ShardRepo, ShardStore, Skipped, StoreError, IDENTITIES_REF};

/// The folder of the records.
pub const IDENTITIES_DIR: &str = "i";

/// What kind of identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IdentityKind {
    /// A person who works in this repository.
    User,
    /// A person seen on a forge; holds login, numeric id and display name only.
    Imported,
    /// An automation.
    Bot,
}

impl IdentityKind {
    fn code(self) -> u64 {
        match self {
            IdentityKind::User => 1,
            IdentityKind::Imported => 2,
            IdentityKind::Bot => 3,
        }
    }

    fn from_code(code: u64) -> Result<Self, OpsError> {
        match code {
            1 => Ok(IdentityKind::User),
            2 => Ok(IdentityKind::Imported),
            3 => Ok(IdentityKind::Bot),
            _ => Err(OpsError::BadCode {
                what: "identity kind",
                code,
            }),
        }
    }
}

/// One version of an identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The id packs name (`import:github.com:42`).
    pub id: String,
    pub kind: IdentityKind,
    /// The forge, for an imported identity; empty otherwise.
    pub host: String,
    pub login: String,
    pub name: Option<String>,
    /// When this version was written (an import uses the forge's time, so it is deterministic).
    pub at_ms: u64,
}

impl Identity {
    /// The identity of a person the drain saw on `host`.
    #[must_use]
    pub fn from_person(person: &Person, host: &str, at_ms: u64) -> Identity {
        Identity {
            id: person.id.clone(),
            kind: if person.bot {
                IdentityKind::Bot
            } else {
                IdentityKind::Imported
            },
            host: host.to_string(),
            login: person.login.clone(),
            name: person.name.clone(),
            at_ms,
        }
    }

    /// This identity with every text cut to its bound; what was cut is said.
    #[must_use]
    pub fn capped(mut self) -> (Identity, bool) {
        let before = (
            self.id.len(),
            self.host.len(),
            self.login.len(),
            self.name.as_ref().map_or(0, String::len),
        );
        self.id = cap_text(&self.id, MAX_KEY_ID_LEN).0;
        self.host = cap_text(&self.host, MAX_HOST_LEN).0;
        self.login = cap_text(&self.login, MAX_LOGIN_LEN).0;
        self.name = self.name.map(|n| cap_text(&n, MAX_TITLE_LEN).0);
        let after = (
            self.id.len(),
            self.host.len(),
            self.login.len(),
            self.name.as_ref().map_or(0, String::len),
        );
        (self, before != after)
    }

    /// The canonical bytes of this version.
    ///
    /// # Errors
    ///
    /// The codec's refusal.
    pub fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        let mut m = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Text(self.id.clone()))
            .put(3, Value::Uint(self.kind.code()))
            .put(4, Value::Text(self.host.clone()))
            .put(5, Value::Text(self.login.clone()))
            .put(7, Value::Uint(self.at_ms));
        if let Some(name) = &self.name {
            m = m.put(6, Value::Text(name.clone()));
        }
        Ok(encode(&m.build()?, &Limits::OBJECT)?)
    }

    /// A version from the bytes of its record.
    ///
    /// # Errors
    ///
    /// The codec's refusal or a wrong shape.
    pub fn from_bytes(bytes: &[u8]) -> Result<Identity, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let mut m = IntMap::new(&value)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let id = m.req_text(2)?.to_string();
        let kind = IdentityKind::from_code(m.req_u64(3)?)?;
        let host = m.req_text(4)?.to_string();
        let login = m.req_text(5)?.to_string();
        let name = m.opt_text(6)?.map(str::to_string);
        let at_ms = m.req_u64(7)?;
        m.finish()?;
        Ok(Identity {
            id,
            kind,
            host,
            login,
            name,
            at_ms,
        })
    }
}

/// The identities of a repository, the newest version of each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityBook {
    pub people: BTreeMap<String, Identity>,
    /// Records of an older version of someone who has a newer one.
    pub older_versions: usize,
    pub skipped: Vec<Skipped>,
    pub unverified: usize,
}

impl IdentityBook {
    /// The identity with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Identity> {
        self.people.get(id)
    }

    /// What to show for an author id: the display name, else the login, else the id itself.
    #[must_use]
    pub fn label(&self, id: &str) -> String {
        match self.people.get(id) {
            Some(p) => p
                .name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| p.login.clone()),
            None => id.to_string(),
        }
    }
}

impl<R: ShardRepo> ShardStore<R> {
    /// Writes identities (one record each). A version that is already there is not written again.
    /// Returns how many were written and whether a text was cut to its bound.
    ///
    /// # Errors
    ///
    /// What [`ShardStore::add_records`] says.
    pub fn save_identities(
        &mut self,
        people: &[Identity],
        hasher: &dyn PackHasher,
    ) -> Result<(AppendReport, bool), StoreError> {
        let mut cut = false;
        let mut records = Vec::with_capacity(people.len());
        for person in people {
            let (person, was_cut) = person.clone().capped();
            cut |= was_cut;
            records.push(person.to_bytes()?);
        }
        let report = self.add_records(IDENTITIES_REF, IDENTITIES_DIR, &records, hasher)?;
        Ok((report, cut))
    }

    /// The identities of this clone's copy of the ref.
    ///
    /// # Errors
    ///
    /// What the repository says.
    pub fn identities(&self, hasher: &dyn PackHasher) -> Result<IdentityBook, StoreError> {
        let read = self.read_records(IDENTITIES_REF, IDENTITIES_DIR, hasher)?;
        let mut book = IdentityBook {
            skipped: read.skipped,
            unverified: read.unverified,
            ..IdentityBook::default()
        };
        // The records come ordered by content id; the newest time wins, a tie goes to the later id.
        for (id, bytes) in read.records {
            match Identity::from_bytes(&bytes) {
                Ok(person) => match book.people.get(&person.id) {
                    Some(have) if have.at_ms > person.at_ms => book.older_versions += 1,
                    Some(_) => {
                        book.older_versions += 1;
                        book.people.insert(person.id.clone(), person);
                    }
                    None => {
                        book.people.insert(person.id.clone(), person);
                    }
                },
                Err(e) => book.skipped.push(Skipped {
                    path: crate::records::record_path(IDENTITIES_DIR, &id),
                    code: e.code(),
                }),
            }
        }
        Ok(book)
    }
}

#[cfg(test)]
#[path = "identities_test.rs"]
mod identities_test;
