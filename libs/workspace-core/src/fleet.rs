//! The programs of the servers of every network against the newest signed release: what each server runs, an update that goes
//! to one server first, and the way back. And taking over what is there already: the folder of an azproxy command line, a
//! server that somebody installed before.
//!
//! [`FleetBackend`] is the seam. The real one is the library of azproxy; [`crate::fleet_fake`] is the stand-in of the tests
//! and the sample run. The model keeps two things for a network: whether it updates by itself, and the release that failed or
//! was taken back, which is not put there again by itself.

use std::fmt;

use azlin_update_flow::{flow::Report, journal::Stage, part::Part};
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Install, NewServer, Server, ServerRole, Workspace},
    checks::{Check, Level},
    installs::{Program, ProgramRecord},
    networks::{valid_name, Learned, NetworkKind, Sent},
    pages::PagesCtx,
    ssh_keys::KeyRef,
    words::{Outcome, Words},
};

/// A program on a server that an update may touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Node {
    Azproxy,
    /// The app runner beside azproxy.
    Azrun,
    Azci,
}

impl Node {
    /// The name a person knows it by.
    #[must_use]
    pub const fn bin(self) -> &'static str {
        match self {
            Node::Azproxy => "azproxy",
            Node::Azrun => "azrun",
            Node::Azci => "azci",
        }
    }
}

/// How a program stands against the newest release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Current,
    Outdated,
    /// The release is not known, or has no program for this server.
    Unknown,
}

/// A program as the server says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeSeen {
    pub node: Node,
    /// The version it prints (`0.2.0`).
    pub version: String,
    pub standing: Standing,
    /// Its service runs.
    pub active: bool,
}

/// What a server says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerSeen {
    pub nodes: Vec<NodeSeen>,
    /// The version a rollback starts again.
    pub kept: Option<String>,
    /// The signed server lists it holds: the network and when the list was signed.
    pub lists: Vec<(String, u64)>,
    /// The addresses of the sites it serves.
    pub sites: Vec<String>,
}

impl ServerSeen {
    /// Whether a program of the server is not the newest.
    #[must_use]
    pub fn outdated(&self) -> bool {
        self.nodes.iter().any(|node| node.standing == Standing::Outdated)
    }

    /// Whether the app runner runs there, so that the server runs the apps of its sites itself.
    #[must_use]
    pub fn runs_apps(&self) -> bool {
        self.nodes.iter().any(|node| node.node == Node::Azrun && node.active)
    }
}

/// The newest signed release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newest {
    pub version: String,
    /// The serial: higher with every release.
    pub serial: String,
    /// This AzWorkspace is too old to bring a server to it: the app is updated first.
    pub needs_newer: bool,
    /// The newest AzWorkspace, when the release names one.
    pub workspace: Option<String>,
}

/// Whether the version `there` is newer than `here`, by the numbers between the dots (`0.10.0` is newer than `0.9.1`).
#[must_use]
pub fn newer(there: &str, here: &str) -> bool {
    let parts = |text: &str| -> Vec<u64> { text.split(['+', '-']).next().unwrap_or("").split('.').take(4).map(|part| part.parse().unwrap_or(0)).collect() };
    let (mut left, mut right) = (parts(there), parts(here));
    left.resize(4, 0);
    right.resize(4, 0);
    left > right
}

/// The parts of a site that this computer deployed: what it is made with, its plugins, its themes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteParts {
    pub host: String,
    pub parts: Vec<Part>,
    /// An update that is not over: from which version to which.
    pub open: Option<(String, String)>,
}

/// What a person decides about an update of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteChoice {
    /// The version before.
    Back,
    /// The new version stays, although a test is worse.
    Stay,
}

/// Where a server is in an update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Updating,
    /// It gets the app runner.
    Preparing,
    /// It runs the new programs and is asked again before the others follow.
    Watching,
    Updated,
    Current,
    /// The new programs failed; the old ones run. The words say why.
    RolledBack(Words),
    /// It had worked, and got its old programs back because another server failed.
    TakenBack,
    /// Nothing was changed there. The text says why, for the activity list.
    Failed(String),
    /// Neither the new programs nor the old ones answer.
    Broken(Words),
    /// Nobody knows what it runs: a person looks at it. The text says why, for the activity list.
    Unknown(String),
    /// The release has no program for it, or it did not say what it runs.
    NoProgram,
    /// The update ended before its turn.
    Skipped,
}

impl Step {
    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            Step::Updating => Words::new("azworkspace-fleet-step-updating"),
            Step::Preparing => Words::new("azworkspace-fleet-step-preparing"),
            Step::Watching => Words::new("azworkspace-fleet-step-watching"),
            Step::Updated => Words::new("azworkspace-fleet-step-updated"),
            Step::Current => Words::new("azworkspace-fleet-step-current"),
            Step::RolledBack(why) => why.clone(),
            Step::Broken(_) => Words::new("azworkspace-fleet-step-broken"),
            Step::Unknown(_) => Words::new("azworkspace-fleet-step-unknown"),
            Step::NoProgram => Words::new("azworkspace-fleet-step-no-program"),
            Step::TakenBack => Words::new("azworkspace-fleet-step-taken-back"),
            Step::Failed(_) => Words::new("azworkspace-fleet-step-failed"),
            Step::Skipped => Words::new("azworkspace-fleet-step-skipped"),
        }
    }

    /// What the activity list says of it: the reason that the row has no room for.
    #[must_use]
    pub fn log_text(&self) -> Option<&str> {
        match self {
            Step::Failed(why) | Step::Unknown(why) => Some(why).map(String::as_str).filter(|why| !why.is_empty()),
            _ => None,
        }
    }

    /// Whether the server runs the release after it.
    #[must_use]
    pub const fn good(&self) -> bool {
        matches!(self, Step::Updated | Step::Current)
    }

    /// Whether the run goes on at this server.
    #[must_use]
    pub const fn running(&self) -> bool {
        matches!(self, Step::Updating | Step::Preparing | Step::Watching)
    }
}

/// How to reach a server of the list: from the saved server, never a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    /// The id of the server.
    pub server: Id,
    /// `user@host`.
    pub login: String,
    pub ssh_port: u16,
    /// A key file, or `store:NAME` for a key the app keeps.
    pub key: String,
    /// `SHA256:...`, as the person confirmed it.
    pub host_key: String,
    /// The name a proxy gets when the server does not say one.
    pub name: String,
}

/// A proxy that was taken over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The name the networks know it by.
    pub name: String,
    pub login: String,
    pub ssh_port: u16,
    /// A key file, or `store:NAME`.
    pub key: String,
    /// `SHA256:...` of the server's ssh host key, when it was confirmed.
    pub host_key: Option<String>,
    pub version: String,
}

/// A network that was taken over, with the names of its proxies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenNetwork {
    pub name: String,
    pub members: Vec<String>,
}

/// What an import or a look at a server brought.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakeOver {
    pub proxies: Vec<Taken>,
    pub networks: Vec<TakenNetwork>,
    /// The other servers that the server lists name and this computer cannot reach yet: the name and the address.
    pub others: Vec<(String, String)>,
    /// The version of azci on the server.
    pub azci: Option<String>,
    /// The proxy takes its orders from the key of another computer.
    pub other_owner: bool,
    /// The key files that are in the keyring now and still in the folder.
    pub key_files: Vec<String>,
}

/// Why a call did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FleetError {
    /// The source of the releases did not answer, or has none.
    NoRelease,
    /// This build has no release key: it can check no release.
    NoKey,
    /// The release needs a newer AzWorkspace.
    NeedsNewer,
    /// The server did not answer.
    Unreachable,
    /// No server of the network answered, so no list was signed: the change waits on this computer.
    NobodyAnswers,
    /// The call was refused, with its own words.
    Refused(Words),
    /// Anything else; the text is for the activity list.
    Failed(String),
}

impl FleetError {
    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            FleetError::NoRelease => Words::new("azworkspace-fleet-no-release"),
            FleetError::NoKey => Words::new("azworkspace-fleet-no-key"),
            FleetError::NeedsNewer => Words::new("azworkspace-fleet-needs-newer"),
            FleetError::Unreachable => Words::new("azworkspace-fleet-unreachable"),
            FleetError::NobodyAnswers => Words::new("azworkspace-networks-unsent-silent"),
            FleetError::Refused(words) => words.clone(),
            FleetError::Failed(_) => Words::new("azworkspace-fleet-failed"),
        }
    }

    /// What the program said, for the activity list.
    #[must_use]
    pub fn log_text(&self) -> Option<&str> {
        match self {
            FleetError::Failed(text) => Some(text),
            _ => None,
        }
    }
}

impl fmt::Display for FleetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FleetError::Failed(text) => write!(f, "fleet: {text}"),
            other => write!(f, "{}", other.words()),
        }
    }
}

/// What the window asks about the programs of the servers. Every call blocks: a worker makes it.
pub trait FleetBackend: Send + Sync {
    /// Whether this is the stand-in.
    fn is_sample(&self) -> bool;

    /// The newest signed release of azproxy and azrun.
    ///
    /// # Errors
    ///
    /// [`FleetError::NoRelease`] with no source or no release; [`FleetError::Failed`] for one that fails a check.
    fn newest(&self) -> Result<Newest, FleetError>;

    /// What each of these proxies runs, all asked at the same time, in the order given.
    fn look(&self, proxies: &[String]) -> Vec<(String, Result<ServerSeen, FleetError>)>;

    /// Brings the proxies to the newest release: one first, then the others; a failure takes everything back. `on` hears of
    /// every step. Answers each proxy with its last step.
    ///
    /// # Errors
    ///
    /// The release could not be read: nothing was changed.
    fn update(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError>;

    /// Starts the kept programs of the proxies again, one after the other. A proxy that keeps none is [`Step::Failed`].
    ///
    /// # Errors
    ///
    /// A [`FleetError`] before the first server was asked.
    fn roll_back(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError>;

    /// The parts of the sites that this computer deployed, each with what is newer.
    ///
    /// # Errors
    ///
    /// The records of the sites cannot be read.
    fn site_parts(&self) -> Result<Vec<SiteParts>, FleetError>;

    /// Updates the parts of a site with these ids, over a preview. None when none of them has something newer.
    ///
    /// # Errors
    ///
    /// The update was refused at its start; the site is as it was.
    fn update_site(&self, host: &str, parts: &[String], on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, FleetError>;

    /// Ends an update of a site that waits for a person, or takes the last one back. None when there is none.
    ///
    /// # Errors
    ///
    /// Another update runs, or its record cannot be read.
    fn choose_site(&self, host: &str, choice: SiteChoice, on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, FleetError>;

    /// Puts the app runner on the server of `proxy`, from the newest release: from then on it runs the apps of its sites itself. A server
    /// where one runs is left alone.
    ///
    /// # Errors
    ///
    /// A [`FleetError`]; when the release has no runner for the server nothing was changed there.
    fn add_runner(&self, proxy: &str) -> Result<(), FleetError>;

    /// Takes the proxies over that run on a server already. Nothing on the server changes.
    ///
    /// # Errors
    ///
    /// A [`FleetError`].
    fn adopt(&self, server: &Reach) -> Result<TakeOver, FleetError>;

    /// The same, when nobody asked: the look at a server that was just added.
    ///
    /// # Errors
    ///
    /// A [`FleetError`].
    fn find(&self, server: &Reach) -> Result<TakeOver, FleetError> {
        self.adopt(server)
    }

    /// Takes a server out of azproxy's care, when it leaves this workspace: `proxy` is what runs there, `host` and `port` the way in. It
    /// gets no page, no record in DNS and no token any more; nothing on it changes. Gives the servers that did not get the new list.
    ///
    /// # Errors
    ///
    /// A [`FleetError`]: the server still is in a network of azproxy then.
    fn forget(&self, proxy: Option<&str>, host: &str, port: u16) -> Result<Vec<String>, FleetError>;

    /// Takes the folder of an azproxy command line over: its proxies, networks and keys.
    ///
    /// # Errors
    ///
    /// A [`FleetError`]; nothing was written then.
    fn import(&self, folder: &str) -> Result<TakeOver, FleetError>;

    /// Deletes key files that an import put into the keyring.
    ///
    /// # Errors
    ///
    /// A [`FleetError`].
    fn delete_key_files(&self, files: &[String]) -> Result<(), FleetError>;

    /// Signs the server list of a network anew and gives it to its servers. `shown`: the servers that the window shows in the network.
    ///
    /// # Errors
    ///
    /// [`FleetError::NobodyAnswers`], or another [`FleetError`]: there is no list.
    fn publish_list(&self, network: &str, shown: &[String]) -> Result<ListSent, FleetError>;
}

/// What became of a server list that was signed and sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListSent {
    /// When it was signed.
    pub signed: u64,
    /// The servers that did not take it.
    pub missed: Vec<String>,
    /// Whether a server has it now.
    pub sent: Sent,
    pub learned: Learned,
}

/// What the model keeps for the updates of a network.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRule {
    /// The network updates by itself while the app runs.
    #[serde(default)]
    pub auto: bool,
    /// The serial of the release that failed there or was taken back: it is not put there again by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

impl UpdateRule {
    /// Whether nothing was decided (the file leaves it out).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == UpdateRule::default()
    }

    /// Whether the network may take the release by itself.
    #[must_use]
    pub fn takes(&self, newest: &Newest) -> bool {
        self.auto && !newest.needs_newer && self.held.as_deref() != Some(newest.serial.as_str())
    }
}

/// `user@host` in two parts.
fn login_parts(login: &str) -> Option<(&str, &str)> {
    login.split_once('@').filter(|(user, host)| !user.is_empty() && !host.is_empty())
}

impl Workspace {
    /// The names of the proxies of a network of pages, in its order.
    #[must_use]
    pub fn network_proxies(&self, network: &str) -> Vec<String> {
        let Some(found) = self.network(network) else { return Vec::new() };
        found.members.iter().filter_map(|server| self.program_record(server, found.kind.program())).map(|record| record.name.clone()).collect()
    }

    /// Notes whether the server of `proxy` answered when its programs were looked at. A server that somebody checked keeps what the check
    /// found: only one that nobody looked at yet, or that has this note alone, gets it.
    pub fn note_answer(&mut self, proxy: &str, answered: bool, at: u64) {
        let Some(id) = self.server_of_program(proxy, Program::Azproxy).map(|server| server.id.clone()) else { return };
        let Some(server) = self.server_mut(&id) else { return };
        if server.checks.iter().any(|check| check.id != "report") {
            return;
        }
        let (level, words) = if answered { (Level::Ok, "azworkspace-pages-vm-reporting") } else { (Level::Fail, "azworkspace-pages-vm-no-report") };
        server.checks = vec![Check::new("report", level, Words::new(words))];
        server.checked_at = at;
    }

    /// Whether a network updates by itself.
    ///
    /// # Errors
    ///
    /// The person may not, or the network is not there.
    pub fn set_auto_update(&mut self, c: &PagesCtx<'_>, network: &str, on: bool) -> Outcome<()> {
        self.may_change_networks(c)?;
        let found = self.networks.list.iter_mut().find(|n| n.id == network).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", network))?;
        found.updates.auto = on;
        // switched on again by hand: the release that was held is taken once more
        if on {
            found.updates.held = None;
        }
        self.networks.rev += 1;
        Ok(())
    }

    /// The release with this serial failed on the network, or was taken back there.
    pub fn hold_release(&mut self, network: &str, serial: Option<&str>) {
        if let Some(found) = self.networks.list.iter_mut().find(|n| n.id == network) {
            found.updates.held = serial.map(str::to_string);
        }
    }

    /// How a server is reached, when its host key was confirmed and it has a key.
    #[must_use]
    pub fn reach_of(&self, server: &str) -> Option<Reach> {
        let found = self.server(server)?;
        let key = found.key.as_ref()?;
        let key = key.store_name().map_or_else(|| key.path.clone(), |name| format!("store:{name}"));
        Some(Reach { server: found.id.clone(), login: format!("{}@{}", found.user, found.host), ssh_port: found.port, key, host_key: found.host_key.clone()?, name: self.program_name(server, Program::Azproxy) })
    }

    /// Puts what was taken over into the lists: a server that is there (the same address, port and user) gets its programs, a
    /// new one is added; the networks are made with their members. `from` is the server that was looked at, when there was one.
    /// Answers how many servers and networks it knows of them now.
    ///
    /// # Errors
    ///
    /// The person may not; a list is full. The workspace is unchanged then.
    pub fn take_over(&mut self, c: &PagesCtx<'_>, from: Option<&str>, taken: &TakeOver, at: u64) -> Outcome<(usize, usize)> {
        self.may_change_networks(c)?;
        let mut trial = self.clone();
        for proxy in &taken.proxies {
            let id = trial.server_taken(c, from, proxy)?;
            trial.add_server_role(c, &id, ServerRole::Pages)?;
            // two proxies on one server: the first one that was taken over gives the name
            let first = trial.program_record(&id, Program::Azproxy).map(|record| record.name.clone()).filter(|name| taken.proxies.iter().any(|one| one.name == *name));
            trial.note_program(&id, Program::Azproxy, first.as_deref().unwrap_or(&proxy.name), &proxy.version, at);
        }
        if let (Some(server), Some(version)) = (from, &taken.azci) {
            trial.add_server_role(c, server, ServerRole::Runner)?;
            let name = trial.program_name(server, Program::Azci);
            trial.note_program(server, Program::Azci, &name, version, at);
        }
        for network in taken.networks.iter().filter(|n| valid_name(&n.name)) {
            let known = trial.networks.list.iter().find(|n| n.kind == NetworkKind::Pages && n.name == network.name).map(|n| n.id.clone());
            let id = match known {
                Some(id) => id,
                None => trial.add_network(c, &network.name, NetworkKind::Pages)?.id,
            };
            for member in &network.members {
                let server = trial.server_of_program(member, Program::Azproxy).map(|s| s.id.clone());
                if let Some(server) = server.filter(|server| trial.network(&id).is_some_and(|n| !n.members.contains(server))) {
                    trial.set_network_member(c, &id, &server, true)?;
                }
            }
        }
        *self = trial;
        Ok((taken.proxies.len(), taken.networks.len()))
    }

    /// The server of a proxy that was taken over: the one that was looked at, the one with the same way in, or a new one.
    fn server_taken(&mut self, c: &PagesCtx<'_>, from: Option<&str>, proxy: &Taken) -> Outcome<Id> {
        if let Some(id) = from.filter(|id| self.server(id).is_some()) {
            return Ok(id.to_string());
        }
        let (user, host) = login_parts(&proxy.login).ok_or_else(|| Words::new("azworkspace-ssh-host-invalid"))?;
        let known = self.servers.iter().find(|s| s.host == host && s.port == proxy.ssh_port && s.user == user).map(|s| s.id.clone());
        let id = match known {
            Some(id) => id,
            None => self.add_server(NewServer { name: proxy.name.clone(), host: host.to_string(), port: proxy.ssh_port, user: user.to_string(), roles: vec![ServerRole::Pages] }, c.limits)?.id,
        };
        if let Some(server) = self.server_mut(&id) {
            if server.key.is_none() && !proxy.key.starts_with("store:") {
                server.key = Some(KeyRef { label: proxy.name.clone(), path: proxy.key.clone(), algorithm: String::new(), public_line: None, fingerprint: None, key_id: None, generated: false });
            }
            if server.host_key.is_none() {
                server.host_key.clone_from(&proxy.host_key);
            }
        }
        Ok(id)
    }

    /// The program is on the server under this name, at this version.
    pub fn note_program(&mut self, server: &str, program: Program, name: &str, version: &str, at: u64) {
        if let Some(found) = self.server_mut(server) {
            match found.programs.iter_mut().find(|r| r.program == program) {
                Some(have) => {
                    // the folder of the command line knows the proxy by its real name, a server that was found by itself had none:
                    // the networks look for their members by this name
                    if !name.is_empty() {
                        have.name = name.to_string();
                    }
                    have.version = version.to_string();
                    have.at = at;
                }
                None => found.programs.push(ProgramRecord { program, name: name.to_string(), version: version.to_string(), at }),
            }
        }
    }
}

/// Whether the mail install of the server never began: a server that was taken over for pages shows no steps of it.
#[must_use]
pub fn no_mail_install(server: &Server) -> bool {
    !server.roles.contains(&ServerRole::Mail) && server.install == Install::default()
}

#[cfg(test)]
#[path = "fleet_test.rs"]
mod fleet_test;
