//! "On my servers" of the Databases page: a database that azproxy sets up on a server of the owner (`azproxy database`). What the screen
//! holds and what its buttons do; the calls go to [`OwnDbBackend`] on a worker.
//!
//! Before anything is changed the person sees the whole list of what a set-up changes. A removal asks twice, the second time for the
//! name of the page.

use std::sync::Arc;

use azproxy::database::{
    look::{Look, Own, Plan},
    owner::{Ask, Done, Kept, Leave, Step},
};
use azworkspace_core::{admin_model::Workspace, words::Words};

use crate::{
    screen::{self, Facts},
    ws_owndb_backend::{OwnDbBackend, Place, Seen},
};

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OwnDbSheet {
    /// The page and the server of a new database.
    Choose,
    /// What the set-up changes.
    Plan,
    /// The steps of the call that runs or ran.
    Run,
    /// The backups of the database `Ask` is about.
    Restore(Ask),
    /// What a removal takes away.
    Remove(Ask),
    /// The same question again: the name of the page is typed.
    RemoveSure(Ask),
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OwnDbAct {
    /// Asks the servers.
    Look,
    /// "Set up a database".
    New,
    /// The page the database is for.
    Site(String),
    /// The server that gets it.
    Server(String),
    /// "Next": what would change.
    Plan,
    /// "Set up", "Try again".
    SetUp,
    /// Connects the servers that missed a restore, or a page that uses another database, to the one that is there.
    Connect(Ask),
    BackUp(Ask),
    /// Opens the backups.
    Backups(Ask),
    Restore { ask: Ask, from: String, copy: bool },
    GoBack(Ask),
    Update(String),
    Remove(Ask),
    /// What stays after a removal.
    Leave(Leave),
    /// The first yes, and the second.
    Sure,
    RemoveNow,
    /// Enter in the field of the open sheet.
    Enter,
    Close,
}

/// A call whose steps the sheet shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    /// The words of the head, and the name in it.
    pub(crate) head: &'static str,
    pub(crate) name: String,
    pub(crate) step: Option<Step>,
    pub(crate) ended: Option<Result<End, Words>>,
    /// What "Try again" does; nothing for a call that is not offered again.
    pub(crate) again: Option<OwnDbAct>,
}

/// How a call ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Done(Done),
    /// The version before and after.
    Updated(String, String),
}

/// What the screen holds. Nothing of it is written to the workspace.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwnDbUi {
    pub(crate) seen: Vec<Seen>,
    /// When the servers answered, and whether they are being asked.
    pub(crate) looked: Option<u64>,
    pub(crate) looking: bool,
    pub(crate) site: String,
    pub(crate) place: Option<Place>,
    pub(crate) server: String,
    pub(crate) plan: Option<Plan>,
    pub(crate) run: Option<Run>,
    pub(crate) backups: Option<Kept>,
    pub(crate) leave: Leave,
    pub(crate) typed: String,
}

impl OwnDbUi {
    /// Whether a call that changes a server is on its way.
    pub(crate) fn is_busy(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.ended.is_none())
    }

    fn ask(&self) -> Option<Ask> {
        let place = self.place.as_ref()?;
        let server = if self.server.is_empty() { place.servers.first()?.clone() } else { self.server.clone() };
        Some(Ask { site: self.site.clone(), server, network: place.network.clone() })
    }

    /// The databases of all servers, each with its server.
    pub(crate) fn rows(&self) -> Vec<(&Seen, &Look, &Own)> {
        self.seen.iter().filter_map(|seen| Some((seen, seen.look.as_ref().ok()?))).flat_map(|(seen, look)| look.sites.iter().map(move |own| (seen, look, own))).collect()
    }
}

// ---- the work ----

#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn OwnDbBackend>,
    call: Call,
    now: u64,
}

#[derive(Clone, Debug)]
enum Call {
    Look,
    Place(String),
    Plan(Ask),
    SetUp(Ask),
    BackUp(Ask),
    Backups(Ask),
    Restore(Ask, String, bool),
    GoBack(Ask),
    Update(String),
    Remove(Ask, Leave),
}

#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// A step began; the job goes on.
    Step(Step),
    Look(Result<Vec<Seen>, Words>, u64),
    Place(String, Result<Place, Words>),
    Plan(Box<Result<Plan, Words>>),
    BackedUp(Result<String, Words>),
    Backups(Result<Kept, Words>),
    Ended(Result<End, Words>, u64),
}

/// Whether the answer is a message of a job that goes on.
pub(crate) fn is_progress(answer: &Answer) -> bool {
    matches!(answer, Answer::Step(_))
}

/// Runs `job` on a worker. `emit` gets each step as it begins.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    let backend = job.backend.as_ref();
    let mut on = |step: Step| emit(Answer::Step(step));
    let ended = |result: Result<Done, Words>| Answer::Ended(result.map(End::Done), azul_appkit::update::unix_now());
    match job.call {
        Call::Look => Answer::Look(backend.look(), job.now),
        Call::Place(site) => {
            let place = backend.place(&site);
            Answer::Place(site, place)
        }
        Call::Plan(ask) => Answer::Plan(Box::new(backend.plan(&ask))),
        Call::BackUp(ask) => Answer::BackedUp(backend.back_up(&ask)),
        Call::Backups(ask) => Answer::Backups(backend.backups(&ask)),
        Call::SetUp(ask) => ended(backend.set_up(&ask, &mut on)),
        Call::Restore(ask, from, copy) => ended(backend.restore(&ask, &from, copy, &mut on)),
        Call::GoBack(ask) => ended(backend.go_back(&ask, &mut on)),
        Call::Remove(ask, leave) => ended(backend.remove(&ask, leave, &mut on)),
        Call::Update(server) => Answer::Ended(backend.update(&server, &mut on).map(|(before, now)| End::Updated(before, now)), azul_appkit::update::unix_now()),
    }
}

#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, job: Box<Job> },
}

pub(crate) type Cmd = screen::Cmd<OwnDbSheet, Out>;

/// The name of a sheet for the state op.
pub(crate) fn name(sheet: &OwnDbSheet) -> &'static str {
    match sheet {
        OwnDbSheet::Choose => "own-database-choose",
        OwnDbSheet::Plan => "own-database-plan",
        OwnDbSheet::Run => "own-database-run",
        OwnDbSheet::Restore(_) => "own-database-restore",
        OwnDbSheet::Remove(_) => "own-database-remove",
        OwnDbSheet::RemoveSure(_) => "own-database-remove-sure",
    }
}

fn send(f: &Facts<'_>, call: Call, cmds: &mut Vec<Cmd>) {
    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-databases", job: Box::new(Job { backend: f.backends.own_databases.clone(), call, now: f.now }) }));
}

/// Starts a call whose steps the sheet shows.
fn begin(st: &mut OwnDbUi, f: &Facts<'_>, head: &'static str, name: &str, again: Option<OwnDbAct>, call: Call, cmds: &mut Vec<Cmd>) {
    st.run = Some(Run { head, name: name.to_string(), step: None, ended: None, again });
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Open(OwnDbSheet::Run));
    send(f, call, cmds);
}

/// The first look, when the page is shown: afterwards the person presses "Refresh".
pub(crate) fn due(st: &OwnDbUi, model: &Workspace, f: &Facts<'_>) -> bool {
    f.shown && f.calm && f.running == 0 && st.looked.is_none() && !st.looking && has_servers(model)
}

/// Whether a server of the workspace runs azproxy.
pub(crate) fn has_servers(model: &Workspace) -> bool {
    model.servers.iter().any(|server| model.has_program(&server.id, azworkspace_core::installs::Program::Azproxy))
}

/// The pages a server of the owner serves: the ones that can have a database there.
pub(crate) fn sites(model: &Workspace) -> Vec<String> {
    use azworkspace_core::{databases::valid_site_host, pages::PageMode};
    model.pages.list.iter().filter(|page| page.mode == PageMode::Proxy && valid_site_host(&page.address)).map(|page| page.address.clone()).collect()
}

/// What the buttons do. `sheet` is the open sheet of this screen.
pub(crate) fn update(st: &mut OwnDbUi, model: &Workspace, f: &Facts<'_>, sheet: Option<&OwnDbSheet>, act: OwnDbAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    let changes = !matches!(act, OwnDbAct::Look | OwnDbAct::Close | OwnDbAct::Backups(_));
    if changes {
        let refused = if !f.may_manage_servers(model) {
            Some("azworkspace-databases-not-allowed")
        } else if st.is_busy() {
            Some("azworkspace-owndb-busy")
        } else {
            None
        };
        if let Some(why) = refused {
            cmds.push(Cmd::Notice(Some(Words::new(why))));
            return cmds;
        }
    }
    match act {
        OwnDbAct::Look => {
            if !st.looking {
                st.looking = true;
                send(f, Call::Look, &mut cmds);
            }
        }
        OwnDbAct::New => {
            (st.site, st.server, st.place, st.plan) = (String::new(), String::new(), None, None);
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Open(OwnDbSheet::Choose));
            // One page is no choice.
            if let [only] = sites(model).as_slice() {
                st.site.clone_from(only);
                send(f, Call::Place(only.clone()), &mut cmds);
            }
        }
        OwnDbAct::Site(site) => {
            (st.server, st.place) = (String::new(), None);
            cmds.push(Cmd::Notice(None));
            send(f, Call::Place(site.clone()), &mut cmds);
            st.site = site;
        }
        OwnDbAct::Server(server) => st.server = server,
        OwnDbAct::Plan => match st.ask() {
            Some(ask) => {
                cmds.push(Cmd::Notice(None));
                send(f, Call::Plan(ask), &mut cmds);
            }
            None => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-owndb-pick")))),
        },
        OwnDbAct::SetUp => {
            // Only what was shown is set up.
            if let Some(plan) = st.plan.as_ref().filter(|plan| plan.blocked.is_none()) {
                let ask = Ask { site: plan.site.clone(), server: plan.server.clone(), network: st.place.as_ref().and_then(|place| place.network.clone()) };
                begin(st, f, "azworkspace-owndb-head-set-up", &ask.site.clone(), Some(OwnDbAct::SetUp), Call::SetUp(ask), &mut cmds);
            }
        }
        OwnDbAct::Connect(ask) => begin(st, f, "azworkspace-owndb-head-set-up", &ask.site.clone(), Some(OwnDbAct::Connect(ask.clone())), Call::SetUp(ask), &mut cmds),
        OwnDbAct::BackUp(ask) => {
            cmds.push(Cmd::Notice(None));
            send(f, Call::BackUp(ask), &mut cmds);
        }
        OwnDbAct::Backups(ask) => {
            st.backups = None;
            cmds.push(Cmd::Notice(None));
            send(f, Call::Backups(ask.clone()), &mut cmds);
            cmds.push(Cmd::Open(OwnDbSheet::Restore(ask)));
        }
        // A server that missed one of these two is connected to the database that is there. The same call again would begin from the backup
        // once more, without what that server wrote in the meantime.
        OwnDbAct::Restore { ask, from, copy } => begin(st, f, "azworkspace-owndb-head-restore", &ask.site.clone(), Some(OwnDbAct::Connect(ask.clone())), Call::Restore(ask, from, copy), &mut cmds),
        OwnDbAct::GoBack(ask) => begin(st, f, "azworkspace-owndb-head-restore", &ask.site.clone(), Some(OwnDbAct::Connect(ask.clone())), Call::GoBack(ask), &mut cmds),
        OwnDbAct::Update(server) => begin(st, f, "azworkspace-owndb-head-update", &server.clone(), Some(OwnDbAct::Update(server.clone())), Call::Update(server), &mut cmds),
        OwnDbAct::Remove(ask) => {
            (st.leave, st.typed) = (Leave::WithLast, String::new());
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Open(OwnDbSheet::Remove(ask)));
        }
        OwnDbAct::Leave(leave) => st.leave = leave,
        OwnDbAct::Sure => {
            if let Some(OwnDbSheet::Remove(ask)) = sheet {
                cmds.push(Cmd::Open(OwnDbSheet::RemoveSure(ask.clone())));
            }
        }
        OwnDbAct::RemoveNow | OwnDbAct::Enter => {
            if let Some(OwnDbSheet::RemoveSure(ask)) = sheet {
                if st.typed.trim().eq_ignore_ascii_case(&ask.site) {
                    begin(st, f, "azworkspace-owndb-head-remove", &ask.site.clone(), None, Call::Remove(ask.clone(), st.leave), &mut cmds);
                } else {
                    cmds.push(Cmd::Notice(Some(Words::new("azworkspace-owndb-remove-type").arg("site", ask.site.as_str()))));
                }
            }
        }
        OwnDbAct::Close => cmds.push(Cmd::Close),
    }
    cmds
}

/// A sheet was closed by whatever way. A call that runs goes on, and its sheet opens again with its end.
pub(crate) fn closed(st: &mut OwnDbUi) {
    if !st.is_busy() {
        st.run = None;
    }
    (st.backups, st.typed) = (None, String::new());
}

/// Puts an answer into the screen. `open` says whether a sheet of this screen is open.
pub(crate) fn apply(st: &mut OwnDbUi, f: &Facts<'_>, open: bool, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match answer {
        Answer::Step(step) => {
            if let Some(run) = st.run.as_mut().filter(|run| run.ended.is_none()) {
                run.step = Some(step);
            }
        }
        Answer::Look(result, at) => {
            (st.looking, st.looked) = (false, Some(at));
            match result {
                Ok(seen) => st.seen = seen,
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
        Answer::Place(site, result) => {
            if st.site != site {
                return cmds;
            }
            match result {
                Ok(place) => st.place = Some(place),
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
        Answer::Plan(result) => match *result {
            Ok(plan) => {
                st.plan = Some(plan);
                if open {
                    cmds.push(Cmd::Open(OwnDbSheet::Plan));
                }
            }
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        Answer::BackedUp(result) => {
            cmds.push(Cmd::Notice(Some(result.map_or_else(|words| words, |_| Words::new("azworkspace-owndb-backed-up")))));
            st.looking = true;
            send(f, Call::Look, &mut cmds);
        }
        Answer::Backups(result) => match result {
            Ok(backups) => st.backups = Some(backups),
            Err(words) => cmds.push(Cmd::Notice(Some(words))),
        },
        Answer::Ended(result, at) => {
            let Some(run) = st.run.as_mut() else { return cmds };
            let line = match &result {
                Ok(_) => Words::new(match run.head {
                    "azworkspace-owndb-head-set-up" => "azworkspace-owndb-log-set-up",
                    "azworkspace-owndb-head-restore" => "azworkspace-owndb-log-restore",
                    "azworkspace-owndb-head-update" => "azworkspace-owndb-log-update",
                    _ => "azworkspace-owndb-log-remove",
                })
                .arg("name", run.name.as_str()),
                Err(words) => words.clone(),
            };
            run.ended = Some(result);
            cmds.push(Cmd::Log(at, line));
            if !open {
                cmds.push(Cmd::Open(OwnDbSheet::Run));
            }
            st.looking = true;
            send(f, Call::Look, &mut cmds);
        }
    }
    cmds
}

#[cfg(test)]
#[path = "ws_owndb_test.rs"]
mod ws_owndb_test;
