//! The jobs of a repository on a server of the workspace: every push runs there. What the window holds of it, and what its buttons do.
//!
//! The server fetches the repository itself. One that is not public needs the key that the server made. What the repository opens (its azci.json) is
//! shown, and the press that allows it starts the work: the approval is signed in this process, goes to the server over ssh, and azci there follows the
//! main branch and the others. Its runs are on the page of the runs.

use std::sync::Arc;

use azci::workflows_view::{written_name, Holds, Proposal};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    admin_model::Id,
    installs::Program,
    runs::RunsBackend,
    runs_fake::FakeRuns,
    words::Words,
};

use crate::{ws::Ws, ws_actions::Effect, ws_ci, ws_jobs::Next};

/// What the buttons of the card do. They are about the server whose page is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CiServerAct {
    /// The server fetches the repository whose address was typed.
    Find,
    /// Allows what is shown, and starts.
    Start,
    /// Back to the address.
    Other,
    /// Opens the runs of the server.
    Runs,
}

/// A repository by its name, `github.com/owner/name`. The name is made of plain letters: it goes into addresses and into the name of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Repository {
    name: String,
    /// How long the host in it is.
    host: usize,
}

impl Repository {
    /// The repository at the address that a person typed, with or without `https://`.
    pub(crate) fn read(address: &str) -> Result<Repository, Words> {
        let wrong = || Words::new("azworkspace-ci-server-address-wrong");
        let address = address.trim();
        let whole = if address.contains("://") || address.contains('@') { address.to_string() } else { format!("https://{address}") };
        let name = written_name(&whole).ok_or_else(wrong)?;
        let host = name.find('/').ok_or_else(wrong)?;
        let is_plain = |part: &str| !part.is_empty() && !part.starts_with(['-', '.']) && part.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if name[..host].contains('.') && name[host + 1..].contains('/') && name.split('/').all(is_plain) { Ok(Repository { name, host }) } else { Err(wrong()) }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn host(&self) -> &str {
        &self.name[..self.host]
    }

    fn path(&self) -> &str {
        &self.name[self.host + 1..]
    }

    /// The name of its folder on the server.
    pub(crate) fn folder(&self) -> String {
        self.name.replace('/', "-")
    }

    pub(crate) fn https(&self) -> String {
        format!("https://{}.git", self.name)
    }

    pub(crate) fn ssh(&self) -> String {
        format!("git@{}:{}.git", self.host(), self.path())
    }

    /// The page where a key is added to the repository, on a host whose pages are known.
    pub(crate) fn key_page(&self) -> Option<String> {
        (self.host() == "github.com").then(|| format!("https://{}/settings/keys/new", self.name))
    }
}

/// A repository that the server has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) repository: Repository,
    /// How many files with workflows its main branch has.
    pub(crate) workflows: usize,
    /// What it opens, and which of it was allowed before.
    pub(crate) proposal: Proposal,
}

/// How the server knows that it talks to the host of the repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HostKey {
    /// The host showed the key that it publishes.
    Published,
    /// The app does not know what this host publishes. The host showed the key with this fingerprint at the first time, and has to show it from now on.
    Shown(String),
    /// The server did not say which key the host showed.
    NotRead,
}

/// What came of fetching a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Fetched {
    Here(Box<Found>),
    /// The repository does not let the server in: the public key `line` is missing there.
    NeedsKey { line: String, host: HostKey },
}

/// What the window asks of a server with azci. `node` is the name that azci has there. Every call waits: a worker makes it.
pub(crate) trait CiServers: Send + Sync {
    fn fetch(&self, node: &str, repository: &Repository) -> Result<Fetched, Words>;

    /// Allows what `found` opens, with the owner key out of `keys`, and runs the repository from now on.
    fn start(&self, node: &str, found: &Found, keys: Option<Arc<dyn KeyringStore>>) -> Result<(), Words>;

    fn runs(&self, node: &str) -> Arc<dyn RunsBackend>;
}

/// The stand-in of a sample run: every repository is there, and one file opens one host.
pub(crate) struct SampleCiServers(pub(crate) u64);

impl CiServers for SampleCiServers {
    fn fetch(&self, _node: &str, repository: &Repository) -> Result<Fetched, Words> {
        let text = r#"{"version": 1, "network": {"jobs": {"ci.yml": {"test": ["crates.io"]}}}}"#;
        let proposal = Proposal::first(repository.name(), Holds::Network, "main", "4f1c2b7a9d0e6f3582c1b4a7d9e0f3c6a5b8d7e2", Some(text)).map_err(failed)?;
        Ok(Fetched::Here(Box::new(Found { repository: repository.clone(), workflows: 1, proposal })))
    }

    fn start(&self, _node: &str, _found: &Found, _keys: Option<Arc<dyn KeyringStore>>) -> Result<(), Words> {
        Ok(())
    }

    fn runs(&self, _node: &str) -> Arc<dyn RunsBackend> {
        Arc::new(FakeRuns::sample(self.0))
    }
}

pub(crate) fn failed(why: impl std::fmt::Display) -> Words {
    Words::new("azworkspace-ci-server-failed").arg("why", why.to_string())
}

/// How it stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Work {
    #[default]
    Nothing,
    Fetching(Repository),
    NeedsKey { repository: Repository, line: String, host: HostKey },
    Found(Box<Found>),
    Starting(Box<Found>),
    Started(Repository),
    Failed(Words),
}

/// What the window knows of the card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CiServerUi {
    /// The address that was typed.
    pub(crate) address: String,
    /// The server that the work is about.
    server: Option<Id>,
    work: Work,
}

impl CiServerUi {
    /// How it stands on the server `id`.
    pub(crate) fn on(&self, id: &str) -> &Work {
        if self.server.as_deref() == Some(id) { &self.work } else { &Work::Nothing }
    }
}

/// One piece of work on a worker.
#[derive(Clone)]
pub(crate) enum Job {
    Fetch { server: Id, node: String, repository: Repository, backend: Arc<dyn CiServers> },
    Start { server: Id, node: String, found: Box<Found>, keys: Option<Arc<dyn KeyringStore>>, backend: Arc<dyn CiServers> },
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Fetched { server: Id, repository: Repository, result: Result<Fetched, Words> },
    Started { server: Id, repository: Repository, result: Result<(), Words> },
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    match job {
        Job::Fetch { server, node, repository, backend } => Answer::Fetched { result: backend.fetch(&node, &repository), server, repository },
        Job::Start { server, node, found, keys, backend } => Answer::Started { result: backend.start(&node, &found, keys), server, repository: found.repository },
    }
}

/// The name that azci has on the server `id`.
pub(crate) fn node_of(ws: &Ws, id: &str) -> Option<String> {
    ws.workspace.program_record(id, Program::Azci).map(|record| record.name.clone())
}

/// What the buttons of the card do.
pub(crate) fn reduce(ws: &mut Ws, act: CiServerAct, out: &mut Vec<Effect>) {
    let Some(server) = ws.server_open.clone() else { return };
    let Some(node) = node_of(ws, &server) else { return };
    let backend = ws.services.backends.ci_servers.clone();
    let work = match act {
        CiServerAct::Find => match Repository::read(&ws.ci_server.address) {
            Ok(repository) => {
                ws_ci::job(ws_ci::Job::Server(Job::Fetch { server: server.clone(), node, repository: repository.clone(), backend }), out);
                Work::Fetching(repository)
            }
            Err(words) => Work::Failed(words),
        },
        CiServerAct::Start => {
            // a second press starts nothing twice
            let Work::Found(found) = ws.ci_server.on(&server).clone() else { return };
            let keys = ws.services.backends.ci_keys.clone();
            ws_ci::job(ws_ci::Job::Server(Job::Start { server: server.clone(), node, found: found.clone(), keys, backend }), out);
            Work::Starting(found)
        }
        CiServerAct::Other => Work::Nothing,
        CiServerAct::Runs => {
            crate::ws_runs::open_server(ws, server);
            return;
        }
    };
    ws.ci_server.server = Some(server);
    ws.ci_server.work = work;
}

/// Puts an answer into the state. One that nobody waits for any more changes nothing.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Fetched { server, repository, result } => {
            if *ws.ci_server.on(&server) == Work::Fetching(repository.clone()) {
                ws.ci_server.work = match result {
                    Ok(Fetched::Here(found)) => Work::Found(found),
                    Ok(Fetched::NeedsKey { line, host }) => Work::NeedsKey { repository, line, host },
                    Err(words) => Work::Failed(words),
                };
            }
        }
        Answer::Started { server, repository, result } => {
            if matches!(ws.ci_server.on(&server), Work::Starting(found) if found.repository == repository) {
                ws.ci_server.work = match &result {
                    Ok(()) => Work::Started(repository),
                    Err(words) => Work::Failed(words.clone()),
                };
                // the first run is there in a moment: whoever waits on this page sees it
                if result.is_ok() && ws.view() == crate::ws_nav::View::Servers && ws.server_open.as_ref() == Some(&server) {
                    crate::ws_runs::open_server(ws, server);
                }
            }
        }
    }
    Next::default()
}

/// What the state op shows of the card.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let work = ws.server_open.as_deref().map_or("nothing", |id| match ws.ci_server.on(id) {
        Work::Nothing => "nothing",
        Work::Fetching(_) => "fetching",
        Work::NeedsKey { .. } => "needs-key",
        Work::Found(_) => "found",
        Work::Starting(_) => "starting",
        Work::Started(_) => "started",
        Work::Failed(_) => "failed",
    });
    state["ci_server"] = serde_json::json!(work);
}

#[cfg(test)]
#[path = "ws_ci_server_test.rs"]
mod ws_ci_server_test;
