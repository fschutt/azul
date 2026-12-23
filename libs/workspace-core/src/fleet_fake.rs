//! The stand-in of [`FleetBackend`]: servers in memory. The tests and the sample run use it; it reaches nothing.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::{
    fleet::{FleetBackend, FleetError, ListSent, Newest, Node, NodeSeen, Reach, ServerSeen, Standing, Step, TakeOver, Taken, TakenNetwork},
    networks::{Learned, Sent},
    words::Words,
};

/// The release of the stand-in.
pub static NEWEST: &str = "0.3.0";
/// The version its servers begin with.
pub static OLD: &str = "0.2.0";
/// When the first server list of the stand-in was signed.
const LIST_SIGNED: u64 = 1_797_000_000;

#[derive(Default)]
struct State {
    /// The proxies that run the newest release.
    updated: Vec<String>,
    /// The proxies that do not answer.
    silent: Vec<String>,
    /// The proxy whose sites stop answering with the new programs.
    breaks: Option<String>,
    no_release: bool,
    needs_newer: bool,
    /// Every proxy runs the newest release from the start.
    all_new: bool,
    /// The proxies that got the app runner; `vps2` begins without one.
    runners: Vec<String>,
    /// The release names no engine.
    no_engine: bool,
    /// The hosts that ran azproxy before this workspace knew them.
    runs: Vec<String>,
    calls: Vec<String>,
    serial: u64,
}

/// Servers in memory.
#[derive(Default)]
pub struct FakeFleet {
    state: Mutex<State>,
}

impl FakeFleet {
    #[must_use]
    pub fn new() -> FakeFleet {
        FakeFleet::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Servers that are all up to date.
    #[must_use]
    pub fn up_to_date() -> FakeFleet {
        let fleet = FakeFleet::default();
        fleet.state().all_new = true;
        fleet
    }

    /// The update fails on `proxy`.
    #[must_use]
    pub fn breaking(self, proxy: &str) -> FakeFleet {
        self.state().breaks = Some(proxy.to_string());
        self
    }

    /// The server at `host` runs azproxy already.
    #[must_use]
    pub fn running_on(self, host: &str) -> FakeFleet {
        self.state().runs.push(host.to_string());
        self
    }

    /// `proxy` does not answer.
    #[must_use]
    pub fn silent(self, proxy: &str) -> FakeFleet {
        self.state().silent.push(proxy.to_string());
        self
    }

    /// No release is published.
    #[must_use]
    pub fn without_release(self) -> FakeFleet {
        self.state().no_release = true;
        self
    }

    /// The release needs a newer AzWorkspace.
    #[must_use]
    pub fn needing_newer(self) -> FakeFleet {
        self.state().needs_newer = true;
        self
    }

    /// The release has no app runner for a server that has none.
    #[must_use]
    pub fn without_engine(self) -> FakeFleet {
        self.state().no_engine = true;
        self
    }

    /// The proxy runs the newest release.
    #[must_use]
    pub fn with_updated(self, proxy: &str) -> FakeFleet {
        self.state().updated.push(proxy.to_string());
        self
    }

    /// What was called, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

impl FleetBackend for FakeFleet {
    fn is_sample(&self) -> bool {
        true
    }

    fn newest(&self) -> Result<Newest, FleetError> {
        let (no_release, needs_newer) = {
            let state = self.state();
            (state.no_release, state.needs_newer)
        };
        if no_release {
            return Err(FleetError::NoRelease);
        }
        Ok(Newest { version: NEWEST.to_string(), serial: "3".to_string(), needs_newer, workspace: needs_newer.then(|| "9.0.0".to_string()) })
    }

    fn look(&self, proxies: &[String]) -> Vec<(String, Result<ServerSeen, FleetError>)> {
        let state = self.state();
        proxies
            .iter()
            .map(|name| {
                if state.silent.contains(name) {
                    return (name.clone(), Err(FleetError::Unreachable));
                }
                let new = state.all_new || state.updated.contains(name);
                let standing = match (state.no_release, new) {
                    (true, _) => Standing::Unknown,
                    (_, true) => Standing::Current,
                    _ => Standing::Outdated,
                };
                let version = if new { NEWEST } else { OLD };
                let node = |node| NodeSeen { node, version: version.to_string(), standing, active: true };
                let mut nodes = vec![node(Node::Azproxy)];
                if name != "vps2" || state.runners.contains(name) {
                    nodes.push(node(Node::Azrun));
                }
                (name.clone(), Ok(ServerSeen { nodes, kept: new.then(|| OLD.to_string()), lists: vec![("main".to_string(), LIST_SIGNED + state.serial)], sites: vec!["shop.example.net".to_string(), "wp.example.org".to_string()] }))
            })
            .collect()
    }

    fn update(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError> {
        if self.newest()?.needs_newer {
            return Err(FleetError::NeedsNewer);
        }
        let mut state = self.state();
        state.calls.push(format!("update {}", proxies.join(" ")));
        let mut done: Vec<(String, Step)> = Vec::new();
        let mut changed = Vec::new();
        let mut failed = false;
        for name in proxies {
            let step = if failed {
                Step::Skipped
            } else if state.updated.contains(name) {
                Step::Current
            } else {
                on(name, &Step::Updating);
                if state.silent.contains(name) {
                    failed = true;
                    Step::Failed("it does not answer".to_string())
                } else if state.breaks.as_ref() == Some(name) {
                    failed = true;
                    Step::RolledBack(Words::new("azworkspace-fleet-why-site").arg("site", "wp.example.org"))
                } else {
                    changed.push(name.clone());
                    Step::Updated
                }
            };
            done.push((name.clone(), step));
        }
        if failed {
            for (name, step) in &mut done {
                if changed.contains(name) {
                    *step = Step::TakenBack;
                }
            }
        } else {
            state.updated.extend(changed);
        }
        for (name, step) in &done {
            on(name, step);
        }
        Ok(done)
    }

    fn roll_back(&self, proxies: &[String], on: &mut dyn FnMut(&str, &Step)) -> Result<Vec<(String, Step)>, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("back {}", proxies.join(" ")));
        Ok(proxies
            .iter()
            .map(|name| {
                let had = state.updated.contains(name);
                state.updated.retain(|one| one != name);
                let step = if had { Step::TakenBack } else { Step::Failed("it keeps no older program".to_string()) };
                on(name, &step);
                (name.clone(), step)
            })
            .collect())
    }

    fn add_runner(&self, proxy: &str) -> Result<(), FleetError> {
        let mut state = self.state();
        state.calls.push(format!("runner {proxy}"));
        if state.no_engine {
            return Err(FleetError::Refused(Words::new("azworkspace-fleet-runner-none")));
        }
        if state.silent.iter().any(|name| name == proxy) {
            return Err(FleetError::Unreachable);
        }
        state.runners.push(proxy.to_string());
        Ok(())
    }

    fn adopt(&self, server: &Reach) -> Result<TakeOver, FleetError> {
        self.state().calls.push(format!("adopt {}", server.login));
        let proxy = Taken { name: "vps1".to_string(), login: server.login.clone(), ssh_port: server.ssh_port, key: server.key.clone(), host_key: Some(server.host_key.clone()), version: format!("azproxy {OLD}") };
        Ok(TakeOver {
            proxies: vec![proxy],
            networks: vec![TakenNetwork { name: "mesh".to_string(), members: vec!["vps1".to_string(), "vps2".to_string()] }],
            others: vec![("vps2".to_string(), "203.0.113.11".to_string())],
            ..TakeOver::default()
        })
    }

    fn find(&self, server: &Reach) -> Result<TakeOver, FleetError> {
        let runs = self.state().runs.iter().any(|host| server.login.ends_with(&format!("@{host}")));
        if runs {
            self.state().calls.push(format!("find {}", server.login));
            let proxy = Taken { name: server.name.clone(), login: server.login.clone(), ssh_port: server.ssh_port, key: server.key.clone(), host_key: Some(server.host_key.clone()), version: format!("azproxy {OLD}") };
            // before its folder was imported nobody here has its keys: no list counts, and it takes orders from another computer
            return Ok(TakeOver { proxies: vec![proxy], other_owner: true, ..TakeOver::default() });
        }
        self.state().calls.push(format!("find {}", server.login));
        Ok(TakeOver::default())
    }

    fn forget(&self, proxy: Option<&str>, host: &str, port: u16) -> Result<Vec<String>, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("forget {} {host}:{port}", proxy.unwrap_or("-")));
        Ok(Vec::new())
    }

    fn import(&self, folder: &str) -> Result<TakeOver, FleetError> {
        self.state().calls.push(format!("import {folder}"));
        let proxy = |name: &str, host: &str| Taken { name: name.to_string(), login: format!("root@{host}"), ssh_port: 22, key: "/home/me/.ssh/id_ed25519".to_string(), host_key: Some("SHA256:sample".to_string()), version: format!("azproxy {OLD}") };
        Ok(TakeOver {
            proxies: vec![proxy("vps1", "203.0.113.10"), proxy("vps2", "203.0.113.11")],
            networks: vec![TakenNetwork { name: "mesh".to_string(), members: vec!["vps1".to_string(), "vps2".to_string()] }],
            key_files: vec![format!("{folder}/owner.key"), format!("{folder}/control.key")],
            ..TakeOver::default()
        })
    }

    fn delete_key_files(&self, files: &[String]) -> Result<(), FleetError> {
        self.state().calls.push(format!("delete {}", files.len()));
        Ok(())
    }

    fn publish_list(&self, network: &str, _shown: &[String]) -> Result<ListSent, FleetError> {
        let mut state = self.state();
        state.calls.push(format!("list {network}"));
        state.serial += 1;
        Ok(ListSent { signed: LIST_SIGNED + state.serial, missed: Vec::new(), sent: Sent::Yes, learned: Learned::default() })
    }
}
