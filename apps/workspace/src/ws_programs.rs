//! The programs on a server (azproxy for pages, azci for runners): what the window holds while one
//! is put on a server, and what its buttons do.
//!
//! The model is the core crate's (`installs`): it makes the plan (login, host key, name), the
//! seam `InstallBackend` walks the four counted steps, and the model notes what was installed.
//! This file decides who acts, starts the install on a worker (a call may wait for a server) and
//! puts its answers into the window: each step as it begins, the end with its words. A program
//! that was put on a server joins the first network of its kind at once, when there is none or
//! only one: the person never has to know the word "network" for the first server.
//!
//! "Install both" is two installs one after the other: the second starts when the first ended
//! well. An install that stopped says where, and what stays done is left as it is: the same
//! button runs it again.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::ServerRole,
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Installed, Program},
    networks::NetworkKind,
    pages::PagesCtx,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{Next, WsJob},
};

/// What lies over the page in the Servers section for a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProgramSheet {
    /// The counted steps of the install that runs or ran last.
    Install,
}

/// What the buttons of the programs do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProgramsAct {
    /// Puts a program on a server, or brings it to this version (the same walk again).
    Install { server: String, program: Program },
    /// Puts both programs on a server, one after the other.
    InstallBoth { server: String },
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

/// What the window holds of the programs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgramsUi {
    pub(crate) run: Option<InstallRun>,
}

impl Ws {
    /// Whether an install is on its way.
    pub(crate) fn install_running(&self) -> bool {
        self.programs_ui.run.as_ref().is_some_and(InstallRun::running)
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

/// Whether the answer is a message while the job runs (it does not end the work).
pub(crate) fn is_progress(answer: &Answer) -> bool {
    matches!(answer, Answer::Step { .. })
}

/// Runs `job`. Blocking: a worker calls it. `emit` is handed each step as it begins.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    let (server, program) = (job.plan.server.clone(), job.plan.program);
    let result = job.backend.install(&job.plan, &mut |stage: InstallStage| emit(Answer::Step { server: server.clone(), program, stage: stage.number() }));
    Answer::Ended { plan: job.plan, result, at: azul_appkit::update::unix_now() }
}

// ---- the buttons ----

/// Starts the install of `program` on `server`: the role is added when the server has not got it, the plan is made from what
/// the person confirmed, and the work goes to a worker. `Err` says why not, in words.
fn start(ws: &mut Ws, server: &str, program: Program, run: Option<(Vec<Program>, usize, usize, Vec<(Program, Installed)>)>) -> Result<WsJob, Words> {
    let actor = ws.actor();
    let today = ws.today();
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    ws.workspace.add_server_role(&c, server, program.role())?;
    let plan = ws.workspace.plan_install(&c, server, program)?;
    let (later, total, index, done) = run.unwrap_or_else(|| (Vec::new(), 1, 1, Vec::new()));
    let server_name = plan.server_name.clone();
    ws.programs_ui.run = Some(InstallRun { server: server.to_string(), server_name, plan: plan.clone(), later, total, index, stage: 0, done, ended: None, failed_at: None, joined: None });
    Ok(WsJob::Programs(Box::new(Job { backend: ws.services.backends.install.clone(), plan })))
}

/// What the buttons of the programs do.
pub(crate) fn reduce(ws: &mut Ws, act: ProgramsAct, out: &mut Vec<Effect>) {
    match act {
        ProgramsAct::Install { server, program } => begin(ws, &server, &[program], out),
        ProgramsAct::InstallBoth { server } => begin(ws, &server, &Program::ALL, out),
        ProgramsAct::Show => {
            if ws.programs_ui.run.is_some() {
                ws.sheet = Sheet::Programs(ProgramSheet::Install);
            }
        }
        ProgramsAct::Done => ws.close_sheet(),
        ProgramsAct::OpenNetworks => {
            let kind = ws.programs_ui.run.as_ref().map_or(NetworkKind::Pages, |r| r.plan.program.network_kind());
            ws.close_sheet();
            crate::ws_networks::open_networks(ws, kind);
        }
    }
}

/// The first of `programs` starts, the others wait for it.
fn begin(ws: &mut Ws, server: &str, programs: &[Program], out: &mut Vec<Effect>) {
    if ws.install_running() {
        ws.notice = Some(Words::new("azworkspace-program-busy"));
        return;
    }
    let Some((first, rest)) = programs.split_first() else { return };
    ws.notice = None;
    match start(ws, server, *first, Some((rest.to_vec(), programs.len(), 1, Vec::new()))) {
        Ok(job) => {
            ws.sheet = Sheet::Programs(ProgramSheet::Install);
            out.push(Effect::Save);
            work(ws, "azworkspace-busy-program", job, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

// ---- the answers ----

/// Puts an answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Step { server, program, stage } => {
            if let Some(run) = ws.programs_ui.run.as_mut().filter(|r| r.server == server && r.plan.program == program && r.running()) {
                run.stage = run.stage.max(stage);
            }
            Next::default()
        }
        Answer::Ended { plan, result, at } => ended(ws, &plan, result, at),
    }
}

/// An install ended: the model notes the program, the server joins its network, the next program of the run starts.
fn ended(ws: &mut Ws, plan: &InstallPlan, result: Result<Installed, InstallError>, at: u64) -> Next {
    let mut next = Next::default();
    // an answer that is not about the run the window holds is left alone
    if !ws.programs_ui.run.as_ref().is_some_and(|r| r.server == plan.server && r.plan.program == plan.program && r.running()) {
        return next;
    }
    let Some(mut run) = ws.programs_ui.run.take() else { return next };
    match result {
        Ok(installed) => match ws.workspace.note_installed(plan, &installed, at) {
            Ok(()) => {
                next.save = true;
                let joined = join_first_network(ws, plan, &mut next);
                run.joined = joined;
                run.done.push((plan.program, installed.clone()));
                ws.log(at, Words::new("azworkspace-program-done-log").arg("program", plan.program.bin()).arg("server", &plan.server_name));
                run.ended = Some(Ok(installed));
                if run.later.is_empty() {
                    ws.programs_ui.run = Some(run);
                    return next;
                }
                let following = run.later.remove(0);
                let rest = std::mem::take(&mut run.later);
                let carry = (rest, run.total, run.index + 1, std::mem::take(&mut run.done));
                match start(ws, &plan.server, following, Some(carry)) {
                    Ok(job) => next.jobs.push(job),
                    Err(words) => {
                        // the first program is on the server: the sheet keeps what it said and the notice says why the second did not start
                        ws.notice = Some(words);
                        run.later = Vec::new();
                        ws.programs_ui.run = Some(run);
                    }
                }
            }
            Err(words) => {
                run.ended = Some(Err(words.clone()));
                ws.notice = Some(words);
                ws.programs_ui.run = Some(run);
            }
        },
        Err(error) => {
            let words = error.words();
            run.failed_at = match &error {
                InstallError::Failed { step: Some(step), .. } => Some(*step),
                InstallError::Unreachable | InstallError::HostKeyChanged => Some(1),
                _ => Some(run.stage.max(1)),
            };
            ws.log(at, words.clone());
            run.ended = Some(Err(words));
            ws.programs_ui.run = Some(run);
        }
    }
    next
}

/// The server that got its program joins the network of its kind when that is the way things are done: there is none (the
/// network `main` is made) or one. With more the person says which, and the sheet has the button that goes there. Returns the
/// name of the network it joined.
fn join_first_network(ws: &mut Ws, plan: &InstallPlan, next: &mut Next) -> Option<String> {
    let kind = plan.program.network_kind();
    let in_one = ws.workspace.networks_of_server(&plan.server).iter().any(|n| n.kind == kind);
    if in_one || ws.workspace.networks_of_kind(kind).len() > 1 {
        return None;
    }
    let actor = ws.actor();
    let today = ws.today();
    let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
    let id = ws.workspace.ensure_main_network(&c, kind).ok()?;
    ws.workspace.set_network_member(&c, &id, &plan.server, true).ok()?;
    next.jobs.extend(crate::ws_networks::sync_job(ws, &id));
    ws.workspace.network(&id).map(|n| n.name.clone())
}

/// A sheet of the programs was closed: nothing is held but the last run, which the card of the server may still say.
pub(crate) fn closed(ws: &mut Ws) {
    if ws.programs_ui.run.as_ref().is_some_and(|r| !r.running()) {
        ws.programs_ui.run = None;
    }
}

/// What a server may be offered about its programs: the roles it has decide which program is the one for it.
pub(crate) fn offered(roles: &[ServerRole]) -> Vec<Program> {
    Program::ALL.into_iter().filter(|p| roles.contains(&p.role())).collect()
}

#[cfg(test)]
#[path = "ws_programs_test.rs"]
mod ws_programs_test;
