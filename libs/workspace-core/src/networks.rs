//! Networks: named sets of machines that work together, administered the way teams are.
//!
//! A **network** has a name, a kind and members, and the members are servers of the workspace. A Pages
//! network is the network of `azproxy`: the proxies on its servers get the same pages (at most 15). A Runners
//! network is the mesh of `azci`: its members are the machines that run the company's builds. One azproxy runs on a
//! server, however many networks the server is in; a server is put into a network only when the program is on it
//! ([`crate::installs::ProgramRecord`]), and the network names the machine by the name the program goes by.
//! The network that a server joins without anybody asking for one is made when it is missing ([`Workspace::ensure_first_network`]): `default` for
//! Pages, as `azproxy install` has it, and `main` for the runners. While there is exactly one network of a kind it is not shown
//! ([`Workspace::networks_shown`]).
//!
//! As with groups, a command checks who acts first (the role that manages servers, the existing check), then the
//! shape, then the caps, changes nothing when it refuses, and raises `rev`. A refusal is [`Words`]. What the
//! machines have to do for a change is not done here: [`Workspace::network_sync`] says what the network should be, and
//! a backend ([`crate::pages_backend::PagesBackend`]) makes the machines match. The networks of a Pages kind live in the
//! owner's folder of `azproxy` in the end; what is saved here is the last thing read from there
//! ([`Workspace::note_networks`]), so that the screens have something to show when the machines do not answer.
//!
//! Which pages a network hosts, and which networks serve a page, are questions here
//! ([`Workspace::pages_on_network`], [`Workspace::networks_of_page`]); a page picks its networks in
//! [`crate::pages_net`]. The saved data has no clock and no secret.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Added, Id, ServerRole, Workspace},
    checks::Level,
    cli_line::Line,
    installs::Program,
    limits::Limits,
    pages::{Page, PageMode, PagesCtx},
    words::{Outcome, Words},
};

/// The longest name of a network, in bytes (the name `azproxy` takes).
pub const NETWORK_NAME_MAX: usize = 32;

/// The Pages network of a server that nobody named a network for: the same name as in `azproxy install` and `azproxy deploy`.
pub const DEFAULT_NETWORK: &str = "default";

/// The name of the network of the runners that is made when there is none.
pub const MAIN_NETWORK: &str = "main";

/// Memory pool bounds matching `azproxy` (`memory-mb` and `surge-headroom-mb`).
pub const MIN_MEMORY_MB: u64 = 16;
pub const MAX_MEMORY_MB: u64 = 65_536;
pub const MAX_SURGE_HEADROOM_MB: u64 = 65_536;
pub const DEFAULT_MEMORY_MB: u64 = 2048;
pub const DEFAULT_SURGE_HEADROOM_MB: u64 = 256;

/// Whether `name` can name a network or a machine in it: letters, digits, `.`, `_` and `-`, not first a dot or a
/// dash. The rule `azproxy` applies, so that the name goes to it as it is.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NETWORK_NAME_MAX && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// What a network is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NetworkKind {
    /// Machines that serve pages (`azproxy`).
    Pages,
    /// Machines that run builds (`azci`): the mesh.
    Runners,
}

impl NetworkKind {
    /// Both, in the order the screens show them.
    pub const ALL: [NetworkKind; 2] = [NetworkKind::Pages, NetworkKind::Runners];

    /// The name of the kind, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            NetworkKind::Pages => "azworkspace-networks-kind-pages",
            NetworkKind::Runners => "azworkspace-networks-kind-runners",
        })
    }

    /// The role a server needs to be a member.
    #[must_use]
    pub const fn role(self) -> ServerRole {
        match self {
            NetworkKind::Pages => ServerRole::Pages,
            NetworkKind::Runners => ServerRole::Runner,
        }
    }

    /// The program the members run.
    #[must_use]
    pub const fn program(self) -> Program {
        match self {
            NetworkKind::Pages => Program::Azproxy,
            NetworkKind::Runners => Program::Azci,
        }
    }
}

/// A network.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    /// `net-<n>`.
    pub id: Id,
    /// The name the programs know it by.
    pub name: String,
    pub kind: NetworkKind,
    /// The servers in it, by id.
    pub members: Vec<Id>,
    /// Configured `memory-mb` for proxies in this Pages network, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// Configured `surge-headroom-mb` for proxies in this Pages network, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surge_headroom_mb: Option<u64>,
    /// Whether the network updates by itself, and the release it does not take.
    #[serde(default, skip_serializing_if = "crate::fleet::UpdateRule::is_default")]
    pub updates: crate::fleet::UpdateRule,
    /// Whether its servers know the last change. It is about this computer, so it is not saved: a look finds it.
    #[serde(skip)]
    pub sent: Sent,
}

/// Whether the servers of a network know what was changed last about it.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sent {
    /// Nobody looked yet.
    #[default]
    NotKnown,
    /// One of them does, and tells the others; or nothing was changed.
    Yes,
    /// None does. The change waits on this computer, and a server that was taken out keeps its access.
    NotYet(NotYet),
}

/// Why no server knows of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotYet {
    /// None answers.
    Silent,
    /// One answers now, or none was asked since.
    Other,
}

impl Sent {
    /// The words of a change that waits; none when there is nothing to say.
    #[must_use]
    pub fn words(self) -> Option<Words> {
        match self {
            Sent::NotKnown | Sent::Yes => None,
            Sent::NotYet(NotYet::Silent) => Some(Words::new("azworkspace-networks-unsent-silent")),
            Sent::NotYet(NotYet::Other) => Some(Words::new("azworkspace-networks-unsent")),
        }
    }
}

/// The saved networks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Networks {
    pub list: Vec<Network>,
    /// The next number for an id.
    pub counter: u64,
    /// Raised by every change.
    pub rev: u64,
    /// A runner that wants to join is told to the person as a notification of the system. On by default.
    #[serde(default = "yes")]
    pub notify_requests: bool,
}

fn yes() -> bool {
    true
}

impl Default for Networks {
    fn default() -> Networks {
        Networks { list: Vec::new(), counter: 1, rev: 0, notify_requests: true }
    }
}

impl Networks {
    /// Whether nothing is saved: a file of a workspace without networks (and with the setting as it comes) has no section for them.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && self.notify_requests
    }
}

/// What a network should be, for the backend that makes the machines match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkSync {
    pub name: String,
    pub kind: NetworkKind,
    /// The machines, by the name their program goes by.
    pub members: Vec<String>,
}

/// What the person changed about a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberChange {
    /// The network is new.
    Made,
    /// This machine was put in, by the name its program goes by.
    Joined(String),
    /// This machine was taken out.
    Left(String),
}

/// What a change showed about a network that another computer changed before: the machines, by the names their program goes by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Learned {
    /// They are in the network, and this window did not show them there.
    pub joined: Vec<String>,
    /// They are in it no more.
    pub left: Vec<String>,
}

impl Learned {
    /// What differs between the machines that the window shows in a network and the ones that are in it.
    #[must_use]
    pub fn of(shown: &[String], real: &[String]) -> Learned {
        let only = |one: &[String], two: &[String]| one.iter().filter(|name| !two.contains(name)).cloned().collect();
        Learned { joined: only(real, shown), left: only(shown, real) }
    }
}

impl NetworkSync {
    /// What a terminal types to make this network: `azproxy network create NAME PROXY...`. None for a kind whose program
    /// has no verb for it yet.
    #[must_use]
    pub fn create_command(&self) -> Option<String> {
        self.network_line("create", &self.members.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// `azproxy network add NAME PROXY...`.
    #[must_use]
    pub fn add_command(&self, proxies: &[&str]) -> Option<String> {
        self.network_line("add", proxies)
    }

    /// `azproxy network remove NAME PROXY...`.
    #[must_use]
    pub fn remove_command(&self, proxies: &[&str]) -> Option<String> {
        self.network_line("remove", proxies)
    }

    fn network_line(&self, verb: &str, proxies: &[&str]) -> Option<String> {
        if self.kind != NetworkKind::Pages {
            return None;
        }
        let line = proxies.iter().fold(Line::new("azproxy").word("network").word(verb).arg(&self.name), |line, proxy| line.arg(proxy));
        Some(line.finish())
    }
}

/// One member in the list of a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub server: Id,
    /// The name of the server.
    pub name: String,
    /// The name its program goes by.
    pub proxy: String,
    pub level: Level,
    pub state: Words,
    /// The version the program said.
    pub version: Option<String>,
}

/// One line of the list of networks, with what the screens show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkRow {
    pub id: Id,
    pub name: String,
    pub kind: NetworkKind,
    pub members: Vec<MemberRow>,
    /// The pages the network hosts: id and name.
    pub pages: Vec<(Id, String)>,
    /// The worst thing found among the members; ok when it has none.
    pub level: Level,
}

/// A server that can be put into a network, or that cannot yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub server: Id,
    pub name: String,
    /// The program is on it. When not, the sheet says to install it first.
    pub ready: bool,
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

impl Workspace {
    /// The network with this id.
    #[must_use]
    pub fn network(&self, id: &str) -> Option<&Network> {
        self.networks.list.iter().find(|n| n.id == id)
    }

    /// The networks of one kind, in the order they were made.
    #[must_use]
    pub fn networks_of_kind(&self, kind: NetworkKind) -> Vec<&Network> {
        self.networks.list.iter().filter(|n| n.kind == kind).collect()
    }

    /// Whether the screens show the networks of a kind: from the second one. While there is one, it is the way things are done.
    #[must_use]
    pub fn networks_shown(&self, kind: NetworkKind) -> bool {
        self.networks_of_kind(kind).len() >= 2
    }

    /// The networks a server is a member of.
    #[must_use]
    pub fn networks_of_server(&self, server: &str) -> Vec<&Network> {
        self.networks.list.iter().filter(|n| n.members.iter().any(|m| m == server)).collect()
    }

    /// The networks that serve a page, in the order the page names them.
    #[must_use]
    pub fn networks_of_page(&self, page: &Page) -> Vec<&Network> {
        page.networks.iter().filter_map(|id| self.network(id)).collect()
    }

    /// The pages a network hosts.
    #[must_use]
    pub fn pages_on_network(&self, id: &str) -> Vec<&Page> {
        self.pages.list.iter().filter(|p| p.networks.iter().any(|n| n == id)).collect()
    }

    /// The servers that a network of this kind could take: the ones with the role, and whether the program is on them.
    #[must_use]
    pub fn network_candidates(&self, id: &str) -> Vec<Candidate> {
        let Some(network) = self.network(id) else { return Vec::new() };
        let kind = network.kind;
        self.servers
            .iter()
            .filter(|s| s.roles.contains(&kind.role()) && !network.members.contains(&s.id))
            .map(|s| Candidate { server: s.id.clone(), name: s.name.clone(), ready: self.has_program(&s.id, kind.program()) })
            .collect()
    }

    /// The name to show for a machine by the name its proxy goes by: the name of the server.
    #[must_use]
    pub fn proxy_label(&self, proxy: &str) -> String {
        self.server_of_program(proxy, Program::Azproxy).map_or_else(|| proxy.to_string(), |s| s.name.clone())
    }

    /// The lines of the list of networks.
    #[must_use]
    pub fn network_rows(&self) -> Vec<NetworkRow> {
        self.networks
            .list
            .iter()
            .map(|network| {
                let program = network.kind.program();
                let members: Vec<MemberRow> = network
                    .members
                    .iter()
                    .filter_map(|id| {
                        let server = self.server(id)?;
                        let (level, state) = crate::pages::server_report_state(server);
                        Some(MemberRow {
                            server: server.id.clone(),
                            name: server.name.clone(),
                            proxy: self.program_name(id, program),
                            level,
                            state,
                            version: self.program_record(id, program).map(|r| r.version.clone()),
                        })
                    })
                    .collect();
                let level = members.iter().map(|m| m.level).max().unwrap_or(Level::Ok);
                NetworkRow {
                    id: network.id.clone(),
                    name: network.name.clone(),
                    kind: network.kind,
                    members,
                    pages: self.pages_on_network(&network.id).iter().map(|p| (p.id.clone(), p.name.clone())).collect(),
                    level,
                }
            })
            .collect()
    }

    pub(crate) fn may_change_networks(&self, c: &PagesCtx<'_>) -> Outcome<()> {
        let role = self.acting_role(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if role.allows(Action::ManageServers) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-networks-not-allowed"))
        }
    }

    // ---- commands ----

    /// Makes a network with no member.
    ///
    /// # Errors
    ///
    /// The actor may not; the name is empty (`-networks-name-empty`), none the programs take (`-name-invalid`) or a network
    /// of the kind has it already (`-exists`); the list is full (`-limit`).
    pub fn add_network(&mut self, c: &PagesCtx<'_>, name: &str, kind: NetworkKind) -> Outcome<Added> {
        self.may_change_networks(c)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(Words::new("azworkspace-networks-name-empty"));
        }
        if !valid_name(name) {
            return Err(limit("azworkspace-networks-name-invalid", NETWORK_NAME_MAX));
        }
        if self.networks.list.iter().any(|n| n.kind == kind && n.name.eq_ignore_ascii_case(name)) {
            return Err(Words::new("azworkspace-networks-exists").arg("name", name));
        }
        if self.networks.list.len() >= c.limits.networks {
            return Err(limit("azworkspace-networks-limit", c.limits.networks));
        }
        let id = format!("net-{}", self.networks.counter);
        self.networks.counter += 1;
        self.networks.list.push(Network { id: id.clone(), name: name.to_string(), kind, members: Vec::new(), memory_mb: None, surge_headroom_mb: None, updates: crate::fleet::UpdateRule::default(), sent: Sent::NotKnown });
        self.networks.rev += 1;
        Ok(Added { id, notes: Vec::new() })
    }

    /// Whether a runner that wants to join is told to the person as a notification of the system.
    pub fn set_notify_requests(&mut self, on: bool) {
        if self.networks.notify_requests != on {
            self.networks.notify_requests = on;
            self.networks.rev += 1;
        }
    }

    /// The network that a server joins without the person having asked for one, made when it is missing. For Pages it is `default`, also when there are
    /// others: a server never gets the sites of `shop` because `shop` is the only network. For the runners it is the first one, else `main`.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_network`] when it has to make one.
    pub fn ensure_first_network(&mut self, c: &PagesCtx<'_>, kind: NetworkKind) -> Outcome<Id> {
        let networks = self.networks_of_kind(kind);
        let (found, name) = match kind {
            NetworkKind::Pages => (networks.iter().find(|network| network.name == DEFAULT_NETWORK), DEFAULT_NETWORK),
            NetworkKind::Runners => (networks.first(), MAIN_NETWORK),
        };
        match found.map(|network| network.id.clone()) {
            Some(id) => Ok(id),
            None => Ok(self.add_network(c, name, kind)?.id),
        }
    }

    /// Validates and saves `memory-mb` and `surge-headroom-mb` for a Pages network.
    ///
    /// # Errors
    ///
    /// The actor may not; the network is unknown or not a Pages network (`azworkspace-networks-unknown`);
    /// values fall outside `MIN_MEMORY_MB..=MAX_MEMORY_MB` or `0..=MAX_SURGE_HEADROOM_MB`
    /// (`azworkspace-networks-memory-range`), or `surge_headroom_mb >= memory_mb`
    /// (`azworkspace-networks-headroom-too-large`).
    pub fn set_network_memory(&mut self, c: &PagesCtx<'_>, id: &str, memory_mb: u64, surge_headroom_mb: u64) -> Outcome<()> {
        self.may_change_networks(c)?;
        if !self.network(id).is_some_and(|n| n.kind == NetworkKind::Pages) {
            return Err(Words::new("azworkspace-networks-unknown"));
        }
        validate_network_memory(memory_mb, surge_headroom_mb)?;
        if let Some(network) = self.networks.list.iter_mut().find(|n| n.id == id) {
            if network.memory_mb != Some(memory_mb) || network.surge_headroom_mb != Some(surge_headroom_mb) {
                network.memory_mb = Some(memory_mb);
                network.surge_headroom_mb = Some(surge_headroom_mb);
                self.networks.rev += 1;
            }
        }
        Ok(())
    }

    /// Takes a network away. A network that serves a page is not taken away: the page is moved first.
    ///
    /// # Errors
    ///
    /// The actor may not; the network is not there (`-networks-unknown`); pages are served by it (`-in-use`).
    pub fn remove_network(&mut self, c: &PagesCtx<'_>, id: &str) -> Outcome<()> {
        self.may_change_networks(c)?;
        if self.network(id).is_none() {
            return Err(Words::new("azworkspace-networks-unknown"));
        }
        let hosted = self.pages_on_network(id).len();
        if hosted > 0 {
            return Err(Words::new("azworkspace-networks-in-use").arg("count", hosted));
        }
        self.networks.list.retain(|n| n.id != id);
        self.networks.rev += 1;
        Ok(())
    }

    /// Puts a server into a network, or takes it out. Returns the name the program goes by on that server, `None` when
    /// nothing changed.
    ///
    /// # Errors
    ///
    /// The actor may not; the network is not there; the server has not the role of the kind, or the program is not on it yet
    /// (`-networks-member-needs-program`); the network has the most machines it may (`-limit-members`).
    pub fn set_network_member(&mut self, c: &PagesCtx<'_>, id: &str, server: &str, on: bool) -> Outcome<Option<String>> {
        self.may_change_networks(c)?;
        let kind = self.network(id).ok_or_else(|| Words::new("azworkspace-networks-unknown"))?.kind;
        let there = self.network(id).is_some_and(|n| n.members.iter().any(|m| m == server));
        if on == there {
            return Ok(None);
        }
        let name = self.program_name(server, kind.program());
        if on {
            let has_role = self.server(server).is_some_and(|s| s.roles.contains(&kind.role()));
            if !has_role || !self.has_program(server, kind.program()) {
                return Err(Words::new("azworkspace-networks-member-needs-program").arg("program", kind.program().bin()));
            }
            if self.network(id).is_some_and(|n| n.members.len() >= c.limits.network_vms) {
                return Err(limit("azworkspace-networks-limit-members", c.limits.network_vms));
            }
        }
        if let Some(network) = self.networks.list.iter_mut().find(|n| n.id == id) {
            if on {
                network.members.push(server.to_string());
            } else {
                network.members.retain(|m| m != server);
            }
        }
        self.resync_pages();
        self.networks.rev += 1;
        Ok(Some(name))
    }

    /// What the network should be: its name, kind and machines, for the backend that makes the machines match.
    ///
    /// # Errors
    ///
    /// The network is not there (`azworkspace-networks-unknown`).
    pub fn network_sync(&self, id: &str) -> Outcome<NetworkSync> {
        let network = self.network(id).ok_or_else(|| Words::new("azworkspace-networks-unknown"))?;
        let members = network.members.iter().map(|m| self.program_name(m, network.kind.program())).collect();
        Ok(NetworkSync { name: network.name.clone(), kind: network.kind, members })
    }

    /// The networks of a kind as the machines' side says they are: a network that is not saved is added, the members of a saved one
    /// are made the same, a saved network that the other side does not know is kept (it may not have been made there yet). A name
    /// that is no server of this workspace is left out of the members. Returns the names of the machines it did not know.
    pub fn note_networks(&mut self, kind: NetworkKind, read: &[NetworkSync], limits: &Limits) -> Vec<String> {
        let mut unknown: Vec<String> = Vec::new();
        for network in read.iter().filter(|n| n.kind == kind) {
            let program = kind.program();
            let mut members: Vec<Id> = Vec::new();
            for name in &network.members {
                match self.server_of_program(name, program).map(|s| s.id.clone()) {
                    Some(server) if !members.contains(&server) => members.push(server),
                    Some(_) => {}
                    None => {
                        if !unknown.contains(name) {
                            unknown.push(name.clone());
                        }
                    }
                }
            }
            members.truncate(limits.network_vms);
            let have = self.networks.list.iter().position(|n| n.kind == kind && n.name == network.name);
            match have {
                Some(at) => self.networks.list[at].members = members,
                None if self.networks.list.len() < limits.networks && valid_name(&network.name) => {
                    let id = format!("net-{}", self.networks.counter);
                    self.networks.counter += 1;
                    self.networks.list.push(Network { id, name: network.name.clone(), kind, members, memory_mb: None, surge_headroom_mb: None, updates: crate::fleet::UpdateRule::default(), sent: Sent::NotKnown });
                }
                None => {}
            }
        }
        self.resync_pages();
        self.networks.rev += 1;
        unknown
    }

    /// Takes over what a change showed about the network `name` of a kind ([`Learned`]), and says it. A machine that is no server of this workspace is
    /// said and not kept. None: nothing was new.
    pub fn learn(&mut self, kind: NetworkKind, name: &str, learned: &Learned, limits: &Limits) -> Option<Words> {
        let labels = |names: &[String]| names.iter().map(|name| self.server_of_program(name, kind.program()).map_or_else(|| name.clone(), |server| server.name.clone())).collect::<Vec<_>>().join(", ");
        let words = match (learned.joined.is_empty(), learned.left.is_empty()) {
            (true, true) => return None,
            (false, true) => Words::new("azworkspace-networks-learned-joined").arg("servers", labels(&learned.joined)),
            (true, false) => Words::new("azworkspace-networks-learned-left").arg("servers", labels(&learned.left)),
            (false, false) => Words::new("azworkspace-networks-learned-both").arg("joined", labels(&learned.joined)).arg("left", labels(&learned.left)),
        };
        let ids = |names: &[String]| names.iter().filter_map(|name| self.server_of_program(name, kind.program()).map(|server| server.id.clone())).collect::<Vec<Id>>();
        let (joined, left) = (ids(&learned.joined), ids(&learned.left));
        let network = self.networks.list.iter_mut().find(|network| network.kind == kind && network.name == name)?;
        network.members.retain(|member| !left.contains(member));
        for server in joined {
            if !network.members.contains(&server) && network.members.len() < limits.network_vms {
                network.members.push(server);
            }
        }
        self.resync_pages();
        self.networks.rev += 1;
        Some(words)
    }

    /// Notes whether the servers of the network `name` of a kind know its last change.
    pub fn note_sent(&mut self, kind: NetworkKind, name: &str, sent: Sent) {
        if let Some(network) = self.networks.list.iter_mut().find(|network| network.kind == kind && network.name == name) {
            network.sent = sent;
        }
    }

    // ---- what follows from a change ----

    /// The machines of a page that has networks are the servers of those networks.
    pub(crate) fn resync_pages(&mut self) {
        let ids: Vec<Id> = self.pages.list.iter().filter(|p| !p.networks.is_empty()).map(|p| p.id.clone()).collect();
        for id in ids {
            let (vms, proxies) = match self.pages.get(&id) {
                Some(page) => (self.page_server_ids(page), self.page_proxy_names(page)),
                None => continue,
            };
            if let Some(page) = self.pages.get_mut(&id) {
                page.vms = vms;
                page.reports.retain(|r| proxies.contains(&r.proxy));
            }
        }
    }

    /// The servers of the networks of a page, each once.
    #[must_use]
    pub fn page_server_ids(&self, page: &Page) -> Vec<Id> {
        let mut ids: Vec<Id> = Vec::new();
        for member in self.networks_of_page(page).iter().flat_map(|n| n.members.iter()) {
            if !ids.contains(member) {
                ids.push(member.clone());
            }
        }
        ids
    }

    /// The names of the machines of the networks of a page, each once.
    #[must_use]
    pub fn page_proxy_names(&self, page: &Page) -> Vec<String> {
        self.page_server_ids(page).iter().map(|server| self.program_name(server, Program::Azproxy)).collect()
    }

    /// A server is gone: the networks do not name it any more.
    pub(crate) fn forget_server_in_networks(&mut self, server: &str) {
        let mut changed = false;
        for network in &mut self.networks.list {
            let before = network.members.len();
            network.members.retain(|m| m != server);
            changed |= network.members.len() != before;
            // Nobody is left to send a change to, and a look asks about networks with a server only.
            if network.members.is_empty() {
                network.sent = Sent::NotKnown;
            }
        }
        if changed {
            self.networks.rev += 1;
            self.resync_pages();
        }
    }

    /// Repairs the networks after a load: a server that is gone or has not the role, a repeat, what is over a cap. Returns how many
    /// things were dropped. Nothing here fails.
    pub(crate) fn heal_networks(&mut self, limits: &Limits) -> usize {
        let servers: Vec<(Id, Vec<ServerRole>)> = self.servers.iter().map(|s| (s.id.clone(), s.roles.clone())).collect();
        let mut dropped = self.networks.list.len().saturating_sub(limits.networks);
        self.networks.list.truncate(limits.networks);
        let mut ids: Vec<Id> = Vec::new();
        let before = self.networks.list.len();
        self.networks.list.retain(|n| {
            if ids.contains(&n.id) {
                false
            } else {
                ids.push(n.id.clone());
                true
            }
        });
        dropped += before - self.networks.list.len();
        for network in &mut self.networks.list {
            let before = network.members.len();
            let role = network.kind.role();
            let mut once: Vec<Id> = Vec::new();
            network.members.retain(|m| servers.iter().any(|(id, roles)| id == m && roles.contains(&role)) && !once.contains(m) && {
                once.push(m.clone());
                true
            });
            network.members.truncate(limits.network_vms);
            dropped += before - network.members.len();
        }
        dropped
    }
}

/// Validates `memory-mb` and `surge-headroom-mb` against `azproxy` bounds.
///
/// # Errors
///
/// Out-of-range settings (`azworkspace-networks-memory-range`) or headroom meeting/exceeding total memory (`azworkspace-networks-headroom-too-large`).
pub fn validate_network_memory(memory_mb: u64, surge_headroom_mb: u64) -> Outcome<()> {
    if !(MIN_MEMORY_MB..=MAX_MEMORY_MB).contains(&memory_mb) || surge_headroom_mb > MAX_SURGE_HEADROOM_MB {
        return Err(Words::new("azworkspace-networks-memory-range").arg("min", MIN_MEMORY_MB).arg("max", MAX_MEMORY_MB));
    }
    if surge_headroom_mb >= memory_mb {
        return Err(Words::new("azworkspace-networks-headroom-too-large").arg("memory", memory_mb).arg("headroom", surge_headroom_mb));
    }
    Ok(())
}

/// Pages that name a network that is not there lose it; this is the page's side of [`Workspace::heal_networks`].
pub(crate) fn heal_page_networks(page: &mut Page, known: &[Id], limits: &Limits) -> usize {
    let before = page.networks.len();
    let mut once: Vec<Id> = Vec::new();
    page.networks.retain(|id| known.contains(id) && !once.contains(id) && {
        once.push(id.clone());
        true
    });
    if page.mode != PageMode::Proxy {
        page.networks.clear();
    }
    page.networks.truncate(limits.page_networks);
    before - page.networks.len()
}

#[cfg(test)]
#[path = "networks_test.rs"]
pub(crate) mod networks_test;
