//! The real seam of the runners: the requests to join the mesh of AzCI and the machines on the local network, in this process.
//!
//! A machine of this computer that serves the mesh (`azci mesh serve`, the listener service) mirrors every open request to join
//! into its folder and acts on the decision a person writes there ([`azlin_mesh_requests`], the one protocol AzCI's own command
//! line and window use). The window reads the requests, writes "accept", "refuse" or "ask" with the code the person compared,
//! and waits for the answer of the serving machine. No program is started and no key is read: the serving machine holds the keys
//! and checks the code again. Looking for machines is the question of the local network of azproxy (`azproxy::lan`), which a
//! machine that waits to be installed answers (`azproxy announce`).
//!
//! The list of the machines, their update and their removal are commands of the azci program over the mesh; this build has no
//! library of them, so those calls answer `NotBuilt`. Every call blocks: only a job makes it.

use std::{path::PathBuf, time::Duration};

use azlin_mesh_requests::{digits_of, text_of, Requests};
use azproxy::lan::{self, DiscoverSettings};
use azworkspace_core::mesh::{Found, JoinRequest, Machine, MeshBackend, MeshError};
use serde_json::Value;

/// What is not wired in: the program whose commands list, update and remove the machines.
const MACHINES: &str = "azci";

/// How long a decision waits for the answer of the serving machine (the command line of azci waits as long).
const ANSWER_WAIT: Duration = Duration::from_secs(40);

/// How often the answer is looked for.
const ANSWER_STEP: Duration = Duration::from_millis(200);

/// The requests of the mesh folder of this computer, and the local network.
pub(crate) struct AzciMesh {
    /// The mesh folder of azci; none when this computer has no home folder.
    dir: Option<PathBuf>,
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
    /// The mesh folder as azci finds it (`AZCI_MESH_HOME`, `AZCI_NODE_HOME`, `AZCI_HOME`, `HOME`). Reads the environment only.
    pub(crate) fn of_this_computer() -> AzciMesh {
        AzciMesh { dir: azlin_mesh_requests::mesh_dir_in(&variable).ok(), wait: ANSWER_WAIT, step: ANSWER_STEP, lan: None }
    }

    /// The mesh folder `dir`, an answer that waits `wait`, the question of the local network to `lan`.
    #[cfg(test)]
    pub(crate) fn at(dir: PathBuf, wait: Duration, lan: Option<DiscoverSettings>) -> AzciMesh {
        AzciMesh { dir: Some(dir), wait, step: Duration::from_millis(20), lan }
    }

    fn requests_folder(&self) -> Result<Requests, MeshError> {
        self.dir.as_deref().map(Requests::of_mesh).ok_or_else(|| MeshError::Failed("no home folder: set AZCI_HOME".to_string()))
    }

    /// Writes the decision `verb` for the request `id` and waits for the answer.
    fn decide(&self, id: &str, verb: &str, code: Option<&str>) -> Result<(), MeshError> {
        let folder = self.requests_folder()?;
        let now = azproxy::clock::now();
        let request = folder.find(id, now).ok_or(MeshError::Gone)?;
        let theirs = text_of(&request, "code");
        let code = match code {
            Some(given) if digits_of(given) != digits_of(theirs) => return Err(MeshError::CodeDiffers),
            Some(given) => given.to_string(),
            // refuse and ask: the person pressed the button next to the code that is shown
            None => theirs.to_string(),
        };
        folder.write_decision(id, verb, "window", &code).map_err(MeshError::Failed)?;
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

    fn machines(&self) -> Result<Vec<Machine>, MeshError> {
        Err(MeshError::NotBuilt(MACHINES))
    }

    fn requests(&self, now: u64) -> Result<Vec<JoinRequest>, MeshError> {
        Ok(self.requests_folder()?.open(now).iter().map(|value| request_of(value, now)).collect())
    }

    fn accept(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.decide(id, "accept", Some(code))
    }

    fn refuse(&self, id: &str) -> Result<(), MeshError> {
        self.decide(id, "refuse", None)
    }

    fn ask(&self, id: &str) -> Result<(), MeshError> {
        self.decide(id, "ask", None)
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

    fn update(&self, _name: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MACHINES))
    }

    fn remove(&self, _name: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MACHINES))
    }
}

#[cfg(test)]
#[path = "ws_mesh_real_test.rs"]
mod ws_mesh_real_test;
