//! The CI jobs tab of the Runners section: a repository or a workflow file that a person opens, the workflows in it, and the jobs of the workflow
//! that is open with where each of them runs. What the window holds of them, and what its buttons do.
//!
//! The files are read and the jobs are judged by the library of azci in this process ([`azci::workflows_view`]), as `azci run` reads and `azci check`
//! judges them. Both may wait, so a worker does both, and nothing of a workflow is started by a look. "Run" starts the azci that comes with this
//! program (without one: the azci that is installed on this computer), and the run is shown on the Runs tab. The list of what was opened last is a small file beside the workspace.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use azci::workflows_view::{self, Approved, Approving, FileRow, Jobs, Judged, NotOpened, Opened, Place, Program, Proposal, Read, Results, Sources, Start, Started, Stop, Switch};
use azul::prelude::*;
use azul_appkit::update::{read_json, write_json};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::words::Words;
use serde::{Deserialize, Serialize};

use crate::{
    ws::Ws,
    ws_actions::{Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_nav::{Section, View},
};

/// The file with the list of what was opened last, in the folder of the workspace.
const LIST: &str = "ci-jobs.json";
/// How many it holds.
const MOST: usize = 8;

/// What the buttons of the tab do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CiAct {
    /// The dialog for a folder.
    PickFolder,
    /// The dialog for a workflow file.
    PickFile,
    /// Opens this folder or this file: from a dialog, from the list, or dropped on the window.
    Open(PathBuf),
    /// Reads again what is open.
    Again,
    /// Back to the list of what was opened last.
    Close,
    /// Opens a workflow of the open repository.
    OpenFlow(PathBuf),
    /// Back to the workflows (a phone shows one at a time).
    CloseFlow,
    /// Shows the steps of this job, or hides them.
    Job(String),
    /// Runs the open workflow with the azci of this computer.
    Run,
    /// Whether the results of new commits go to the server of the open repository.
    Results(Switch),
    /// Allows what the main branch of the open repository opens, as it is shown.
    Allow,
    /// The repository on the server whose page is open.
    Server(crate::ws_ci_server::CiServerAct),
}

/// The list of what was opened last, the newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Last {
    #[default]
    NotRead,
    Asked,
    Known(Vec<PathBuf>),
}

/// What is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shown {
    #[default]
    Nothing,
    Opening(PathBuf),
    Repository { root: PathBuf, files: Vec<FileRow>, more_files: usize },
    File(FileRow),
    /// It could not be opened, and why.
    Not(PathBuf, NotOpened),
}

/// Where the jobs of the open workflow run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    /// They are being looked at.
    Going,
    Placed(BTreeMap<String, Place>),
    /// The file cannot be read any more: its row says why.
    Broken,
    Failed(String),
}

/// How "Allow" stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Allowing {
    #[default]
    Not,
    Going,
    /// Nothing was allowed, and why.
    Failed(String),
}

/// The workflow that is open. A check that goes on is told to stop when it closes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Flow {
    pub(crate) path: PathBuf,
    /// The answer of an earlier check of the same file is not taken for this one: this is the mark of the one that belongs to it.
    stop: Stop,
    pub(crate) check: Check,
    /// The job whose steps are shown, by its key.
    pub(crate) job: Option<String>,
    pub(crate) run: Run,
}

/// How "Run" of the open workflow stands. A run that has begun is on the Runs tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Run {
    /// azci was not looked for yet.
    #[default]
    NotKnown,
    NotInstalled,
    Ready,
    Starting,
    /// It did not start, and why.
    CouldNotStart(NoStart),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoStart {
    /// The file is in no repository.
    NoRepository,
    /// As azci says it.
    Said(String),
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.stop.set();
    }
}

/// What the window knows of the tab.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CiUi {
    pub(crate) last: Last,
    pub(crate) shown: Shown,
    /// Of the open repository.
    pub(crate) results: Results,
    /// What its azci.json opens and nobody has allowed.
    pub(crate) approving: Approving,
    pub(crate) allowing: Allowing,
    pub(crate) flow: Option<Flow>,
    /// The workflows whose run is starting: a second press starts none, also when the workflow was closed and opened again meanwhile.
    starting: BTreeSet<PathBuf>,
}

impl CiUi {
    /// The row of the open workflow, with the check of it.
    pub(crate) fn open(&self) -> Option<(&FileRow, &Flow)> {
        let flow = self.flow.as_ref()?;
        let row = match &self.shown {
            Shown::Repository { files, .. } => files.iter().find(|file| file.path == flow.path),
            Shown::File(row) => Some(row).filter(|row| row.path == flow.path),
            Shown::Nothing | Shown::Opening(_) | Shown::Not(..) => None,
        };
        row.map(|row| (row, flow))
    }

    /// What a person opened: the folder or the file.
    pub(crate) fn root(&self) -> Option<&Path> {
        match &self.shown {
            Shown::Nothing => None,
            Shown::Opening(path) | Shown::Not(path, _) => Some(path),
            Shown::Repository { root, .. } => Some(root),
            Shown::File(row) => Some(&row.path),
        }
    }
}

/// The list as its file holds it.
#[derive(Default, Serialize, Deserialize)]
struct List {
    paths: Vec<PathBuf>,
}

/// What came of writing the list, or what was switched.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Kept {
    /// The file holds it.
    Yes,
    /// The disk did not take it, and why.
    No(String),
}

/// One piece of work on a worker.
#[derive(Clone)]
pub(crate) enum Job {
    /// Asks the server of the repository what its main branch opens.
    Look(PathBuf),
    /// Signs what was shown.
    Allow { root: PathBuf, proposal: Box<Proposal>, keys: Option<Arc<dyn KeyringStore>> },
    /// Reads the list in this file.
    Last(PathBuf),
    /// Opens `path` and puts it on the list in the file `list`.
    Open { path: PathBuf, list: PathBuf },
    /// Says where the jobs of this workflow run.
    Judge { path: PathBuf, sources: Sources, stop: Stop },
    /// Starts this workflow.
    Start(PathBuf),
    /// Switches the results of the repository `root`.
    Switch { root: PathBuf, to: Switch },
    /// A repository on a server.
    Server(crate::ws_ci_server::Job),
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Last(Vec<PathBuf>),
    Opened { path: PathBuf, opened: Opened, results: Results, last: Vec<PathBuf>, kept: Kept },
    Judged { path: PathBuf, stop: Stop, judged: Judged, program: Program },
    Started { path: PathBuf, started: Started },
    Switched { root: PathBuf, results: Results, kept: Kept },
    Looked { root: PathBuf, approving: Approving },
    Allowed { root: PathBuf, approved: Approved },
    Server(crate::ws_ci_server::Answer),
}

fn read_list(list: &Path) -> Vec<PathBuf> {
    let mut paths = read_json::<List>(list).unwrap_or_default().paths;
    paths.truncate(MOST);
    paths
}

/// The azci of this computer. A scene shows the same on every computer.
fn program(sources: Sources) -> Program {
    match sources {
        Sources::Asked => workflows_view::program(),
        Sources::Kept => Program::At(PathBuf::from("azci")),
    }
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    match job {
        Job::Last(list) => Answer::Last(read_list(&list)),
        Job::Server(job) => Answer::Server(crate::ws_ci_server::run(job)),
        Job::Open { path, list } => {
            let opened = workflows_view::open(&path);
            let mut last = read_list(&list);
            let before = last.clone();
            match &opened {
                // the repository is on the list, not the folder in it that was picked
                Opened::Repository { root: open, .. } | Opened::File(FileRow { path: open, .. }) => {
                    last.retain(|one| one != open);
                    last.insert(0, open.clone());
                    last.truncate(MOST);
                }
                Opened::Not(NotOpened::Gone) => last.retain(|one| *one != path),
                Opened::Not(NotOpened::NoAccess | NotOpened::NoWorkflows | NotOpened::OtherFile | NotOpened::Failed(_)) => {}
            }
            let kept = if last == before { Kept::Yes } else { write_json(&list, &List { paths: last.clone() }).map_or_else(|error| Kept::No(error.to_string()), |()| Kept::Yes) };
            let results = match &opened {
                Opened::Repository { root, .. } => workflows_view::results(root),
                Opened::File(_) | Opened::Not(_) => Results::NoServer,
            };
            Answer::Opened { path, opened, results, last, kept }
        }
        Job::Judge { path, sources, stop } => Answer::Judged { judged: workflows_view::judge(&path, sources, &stop), program: program(sources), path, stop },
        Job::Start(path) => Answer::Started { started: workflows_view::start(&path), path },
        Job::Look(root) => Answer::Looked { approving: workflows_view::approving(&root), root },
        Job::Allow { root, proposal, keys } => {
            let approved = keys.map_or_else(|| Approved::No("this window has no keyring".to_string()), |keys| workflows_view::approve(&proposal, keys));
            Answer::Allowed { root, approved }
        }
        Job::Switch { root, to } => {
            let kept = workflows_view::switch_results(&root, to).map_or_else(Kept::No, |()| Kept::Yes);
            Answer::Switched { results: workflows_view::results(&root), root, kept }
        }
    }
}

/// A look is no work the window counts: what waits for the end of the work (a server, an access that is taken away) does not wait for it.
pub(crate) fn job(job: Job, out: &mut Vec<Effect>) {
    out.push(Effect::Job(Box::new(WsJob::Ci(Box::new(job)))));
}

fn list_of(ws: &Ws) -> PathBuf {
    ws.dir.join(LIST)
}

fn open(ws: &mut Ws, path: PathBuf, out: &mut Vec<Effect>) {
    // a drop may come on any page
    if ws.view() != View::CiJobs {
        ws.open_view(Section::Runners, View::CiJobs);
    }
    ws.ci_ui.shown = Shown::Opening(path.clone());
    let list = list_of(ws);
    job(Job::Open { path, list }, out);
}

/// Opens the workflow at `path` and asks where its jobs run.
fn open_flow(ws: &mut Ws, path: PathBuf) -> Job {
    let stop = Stop::default();
    let run = if ws.ci_ui.starting.contains(&path) { Run::Starting } else { Run::NotKnown };
    ws.ci_ui.flow = Some(Flow { path: path.clone(), stop: stop.clone(), check: Check::Going, job: None, run });
    Job::Judge { path, sources: ws.services.backends.ci, stop }
}

/// The tab was opened: the list is read once.
pub(crate) fn look_at_list(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.view() == View::CiJobs && ws.ci_ui.last == Last::NotRead {
        ws.ci_ui.last = Last::Asked;
        let list = list_of(ws);
        job(Job::Last(list), out);
    }
}

/// What the buttons of the tab do.
pub(crate) fn reduce(ws: &mut Ws, act: CiAct, out: &mut Vec<Effect>) {
    match act {
        CiAct::Server(act) => crate::ws_ci_server::reduce(ws, act, out),
        CiAct::PickFolder => out.push(Effect::PickRepository),
        CiAct::PickFile => out.push(Effect::PickWorkflow),
        CiAct::Open(path) => {
            ws.ci_ui.flow = None;
            open(ws, path, out);
        }
        CiAct::Again => {
            if let Some(path) = ws.ci_ui.root().map(Path::to_path_buf) {
                open(ws, path, out);
            }
        }
        CiAct::Close => (ws.ci_ui.shown, ws.ci_ui.flow) = (Shown::Nothing, None),
        CiAct::OpenFlow(path) => {
            let next = open_flow(ws, path);
            job(next, out);
        }
        CiAct::CloseFlow => ws.ci_ui.flow = None,
        CiAct::Job(key) => {
            if let Some(flow) = &mut ws.ci_ui.flow {
                flow.job = if flow.job.as_ref() == Some(&key) { None } else { Some(key) };
            }
        }
        CiAct::Run => {
            // a scene and a sample run start nothing on this computer
            let may_start = ws.services.sample_dns.is_none();
            let Some(flow) = ws.ci_ui.flow.as_mut().filter(|flow| may_start && flow.run != Run::Starting) else { return };
            flow.run = Run::Starting;
            let path = flow.path.clone();
            ws.ci_ui.starting.insert(path.clone());
            job(Job::Start(path), out);
        }
        CiAct::Allow => {
            // a scene and a sample sign nothing on this computer
            let may_sign = ws.services.sample_dns.is_none();
            let keys = ws.services.backends.ci_keys.clone();
            let ui = &mut ws.ci_ui;
            if let (Shown::Repository { root, .. }, Approving::Waits(proposal), true) = (&ui.shown, &ui.approving, may_sign && ui.allowing != Allowing::Going) {
                let (root, proposal) = (root.clone(), proposal.clone());
                ui.allowing = Allowing::Going;
                job(Job::Allow { root, proposal, keys }, out);
            }
        }
        CiAct::Results(to) => {
            // a scene and a sample write nothing on this computer
            let may_write = ws.services.sample_dns.is_none();
            if let Shown::Repository { root, .. } = &ws.ci_ui.shown {
                if may_write {
                    job(Job::Switch { root: root.clone(), to }, out);
                }
            }
        }
    }
}

/// The workflow that is shown when a repository opens: the one that was open, else the first that starts on a push, else the first that can be read.
fn first_flow(ui: &CiUi, files: &[FileRow]) -> Option<PathBuf> {
    let starts_on_push = |file: &&FileRow| matches!(&file.read, Read::Flow(flow) if flow.starts.contains(&Start::Push));
    let was_open = |file: &&FileRow| ui.flow.as_ref().is_some_and(|flow| flow.path == file.path);
    let is_read = |file: &&FileRow| matches!(file.read, Read::Flow(_));
    files.iter().find(was_open).or_else(|| files.iter().find(starts_on_push)).or_else(|| files.iter().find(is_read)).map(|file| file.path.clone())
}

fn take_opened(ws: &mut Ws, path: PathBuf, opened: Opened, results: Results) -> Next {
    // something else was opened while this was on its way
    if ws.ci_ui.shown != Shown::Opening(path.clone()) {
        return Next::default();
    }
    let flow = match &opened {
        // a phone shows the list first
        Opened::Repository { .. } if ws.phone && ws.ci_ui.flow.is_none() => None,
        Opened::Repository { files, .. } => first_flow(&ws.ci_ui, files),
        Opened::File(row) => Some(row.path.clone()),
        Opened::Not(_) => None,
    };
    (ws.ci_ui.results, ws.ci_ui.approving, ws.ci_ui.allowing) = (results, Approving::Nothing, Allowing::Not);
    // the server is asked while the workflows are shown
    let look = match (&opened, ws.services.backends.ci) {
        (Opened::Repository { root, .. }, Sources::Asked) => Some(Job::Look(root.clone())),
        (Opened::Repository { .. }, Sources::Kept) | (Opened::File(_) | Opened::Not(_), _) => None,
    };
    ws.ci_ui.shown = match opened {
        Opened::Repository { root, files, more_files } => Shown::Repository { root, files, more_files },
        Opened::File(row) => Shown::File(row),
        Opened::Not(why) => Shown::Not(path, why),
    };
    let job = ws.ci_ui.flow.take().and_then(|mut flow| flow.job.take());
    let jobs = flow.map(|path| open_flow(ws, path)).into_iter().chain(look).map(|job| WsJob::Ci(Box::new(job))).collect();
    if let Some(flow) = &mut ws.ci_ui.flow {
        flow.job = job;
    }
    Next { jobs, ..Next::default() }
}

fn take_judged(ui: &mut CiUi, path: &Path, stop: &Stop, judged: Judged, program: Program) {
    // another workflow was opened while this one was looked at, or the same one again
    let Some(flow) = ui.flow.as_mut().filter(|flow| flow.stop == *stop) else { return };
    flow.check = match judged.jobs {
        Jobs::Placed(places) => Check::Placed(places),
        Jobs::Broken => Check::Broken,
        Jobs::Failed(why) => Check::Failed(why),
    };
    // a start that was pressed meanwhile knows better
    if flow.run == Run::NotKnown {
        flow.run = match program {
            Program::At(_) => Run::Ready,
            Program::NotInstalled => Run::NotInstalled,
        };
    }
    match &mut ui.shown {
        Shown::Repository { files, .. } => files.iter_mut().filter(|file| file.path == path).for_each(|file| *file = judged.row.clone()),
        Shown::File(row) if row.path == path => *row = judged.row,
        Shown::File(_) | Shown::Nothing | Shown::Opening(_) | Shown::Not(..) => {}
    }
}

/// A run that has begun is shown on the Runs tab, unless the person went elsewhere meanwhile or has a sheet open: it may show a password, once.
fn take_started(ws: &mut Ws, path: &Path, started: Started) {
    ws.ci_ui.starting.remove(path);
    let is_here = ws.view() == View::CiJobs && !crate::ws_sheet::is_open(ws);
    let flow = ws.ci_ui.flow.as_mut().filter(|flow| flow.path == path);
    let (run, code) = match started {
        Started::Runs(code) => (Run::Ready, Some(code)),
        Started::NotInstalled => (Run::NotInstalled, None),
        Started::NoRepository => (Run::CouldNotStart(NoStart::NoRepository), None),
        Started::Not(why) => (Run::CouldNotStart(NoStart::Said(why)), None),
    };
    let is_open = flow.is_some();
    if let Some(flow) = flow {
        flow.run = run;
    } else if let Run::CouldNotStart(NoStart::Said(why)) = run {
        ws.notice = Some(Words::new("azworkspace-ci-not-started").arg("why", why));
    }
    if let Some(code) = code.filter(|_| is_here && is_open) {
        crate::ws_runs::open(ws, code);
    }
}

/// What came of "Allow". The jobs of the open workflow are looked at again: they reach more now.
fn take_allowed(ws: &mut Ws, approved: Approved) -> Next {
    ws.ci_ui.allowing = match approved {
        Approved::Yes { silent } => {
            if !silent.is_empty() {
                ws.notice = Some(Words::new("azworkspace-ci-allow-silent").arg("names", silent.join(", ")));
            }
            ws.ci_ui.approving = Approving::Nothing;
            Allowing::Not
        }
        Approved::No(why) => Allowing::Failed(why),
    };
    if ws.ci_ui.allowing != Allowing::Not {
        return Next::default();
    }
    let Some(mut flow) = ws.ci_ui.flow.take() else { return Next::default() };
    let next = open_flow(ws, flow.path.clone());
    if let Some(open) = &mut ws.ci_ui.flow {
        open.job = flow.job.take();
    }
    Next { jobs: vec![WsJob::Ci(Box::new(next))], ..Next::default() }
}

/// Whether the repository `root` is still the open one.
fn is_open(ws: &Ws, root: &Path) -> bool {
    matches!(&ws.ci_ui.shown, Shown::Repository { root: open, .. } if open == root)
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Last(paths) => {
            // what was opened meanwhile brought a newer list
            if ws.ci_ui.last == Last::Asked {
                ws.ci_ui.last = Last::Known(paths);
            }
            Next::default()
        }
        Answer::Opened { path, opened, results, last, kept } => {
            ws.ci_ui.last = Last::Known(last);
            match kept {
                Kept::Yes => {}
                Kept::No(why) => ws.notice = Some(Words::new("azworkspace-ci-list-not-kept").arg("why", why)),
            }
            take_opened(ws, path, opened, results)
        }
        Answer::Judged { path, stop, judged, program } => {
            take_judged(&mut ws.ci_ui, &path, &stop, judged, program);
            Next::default()
        }
        Answer::Started { path, started } => {
            take_started(ws, &path, started);
            Next::default()
        }
        Answer::Switched { root, results, kept } => {
            match kept {
                Kept::Yes => {}
                Kept::No(why) => ws.notice = Some(Words::new("azworkspace-ci-results-not-kept").arg("why", why)),
            }
            // another repository was opened meanwhile
            if is_open(ws, &root) {
                ws.ci_ui.results = results;
            }
            Next::default()
        }
        Answer::Looked { root, approving } => {
            // what is being allowed was shown before this look
            if is_open(ws, &root) && ws.ci_ui.allowing != Allowing::Going {
                ws.ci_ui.approving = approving;
            }
            Next::default()
        }
        Answer::Server(answer) => crate::ws_ci_server::apply(ws, answer),
        Answer::Allowed { root, approved } => if is_open(ws, &root) { take_allowed(ws, approved) } else { Next::default() },
    }
}

/// The answer of either dialog.
pub(crate) extern "C" fn on_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let picked = azul::dialog::FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option());
    match picked {
        Some(path) => crate::ws_actions::run(&mut data, &mut info, Act::Ci(CiAct::Open(PathBuf::from(path.inner.as_str())))),
        None => Update::DoNothing,
    }
}

/// What the tab opens of files that were dropped on the window: the first folder or workflow file.
pub(crate) fn dropped<'a>(files: impl IntoIterator<Item = &'a str>) -> Option<CiAct> {
    files.into_iter().map(Path::new).find(|path| workflows_view::is_yml(path) || path.is_dir()).map(|path| CiAct::Open(path.to_path_buf()))
}

/// What the state op shows of this tab.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let ui = &ws.ci_ui;
    let shown = match &ui.shown {
        Shown::Nothing => "nothing",
        Shown::Opening(_) => "opening",
        Shown::Repository { .. } => "repository",
        Shown::File(_) => "file",
        Shown::Not(..) => "not",
    };
    let check = ui.flow.as_ref().map(|flow| match flow.check {
        Check::Going => "going",
        Check::Placed(_) => "placed",
        Check::Broken => "broken",
        Check::Failed(_) => "failed",
    });
    let allow = match ui.approving {
        Approving::Nothing => "nothing",
        Approving::Waits(_) => "waits",
        Approving::NotKnown(_) => "not-known",
    };
    state["ci"] = serde_json::json!({ "shown": shown, "check": check, "allow": allow });
}

#[cfg(test)]
#[path = "ws_ci_test.rs"]
mod ws_ci_test;
