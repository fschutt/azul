use azlin_seams::signing_input;
use azlin_spaces::SPACE_CHAIN_DOMAIN;
use azul_storage::Drive;
use serde::Serialize;

use super::{Body, Chain, ChainOp, Entry};
use crate::{
    keys::SecretKeys,
    util::{b64, hex, now},
};

/// Writes the next entry of `chain` as somebody past every check of the program does: signed by
/// `keys`, at the right number, after the right hash, naming a people log of `people` entries.
pub(crate) fn forge(drive: &dyn Drive, chain: &Chain, keys: &SecretKeys, people: u64, what: ChainOp) -> String {
    forge_at(drive, chain, keys, people, now(), what)
}

/// [`forge`] with a time of its own.
pub(crate) fn forge_at(drive: &dyn Drive, chain: &Chain, keys: &SecretKeys, people: u64, at: u64, what: ChainOp) -> String {
    write(drive, chain, keys, people, at, &hex(chain.end().head.as_bytes()), &what)
}

/// The same with anything as `what`, and with the hash `prev` of the entry before it.
pub(crate) fn write<W: Serialize>(drive: &dyn Drive, chain: &Chain, keys: &SecretKeys, people: u64, at: u64, prev: &str, what: &W) -> String {
    let seq = chain.end().next;
    let body = Body { v: 1, space: hex(chain.space.as_bytes()), seq, prev: prev.to_string(), at, by: hex(keys.id.as_bytes()), people, what };
    let raw = serde_json::to_vec(&body).unwrap();
    let sig = keys.sign_preimage(&signing_input(&SPACE_CHAIN_DOMAIN, &raw)).unwrap();
    let key = Chain::key_of(&chain.space, seq);
    drive.put(&key, &serde_json::to_vec(&Entry { body: b64(&raw), sig: b64(&sig) }).unwrap()).unwrap();
    key
}

impl Chain {
    /// The chain with what lies behind its last entry.
    pub(crate) fn end(&self) -> &Chain {
        self.behind.as_ref().map_or(self, |behind| &behind.log)
    }
}
