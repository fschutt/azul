//! The members of a network: the list its owner signed, as azci makes it
//! (`libs/azci/src/mesh/net/devices.rs`). The account is the short id of the network, a hash of the
//! owner's keys, so a list proves by itself which account it is for.

use azlin_contract::credits::{DevicesRequest, DEVICES_DOMAIN};
use azul_crypto::hash::{hash_role, HashRole};
use serde::Deserialize;

use super::{hex, request::{is_device_id, signed_by, MAX_KEYS_BYTES, MAX_SIG_BYTES}, unhex};

/// The digits of a network's short id.
pub const SHORT_ID: usize = 12;
/// The most machines of a list that is read (azci makes lists of at most 16).
pub const MAX_MACHINES: usize = 32;
/// The largest list, in bytes.
pub const MAX_LIST_BYTES: usize = 200 << 10;
const FOUNDER: &str = "founder";
const MEMBER: &str = "member";

/// One machine of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    /// It holds the owner key of the network.
    pub owner: bool,
    pub suite: u16,
    /// The public keys, hex.
    pub keys: String,
}

/// A list whose signature was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    /// The whole id of the network: the account's owner. The account is its first
    /// [`SHORT_ID`] digits.
    pub owner_id: String,
    pub epoch: u64,
    pub machines: Vec<Machine>,
}

#[derive(Deserialize)]
struct Body {
    v: u32,
    epoch: u64,
    owner: Owner,
    devices: Vec<Device>,
}

#[derive(Deserialize)]
struct Owner {
    suite: u16,
    keys: String,
}

#[derive(Deserialize)]
struct Device {
    id: String,
    name: String,
    role: String,
    suite: u16,
    keys: String,
}

/// The id of a network from its owner's keys, as azci computes it.
#[must_use]
pub fn network_id(owner_keys_hex: &str) -> Option<String> {
    let keys = unhex(owner_keys_hex, MAX_KEYS_BYTES)?;
    let mut data = b"azci-network-id-v1\0".to_vec();
    data.extend_from_slice(&hash_role(HashRole::Id, &keys).bytes);
    Some(hex(&hash_role(HashRole::Id, &data).bytes))
}

impl Roster {
    /// Reads a list and checks that the owner it names signed it, that it is of the account it is
    /// sent for, and that it has one owner machine and each machine once.
    ///
    /// # Errors
    /// The line for a person.
    pub fn open(request: &DevicesRequest, now_s: u64) -> Result<Roster, String> {
        let bad = |why: &str| format!("The member list was not taken: {why}.");
        if request.list.len() > MAX_LIST_BYTES {
            return Err(bad("it is too large"));
        }
        let signature = unhex(&request.signature, MAX_SIG_BYTES).ok_or_else(|| bad("its signature is no hex"))?;
        // serde's own words may quote the list; the position is enough
        let body: Body = serde_json::from_str(&request.list)
            .map_err(|e| bad(&format!("it does not read at column {}", e.column())))?;
        if body.v != 1 {
            return Err(bad("it is of another version"));
        }
        let owner_id = network_id(&body.owner.keys).ok_or_else(|| bad("its owner's keys do not read"))?;
        if owner_id.get(..SHORT_ID) != Some(request.account.as_str()) {
            return Err(bad("it is of another network"));
        }
        if !signed_by(body.owner.suite, &body.owner.keys, DEVICES_DOMAIN, request.list.as_bytes(), &signature, now_s) {
            return Err(bad("its owner did not sign it"));
        }
        if body.devices.len() > MAX_MACHINES {
            return Err(bad(&format!("it has more than {MAX_MACHINES} machines")));
        }
        let mut machines: Vec<Machine> = Vec::with_capacity(body.devices.len());
        for d in body.devices {
            let known = d.role == FOUNDER || d.role == MEMBER;
            let keys_read = unhex(&d.keys, MAX_KEYS_BYTES).is_some_and(|k| !k.is_empty());
            if !known || !keys_read || !is_device_id(&d.id) || machines.iter().any(|m| m.id == d.id) {
                return Err(bad("one of its machines does not read or is in it twice"));
            }
            let name = d.name.chars().filter(|c| c.is_ascii_graphic()).take(48).collect();
            machines.push(Machine { id: d.id, name, owner: d.role == FOUNDER, suite: d.suite, keys: d.keys });
        }
        if machines.iter().filter(|m| m.owner).count() != 1 {
            return Err(bad("it has not exactly one owner machine"));
        }
        Ok(Roster { owner_id, epoch: body.epoch, machines })
    }

    /// The account of the network.
    #[must_use]
    pub fn account(&self) -> &str {
        self.owner_id.get(..SHORT_ID).unwrap_or("")
    }

    #[must_use]
    pub fn find(&self, device: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.id == device)
    }
}

/// Whether `text` has the form of an account: the short id of a network.
#[must_use]
pub fn is_account(text: &str) -> bool {
    text.len() == SHORT_ID && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
