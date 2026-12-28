//! "Open website file": a page that lies somewhere on this computer is put on servers from where it is. The app keeps the path
//! and copies nothing. The sheet says what the file is (its name, version, publisher, size) and what it needs, takes the host
//! name and the network, and shows each server while the file goes there. Later the page says when the file changed on the disk,
//! and when it is gone.
//!
//! The model is the core crate's (`page_file`), the seam is `PagesBackend` (`read_file`, `stamp`, `push_file`). This file
//! decides who acts and what is open. It reaches nothing but what [`Facts`] and the model give it (`screen`).

use std::{collections::BTreeMap, sync::Arc};

use azlin_mesh::heard::Stand;
use azworkspace_core::{
    admin_model::{Id, Workspace},
    networks::NetworkKind,
    page_file::{OnDisk, PageFile, PushPlan, PushStep},
    pages::PagesCtx,
    pages_backend::{Delivery, PagesBackend, PagesError},
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_sign_out::Kind,
};

/// How often the files of the pages are looked at on the disk, in seconds.
pub(crate) const STAMP_EVERY_SECS: u64 = 10;

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileSheet {
    /// The file that was opened, and where it goes.
    File,
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileAct {
    /// Opens the file dialog of the system.
    Pick,
    /// A file was picked, or dropped on the window.
    Open(String),
    /// Opens the file of this page again (a new version is on the disk).
    Again(Id),
    /// The host name of a chip.
    Host(String),
    Network(Id),
    Push,
    /// The timer: looks whether the files of the pages changed.
    Stamps,
    Enter,
    Close,
}

/// The texts that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileField {
    Host,
}

/// What the screen holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct FileUi {
    pub(crate) file: Option<PageFile>,
    pub(crate) host: String,
    pub(crate) network: Option<Id>,
    /// Where each server is, by the name of its proxy.
    pub(crate) steps: BTreeMap<String, PushStep>,
    pub(crate) pushing: bool,
    /// How the file of each page stands on the disk, by the id of the page.
    pub(crate) disk: BTreeMap<Id, OnDisk>,
    pub(crate) stamped_at: u64,
}

// ---- the work ----

/// One piece of work on a worker.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn PagesBackend>,
    call: Call,
}

#[derive(Clone)]
enum Call {
    Read { path: String },
    Push { plan: PushPlan, file: PageFile, network: Id },
    Stamps { pages: Vec<(Id, String)> },
}

impl Job {
    /// Whether it runs beside the window: no page is busy while the timer looks at the files.
    pub(crate) const fn is_quiet(&self) -> bool {
        match &self.call {
            Call::Stamps { .. } => true,
            Call::Read { .. } | Call::Push { .. } => false,
        }
    }

    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.call {
            Call::Read { .. } | Call::Stamps { .. } => Kind::Looks,
            Call::Push { .. } => Kind::Changes,
        }
    }
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Read(Result<PageFile, PagesError>),
    /// A server is at this step (sent while the job still runs).
    Step { proxy: String, step: PushStep },
    Pushed { file: PageFile, host: String, network: Id, result: Result<Delivery, PagesError>, at: u64 },
    Stamps { found: Vec<(Id, Option<(u64, u64)>)>, at: u64 },
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    let at = azul_appkit::update::unix_now();
    match job.call {
        Call::Read { path } => Answer::Read(job.backend.read_file(&path)),
        Call::Stamps { pages } => Answer::Stamps { found: pages.into_iter().map(|(id, path)| (id, job.backend.stamp(&path))).collect(), at },
        Call::Push { plan, file, network } => {
            // the servers are served at the same time, each from a thread of its own: their steps come through a channel
            let (say, heard) = std::sync::mpsc::channel::<(String, PushStep)>();
            let (backend, sent) = (job.backend.as_ref(), &plan);
            let result = std::thread::scope(|scope| {
                // the sender goes into the thread: however the thread ends, the listening ends with it
                let sending = scope.spawn(move || {
                    let say = std::sync::Mutex::new(say);
                    backend.push_file(sent, &|proxy: &str, step: PushStep| {
                        let _ = say.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send((proxy.to_string(), step));
                    })
                });
                while let Ok((proxy, step)) = heard.recv() {
                    emit(Answer::Step { proxy, step });
                }
                sending.join().unwrap_or_else(|_| Err(PagesError::Failed("the push ended early".to_string())))
            });
            Answer::Pushed { file, host: plan.host, network, result, at }
        }
    }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, job: Job },
    /// Work the window does not show: the look at the disk.
    Quiet(Job),
    /// The file dialog of the system.
    Pick,
    /// The versions the servers have now are read.
    Look,
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<FileSheet, Out>;

/// The name the sheet has: for the state op.
pub(crate) fn name(_sheet: &FileSheet) -> &'static str {
    "page-file"
}

fn job(f: &Facts<'_>, call: Call) -> Job {
    Job { backend: f.backends.pages.clone(), call }
}

/// The look at the disk, every few seconds while a page comes from a file. It reads the size and the time only.
pub(crate) fn due(st: &FileUi, model: &Workspace, f: &Facts<'_>) -> Option<FileAct> {
    let some = model.pages.list.iter().any(|page| page.source.is_some());
    (some && !st.pushing && f.now.saturating_sub(st.stamped_at) >= STAMP_EVERY_SECS).then_some(FileAct::Stamps)
}

fn allowed(model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) -> bool {
    let may = f.may_manage_servers(model);
    if !may {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
    }
    may
}

fn read(f: &Facts<'_>, path: String, cmds: &mut Vec<Cmd>) {
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-file-read", job: job(f, Call::Read { path }) }));
}

/// "Push": the file goes to the network.
fn push(st: &mut FileUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    let (Some(file), false) = (st.file.clone(), st.pushing) else { return };
    let Some(network) = st.network.clone() else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-file-no-servers"))));
        return;
    };
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    match model.plan_push(&c, &file, &st.host, &network) {
        Ok(plan) => {
            st.steps.clear();
            st.pushing = true;
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Unfocus);
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-file-push", job: job(f, Call::Push { plan, file, network }) }));
        }
        Err(words) => cmds.push(Cmd::Notice(Some(words))),
    }
}

/// What the buttons do.
pub(crate) fn update(st: &mut FileUi, model: &Workspace, f: &Facts<'_>, act: FileAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        FileAct::Pick => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Out(Out::Pick));
            }
        }
        FileAct::Open(path) => {
            if allowed(model, f, &mut cmds) && !st.pushing {
                read(f, path, &mut cmds);
            }
        }
        FileAct::Again(id) => {
            if let (true, Some(source)) = (allowed(model, f, &mut cmds) && !st.pushing, model.page(&id).and_then(|page| page.source.clone())) {
                read(f, source.path, &mut cmds);
            }
        }
        FileAct::Host(host) => st.host = host,
        FileAct::Network(id) => st.network = Some(id),
        FileAct::Push | FileAct::Enter => {
            if allowed(model, f, &mut cmds) {
                push(st, model, f, &mut cmds);
            }
        }
        FileAct::Stamps => {
            st.stamped_at = f.now;
            let pages = model.pages.list.iter().filter_map(|page| Some((page.id.clone(), page.source.as_ref()?.path.clone()))).collect();
            cmds.push(Cmd::Out(Out::Quiet(job(f, Call::Stamps { pages }))));
        }
        FileAct::Close => cmds.push(Cmd::Close),
    }
    cmds
}

/// Puts a file into the sheet: the host and the network of the page it is already, else what the file says and the first network.
fn show(st: &mut FileUi, model: &Workspace, file: PageFile) {
    let page = model.page_of_file(&file.path).or_else(|| model.pages.list.iter().find(|page| !page.address.is_empty() && file.hosts.contains(&page.address)));
    st.host = page.map(|page| page.address.clone()).filter(|host| !host.is_empty()).or_else(|| file.hosts.first().cloned()).unwrap_or_default();
    st.network = page.and_then(|page| page.networks.first().cloned()).or_else(|| model.networks_of_kind(NetworkKind::Pages).into_iter().find(|network| !network.members.is_empty()).map(|network| network.id.clone()));
    st.steps.clear();
    st.file = Some(file);
}

/// The words for the servers that did not take a file, or may have, or for none that was asked; `None` when every one took it.
pub(crate) fn without(delivery: &Delivery) -> Option<Words> {
    match delivery.stand() {
        Stand::Everybody(_) => None,
        Stand::NobodyAsked => Some(Words::new("azworkspace-pages-delivery-nobody")),
        Stand::Some { missed, unsure, .. } | Stand::Nobody { missed, unsure } => Some(match (missed.is_empty(), unsure.is_empty()) {
            (_, true) => Words::new("azworkspace-file-missed").arg("servers", missed.join(", ")),
            (false, false) => Words::new("azworkspace-file-missed-and-may-have").arg("servers", missed.join(", ")).arg("unsure", unsure.join(", ")),
            (true, false) => Words::new("azworkspace-file-may-have").arg("servers", unsure.join(", ")),
        }),
    }
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut FileUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    let why = |error: &PagesError, at: u64, cmds: &mut Vec<Cmd>| {
        if let Some(why) = error.log_text() {
            cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", why)));
        }
        cmds.push(Cmd::Notice(Some(error.words())));
    };
    match answer {
        Answer::Read(Ok(file)) => {
            show(st, model, file);
            cmds.push(Cmd::Open(FileSheet::File));
        }
        Answer::Read(Err(error)) => why(&error, f.now, &mut cmds),
        Answer::Step { proxy, step } => {
            st.steps.insert(proxy, step);
        }
        Answer::Pushed { file, host, network, result, at } => {
            st.pushing = false;
            match result {
                Ok(delivery) => {
                    for name in delivery.done() {
                        st.steps.insert(name.to_string(), PushStep::Done);
                    }
                    for name in delivery.missed() {
                        st.steps.insert(name.to_string(), PushStep::Failed);
                    }
                    for name in delivery.unsure() {
                        st.steps.insert(name.to_string(), PushStep::Unsure);
                    }
                    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
                    match model.note_pushed(&c, &file, &host, &network) {
                        Ok(id) => {
                            st.disk.insert(id, OnDisk::Same);
                            cmds.push(Cmd::Save);
                        }
                        Err(words) => cmds.push(Cmd::Notice(Some(words))),
                    }
                    let words = without(&delivery).unwrap_or_else(|| Words::new("azworkspace-file-pushed").arg("host", &host).arg("version", file.version));
                    cmds.push(Cmd::Log(at, words.clone()));
                    cmds.push(Cmd::Notice(Some(words)));
                    cmds.push(Cmd::Out(Out::Look));
                }
                Err(error) => {
                    for step in st.steps.values_mut() {
                        *step = PushStep::Failed;
                    }
                    why(&error, at, &mut cmds);
                }
            }
        }
        Answer::Stamps { found, at } => {
            st.stamped_at = at;
            st.disk = found.into_iter().filter_map(|(id, stamp)| Some((id.clone(), model.page(&id)?.source.as_ref()?.on_disk(stamp)))).collect();
        }
    }
    cmds
}

#[cfg(test)]
#[path = "ws_openfile_test.rs"]
mod ws_openfile_test;
