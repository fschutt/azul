use azul_storage::Drive;
use serde::Serialize;

use super::{key_of, sign_entry, Body, People, PeopleOp};
use crate::{keys::SecretKeys, places::Places as _, util::hex};

/// Writes the next entry as a device whose clock says `at`.
pub(crate) fn append_at(drive: &dyn Drive, people: &People, keys: &SecretKeys, at: u64, what: PeopleOp) {
    write(drive, people, keys, 1, at, &hex(people.end().head.as_bytes()), &what);
}

/// Writes the next entry, whatever it says, with the hash `prev` of the one before it.
pub(crate) fn write<W: Serialize>(drive: &dyn Drive, people: &People, keys: &SecretKeys, v: u32, at: u64, prev: &str, what: &W) -> String {
    let seq = people.end().next;
    let body = Body { v, seq, prev: prev.to_string(), at, by: hex(keys.id.as_bytes()), what };
    drive.put(&key_of(seq), &sign_entry(&body, keys, None).unwrap()).unwrap();
    people.key(seq)
}

impl People {
    /// The log with what lies behind its last entry.
    pub(crate) fn end(&self) -> &People {
        self.behind.as_ref().map_or(self, |behind| &behind.log)
    }
}
