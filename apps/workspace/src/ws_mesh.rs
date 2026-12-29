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

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azlin_update_list::Verdict;
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    installs::Program,
    mesh::{clean_text, machine_list, notify_due, prune_notified, request_list, Found, JoinRequest, Machine, MachineKind, MachineState, Machines, MeshBackend, MeshError, Removed, NAME_CHARS},
    networks::NetworkKind,
    runner_rules::{Rules, RunnerList},
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_lines::{Line, Place},
    ws_notify::{About, Outgoing},
    ws_sign_out::{Kind, Left},
};

/// A machine that a button means: the id is what is sent, the name what a person reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) id: String,
    pub(crate) name: String,
}

impl Named {
    pub(crate) fn of(machine: &Machine) -> Named {
        Named { id: machine.id.clone(), name: machine.name.clone() }
    }
}

/// What lies over the Runners section for the mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MeshSheet {
    /// One request to join, with the code and the fingerprint to compare.
    Request { id: String },
    /// The question before a machine leaves the mesh.
    Remove { machine: Named, kind: MachineKind },
    /// The host key of a machine that nobody confirmed yet, to compare; `update` says that an update waits for it.
    HostKey { machine: Named, host: String, fingerprint: String, update: bool },
}

/// What the buttons of the mesh do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MeshAct {
    /// Looks at the machines and the requests.
    Look,
    /// The same, and asks the machines that were added over SSH.
    Check,
    OpenRequest(String),
    /// Accepts the request: the code the person compared is the one on the screen.
    Accept(String),
    Refuse(String),
    /// Passes the request on to the founder of the mesh.
    Ask(String),
    Update(Named),
    /// Updates the machine; its host key has this fingerprint, the person compared it.
    UpdateTrusted(Named, String),
    /// Reads the host key of a machine that nobody confirmed yet, for the question about it.
    AskTrust(Named),
    /// The host key of the machine has this fingerprint, the person compared it.
    Trust(Named, String),
    /// Opens the question before a machine is taken out.
    AskRemove(Named, MachineKind),
    Remove(Named, MachineKind),
    /// Signs what a machine may do, and hands it out.
    SaveRules(Box<Draft>),
    /// Makes a member an agent, or an agent a member again.
    SetAgent(String, bool),
    /// Looks for servers on the local network, for the form that adds one.
    Find,
    /// Puts the server at this place of the list into the form.
    Take(usize),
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
    /// What each machine of the network may do and follows; none while nobody asked and in no network.
    pub(crate) rules: Option<RunnerList>,
    /// When the look that runs by itself asked for them last, and when the work that brought them began.
    pub(crate) rules_asked: u64,
    pub(crate) rules_at: u64,
    /// Why the last question about them had no answer.
    pub(crate) rules_error: Option<Words>,
    /// The servers of the local network that answered; none while nobody looked.
    pub(crate) found: Option<Vec<Found>>,
    /// The name that the last of them put into the form: the next one takes its place, a name the person typed stays.
    pub(crate) taken_name: Option<String>,
    /// The machine whose update runs: by its id.
    pub(crate) updating: Option<String>,
    /// How the last update of each machine ended, by its id, while the window is open.
    pub(crate) ended: BTreeMap<String, UpdateEnd>,
}

/// How long the local network is listened to, in seconds.
const FIND_SECS: u32 = 3;

/// How often the mesh is looked at while the app runs, in seconds: a request lives five minutes.
pub(crate) const LOOK_EVERY_SECS: u64 = 15;

/// How often the machines are asked which settings they follow while the Runners tab is on show, in seconds.
const RULES_EVERY_SECS: u64 = 60;

// ---- the work ----

/// One piece of work on a worker: a call to the mesh, and a look after it.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn MeshBackend>,
    call: Call,
    /// The machines are asked what they follow after the call.
    rules: bool,
}

/// A change of what a machine may do that is not saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    /// The id of the machine.
    pub(crate) id: String,
    /// What azci held when the first switch was pressed: a change that somebody else saved since is not written over.
    pub(crate) was: Rules,
    pub(crate) rules: Rules,
}

impl Job {
    /// What is not done when it does not come to run.
    pub(crate) const fn left(&self) -> Left {
        match &self.call {
            Call::Update { .. } => Left::Update,
            Call::SaveRules { .. } | Call::SetAgent { .. } => Left::Settings,
            Call::Look | Call::Check | Call::Find | Call::Accept { .. } | Call::Refuse { .. } | Call::Ask { .. } | Call::Trust { .. } | Call::Remove { .. } => Left::Servers,
        }
    }

    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Look | Call::Check | Call::Find => Kind::Looks,
            Call::Accept { .. } | Call::Refuse { .. } | Call::Ask { .. } | Call::Update { .. } | Call::Trust { .. } | Call::Remove { .. } | Call::SaveRules { .. } | Call::SetAgent { .. } => Kind::Changes,
        }
    }
}

#[derive(Clone)]
enum Call {
    Look,
    Check,
    Find,
    Accept { id: String, code: String, name: String },
    Refuse { id: String, code: String, name: String },
    Ask { id: String, code: String, name: String },
    Update { machine: Named, host_key: Option<String> },
    Trust { machine: Named, host_key: Option<String> },
    Remove { machine: Named, kind: MachineKind },
    SaveRules { name: String, draft: Box<Draft> },
    SetAgent { id: String, name: String, on: bool },
}

/// How the last update of a machine ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdateEnd {
    pub(crate) verdict: Verdict,
    pub(crate) words: Words,
}

impl UpdateEnd {
    /// `None` when the machine first asks something, for example for a password: the action goes on after the answer.
    fn of(machine: &Named, result: &Result<(), MeshError>) -> Option<UpdateEnd> {
        let error = match result {
            Ok(()) => return Some(UpdateEnd { verdict: Verdict::Good, words: Words::new("azworkspace-mesh-done-updated").arg("name", &machine.name) }),
            Err(error) => error,
        };
        let verdict = match error {
            MeshError::HostKey { .. } => return None,
            MeshError::WentBack(_) => Verdict::WentBack,
            MeshError::NeedsLook(_) | MeshError::Unreachable | MeshError::Gone | MeshError::CodeDiffers | MeshError::Refused(_) | MeshError::NotBuilt(_) | MeshError::Failed(_) => Verdict::Look,
        };
        Some(UpdateEnd { verdict, words: error.words() })
    }
}

/// What a call was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Look,
    /// The name of the machine that asked.
    Accepted(String),
    Refused(String),
    Asked(String),
    Updated(Named),
    Trusted(String),
    Removed(String),
    /// Taken out, and these machines still have the old list.
    RemovedNotYetAt(String, Vec<String>),
    /// The name of the machine, and the change that was sent.
    RulesSaved(String, Box<Draft>),
    /// The name, and whether it is an agent now.
    AgentSet(String, bool),
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) what: What,
    /// How the call went.
    pub(crate) result: Result<(), Words>,
    /// How an update ended, when the call was one.
    pub(crate) update: Option<UpdateEnd>,
    /// A question the call ended with: the sheet that asks it.
    pub(crate) question: Option<MeshSheet>,
    /// The servers of the local network, when they were looked for.
    pub(crate) found: Option<Vec<Found>>,
    pub(crate) machines: Result<Machines, Words>,
    pub(crate) requests: Result<Vec<JoinRequest>, Words>,
    /// What each machine of the network follows, when it was asked.
    pub(crate) rules: Option<Result<Option<RunnerList>, Words>>,
    pub(crate) at: u64,
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    let at = azul_appkit::update::unix_now();
    let (mut question, mut found, mut rules, mut update) = (None, None, None, None);
    let asks_rules = job.rules;
    // a machine whose key was just confirmed can be asked now
    let asks = matches!(job.call, Call::Check | Call::Trust { host_key: Some(_), .. });
    let (what, result) = match job.call {
        Call::Look | Call::Check => (What::Look, Ok(())),
        Call::Find => match backend.discover(FIND_SECS) {
            Ok(list) => {
                found = Some(list);
                (What::Look, Ok(()))
            }
            Err(e) => (What::Look, Err(e.words())),
        },
        Call::Accept { id, code, name } => {
            let result = backend.accept(&id, &code).map_err(|e| e.words());
            (What::Accepted(name), result)
        }
        Call::Refuse { id, code, name } => {
            let result = backend.refuse(&id, &code).map_err(|e| e.words());
            (What::Refused(name), result)
        }
        Call::Ask { id, code, name } => {
            let result = backend.ask(&id, &code).map_err(|e| e.words());
            (What::Asked(name), result)
        }
        Call::Update { machine, host_key } => {
            let result = backend.update(&machine.id, host_key.as_deref());
            update = UpdateEnd::of(&machine, &result);
            let result = result.map_err(|e| {
                if let MeshError::HostKey { host, fingerprint } = &e {
                    question = Some(MeshSheet::HostKey { machine: machine.clone(), host: clean_text(host, NAME_CHARS), fingerprint: fingerprint.clone(), update: true });
                }
                e.words()
            });
            (What::Updated(machine), result)
        }
        Call::Trust { machine, host_key } => {
            let result = match backend.trust(&machine.id, host_key.as_deref()) {
                // the question is what was asked for: the sheet says it, no notice
                Err(MeshError::HostKey { host, fingerprint }) => {
                    question = Some(MeshSheet::HostKey { machine: machine.clone(), host: clean_text(&host, NAME_CHARS), fingerprint, update: false });
                    return look_after(What::Look, Ok(()), question, None, None, backend, false, at);
                }
                other => other.map_err(|e| e.words()),
            };
            (What::Trusted(machine.name), result)
        }
        Call::Remove { machine, kind } => {
            match backend.remove(&machine.id, kind) {
                Ok(Removed::Everywhere) => (What::Removed(machine.name), Ok(())),
                Ok(Removed::NotYetAt(others)) => (What::RemovedNotYetAt(machine.name, others), Ok(())),
                Err(e) => (What::Removed(machine.name), Err(e.words())),
            }
        }
        Call::SaveRules { name, draft } => {
            let result = backend.save_rules(&draft.id, &draft.was, &draft.rules).map(|list| rules = Some(Ok(Some(list)))).map_err(|e| e.words());
            (What::RulesSaved(name, draft), result)
        }
        Call::SetAgent { id, name, on } => {
            let result = backend.set_agent(&id, on).map(|list| rules = Some(Ok(Some(list)))).map_err(|e| e.words());
            (What::AgentSet(name, on), result)
        }
    };
    if asks_rules && rules.is_none() {
        rules = Some(backend.rules().map_err(|e| e.words()));
    }
    Answer { update, ..look_after(what, result, question, found, rules, backend, asks, at) }
}

/// The look after a call. With `asks` the machines that were added over SSH are asked too.
#[allow(clippy::too_many_arguments)]
fn look_after(what: What, result: Result<(), Words>, question: Option<MeshSheet>, found: Option<Vec<Found>>, rules: Option<Result<Option<RunnerList>, Words>>, backend: &dyn MeshBackend, asks: bool, at: u64) -> Answer {
    let machines = if asks { backend.ask_machines() } else { backend.machines() }.map_err(|e| e.words());
    let requests = backend.requests(at).map_err(|e| e.words());
    Answer { what, result, update: None, question, found, machines, requests, rules, at }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    /// A call or a look goes to a worker. `busy` is the key of the words that are shown while it runs.
    Job { busy: &'static str, job: Job },
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<MeshSheet, Out>;

fn job(f: &Facts<'_>, call: Call, rules: bool) -> Job {
    Job { backend: f.backends.mesh.clone(), call, rules }
}

/// The command that starts a call on a worker.
fn work(f: &Facts<'_>, busy: &'static str, call: Call) -> Cmd {
    // what changes the network, or was asked for, is followed by the question what each machine follows
    let rules = !matches!(call, Call::Look | Call::Find);
    Cmd::Out(Out::Job { busy, job: job(f, call, rules) })
}

// ---- the timer ----

/// Whether there is a mesh to look at: a runner, a machine with the program, or a network of runners.
fn watching(model: &Workspace) -> bool {
    model.servers.iter().any(|s| s.programs.iter().any(|p| p.program == Program::Azci))
        || !model.runner_servers().is_empty()
        || !model.networks_of_kind(NetworkKind::Runners).is_empty()
}

/// Whether the page that shows what each machine follows is on show and its answers are a minute old, or not there yet.
fn asks_rules(st: &MeshUi, f: &Facts<'_>) -> bool {
    f.shown && f.now.saturating_sub(st.rules_asked) >= RULES_EVERY_SECS
}

/// The look that runs by itself: every quarter of a minute while the app runs, so that a request to join is seen in time.
/// Nothing looks by itself while the host says it is not calm (a sample run, a job that runs, the first setup).
pub(crate) fn due(st: &MeshUi, model: &Workspace, f: &Facts<'_>) -> Option<MeshAct> {
    if !f.calm || !watching(model) {
        return None;
    }
    (f.now.saturating_sub(st.looked_at) >= LOOK_EVERY_SECS || asks_rules(st, f)).then_some(MeshAct::Look)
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
            id: format!("mesh-silent:{}", machine.id),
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

/// The name of a machine of the network, or what stands for one that is gone.
fn runner_name(st: &MeshUi, id: &str) -> String {
    st.rules.as_ref().and_then(|rules| rules.get(id)).map_or_else(|| id.to_string(), |runner| clean_text(&runner.name, NAME_CHARS))
}

/// The code and the name of the request as the screen shows them: what the person who presses a button beside them decided about.
fn shown(st: &MeshUi, id: &str) -> Option<(String, String)> {
    request(st, id).map(|r| (r.code.clone(), r.name.clone()))
}

/// The name a sheet of the mesh has: for the state op.
pub(crate) fn name(sheet: &MeshSheet) -> &'static str {
    match sheet {
        MeshSheet::Request { .. } => "mesh-request",
        MeshSheet::Remove { .. } => "mesh-remove",
        MeshSheet::HostKey { .. } => "mesh-host-key",
    }
}

/// What the buttons of the mesh do.
pub(crate) fn update(st: &mut MeshUi, model: &mut Workspace, f: &Facts<'_>, msg: MeshAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match msg {
        MeshAct::Look => {
            st.looked_at = f.now;
            let rules = asks_rules(st, f);
            if rules {
                st.rules_asked = f.now;
            }
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-mesh-look", job: job(f, Call::Look, rules) }));
        }
        MeshAct::Check => {
            st.looked_at = f.now;
            cmds.push(work(f, "azworkspace-busy-mesh-look", Call::Check));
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
                match shown(st, &id) {
                    Some((code, name)) => {
                        cmds.push(Cmd::Notice(None));
                        cmds.push(work(f, "azworkspace-busy-mesh", Call::Refuse { id, code, name }));
                    }
                    None => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-mesh-gone")))),
                }
            }
        }
        MeshAct::Ask(id) => {
            if allowed(model, f, &mut cmds) {
                match shown(st, &id) {
                    Some((code, name)) => {
                        cmds.push(Cmd::Notice(None));
                        cmds.push(work(f, "azworkspace-busy-mesh", Call::Ask { id, code, name }));
                    }
                    None => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-mesh-gone")))),
                }
            }
        }
        MeshAct::Update(machine) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                begins(st, &machine);
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Update { machine, host_key: None }));
            }
        }
        MeshAct::UpdateTrusted(machine, fingerprint) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Close);
                begins(st, &machine);
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Update { machine, host_key: Some(fingerprint) }));
            }
        }
        MeshAct::AskTrust(machine) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Trust { machine, host_key: None }));
            }
        }
        MeshAct::Trust(machine, fingerprint) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Close);
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Trust { machine, host_key: Some(fingerprint) }));
            }
        }
        MeshAct::AskRemove(machine, kind) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Open(MeshSheet::Remove { machine, kind }));
            }
        }
        MeshAct::Remove(machine, kind) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Close);
                cmds.push(work(f, "azworkspace-busy-mesh", Call::Remove { machine, kind }));
            }
        }
        MeshAct::SaveRules(draft) => {
            if allowed(model, f, &mut cmds) {
                let name = runner_name(st, &draft.id);
                cmds.push(Cmd::Notice(None));
                cmds.push(work(f, "azworkspace-busy-mesh", Call::SaveRules { name, draft }));
            }
        }
        MeshAct::SetAgent(id, on) => {
            if allowed(model, f, &mut cmds) {
                let name = runner_name(st, &id);
                cmds.push(Cmd::Notice(None));
                cmds.push(work(f, "azworkspace-busy-mesh", Call::SetAgent { id, name, on }));
            }
        }
        MeshAct::Find => cmds.push(work(f, "azworkspace-busy-server-find", Call::Find)),
        // the form is the window's: `ws_host_mesh` fills it
        MeshAct::Take(_) => {}
        MeshAct::Notify(on) => {
            model.set_notify_requests(on);
            cmds.push(Cmd::Save);
        }
        MeshAct::Close => cmds.push(Cmd::Close),
    }
    cmds
}

fn begins(st: &mut MeshUi, machine: &Named) {
    st.ended.remove(&machine.id);
    st.updating = Some(machine.id.clone());
}

// ---- the answers ----

/// The words for a call that worked.
fn done_words(what: &What) -> Option<Words> {
    match what {
        What::Look => None,
        What::Accepted(name) => Some(Words::new("azworkspace-mesh-done-accepted").arg("name", name)),
        What::Refused(name) => Some(Words::new("azworkspace-mesh-done-refused").arg("name", name)),
        What::Asked(name) => Some(Words::new("azworkspace-mesh-done-asked").arg("name", name)),
        What::Updated(name) => Some(Words::new("azworkspace-mesh-done-updated").arg("name", &name.name)),
        What::Trusted(name) => Some(Words::new("azworkspace-mesh-done-trusted").arg("name", name)),
        What::Removed(name) => Some(Words::new("azworkspace-mesh-done-removed").arg("name", name)),
        What::RemovedNotYetAt(name, others) => Some(Words::new("azworkspace-mesh-done-removed-not-yet").arg("name", name).arg("machines", others.join(", "))),
        What::RulesSaved(name, _) => Some(Words::new("azworkspace-runner-saved").arg("name", name)),
        What::AgentSet(name, on) => Some(Words::new(if *on { "azworkspace-runner-agent-on" } else { "azworkspace-runner-agent-off" }).arg("name", name)),
    }
}

/// Puts an answer into the screen: the words for the person, the lists, the notices for the system. `sheet` is the sheet of the
/// mesh that lies open, if one does: the sheet of a request that is answered or ended closes.
pub(crate) fn apply(st: &mut MeshUi, model: &Workspace, f: &Facts<'_>, sheet: Option<&MeshSheet>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match &answer.result {
        Err(words) => cmds.push(Cmd::Notice(Some(words.clone()))),
        Ok(()) => {
            if let Some(words) = done_words(&answer.what) {
                cmds.push(Cmd::Notice(Some(words)));
            }
        }
    }
    if let Some(found) = answer.found {
        st.found = Some(found);
    }
    // looks wait while an update runs, so the first answer of a look means that the update is over
    st.updating = None;
    if let (What::Updated(machine), Some(end)) = (&answer.what, answer.update) {
        st.ended.insert(machine.id.clone(), end);
    }
    st.looked_at = answer.at;
    st.error = None;
    // an older question may be answered after a newer one
    if let Some(rules) = answer.rules.filter(|_| answer.at >= st.rules_at) {
        st.rules_at = answer.at;
        st.rules_error = None;
        match rules {
            Ok(rules) => st.rules = rules,
            Err(words) => st.rules_error = Some(words),
        }
    }
    match answer.machines {
        Ok(found) => {
            let (list, note) = machine_list(found.list, f.limits);
            st.machines = list;
            // that machines are missing says more than that the list was cut
            st.error = found.missing.or(found.relay).or(note);
        }
        Err(words) => st.error = Some(words),
    }
    match answer.requests {
        Ok(list) => {
            let (list, note) = request_list(&list, answer.at, f.limits);
            let enabled = model.networks.notify_requests;
            for notice in notify_due(&list, &st.notified, answer.at, enabled, f.limits) {
                st.notified.insert(notice.id.clone());
                cmds.push(Cmd::Notify(Outgoing { about: About::Joining, id: notice.id.clone(), title: notice.title(), body: notice.body() }));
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
    if let Some(question) = answer.question {
        cmds.push(Cmd::Open(question));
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
