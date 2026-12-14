//! The mesh of the runners: the machines that build together, and the machines that ask to join.
//! What the window holds of them while it runs, and what its buttons do.
//!
//! The model is the core crate's (`mesh`): it cleans every text a foreign machine sends, caps the
//! lists, and says which requests are worth a notification. The seam is `MeshBackend`. This file
//! decides who acts, what is open, starts the calls on a worker, and puts the answers into the
//! window. Every call is followed by a look at the machines and the requests, so that the screen
//! shows what the program says.
//!
//! A request to join is answered by a person who has compared the code and the fingerprint on
//! both screens: the sheet shows both, and the button that accepts is not the one a key press
//! reaches. The notification of a request names the machine and nothing else. It is posted once
//! for each request (its id is the id of the request), only while the setting is on, and the card
//! and the line in the list of lines carry the same news where notifications are not there.

use std::{collections::BTreeSet, sync::Arc};

use azworkspace_core::{
    checks::Level,
    installs::Program,
    mesh::{machine_list, notify_due, prune_notified, request_list, JoinRequest, Machine, MachineState, MeshBackend},
    networks::NetworkKind,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{Next, WsJob},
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
    /// Opens the question before a machine is taken out.
    AskRemove(String),
    Remove(String),
    /// Whether a request is told as a notification of the system.
    Notify(bool),
    /// A sheet is left.
    Close,
}

/// What the window knows of the mesh beyond the workspace file.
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
}

/// How often the mesh is looked at while the window runs, in seconds: a request lives five minutes.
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
    Update { name: String },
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
            let result = backend.accept(&id, &code).map_err(|e| e.words());
            (What::Accepted(name), result)
        }
        Call::Refuse { id, name } => {
            let result = backend.refuse(&id).map_err(|e| e.words());
            (What::Refused(name), result)
        }
        Call::Ask { id, name } => {
            let result = backend.ask(&id).map_err(|e| e.words());
            (What::Asked(name), result)
        }
        Call::Update { name } => {
            let result = backend.update(&name).map_err(|e| e.words());
            (What::Updated(name), result)
        }
        Call::Remove { name } => {
            let result = backend.remove(&name).map_err(|e| e.words());
            (What::Removed(name), result)
        }
    };
    let machines = backend.machines().map_err(|e| e.words());
    let requests = backend.requests(at).map_err(|e| e.words());
    Answer { what, result, machines, requests, at }
}

fn job(ws: &Ws, call: Call) -> WsJob {
    WsJob::Mesh(Box::new(Job { backend: ws.services.backends.mesh.clone(), call }))
}

// ---- the timer ----

/// Whether there is a mesh to look at: a runner, a machine with the program, or a network of runners.
fn watching(ws: &Ws) -> bool {
    ws.workspace.servers.iter().any(|s| s.programs.iter().any(|p| p.program == Program::Azci))
        || !ws.workspace.runner_servers().is_empty()
        || !ws.workspace.networks_of_kind(NetworkKind::Runners).is_empty()
}

/// The look that runs by itself: every quarter of a minute while the window runs, so that a request to join is seen in time.
/// A sample run never looks by itself.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<MeshAct> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || !watching(ws) {
        return None;
    }
    (now.saturating_sub(ws.mesh_ui.looked_at) >= LOOK_EVERY_SECS).then_some(MeshAct::Look)
}

/// The lines of the mesh: a request that waits, a machine that does not answer.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let requests = ws.mesh_ui.requests.iter().map(|request| Line {
        id: format!("mesh-request:{}", request.id),
        level: Level::Warn,
        source: request.name.clone(),
        words: Words::new("azworkspace-mesh-line-request"),
        fix: None,
        place: Place::Runners,
    });
    let silent = ws.mesh_ui.machines.iter().filter_map(|machine| match machine.state {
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
fn allowed(ws: &mut Ws) -> bool {
    if ws.may_change_runners() {
        true
    } else {
        ws.notice = Some(Words::new("azworkspace-runners-not-allowed"));
        false
    }
}

/// The request with this id, as the screen lists it.
pub(crate) fn request<'a>(ws: &'a Ws, id: &str) -> Option<&'a JoinRequest> {
    ws.mesh_ui.requests.iter().find(|r| r.id == id)
}

/// The name a sheet of the mesh has: for the state op.
pub(crate) fn name(sheet: &MeshSheet) -> &'static str {
    match sheet {
        MeshSheet::Request { .. } => "mesh-request",
        MeshSheet::Remove { .. } => "mesh-remove",
    }
}

/// What the buttons of the mesh do.
pub(crate) fn reduce(ws: &mut Ws, act: MeshAct, out: &mut Vec<Effect>) {
    match act {
        MeshAct::Look => {
            ws.mesh_ui.looked_at = azul_appkit::update::unix_now();
            let look = job(ws, Call::Look);
            work(ws, "azworkspace-busy-mesh-look", look, out);
        }
        MeshAct::OpenRequest(id) => {
            ws.notice = None;
            ws.sheet = Sheet::Mesh(MeshSheet::Request { id });
        }
        MeshAct::Accept(id) => {
            if !allowed(ws) {
                return;
            }
            // the code on the screen is the one the person compared with the other machine's
            match request(ws, &id).filter(|r| r.can_accept).map(|r| (r.code.clone(), r.name.clone())) {
                Some((code, name)) => {
                    ws.notice = None;
                    let call = job(ws, Call::Accept { id, code, name });
                    work(ws, "azworkspace-busy-mesh", call, out);
                }
                None => ws.notice = Some(Words::new("azworkspace-mesh-gone")),
            }
        }
        MeshAct::Refuse(id) => {
            if allowed(ws) {
                ws.notice = None;
                let name = request(ws, &id).map(|r| r.name.clone()).unwrap_or_default();
                let call = job(ws, Call::Refuse { id, name });
                work(ws, "azworkspace-busy-mesh", call, out);
            }
        }
        MeshAct::Ask(id) => {
            if allowed(ws) {
                ws.notice = None;
                let name = request(ws, &id).map(|r| r.name.clone()).unwrap_or_default();
                let call = job(ws, Call::Ask { id, name });
                work(ws, "azworkspace-busy-mesh", call, out);
            }
        }
        MeshAct::Update(name) => {
            if allowed(ws) {
                ws.notice = None;
                let call = job(ws, Call::Update { name });
                work(ws, "azworkspace-busy-mesh", call, out);
            }
        }
        MeshAct::AskRemove(name) => {
            if allowed(ws) {
                ws.notice = None;
                ws.sheet = Sheet::Mesh(MeshSheet::Remove { name });
            }
        }
        MeshAct::Remove(name) => {
            if allowed(ws) {
                ws.notice = None;
                ws.sheet = Sheet::None;
                let call = job(ws, Call::Remove { name });
                work(ws, "azworkspace-busy-mesh", call, out);
            }
        }
        MeshAct::Notify(on) => {
            ws.workspace.set_notify_requests(on);
            out.push(Effect::Save);
        }
        MeshAct::Close => ws.sheet = Sheet::None,
    }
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

/// Puts an answer into the window: the words for the person, the lists, the notices for the system.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let limits = ws.limits.clone();
    match &answer.result {
        Err(words) => ws.notice = Some(words.clone()),
        Ok(()) => {
            if let Some(words) = done_words(&answer.what) {
                ws.notice = Some(words);
            }
        }
    }
    ws.mesh_ui.looked_at = answer.at;
    ws.mesh_ui.error = None;
    match answer.machines {
        Ok(list) => {
            let (list, note) = machine_list(list, &limits);
            ws.mesh_ui.machines = list;
            ws.mesh_ui.error = note;
        }
        Err(words) => ws.mesh_ui.error = Some(words),
    }
    match answer.requests {
        Ok(list) => {
            let (list, note) = request_list(&list, answer.at, &limits);
            let enabled = ws.workspace.networks.notify_requests;
            for notice in notify_due(&list, &ws.mesh_ui.notified, answer.at, enabled, &limits) {
                ws.mesh_ui.notified.insert(notice.id.clone());
                ws.outbox.push(Outgoing { id: notice.id.clone(), title: notice.title(), body: notice.body() });
            }
            prune_notified(&mut ws.mesh_ui.notified, &list);
            ws.mesh_ui.requests = list;
            if ws.mesh_ui.error.is_none() {
                ws.mesh_ui.error = note;
            }
        }
        Err(words) => {
            ws.mesh_ui.requests = Vec::new();
            ws.mesh_ui.error = Some(words);
        }
    }
    // a request that is answered or ended is not on the sheet any more
    if let Sheet::Mesh(MeshSheet::Request { id }) = &ws.sheet {
        if request(ws, id).is_none() {
            ws.sheet = Sheet::None;
        }
    }
    Next::default()
}

#[cfg(test)]
#[path = "ws_mesh_test.rs"]
mod ws_mesh_test;
