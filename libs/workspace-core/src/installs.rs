//! Putting `azproxy` or `azci` on a server over ssh, and the seam that does it.
//!
//! The person has a server in the list, with the key of its ssh host confirmed once. From there two
//! actions follow: the proxy goes on a Pages server, the runner program on a runner. Both programs do it with
//! one verb that walks the same four counted steps (connect, copy, install, check) and prints what to type
//! next; running it again brings the machine to this version. [`InstallBackend`] is that verb as the window
//! asks for it, [`crate::installs_fake`] the stand-in of the tests and the sample run. The model checks who acts,
//! that the server has the role, and that its host key was confirmed; it makes the [`InstallPlan`], which
//! also says in one line what a terminal types for the same thing.
//!
//! One program of each kind runs on a server, whatever number of networks the server is in. The name the program goes by
//! (`--name web1`) is made from the name of the server when the plan is made, and kept in the server's
//! [`ProgramRecord`] once the install is done, so that renaming the server later never renames the program.

use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Server, ServerRole, Workspace},
    cli_line::Line,
    networks::{valid_name, NetworkKind, NETWORK_NAME_MAX},
    pages::PagesCtx,
    server_orders::{Port, Protocol},
    words::{Outcome, Words},
};

/// A program the window puts on a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Program {
    /// The proxy that serves pages, on a Pages server.
    Azproxy,
    /// The program of the CI machines, on a runner.
    Azci,
}

impl Program {
    /// Both, in the order the screens show them.
    pub const ALL: [Program; 2] = [Program::Azproxy, Program::Azci];

    /// The name of the program, as a person types it.
    #[must_use]
    pub const fn bin(self) -> &'static str {
        match self {
            Program::Azproxy => "azproxy",
            Program::Azci => "azci",
        }
    }

    /// The role a server needs to take it.
    #[must_use]
    pub const fn role(self) -> ServerRole {
        match self {
            Program::Azproxy => ServerRole::Pages,
            Program::Azci => ServerRole::Runner,
        }
    }

    /// The kind of network the machines that run it make.
    #[must_use]
    pub const fn network_kind(self) -> NetworkKind {
        match self {
            Program::Azproxy => NetworkKind::Pages,
            Program::Azci => NetworkKind::Runners,
        }
    }
}

/// A program that was put on a server: what the last install or look found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRecord {
    pub program: Program,
    /// The name the program goes by (`--name`): what the networks and the reports call the machine.
    pub name: String,
    /// The version it said (`azproxy 0.1.0`).
    pub version: String,
    /// When it was put there or looked at (seconds since 1970).
    pub at: u64,
}

/// What to put on a server, and how to reach it: from the saved server, never a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallPlan {
    pub program: Program,
    /// The id of the server.
    pub server: Id,
    /// The name the person gave the server.
    pub server_name: String,
    /// The name the program goes by.
    pub name: String,
    /// `user@host`.
    pub login: String,
    /// The port of ssh.
    pub ssh_port: u16,
    /// The private key file when the person pointed at one; none when the app keeps the key.
    pub key_file: Option<String>,
    /// The name of the key in the key store when the app keeps it ([`crate::ssh_keys::KeyRef::store_name`]); never the key.
    pub key_store: Option<String>,
    /// `SHA256:...` of the server's ssh host key, as the person confirmed it.
    pub host_key: String,
    /// Whether the program is on the server already: the install is then an update.
    pub update: bool,
}

impl InstallPlan {
    /// What a terminal types for the same: `azproxy install --ssh ...` or `azci install --ssh ...`. A key the app keeps has no file:
    /// the line names `KEYFILE` for the person to fill in.
    #[must_use]
    pub fn command(&self) -> String {
        let login = if self.ssh_port == 22 { self.login.clone() } else { format!("{}:{}", self.login, self.ssh_port) };
        let key = self.key_file.as_deref().unwrap_or("KEYFILE");
        match self.program {
            Program::Azproxy => Line::new("azproxy").word("install").flag("--ssh", &login).flag("--key", key).flag("--name", &self.name).flag("--host-key", &self.host_key).finish(),
            Program::Azci => Line::new("azci").word("install").flag("--ssh", &login).flag("--key", key).flag("--name", &self.name).flag("--host-key", &self.host_key).finish(),
        }
    }

    /// What a terminal types to look at the program on the server: `azproxy status --proxy NAME`.
    #[must_use]
    pub fn check_command(&self) -> String {
        match self.program {
            Program::Azproxy => Line::new("azproxy").word("status").flag("--proxy", &self.name).finish(),
            Program::Azci => Line::new("azci").word("list").finish(),
        }
    }
}

/// The four steps the install walks, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallStage {
    /// The host key is checked against the one that was confirmed, and the server says what it is.
    Connect,
    /// The program is copied, its CPU is checked against the server's, its SHA-256 is compared after the copy.
    Copy,
    /// The user, the folders, the program, the keys, the service.
    Install,
    /// The service is active and answers.
    Check,
}

/// The stages in order.
pub static INSTALL_STAGES: [InstallStage; 4] = [InstallStage::Connect, InstallStage::Copy, InstallStage::Install, InstallStage::Check];

/// How many steps an install has.
pub const INSTALL_STEPS: u8 = 4;

impl InstallStage {
    /// The step number, from 1.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            InstallStage::Connect => 1,
            InstallStage::Copy => 2,
            InstallStage::Install => 3,
            InstallStage::Check => 4,
        }
    }

    /// What it does, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            InstallStage::Connect => "azworkspace-program-step-connect",
            InstallStage::Copy => "azworkspace-program-step-copy",
            InstallStage::Install => "azworkspace-program-step-install",
            InstallStage::Check => "azworkspace-program-step-check",
        })
    }
}

/// Who reaches the program from outside, and where. A server that is locked down opens these ports after the install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReachedBy {
    /// Browsers, on this port. The program sends them there from port 80.
    Browsers { https: u16 },
    /// The other machines of its network, on this UDP port.
    Machines { port: u16 },
}

impl ReachedBy {
    #[must_use]
    pub fn ports(self) -> BTreeSet<Port> {
        match self {
            ReachedBy::Browsers { https } => [80, https].into_iter().map(|number| Port { protocol: Protocol::Tcp, number }).collect(),
            ReachedBy::Machines { port } => BTreeSet::from([Port { protocol: Protocol::Udp, number: port }]),
        }
    }
}

/// What a finished install says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// The version that is on the server now.
    pub version: String,
    /// It changed something; false when everything was as wanted.
    pub changed: bool,
    pub reached_by: ReachedBy,
    /// The command the program says to type next.
    pub next: Option<String>,
    /// What keeps visitors away from the program, in its own words: the firewall of the server does not list the web ports.
    pub in_the_way: Option<String>,
}

/// Why an install did not finish. What is done stays: it can be run again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The server did not answer.
    Unreachable,
    /// The host key is not the one that was confirmed.
    HostKeyChanged,
    /// The program refused, for a reason that has its own words (the CPU, the name, no sudo, no systemd).
    Refused(Words),
    /// The program is on the server, and the server is not in the network of this computer: why.
    NotJoined(String),
    /// The server is in the network of this computer, and takes no jobs yet: why.
    NoJobs(String),
    /// This build has no real install for the program.
    NotBuilt(&'static str),
    /// Anything else, with the step it stopped at; the text is for the log, never shown.
    Failed { step: Option<u8>, text: String },
}

impl InstallError {
    /// What the program said, for the activity list.
    #[must_use]
    pub fn log_text(&self) -> Option<&str> {
        match self {
            InstallError::Failed { text, .. } | InstallError::NotJoined(text) | InstallError::NoJobs(text) => Some(text),
            InstallError::Unreachable | InstallError::HostKeyChanged | InstallError::Refused(_) | InstallError::NotBuilt(_) => None,
        }
    }

    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            InstallError::Unreachable => Words::new("azworkspace-program-unreachable"),
            InstallError::HostKeyChanged => Words::new("azworkspace-program-host-key-changed"),
            InstallError::Refused(words) => words.clone(),
            InstallError::NotJoined(why) => Words::new("azworkspace-program-not-joined").arg("why", why),
            InstallError::NoJobs(why) => Words::new("azworkspace-program-no-jobs").arg("why", why),
            InstallError::NotBuilt(what) => Words::new("azworkspace-program-not-built").arg("what", what),
            InstallError::Failed { step: Some(step), .. } => Words::new("azworkspace-program-failed-at").arg("step", step).arg("of", INSTALL_STEPS),
            InstallError::Failed { step: None, .. } => Words::new("azworkspace-program-failed"),
        }
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstallError::Failed { text, .. } => write!(f, "install failed: {text}"),
            other => write!(f, "{}", other.words()),
        }
    }
}

/// The install as the window asks for it. One handle is made at the start and shared.
pub trait InstallBackend: Send + Sync {
    /// Whether this is the stand-in: nothing reaches a server, and the window says so.
    fn is_sample(&self) -> bool;

    /// Puts the program on the server, or brings it to this version. `progress` is called as each step starts.
    ///
    /// # Errors
    ///
    /// An [`InstallError`]; the steps before the one that failed stay done.
    fn install(&self, plan: &InstallPlan, progress: &mut dyn FnMut(InstallStage)) -> Result<Installed, InstallError>;
}

/// A name for a program from the name of the server: lower case, letters, digits and `-`, as `azproxy` takes names. A name that
/// leaves nothing is made from the id.
fn suggested_name(server: &Server) -> String {
    let mut name = String::new();
    for c in server.name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if (c.is_whitespace() || "-_.".contains(c)) && !name.ends_with('-') && !name.is_empty() {
            name.push('-');
        }
    }
    let name = name.trim_matches('-');
    let cut: String = name.chars().take(NETWORK_NAME_MAX).collect();
    if cut.is_empty() || !valid_name(&cut) {
        server.id.clone()
    } else {
        cut
    }
}

impl Workspace {
    /// The record of a program on a server.
    #[must_use]
    pub fn program_record(&self, server: &str, program: Program) -> Option<&ProgramRecord> {
        self.server(server)?.programs.iter().find(|r| r.program == program)
    }

    /// Whether the program was put on the server.
    #[must_use]
    pub fn has_program(&self, server: &str, program: Program) -> bool {
        self.program_record(server, program).is_some()
    }

    /// The name a program goes by on a server: the name it has, or the one it would get. A name another server has is never made
    /// twice: the number of the server is put after it.
    #[must_use]
    pub fn program_name(&self, server: &str, program: Program) -> String {
        if let Some(record) = self.program_record(server, program) {
            return record.name.clone();
        }
        let Some(found) = self.server(server) else { return server.to_string() };
        let name = suggested_name(found);
        let taken = self.servers.iter().filter(|s| s.id != server).any(|s| s.programs.iter().any(|r| r.name == name));
        if taken {
            let tail = format!("-{}", found.id);
            let room = NETWORK_NAME_MAX.saturating_sub(tail.len());
            format!("{}{tail}", name.chars().take(room).collect::<String>())
        } else {
            name
        }
    }

    /// The server that a program of this name is on.
    #[must_use]
    pub fn server_of_program(&self, name: &str, program: Program) -> Option<&Server> {
        self.servers.iter().find(|s| s.programs.iter().any(|r| r.program == program && r.name == name))
    }

    /// The server takes one more role (a server may do several things). A role it has is left as it is.
    ///
    /// # Errors
    ///
    /// The actor may not (`azworkspace-networks-not-allowed`); the server is not there (`azworkspace-model-unknown`); the
    /// list of runners is full for a new runner (`azworkspace-limit-runners`).
    pub fn add_server_role(&mut self, c: &PagesCtx<'_>, server: &str, role: ServerRole) -> Outcome<()> {
        self.may_change_networks(c)?;
        let has = self.server(server).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", server))?.roles.contains(&role);
        if has {
            return Ok(());
        }
        if role == ServerRole::Runner {
            self.can_add_runner(c.limits)?;
        }
        if let Some(found) = self.server_mut(server) {
            found.roles.push(role);
        }
        Ok(())
    }

    /// What to put on a server for `program`: the login and the host key the person confirmed.
    ///
    /// # Errors
    ///
    /// The actor may not (`azworkspace-networks-not-allowed`); the server is not there or has not the role
    /// (`azworkspace-program-needs-role`); its host key was not confirmed yet (`-program-needs-host-key`).
    pub fn plan_install(&self, c: &PagesCtx<'_>, server: &str, program: Program) -> Outcome<InstallPlan> {
        self.may_change_networks(c)?;
        let found = self.server(server).filter(|s| s.roles.contains(&program.role())).ok_or_else(|| Words::new("azworkspace-program-needs-role").arg("program", program.bin()))?;
        let host_key = found.host_key.clone().ok_or_else(|| Words::new("azworkspace-program-needs-host-key").arg("vm", &found.name))?;
        Ok(InstallPlan {
            program,
            server: found.id.clone(),
            server_name: found.name.clone(),
            name: self.program_name(server, program),
            login: format!("{}@{}", found.user, found.host),
            ssh_port: found.port,
            key_file: found.key.as_ref().map(|k| k.path.clone()).filter(|path| !path.is_empty()),
            key_store: found.key.as_ref().and_then(crate::ssh_keys::KeyRef::store_name),
            host_key,
            update: self.has_program(server, program),
        })
    }

    /// The program is on the server: the server keeps its name and the version it said, at the time `at`.
    ///
    /// # Errors
    ///
    /// The server is not there (`azworkspace-program-needs-role`); another server has a program of that name already
    /// (`-program-name-taken`).
    pub fn note_installed(&mut self, plan: &InstallPlan, installed: &Installed, at: u64) -> Outcome<()> {
        if self.servers.iter().any(|s| s.id != plan.server && s.programs.iter().any(|r| r.program == plan.program && r.name == plan.name)) {
            return Err(Words::new("azworkspace-program-name-taken").arg("name", &plan.name));
        }
        let found = self.server_mut(&plan.server).ok_or_else(|| Words::new("azworkspace-program-needs-role").arg("program", plan.program.bin()))?;
        match found.programs.iter_mut().find(|r| r.program == plan.program) {
            Some(have) => {
                have.version.clone_from(&installed.version);
                have.at = at;
            }
            None => found.programs.push(ProgramRecord { program: plan.program, name: plan.name.clone(), version: installed.version.clone(), at }),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "installs_test.rs"]
mod installs_test;
