//! More than one database for a site, and the caps of its relay: the advanced part of the Databases page. It is closed until a person
//! opens it, and a site that never opens it has one database.
//!
//! The topology that is edited is a copy ([`AdvUi::edit`]); Save writes the passwords that were typed, then the topology with the next
//! epoch, on every server of the network. The rules are the ones of azproxy ([`Topology::check`]).

use std::collections::BTreeMap;

use azproxy::relay::{
    backend::TlsMode,
    topology::config::{even_map, Kind, Node, Role, Topology},
};
use azworkspace_core::{stalwart_plan::Secret, words::Words};
use serde_json::Value;

use crate::ws_site_backend::{Said, SiteBackend};

/// The setting of a relay that is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Setting {
    pub(crate) name: String,
    pub(crate) value: u64,
    pub(crate) usual: u64,
    pub(crate) least: u64,
    pub(crate) most: u64,
}

/// A server of the database, as the proxies see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeState {
    pub(crate) up: bool,
    pub(crate) writable: bool,
    /// The proxies that do not reach it, when others do.
    pub(crate) unseen_by: Vec<String>,
    pub(crate) lag_ms: Option<u64>,
    pub(crate) latency_ms: u64,
    pub(crate) served: u64,
}

/// What the servers hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Held {
    pub(crate) settings: Vec<Setting>,
    pub(crate) secret_columns: String,
    /// The topology; one server and epoch 0 for a site with one database.
    pub(crate) topology: Topology,
    pub(crate) nodes: BTreeMap<String, NodeState>,
    /// Why a proxy does not use the topology of its file, with the name of the proxy.
    pub(crate) trouble: Option<String>,
    /// The proxies that have another topology than the one that is shown.
    pub(crate) apart: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdvField {
    Name,
    Address,
    Password,
    Shard,
    Lag,
    Claim,
    Columns,
    /// The administrator of the database, for one switch, and the password.
    Admin,
    AdminPassword,
    /// The number of a setting, by its place in the list.
    Setting(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AdvAct {
    /// Opens or closes the part.
    Toggle,
    Look,
    Kind(Kind),
    Role(Role),
    /// The rows are on their shards already, so the map may give keys to several servers.
    Moved(bool),
    Add,
    Remove(String),
    Save,
    /// Asks before a switch of the primary.
    Promote(String),
    /// Switches; `true` for a primary that is gone.
    Switch(bool),
    /// Closes the question.
    Back,
    /// Takes back what was typed and not saved.
    Undo,
    /// Gives the servers that missed a change the topology that is shown.
    Tell,
    SaveSettings,
}

impl AdvAct {
    /// Whether the act ends in a change on the servers.
    pub(crate) fn changes_servers(&self) -> bool {
        matches!(self, AdvAct::Save | AdvAct::Promote(_) | AdvAct::Switch(_) | AdvAct::Tell | AdvAct::SaveSettings)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AdvUi {
    pub(crate) open: bool,
    /// The site that everything below belongs to.
    pub(crate) host: Option<String>,
    pub(crate) held: Option<Held>,
    pub(crate) edit: Topology,
    /// Something in `edit` is not on the servers yet.
    pub(crate) dirty: bool,
    pub(crate) moved: bool,
    pub(crate) role: Role,
    /// The replica the question is about.
    pub(crate) asking: Option<String>,
    pub(crate) texts: BTreeMap<&'static str, String>,
    pub(crate) numbers: Vec<String>,
    pub(crate) password: Secret,
    pub(crate) admin_password: Secret,
    /// The passwords that were typed and are not on the servers yet, by the name of their secret.
    pub(crate) passwords: Vec<(String, Secret)>,
}

impl Default for AdvUi {
    fn default() -> AdvUi {
        AdvUi { open: false, host: None, held: None, edit: Topology::default(), dirty: false, moved: false, role: Role::Replica, asking: None, texts: BTreeMap::new(), numbers: Vec::new(), password: Secret::new(""), admin_password: Secret::new(""), passwords: Vec::new() }
    }
}

const fn slot(field: AdvField) -> &'static str {
    match field {
        AdvField::Name => "name",
        AdvField::Address => "address",
        AdvField::Shard => "shard",
        AdvField::Lag => "lag",
        AdvField::Claim => "claim",
        AdvField::Columns => "columns",
        AdvField::Admin => "admin",
        AdvField::Password | AdvField::AdminPassword | AdvField::Setting(_) => "",
    }
}

impl AdvUi {
    pub(crate) fn text(&self, field: AdvField) -> &str {
        match field {
            AdvField::Password => self.password.expose(),
            AdvField::AdminPassword => self.admin_password.expose(),
            AdvField::Setting(at) => self.numbers.get(at).map_or("", String::as_str),
            _ => self.texts.get(slot(field)).map_or("", String::as_str),
        }
    }

    pub(crate) fn set(&mut self, field: AdvField, text: &str) {
        match field {
            AdvField::Password => self.password = Secret::new(text),
            AdvField::AdminPassword => self.admin_password = Secret::new(text),
            AdvField::Setting(at) => {
                if let Some(number) = self.numbers.get_mut(at) {
                    *number = text.to_string();
                }
            }
            _ => {
                self.texts.insert(slot(field), text.to_string());
            }
        }
    }

    /// Whether numbers or columns were typed that are not on the servers.
    fn has_new_settings(&self) -> bool {
        self.held.as_ref().is_some_and(|held| self.text(AdvField::Columns) != held.secret_columns || held.settings.iter().zip(&self.numbers).any(|(setting, text)| setting.value.to_string() != *text))
    }

    /// Whether servers or passwords were typed that are not on the servers.
    fn has_new_servers(&self) -> bool {
        let rules = self.held.as_ref().is_some_and(|held| held.topology.max_lag_s.to_string() != self.text(AdvField::Lag) || held.topology.shard_claim.as_deref().unwrap_or("") != self.text(AdvField::Claim));
        rules || self.dirty || !self.passwords.is_empty() || !self.password.expose().is_empty() || [AdvField::Name, AdvField::Address].iter().any(|field| !self.text(*field).is_empty())
    }

    /// Takes what the servers hold. What a person typed stays when `servers` or `settings` say so.
    fn take(&mut self, held: Held, keep_servers: bool, keep_settings: bool) {
        if !keep_servers {
            self.edit = held.topology.clone();
            self.texts.retain(|name, _| *name == "columns");
            self.texts.insert("lag", held.topology.max_lag_s.to_string());
            self.texts.insert("claim", held.topology.shard_claim.clone().unwrap_or_default());
            (self.dirty, self.moved, self.password) = (false, false, Secret::new(""));
            self.passwords.clear();
        }
        if !keep_settings {
            self.numbers = held.settings.iter().map(|setting| setting.value.to_string()).collect();
            self.texts.insert("columns", held.secret_columns.clone());
        }
        (self.asking, self.admin_password) = (None, Secret::new(""));
        self.held = Some(held);
    }
}

/// A call to the servers. A password in it is wiped when it is dropped, and no debug text shows it ([`Secret`]).
#[derive(Clone, Debug)]
pub(crate) enum AdvCall {
    Look,
    Save { topology: Topology, passwords: Vec<(String, Secret)>, moved: bool },
    Settings(Vec<String>),
    Tell(Topology),
    Promote { name: String, lost: bool, admin: Option<(String, Secret)> },
}

impl AdvCall {
    pub(crate) fn is_change(&self) -> bool {
        !matches!(self, AdvCall::Look)
    }
}

/// What a call came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Nothing was asked of the servers but how they are.
    Looked,
    /// No server took the change.
    Refused,
    /// At least one server has other servers of the database now.
    Servers,
    /// At least one server has other caps now.
    Settings,
}

#[derive(Clone, Debug)]
pub(crate) struct AdvAnswer {
    pub(crate) end: End,
    pub(crate) held: Result<Held, Words>,
    /// What to tell; the notes of a switch, or the servers that missed the call.
    pub(crate) tell: Option<Words>,
}

fn roles_of(kind: Kind) -> &'static [Role] {
    match kind {
        Kind::Single => &[Role::Primary],
        Kind::Replicas => &[Role::Replica],
        Kind::MultiPrimary => &[Role::Member],
        Kind::Sharded => &[Role::Primary, Role::Replica, Role::Router],
    }
}

/// The roles that a server that is added can have.
pub(crate) fn choices(kind: Kind) -> &'static [Role] {
    roles_of(kind)
}

/// The name of the secret of a server: `DB_` and its name in capitals.
fn secret_name(name: &str) -> String {
    let word: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("DB_{word}")
}

/// Fits the roles of the servers to another kind of topology.
fn change_kind(topology: &mut Topology, kind: Kind) {
    topology.kind = kind;
    // The primary stays the first one: it has the rows.
    topology.nodes.sort_by_key(|node| node.role == Role::Replica);
    if kind != Kind::Sharded {
        (topology.shard_claim, topology.shard_map) = (None, Vec::new());
        topology.shard_args.clear();
    }
    for (at, node) in topology.nodes.iter_mut().enumerate() {
        node.role = match kind {
            Kind::MultiPrimary => Role::Member,
            Kind::Single | Kind::Replicas if at > 0 => Role::Replica,
            Kind::Sharded | Kind::Single | Kind::Replicas => Role::Primary,
        };
        node.shard = if kind == Kind::Sharded { format!("s{}", at + 1) } else { String::new() };
    }
    if kind == Kind::Single {
        topology.nodes.truncate(1);
    }
}

fn wrong(why: String) -> Words {
    Words::new("azworkspace-site-failed").arg("why", why)
}

fn add(st: &mut AdvUi) -> Result<(), Words> {
    let (name, address) = (st.text(AdvField::Name).trim().to_string(), st.text(AdvField::Address).trim().to_string());
    if st.password.expose().is_empty() {
        return Err(Words::new("azworkspace-advdb-no-password"));
    }
    let mut node = Node::new(&name, &address, &secret_name(&name));
    node.role = if roles_of(st.edit.kind).contains(&st.role) { st.role } else { roles_of(st.edit.kind)[0] };
    if st.edit.kind == Kind::Sharded && node.role != Role::Router {
        node.shard = st.text(AdvField::Shard).trim().to_string();
    }
    // The servers of one database are reached the same way: the authority of the first one counts.
    node.tls = st.edit.nodes.first().map_or(TlsMode::VerifySystem, |first| first.tls.clone());
    if let Some(first) = st.edit.nodes.first() {
        let known = azproxy::relay::backend::DbAddress::parse(node.engine(), &address).map_err(|error| wrong(error.to_string()))?;
        node.address = known.to_text();
        if st.edit.nodes.iter().any(|one| one.name == name || one.address == node.address) || first.engine() != node.engine() {
            return Err(Words::new("azworkspace-advdb-same-server"));
        }
    }
    if !azproxy::relay::topology::config::valid_name(&name) {
        return Err(Words::new("azworkspace-advdb-name-invalid"));
    }
    // "db2" and "DB2" would share one secret, and a server that is in use would lose its password.
    let of_before = st.held.iter().flat_map(|held| &held.topology.nodes);
    if st.edit.nodes.iter().chain(of_before).any(|one| one.secret_name == node.secret_name && one.name != name) {
        return Err(Words::new("azworkspace-advdb-name-taken"));
    }
    let password = std::mem::replace(&mut st.password, Secret::new(""));
    st.passwords.push((node.secret_name.clone(), password));
    st.edit.nodes.push(node);
    for field in ["name", "address", "shard"] {
        st.texts.remove(field);
    }
    st.dirty = true;
    Ok(())
}

/// The topology that Save sends.
fn ready(st: &AdvUi) -> Result<Topology, Words> {
    let mut topology = st.edit.clone();
    topology.epoch = topology.epoch.saturating_add(1);
    topology.max_lag_s = st.text(AdvField::Lag).trim().parse().ok().filter(|lag| (1..=3_600).contains(lag)).ok_or_else(|| Words::new("azworkspace-advdb-lag-invalid"))?;
    if topology.kind == Kind::Sharded {
        let claim = st.text(AdvField::Claim).trim();
        topology.shard_claim = (!claim.is_empty()).then(|| claim.to_string());
        let shards = topology.shards();
        // Buckets that have a home stay there: another map would look for rows where they are not.
        let mapped: std::collections::BTreeSet<&str> = topology.shard_map.iter().map(|range| range.shard.as_str()).collect();
        if mapped.is_empty() {
            // Without the word that the rows were moved, every key stays with the server of before: azproxy refuses another map.
            topology.shard_map = even_map(if st.moved { &shards } else { shards.get(..1).unwrap_or(&[]) });
        } else if mapped.iter().any(|shard| !shards.iter().any(|one| one == shard)) {
            return Err(Words::new("azworkspace-advdb-map-fixed"));
        }
    }
    topology.check().map_err(wrong)?;
    Ok(topology)
}

/// What a button does: a call for the servers, or nothing.
pub(crate) fn update(st: &mut AdvUi, act: AdvAct, may: bool, has_topologies: bool) -> Result<Option<AdvCall>, Words> {
    let changes = !matches!(act, AdvAct::Toggle | AdvAct::Look | AdvAct::Back | AdvAct::Undo);
    if changes && !may {
        return Err(Words::new("azworkspace-databases-not-allowed"));
    }
    if changes && !has_topologies && act != AdvAct::SaveSettings {
        return Err(Words::new("azworkspace-advdb-not-yet"));
    }
    match act {
        AdvAct::Toggle => {
            st.open = !st.open;
            return Ok((st.open && st.held.is_none()).then_some(AdvCall::Look));
        }
        AdvAct::Look => return Ok(Some(AdvCall::Look)),
        AdvAct::Kind(kind) => {
            if st.edit.kind != kind {
                change_kind(&mut st.edit, kind);
                // Said about another topology.
                st.moved = false;
                st.role = roles_of(kind)[0];
                st.dirty = true;
            }
        }
        AdvAct::Role(role) => st.role = role,
        AdvAct::Moved(on) => st.moved = on,
        AdvAct::Add => add(st)?,
        AdvAct::Remove(name) => {
            if st.edit.node(&name).is_some_and(|node| node.role == Role::Primary && st.edit.kind != Kind::Sharded) {
                return Err(Words::new("azworkspace-advdb-primary-stays"));
            }
            st.edit.nodes.retain(|node| node.name != name);
            st.dirty = true;
        }
        AdvAct::Save => {
            let topology = ready(st)?;
            return Ok(Some(AdvCall::Save { topology, passwords: st.passwords.clone(), moved: st.moved }));
        }
        AdvAct::Promote(name) => {
            if st.dirty {
                return Err(Words::new("azworkspace-advdb-save-first"));
            }
            st.asking = Some(name);
        }
        AdvAct::Switch(lost) => {
            let password = std::mem::replace(&mut st.admin_password, Secret::new(""));
            let user = st.text(AdvField::Admin).trim().to_string();
            let admin = (!user.is_empty()).then_some((user, password));
            return Ok(st.asking.take().map(|name| AdvCall::Promote { name, lost, admin }));
        }
        AdvAct::Tell => {
            if st.dirty {
                return Err(Words::new("azworkspace-advdb-save-first"));
            }
            return Ok(st.held.as_ref().map(|held| AdvCall::Tell(held.topology.clone())));
        }
        AdvAct::Undo => {
            if let Some(held) = st.held.clone() {
                let keep = st.has_new_settings();
                st.take(held, false, keep);
            }
        }
        AdvAct::Back => (st.asking, st.admin_password) = (None, Secret::new("")),
        AdvAct::SaveSettings => {
            let held = st.held.clone().unwrap_or_default();
            let mut words = Vec::new();
            for (setting, text) in held.settings.iter().zip(&st.numbers) {
                let value: u64 = text.trim().parse().ok().filter(|value| (setting.least..=setting.most).contains(value)).ok_or_else(|| {
                    Words::new("azworkspace-advdb-range").arg("name", setting.name.as_str()).arg("least", setting.least).arg("most", setting.most)
                })?;
                if value != setting.value {
                    words.push(format!("{}={value}", setting.name));
                }
            }
            let columns: String = st.text(AdvField::Columns).split(',').map(str::trim).filter(|column| !column.is_empty()).collect::<Vec<_>>().join(",");
            if columns != held.secret_columns {
                words.push(format!("secret_columns={columns}"));
            }
            return Ok((!words.is_empty()).then_some(AdvCall::Settings(words)));
        }
    }
    Ok(None)
}

/// The answer of the first server that gave one; its reason when none did.
fn first(said: &[Said]) -> Result<&Value, Words> {
    said.iter().find_map(|one| one.result.as_ref().ok()).ok_or_else(|| said.iter().find_map(|one| one.result.as_ref().err()).map_or_else(|| Words::new("azworkspace-pages-backend-unreachable"), |why| wrong(why.clone())))
}

/// The topology with the highest epoch, and the servers with a lower one: they missed a switch or a change.
fn newest(said: &[Said]) -> Result<(&Value, Vec<&str>), Words> {
    let mut newest = first(said)?;
    for answer in said.iter().filter_map(|one| one.result.as_ref().ok()) {
        if number(answer, "epoch") > number(newest, "epoch") {
            newest = answer;
        }
    }
    let apart = said.iter().filter(|one| one.result.as_ref().is_ok_and(|answer| number(answer, "epoch") < number(newest, "epoch"))).map(|one| one.server.as_str()).collect();
    Ok((newest, apart))
}

/// The servers that missed a call.
fn missed(said: &[Said]) -> Option<Words> {
    let names: Vec<&str> = said.iter().filter(|one| one.result.is_err()).map(|one| one.server.as_str()).collect();
    let why = said.iter().find_map(|one| one.result.as_ref().err())?;
    Some(Words::new("azworkspace-advdb-missed").arg("servers", names.join(", ")).arg("why", why.as_str()))
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// Puts the looks of the proxies at the servers together: a server is up when one proxy reaches it, and the one that does not is named.
pub(crate) fn nodes_of(said: &[Said]) -> BTreeMap<String, NodeState> {
    let mut out: BTreeMap<String, NodeState> = BTreeMap::new();
    for (proxy, value) in said.iter().filter_map(|one| Some((&one.server, one.result.as_ref().ok()?))) {
        for node in value["nodes"].as_array().into_iter().flatten().take(64) {
            let state = out.entry(node["name"].as_str().unwrap_or("").to_string()).or_default();
            if node["up"] == true {
                state.up = true;
            } else {
                state.unseen_by.push(proxy.clone());
            }
            state.writable |= node["writable"] == true;
            state.lag_ms = state.lag_ms.max(node["lag_ms"].as_u64());
            state.latency_ms = state.latency_ms.max(number(node, "latency_ms"));
            state.served += number(node, "served");
        }
    }
    out
}

fn look(backend: &dyn SiteBackend, network: &str, host: &str) -> Result<Held, Words> {
    let settings = backend.relay(network, host, &["settings"], None)?;
    // A site without a database is an answer too: azproxy refuses with these words (relay/settings.rs).
    if !settings.is_empty() && settings.iter().all(|one| one.result.as_ref().is_err_and(|why| why.contains("no database yet"))) {
        return Ok(Held::default());
    }
    let settings = first(&settings)?;
    let topologies = backend.relay(network, host, &["topology"], None)?;
    let (topology, apart) = newest(&topologies)?;
    let mut held = Held { secret_columns: settings["secret_columns"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(","), ..Held::default() };
    held.settings = settings["settings"].as_array().into_iter().flatten().take(64).map(|row| Setting { name: row["name"].as_str().unwrap_or("").to_string(), value: number(row, "value"), usual: number(row, "usual"), least: number(row, "least"), most: number(row, "most") }).collect();
    if number(topology, "epoch") == 0 {
        // One database: the address of the relay is the first server of whatever comes.
        let mut node = Node::new("db1", settings["address"].as_str().unwrap_or(""), settings["secret_name"].as_str().unwrap_or(""));
        node.tls = TlsMode::parse(settings["tls"].as_str().unwrap_or("")).unwrap_or_default();
        held.topology = Topology { epoch: 0, nodes: vec![node], ..Topology::default() };
    } else {
        held.topology = azproxy::relay::topology::command::from_json(topology).map_err(wrong)?;
        let said = backend.relay(network, host, &["nodes"], None)?;
        // The same number and other servers: no switch explains that, and nobody can say here which one is right.
        let rivals: Vec<&str> = topologies.iter().filter(|one| one.result.as_ref().is_ok_and(|answer| answer != topology && number(answer, "epoch") == number(topology, "epoch"))).map(|one| one.server.as_str()).collect();
        held.trouble = (!rivals.is_empty()).then(|| format!("{}: another topology with the same epoch", rivals.join(", "))).or_else(|| said.iter().find_map(|one| Some(format!("{}: {}", one.server, one.result.as_ref().ok()?["trouble"].as_str()?))));
        held.nodes = nodes_of(&said);
    }
    held.apart = (!apart.is_empty()).then(|| apart.join(", "));
    Ok(held)
}

/// What the servers said to a change: whether one of them took it, and what to tell.
fn ended(said: &[Said], done: End) -> (End, Words) {
    let warning = said.iter().find_map(|one| one.result.as_ref().ok()?["warning"].as_str());
    match (said.iter().any(|one| one.result.is_ok()), missed(said), warning) {
        (true, None, None) => (done, Words::new("azworkspace-advdb-saved")),
        (true, None, Some(warning)) => (done, Words::new("azworkspace-advdb-saved-warning").arg("warning", warning)),
        (true, Some(words), _) => (done, words),
        (false, words, _) => (End::Refused, words.unwrap_or_else(|| Words::new("azworkspace-pages-backend-unreachable"))),
    }
}

/// Runs a call and looks again. Blocking: on a worker.
pub(crate) fn run(backend: &dyn SiteBackend, network: &str, host: &str, call: AdvCall) -> AdvAnswer {
    let refused = |words: Words| (End::Refused, Some(words));
    let of = |said: Result<Vec<Said>, Words>, done: End| match said {
        Ok(said) => {
            let (end, words) = ended(&said, done);
            (end, Some(words))
        }
        Err(words) => refused(words),
    };
    let (end, tell) = match call {
        AdvCall::Look => (End::Looked, None),
        AdvCall::Save { topology, passwords, moved } => match passwords.iter().try_for_each(|(name, value)| backend.secret(network, host, name, value)) {
            Err(words) => refused(words),
            Ok(()) if topology.kind == Kind::Single => of(backend.relay(network, host, &["topology", "remove"], None), End::Servers),
            Ok(()) => of(backend.relay(network, host, if moved { &["topology", "set", "--moved"] } else { &["topology", "set"] }, Some(&Secret::new(&topology.to_toml()))), End::Servers),
        },
        // With --moved, because another primary is what they missed.
        AdvCall::Tell(topology) => of(backend.relay(network, host, &["topology", "set", "--moved"], Some(&Secret::new(&topology.to_toml()))), End::Servers),
        AdvCall::Settings(words) => {
            let line: Vec<&str> = std::iter::once("settings").chain(words.iter().map(String::as_str)).collect();
            of(backend.relay(network, host, &line, None), End::Settings)
        }
        AdvCall::Promote { name, lost, admin } => match backend.promote(network, host, &name, lost, admin.as_ref().map(|(user, password)| (user.as_str(), password))) {
            Err(words) => refused(words),
            Ok((notes, missed)) => {
                let words = if missed.is_empty() { Words::new("azworkspace-advdb-promoted") } else { Words::new("azworkspace-advdb-promoted-missed").arg("servers", missed.join(", ")) };
                (End::Servers, Some(words.arg("name", name.as_str()).arg("notes", notes.join(". "))))
            }
        },
    };
    AdvAnswer { end, held: look(backend, network, host), tell }
}

/// Takes the answer. How a change ended is told by the page itself (`SiteUi::told`); this gives the reason when the servers could not be
/// asked how they are now. What is typed stays, unless it is on the servers.
pub(crate) fn apply(st: &mut AdvUi, answer: AdvAnswer) -> Option<Words> {
    let held = match answer.held {
        Ok(held) => held,
        Err(words) => {
            if answer.end == End::Servers {
                // They are on the servers, and must not be sent again with the next change.
                st.passwords.clear();
                (st.dirty, st.moved) = (false, false);
            }
            return Some(words);
        }
    };
    let (servers, settings) = (st.has_new_servers(), st.has_new_settings());
    match answer.end {
        End::Looked | End::Refused => st.take(held, servers, settings),
        End::Servers => st.take(held, false, settings),
        End::Settings => st.take(held, servers, false),
    }
    None
}

#[cfg(test)]
#[path = "ws_advdb_test.rs"]
mod ws_advdb_test;
