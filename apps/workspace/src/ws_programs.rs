//! The programs on a server (azproxy for pages, azci for runners): what the screen holds while one
//! is put on a server, and what its buttons do.
//!
//! The model is the core crate's (`installs`): it makes the plan (login, host key, name), the
//! seam `InstallBackend` walks the four counted steps, and the model notes what was installed.
//! This file decides who acts, asks its host to start the install on a worker (a call may wait for a server) and
//! puts its answers into the screen: each step as it begins, the end with its words. It reaches nothing but what
//! [`Facts`] and the model give it (`screen`). A server that got azproxy joins the network `default` at once, and one that got
//! azci the network of the runners, when there is none or only one: the person never has to know the word "network" for the first server.
//!
//! Several programs are as many installs one after the other: the next starts when the one before ended
//! well. An install that stopped says where, and what stays done is left as it is: the same
//! button runs it again.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::{Went, Workspace},
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Installed, Program},
    networks::{MemberChange, NetworkKind},
    pages::PagesCtx,
    words::Words,
};

use crate::{
    screen::{self, Facts, Seat},
    ws_sign_out::Left,
};

/// What lies over the page in the Servers section for a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProgramSheet {
    /// The counted steps of the install that runs or ran last.
    Install,
}

/// Where the counted steps of an install stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepsIn {
    /// In a sheet of their own.
    Sheet,
    /// On the page that has the button.
    Page,
}

/// What the buttons of the programs do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProgramsAct {
    /// Puts a program on a server, or brings it to this version (the same walk again).
    Install { server: String, program: Program },
    /// Puts these programs on a server, one after the other.
    InstallMany { server: String, programs: Vec<Program>, steps: StepsIn },
    /// The sheet of the install that runs is opened again.
    Show,
    /// The sheet of the install is closed.
    Done,
    /// The server of the install goes to the networks, where the program is put in one.
    OpenNetworks,
}

/// One install (or two) as the sheet shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InstallRun {
    /// The server's id and name.
    pub(crate) server: String,
    pub(crate) server_name: String,
    /// The program that runs now, with its plan.
    pub(crate) plan: InstallPlan,
    /// The programs that follow it.
    pub(crate) later: Vec<Program>,
    /// How many programs the whole run has, and which one is on (from 1).
    pub(crate) total: usize,
    pub(crate) index: usize,
    /// The step that began last (0: none yet).
    pub(crate) stage: u8,
    /// What the programs that are done said.
    pub(crate) done: Vec<(Program, Installed)>,
    /// How the program that ran ended; none while it runs.
    pub(crate) ended: Option<Result<Installed, Words>>,
    /// The step the install stopped at, when it stopped at one.
    pub(crate) failed_at: Option<u8>,
    /// The network the server was put in when the program ended well.
    pub(crate) joined: Option<String>,
}

impl InstallRun {
    /// Whether the program of the sheet still runs.
    pub(crate) fn running(&self) -> bool {
        self.ended.is_none()
    }
}

/// What the screen holds of the programs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgramsUi {
    pub(crate) run: Option<InstallRun>,
}

impl ProgramsUi {
    /// Whether an install is on its way.
    pub(crate) fn install_running(&self) -> bool {
        self.run.as_ref().is_some_and(InstallRun::running)
    }
}

// ---- the work ----

/// One piece of work on a worker: the install of one program on one server.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn InstallBackend>,
    plan: InstallPlan,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// A step began (sent while the job still runs).
    Step { server: String, program: Program, stage: u8 },
    /// The install ended.
    Ended { plan: InstallPlan, result: Result<Installed, InstallError>, at: u64 },
}

/// Runs `job`. Blocking: a worker calls it. `emit` is handed each step as it begins.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    let (server, program) = (job.plan.server.clone(), job.plan.program);
    let result = job.backend.install(&job.plan, &mut |stage: InstallStage| emit(Answer::Step { server: server.clone(), program, stage: stage.number() }));
    Answer::Ended { plan: job.plan, result, at: azul_appkit::update::unix_now() }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    /// An install goes to a worker. `busy` is the key of the words the window shows while it runs.
    Job { busy: &'static str, job: Job },
    /// This change of a network of pages (its id) goes to its machines: a server joined it.
    Sync(String, MemberChange),
    /// The networks of a kind are shown.
    OpenNetworks(NetworkKind),
    /// This is not done, and the next sign-in tells it.
    Leave(Left),
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<ProgramSheet, Out>;

// ---- the buttons ----

/// What a run is made of when it is the first of several: the programs that follow, how many there are, which one is on, and
/// what the ones that are done said.
type Series = (Vec<Program>, usize, usize, Vec<(Program, Installed)>);

/// Starts the install of `program` on `server`: the role is added when the server has not got it, the plan is made from what
/// the person confirmed, and the work is handed to the host. `Err` says why not, in words.
fn start(st: &mut ProgramsUi, model: &mut Workspace, f: &Facts<'_>, server: &str, program: Program, series: Option<Series>) -> Result<Job, Words> {
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    model.add_server_role(&c, server, program.role())?;
    let plan = model.plan_install(&c, server, program)?;
    let (later, total, index, done) = series.unwrap_or_else(|| (Vec::new(), 1, 1, Vec::new()));
    let server_name = plan.server_name.clone();
    st.run = Some(InstallRun { server: server.to_string(), server_name, plan: plan.clone(), later, total, index, stage: 0, done, ended: None, failed_at: None, joined: None });
    Ok(Job { backend: f.backends.install.clone(), plan })
}

/// What the buttons of the programs do.
pub(crate) fn update(st: &mut ProgramsUi, model: &mut Workspace, f: &Facts<'_>, act: ProgramsAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        ProgramsAct::Install { server, program } => begin(st, model, f, &server, &[program], StepsIn::Sheet, &mut cmds),
        ProgramsAct::InstallMany { server, programs, steps } => begin(st, model, f, &server, &programs, steps, &mut cmds),
        ProgramsAct::Show => {
            if st.run.is_some() {
                cmds.push(Cmd::Open(ProgramSheet::Install));
            }
        }
        ProgramsAct::Done => cmds.push(Cmd::Close),
        ProgramsAct::OpenNetworks => {
            let kind = st.run.as_ref().map_or(NetworkKind::Pages, |r| r.plan.program.network_kind());
            cmds.push(Cmd::Close);
            cmds.push(Cmd::Out(Out::OpenNetworks(kind)));
        }
    }
    cmds
}

/// The first of `programs` starts, the others wait for it.
fn begin(st: &mut ProgramsUi, model: &mut Workspace, f: &Facts<'_>, server: &str, programs: &[Program], steps: StepsIn, cmds: &mut Vec<Cmd>) {
    if st.install_running() {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-program-busy"))));
        return;
    }
    let Some((first, rest)) = programs.split_first() else { return };
    cmds.push(Cmd::Notice(None));
    match start(st, model, f, server, *first, Some((rest.to_vec(), programs.len(), 1, Vec::new()))) {
        Ok(job) => {
            match steps {
                StepsIn::Sheet => cmds.push(Cmd::Open(ProgramSheet::Install)),
                StepsIn::Page => {}
            }
            cmds.push(Cmd::Save);
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-program", job }));
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

// ---- the answers ----

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut ProgramsUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    match answer {
        Answer::Step { server, program, stage } => {
            if let Some(run) = st.run.as_mut().filter(|r| r.server == server && r.plan.program == program && r.running()) {
                run.stage = run.stage.max(stage);
            }
            Vec::new()
        }
        Answer::Ended { plan, result, at } => ended(st, model, f, &plan, result, at),
    }
}

/// An install ended: the model notes the program, the server joins its network, the next program of the run starts.
fn ended(st: &mut ProgramsUi, model: &mut Workspace, f: &Facts<'_>, plan: &InstallPlan, result: Result<Installed, InstallError>, at: u64) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    // an answer that is not about the run the screen holds is left alone
    if !st.run.as_ref().is_some_and(|r| r.server == plan.server && r.plan.program == plan.program && r.running()) {
        return cmds;
    }
    let Some(mut run) = st.run.take() else { return cmds };
    match result {
        Ok(installed) => match model.note_installed(plan, &installed, at) {
            Ok(()) => {
                cmds.push(Cmd::Save);
                run.joined = join_first_network(model, f, plan, &mut cmds);
                run.done.push((plan.program, installed.clone()));
                model.note_done(&plan.server, at, Went::Well, Words::new("azworkspace-history-program").arg("program", &installed.version));
                run.ended = Some(Ok(installed));
                if run.later.is_empty() {
                    st.run = Some(run);
                    return cmds;
                }
                let following = run.later.remove(0);
                let rest = std::mem::take(&mut run.later);
                let carry = (rest, run.total, run.index + 1, std::mem::take(&mut run.done));
                match start(st, model, f, &plan.server, following, Some(carry)) {
                    Ok(job) => cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-program", job })),
                    Err(words) => {
                        // the first program is on the server: the sheet keeps what it said and the notice says why the second did not start
                        cmds.push(Cmd::Notice(Some(words)));
                        run.later = Vec::new();
                        st.run = Some(run);
                    }
                }
            }
            Err(words) => {
                run.ended = Some(Err(words.clone()));
                cmds.push(Cmd::Notice(Some(words)));
                st.run = Some(run);
            }
        },
        Err(error) => {
            let words = error.words();
            run.failed_at = match &error {
                InstallError::Failed { step: Some(step), .. } => Some(*step),
                InstallError::Unreachable | InstallError::HostKeyChanged => Some(1),
                _ => Some(run.stage.max(1)),
            };
            if let Some(why) = error.log_text() {
                model.note_done(&plan.server, at, Went::Wrong, Words::new("azworkspace-log-why").arg("why", why));
            }
            model.note_done(&plan.server, at, Went::Wrong, words.clone());
            cmds.push(Cmd::Save);
            run.ended = Some(Err(words));
            st.run = Some(run);
        }
    }
    cmds
}

/// The server that got its program joins a network when it is in none of the kind. One with azproxy joins `default`, as `azproxy install` does it.
/// One with azci joins the only network of the runners, or `main` when there is none; with more the person says which, and the sheet has the button that goes there. Without a person
/// it joins none: azproxy would never hear of it, and nothing could be published there. Returns the name of the network it joined.
fn join_first_network(model: &mut Workspace, f: &Facts<'_>, plan: &InstallPlan, cmds: &mut Vec<Cmd>) -> Option<String> {
    let kind = plan.program.network_kind();
    let in_one = model.networks_of_server(&plan.server).iter().any(|n| n.kind == kind);
    let is_for_the_person = match kind {
        NetworkKind::Pages => false,
        NetworkKind::Runners => model.networks_of_kind(kind).len() > 1,
    };
    if in_one || is_for_the_person {
        return None;
    }
    match f.seat {
        Seat::Taken => {}
        Seat::Left => {
            cmds.push(Cmd::Out(Out::Leave(Left::Servers)));
            return None;
        }
    }
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let id = model.ensure_first_network(&c, kind).ok()?;
    let joined = model.set_network_member(&c, &id, &plan.server, true).ok()??;
    cmds.push(Cmd::Out(Out::Sync(id.clone(), MemberChange::Joined(joined))));
    model.network(&id).map(|n| n.name.clone())
}

/// A sheet of the programs was closed: nothing is held but the last run, which the card of the server may still say.
pub(crate) fn closed(st: &mut ProgramsUi) {
    if st.run.as_ref().is_some_and(|r| !r.running()) {
        st.run = None;
    }
}

/// What a server may be offered about its programs: the roles it has decide which program is the one for it.
#[cfg(test)]
pub(crate) fn offered(roles: &[azworkspace_core::admin_model::ServerRole]) -> Vec<Program> {
    Program::ALL.into_iter().filter(|p| roles.contains(&p.role())).collect()
}

#[cfg(test)]
#[path = "ws_programs_test.rs"]
mod ws_programs_test;
