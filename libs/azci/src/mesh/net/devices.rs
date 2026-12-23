//! The list of members of a mesh: who may talk to whom, signed by the owner, with an epoch.
//!
//! One machine founds a mesh. It makes the owner key (`owner.key`, only it has it) and signs the first list with itself in
//! it. Only the holder of the owner key signs a change (a machine joins, a machine is removed); every change raises the
//! epoch. A member takes a new list only if the signature is the owner's and the epoch is strictly higher than the one it
//! has, never a lower or an equal one.
//!
//! ```text
//! envelope  {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}
//! body      {"v":1,"name":"home","epoch":N,"issued":T,"settings":N,"owner":{"suite":3,"keys":"<hex>"},
//!            "devices":[{"id":"<64 hex>","name":"pc","role":"founder","suite":3,"keys":"<hex>"}]}
//! ```
//!
//! `name` is the name of the network, chosen by the machine that creates the network (`names.rs` has the rules); a list that has none is the network
//! `mesh`. The id of the network is a hash of the owner keys: `a1b2c3d4e5f6` is its short form, as `azci network` shows it.
//!
//! A machine that joins trusts the owner key of the first list it is given, once, because the person compared the
//! fingerprint on both screens (see `pair.rs`); from then on a list must be signed by that key.
//!
//! The interface of this module, which is what moves into a shared crate later: `Device`, `List` (`new`, `find`, `founder`,
//! `add`, `remove`, `sign`, `open`), `Signed`, `load`, `found`, `accept` and `commit`. No code here opens a connection.

use crate::clock::now_s;
use crate::fsio::{locked, read_capped, write_private};
use azul_crypto::{
    hash::{hash_role, HashRole},
    sig::VerifyKeys,
};
use serde_json::{json, Value};

use azlin_mesh_requests::MACHINE_NAME_MAX;

use super::{
    keys::{self, Identity, Owner, DOMAIN_LIST, MAX_KEYS_BYTES, MAX_SIG_BYTES},
    limits::MAX_DEVICES,
    names, rights,
    util::{hex, s, unhex, unhex32, Home},
};

/// The machine that founded the mesh and holds the owner key.
pub const ROLE_FOUNDER: &str = "founder";
/// A machine that joined.
pub const ROLE_MEMBER: &str = "member";
/// An agent: a member with a key of its own that sends jobs and runs none.
pub const ROLE_AGENT: &str = "agent";
/// The most bytes of a signed list.
pub const MAX_LIST_BYTES: usize = 512 << 10;

/// A member of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub role: String,
    pub suite: u16,
    pub keys: String,
}

impl Device {
    /// This machine as a member with `role`.
    pub fn of(identity: &Identity, name: &str, role: &str) -> Device {
        Device {
            id: identity.id_hex(),
            name: clean_name(name),
            role: role.to_string(),
            suite: identity.verify.suite.0,
            keys: hex(&identity.verify.to_bytes()),
        }
    }

    pub fn verify_keys(&self) -> Result<VerifyKeys, String> {
        keys::verify_keys_of(self.suite, &self.keys)
    }

    fn json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "role": self.role, "suite": self.suite, "keys": self.keys})
    }

    fn from_json(value: &Value) -> Result<Device, String> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("a member of the list has no {key}"));
        let id = text("id")?;
        unhex32(&id)?;
        let suite = value.get("suite").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).ok_or("a member of the list has no suite")?;
        let keys = text("keys")?;
        if keys.len() > MAX_KEYS_BYTES * 2 {
            return Err("a member of the list has keys over the cap".to_string());
        }
        let role = text("role")?;
        if ![ROLE_FOUNDER, ROLE_MEMBER, ROLE_AGENT].contains(&role.as_str()) {
            return Err(format!("a member of the list has the role {role:?}, which this AzCI does not know"));
        }
        Ok(Device { id, name: clean_name(&text("name")?), role, suite, keys })
    }
}

/// What azci calls the machine it runs on: a member with such a name would be taken for it (its jobs, its secrets).
pub static OWN_WORDS: [&str; 2] = ["here", "local"];

/// A name that is safe to print and to use in a file name: letters, digits, `-`, `_` and `.`, at most [`MACHINE_NAME_MAX`].
pub fn clean_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).take(MACHINE_NAME_MAX).collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '-' || c == '.').to_string();
    if cleaned.is_empty() {
        "machine".to_string()
    } else if OWN_WORDS.contains(&cleaned.as_str()) {
        format!("{cleaned}-machine")
    } else {
        cleaned
    }
}

/// The digits of a short id: 48 bits of the id of the network: a look-alike owner key takes long to grind.
pub const SHORT_ID: usize = 12;

/// The id of a network: a hash of the keys of its owner (as the list names them, hex).
pub fn network_id(owner_keys_hex: &str) -> String {
    let bytes = unhex(owner_keys_hex, MAX_KEYS_BYTES).unwrap_or_default();
    let mut data = b"azci-network-id-v1\0".to_vec();
    data.extend_from_slice(&hash_role(HashRole::Id, &bytes).bytes);
    hex(&hash_role(HashRole::Id, &data).bytes)
}

/// The list of members.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    /// The name of the network, in lower case.
    pub name: String,
    pub epoch: u64,
    pub issued: u64,
    /// The number that the settings of the machines had when this list was signed, 0 for none: a machine that has the list has to have
    /// them from this number on (`rights.rs`).
    pub settings: u64,
    /// The keys of the owner: suite and the hex of the bundle.
    pub owner_suite: u16,
    pub owner_keys: String,
    pub devices: Vec<Device>,
}

/// A list together with the envelope the owner signed (members keep and pass on the envelope as it is: only the owner can
/// make another).
#[derive(Clone, Debug)]
pub struct Signed {
    pub list: List,
    pub envelope: Value,
}

impl List {
    /// The list of a new mesh: the founder alone, at epoch 1.
    pub fn new(owner: &Owner, founder: &Identity, name: &str) -> List {
        List {
            name: names::DEFAULT_NAME.to_string(),
            epoch: 1,
            issued: now_s(),
            settings: 0,
            owner_suite: owner.verify.suite.0,
            owner_keys: hex(&owner.verify.to_bytes()),
            devices: vec![Device::of(founder, name, ROLE_FOUNDER)],
        }
    }

    /// The same list under another network name (already checked by `names::check`).
    pub fn named(mut self, network: &str) -> List {
        self.name = network.to_string();
        self
    }

    /// The id of the network: a hash of the keys of its owner, 64 hex digits.
    pub fn id(&self) -> String {
        network_id(&self.owner_keys)
    }

    /// The first twelve digits of the id: what a person reads and types.
    pub fn short_id(&self) -> String {
        self.id().chars().take(SHORT_ID).collect()
    }

    pub fn find(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn founder(&self) -> Option<&Device> {
        self.devices.iter().find(|d| d.role == ROLE_FOUNDER)
    }

    /// Adds a member (or replaces the one with its id). The names of the list stay distinct: a second `mac` is `mac-2`.
    pub fn add(&mut self, mut device: Device) -> Result<(), String> {
        self.devices.retain(|d| d.id != device.id);
        if self.devices.len() >= MAX_DEVICES {
            return Err(format!("the list has {MAX_DEVICES} members already, which is the most; revoke one first"));
        }
        device.role = ROLE_MEMBER.to_string();
        let base = device.name.clone();
        let mut number = 2;
        while self.devices.iter().any(|d| d.name == device.name) {
            device.name = format!("{base}-{number}");
            number += 1;
        }
        self.devices.push(device);
        self.epoch += 1;
        self.issued = now_s();
        Ok(())
    }

    /// Makes a member an agent, or an agent a member. Whether the list changed.
    pub fn set_role(&mut self, key: &str, role: &str) -> Result<bool, String> {
        if role != ROLE_MEMBER && role != ROLE_AGENT {
            return Err(format!("{role:?} is not a role: member or agent"));
        }
        let device = self.devices.iter_mut().find(|d| d.id == key || d.name == key).ok_or_else(|| format!("no member {key:?} in the list"))?;
        if device.role == ROLE_FOUNDER {
            return Err("the machine that holds the owner key keeps its role".to_string());
        }
        if device.role == role {
            return Ok(false);
        }
        device.role = role.to_string();
        self.epoch += 1;
        self.issued = now_s();
        Ok(true)
    }

    /// Takes a member out by id or name. The founder stays.
    pub fn remove(&mut self, key: &str) -> Result<Device, String> {
        let at = self.devices.iter().position(|d| d.id == key || d.name == key).ok_or_else(|| format!("no member {key:?} in the list"))?;
        if self.devices[at].role == ROLE_FOUNDER {
            return Err("the machine that holds the owner key stays in the list; azci leave on it ends the network".to_string());
        }
        let device = self.devices.remove(at);
        self.epoch += 1;
        self.issued = now_s();
        Ok(device)
    }

    fn body(&self) -> Vec<u8> {
        let devices: Vec<Value> = self.devices.iter().map(Device::json).collect();
        serde_json::to_vec(&json!({
            "v": 1, "name": self.name, "epoch": self.epoch, "issued": self.issued, "settings": self.settings,
            "owner": {"suite": self.owner_suite, "keys": self.owner_keys}, "devices": devices,
        }))
        .unwrap_or_default()
    }

    /// The list, signed by the owner.
    pub fn sign(&self, owner: &Owner) -> Result<Value, String> {
        if hex(&owner.verify.to_bytes()) != self.owner_keys {
            return Err("this is not the owner key of the list".to_string());
        }
        let body = self.body();
        let signature = owner.sign(DOMAIN_LIST, &body)?;
        Ok(json!({"v": 1, "body": hex(&body), "sig": hex(&signature)}))
    }

    /// Reads a signed list and checks it: the signature is the owner's, whose keys the list names; with `pinned` the owner
    /// must be that one; the founder is in it; the counts are under their caps.
    pub fn open(envelope: &Value, pinned: Option<&str>) -> Result<List, String> {
        if envelope.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the list of members is of a version this AzCI does not read".to_string());
        }
        let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the list has no body")?;
        let sig_hex = envelope.get("sig").and_then(Value::as_str).ok_or("the list has no signature")?;
        let body = unhex(body_hex, MAX_LIST_BYTES)?;
        let signature = unhex(sig_hex, MAX_SIG_BYTES)?;
        let value: Value = serde_json::from_slice(&body).map_err(|e| format!("the body of the list is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the body of the list is of a version this AzCI does not read".to_string());
        }
        let owner = value.get("owner").ok_or("the list names no owner")?;
        let owner_suite = owner.get("suite").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).ok_or("the owner of the list has no suite")?;
        let owner_keys = owner.get("keys").and_then(Value::as_str).ok_or("the owner of the list has no keys")?.to_string();
        if let Some(pinned) = pinned {
            if pinned != owner_keys {
                return Err("the list is signed by another owner than the one of this mesh".to_string());
            }
        }
        let owner_verify = keys::verify_keys_of(owner_suite, &owner_keys)?;
        keys::verify(&owner_verify, DOMAIN_LIST, &body, &signature)?;
        let epoch = value.get("epoch").and_then(Value::as_u64).ok_or("the list has no epoch")?;
        let issued = value.get("issued").and_then(Value::as_u64).ok_or("the list has no date")?;
        let settings = value.get("settings").and_then(Value::as_u64).unwrap_or(0);
        let devices = value.get("devices").and_then(Value::as_array).ok_or("the list has no members")?;
        if devices.len() > MAX_DEVICES {
            return Err(format!("the list has {} members; the most is {MAX_DEVICES}", devices.len()));
        }
        let devices: Result<Vec<Device>, String> = devices.iter().map(Device::from_json).collect();
        let name = match value.get("name") {
            None => names::DEFAULT_NAME.to_string(),
            Some(name) => {
                let name = name.as_str().ok_or("the name of the network in the list is no text")?;
                let checked = names::check(name).map_err(|why| format!("the name of the network in the list: {why}"))?;
                if checked != name {
                    return Err(format!("the name of the network in the list, {name}, is not in lower case"));
                }
                checked
            }
        };
        let list = List { name, epoch, issued, settings, owner_suite, owner_keys, devices: devices? };
        if list.devices.iter().filter(|d| d.role == ROLE_FOUNDER).count() != 1 {
            return Err("the list has not exactly one founder".to_string());
        }
        Ok(list)
    }
}

/// The list of this machine: read from its file and checked again. `None`: this machine is in no mesh.
pub fn load(home: &Home) -> Result<Option<Signed>, String> {
    let path = home.members_file();
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = read_capped(&path, MAX_LIST_BYTES * 3)?;
    let envelope: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let list = List::open(&envelope, None).map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(Some(Signed { list, envelope }))
}

/// The verify keys of every member of the list of this machine, in the order of the list: the keys that a signature of the network
/// has to come from. An empty list stands for a machine that is outside every mesh.
pub fn member_verify_keys(home: &Home) -> Result<Vec<VerifyKeys>, String> {
    let Some(signed) = load(home)? else { return Ok(Vec::new()) };
    signed.list.devices.iter().map(|device| device.verify_keys().map_err(|why| format!("member {}: {why}", device.name))).collect()
}

fn save(home: &Home, envelope: &Value) -> Result<(), String> {
    home.ensure()?;
    let text = serde_json::to_vec_pretty(envelope).map_err(s)?;
    write_private(&home.members_file(), &text)?;
    // the name and the id of the network, for a person or a script that looks in the folder
    if let Ok(list) = List::open(envelope, None) {
        let info = json!({"v": 1, "name": list.name, "id": list.short_id()});
        write_private(&home.network_file(), &serde_json::to_vec_pretty(&info).map_err(s)?)?;
    }
    Ok(())
}

/// Founds a mesh: the list with `founder` alone, signed by `owner`, kept.
#[cfg(test)]
pub fn found(home: &Home, owner: &Owner, founder: &Identity, name: &str) -> Result<Signed, String> {
    let list = List::new(owner, founder, name);
    let envelope = list.sign(owner)?;
    save(home, &envelope)?;
    Ok(Signed { list, envelope })
}

/// Creates a network of this name: the list with the first machine alone, signed by `owner`, kept.
pub fn found_named(home: &Home, owner: &Owner, founder: &Identity, machine: &str, network: &str) -> Result<Signed, String> {
    let list = List::new(owner, founder, machine).named(network);
    let envelope = list.sign(owner)?;
    save(home, &envelope)?;
    Ok(Signed { list, envelope })
}

/// Signs and keeps a changed list. The epoch must be higher than the one on disk. Whoever changes the list is alone with it, here and in
/// [`offer`]: a list that was checked against the kept one is not overtaken by another.
pub fn commit(home: &Home, owner: &Owner, list: &List) -> Result<Signed, String> {
    locked(&home.members_file(), || {
        if let Some(current) = load(home)? {
            if list.epoch <= current.list.epoch {
                return Err(format!("the epoch {} is not above the epoch {} that this machine has", list.epoch, current.list.epoch));
            }
        }
        let list = List { settings: list.settings.max(rights::seen(home)), ..list.clone() };
        let envelope = list.sign(owner)?;
        save(home, &envelope)?;
        Ok(Signed { list, envelope })
    })
}

/// Signs the list again with the number of the newest settings of the machines.
pub fn note_settings(home: &Home, owner: &Owner, settings: u64) -> Result<(), String> {
    locked(&home.members_file(), || {
        let current = load(home)?.ok_or("this machine is in no network")?.list;
        if current.settings >= settings {
            return Ok(());
        }
        let list = List { settings, epoch: current.epoch + 1, issued: now_s(), ..current };
        save(home, &list.sign(owner)?)
    })
}

/// Offers a list from the network to this machine: its signature must be the owner's, and it is kept only when its
/// epoch is strictly higher than the one this machine has (never a lower or an equal one). A machine with no list (it is
/// joining) takes the first one it is given, once: the person compared the fingerprints before this was asked. Returns the
/// list that was offered and whether it was kept.
pub fn offer(home: &Home, envelope: &Value) -> Result<(List, bool), String> {
    locked(&home.members_file(), || {
        let current = load(home)?;
        let pinned = current.as_ref().map(|c| c.list.owner_keys.as_str());
        let list = List::open(envelope, pinned)?;
        match &current {
            Some(current) if list.epoch <= current.list.epoch => Ok((list, false)),
            _ => {
                save(home, envelope)?;
                Ok((list, true))
            }
        }
    })
}

/// Like [`offer`], but a list that is not newer is an error.
pub fn accept(home: &Home, envelope: &Value) -> Result<Signed, String> {
    let (list, kept) = offer(home, envelope)?;
    if !kept {
        return Err(format!("the list is at epoch {}, which is not above the epoch this machine has: only a higher epoch is taken", list.epoch));
    }
    Ok(Signed { list, envelope: envelope.clone() })
}

#[cfg(test)]
#[path = "devices_test.rs"]
mod tests;
