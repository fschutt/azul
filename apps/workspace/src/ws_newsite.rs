//! "New site": a WordPress that is finished when it is live. One page asks for a title, an address and who the admin is; everything has a value
//! already but the address. The servers keep the site closed until its setup has run, so nobody meets an installer. The password of the admin is made by
//! the program and shown once. The database is one of the list or another one, never a file on a server.
//!
//! "New password for the admin" of a page goes the same way: one signed order that runs once.
//!
//! The model is the core crate's (`new_site`), the seam is `PagesBackend` (`make_site`, `new_password`). This file decides who acts and what is
//! open. It reaches nothing but what [`Facts`] and the model give it (`screen`). A password is in the state only while its sheet lies open.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azworkspace_core::{
    account_remove,
    admin_model::{Id, Workspace},
    databases::split_password,
    networks::NetworkKind,
    new_site::{admin_of, DatabaseNote, DomainLook, MadePassword, MadeSite, MakePlan, MakeSecrets, MakeStep, NewSite, NotedSite, OrderEnd, PasswordPlan, SiteData, SiteFiles, LANGUAGES},
    pages::PagesCtx,
    pages_backend::{PagesBackend, PagesError},
    pages_net::FolderSetup,
    stalwart_plan::Secret,
    words::Words,
};

use azul::dom::CopyAnswer;

use crate::screen::{self, Facts};

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NewSheet {
    /// The first question: where the new website comes from.
    From,
    /// The form, and the steps while the site is made.
    Form,
    /// The site is there: its admin, the password once.
    Made,
    /// The question before the admin of a page gets a new password.
    Password { page: Id },
}

/// Where the data of the new site goes, as a chip says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Known(Id),
    New,
}

/// The folder of a WordPress that a new site is made of, and what it says of the site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FromFolder {
    pub(crate) folder: String,
    pub(crate) address: Option<String>,
    pub(crate) setup: FolderSetup,
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NewAct {
    /// "New website": asks where it comes from.
    Ask,
    /// Opens the form of a new WordPress.
    Open,
    /// The same for a folder that holds the site already.
    OpenFor(Box<FromFolder>),
    Language(String),
    Network(Id),
    Data(Pick),
    /// "Make the site".
    Make,
    /// Opens the question of a new password for the admin of this page.
    AskPassword(Id),
    /// Makes it.
    NewPassword(Id),
    /// The password on the clipboard.
    Copy,
    /// "Connect" after a new site: DNS records and a certificate for its address.
    Connect(Id),
    Enter,
    Close,
}

/// The texts that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewField {
    Title,
    Address,
    Admin,
    Email,
    /// The address of another database.
    DbAddress,
    /// Its password. In memory only.
    DbPassword,
}

/// What was made, until its sheet is closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    pub(crate) host: String,
    pub(crate) admin: String,
    /// Where the admin signs in.
    pub(crate) admin_url: String,
    /// The page of the site in the workspace, when it could be noted.
    pub(crate) page: Option<Id>,
    /// None: the order gave no password.
    pub(crate) password: Option<Secret>,
    pub(crate) what: Ordered,
}

/// What was ordered, and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ordered {
    Site(OrderEnd, DomainLook),
    Password(OrderEnd),
}

/// What became of the password that is shown once, as far as this window knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Password {
    /// It is only on the sheet.
    #[default]
    OnTheSheet,
    /// "Connect" would close the sheet, and the sheet says that the password goes with it.
    Asked,
    /// It was copied, and the clipboard has not answered yet.
    Copying,
    /// The clipboard has it.
    Copied,
}

/// What the screen holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct NewUi {
    /// The folder of the site; `None`: the program gets the app.
    pub(crate) folder: Option<String>,
    /// The address that stood in the folder when the form opened.
    pub(crate) folder_address: Option<String>,
    pub(crate) title: String,
    pub(crate) address: String,
    pub(crate) admin: String,
    pub(crate) email: String,
    pub(crate) language: String,
    pub(crate) network: Option<Id>,
    pub(crate) data: Option<Pick>,
    pub(crate) db_address: String,
    pub(crate) db_password: Option<Secret>,
    /// The steps of the site that is made now, and the one that runs.
    pub(crate) steps: Vec<MakeStep>,
    pub(crate) at: Option<MakeStep>,
    pub(crate) making: bool,
    /// Servers that did not answer when the site was to be made. The next press of the button says to go on without them.
    pub(crate) silent: Vec<String>,
    pub(crate) made: Option<Made>,
    pub(crate) password: Password,
}

impl NewUi {
    #[cfg(test)]
    pub(crate) fn get(&self, field: NewField) -> &str {
        match field {
            NewField::Title => &self.title,
            NewField::Address => &self.address,
            NewField::Admin => &self.admin,
            NewField::Email => &self.email,
            NewField::DbAddress => &self.db_address,
            NewField::DbPassword => self.db_password.as_ref().map_or("", Secret::expose),
        }
    }

    pub(crate) fn set(&mut self, field: NewField, text: &str) {
        let text: String = text.chars().take(1024).collect();
        match field {
            NewField::Title => self.title = text,
            NewField::Address => {
                self.address = text;
                self.silent.clear();
            }
            NewField::Admin => self.admin = text,
            NewField::Email => self.email = text,
            NewField::DbAddress => match split_password(&text) {
                Some((address, password)) => (self.db_address, self.db_password) = (address, Some(password).filter(|text| !text.expose().is_empty())),
                None => self.db_address = text,
            },
            NewField::DbPassword => self.db_password = Some(Secret::from_string(text)).filter(|text| !text.expose().is_empty()),
        }
    }

    /// The sheet was closed: no password outlives it. A site that is being made goes on.
    pub(crate) fn closed(&mut self) {
        self.made = None;
        self.password = Password::OnTheSheet;
        self.db_password = None;
        self.silent.clear();
    }

    /// The clipboard has answered. When it did not take the password, the sheet says so, and it does not go with the next press.
    pub(crate) fn copy_answered(&mut self, answer: CopyAnswer) {
        match self.password {
            Password::Copying => {
                self.password = match answer {
                    CopyAnswer::Accepted | CopyAnswer::AcceptedUnmarked => Password::Copied,
                    CopyAnswer::Refused(_) | CopyAnswer::NotKnown => Password::OnTheSheet,
                }
            }
            Password::OnTheSheet | Password::Asked | Password::Copied => {}
        }
    }

    /// Where the files of the site come from.
    pub(crate) fn files(&self) -> SiteFiles {
        self.folder.clone().map_or(SiteFiles::Fetched, SiteFiles::Folder)
    }

    fn form(&self) -> NewSite {
        NewSite {
            files: self.files(),
            title: self.title.clone(),
            address: self.address.clone(),
            admin: self.admin.clone(),
            email: self.email.clone(),
            language: self.language.clone(),
            network: self.network.clone().unwrap_or_default(),
            data: match &self.data {
                Some(Pick::Known(id)) => SiteData::Known(id.clone()),
                None | Some(Pick::New) => SiteData::New(self.db_address.clone()),
            },
        }
    }
}

// ---- the work ----

/// One piece of work on a worker. A password is in this job and nowhere else.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn PagesBackend>,
    call: Call,
}

/// A job with the home folder of the window it comes from.
#[derive(Clone)]
pub(crate) struct Work {
    pub(crate) home: PathBuf,
    pub(crate) job: Job,
}

#[derive(Clone)]
enum Call {
    Make { plan: MakePlan, form: NewSite, secrets: MakeSecrets },
    Password { plan: PasswordPlan, admin_url: String },
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// This step begins (sent while the job still runs).
    Step(MakeStep),
    Made { plan: MakePlan, form: NewSite, result: Result<MadeSite, PagesError>, at: u64 },
    Password { plan: PasswordPlan, admin_url: String, result: Result<MadePassword, PagesError>, at: u64 },
}

impl Job {
    /// The answer of a job that was not begun.
    fn not_begun(self, why: PagesError) -> Answer {
        let at = azul_appkit::update::unix_now();
        match self.call {
            Call::Make { plan, form, .. } => Answer::Made { plan, form, result: Err(why), at },
            Call::Password { plan, admin_url } => Answer::Password { plan, admin_url, result: Err(why), at },
        }
    }
}

/// Runs the job of `work`, and lets no other window of this computer remove an account meanwhile: the page of the new site and the password that
/// is shown once would have no workspace to go to. Blocking: a worker calls it.
pub(crate) fn run_in_turn(work: Work, wait: Duration, emit: &mut dyn FnMut(Answer)) -> Answer {
    let Work { home, job } = work;
    match account_remove::turn(&home, wait) {
        Ok(_turn) => run(job, emit),
        Err(error) if error.is_busy() => job.not_begun(PagesError::Refused(Words::new("azworkspace-other-window"))),
        // where no lock can be made, no workspace can be saved: the new site and its password would be lost
        Err(_) => job.not_begun(PagesError::Refused(Words::new("azworkspace-model-save-failed").arg("path", home.display()))),
    }
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, emit: &mut dyn FnMut(Answer)) -> Answer {
    let backend = job.backend.as_ref();
    match job.call {
        Call::Password { plan, admin_url } => {
            let result = backend.new_password(&plan);
            Answer::Password { plan, admin_url, result, at: azul_appkit::update::unix_now() }
        }
        Call::Make { plan, form, secrets } => {
            // the steps come through a channel: the listener is on this thread, which owns `emit`
            let (say, heard) = std::sync::mpsc::channel::<MakeStep>();
            let sent = &plan;
            let result = std::thread::scope(|scope| {
                let making = scope.spawn(move || {
                    let say = std::sync::Mutex::new(say);
                    let done = backend.make_site(sent, &secrets, &|step| {
                        // drop: the other end is gone only when this scope is, and then nobody shows the step
                        let _ = say.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(step);
                    });
                    drop(secrets);
                    done
                });
                while let Ok(step) = heard.recv() {
                    emit(Answer::Step(step));
                }
                making.join().unwrap_or_else(|_| Err(PagesError::Failed("the work ended early".to_string())))
            });
            Answer::Made { plan, form, result, at: azul_appkit::update::unix_now() }
        }
    }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, job: Job },
    /// The versions the servers have now are read.
    Look,
    /// This page is the one on show.
    Show(Id),
    /// The sheet that connects the domain of this page.
    Connect(Id),
    /// The next version of this page comes from this folder.
    From { page: Id, folder: String },
}

/// What the screen asks of its host.
pub(crate) type Cmd = screen::Cmd<NewSheet, Out>;

/// The name the sheet has: for the state op.
pub(crate) fn name(sheet: &NewSheet) -> &'static str {
    match sheet {
        NewSheet::From => "new-site-from",
        NewSheet::Form => "new-site",
        NewSheet::Made => "new-site-made",
        NewSheet::Password { .. } => "new-site-password",
    }
}

fn ctx<'a>(f: &'a Facts<'_>) -> PagesCtx<'a> {
    PagesCtx { actor: f.actor, today: f.today, limits: f.limits }
}

fn allowed(model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) -> bool {
    let may = f.may_manage_servers(model);
    if !may {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
    }
    may
}

/// Opens the form with a value in every field. A form that was left, or whose site is being made, comes back as it was.
fn open(st: &mut NewUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    if !st.making {
        if st.address.is_empty() {
            st.address = model.free_address().unwrap_or_default();
        }
        if st.email.is_empty() && f.actor.contains('@') {
            st.email = f.actor.to_string();
        }
        if st.admin.is_empty() {
            st.admin = admin_of(&st.email);
        }
        if st.language.is_empty() {
            // the language of this window, when it is offered
            let own: String = azul_appkit::l10n::locale().chars().take(2).collect();
            st.language = LANGUAGES.iter().map(|(word, _)| *word).find(|word| word.starts_with(&own)).unwrap_or(LANGUAGES[1].0).to_string();
        }
        if st.network.as_ref().is_none_or(|id| model.network(id).is_none()) {
            st.network = model.networks_of_kind(NetworkKind::Pages).into_iter().find(|network| !network.members.is_empty()).map(|network| network.id.clone());
        }
        let is_there = |pick: &Pick| match pick {
            Pick::New => true,
            Pick::Known(id) => model.free_databases(&st.address).any(|database| database.id == *id),
        };
        if !st.data.as_ref().is_some_and(is_there) {
            st.data = Some(model.free_databases(&st.address).next().map_or(Pick::New, |database| Pick::Known(database.id.clone())));
        }
        st.steps.clear();
        st.at = None;
    }
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Open(NewSheet::Form));
}

/// Opens the form for a folder, with what the folder says of the site in it. A site that is being made keeps the form.
fn open_for(st: &mut NewUi, model: &Workspace, f: &Facts<'_>, from: FromFolder, cmds: &mut Vec<Cmd>) {
    if st.making {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-busy"))));
        return;
    }
    let FromFolder { folder, address, setup } = from;
    let is_offered = LANGUAGES.iter().any(|(word, _)| *word == setup.language);
    *st = NewUi { folder: Some(folder), folder_address: address.clone(), address: address.unwrap_or_default(), title: setup.title, language: if is_offered { setup.language } else { String::new() }, ..NewUi::default() };
    open(st, model, f, cmds);
}

/// "Make the site".
fn make(st: &mut NewUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    if st.making {
        return;
    }
    let form = st.form();
    let plan = match model.plan_new_site(&ctx(f), &form) {
        // the yes is for this one press: a server that is off at the next try is asked about again
        Ok(plan) => MakePlan { without: std::mem::take(&mut st.silent), ..plan },
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            return;
        }
    };
    // the next version of that page would be refused: its folder names one address
    if let Some(host) = st.folder_address.as_ref().filter(|host| **host != plan.host && model.pages.list.iter().any(|page| page.address == **host)) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-newsite-folder-other").arg("host", host))));
        return;
    }
    let Some(database) = st.db_password.clone() else {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-databases-secret-value-empty"))));
        return;
    };
    st.steps = MakeStep::ALL.to_vec();
    st.at = st.steps.first().copied();
    st.making = true;
    cmds.push(Cmd::Notice(None));
    cmds.push(Cmd::Unfocus);
    let job = Job { backend: f.backends.pages.clone(), call: Call::Make { plan, form, secrets: MakeSecrets { database } } };
    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-newsite", job }));
}

/// The new password of an admin.
fn new_password(st: &mut NewUi, model: &Workspace, f: &Facts<'_>, page: &str, cmds: &mut Vec<Cmd>) {
    let app = model.page(page).and_then(|page| page.app.clone());
    let plan = model.plan_password(&ctx(f), page, app.as_ref().map_or("", |app| app.admin.as_str()));
    match (plan, app) {
        (Ok(plan), Some(app)) if !st.making => {
            st.making = true;
            let admin_url = format!("https://{}{}", plan.host, app.kind.admin_path());
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-newpassword", job: Job { backend: f.backends.pages.clone(), call: Call::Password { plan, admin_url } } }));
        }
        (Err(words), _) => cmds.push(Cmd::Notice(Some(words))),
        _ => {}
    }
}

/// What the buttons do. `sheet` is the sheet of this screen that lies open, if one does.
pub(crate) fn update(st: &mut NewUi, model: &Workspace, f: &Facts<'_>, sheet: Option<&NewSheet>, act: NewAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        NewAct::Ask => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Open(NewSheet::From));
            }
        }
        NewAct::Open => {
            if allowed(model, f, &mut cmds) {
                // the form of a folder is none for a site that the program gets
                if st.folder.is_some() && !st.making {
                    *st = NewUi::default();
                }
                open(st, model, f, &mut cmds);
            }
        }
        NewAct::OpenFor(from) => {
            if allowed(model, f, &mut cmds) {
                open_for(st, model, f, *from, &mut cmds);
            }
        }
        NewAct::Language(word) => st.language = word,
        NewAct::Network(id) => {
            st.network = Some(id);
            st.silent.clear();
        }
        NewAct::Data(pick) => st.data = Some(pick),
        NewAct::Make | NewAct::Enter if sheet == Some(&NewSheet::Form) => {
            if allowed(model, f, &mut cmds) {
                make(st, model, f, &mut cmds);
            }
        }
        NewAct::Make | NewAct::Enter => {}
        NewAct::AskPassword(page) => {
            if allowed(model, f, &mut cmds) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Open(NewSheet::Password { page }));
            }
        }
        NewAct::NewPassword(page) => {
            if allowed(model, f, &mut cmds) {
                new_password(st, model, f, &page, &mut cmds);
            }
        }
        NewAct::Copy => {
            if let Some(password) = st.made.as_ref().and_then(|made| made.password.as_ref()) {
                cmds.push(Cmd::CopySecret(azworkspace_core::secret_stores::Zeroizing::new(password.expose().to_string())));
                st.password = Password::Copying;
            }
        }
        NewAct::Connect(page) => match st.password {
            // nobody can read it again after the sheet closed: the next press is the answer
            Password::OnTheSheet | Password::Copying if st.made.as_ref().is_some_and(|made| made.password.is_some()) => st.password = Password::Asked,
            // The sheet of the password is closed first: no password outlives it.
            Password::OnTheSheet | Password::Asked | Password::Copying | Password::Copied => cmds.extend([Cmd::Close, Cmd::Out(Out::Connect(page))]),
        },
        NewAct::Close => cmds.push(Cmd::Close),
    }
    cmds
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut NewUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    let failed = |error: &PagesError, at: u64, cmds: &mut Vec<Cmd>| {
        if let Some(why) = error.log_text() {
            cmds.push(Cmd::Log(at, Words::new("azworkspace-log-why").arg("why", why)));
        }
        cmds.push(Cmd::Notice(Some(error.words())));
    };
    match answer {
        Answer::Step(step) => st.at = Some(step),
        Answer::Made { plan, form, result, at } => {
            st.making = false;
            match result {
                Ok(MadeSite { file, delivery, end, password, domain, binding }) => {
                    let admin_url = format!("https://{}{}", plan.host, plan.kind.admin_path());
                    let words = crate::ws_openfile::without(&delivery);
                    let kept = model.note_new_site(&ctx(f), &plan, &form, &file, binding);
                    cmds.push(Cmd::Log(at, Words::new(end.setup_log()).arg("host", &plan.host)));
                    st.made = Some(Made { host: plan.host, admin: plan.admin, admin_url, page: kept.as_ref().ok().map(|noted| noted.id.clone()), password: Some(password).filter(|_| end.password_holds()), what: Ordered::Site(end, domain) });
                    // the next form begins empty
                    *st = NewUi { made: st.made.take(), ..NewUi::default() };
                    cmds.push(Cmd::Open(NewSheet::Made));
                    match kept {
                        Ok(NotedSite { id, database }) => {
                            let left = match database {
                                DatabaseNote::Noted | DatabaseNote::NotKnown => None,
                                DatabaseNote::LeftOut(why) => Some(why),
                            };
                            cmds.push(Cmd::Notice(words.or(left)));
                            cmds.push(Cmd::Save);
                            if let SiteFiles::Folder(folder) = form.files {
                                cmds.push(Cmd::Out(Out::From { page: id.clone(), folder }));
                            }
                            cmds.push(Cmd::Out(Out::Show(id)));
                            cmds.push(Cmd::Out(Out::Look));
                        }
                        Err(words) => cmds.push(Cmd::Notice(Some(words))),
                    }
                }
                Err(error) => {
                    if let PagesError::MayStand { silent, .. } = &error {
                        st.silent.clone_from(silent);
                    }
                    failed(&error, at, &mut cmds);
                }
            }
        }
        Answer::Password { plan, admin_url, result, at } => {
            st.making = false;
            match result {
                Ok(MadePassword { end, password }) => {
                    cmds.push(Cmd::Log(at, Words::new(end.password_log()).arg("host", &plan.host)));
                    st.made = Some(Made { host: plan.host, admin: plan.admin, admin_url, page: None, password: Some(password).filter(|_| end.password_holds()), what: Ordered::Password(end) });
                    st.password = Password::OnTheSheet;
                    cmds.push(Cmd::Notice(None));
                    cmds.push(Cmd::Open(NewSheet::Made));
                }
                Err(error) => failed(&error, at, &mut cmds),
            }
        }
    }
    cmds
}

#[cfg(test)]
#[path = "ws_newsite_test.rs"]
mod ws_newsite_test;
