use azul_storage::Drive;

use super::{key_of, sign_entry, Body, People, PeopleOp};
use crate::{keys::SecretKeys, util::hex};

/// Writes the next entry as a device whose clock says `at`.
pub(crate) fn append_at(drive: &dyn Drive, people: &People, keys: &SecretKeys, at: u64, what: PeopleOp) {
    let body = Body { v: 1, seq: people.next, prev: hex(people.head.as_bytes()), at, by: hex(keys.id.as_bytes()), what };
    drive.put(&key_of(people.next), &sign_entry(&body, keys, None).unwrap()).unwrap();
}
