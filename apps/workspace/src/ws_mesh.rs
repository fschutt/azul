//! The mesh of the runners: the machines that build together, and the machines that ask to join.
//! What the screen holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`mesh`): it cleans every text a foreign machine sends, caps the
//! lists, and says which requests are worth a notification. The seam is `MeshBackend`. This file
//! decides who acts and what is open, asks its host to start the calls on a worker ([`Out::Job`]),
//! and puts the answers into the screen ([`apply`]). Every call is followed by a look at the
//! machines and the requests, so that the screen shows what the program says. It reaches nothing
//! but what [`Facts`] and the model give it (`screen`).
//!
//! A request to join is answered by a person who has compared the code and the fingerprint on
//! both screens: the sheet shows both, and the button that accepts is not the one a key press
//! reaches. The notification of a request names the machine and nothing else. It is posted once
//! for each request (its id is the id of the request), only while the setting is on, and the card
//! and the line in the list of lines carry the same news where notifications are not there.

use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    installs::Program,
    mesh::{machine_list, notify_due, prune_notified, request_list, JoinRequest, Machine, MachineState, MeshBackend},
    networks::NetworkKind,
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_lines::{Line, Place},
    ws_notify::Outgoing,
};

/// What lies over the Runners section for the mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MeshSheet {
    /// One request to join, with the code and the fingerprint to compare.
    Request { id: String },
    /// The question before a machine leaves the mesh.
    Remove { name: String },
    /// The ssh host key of a machine that nobody confirmed on this computer, to compare before the update goes on.
    Confirm { name: String, fingerprint: String },
}

/// What the buttons of the mesh do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MeshAct {
    /// Looks at the machines and the requests.
    Look,
    OpenRequest(String),
    /// Accepts the request: the code the person compared is the one on the screen.
    Accept(String),
    Refuse(String),
    /// Passes the request on to the founder of the mesh.
    Ask(String),
    Update(String),
    /// The fingerprint was compared: the update goes on with it.
    Confirmed { name: String, fingerprint: String },
    /// Opens the question before a machine is taken out.
    AskRemove(String),
    Remove(String),
    /// Whether a request is told as a notification of the system.
    Notify(bool),
    /// A sheet is left.
    Close,
}

/// What the screen knows of the mesh beyond the workspace file.
#[derive(Clone, Debug, Default)]
pub(crate) struct MeshUi {
    pub(crate) machines: Vec<Machine>,
    /// The requests that are open, their texts made safe.
    pub(crate) requests: Vec<JoinRequest>,
    /// When the mesh was looked at last (seconds since 1970; 0: not yet).
    pub(crate) looked_at: u64,
    /// Why the last look could not be made, or that a list was cut.
    pub(crate) error: Option<Words>,
    /// The requests that were told to the system.
    pub(crate) notified: BTreeSet<String>,
    /// Since when a machine does not answer, by its name (seconds since 1970): the mesh only says that it does not answer now.
    pub(crate) silent: BTreeMap<String, u64>,
}

/// How often the mesh is looked at while the app runs, in seconds: a request lives five minutes.
pub(crate) const LOOK_EVERY_SECS: u64 = 15;

// ---- the work ----

/// One piece of work on a worker: a call to the mesh, and a look after it.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn MeshBackend>,
    call: Call,
}

#[derive(Clone)]
enum Call {
    Look,
    Accept { id: String, code: String, name: String },
    Refuse { id: String, name: String },
    Ask { id: String, name: String },
    Update { name: String, confirmed: Option<String> },
    Remove { name: String },
}

/// What a call was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Look,
    /// The name of the machine that asked.
    Accepted(String),
    Refused(String),
    Asked(String),
    Updated(String),
    Removed(String),
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) what: What,
    /// How the call went.
    pub(crate) result: Result<(), Words>,
    /// What the program said about a failure, for the activity list.
    pub(crate) why: Option<String>,
    /// The host key to compare before the call can be made.
    pub(crate) unconfirmed: Option<String>,
    pub(crate) machines: Result<Vec<Machine>, Words>,
    pub(crate) requests: Result<Vec<JoinRequest>, Words>,
    pub(crate) at: u64,
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    let at = azul_appkit::update::unix_now();
    let (what, result) = match job.call {
        Call::Look => (What::Look, Ok(())),
        Call::Accept { id, code, name } => {
            let result = backend.accept(&id, &code);
            (What::Accepted(name), result)
        }
        Call::Refuse { id, name } => {
            let result = backend.refuse(&id);
            (What::Refused(name), result)
        }
        Call::Ask { id, name } => {
            let result = backend.ask(&id);
            (What::Asked(name), result)
        }
        Call::Update { name, confirmed } => {
            let result = backend.update(&name, confirmed.as_deref());
            (What::Updated(name), result)
        }
        Call::Remove { name } => {
            let result = backend.remove(&name);
            (What::Removed(name), result)
        }
    };
    let why = result.as_ref().err().and_then(|error| error.log_text()).map(str::to_string);
    let unconfirmed = match &result {
        Err(azworkspace_core::mesh::MeshError::Unconfirmed { fingerprint }) => Some(fingerprint.clone()),
        _ => None,
    };
    let result = result.map_err(|error| error.words());
    let machines = backend.machines().map_err(|e| e.words());
    let requests = backend.requests(at).map_err(|e| e.words());
    Answer { what, result, why, unconfirmed, machines, requests, at }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    /// A call or a look goes to a worker. `busy` is the key of the words that are shown while it runs.
    Job { busy: &'static str, job: Job },
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<MeshSheet, Out>;

fn job(f: &Facts<'_>, call: Call) -> Job {
    Job { backend: f.backends.mesh.clone(), call }
}

/// The command that starts a call on a worker.
fn work(f: &Facts<'_>, busy: &'static str, call: Call) -> Cmd {
    Cmd::Out(Out::Job { busy, job: job(f, call) })
}

// ---- the timer ----

/// Whether there is a mesh to look at: a runner, a machine with the program, or a network of runners.
fn watching(model: &Workspace) -> bool {
    model.servers.iter().any(|s| s.programs.iter().any(|p| p.program == Program::Azci))
        || !model.runner_servers().is_empty()
        || !model.networks_of_kind(NetworkKind::Runners).is_empty()
}

/// The look that runs by itself: every quarter of a minute while the app runs, so that a request to join is seen in time.
/// Nothing looks by itself while the host says it is not calm (a sample run, a job that runs, the first setup).
pub(crate) fn due(st: &MeshUi, model: &Workspace, f: &Facts<'_>) -> Option<MeshAct> {
    if !f.calm || !watching(model) {
        return None;
    }
    (f.now.saturating_sub(st.looked_at) >= LOOK_EVERY_SECS).then_some(MeshAct::Look)
}

/// The lines of the mesh: a request that waits, a machine that does not answer.
pub(crate) fn lines(st: &MeshUi) -> Vec<Line> {
    let requests = st.requests.iter().map(|request| Line {
        id: format!("mesh-request:{}", request.id),
        level: Level::Warn,
        source: request.name.clone(),
        words: Words::new("azworkspace-mesh-line-request"),
        fix: None,
        place: Place::Runners,
    });
    let silent = st.machines.iter().filter_map(|machine| match machine.state {
        MachineState::Silent(minutes) if minutes >= 2 => Some(Line {
            id: format!("mesh-silent:{}", machine.name),
            level: Level::Fail,
            source: machine.name.clone(),
            words: Words::new("azworkspace-mesh-line-silent").arg("minutes", minutes),
            fix: None,
            place: Place::Runners,
        }),
        _ => None,
    });
    requests.chain(silent).collect()
}

// ---- the buttons ----

/// Whether the person who acts may answer requests and change the mesh. The words say so when not.
fn allowed(model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) -> bool {
    if f.may_manage_servers(model) {
        true
    } else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-runners-not-allowed"))));
        false
    }
}

/// The request with this id, as the screen lists it.
pub(crate) fn request<'a>(st: &'a MeshUi, id: &str) -> Option<&'a JoinRequest> {
    st.requests.iter().find(|r| r.id == id)
}

/// The name a sheet of the mesh has: for the state op.
pub(crate) fn name(sheet: &MeshSheet) -> &'static str {
    match sheet {
        MeshSheet::Request { .. } => "mesh-request",
        MeshSheet::Remove { .. } => "mesh-remove",
        MeshSheet::Confirm { .. } => "mesh-confirm",
    }
}

/// What the buttons of the mesh do.
pub(crate) fn update(st: &mut MeshUi, model: &mut Workspace, f: &Facts<'_>, msg: MeshAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        MeshAct::Look => {
            st.looked_at = f.now;
            cmds.push(work(f, "azworkspace-busy-mesh-look", Call::Look));
        }
        MeshAct::OpenRequest(id) => {
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Open(MeshSheet::Request { id }));
        }
        MeshAct::Accept(id) => {
            if !allowed(model, f, &mut cmds) {
                return cmds;
            }
            // the code on the screen is the one the person compared with the other machine's
            match request(st, &id).filter(|r| r.can_accept).map(|r| (r.code.clone(), r.name.clone())) {
                Some((code, name)) => {
                    cmds.push(Cmd::Notice(None));
                    cmds.push(work(f, "azworkspace-busy-mesh", Call::Accept { id, code, name }));
                }
                None => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-mesh-gone")))),
            }
        }
        MeshAct::Refuse(id) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                let name = request(st, &id).map(|r| r.name.clone()).unwrap_or_default();
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Refuse { id, name }));
            }
        }
        MeshAct::Ask(id) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                let name = request(st, &id).map(|r| r.name.clone()).unwrap_or_default();
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Ask { id, name }));
            }
        }
        MeshAct::Update(name) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Update { name, confirmed: None }));
            }
        }
        MeshAct::Confirmed { name, fingerprint } => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Close);
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Update { name, confirmed: Some(fingerprint) }));
            }
        }
        MeshAct::AskRemove(name) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Open(MeshSheet::Remove { name }));
            }
        }
        MeshAct::Remove(name) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Close);
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Remove { name }));
            }
        }
        MeshAct::Notify(on) => {
            model.set_notify_requests(on);
            cmds.push(Cmd::Save);
        }
        MeshAct::Close => cmds.push(Cmd::Close),
    }
    cmds
}

// ---- the answers ----

/// The words for a call that worked.
fn done_words(what: &What) -> Option<Words> {
    match what {
        What::Look => None,
        What::Accepted(name) => Some(Words::new("azworkspace-mesh-done-accepted").arg("name", name)),
        What::Refused(name) => Some(Words::new("azworkspace-mesh-done-refused").arg("name", name)),
        What::Asked(name) => Some(Words::new("azworkspace-mesh-done-asked").arg("name", name)),
        What::Updated(name) => Some(Words::new("azworkspace-mesh-done-updated").arg("name", name)),
        What::Removed(name) => Some(Words::new("azworkspace-mesh-done-removed").arg("name", name)),
    }
}

/// Puts an answer into the screen: the words for the person, the lists, the notices for the system. `sheet` is the sheet of the
/// mesh that lies open, if one does: the sheet of a request that is answered or ended closes.
pub(crate) fn apply(st: &mut MeshUi, model: &Workspace, f: &Facts<'_>, sheet: Option<&MeshSheet>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    if let Some(why) = &answer.why {
        cmds.push(Cmd::Log(answer.at, Words::new("azworkspace-log-why").arg("why", why.chars().take(300).collect::<String>())));
    }
    match &answer.result {
        Err(_) if answer.unconfirmed.is_some() => {
            if let (What::Updated(name), Some(fingerprint)) = (&answer.what, answer.unconfirmed.clone()) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Open(MeshSheet::Confirm { name: name.clone(), fingerprint }));
            }
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words.clone()))),
        Ok(()) => {
            if let Some(words) = done_words(&answer.what) {
                cmds.push(Cmd::Notice(Some(words)));
            }
        }
    }
    st.looked_at = answer.at;
    st.error = None;
    match answer.machines {
        Ok(list) => {
            let (mut list, note) = machine_list(list, f.limits);
            for machine in &mut list {
                if let MachineState::Silent(minutes) = &mut machine.state {
                    let since = *st.silent.entry(machine.name.clone()).or_insert(answer.at);
                    *minutes = (*minutes).max(u32::try_from(answer.at.saturating_sub(since) / 60).unwrap_or(u32::MAX));
                } else {
                    st.silent.remove(&machine.name);
                }
            }
            st.silent.retain(|name, _| list.iter().any(|machine| machine.name == *name));
            st.machines = list;
            st.error = note;
        }
        Err(words) => st.error = Some(words),
    }
    match answer.requests {
        Ok(list) => {
            let (list, note) = request_list(&list, answer.at, f.limits);
            let enabled = model.networks.notify_requests;
            for notice in notify_due(&list, &st.notified, answer.at, enabled, f.limits) {
                st.notified.insert(notice.id.clone());
                cmds.push(Cmd::Notify(Outgoing { id: notice.id.clone(), title: notice.title(), body: notice.body() }));
            }
            prune_notified(&mut st.notified, &list);
            st.requests = list;
            if st.error.is_none() {
                st.error = note;
            }
        }
        Err(words) => {
            st.requests = Vec::new();
            st.error = Some(words);
        }
    }
    // a request that is answered or ended is not on the sheet any more
    if let Some(MeshSheet::Request { id }) = sheet {
        if request(st, id).is_none() {
            cmds.push(Cmd::Close);
        }
    }
    cmds
}

#[cfg(test)]
#[path = "ws_mesh_test.rs"]
mod ws_mesh_test;
