//! What each machine of the network may do as a runner: one signed record for the whole network, beside the list of members.
//!
//! The holder of the owner key signs it (AzWorkspace does it when a person saves). A machine keeps a record only when it is signed by the
//! owner of its list, is for this network and has a higher number than every one it has seen. Anything else changes nothing, and
//! `azci status` says what was refused, when and from whom. Without a line to the others the last good record goes on.
//!
//! ```text
//! rights.json        {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-runner-settings-v1)
//! body               {"v":1,"network":"<id>","epoch":N,"issued":T,"runners":[{"id":"<id of the member>","builds":true,"tests":true,
//!                     "heavy":null,"compute":false,"compute_idle":true,"secrets":null,"senders":null}]}
//! rights.state.json  {"v":1,"epoch":N,"since":T,"from":"pc","refused":{"at":T,"from":"pc","why":".."}}
//! ```
//!
//! It is one record and not one for each machine: the sender of a job has to know what a machine takes and which secrets it may see.
//! `null` stands for the default (`crate::rights::Rule`). `senders` holds the ids of members, whose keys sign what they send: a name is
//! only shown. A machine that the record does not name has the defaults.
//!
//! `epoch` of the state is a floor. When the record cannot be read any more, a record below that number is still not taken, and the machine
//! takes no job until a good one comes.

use std::{collections::BTreeSet, time::Duration};

use serde_json::{json, Map, Value};

use crate::{
    clock::now_s,
    fsio::{lock_file_for, read_capped, write_private},
    rights::{Applied, Rule},
};

use super::{
    devices::{self, List},
    keys::{self, Owner, DOMAIN_RIGHTS, MAX_SIG_BYTES},
    limits::MAX_DEVICES,
    util::{hex, unhex, unhex32, Home},
};

/// The most bytes of the record.
const MAX_RECORD_BYTES: usize = 256 << 10;
/// The most names of secrets for one machine.
pub const MAX_NAMES: usize = 256;
/// The keys of a runner in the record. Another one could be a limit that this azci does not know, so it is refused.
static RUNNER_KEYS: [&str; 8] = ["id", "builds", "tests", "heavy", "compute", "compute_idle", "secrets", "senders"];
static BODY_KEYS: [&str; 5] = ["v", "network", "epoch", "issued", "runners"];
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// What the owner decided for one machine of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runner {
    /// The id of the member.
    pub id: String,
    pub rule: Rule,
}

/// The settings of the machines of one network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The id of the network.
    pub network: String,
    pub epoch: u64,
    pub issued: u64,
    pub runners: Vec<Runner>,
}

/// A record with the envelope that the owner signed.
#[derive(Clone, Debug)]
pub struct Signed {
    pub record: Record,
    pub envelope: Value,
}

fn names_json(names: Option<&BTreeSet<String>>) -> Value {
    names.map_or(Value::Null, |names| json!(names))
}

fn only_keys(map: &Map<String, Value>, known: &[&str], what: &str) -> Result<(), String> {
    match map.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("{what} have {key:?}, which this azci does not know (azci update)")),
        None => Ok(()),
    }
}

impl Runner {
    fn json(&self) -> Value {
        let rule = &self.rule;
        json!({
            "id": self.id, "builds": rule.builds, "tests": rule.tests, "heavy": rule.heavy, "compute": rule.compute, "compute_idle": rule.compute_idle,
            "secrets": names_json(rule.secrets.as_ref()), "senders": names_json(rule.senders.as_ref()),
        })
    }

    fn from_json(value: &Value) -> Result<Runner, String> {
        let map = value.as_object().ok_or("the settings of a machine are no object")?;
        only_keys(map, &RUNNER_KEYS, "the settings of a machine")?;
        let get = |key: &str| map.get(key).ok_or_else(|| format!("the settings of a machine have no {key}"));
        let flag = |key: &str| get(key)?.as_bool().ok_or_else(|| format!("{key} in the settings of a machine is not true or false"));
        let list = |key: &str, most: usize, check: &dyn Fn(&str) -> Result<(), String>| -> Result<Option<BTreeSet<String>>, String> {
            let held = get(key)?;
            if held.is_null() {
                return Ok(None);
            }
            let held = held.as_array().filter(|held| held.len() <= most).ok_or_else(|| format!("{key} in the settings of a machine is no list of at most {most}"))?;
            held.iter()
                .map(|name| {
                    let name = name.as_str().ok_or_else(|| format!("{key} in the settings of a machine holds something that is no text"))?;
                    check(name).map(|()| name.to_string())
                })
                .collect::<Result<_, _>>()
                .map(Some)
        };
        let id = get("id")?.as_str().ok_or("the settings of a machine have no id")?.to_string();
        unhex32(&id)?;
        let heavy = match get("heavy")? {
            Value::Null => None,
            Value::Bool(on) => Some(*on),
            _ => return Err("heavy in the settings of a machine is not true, false or null".to_string()),
        };
        let rule = Rule {
            builds: flag("builds")?,
            tests: flag("tests")?,
            heavy,
            compute: flag("compute")?,
            compute_idle: flag("compute_idle")?,
            secrets: list("secrets", MAX_NAMES, &|name| azlin_secrets::check_name(name).map_err(|_| "secrets in the settings of a machine holds something that is no name".to_string()))?,
            senders: list("senders", MAX_DEVICES, &|id| unhex32(id).map(|_| ()))?,
        };
        Ok(Runner { id, rule })
    }
}

impl Record {
    /// The rule of the member `id`: its own, or the defaults.
    pub fn rule_of(&self, id: &str) -> Rule {
        self.runners.iter().find(|runner| runner.id == id).map(|runner| runner.rule.clone()).unwrap_or_default()
    }

    /// Decides for the member `id`. The defaults need no entry.
    pub fn set(&mut self, id: &str, rule: Rule) {
        self.runners.retain(|runner| runner.id != id);
        if rule != Rule::default() {
            self.runners.push(Runner { id: id.to_string(), rule });
        }
    }

    fn body(&self) -> Vec<u8> {
        let runners: Vec<Value> = self.runners.iter().map(Runner::json).collect();
        serde_json::to_vec(&json!({"v": 1, "network": self.network, "epoch": self.epoch, "issued": self.issued, "runners": runners})).unwrap_or_default()
    }

    /// The record, signed by the owner of the network.
    pub fn sign(&self, owner: &Owner) -> Result<Value, String> {
        if devices::network_id(&hex(&owner.verify.to_bytes())) != self.network {
            return Err("this is not the owner key of the network that the settings are for".to_string());
        }
        let body = self.body();
        if body.len() > MAX_RECORD_BYTES {
            return Err(format!("the settings of the machines are over {} KB", MAX_RECORD_BYTES >> 10));
        }
        let signature = owner.sign(DOMAIN_RIGHTS, &body)?;
        Ok(json!({"v": 1, "body": hex(&body), "sig": hex(&signature)}))
    }

    /// Reads a record for the network of `list`: the signature first, then the rest.
    pub fn open(envelope: &Value, list: &List) -> Result<Record, String> {
        if envelope.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the settings are of a version this azci does not read (azci update)".to_string());
        }
        let part = |key: &str, most: usize| unhex(envelope.get(key).and_then(Value::as_str).ok_or_else(|| format!("the settings have no {key}"))?, most);
        let (body, signature) = (part("body", MAX_RECORD_BYTES)?, part("sig", MAX_SIG_BYTES)?);
        let owner = keys::verify_keys_of(list.owner_suite, &list.owner_keys)?;
        keys::verify(&owner, DOMAIN_RIGHTS, &body, &signature).map_err(|why| format!("the settings are not signed by the owner of {}: {why}", list.name))?;
        let value: Value = serde_json::from_slice(&body).map_err(|e| format!("the settings are no JSON: {e}"))?;
        let map = value.as_object().ok_or("the settings are no object")?;
        only_keys(map, &BODY_KEYS, "the settings")?;
        if value["v"].as_u64() != Some(1) {
            return Err("the settings are of a version this azci does not read (azci update)".to_string());
        }
        let network = value["network"].as_str().ok_or("the settings name no network")?.to_string();
        if network != list.id() {
            return Err("the settings are for another network".to_string());
        }
        let runners = value["runners"].as_array().filter(|runners| runners.len() <= MAX_DEVICES).ok_or_else(|| format!("the settings have no list of at most {MAX_DEVICES} machines"))?;
        let runners = runners.iter().map(Runner::from_json).collect::<Result<Vec<_>, _>>()?;
        if runners.iter().map(|runner| &runner.id).collect::<BTreeSet<_>>().len() != runners.len() {
            return Err("the settings have one machine twice".to_string());
        }
        let number = |key: &str| value[key].as_u64().ok_or_else(|| format!("the settings have no {key}"));
        Ok(Record { network, epoch: number("epoch")?, issued: number("issued")?, runners })
    }
}

/// What this machine noted about the settings it was offered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The highest number it has taken.
    pub epoch: u64,
    /// When it took that one, and from which machine.
    pub since: u64,
    pub from: String,
    pub refused: Option<Refused>,
}

/// Settings that were not taken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refused {
    pub at: u64,
    pub from: String,
    pub why: String,
}

impl State {
    /// The notes of the machine. A file that cannot be read says nothing.
    pub fn load(home: &Home) -> State {
        let Some(value) = read_capped(&home.rights_state_file(), 16 << 10).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()) else { return State::default() };
        let text = |value: &Value, key: &str| value[key].as_str().unwrap_or("").to_string();
        let refused = value.get("refused").filter(|refused| refused.is_object());
        State {
            epoch: value["epoch"].as_u64().unwrap_or(0),
            since: value["since"].as_u64().unwrap_or(0),
            from: text(&value, "from"),
            refused: refused.map(|refused| Refused { at: refused["at"].as_u64().unwrap_or(0), from: text(refused, "from"), why: text(refused, "why") }),
        }
    }

    fn save(&self, home: &Home) -> Result<(), String> {
        let refused = self.refused.as_ref().map(|refused| json!({"at": refused.at, "from": refused.from, "why": refused.why}));
        let value = json!({"v": 1, "epoch": self.epoch, "since": self.since, "from": self.from, "refused": refused});
        write_private(&home.rights_state_file(), value.to_string())
    }
}

fn read(home: &Home, list: &List) -> Result<Option<Signed>, String> {
    let path = home.rights_file();
    if !path.exists() {
        return Ok(None);
    }
    let bytes = read_capped(&path, MAX_RECORD_BYTES * 3)?;
    let envelope: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let record = Record::open(&envelope, list).map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(Some(Signed { record, envelope }))
}

/// The settings that this machine holds, checked again. `None`: the owner made none, or the machine is in no network. An error: there were
/// some and they cannot be read any more.
pub fn load(home: &Home) -> Result<Option<Signed>, String> {
    let Some(signed) = devices::load(home)? else { return Ok(None) };
    let found = read(home, &signed.list)?;
    let floor = State::load(home).epoch;
    match &found {
        None if floor > 0 => Err(format!("the settings of this machine (version {floor}) are gone: {} is missing", home.rights_file().display())),
        Some(found) if found.record.epoch < floor => Err(format!("the settings of this machine went back from version {floor} to {}", found.record.epoch)),
        _ => Ok(found),
    }
}

/// The rule for the member `me` as it holds on this machine now; `None` in no network.
pub fn applied(home: &Home, me: &str) -> Result<Option<Applied>, String> {
    let Some(list) = devices::load(home)?.map(|signed| signed.list) else { return Ok(None) };
    let (rule, version) = match load(home).map_err(|why| format!("this machine takes no job: {why}. It goes on when the owner of the network saves the settings again"))? {
        Some(signed) => (signed.record.rule_of(me), signed.record.epoch),
        None => (Rule::default(), 0),
    };
    let agent = list.find(me).is_some_and(|device| device.role == devices::ROLE_AGENT);
    Ok(Some(Applied { rule, version, me: me.to_string(), agent, keeper: list.founder().map(|device| device.id.clone()).unwrap_or_default() }))
}

/// The folder of the network of this machine. Most machines are in none: they are not asked for a key.
fn home_in_network() -> Result<Option<Home>, String> {
    if !Home::dir_in(&|name| std::env::var(name).ok()).is_ok_and(|dir| dir.join("members.json").exists()) {
        return Ok(None);
    }
    Home::open_quietly().map(Some)
}

/// [`applied`] for this machine and this process.
pub fn here() -> Result<Option<Applied>, String> {
    let Some(home) = home_in_network()? else { return Ok(None) };
    let me = keys::own_id(&home)?.unwrap_or_default();
    applied(&home, &me)
}

/// The rule of the member called `name` as this machine knows it: what a sender asks before it sends. `None` in no network and for a name
/// that is no member.
pub fn of_member(name: &str) -> Result<Option<Applied>, String> {
    let Some(home) = home_in_network()? else { return Ok(None) };
    let Some(signed) = devices::load(&home)? else { return Ok(None) };
    match signed.list.devices.iter().find(|device| device.name == name || device.id == name) {
        Some(device) => applied(&home, &device.id),
        None => Ok(None),
    }
}

fn alone(home: &Home) -> Result<std::fs::File, String> {
    home.ensure()?;
    lock_file_for(&home.dir.join("rights.lock"), LOCK_WAIT)?.ok_or_else(|| "another azci writes the settings of this machine now".to_string())
}

fn keep(home: &Home, envelope: &Value, epoch: u64, from: &str) -> Result<(), String> {
    // the record goes first: a job that is judged between the two finds a good one, above the floor
    write_private(&home.rights_file(), serde_json::to_vec(envelope).map_err(|e| e.to_string())?)?;
    let mut state = State { epoch, since: now_s(), from: from.to_string(), refused: None };
    let since = State::load(home);
    if since.epoch == epoch {
        state.since = since.since;
    }
    state.save(home)
}

/// Offers settings to this machine; `from` is the name of the machine that brought them. The number of the ones it holds afterwards, and
/// whether it took these. What is refused is noted and changes nothing.
pub fn offer(home: &Home, envelope: &Value, from: &str) -> Result<(u64, bool), String> {
    let _alone = alone(home)?;
    let list = devices::load(home)?.ok_or("this machine is in no network")?.list;
    let mut state = State::load(home);
    let held = read(home, &list).ok().flatten();
    let checked = Record::open(envelope, &list).and_then(|record| {
        let floor = state.epoch.max(held.as_ref().map_or(0, |held| held.record.epoch));
        // the very ones that it holds, or has lost
        let same = held.as_ref().is_some_and(|held| held.record == record);
        let taken = held.as_ref().is_some_and(|held| held.record.epoch == record.epoch);
        if record.epoch < floor || (taken && !same) {
            return Err(format!("they are version {}, and this machine has seen version {floor}", record.epoch));
        }
        Ok((record.epoch, same))
    });
    match checked {
        Ok((epoch, true)) => Ok((epoch, false)),
        Ok((epoch, false)) => {
            keep(home, envelope, epoch, from)?;
            Ok((epoch, true))
        }
        Err(why) => {
            state.refused = Some(Refused { at: now_s(), from: from.to_string(), why: crate::textfmt::one_line(&why, 300) });
            state.save(home)?;
            Err(why)
        }
    }
}

/// Changes the settings on the machine that holds the owner key: `change` gets the record as it is, and what it leaves is signed with the
/// next number and kept. Machines that left the list go out of it.
pub fn commit(home: &Home, owner: &Owner, change: impl FnOnce(&mut Record)) -> Result<Signed, String> {
    let _alone = alone(home)?;
    let list = devices::load(home)?.ok_or("this machine is in no network")?.list;
    let held = read(home, &list).ok().flatten();
    let floor = State::load(home).epoch.max(held.as_ref().map_or(0, |held| held.record.epoch));
    let mut record = held.map_or_else(|| Record { network: list.id(), epoch: 0, issued: 0, runners: Vec::new() }, |held| held.record);
    change(&mut record);
    let is_member = |id: &String| list.find(id).is_some();
    record.runners.retain(|runner| is_member(&runner.id));
    for runner in &mut record.runners {
        if let Some(senders) = &mut runner.rule.senders {
            senders.retain(is_member);
        }
    }
    (record.epoch, record.issued) = (floor + 1, now_s());
    let envelope = record.sign(owner)?;
    // what a member would refuse is not kept here either
    Record::open(&envelope, &list)?;
    let me = keys::own_id(home)?.and_then(|id| list.find(&id).map(|device| device.name.clone())).unwrap_or_default();
    keep(home, &envelope, record.epoch, &me)?;
    Ok(Signed { record, envelope })
}

/// The part of a pong about the settings: which ones this machine follows, since when, and what it takes. Only the machine itself says so.
pub fn pong_part(home: &Home, me: &str) -> Value {
    let state = State::load(home);
    match applied(home, me) {
        Ok(Some(applied)) => {
            let heavy = applied.rule.heavy.unwrap_or_else(|| crate::rights::Size::here().takes_heavy());
            json!({
                "epoch": applied.version, "since": state.since, "builds": applied.rule.builds, "tests": applied.rule.tests, "heavy": heavy,
                "compute_why": crate::rights::compute_possible().err(), "why": Value::Null,
            })
        }
        Ok(None) => json!({"epoch": 0, "since": 0, "why": "it is in no network"}),
        Err(why) => json!({"epoch": 0, "since": 0, "why": why}),
    }
}

/// The lines of `azci status`: which settings this machine follows, and the last ones it refused.
pub fn status_lines(home: &Home) -> Vec<String> {
    let mut lines = Vec::new();
    let state = State::load(home);
    match load(home) {
        Ok(Some(signed)) => lines.push(format!("follows version {} since {}", signed.record.epoch, crate::clock::iso_time(state.since * 1000))),
        Ok(None) => lines.push("the defaults (the owner of the network made none)".to_string()),
        Err(why) => lines.push(format!("no job runs here: {why}")),
    }
    if let Some(refused) = &state.refused {
        let from = if refused.from.is_empty() { String::new() } else { format!(" from {}", refused.from) };
        lines.push(format!("refused settings{from} at {}: {}", crate::clock::iso_time(refused.at.saturating_mul(1000)), refused.why));
    }
    lines
}

/// [`status_lines`] in JSON.
pub fn status_json(home: &Home) -> Value {
    let state = State::load(home);
    let (epoch, why) = match load(home) {
        Ok(found) => (found.map_or(0, |signed| signed.record.epoch), None),
        Err(why) => (0, Some(why)),
    };
    let refused = state.refused.as_ref().map(|refused| json!({"at": refused.at, "from": refused.from, "why": refused.why}));
    json!({"version": epoch, "since": state.since, "from": state.from, "error": why, "refused": refused})
}

#[cfg(test)]
#[path = "rights_test.rs"]
mod tests;
