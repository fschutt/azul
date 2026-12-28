//! The stand-in mesh of [`crate::mesh`]: machines, requests and machines on the local network, in memory, for the tests and
//! the sample run.
//!
//! [`FakeMesh`] answers the way the program does: a request is open until it ends, accepting it needs the code of the request
//! and turns the machine into a member, refusing takes it away, passing it on marks it, an answered or ended request is gone. Updating a machine brings its
//! version to the newest one the stand-in knows. Nothing is written anywhere and no network is used. The versions say `sample`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::{
    mesh::{clean_text, same_code, Found, JoinRequest, Machine, MachineKind, MachineState, Machines, MeshBackend, MeshError, Removed, UpdateState, NAME_CHARS},
    runner_rules::{Follows, Hardware, Heavy, Rules, Runner, RunnerList},
    words::Words,
};

/// The newest version the stand-in knows.
pub const NEWEST: &str = "azci 0.1.0";

#[derive(Debug, Default)]
struct State {
    machines: Vec<Machine>,
    requests: Vec<JoinRequest>,
    found: Vec<Found>,
    rules: Option<RunnerList>,
    calls: Vec<String>,
}

/// The stand-in mesh. The state is behind one lock inside the struct; nothing is global.
#[derive(Debug, Default)]
pub struct FakeMesh {
    state: Mutex<State>,
}

impl FakeMesh {
    /// A mesh with nothing in it.
    #[must_use]
    pub fn new() -> FakeMesh {
        FakeMesh::default()
    }

    /// With a machine.
    #[must_use]
    pub fn with_machine(self, machine: Machine) -> FakeMesh {
        self.state().machines.push(machine);
        self
    }

    /// With a request to join.
    #[must_use]
    pub fn with_request(self, request: JoinRequest) -> FakeMesh {
        self.state().requests.push(request);
        self
    }

    /// With a machine on the local network.
    #[must_use]
    pub fn with_found(self, found: Found) -> FakeMesh {
        self.state().found.push(found);
        self
    }

    /// With a network whose machines have these settings.
    #[must_use]
    pub fn with_rules(self, rules: RunnerList) -> FakeMesh {
        self.state().rules = Some(rules);
        self
    }

    /// A machine of the network that follows `version` since `since`.
    #[must_use]
    pub fn runner(id: &str, version: u64, since: u64) -> Runner {
        Runner {
            id: id.to_string(),
            name: id.to_string(),
            dial: None,
            this: false,
            keeper: false,
            agent: false,
            rules: Rules::default(),
            follows: Follows::Version { version, since },
            heavy: Heavy::Taken,
            compute: Hardware::Missing,
        }
    }

    /// Changes one machine and gives the settings the next number, as the owner does.
    fn sign(&self, id: &str, change: impl FnOnce(&mut Runner)) -> Result<RunnerList, MeshError> {
        let mut state = self.state();
        let list = state.rules.as_mut().ok_or_else(|| MeshError::Refused(Words::new("azworkspace-runner-no-network")))?;
        if !list.may_sign {
            return Err(MeshError::Refused(Words::new("azworkspace-runner-no-owner-key")));
        }
        let runner = list.list.iter_mut().find(|r| r.id == id).ok_or_else(|| MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", id)))?;
        change(runner);
        list.version += 1;
        let version = list.version;
        for runner in list.list.iter_mut() {
            if let Follows::Version { version: has, .. } = &mut runner.follows {
                *has = version;
            }
        }
        Ok(list.clone())
    }

    /// A mesh for the pictures: two machines over SSH (one did not answer and has an update), three of the network (this one at work,
    /// a server with two changed settings, an agent), one request that ends five minutes after `now`, and one machine on the local network.
    #[must_use]
    pub fn sample(now: u64) -> FakeMesh {
        let machine = |name: &str, login: &str, version: &str, update: UpdateState, state: MachineState| Machine {
            kind: if login.contains('@') { MachineKind::Ssh } else { MachineKind::Member },
            id: name.to_string(),
            name: name.to_string(),
            login: login.to_string(),
            os: "Linux".to_string(),
            arch: "x86-64".to_string(),
            version: Some(version.to_string()),
            update,
            state,
        };
        let names = ["NPM_TOKEN"].into_iter().map(ToString::to_string).collect();
        let day = now.saturating_sub(86_400);
        let rules = RunnerList {
            network: "example.org".to_string(),
            version: 4,
            may_sign: true,
            list: vec![
                Runner { this: true, keeper: true, ..FakeMesh::runner("studio-mac", 4, day) },
                Runner { dial: Some("9c8a62b5".repeat(8)), rules: Rules { tests: false, names: Some(names), ..Rules::default() }, ..FakeMesh::runner("build-server", 4, day) },
                Runner { agent: true, ..FakeMesh::runner("release-agent", 4, day) },
            ],
        };
        FakeMesh::new()
            .with_rules(rules)
            .with_machine(machine("box1", "root@192.0.2.55", NEWEST, UpdateState::Current, MachineState::Idle))
            .with_machine(machine("studio-mac", "this network", NEWEST, UpdateState::Current, MachineState::Running(1)))
            .with_machine(machine("old-nuc", "root@10.0.0.9", "azci 0.0.9", UpdateState::Available(NEWEST.to_string()), MachineState::Silent(8)))
            .with_machine(machine("build-server", "this network", NEWEST, UpdateState::Current, MachineState::Idle))
            .with_machine(machine("release-agent", "this network", NEWEST, UpdateState::Current, MachineState::Idle))
            .with_request(JoinRequest {
                id: "req-1".to_string(),
                name: "studio-laptop".to_string(),
                code: "481 927".to_string(),
                fingerprint: "7f3a 91bc".to_string(),
                from: "192.0.2.77".to_string(),
                os: "macOS".to_string(),
                arch: "arm64".to_string(),
                can_accept: true,
                asked: false,
                asked_at: now,
                expires_at: now + 300,
            })
            .with_found(Found { name: "linux-box".to_string(), address: "192.0.2.88".to_string(), program: NEWEST.to_string(), ssh_port: 22 })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The calls so far, one line each (the verb and the name; never a code).
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

impl MeshBackend for FakeMesh {
    fn is_sample(&self) -> bool {
        true
    }

    fn machines(&self) -> Result<Machines, MeshError> {
        Ok(Machines { list: self.state().machines.clone(), missing: None, relay: None })
    }

    fn requests(&self, now: u64) -> Result<Vec<JoinRequest>, MeshError> {
        Ok(self.state().requests.iter().filter(|r| r.open_at(now)).cloned().collect())
    }

    fn accept(&self, id: &str, code: &str) -> Result<(), MeshError> {
        let mut state = self.state();
        state.calls.push(format!("accept {id}"));
        let at = state.requests.iter().position(|r| r.id == id).ok_or(MeshError::Gone)?;
        if !same_code(&state.requests[at].code, code) {
            return Err(MeshError::CodeDiffers);
        }
        let request = state.requests.remove(at);
        state.machines.push(Machine {
            kind: MachineKind::Member,
            id: request.id.clone(),
            name: clean_text(&request.name, NAME_CHARS),
            login: clean_text(&request.from, NAME_CHARS),
            os: clean_text(&request.os, NAME_CHARS),
            arch: clean_text(&request.arch, NAME_CHARS),
            version: Some(NEWEST.to_string()),
            update: UpdateState::Current,
            state: MachineState::Idle,
        });
        Ok(())
    }

    fn refuse(&self, id: &str, code: &str) -> Result<(), MeshError> {
        let mut state = self.state();
        state.calls.push(format!("refuse {id}"));
        let at = state.requests.iter().position(|r| r.id == id).ok_or(MeshError::Gone)?;
        if !same_code(&state.requests[at].code, code) {
            return Err(MeshError::CodeDiffers);
        }
        state.requests.remove(at);
        Ok(())
    }

    fn ask(&self, id: &str, code: &str) -> Result<(), MeshError> {
        let mut state = self.state();
        state.calls.push(format!("ask {id}"));
        let request = state.requests.iter_mut().find(|r| r.id == id).ok_or(MeshError::Gone)?;
        if !same_code(&request.code, code) {
            return Err(MeshError::CodeDiffers);
        }
        request.asked = true;
        Ok(())
    }

    fn rules(&self) -> Result<Option<RunnerList>, MeshError> {
        Ok(self.state().rules.clone())
    }

    fn save_rules(&self, id: &str, was: &Rules, rules: &Rules) -> Result<RunnerList, MeshError> {
        self.state().calls.push(format!("rules {id}"));
        let is_other = |list: &RunnerList| list.get(id).is_some_and(|runner| runner.rules != *was);
        if self.state().rules.as_ref().is_some_and(is_other) {
            return Err(MeshError::Refused(Words::new("azworkspace-runner-overtaken").arg("name", id)));
        }
        self.sign(id, |runner| runner.rules = rules.clone())
    }

    fn set_agent(&self, id: &str, on: bool) -> Result<RunnerList, MeshError> {
        self.state().calls.push(format!("{} {id}", if on { "agent" } else { "member" }));
        self.sign(id, |runner| runner.agent = on)
    }

    fn discover(&self, _wait_seconds: u32) -> Result<Vec<Found>, MeshError> {
        let mut state = self.state();
        state.calls.push("discover".to_string());
        Ok(state.found.clone())
    }

    fn trust(&self, id: &str, host_key: Option<&str>) -> Result<(), MeshError> {
        let mut state = self.state();
        state.calls.push(format!("trust {id}"));
        let machine = state.machines.iter_mut().find(|m| m.id == id).ok_or_else(|| MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", id)))?;
        if host_key.is_none() && machine.state == MachineState::Unconfirmed {
            return Err(MeshError::HostKey { host: machine.name.clone(), fingerprint: "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU".to_string() });
        }
        machine.state = MachineState::Idle;
        Ok(())
    }

    fn update(&self, id: &str, _host_key: Option<&str>) -> Result<(), MeshError> {
        let mut state = self.state();
        state.calls.push(format!("update {id}"));
        let machine = state.machines.iter_mut().find(|m| m.id == id).ok_or_else(|| MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", id)))?;
        machine.version = Some(NEWEST.to_string());
        machine.update = UpdateState::Current;
        if matches!(machine.state, MachineState::Silent(_)) {
            machine.state = MachineState::Idle;
        }
        Ok(())
    }

    fn remove(&self, id: &str, kind: MachineKind) -> Result<Removed, MeshError> {
        let mut state = self.state();
        state.calls.push(format!("remove {id}"));
        let before = state.machines.len();
        state.machines.retain(|m| m.id != id || m.kind != kind);
        if state.machines.len() == before {
            return Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", id)));
        }
        Ok(Removed::Everywhere)
    }
}

#[cfg(test)]
#[path = "mesh_fake_test.rs"]
mod mesh_fake_test;
