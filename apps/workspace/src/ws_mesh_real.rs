//! The real seam of the runners: the requests to join the mesh of AzCI, the machines (SSH nodes and mesh members),
//! updating SSH nodes over `SshTransport`, removing SSH or mesh machines, and discovering machines on the local network,
//! all in this process.
//!
//! A machine of this computer that serves the mesh (`azci mesh serve`, the listener service) mirrors every open request to join
//! into its folder and acts on the decision a person writes there ([`azlin_mesh_requests`], the one protocol AzCI's own command
//! line and window use). Listing, updating SSH nodes, and removing machines call [`azci::install`] directly without starting an
//! `azci` process. Mesh-only updates are pull-only (`azci update --apply`) and return `MeshError::Refused`. Every call blocks:
//! only a job makes it.

use std::{path::{Path, PathBuf}, sync::Arc, time::Duration};

use azci::{
    install::{self, MachineEntry, MachineKind as Kind, MachineUpdate, RemoveError, TransportFleet},
    mesh::net::util::Home,
    node::{self, Node},
    update::{self, Outcome as UpdateOutcome, Program},
};
use azlin_mesh_requests::{digits_of, text_of, Requests};
use azproxy::lan::{self, DiscoverSettings};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    mesh::{clean_text, Found, JoinRequest, Machine, MachineKind, MachineState, Machines, MeshBackend, MeshError, UpdateState, NAME_CHARS},
    ssh::{check_host_key, HostTrust, OpenSsh, PolicySsh, SshTransport},
    words::Words,
};
use serde_json::Value;

use crate::ws_keystore::StoreSsh;

/// How long a decision waits for the answer of the serving machine (the command line of azci waits as long).
const ANSWER_WAIT: Duration = Duration::from_secs(40);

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

    fn requests_folder(&self) -> Result<Requests, MeshError> {
        self.dir.as_deref().map(Requests::of_mesh).ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))
    }

    fn store_and_home(&self) -> Result<(&Path, &Path), MeshError> {
        let store_root = self.store_root.as_deref().ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))?;
        let home = self.dir.as_deref().ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))?;
        Ok((store_root, home))
    }

    /// The mesh folder with the keyring `keys`: the key of this machine and the owner key of its network are there.
    fn mesh_home(dir: &Path, keys: Option<&Arc<dyn KeyringStore>>) -> Home {
        match keys {
            Some(keys) => Home::for_reading(dir.to_path_buf(), keys.clone()),
            None => Home::without_keyring(dir.to_path_buf()),
        }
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

/// Converts an `azci::install::MachineEntry` into a window `Machine`, sanitizing all foreign text.
pub(crate) fn machine_of(entry: &MachineEntry) -> Machine {
    let update = match &entry.update {
        MachineUpdate::Current => UpdateState::Current,
        MachineUpdate::Available(latest) => UpdateState::Available(clean_text(latest, NAME_CHARS)),
        MachineUpdate::Unknown => UpdateState::Unknown,
    };
    let state = match (entry.online, entry.jobs) {
        (Some(true), Some(jobs)) if jobs > 0 => MachineState::Running(jobs),
        (Some(true), _) => MachineState::Idle,
        (Some(false), _) => MachineState::Silent(0),
        (None, _) => MachineState::Unasked,
    };
    Machine {
        kind: match entry.kind {
            Kind::Ssh => MachineKind::Ssh,
            Kind::Mesh => MachineKind::Member,
        },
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
        asked_at: value.get("asked_at").and_then(Value::as_u64).unwrap_or(now),
        expires_at: value.get("expires").and_then(Value::as_u64).unwrap_or(0),
    }
    .cleaned()
}

/// A machine that answered the question of the local network.
pub(crate) fn found_of(found: &lan::Found) -> Found {
    let ssh = found.announcement.ssh_port;
    Found {
        name: found.announcement.name.clone(),
        address: found.address.to_string(),
        os: String::new(),
        arch: String::new(),
        cores: 0,
        memory_mb: 0,
        ssh_port: (ssh != 0).then_some(ssh),
        addable: ssh != 0,
    }
}

impl MeshBackend for AzciMesh {
    fn is_sample(&self) -> bool {
        false
    }

    fn machines(&self) -> Result<Machines, MeshError> {
        let (store_root, home) = self.store_and_home()?;
        let listed = install::list_machines(store_root, &Self::mesh_home(home, self.quiet.as_ref()));
        let missing = listed.mesh_error.map(|why| Words::new("azworkspace-mesh-members-unread").arg("why", clean_text(&why, WHY_CHARS)));
        Ok(Machines { list: listed.machines.iter().map(machine_of).collect(), missing })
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

    fn discover(&self, wait_seconds: u32) -> Result<Vec<Found>, MeshError> {
        let wait = Duration::from_secs(u64::from(wait_seconds).clamp(1, lan::DISCOVER_SECONDS_MAX));
        let settings = match &self.lan {
            Some(settings) => DiscoverSettings { wait: settings.wait.min(wait), ..settings.clone() },
            None => DiscoverSettings::lan(wait),
        };
        let found = lan::discover(&settings).map_err(|failure| MeshError::Failed(failure.message))?;
        Ok(found.iter().take(lan::MAX_FOUND).map(found_of).collect())
    }

    fn update(&self, name: &str, host_key: Option<&str>) -> Result<(), MeshError> {
        let no_machine = || MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", name));
        if name.is_empty() || name.starts_with(['.', '-']) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
            return Err(no_machine());
        }
        let (store_root, home) = self.store_and_home()?;
        let node_file = store_root.join("nodes").join(name);
        let is_ssh = node_file.is_file();
        let is_mesh = azci::mesh::net::cli::is_member_at(&Self::mesh_home(home, None), name);
        match (is_ssh, is_mesh) {
            (false, true) => Err(MeshError::Refused(Words::new("azworkspace-mesh-update-pull-only").arg("name", name))),
            (false, false) => Err(no_machine()),
            (true, _) => {
                let text = std::fs::read_to_string(&node_file).map_err(|e| MeshError::Failed(format!("{name}: {e}")))?;
                let parsed = Node::parse(name, &text).ok_or_else(|| MeshError::Failed(format!("the file of node {name:?} is damaged")))?;
                let host = parsed.login.split_once('@').map_or(parsed.login.as_str(), |(_, h)| h);
                let ssh = self.transport_for(&parsed)?;
                let known_hosts = store_root.join("known_hosts");
                match check_host_key(ssh.as_ref(), &known_hosts, host, parsed.port).map_err(|w| MeshError::Failed(w.to_string()))? {
                    HostTrust::Pinned { .. } => {}
                    HostTrust::Changed { .. } => {
                        return Err(MeshError::Failed(format!("the host key of {host} changed; nothing was sent")));
                    }
                    // a node that the command line added: ssh took its key without a question, so the person is asked here once
                    HostTrust::New(seen) => match host_key {
                        Some(_) => {
                            install::trust_host(ssh.as_ref(), store_root, host, parsed.port, host_key, &mut |_| false).map_err(|failure| MeshError::Failed(failure.message))?;
                        }
                        None => return Err(MeshError::HostKey { host: host.to_string(), fingerprint: seen.fingerprint }),
                    },
                }
                let store = azci::job::Store { root: store_root.to_path_buf() };
                let fleet = TransportFleet::new(ssh.as_ref(), &store, known_hosts);
                #[cfg(test)]
                let release_key = self.release_key.as_deref();
                #[cfg(not(test))]
                let release_key: Option<&str> = None;
                let programs = |os: &str, arch: &str| -> Result<Program, String> {
                    let file = install::find_binary(store_root, self.exe_dir.as_deref(), os, arch)?;
                    let program = Program::read(&file, &azci::replicate::sha384_of)?;
                    if program.os != os || program.arch != arch {
                        return Err(format!("{} is for {} {}, the node is {os} {arch}", file.display(), program.os, program.arch));
                    }
                    let release = match release_key {
                        Some(hex) => azci::cache_trust::release_key_from(Some(hex)),
                        None => azci::cache_trust::release_key(),
                    };
                    azci::update_record::check_with(&program, release)?;
                    Ok(program)
                };
                match update::update_node(&fleet, name, &programs, false) {
                    UpdateOutcome::Updated(_) | UpdateOutcome::Current(_) | UpdateOutcome::Planned(_) => Ok(()),
                    UpdateOutcome::Refused(why) | UpdateOutcome::Failed(why) => Err(MeshError::Failed(why)),
                }
            }
        }
    }

    fn remove(&self, name: &str, kind: MachineKind) -> Result<(), MeshError> {
        let (store_root, home) = self.store_and_home()?;
        let kind = match kind {
            MachineKind::Ssh => Kind::Ssh,
            MachineKind::Member => Kind::Mesh,
        };
        match install::remove_machine(store_root, &Self::mesh_home(home, self.quiet.as_ref()), name, Some(kind)) {
            Ok(_) => Ok(()),
            Err(RemoveError::NotFound(_)) => Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", name))),
            Err(RemoveError::Refused(why)) if why.contains("stays in the list") => {
                Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-founder").arg("name", name)))
            }
            Err(RemoveError::Refused(_)) => Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-owner-only").arg("name", name))),
            // the kind is given, so a name that two machines have is no question here
            Err(RemoveError::Ambiguous(why) | RemoveError::Failed(why)) => Err(MeshError::Failed(why)),
        }
    }
}

#[cfg(test)]
#[path = "ws_mesh_real_test.rs"]
mod ws_mesh_real_test;
