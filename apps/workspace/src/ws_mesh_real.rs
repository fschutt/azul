//! The real seam of the runners: the requests to join the mesh of AzCI, the machines (SSH nodes and mesh members),
//! updating SSH nodes over `SshTransport`, removing SSH or mesh machines, and discovering machines on the local network,
//! all in this process.
//!
//! A machine of this computer that serves the mesh (`azci mesh serve`, the listener service) mirrors every open request to join
//! into its folder and acts on the decision a person writes there ([`azlin_mesh_requests`], the one protocol AzCI's own command
//! line and window use). Listing, updating SSH nodes, and removing machines call [`azci::install`] directly without starting an
//! `azci` process. Mesh-only updates are pull-only (`azci update --apply`) and return `MeshError::Refused`. Every call blocks:
//! only a job makes it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azci::{
    install::{self, MachineEntry, MachineKind as Kind, MachineUpdate, RemoveError, RemoveOutcome, TransportFleet},
    install_ask::{self, Asked},
    mesh::net::{
        client,
        members::View,
        relay::{self, RelayState},
        rights_net,
        util::Home,
    },
    node::{self, Node},
    program_source::{self, Source},
    refusal::Fault,
    rights::{Compute, HeavyRuns, Rule},
    update::{self, Outcome as UpdateOutcome, Program},
};
use azlin_mesh_requests::{digits_of, text_of, Requests};
use azproxy::lan::{self, DiscoverSettings};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    mesh::{clean_text, Found, JoinRequest, Machine, MachineKind, MachineState, Machines, MeshBackend, MeshError, Removed, UpdateState, NAME_CHARS},
    runner_rules::{Follows, Hardware, Heavy, Rules, Runner, RunnerList, Stop},
    ssh::{check_host_key, HostTrust, OpenSsh, PolicySsh, SshTransport, Target},
    words::Words,
};
use serde_json::Value;

use crate::ws_keystore::StoreSsh;

/// How long a decision waits for the answer of the serving machine (the command line of azci waits as long).
const ANSWER_WAIT: Duration = Duration::from_secs(40);

/// How long the answer of a machine that was asked over SSH is shown, in seconds: after that nothing is known about it again.
const ANSWER_SECS: u64 = 600;

/// How often the newest release of azci is looked for while the app runs, in seconds.
const RELEASE_EVERY_SECS: u64 = 6 * 60 * 60;

/// The longest reason that is shown for members that cannot be read, in characters.
const WHY_CHARS: usize = 160;

/// How often the answer is looked for.
const ANSWER_STEP: Duration = Duration::from_millis(200);

/// The store folder of azci on this computer; none without a home folder.
pub(crate) fn store_root() -> Option<PathBuf> {
    azci::job::store_root_in(&variable).ok()
}

/// The requests, machines, updates, removals, and local network discovery of AzCI.
pub(crate) struct AzciMesh {
    /// The mesh folder of azci; none when this computer has no home folder.
    dir: Option<PathBuf>,
    /// The store folder of azci (`nodes/`, `update/`, `known_hosts`); none when this computer has no home folder.
    store_root: Option<PathBuf>,
    /// The folder of this program, where `azci-<target>` and its signed record may live.
    exe_dir: Option<PathBuf>,
    /// The keyring of the SSH keys the app keeps, for an SSH node whose key is `store:NAME`.
    keyring: Option<Arc<dyn KeyringStore>>,
    /// The same keyring for the keys of azci, which are not the entries of this app: it never asks the person.
    quiet: Option<Arc<dyn KeyringStore>>,
    /// The transport of a test; none: OpenSSH for a key file, `StoreSsh` for `store:NAME`.
    ssh: Option<Arc<dyn SshTransport>>,
    /// Optional release key hex override for tests.
    #[cfg(test)]
    release_key: Option<String>,
    /// How long a decision waits for its answer, and how often it looks.
    wait: Duration,
    step: Duration,
    /// Where the question of the local network goes; none: the group and the broadcast address.
    lan: Option<DiscoverSettings>,
    seen: Mutex<Seen>,
    /// The folder of a release, in a test.
    #[cfg(test)]
    source: Option<String>,
}

/// What the looks of this run found out about the machines.
#[derive(Debug, Default)]
struct Seen {
    /// What a machine said that was asked over SSH, and when.
    asked: BTreeMap<String, (u64, Asked)>,
    /// Since when a machine does not answer.
    silent_since: BTreeMap<String, u64>,
    /// When the newest release was looked for.
    release_at: u64,
    /// When the relay was asked, and why it is not used.
    relay: Option<(u64, Option<Words>)>,
}

impl Seen {
    /// The state of a machine at `now`: what the list says, else what the machine said when it was asked. The minutes of silence are the
    /// ones between the first look that found it silent and the last: a machine that nobody asks again does not get worse by itself.
    fn state_of(&mut self, entry: &MachineEntry, now: u64) -> MachineState {
        let asked = self.asked.get(&entry.id).filter(|(at, _)| entry.kind == Kind::Ssh && entry.online.is_none() && now.saturating_sub(*at) < ANSWER_SECS);
        let state = match (entry.online, entry.jobs, asked) {
            (Some(true), Some(jobs), _) if jobs > 0 => MachineState::Running(jobs),
            (Some(true), ..) => MachineState::Idle,
            (Some(false), ..) => MachineState::Silent(self.silent_for(entry, now)),
            // a question that is too old says nothing, and since when it is silent is kept for the next one
            (None, _, None) => return MachineState::Unasked,
            (None, _, Some((at, asked))) => match asked.clone() {
                Asked::Silent => {
                    let at = *at;
                    MachineState::Silent(self.silent_for(entry, at))
                }
                Asked::Answers(Some(jobs)) if jobs > 0 => MachineState::Running(jobs),
                Asked::Answers(_) => MachineState::Idle,
                Asked::Unconfirmed => MachineState::Unconfirmed,
                Asked::Not(why) => MachineState::Refused(why),
            },
        };
        if !matches!(state, MachineState::Silent(_)) {
            self.silent_since.remove(&entry.id);
        }
        state
    }

    /// The minutes from the first look that found the machine silent to the one at `at`.
    fn silent_for(&mut self, entry: &MachineEntry, at: u64) -> u32 {
        let since = *self.silent_since.entry(entry.id.clone()).or_insert(at);
        u32::try_from(at.saturating_sub(since) / 60).unwrap_or(u32::MAX)
    }
}

fn variable(name: &str) -> Option<String> {
    std::env::var_os(name).and_then(|value| value.into_string().ok())
}

impl AzciMesh {
    /// The mesh folder and store folder as azci finds them (`AZCI_MESH_HOME`, `AZCI_NODE_HOME`, `AZCI_HOME`, `HOME`).
    /// Reads the environment only; creates no folders.
    pub(crate) fn of_this_computer(keyring: Option<Arc<dyn KeyringStore>>, quiet: Option<Arc<dyn KeyringStore>>) -> AzciMesh {
        AzciMesh {
            dir: Home::dir_in(&variable).ok(),
            store_root: store_root(),
            exe_dir: std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)),
            keyring,
            quiet,
            ssh: None,
            #[cfg(test)]
            release_key: None,
            wait: ANSWER_WAIT,
            step: ANSWER_STEP,
            lan: None,
            seen: Mutex::default(),
            #[cfg(test)]
            source: None,
        }
    }

    /// The mesh folder `dir`, an answer that waits `wait`, the question of the local network to `lan`.
    #[cfg(test)]
    pub(crate) fn at(dir: PathBuf, wait: Duration, lan: Option<DiscoverSettings>) -> AzciMesh {
        AzciMesh {
            store_root: Some(dir.join("store")),
            dir: Some(dir),
            exe_dir: None,
            keyring: None,
            quiet: None,
            ssh: None,
            release_key: None,
            wait,
            step: Duration::from_millis(20),
            lan,
            // a test looks for no release on the network, but in the folder it names (`with_source`)
            seen: Mutex::new(Seen { release_at: u64::MAX, ..Seen::default() }),
            source: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_store_ssh(mut self, store_root: PathBuf, ssh: Arc<dyn SshTransport>) -> AzciMesh {
        self.store_root = Some(store_root);
        self.ssh = Some(ssh);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_exe_dir(mut self, dir: PathBuf) -> AzciMesh {
        self.exe_dir = Some(dir);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_release_key(mut self, hex: String) -> AzciMesh {
        self.release_key = Some(hex);
        self
    }

    /// Looks for releases in the folder `base`.
    #[cfg(test)]
    pub(crate) fn with_source(mut self, base: &Path) -> AzciMesh {
        self.source = Some(base.display().to_string());
        self.seen = Mutex::default();
        self
    }

    fn requests_folder(&self) -> Result<Requests, MeshError> {
        self.dir.as_deref().map(Requests::of_mesh).ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))
    }

    fn store_and_home(&self) -> Result<(&Path, &Path), MeshError> {
        let store_root = self.store_root.as_deref().ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))?;
        let home = self.dir.as_deref().ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))?;
        Ok((store_root, home))
    }

    /// The store and the mesh folder, with the keyring that asks nobody.
    fn store_and_quiet_home(&self) -> Result<(azci::job::Store, Home), MeshError> {
        let (store_root, home) = self.store_and_home()?;
        Ok((azci::job::Store { root: store_root.to_path_buf() }, Self::mesh_home(home, self.quiet.as_ref())))
    }

    /// The mesh folder with the keyring `keys`: the key of this machine and the owner key of its network are there.
    fn mesh_home(dir: &Path, keys: Option<&Arc<dyn KeyringStore>>) -> Home {
        match keys {
            Some(keys) => Home::for_reading(dir.to_path_buf(), keys.clone()),
            None => Home::without_keyring(dir.to_path_buf()),
        }
    }

    /// The release key of a test; none: the one of this build.
    fn release_key(&self) -> Option<&str> {
        #[cfg(test)]
        return self.release_key.as_deref();
        #[cfg(not(test))]
        None
    }

    /// Where the program for a machine comes from.
    fn source<'a>(&self, store_root: &'a Path) -> Source<'a> {
        let source = Source::new(store_root, self.release_key(), &variable);
        #[cfg(test)]
        let source = Source { base: self.source.clone().unwrap_or_else(|| "none".to_string()), ..source };
        source
    }

    /// Looks for the newest release when the last look was long ago and there is a machine it could go to. That it cannot be reached
    /// changes nothing: the list says so with "version not known".
    fn look_for_release(&self, store_root: &Path, now: u64) {
        {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            if now.saturating_sub(seen.release_at) < RELEASE_EVERY_SECS || node::names(&azci::job::Store { root: store_root.to_path_buf() }).is_empty() {
                return;
            }
            seen.release_at = now;
        }
        let _ = program_source::look(&self.source(store_root));
    }

    /// The SSH machine with this id, as it was added.
    fn node(&self, store_root: &Path, id: &str) -> Result<Node, MeshError> {
        if !valid_id(id) {
            return Err(no_machine(id));
        }
        let text = std::fs::read_to_string(store_root.join("nodes").join(id)).map_err(|_| no_machine(id))?;
        Node::parse(id, &text).ok_or_else(|| MeshError::Failed(format!("the file of node {id:?} is damaged")))
    }

    /// The way to the machine `id` and to the account that azci has on it. Its host key is the one that a person confirmed before: ssh takes no other.
    pub(crate) fn way_to(&self, id: &str) -> Result<(Arc<dyn SshTransport>, Target), MeshError> {
        let (store_root, _) = self.store_and_home()?;
        let node = self.node(store_root, id)?;
        let (user, host) = node.login.split_once('@').ok_or_else(|| no_machine(id))?;
        let target = Target { host: host.to_string(), port: node.port, user: user.to_string(), key_path: node.key.clone(), known_hosts: store_root.join("known_hosts") };
        Ok((self.transport_for(&node)?, target))
    }

    /// The folder of the network, with the keys of this computer out of `keys` for what a person allowed just now.
    pub(crate) fn signing_home(&self, keys: Arc<dyn KeyringStore>) -> Result<Home, MeshError> {
        Ok(Home::for_signing(self.store_and_home()?.1.to_path_buf(), keys))
    }

    /// The way to a machine whose host key a person confirmed, here (`host_key`) or before.
    fn trusted(&self, store_root: &Path, node: &Node, host_key: Option<&str>) -> Result<Arc<dyn SshTransport>, MeshError> {
        let host = node.login.split_once('@').map_or(node.login.as_str(), |(_, h)| h);
        let ssh = self.transport_for(node)?;
        match check_host_key(ssh.as_ref(), &store_root.join("known_hosts"), host, node.port).map_err(MeshError::Refused)? {
            HostTrust::Pinned { .. } => {}
            HostTrust::Changed { .. } => return Err(MeshError::Refused(Words::new("azworkspace-mesh-host-key-changed").arg("host", clean_text(host, NAME_CHARS)))),
            // a node that the command line added: ssh took its key without a question, so the person is asked here once
            HostTrust::New(seen) => match host_key {
                Some(_) => {
                    install::trust_host(ssh.as_ref(), store_root, host, node.port, host_key, &mut |_| false).map_err(|failure| MeshError::Failed(failure.message))?;
                }
                None => return Err(MeshError::HostKey { host: host.to_string(), fingerprint: seen.fingerprint }),
            },
        }
        Ok(ssh)
    }

    fn list(&self, now: u64) -> Result<Machines, MeshError> {
        let (store_root, home) = self.store_and_home()?;
        let listed = install::list_machines(store_root, self.exe_dir.as_deref(), self.release_key(), &Self::mesh_home(home, self.quiet.as_ref()));
        let missing = listed.mesh_error.map(|why| Words::new("azworkspace-mesh-members-unread").arg("why", clean_text(&why, WHY_CHARS)));
        // only the members of the mesh are reached over a relay
        let relay = if listed.machines.iter().any(|entry| entry.kind == Kind::Mesh) { self.relay_trouble(store_root, now) } else { None };
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let list = listed.machines.iter().map(|entry| machine_of(entry, seen.state_of(entry, now))).collect();
        Ok(Machines { list, missing, relay })
    }

    /// Why the relay that the settings of azci name is not used. It is asked again after [`ANSWER_SECS`].
    fn relay_trouble(&self, store_root: &Path, now: u64) -> Option<Words> {
        let known = self.seen.lock().unwrap_or_else(PoisonError::into_inner).relay.clone();
        if let Some((_, trouble)) = known.filter(|(at, _)| now.saturating_sub(*at) < ANSWER_SECS) {
            return trouble;
        }
        let (named, state) = relay::of_this_machine(&azci::job::Store { root: store_root.to_path_buf() });
        let name = clean_text(named.as_deref().unwrap_or_default(), WHY_CHARS);
        let trouble = match state {
            RelayState::NotNamed | RelayState::Reachable => None,
            RelayState::NoHybrid => Some(Words::new("azworkspace-mesh-relay-no-hybrid").arg("relay", name)),
            RelayState::NoAnswer(why) => Some(Words::new("azworkspace-mesh-relay-silent").arg("relay", name).arg("why", clean_text(&why, WHY_CHARS))),
        };
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).relay = Some((now, trouble.clone()));
        trouble
    }

    /// The transport for a node: only post-quantum key exchanges, unless the node was added with the exception.
    fn transport_for(&self, node: &Node) -> Result<Arc<dyn SshTransport>, MeshError> {
        if let Some(ssh) = &self.ssh {
            return Ok(ssh.clone());
        }
        match (node::store_name(&node.key), &self.keyring) {
            (Some(name), Some(keyring)) => Ok(Arc::new(StoreSsh::device(keyring.clone(), name.to_string()))),
            (Some(_), None) => Err(MeshError::Refused(Words::new("azworkspace-connect-no-keychain"))),
            (None, _) if node.kex.allow_classical => Ok(Arc::new(OpenSsh::default())),
            (None, _) => Ok(Arc::new(PolicySsh::new(OpenSsh::default(), None, azul_appkit::update::unix_now()).map_err(MeshError::Refused)?)),
        }
    }

    /// Writes the decision `verb` for the request `id` and waits for the answer. `code` is the one the person saw: a request that another machine
    /// made under the same name since has another.
    fn decide(&self, id: &str, verb: &str, code: &str) -> Result<(), MeshError> {
        let folder = self.requests_folder()?;
        let now = azproxy::clock::now();
        let request = folder.find(id, now).ok_or(MeshError::Gone)?;
        if digits_of(code) != digits_of(text_of(&request, "code")) {
            return Err(MeshError::CodeDiffers);
        }
        folder.write_decision(id, verb, "window", code).map_err(MeshError::Failed)?;
        let mut waited = Duration::ZERO;
        loop {
            if let Some((ok, text)) = folder.take_result(id) {
                return match ok {
                    true => Ok(()),
                    false if folder.find(id, azproxy::clock::now()).is_none() => Err(MeshError::Gone),
                    false => Err(MeshError::Failed(text.chars().take(300).collect())),
                };
            }
            if waited >= self.wait {
                return Err(MeshError::Unreachable);
            }
            std::thread::sleep(self.step);
            waited += self.step;
        }
    }
}

/// What a machine may do, as azci writes it.
fn rule_of(rules: &Rules) -> Rule {
    let Rules { builds, tests, heavy, compute, compute_idle, names, senders } = rules.clone();
    Rule { builds, tests, heavy, compute, compute_idle, secrets: names, senders }
}

/// Why a machine takes no job, for the words of the window.
fn stop_of(fault: &Fault) -> Stop {
    match fault {
        Fault::NoNetwork => Stop::NoNetwork,
        Fault::Gone { .. } => Stop::Gone,
        Fault::Older { .. } => Stop::Older,
        Fault::Signature(_) => Stop::Signature,
        Fault::OtherNetwork => Stop::OtherNetwork,
        Fault::Later(_) => Stop::Update,
        Fault::Twice { .. } | Fault::Damaged(_) => Stop::Damaged,
        Fault::System(_) => Stop::System,
        Fault::Unknown => Stop::Unknown,
    }
}

/// The settings of the machines as the window shows them. The names come from other machines: they are made safe.
pub(crate) fn runner_list(overview: rights_net::Overview, view: &View) -> RunnerList {
    let dial = |id: &str| view.members.iter().find(|member| member.id_text() == id).and_then(|member| member.dial).map(|dial| dial.to_string());
    let list = overview.rows.into_iter().map(|row| {
        let Rule { builds, tests, heavy, compute, compute_idle, secrets, senders } = row.rule;
        Runner {
            dial: dial(&row.id),
            id: row.id,
            name: clean_text(&row.name, NAME_CHARS),
            this: row.this,
            keeper: row.keeper,
            agent: row.agent,
            rules: Rules { builds, tests, heavy, compute, compute_idle, names: secrets, senders },
            follows: match row.follows {
                rights_net::Follows::Version { epoch, since } => Follows::Version { version: epoch, since },
                rights_net::Follows::Stopped(why) => Follows::Stopped(stop_of(&why)),
                rights_net::Follows::Silent(_) => Follows::Silent,
            },
            heavy: match row.heavy {
                Some(HeavyRuns::Taken) => Heavy::Taken,
                Some(HeavyRuns::Off) => Heavy::Off,
                Some(HeavyRuns::Small) => Heavy::Small,
                None => Heavy::NotSaid,
            },
            compute: match row.compute {
                Some(Compute::Possible) => Hardware::Possible,
                Some(Compute::Missing) => Hardware::Missing,
                None => Hardware::NotSaid,
            },
        }
    });
    RunnerList { network: clean_text(&view.name, NAME_CHARS), version: overview.epoch, may_sign: overview.owner_here, list: list.collect() }
}

/// The same with what the list of the network on this computer says about its machines.
fn listed(home: &Home, overview: rights_net::Overview) -> Result<RunnerList, MeshError> {
    client::my_view(home).map(|view| runner_list(overview, &view)).map_err(rules_error)
}

/// Why a question about the settings had no answer, in words.
fn rules_error(why: String) -> MeshError {
    MeshError::Refused(Words::new("azworkspace-runner-rules-failed").arg("why", clean_text(&why, WHY_CHARS)))
}

/// Whether an id can be the one of an SSH machine: the name of a file, never a path.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with(['.', '-']) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn no_machine(id: &str) -> MeshError {
    MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", clean_text(id, NAME_CHARS)))
}

/// Converts an `azci::install::MachineEntry` into a window `Machine`, sanitizing all foreign text. The id stays as it is: it is sent back.
pub(crate) fn machine_of(entry: &MachineEntry, state: MachineState) -> Machine {
    let update = match &entry.update {
        MachineUpdate::Current => UpdateState::Current,
        MachineUpdate::Available(latest) => UpdateState::Available(clean_text(latest, NAME_CHARS)),
        MachineUpdate::Other(latest) => UpdateState::Other(clean_text(latest, NAME_CHARS)),
        MachineUpdate::Unknown => UpdateState::Unknown,
    };
    Machine {
        kind: match entry.kind {
            Kind::Ssh => MachineKind::Ssh,
            Kind::Mesh => MachineKind::Member,
        },
        id: entry.id.clone(),
        name: clean_text(&entry.name, NAME_CHARS),
        login: clean_text(&entry.login, NAME_CHARS),
        os: clean_text(&entry.os, NAME_CHARS),
        arch: clean_text(&entry.arch, NAME_CHARS),
        version: entry.version.as_deref().map(|v| clean_text(v, NAME_CHARS)),
        update,
        state,
    }
}

/// A request as the serving machine mirrored it. Untrusted: the window shows it through [`JoinRequest::cleaned`].
pub(crate) fn request_of(value: &Value, now: u64) -> JoinRequest {
    let text = |key: &str| text_of(value, key).to_string();
    let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
    let from = value.get("relayed_by").and_then(Value::as_str).or_else(|| value.get("served_by").and_then(Value::as_str)).unwrap_or("?").to_string();
    JoinRequest {
        id: text("handle"),
        name: text("name"),
        code: text("code"),
        fingerprint: text("fp"),
        from,
        os: text("os"),
        arch: text("arch"),
        can_accept: flag("founder"),
        asked: flag("asked"),
        asked_at: value.get("asked_at").and_then(Value::as_u64).filter(|at| *at <= now).unwrap_or(0),
        expires_at: value.get("expires").and_then(Value::as_u64).unwrap_or(0),
    }
    .cleaned()
}

/// A machine that answered the question of the local network.
pub(crate) fn found_of(found: &lan::Found) -> Found {
    let said = &found.announcement;
    Found {
        name: clean_text(&said.name, NAME_CHARS),
        address: found.address.to_string(),
        program: clean_text(&format!("{} {}", said.program, said.version), NAME_CHARS),
        ssh_port: said.ssh_port,
    }
}

impl MeshBackend for AzciMesh {
    fn is_sample(&self) -> bool {
        false
    }

    fn machines(&self) -> Result<Machines, MeshError> {
        let now = azproxy::clock::now();
        self.look_for_release(self.store_and_home()?.0, now);
        self.list(now)
    }

    fn ask_machines(&self) -> Result<Machines, MeshError> {
        let (store_root, _) = self.store_and_home()?;
        self.look_for_release(store_root, azproxy::clock::now());
        let names: Vec<String> = node::names(&azci::job::Store { root: store_root.to_path_buf() });
        let said = install_ask::ask(store_root, &names, &|node| self.transport_for(node).map_err(|e| e.words()));
        let now = azproxy::clock::now();
        {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.asked = said.into_iter().map(|(name, asked)| (name, (now, asked))).collect();
        }
        self.list(now)
    }

    fn requests(&self, now: u64) -> Result<Vec<JoinRequest>, MeshError> {
        Ok(self.requests_folder()?.open(now).iter().map(|value| request_of(value, now)).collect())
    }

    fn accept(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.decide(id, "accept", code)
    }

    fn refuse(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.decide(id, "refuse", code)
    }

    fn ask(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.decide(id, "ask", code)
    }

    fn rules(&self) -> Result<Option<RunnerList>, MeshError> {
        let (store, home) = self.store_and_quiet_home()?;
        let found = rights_net::look(&store, &home).map_err(rules_error)?;
        found.map(|found| listed(&home, found)).transpose()
    }

    fn save_rules(&self, id: &str, was: &Rules, rules: &Rules) -> Result<RunnerList, MeshError> {
        let (store, home) = self.store_and_quiet_home()?;
        rights_net::save(&store, &home, id, &rule_of(was), rule_of(rules)).map_err(rules_error).and_then(|found| listed(&home, found))
    }

    fn set_agent(&self, id: &str, on: bool) -> Result<RunnerList, MeshError> {
        let (store, home) = self.store_and_quiet_home()?;
        rights_net::set_agent(&store, &home, id, on).map_err(rules_error).and_then(|found| listed(&home, found))
    }

    fn discover(&self, wait_seconds: u32) -> Result<Vec<Found>, MeshError> {
        let wait = Duration::from_secs(u64::from(wait_seconds).clamp(1, lan::DISCOVER_SECONDS_MAX));
        let settings = match &self.lan {
            Some(settings) => DiscoverSettings { wait: settings.wait.min(wait), ..settings.clone() },
            None => DiscoverSettings::lan(wait),
        };
        let found = lan::discover(&settings).map_err(|failure| MeshError::Failed(failure.message))?;
        Ok(found.iter().take(lan::MAX_FOUND).map(found_of).collect())
    }

    fn trust(&self, id: &str, host_key: Option<&str>) -> Result<(), MeshError> {
        let (store_root, _) = self.store_and_home()?;
        self.trusted(store_root, &self.node(store_root, id)?, host_key).map(|_| ())
    }

    fn update(&self, id: &str, host_key: Option<&str>) -> Result<(), MeshError> {
        let (store_root, home) = self.store_and_home()?;
        if !valid_id(id) || !store_root.join("nodes").join(id).is_file() {
            return Err(match azci::mesh::net::cli::member_name_at(&Self::mesh_home(home, None), id) {
                Some(member) => MeshError::Refused(Words::new("azworkspace-mesh-update-pull-only").arg("name", member)),
                None => no_machine(id),
            });
        }
        let node = self.node(store_root, id)?;
        let ssh = self.trusted(store_root, &node, host_key)?;
        let store = azci::job::Store { root: store_root.to_path_buf() };
        let fleet = TransportFleet::new(ssh.as_ref(), &store, store_root.join("known_hosts"));
        let source = self.source(store_root);
        let programs = |os: &str, arch: &str| -> Result<Program, String> { program_source::program(&source, self.exe_dir.as_deref(), os, arch) };
        match update::update_node(&fleet, id, &programs, false) {
            UpdateOutcome::Updated(_) | UpdateOutcome::Current(_) | UpdateOutcome::Planned(_) => Ok(()),
            UpdateOutcome::Refused(why) | UpdateOutcome::Failed(why) => Err(MeshError::Failed(why)),
        }
    }

    fn remove(&self, id: &str, kind: MachineKind) -> Result<Removed, MeshError> {
        let (store_root, home) = self.store_and_home()?;
        // what a person reads: the name, never the key of a member
        let member = (kind == MachineKind::Member).then(|| azci::mesh::net::cli::member_name_at(&Self::mesh_home(home, None), id)).flatten();
        let name = clean_text(member.as_deref().unwrap_or(id), NAME_CHARS);
        let kind = match kind {
            MachineKind::Ssh => Kind::Ssh,
            MachineKind::Member => Kind::Mesh,
        };
        match install::remove_machine(store_root, &Self::mesh_home(home, self.quiet.as_ref()), id, Some(kind)) {
            Ok(RemoveOutcome::Ssh { .. }) => Ok(Removed::Everywhere),
            Ok(RemoveOutcome::Mesh { not_yet_at, .. }) if not_yet_at.is_empty() => Ok(Removed::Everywhere),
            Ok(RemoveOutcome::Mesh { not_yet_at, .. }) => Ok(Removed::NotYetAt(not_yet_at.iter().map(|name| clean_text(name, NAME_CHARS)).collect())),
            Err(RemoveError::NotFound(_)) => Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", &name))),
            Err(RemoveError::Refused(why)) if why.contains("stays in the list") => {
                Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-founder").arg("name", &name)))
            }
            Err(RemoveError::Refused(_)) => Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-owner-only").arg("name", &name))),
            // the kind is given, so a name that two machines have is no question here
            Err(RemoveError::Ambiguous(why) | RemoveError::Failed(why)) => Err(MeshError::Failed(why)),
        }
    }
}

#[cfg(test)]
#[path = "ws_mesh_real_test.rs"]
mod ws_mesh_real_test;

#[cfg(test)]
#[path = "ws_runner_bed_test.rs"]
mod ws_runner_bed_test;
