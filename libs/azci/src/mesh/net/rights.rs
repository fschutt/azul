//! What each machine of the network may do as a runner, and what was approved for each repository: one signed record for the whole network, beside the list
//! of members.
//!
//! The holder of the owner key signs it (AzWorkspace does it when a person saves). A machine keeps a record only when it is signed by the
//! owner of its list, is for this network and has a higher number than every one it has seen. Anything else changes nothing, and
//! `azci status` says what was refused, when and from whom. Without a line to the others the last good record goes on.
//!
//! ```text
//! rights.json        {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-runner-settings-v1)
//! body               {"v":1,"network":"<id>","epoch":N,"issued":T,"runners":[{"id":"<id of the member>","builds":true,"tests":true,
//!                     "heavy":null,"compute":false,"compute_idle":true,"secrets":null,"senders":null}],
//!                     "repositories":[{"repository":"github.com/owner/name","main":"main","commit":"<id>","at":T,"file":"sha384:<hex>","asks":[..],"once":{..}}]}
//! rights.state.json  {"v":1,"epoch":N,"since":T,"from":"pc","refused":{"at":T,"from":"pc","why":{"fault":".."}}}
//! ```
//!
//! It is one record and not one for each machine: the sender of a job has to know what a machine takes and which secrets it may see.
//! `null` stands for the default (`crate::rights::Rule`). `senders` holds the ids of members, whose keys sign what they send: a name is
//! only shown. A machine that the record does not name has the defaults.
//!
//! The two parts are changed apart ([`Part`]): a save of the settings of a machine never changes what was approved for a repository, and the other way
//! round.
//!
//! `epoch` of the state is a floor, and so is the number of the settings in the signed list of members, for a machine that has just joined. A record below
//! the floor is not taken. When the record or the state cannot be read any more the machine takes no job until a good record comes.

use std::{collections::BTreeSet, path::Path, time::Duration};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{
    approval::Approval,
    clock::now_s,
    fsio::{lock_file_for, read_capped, write_private},
    refusal::{Fault, Refusal},
    rights::{compute_hardware, Applied, HeavyRuns, NativeJobs, OfMembers, Rule, Size, Standing},
    textfmt::one_line,
};

use azlin_mesh::Id;

use super::{
    keys::{self, Owner, DOMAIN_RIGHTS, MAX_SIG_BYTES},
    limits::MAX_DEVICES,
    members::{self, network_id, Role, View},
    util::{hex, unhex, Home},
};

/// The most bytes of the record.
const MAX_RECORD_BYTES: usize = 256 << 10;
/// The most names of secrets for one machine.
pub const MAX_NAMES: usize = 256;
/// The keys of a runner in the record. Another one could be a limit that this azci does not know, so it is refused.
static RUNNER_KEYS: [&str; 9] = ["id", "builds", "tests", "heavy", "compute", "compute_idle", "secrets", "senders", "native"];
static BODY_KEYS: [&str; 6] = ["v", "network", "epoch", "issued", "runners", "repositories"];
/// The most repositories of a network.
const MAX_REPOSITORIES: usize = 1000;
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// What the owner decided for one machine of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runner {
    /// The id of the member.
    pub id: String,
    pub rule: Rule,
    /// Native jobs of other machines run there.
    pub native: bool,
}

/// The settings of the machines of one network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The id of the network.
    pub network: String,
    pub epoch: u64,
    pub issued: u64,
    pub runners: Vec<Runner>,
    pub repositories: Vec<Approval>,
}

/// Which part of the record a save is about. The other one stays as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The settings of the machines.
    Machines,
    /// What was approved for the repositories.
    Repositories,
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

fn only_keys(map: &Map<String, Value>, known: &[&str]) -> Result<(), Fault> {
    map.keys().find(|key| !known.contains(&key.as_str())).map_or(Ok(()), |key| Err(Fault::Later(format!("{key:?}"))))
}

fn damaged(what: impl Into<String>) -> Fault {
    Fault::Damaged(what.into())
}

impl Runner {
    fn json(&self) -> Value {
        let rule = &self.rule;
        let mut value = json!({
            "id": self.id, "builds": rule.builds, "tests": rule.tests, "heavy": rule.heavy, "compute": rule.compute, "compute_idle": rule.compute_idle,
            "secrets": names_json(rule.secrets.as_ref()), "senders": names_json(rule.senders.as_ref()),
        });
        // the key is there only when it opens something: an azci that does not know it then takes no job by these settings
        if self.native {
            value["native"] = json!(true);
        }
        value
    }

    fn from_json(value: &Value) -> Result<Runner, Fault> {
        let map = value.as_object().ok_or_else(|| damaged("a machine is no object"))?;
        only_keys(map, &RUNNER_KEYS)?;
        let get = |key: &str| map.get(key).ok_or_else(|| damaged(format!("a machine has no {key}")));
        let flag = |key: &str| get(key)?.as_bool().ok_or_else(|| damaged(format!("{key} is not true or false")));
        let list = |key: &str, most: usize, good: &dyn Fn(&str) -> bool| -> Result<Option<BTreeSet<String>>, Fault> {
            let held = get(key)?;
            if held.is_null() {
                return Ok(None);
            }
            let held = held.as_array().filter(|held| held.len() <= most).ok_or_else(|| damaged(format!("{key} is no list of at most {most}")))?;
            let one = |name: &Value| name.as_str().filter(|name| good(name)).map(str::to_string).ok_or_else(|| damaged(format!("{key} holds something that is no name")));
            held.iter().map(one).collect::<Result<_, _>>().map(Some)
        };
        let id = get("id")?.as_str().filter(|id| Id::parse(id).is_some()).ok_or_else(|| damaged("a machine has no id"))?.to_string();
        let heavy = match get("heavy")? {
            Value::Null => None,
            Value::Bool(on) => Some(*on),
            _ => return Err(damaged("heavy is not true, false or null")),
        };
        let rule = Rule {
            builds: flag("builds")?,
            tests: flag("tests")?,
            heavy,
            compute: flag("compute")?,
            compute_idle: flag("compute_idle")?,
            secrets: list("secrets", MAX_NAMES, &|name| azlin_secrets::check_name(name).is_ok())?,
            senders: list("senders", MAX_DEVICES, &|id| Id::parse(id).is_some())?,
        };
        let native = match map.get("native") {
            None => false,
            Some(native) => native.as_bool().ok_or_else(|| damaged("native is not true or false"))?,
        };
        Ok(Runner { id, rule, native })
    }
}

impl Record {
    fn empty(view: &View) -> Record {
        Record { network: view.id(), epoch: 0, issued: 0, runners: Vec::new(), repositories: Vec::new() }
    }

    /// The rule of the member `id`: its own, or the defaults.
    pub fn rule_of(&self, id: &str) -> Rule {
        self.runners.iter().find(|runner| runner.id == id).map(|runner| runner.rule.clone()).unwrap_or_default()
    }

    /// Whether native jobs of other machines run on the member `id`.
    pub fn native_of(&self, id: &str) -> bool {
        self.runners.iter().any(|runner| runner.id == id && runner.native)
    }

    /// Decides for the member `id`. The switch of the native jobs stays as it is ([`Record::set_native`]).
    pub fn set(&mut self, id: &str, rule: Rule) {
        self.put(Runner { id: id.to_string(), rule, native: self.native_of(id) });
    }

    /// Switches the native jobs of other machines on the member `id`.
    pub fn set_native(&mut self, id: &str, native: bool) {
        self.put(Runner { id: id.to_string(), rule: self.rule_of(id), native });
    }

    /// The defaults need no entry.
    fn put(&mut self, new: Runner) {
        self.runners.retain(|runner| runner.id != new.id);
        if new.rule != Rule::default() || new.native {
            self.runners.push(new);
        }
    }

    fn body(&self) -> Result<Vec<u8>, String> {
        let runners: Vec<Value> = self.runners.iter().map(Runner::json).collect();
        let repositories = serde_json::to_value(&self.repositories).map_err(|e| format!("the approvals: {e}"))?;
        serde_json::to_vec(&json!({"v": 1, "network": self.network, "epoch": self.epoch, "issued": self.issued, "runners": runners, "repositories": repositories})).map_err(|e| format!("the settings of the machines: {e}"))
    }

    /// The record, signed by the owner of the network.
    pub fn sign(&self, owner: &Owner) -> Result<Value, String> {
        if network_id(&owner.verify) != self.network {
            return Err("this is not the owner key of the network that the settings are for".to_string());
        }
        let body = self.body()?;
        if body.len() > MAX_RECORD_BYTES {
            return Err(format!("nothing is saved: the settings of the machines and the approvals of {} repositories are over {} KB together", self.repositories.len(), MAX_RECORD_BYTES >> 10));
        }
        let signature = owner.sign(DOMAIN_RIGHTS, &body)?;
        Ok(json!({"v": 1, "body": hex(&body), "sig": hex(&signature)}))
    }

    /// Reads a record for the network of `view`: the signature first, then the rest.
    pub fn open(envelope: &Value, view: &View) -> Result<Record, Fault> {
        let (machines, approvals) = Record::machines(envelope, view)?;
        Ok(Record { repositories: approvals_in(&approvals)?, ..machines })
    }

    /// The signed record without its approvals, and these as they stand in it.
    fn machines(envelope: &Value, view: &View) -> Result<(Record, Value), Fault> {
        let version = |value: &Value| match value["v"].as_u64() {
            Some(1) => Ok(()),
            Some(other) => Err(Fault::Later(format!("the form {other}"))),
            None => Err(damaged("they have no form")),
        };
        version(envelope)?;
        let part = |key: &str, most: usize| envelope[key].as_str().ok_or_else(|| damaged(format!("they have no {key}"))).and_then(|text| unhex(text, most).map_err(damaged));
        let (body, signature) = (part("body", MAX_RECORD_BYTES)?, part("sig", MAX_SIG_BYTES)?);
        keys::verify(&view.owner, DOMAIN_RIGHTS, &body, &signature).map_err(Fault::Signature)?;
        let value: Value = serde_json::from_slice(&body).map_err(|e| damaged(e.to_string()))?;
        version(&value)?;
        only_keys(value.as_object().ok_or_else(|| damaged("they are no object"))?, &BODY_KEYS)?;
        let network = value["network"].as_str().ok_or_else(|| damaged("they name no network"))?.to_string();
        if network != view.id() {
            return Err(Fault::OtherNetwork);
        }
        let runners = value["runners"].as_array().filter(|runners| runners.len() <= MAX_DEVICES).ok_or_else(|| damaged(format!("they have no list of at most {MAX_DEVICES} machines")))?;
        let runners = runners.iter().map(Runner::from_json).collect::<Result<Vec<_>, _>>()?;
        if runners.iter().map(|runner| &runner.id).collect::<BTreeSet<_>>().len() != runners.len() {
            return Err(damaged("they have one machine twice"));
        }
        let number = |key: &str| value[key].as_u64().ok_or_else(|| damaged(format!("they have no {key}")));
        Ok((Record { network, epoch: number("epoch")?, issued: number("issued")?, runners, repositories: Vec::new() }, value["repositories"].clone()))
    }
}

/// Whether a line of an approval opens a host and names no job. It says nothing any more, and an update of azci does not help: it is approved anew.
fn opens_for_all_jobs(approval: &Value) -> bool {
    approval["asks"].as_array().into_iter().flatten().any(|line| matches!(line["ask"].as_str(), Some("allow" | "open")) && line["of"].get("who").is_none())
}

/// The approvals of a record. One that says something unknown here could close something, so the whole record is not read.
pub(super) fn approvals_in(value: &Value) -> Result<Vec<Approval>, Fault> {
    let list = value.as_array().filter(|list| list.len() <= MAX_REPOSITORIES).ok_or_else(|| damaged(format!("they have no list of at most {MAX_REPOSITORIES} repositories")))?;
    if let Some(old) = list.iter().find(|one| opens_for_all_jobs(one)) {
        return Err(damaged(format!("an older azci wrote the approval of {}, whose hosts were open for all jobs together", one_line(old["repository"].as_str().unwrap_or("a repository"), 200))));
    }
    let list = list.iter().map(|one| Approval::deserialize(one).map_err(|e| Fault::Later(e.to_string()))).collect::<Result<Vec<_>, _>>()?;
    list.iter().try_for_each(Approval::check).map_err(damaged)?;
    if list.iter().map(|one| &one.repository).collect::<BTreeSet<_>>().len() != list.len() {
        return Err(damaged("they have one repository twice"));
    }
    Ok(list)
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub at: u64,
    pub from: String,
    pub why: Fault,
}

impl State {
    /// The notes of the machine; a machine that was never offered settings has none.
    pub fn load(home: &Home) -> Result<State, Fault> {
        let path = home.rights_state_file();
        if !there(&path)? {
            return Ok(State::default());
        }
        let bytes = read_capped(&path, 16 << 10).map_err(Fault::System)?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|e| damaged(format!("{}: {e}", path.display())))?;
        let number = |value: &Value, key: &str| value[key].as_u64().ok_or_else(|| damaged(format!("{} has no {key}", path.display())));
        let text = |value: &Value, key: &str| value[key].as_str().unwrap_or("").to_string();
        let refused = match &value["refused"] {
            Value::Null => None,
            refused => Some(Refused { at: number(refused, "at")?, from: text(refused, "from"), why: Fault::from_json(&refused["why"]) }),
        };
        Ok(State { epoch: number(&value, "epoch")?, since: number(&value, "since")?, from: text(&value, "from"), refused })
    }

    fn save(&self, home: &Home) -> Result<(), Fault> {
        let refused = self.refused.as_ref().map(|refused| json!({"at": refused.at, "from": refused.from, "why": refused.why.to_json()}));
        let value = json!({"v": 1, "epoch": self.epoch, "since": self.since, "from": self.from, "refused": refused});
        write_private(&home.rights_state_file(), value.to_string()).map_err(Fault::System)
    }
}

/// Whether a file is there; a folder that cannot be looked in is an error, not a file that is missing.
fn there(path: &Path) -> Result<bool, Fault> {
    path.try_exists().map_err(|e| Fault::System(format!("{}: {e}", path.display())))
}

fn held_envelope(home: &Home) -> Result<Option<Value>, Fault> {
    let path = home.rights_file();
    if !there(&path)? {
        return Ok(None);
    }
    let bytes = read_capped(&path, MAX_RECORD_BYTES * 3).map_err(Fault::System)?;
    serde_json::from_slice(&bytes).map(Some).map_err(|e| damaged(format!("{}: {e}", path.display())))
}

fn read(home: &Home, view: &View) -> Result<Option<Signed>, Fault> {
    let Some(envelope) = held_envelope(home)? else { return Ok(None) };
    let record = Record::open(&envelope, view)?;
    Ok(Some(Signed { record, envelope }))
}

/// Whether files of a network are here beside the one that names it: the list of its members, and the settings. A machine that has them and not that one
/// takes no job.
pub(super) fn has_rest(home: &Home) -> Result<bool, Fault> {
    Ok(there(&home.members_file())? || there(&home.rights_file())? || there(&home.rights_state_file())?)
}

/// The members. Other files of a network without its name are a network that lost a file, not a machine in no network.
fn view_of(home: &Home) -> Result<View, Fault> {
    match members::load(home).map_err(Fault::System)? {
        Some((_, view)) => Ok(view),
        None if has_rest(home)? => Err(damaged(format!("{} is missing", home.network_file().display()))),
        None => Err(Fault::NoNetwork),
    }
}

/// The highest number of settings that this machine has seen, for the list that its owner signs next.
pub fn seen(home: &Home) -> u64 {
    let noted = State::load(home).map_or(0, |state| state.epoch);
    let held = view_of(home).and_then(|view| read(home, &view)).ok().flatten().map_or(0, |held| held.record.epoch);
    noted.max(held)
}

/// The settings that this machine holds, checked again. `None`: the owner made none, or the machine is in no network. An error: there are
/// some, and this machine does not have them any more, or not yet.
pub fn load(home: &Home) -> Result<Option<Signed>, Fault> {
    let view = match view_of(home) {
        Err(Fault::NoNetwork) => return Ok(None),
        view => view?,
    };
    let found = read(home, &view)?;
    let seen = State::load(home)?.epoch.max(view.settings);
    match found {
        None if seen > 0 => Err(Fault::Gone { seen }),
        Some(found) if found.record.epoch < seen => Err(Fault::Older { version: found.record.epoch, seen }),
        found => Ok(found),
    }
}

/// The settings as they are handed to another machine; `null` when this one has none that are good.
pub fn envelope(home: &Home) -> Value {
    load(home).ok().flatten().map_or(Value::Null, |signed| signed.envelope)
}

/// The rule for the member `me` as it holds on this machine now; `None` in no network.
pub fn applied(home: &Home, me: &str) -> Result<Option<Applied>, Refusal> {
    let view = match view_of(home) {
        Err(Fault::NoNetwork) => return Ok(None),
        view => view?,
    };
    let member = Id::parse(me).and_then(|id| view.find(&id)).ok_or(Refusal::Outside)?;
    let (rule, native, version) = load(home)?.map_or_else(|| (Rule::default(), false, 0), |signed| (signed.record.rule_of(me), signed.record.native_of(me), signed.record.epoch));
    // a machine whose role this azci does not know takes nothing either
    let takes_none = match member.role {
        Role::Founder | Role::Member => false,
        Role::Agent | Role::NotKnown => true,
    };
    Ok(Some(Applied { rule, native, version, me: me.to_string(), agent: takes_none, keeper: view.founder().map(|member| member.id_text()).unwrap_or_default() }))
}

/// The one text of the file that is a yes.
const YES: &str = "on\n";

/// What the person at this machine says to native jobs of other machines: a yes only when it stands there, whatever else the file is.
pub fn native_of_members(home: &Home) -> Result<OfMembers, Refusal> {
    match std::fs::read(home.native_file()) {
        Ok(text) if text == YES.as_bytes() => Ok(OfMembers::Taken),
        Ok(_) => Ok(OfMembers::NotTaken),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(OfMembers::NotTaken),
        Err(e) => Err(Fault::System(crate::fsio::io_error(&home.native_file(), &e)).into()),
    }
}

/// Writes down what the person at this machine says.
pub fn set_native_of_members(home: &Home, says: OfMembers) -> Result<(), String> {
    let file = home.native_file();
    match says {
        OfMembers::Taken => crate::private::write(&file, YES).map_err(|e| crate::fsio::io_error(&file, &e)),
        OfMembers::NotTaken => match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(crate::fsio::io_error(&file, &e)),
            _ => Ok(()),
        },
    }
}

/// [`native_of_members`] for this machine and this process.
pub fn native_of_members_here() -> Result<OfMembers, Refusal> {
    home_in_network()?.map_or(Ok(OfMembers::NotTaken), |home| native_of_members(&home))
}

/// The folder of the network of this machine. Most machines are in none: they are not asked for a key.
pub(super) fn home_in_network() -> Result<Option<Home>, Refusal> {
    let dir = Home::dir_in(&|name| std::env::var(name).ok()).map_err(Fault::System)?;
    let home = Home::without_keyring(dir);
    if !there(&home.network_file())? && !has_rest(&home)? {
        return Ok(None);
    }
    Home::open_quietly().map(Some).map_err(|why| Fault::System(why).into())
}

/// [`applied`] for this machine and this process.
pub fn here() -> Result<Option<Applied>, Refusal> {
    let Some(home) = home_in_network()? else { return Ok(None) };
    let view = view_of(&home)?;
    // a key that is gone makes the machine a stranger, not one with the defaults
    let me = members::own(&home, &view).map_err(Fault::System)?.map(|member| member.id_text()).ok_or(Refusal::Outside)?;
    applied(&home, &me)
}

/// Whether the machine with this id is in the network of this one now.
pub fn is_member(id: &str) -> Result<(), Refusal> {
    let home = home_in_network()?.ok_or(Refusal::Unreadable(Fault::NoNetwork))?;
    is_member_in(&home, id)
}

fn is_member_in(home: &Home, id: &str) -> Result<(), Refusal> {
    let view = view_of(home)?;
    Id::parse(id).and_then(|id| view.find(&id).map(|_| ())).ok_or(Refusal::NoMember)
}

/// The machine called `name` as this one knows it: what a sender asks before it sends.
pub fn of_named(name: &str) -> Result<Standing, Refusal> {
    home_in_network()?.map_or(Ok(Standing::NoNetwork), |home| of_named_in(&home, name))
}

fn of_named_in(home: &Home, name: &str) -> Result<Standing, Refusal> {
    let id = view_of(home)?.named(name).map(|member| member.id_text());
    match id {
        // the list went away between the two looks
        Some(id) => Ok(Standing::Member(applied(home, &id)?.ok_or(Fault::NoNetwork)?)),
        None => Ok(Standing::Stranger),
    }
}

fn alone(home: &Home) -> Result<crate::fsio::Lock, Fault> {
    home.ensure().map_err(Fault::System)?;
    let lock = lock_file_for(&home.dir.join("rights.lock"), LOCK_WAIT).map_err(Fault::System)?;
    lock.ok_or_else(|| Fault::System("another azci writes them now".to_string()))
}

fn keep(home: &Home, envelope: &Value, epoch: u64, from: &str) -> Result<(), Fault> {
    // the record goes first: a job that is judged between the two finds a good one, above the floor
    write_private(&home.rights_file(), envelope.to_string()).map_err(Fault::System)?;
    let since = State::load(home).ok().filter(|state| state.epoch == epoch).map_or_else(now_s, |state| state.since);
    State { epoch, since, from: from.to_string(), refused: None }.save(home)
}

/// What came of settings that were offered, with their number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Offered {
    Taken(u64),
    /// The machine had these.
    Held(u64),
}

/// Offers settings to this machine; `from` is the name of the machine that brought them. What is refused is noted and changes nothing.
pub fn offer(home: &Home, envelope: &Value, from: &str) -> Result<Offered, Fault> {
    let _alone = alone(home)?;
    let view = view_of(home)?;
    let held = read(home, &view).ok().flatten();
    let state = State::load(home);
    let checked = Record::open(envelope, &view).and_then(|record| {
        let noted = state.as_ref().map_or(0, |state| state.epoch);
        let seen = noted.max(view.settings).max(held.as_ref().map_or(0, |held| held.record.epoch));
        if record.epoch < seen {
            return Err(Fault::Older { version: record.epoch, seen });
        }
        match &held {
            Some(held) if held.record.epoch == record.epoch && held.record != record => Err(Fault::Twice { version: record.epoch }),
            // notes that cannot be read are written again
            Some(held) if held.record == record && state.is_ok() => Ok(Offered::Held(record.epoch)),
            Some(_) | None => Ok(Offered::Taken(record.epoch)),
        }
    });
    match checked {
        Ok(Offered::Taken(epoch)) => keep(home, envelope, epoch, from).map(|()| Offered::Taken(epoch)),
        Ok(Offered::Held(epoch)) => Ok(Offered::Held(epoch)),
        Err(why) => {
            // notes that cannot be read stay as they are: they stop the jobs until good settings come
            if let Ok(mut state) = state {
                state.refused = Some(Refused { at: now_s(), from: from.to_string(), why: why.clone() });
                state.save(home)?;
            }
            Err(why)
        }
    }
}

/// Changes the settings on the machine that holds the owner key: `change` gets the record as it is, and what it leaves is signed with the
/// next number and kept, unless it says why not. A change of the other part than `part` is none. Machines that left the list go out of it. Settings that
/// cannot be read are not taken for none: [`start_anew`].
pub fn commit(home: &Home, owner: &Owner, part: Part, change: impl FnOnce(&mut Record) -> Result<(), String>) -> Result<Signed, String> {
    let _alone = alone(home)?;
    let view = view_of(home)?;
    let before = load(home)?.map_or_else(|| Record::empty(&view), |held| held.record);
    let mut record = before.clone();
    change(&mut record)?;
    match part {
        Part::Machines => record.repositories = before.repositories,
        Part::Repositories => record.runners = before.runners,
    }
    sign_next(home, owner, &view, record)
}

/// What stands in the settings that [`start_anew`] signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Anew {
    /// The settings could be read. Every machine is at the defaults, and the approvals stay.
    Defaults,
    /// An approval could not be read. What the owner decided for the machines could, and it stays: the defaults give every secret to every machine.
    MachinesStay,
    /// Nothing could be read. Every machine is at the defaults, and nothing is approved.
    NothingLeft,
}

impl Anew {
    pub fn tag(self) -> &'static str {
        match self {
            Anew::Defaults => "approvals",
            Anew::MachinesStay => "machines",
            Anew::NothingLeft => "nothing",
        }
    }
}

/// What the owner decided for the machines, from settings that cannot be read as a whole, with the approvals when it is not these that cannot be read.
/// Settings that are older than what this machine has seen do not count here either.
fn machines_left(home: &Home, view: &View) -> Result<Record, Fault> {
    let envelope = held_envelope(home)?.ok_or(Fault::Gone { seen: view.settings })?;
    let (machines, approvals) = Record::machines(&envelope, view)?;
    // the list of the members is signed and has the number too: notes that are damaged take nothing away
    let seen = State::load(home).map_or(0, |state| state.epoch).max(view.settings);
    if machines.epoch < seen {
        return Err(Fault::Older { version: machines.epoch, seen });
    }
    // drop: a person asks for this where the settings cannot be read; an approval that goes closes hosts and opens none
    Ok(Record { repositories: approvals_in(&approvals).unwrap_or_default(), ..machines })
}

/// Signs the defaults for every machine. Where the settings here cannot be read any more, it signs what is left of them ([`Anew`]).
pub fn start_anew(home: &Home, owner: &Owner) -> Result<(Signed, Anew), String> {
    let _alone = alone(home)?;
    let view = view_of(home)?;
    let (record, anew) = match load(home) {
        Ok(held) => (Record { repositories: held.map_or_else(Vec::new, |held| held.record.repositories), ..Record::empty(&view) }, Anew::Defaults),
        Err(_) => match machines_left(home, &view) {
            Ok(machines) => (machines, Anew::MachinesStay),
            Err(_) => (Record::empty(&view), Anew::NothingLeft),
        },
    };
    Ok((sign_next(home, owner, &view, record)?, anew))
}

/// Signs `record` with the next number and keeps it, and signs the list with that number: whoever has the list knows then that older
/// settings do not count any more.
fn sign_next(home: &Home, owner: &Owner, view: &View, mut record: Record) -> Result<Signed, String> {
    let is_member = |id: &String| Id::parse(id).is_some_and(|id| view.find(&id).is_some());
    record.runners.retain(|runner| is_member(&runner.id));
    for runner in &mut record.runners {
        if let Some(senders) = &mut runner.rule.senders {
            senders.retain(is_member);
        }
    }
    (record.epoch, record.issued) = (seen(home).max(view.settings) + 1, now_s());
    let envelope = record.sign(owner)?;
    // what a member would refuse is not kept here either
    Record::open(&envelope, view)?;
    let me = members::own(home, view)?.map(|member| member.name.clone()).unwrap_or_default();
    keep(home, &envelope, record.epoch, &me)?;
    let (network, _) = members::load(home)?.ok_or("this machine is in no network")?;
    network.note_settings(owner, record.epoch)?;
    Ok(Signed { record, envelope })
}

/// The part of a pong about the settings: which ones this machine follows, since when, and what it takes. Only the machine itself says so.
/// `epoch` is there also when the settings cannot be read, so that the other machine hands them over; `fault` says why then.
pub fn pong_part(home: &Home, me: &str) -> Value {
    let since = State::load(home).map_or(0, |state| state.since);
    match applied(home, me) {
        Ok(Some(applied)) => json!({
            "epoch": applied.version, "since": since, "builds": applied.rule.builds, "tests": applied.rule.tests,
            "native": NativeJobs::of(applied.native, native_of_members(home).unwrap_or(OfMembers::NotTaken)).tag(),
            "heavy": HeavyRuns::of(&applied.rule, Size::here()).tag(), "compute": compute_hardware().tag(), "fault": Value::Null, "refuses": Value::Null,
        }),
        Ok(None) => json!({"epoch": 0, "since": 0, "fault": Fault::NoNetwork.to_json()}),
        Err(Refusal::Unreadable(fault)) => json!({"epoch": 0, "since": 0, "fault": fault.to_json()}),
        Err(refusal) => json!({"epoch": 0, "since": 0, "fault": Fault::Unknown.to_json(), "refuses": refusal.to_json()}),
    }
}

/// The lines of `azci status`: which settings this machine follows, and the last ones it refused.
pub fn status_lines(home: &Home) -> Vec<String> {
    let mut lines = Vec::new();
    let state = State::load(home);
    match (&load(home), &state) {
        (Ok(Some(signed)), Ok(state)) => lines.push(format!("follows version {} since {}", signed.record.epoch, crate::clock::iso_time(state.since * 1000))),
        (Ok(None), Ok(_)) => lines.push("the defaults (the owner of the network made none)".to_string()),
        (Err(why), _) | (Ok(_), Err(why)) => lines.push(format!("no job runs here: {why}")),
    }
    if let Some(refused) = state.ok().and_then(|state| state.refused) {
        let from = if refused.from.is_empty() { String::new() } else { format!(" from {}", refused.from) };
        lines.push(format!("refused settings{from} at {}: {}", crate::clock::iso_time(refused.at.saturating_mul(1000)), refused.why));
    }
    lines
}

/// [`status_lines`] in JSON.
pub fn status_json(home: &Home) -> Value {
    let (state, epoch, fault) = match (load(home), State::load(home)) {
        (Ok(found), Ok(state)) => (state, found.map_or(0, |signed| signed.record.epoch), Value::Null),
        (Err(why), Ok(state)) => (state, 0, json!({"tag": why.to_json(), "text": why.to_string()})),
        (Ok(_) | Err(_), Err(why)) => (State::default(), 0, json!({"tag": why.to_json(), "text": why.to_string()})),
    };
    let refused = state.refused.as_ref().map(|refused| json!({"at": refused.at, "from": refused.from, "tag": refused.why.to_json(), "text": refused.why.to_string()}));
    json!({"version": epoch, "since": state.since, "from": state.from, "error": fault, "refused": refused})
}

#[cfg(test)]
#[path = "rights_test.rs"]
mod tests;
