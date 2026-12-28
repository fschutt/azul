//! "Add server": the way to a server of one's own, for the whole app. The person orders one on the page of a vendor, or has one already.
//! This file is the state of the flow and what its buttons do; the pages are `ws_vm_page`, the sheets are `ws_vm_sheets`, the work that
//! waits is `ws_vm_jobs`, and the vendors are the core crate's (`azworkspace_core::vm`).
//!
//! **What the buttons never do.** No button orders anything. "Open Hetzner" opens a page of the vendor in the browser, and only an
//! address of the table is ever opened. The person orders there and comes back with the address of the server.
//!
//! ```text
//! 1 Vendor    the list, or "I have a server"
//! 2 Server    what to choose at the vendor, and the public key to paste there (not for a server one has already)
//! 3 Address   where the server is, and how to sign in the first time: with its password, or with a key that is on it
//! 4 Check     the code of the server to compare, the first sign-in, and the first look at it
//! 5 Tasks     what the server is for, and its programs are put on it
//! ```
//!
//! The app makes the key when a vendor is opened. A note beside the workspace says which key waits and for what, so the flow goes on
//! after a restart, and a key that was pasted once is still the right one. The server is in the list from step 4 on; what is typed here
//! goes nowhere before that. The password is held in memory ([`crate::ws_key_work::SshDrafts`]) until the code of the server is confirmed,
//! signs in once and puts the key there.
//!
//! An earlier version ordered servers itself. The page of the servers has the button that ends one (`ws_vm_delete`).

use azworkspace_core::{
    admin_model::{Action, NewServer, Page, Server, ServerRole},
    checks::{Fix, Level},
    installs::Program,
    ssh_keys::KeyRef,
    ssh_vault::{id_of, Listed, Name},
    vm::{
        address::{parse_server_address, SSH_PORT},
        leftover::Seen,
        lights::{Direction, Role},
        list::Sort,
        ordered::{Deletion, ShownDelete, VmIntent, VmJournalFile},
        token::Swept,
        vendors::{self, FirstWay, PageLanguage, Vendor},
        windows::Join,
    },
    wants::Want,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_flow::Flow,
    ws_half,
    ws_jobs::{Next, WsJob},
    ws_key_work::KeyAct,
    ws_lines::{self, Line},
    ws_programs::{ProgramsAct, StepsIn},
    ws_servers::ServerTab,
    ws_sshkeys::SshAct,
    ws_vm_jobs::{Answer, Env, Job, MadeAt, Pending, Sweep},
};

/// Where the server of the flow comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The person orders it on the page of this vendor.
    At(&'static Vendor),
    /// The person has it already.
    Own,
}

impl Place {
    /// The same in the note beside the workspace.
    fn made_at(self) -> MadeAt {
        match self {
            Place::At(vendor) => MadeAt::Vendor(vendor.id.to_string()),
            Place::Own => MadeAt::Own,
        }
    }

    /// The place a note names. A vendor that left the table is none.
    fn of(at: &MadeAt) -> Option<Place> {
        match at {
            MadeAt::Vendor(id) => vendors::vendor(id).map(Place::At),
            MadeAt::Own => Some(Place::Own),
            MadeAt::Nowhere => None,
        }
    }
}

/// Where the flow is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The list of the vendors. With a place the flow was further already, and "Next" goes on with it.
    List(Option<Place>),
    /// What to choose on the page of the vendor, and the key to paste.
    Make(&'static Vendor),
    /// The address of the server, and the first sign-in.
    Address(Place),
    /// The server is in the list: its code is compared, and it is looked at.
    Look(Place),
    /// What it is for: its programs are put on it.
    Tasks(Place),
}

impl Step {
    /// The first page after the list.
    const fn after_list(place: Place) -> Step {
        match place {
            Place::At(vendor) => Step::Make(vendor),
            Place::Own => Step::Address(place),
        }
    }

    /// Where the server comes from, once that is said.
    pub(crate) const fn place(self) -> Option<Place> {
        match self {
            Step::List(place) => place,
            Step::Make(vendor) => Some(Place::At(vendor)),
            Step::Address(place) | Step::Look(place) | Step::Tasks(place) => Some(place),
        }
    }
}

impl Default for Step {
    fn default() -> Step {
        Step::List(None)
    }
}

/// The key of the next server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyState {
    #[default]
    NotMade,
    /// A worker makes it.
    Making,
    Ready(Box<Pending>),
    Failed(Words),
}

/// How the app signs in to the server the first time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SignIn {
    /// With the password of the server, once: it puts the key there.
    Password,
    /// The key is on the server.
    Key,
    /// Not at all: a Windows server gets one line, and it asks to join.
    Windows,
}

/// What the server that was added says to the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LetsIn {
    Yes,
    /// It was not looked at yet, or its code is not confirmed.
    NotAsked,
    /// It answered and took neither the key nor the password.
    Refused,
    /// It did not answer, or something else is wrong with the connection.
    NotReached,
}

/// A text of the flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VmField {
    Address,
    Name,
    User,
    Port,
}

/// What was typed about the server. No secret is among it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Typed {
    pub(crate) address: String,
    pub(crate) name: String,
    pub(crate) user: String,
    pub(crate) port: String,
}

impl Typed {
    #[cfg(test)]
    pub(crate) fn get(&self, field: VmField) -> &str {
        match field {
            VmField::Address => &self.address,
            VmField::Name => &self.name,
            VmField::User => &self.user,
            VmField::Port => &self.port,
        }
    }

    pub(crate) fn set(&mut self, field: VmField, text: &str) {
        let slot = match field {
            VmField::Address => &mut self.address,
            VmField::Name => &mut self.name,
            VmField::User => &mut self.user,
            VmField::Port => &mut self.port,
        };
        *slot = text.to_string();
    }

    fn is_empty(&self) -> bool {
        [&self.address, &self.name, &self.user, &self.port].iter().all(|text| text.trim().is_empty())
    }
}

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VmSheet {
    /// What the (?) of a light says: the row of the vendor (its id in the table of the networks).
    Light { entry: &'static str, direction: Direction },
    /// What ending the server of an order means, before it is done ([`crate::ws_vm_delete`]).
    End { seq: u64 },
}

/// What the buttons of "Add server" do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VmAct {
    /// The servers of an earlier version and the key that waits are read (the timer, once a run).
    Load,
    /// The timer asks DNS, every four hours, whether names such as `mail.example.org` still point to a deleted server.
    LookNames,
    /// The flow is shown, and begun when it was not.
    Start,
    /// What the server is for.
    Role(Role),
    /// What the list is sorted by.
    SortBy(Sort),
    /// The page of the vendor with this id opens in the browser, and the flow goes on with it.
    Open(&'static str),
    /// "I have a server".
    Own,
    /// The next step, with what was made so far.
    Next,
    /// How the app signs in the first time.
    SignIn(SignIn),
    /// The password that was typed signs in once more, or for the first time: the server is in the list already.
    LogIn,
    /// The server gets this task, or gets it no more.
    Task(ServerRole),
    /// The programs of the tasks are put on the server.
    Install,
    /// One step back. What was typed stays.
    Back,
    /// The key could not be made: once more.
    MakeKey,
    /// The user and the port are shown or hidden.
    More,
    /// The server with the typed address goes into the list.
    Add,
    /// The flow is over.
    Done,
    /// The sheet is left.
    CloseSheet,
    /// The (?) of a light of the vendor with this id.
    Light { entry: &'static str, direction: Direction },
    /// Opens the sheet that ends the server of an order.
    AskEnd(u64),
    /// The button of that sheet, with what it showed.
    End(ShownDelete),
    /// The person ended the server at the provider, or looked, and it is gone there.
    Gone(u64),
}

/// Whether the user and the port are on the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum More {
    #[default]
    Hidden,
    Shown,
}

/// Whether the person says what the server is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AsksRole {
    #[default]
    Yes,
    /// The page that opened the flow has said it.
    No,
}

/// What the window goes back to at the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OpenedFrom {
    /// The frame of the app: the flow that needed the server, or the page of the server.
    #[default]
    App,
    /// The first setup, which has the whole window.
    Setup,
}

/// What the flow holds while the window runs. Nothing of it is saved but the note about the key.
#[derive(Clone, Debug, Default)]
pub(crate) struct VmUi {
    /// When DNS was last asked for the names of deleted servers (seconds since 1970).
    pub(crate) names_at: u64,
    pub(crate) role: Role,
    pub(crate) asks_role: AsksRole,
    pub(crate) opened_from: OpenedFrom,
    pub(crate) step: Step,
    /// The order of the list, when the person chose one ([`sort_of`]).
    pub(crate) sort: Option<Sort>,
    pub(crate) key: KeyState,
    /// The key of the person's own that was pasted for a server of the person's own.
    pub(crate) pasted: Option<KeyRef>,
    pub(crate) typed: Typed,
    pub(crate) more: More,
    /// How to sign in the first time, when the person said it ([`sign_in_of`]).
    pub(crate) sign_in: Option<SignIn>,
    /// The server the flow put into the list.
    pub(crate) added: Option<String>,
    /// What that server is to do.
    pub(crate) tasks: Vec<ServerRole>,
    /// The servers an earlier version ordered, oldest first.
    pub(crate) made: Vec<VmIntent>,
    /// The order whose server is being deleted.
    pub(crate) ending: Option<u64>,
    /// The order whose server only the person can end: the app cannot ask the provider, or the provider does not know the server.
    pub(crate) by_hand: Option<u64>,
    /// The servers and the key were read since somebody signed in.
    pub(crate) loaded: bool,
}

/// The order of the list: the one the person chose, else the usual one for what the server is for.
pub(crate) fn sort_of(ws: &Ws) -> Sort {
    ws.vm.sort.unwrap_or_else(|| Sort::usual(ws.vm.role))
}

/// What the state op calls a sheet.
pub(crate) const fn name(sheet: &VmSheet) -> &'static str {
    match sheet {
        VmSheet::Light { .. } => "order-light",
        VmSheet::End { .. } => "order-end",
    }
}

/// What a server is for, as the workspace has it.
pub(crate) const fn server_role(role: Role) -> ServerRole {
    match role {
        Role::Mail => ServerRole::Mail,
        Role::Pages => ServerRole::Pages,
        Role::Runner => ServerRole::Runner,
    }
}

/// The same the other way round.
pub(crate) const fn role_of(role: ServerRole) -> Role {
    match role {
        ServerRole::Mail => Role::Mail,
        ServerRole::Pages => Role::Pages,
        ServerRole::Runner => Role::Runner,
    }
}

/// The language of the pages that open: German for a German window, English for every other.
pub(crate) fn page_language() -> PageLanguage {
    if azul_appkit::l10n::locale().starts_with("de") { PageLanguage::German } else { PageLanguage::English }
}

/// The server of the workspace that is the one of `intent`, if it was added.
pub(crate) fn server_of<'a>(ws: &'a Ws, intent: &VmIntent) -> Option<&'a Server> {
    let servers = &ws.workspace.servers;
    if let Some(server) = servers.iter().find(|server| server.order == Some(intent.seq)) {
        return Some(server);
    }
    // a server that was added before it kept the number of its order: by its address and name, when that is one server and one order
    let address = intent.ipv4.as_deref()?;
    let same = |other: &&VmIntent| other.ipv4.as_deref() == Some(address) && other.name == intent.name;
    let mut fits = servers.iter().filter(|server| server.order.is_none() && server.host == address && server.name == intent.name);
    let first = fits.next()?;
    (fits.next().is_none() && ws.vm.made.iter().filter(same).count() == 1).then_some(first)
}

/// The server that the flow put into the list, while it is there.
pub(crate) fn added(ws: &Ws) -> Option<&Server> {
    ws.vm.added.as_deref().and_then(|id| ws.workspace.server(id))
}

/// How the app signs in the first time at `place`: what the person chose, else what is usual there.
pub(crate) fn sign_in_of(ws: &Ws, place: Place) -> SignIn {
    ws.vm.sign_in.unwrap_or(match place {
        Place::Own => SignIn::Password,
        Place::At(vendor) => match vendor.first {
            FirstWay::Password { .. } => SignIn::Password,
            FirstWay::Key { .. } | FirstWay::NotSaid => SignIn::Key,
            FirstWay::Windows => SignIn::Windows,
        },
    })
}

/// The key of a server at `place`: a key of the person's own that is on a server of the person's own, else the one of the app. A password
/// puts the one of the app there.
pub(crate) fn key_of(ws: &Ws, place: Place) -> Option<&KeyRef> {
    let made = match &ws.vm.key {
        KeyState::Ready(pending) => Some(&pending.key),
        KeyState::NotMade | KeyState::Making | KeyState::Failed(_) => None,
    };
    match (place, sign_in_of(ws, place)) {
        (Place::At(_), _) | (Place::Own, SignIn::Password) => made,
        (Place::Own, SignIn::Key) => ws.vm.pasted.as_ref().or(made),
        (Place::Own, SignIn::Windows) => None,
    }
}

/// Whether the server that was added lets the app in.
pub(crate) fn lets_in(server: &Server) -> LetsIn {
    if server.host_key.is_none() || (server.checked_at == 0 && server.checks.is_empty()) {
        return LetsIn::NotAsked;
    }
    match server.checks.iter().find(|check| check.id == "connect" && check.level == Level::Fail) {
        None => LetsIn::Yes,
        Some(check) if check.fix == Some(Fix::AddKey) => LetsIn::Refused,
        Some(_) => LetsIn::NotReached,
    }
}

/// Whether the flow asks what the server is for. The setup of the mail has said it, and puts its programs there itself.
pub(crate) fn asks_tasks(ws: &Ws) -> bool {
    ws.vm.asks_role == AsksRole::Yes || ws.vm.role != Role::Mail
}

/// The programs of the tasks that are not on the server yet.
pub(crate) fn missing(ws: &Ws) -> Vec<Program> {
    let Some(server) = added(ws) else { return Vec::new() };
    Program::ALL.into_iter().filter(|program| ws.vm.tasks.contains(&program.role()) && !ws.workspace.has_program(&server.id, *program)).collect()
}

/// A server of the person's own gets `key`: one that he gave, or one of the list. The key that the flow made is that anyway.
pub(crate) fn take_own(ws: &mut Ws, key: KeyRef) {
    let is_made = matches!(&ws.vm.key, KeyState::Ready(pending) if id_of(&pending.key) == id_of(&key));
    ws.vm.pasted = (!is_made).then_some(key);
}

/// Whether the key with this id is the one for the server that the flow is about.
pub(crate) fn waits(ws: &Ws, id: &str) -> bool {
    let is_made = matches!(&ws.vm.key, KeyState::Ready(pending) if id_of(&pending.key) == id);
    is_made || ws.vm.pasted.as_ref().is_some_and(|key| id_of(key) == id)
}

/// The key with this id was deleted: the flow offers it no more, and its note goes. An open page of the flow says so, with the button that
/// makes another one.
pub(crate) fn key_is_gone(ws: &mut Ws, id: &str) -> Option<WsJob> {
    if ws.vm.pasted.as_ref().is_some_and(|key| id_of(key) == id) {
        ws.vm.pasted = None;
    }
    if !matches!(&ws.vm.key, KeyState::Ready(pending) if id_of(&pending.key) == id) {
        return None;
    }
    ws.vm.key = if ws.vm.step == Step::default() { KeyState::NotMade } else { KeyState::Failed(Words::new("azworkspace-key-deleted")) };
    Some(job(Job::ForgetKey { dir: ws.dir.clone() }))
}

/// Whether leaving the flow loses something that was typed.
pub(crate) fn loses(ws: &Ws) -> bool {
    !ws.vm.typed.is_empty() || !ws.ssh_ui.drafts.password.is_empty()
}

/// What a server is for, as long as nobody has said it: what the person wants to do with the app.
fn usual_role(ws: &Ws) -> Role {
    let wants = &ws.workspace.wants;
    if [Want::Website, Want::Software, Want::Companies, Want::Everything].into_iter().any(|want| wants.has(want)) {
        Role::Pages
    } else {
        Role::Mail
    }
}

fn env(ws: &Ws) -> Env {
    Env { http: ws.services.http.clone(), vm: ws.services.vm.clone(), keyring: ws.services.keyring.clone(), dir: ws.dir.clone(), home: ws.home.clone() }
}

fn job(job: Job) -> WsJob {
    WsJob::Vm(Box::new(job))
}

/// Starts `one` on a worker; `words` is the line that says what it is doing.
fn start(ws: &mut Ws, words: &str, one: Job, out: &mut Vec<Effect>) {
    work(ws, words, job(one), out);
}

/// Why this person may not add a server, when they may not. Somebody who is not in the workspace yet is the first owner.
fn refused(ws: &Ws) -> Option<Words> {
    (!ws.actor_role().is_some_and(|role| role.allows(Action::ManageServers))).then(|| Words::new("azworkspace-vmp-not-allowed"))
}

/// The same for ending a server.
fn may_end(ws: &Ws) -> Option<Words> {
    refused(ws).map(|_| Words::new("azworkspace-vmp-end-not-allowed"))
}

/// Why a server could not be added: asked before the person goes to a vendor and pays there.
fn no_room(ws: &Ws) -> Option<Words> {
    if ws.workspace.servers.len() >= ws.limits.servers {
        return Some(Words::new("azworkspace-limit-servers").arg("max", ws.limits.servers));
    }
    match ws.vm.role {
        Role::Runner => ws.workspace.can_add_runner(&ws.limits).err(),
        Role::Mail | Role::Pages => None,
    }
}

/// Shows the flow. `role`: what the server is for, when the page that opens it knows.
pub(crate) fn open(ws: &mut Ws, role: Option<ServerRole>, out: &mut Vec<Effect>) {
    ws.close_sheet();
    // the server of the last time is confirmed, or it left the list: this is about another one
    if matches!(ws.vm.step, Step::Look(_) | Step::Tasks(_)) && !may_go_back(ws) {
        ended(ws);
    }
    if !ws.flows.is_begun(Flow::Server) {
        ws.mesh_ui.found = None;
        ws.mesh_ui.taken_name = None;
    }
    let needed = if ws.onboarding_open { Some(ServerRole::Mail) } else { role };
    match needed {
        Some(role) => (ws.vm.role, ws.vm.asks_role) = (role_of(role), AsksRole::No),
        None if !ws.flows.is_begun(Flow::Server) => (ws.vm.role, ws.vm.asks_role) = (usual_role(ws), AsksRole::Yes),
        None => {}
    }
    if ws.onboarding_open {
        (ws.onboarding_open, ws.vm.opened_from) = (false, OpenedFrom::Setup);
    }
    ws.flows.open(Flow::Server);
    resumed(ws, out);
}

/// The code of the server is read again when the page of the check is shown without it: the question went with another page, or with a
/// sign-out.
fn look_again(ws: &Ws) -> Option<WsJob> {
    let waits = ws.flows.shown() == Some(Flow::Server) && matches!(ws.vm.step, Step::Look(_)) && ws.running == 0 && !crate::ws_vm_page::asks_code(ws);
    let server = added(ws).filter(|server| waits && server.host_key.is_none())?;
    crate::ws_jobs::check_job(ws, &server.id)
}

/// The flow is on the page again.
pub(crate) fn resumed(ws: &mut Ws, out: &mut Vec<Effect>) {
    if let Some(look) = look_again(ws) {
        work(ws, "azworkspace-busy-server", look, out);
    }
}

/// What the buttons of "Add server" do.
pub(crate) fn reduce(ws: &mut Ws, act: VmAct, out: &mut Vec<Effect>) {
    match act {
        VmAct::Load => {
            ws.vm.loaded = true;
            start(ws, "azworkspace-vmp-busy-look", Job::Look { env: env(ws) }, out);
        }
        VmAct::LookNames => {
            ws.vm.names_at = azul_appkit::update::unix_now();
            let names = Job::Names { dns: ws.services.connect_dns.clone(), names: ws.workspace.leftovers.clone() };
            start(ws, "azworkspace-busy-names", names, out);
        }
        VmAct::Start => open(ws, None, out),
        VmAct::Role(role) => ws.vm.role = role,
        VmAct::SortBy(sort) => ws.vm.sort = Some(sort),
        VmAct::Open(id) => {
            let Some(vendor) = vendors::vendor(id) else { return };
            if go_to(ws, Place::At(vendor), out) {
                out.push(Effect::OpenUrl(vendor.page(page_language()).to_string()));
            }
        }
        VmAct::Own => {
            let _went = go_to(ws, Place::Own, out);
        }
        VmAct::Next => match ws.vm.step {
            // the server may be for something else now, and the note says what for
            Step::List(Some(place)) => {
                let _went = go_to(ws, place, out);
            }
            Step::Make(vendor) => ws.vm.step = Step::Address(Place::At(vendor)),
            Step::Look(place) if asks_tasks(ws) && added(ws).is_some_and(|server| lets_in(server) == LetsIn::Yes) => ws.vm.step = Step::Tasks(place),
            Step::List(None) | Step::Address(_) | Step::Look(_) | Step::Tasks(_) => {}
        },
        VmAct::Back => match ws.vm.step {
            Step::Look(place) => take_back(ws, place, out),
            Step::Address(Place::At(vendor)) => ws.vm.step = Step::Make(vendor),
            Step::Address(Place::Own) => ws.vm.step = Step::List(Some(Place::Own)),
            Step::Make(vendor) => ws.vm.step = Step::List(Some(Place::At(vendor))),
            Step::Tasks(place) => ws.vm.step = Step::Look(place),
            Step::List(_) => {}
        },
        VmAct::SignIn(sign_in) => ws.vm.sign_in = Some(sign_in),
        VmAct::LogIn => log_in(ws, out),
        VmAct::Task(role) => {
            let before = ws.vm.tasks.len();
            ws.vm.tasks.retain(|task| *task != role);
            if ws.vm.tasks.len() == before {
                ws.vm.tasks.push(role);
            }
        }
        VmAct::Install => {
            let programs = missing(ws);
            if let Some(server) = added(ws).map(|server| server.id.clone()).filter(|_| !programs.is_empty()) {
                crate::ws_host_programs::reduce(ws, ProgramsAct::InstallMany { server, programs, steps: StepsIn::Page }, out);
            }
        }
        VmAct::MakeKey => {
            if let Some(place) = ws.vm.step.place() {
                make_key(ws, place, out);
            }
        }
        VmAct::More => {
            ws.vm.more = match ws.vm.more {
                More::Hidden => More::Shown,
                More::Shown => More::Hidden,
            };
        }
        VmAct::Add => add(ws, out),
        VmAct::Done => done(ws, out),
        VmAct::CloseSheet => ws.sheet = Sheet::None,
        VmAct::Light { entry, direction } => ws.sheet = Sheet::Vm(VmSheet::Light { entry, direction }),
        VmAct::AskEnd(seq) => match may_end(ws) {
            Some(words) => ws.notice = Some(words),
            None => crate::ws_vm_delete::ask(ws, seq),
        },
        VmAct::End(shown) => match may_end(ws).map_or_else(|| crate::ws_vm_delete::pressed(ws, &shown), Err) {
            Ok(seq) => {
                ws.notice = None;
                ws.vm.ending = Some(seq);
                start(ws, "azworkspace-vmp-busy-end", Job::End { env: env(ws), seq, shown }, out);
            }
            Err(words) => ws.notice = Some(words),
        },
        VmAct::Gone(seq) => match may_end(ws).map_or_else(|| crate::ws_vm_delete::may_close(ws, seq), Err) {
            Ok(()) => {
                ws.notice = None;
                ws.vm.ending = Some(seq);
                start(ws, "azworkspace-vmp-busy-end", Job::Gone { env: env(ws), seq }, out);
            }
            Err(words) => ws.notice = Some(words),
        },
    }
}

/// The flow goes on with a server at `place`, and its key is made. What must hold for the server to be added later is asked first:
/// nobody pays for a server that has no place here. Answers whether it went on.
#[must_use]
fn go_to(ws: &mut Ws, place: Place, out: &mut Vec<Effect>) -> bool {
    if let Some(words) = refused(ws).or_else(|| no_room(ws)) {
        ws.notice = Some(words);
        return false;
    }
    ws.notice = None;
    ws.vm.step = Step::after_list(place);
    ws.flows.open(Flow::Server);
    make_key(ws, place, out);
    true
}

/// The key of the server is made on a worker. One that is on the page already stays there meanwhile: the worker takes the same one.
fn make_key(ws: &mut Ws, place: Place, out: &mut Vec<Effect>) {
    if !matches!(ws.vm.key, KeyState::Ready(_)) {
        ws.vm.key = KeyState::Making;
    }
    start(ws, "azworkspace-vmp-busy-key", Job::Key { env: env(ws), role: server_role(ws.vm.role), at: place.made_at() }, out);
}

/// A name for a server at `vendor` that no other server has.
fn free_name(ws: &Ws, vendor: &Vendor) -> String {
    let taken = |name: &str| ws.workspace.servers.iter().any(|server| server.name == name);
    if !taken(vendor.name) {
        return vendor.name.to_string();
    }
    (2..=ws.limits.servers + 2).map(|n| format!("{} {n}", vendor.name)).find(|name| !taken(name)).unwrap_or_else(|| vendor.name.to_string())
}

/// The user of a server at `place`, when the person types none.
pub(crate) fn user_at(place: Place) -> &'static str {
    match place {
        Place::At(vendor) => vendor.first.user(),
        Place::Own => vendors::ROOT,
    }
}

/// Whether the page with the line for a Windows server is shown: it needs what the network says about its machines.
pub(crate) fn shows_windows(ws: &Ws) -> bool {
    match ws.vm.step {
        Step::Address(place) => ws.flows.shown() == Some(Flow::Server) && sign_in_of(ws, place) == SignIn::Windows,
        Step::List(_) | Step::Make(_) | Step::Look(_) | Step::Tasks(_) => false,
    }
}

/// The line for a Windows server.
///
/// # Errors
///
/// No server of the workspace is in a network that it could join, or its name does not fit.
pub(crate) fn windows_line(ws: &Ws) -> Result<String, Words> {
    let none = || Words::new("azworkspace-windows-no-network");
    let list = ws.mesh_ui.rules.as_ref().ok_or_else(none)?;
    // a server with an address on the internet: a computer at home cannot be dialed
    let door = ws.workspace.servers.iter().find_map(|server| {
        let azci = server.programs.iter().find(|record| record.program == Program::Azci)?;
        let runner = list.list.iter().find(|runner| runner.name == azci.name)?;
        let address = server.ipv4.as_deref().unwrap_or(&server.host).parse().ok()?;
        Some((runner.dial.as_deref()?, address))
    });
    let (dial, address) = door.ok_or_else(none)?;
    let name = ws.vm.typed.name.trim();
    Join { network: &list.network, dial, address, name: if name.is_empty() { "windows" } else { name } }.line()
}

/// The server as it was typed, with its key.
///
/// # Errors
///
/// The words that say what is missing or wrong.
fn typed_server(ws: &Ws, place: Place) -> Result<(NewServer, KeyRef), Words> {
    let typed = &ws.vm.typed;
    if typed.address.trim().is_empty() {
        return Err(Words::new("azworkspace-vmp-address-empty"));
    }
    match sign_in_of(ws, place) {
        SignIn::Password if ws.ssh_ui.drafts.password.is_empty() => return Err(Words::new("azworkspace-vmp-password-empty")),
        SignIn::Password | SignIn::Key => {}
        // its page has no button that adds it
        SignIn::Windows => return Err(Words::new("azworkspace-vmp-no-key")),
    }
    let key = match (key_of(ws, place), &ws.vm.key) {
        (Some(key), _) => key.clone(),
        (None, KeyState::Making) => return Err(Words::new("azworkspace-vendor-key-wait")),
        (None, KeyState::Failed(words)) => return Err(words.clone()),
        (None, KeyState::NotMade | KeyState::Ready(_)) => return Err(Words::new("azworkspace-vmp-no-key")),
    };
    let or = |text: &str, other: &str| if text.trim().is_empty() { other.to_string() } else { text.trim().to_string() };
    let (host, name) = match place {
        // a vendor gives an address on the internet; a server of one's own may have a name, or stand in the house
        Place::At(vendor) => (parse_server_address(&typed.address, &ws.limits)?.to_string(), or(&typed.name, &free_name(ws, vendor))),
        Place::Own => (typed.address.trim().to_string(), typed.name.clone()),
    };
    let port = or(&typed.port, &SSH_PORT.to_string()).parse::<u16>().map_err(|_| Words::new("azworkspace-ssh-port-invalid"))?;
    let role = server_role(ws.vm.role);
    Ok((NewServer { name, host, port, user: or(&typed.user, user_at(place)), roles: vec![role] }, key))
}

/// The server goes into the list, and the code it shows is read. The person compares it on the next page.
fn add(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Step::Address(place) = ws.vm.step else { return };
    let added = typed_server(ws, place).and_then(|(new, key)| {
        let name = new.name.clone();
        let added = ws.workspace.add_server(new, &ws.limits)?;
        if let Some(entry) = ws.workspace.server_mut(&added.id) {
            entry.key = Some(key.clone());
        }
        crate::ws_sshkeys::server_has(ws, &key, &name);
        Ok((added, id_of(&key)))
    });
    let (added, key) = match added {
        Ok(added) => added,
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    ws.notice = added.notes.into_iter().next();
    if ws.vm.pasted.as_ref().is_some_and(|pasted| id_of(pasted) == key) {
        ws.vm.pasted = None;
    } else {
        // the key belongs to this server from now on
        ws.vm.key = KeyState::NotMade;
        start(ws, "azworkspace-busy-server", Job::ForgetKey { dir: ws.dir.clone() }, out);
    }
    ws.vm.step = Step::Look(place);
    ws.vm.tasks = vec![server_role(ws.vm.role)];
    ws.server_open = Some(added.id.clone());
    out.push(Effect::Save);
    if let Some(scan) = crate::ws_jobs::check_job(ws, &added.id) {
        work(ws, "azworkspace-busy-server", scan, out);
    }
    ws.vm.added = Some(added.id);
}

/// Whether the way back from the check is open: the code of the server is not confirmed, so its address may be the wrong one.
pub(crate) fn may_go_back(ws: &Ws) -> bool {
    added(ws).is_some_and(|server| server.host_key.is_none())
}

/// Back from the check: the server leaves the list, its key waits again, and its address can be corrected.
fn take_back(ws: &mut Ws, place: Place, out: &mut Vec<Effect>) {
    if !may_go_back(ws) {
        return;
    }
    let Some(server) = added(ws).cloned() else { return };
    let _removed = ws.workspace.remove_server(&server.id);
    ws.close_sheet();
    ws.vm.added = None;
    ws.server_open = None;
    ws.vm.step = Step::Address(place);
    out.push(Effect::Save);
    match server.key {
        Some(key) if key.generated => {
            let pending = Pending { key, role: server_role(ws.vm.role), at: place.made_at() };
            ws.vm.key = KeyState::Ready(Box::new(pending.clone()));
            start(ws, "azworkspace-vmp-busy-key", Job::KeepKey { dir: ws.dir.clone(), pending }, out);
        }
        Some(key) => ws.vm.pasted = Some(key),
        None => {}
    }
}

/// "This is not my server": when the flow asked, the address is corrected in the flow. Answers whether it was the flow.
#[must_use]
pub(crate) fn not_mine(ws: &mut Ws, server: &str, out: &mut Vec<Effect>) -> bool {
    match ws.vm.step {
        Step::Look(place) if ws.flows.is_begun(Flow::Server) && ws.vm.added.as_deref() == Some(server) => {
            take_back(ws, place, out);
            true
        }
        Step::List(_) | Step::Make(_) | Step::Address(_) | Step::Look(_) | Step::Tasks(_) => false,
    }
}

/// The password that was typed signs in to the server that was added.
fn log_in(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.ssh_ui.drafts.password.is_empty() {
        ws.notice = Some(Words::new("azworkspace-vmp-password-empty"));
        return;
    }
    if let Some(server) = added(ws).map(|server| server.id.clone()) {
        ws.notice = None;
        crate::ws_sshkeys::reduce(ws, SshAct::Key(KeyAct::FirstLogin(server)), out);
    }
}

/// The first work on a server whose code was confirmed just now: the password that was typed for it puts the key there, else the server is
/// looked at with the key.
pub(crate) fn first_job(ws: &mut Ws, server: &str) -> Option<WsJob> {
    let is_ours = ws.vm.added.as_deref() == Some(server) && !ws.ssh_ui.drafts.password.is_empty();
    match ws.vm.step {
        Step::Look(place) if is_ours && sign_in_of(ws, place) == SignIn::Password => crate::ws_key_work::first_login_job(ws, server),
        Step::List(_) | Step::Make(_) | Step::Address(_) | Step::Look(_) | Step::Tasks(_) => crate::ws_jobs::host_check_job(ws, server),
    }
}

/// The flow is over: nothing of it is left on the page.
fn ended(ws: &mut Ws) {
    ws.vm.step = Step::default();
    ws.vm.typed = Typed::default();
    ws.vm.pasted = None;
    ws.vm.more = More::default();
    ws.vm.sign_in = None;
    ws.vm.tasks.clear();
    ws.vm.added = None;
    ws.ssh_ui.drafts.password.clear();
    ws.flows.end(Flow::Server);
}

/// The setup of the mail takes the server that was added, when it stands at the page that asks for one. It is shown again when it had
/// opened the flow: with that server, else where it was left.
fn back_to_setup(ws: &mut Ws, server: Option<&str>) -> OpenedFrom {
    let from = std::mem::take(&mut ws.vm.opened_from);
    let is_for_mail = server.is_none_or(|id| ws.workspace.server(id).is_some_and(|server| server.roles.contains(&ServerRole::Mail)));
    let setup = &mut ws.workspace.onboarding;
    if is_for_mail && (from == OpenedFrom::Setup || setup.page == Page::Server) {
        setup.server = server.map(ToString::to_string).or_else(|| setup.server.take());
    }
    if from == OpenedFrom::Setup {
        ws.onboarding_open = true;
        setup.stopped = false;
        // its key is on it and its code is compared
        while server.is_some() && setup.page < Page::HostCheck {
            setup.next();
        }
    }
    from
}

/// The server does what is ticked and what a program does that is on it.
fn keep_tasks(ws: &mut Ws, id: &str) {
    let with_program = Program::ALL.into_iter().filter(|program| ws.workspace.has_program(id, *program)).map(Program::role);
    let mut roles: Vec<ServerRole> = with_program.collect();
    roles.extend(ws.vm.tasks.iter().filter(|task| !roles.contains(task)).copied().collect::<Vec<_>>());
    if let Some(server) = ws.workspace.server_mut(id) {
        server.roles = roles;
    }
}

/// "Done": the flow that needed the server goes on, or the page of the server opens.
fn done(ws: &mut Ws, out: &mut Vec<Effect>) {
    let id = added(ws).map(|server| server.id.clone());
    match (ws.vm.step, &id) {
        // it asks to join by itself, and the request is on the page of the runners
        (Step::Address(_), None) if shows_windows(ws) => {
            ended(ws);
            out.push(Effect::Save);
            ws.open_view(crate::ws_nav::Section::Runners, crate::ws_nav::View::Runners);
            return;
        }
        // the server left the list meanwhile
        (Step::Look(_) | Step::Tasks(_), None) => {}
        (Step::Look(_), Some(_)) if !asks_tasks(ws) => {}
        (Step::Tasks(_), Some(id)) => keep_tasks(ws, id),
        (Step::List(_) | Step::Make(_) | Step::Address(_) | Step::Look(_), _) => return,
    }
    ended(ws);
    let led = match &id {
        Some(id) => ws_half::arrived(ws, &ws_half::Supply::Server(id.clone()), out),
        None => ws_half::Led::Nowhere,
    };
    out.push(Effect::Save);
    match back_to_setup(ws, id.as_deref()) {
        OpenedFrom::Setup => {}
        OpenedFrom::App => {
            if let (Some(id), None, ws_half::Led::Nowhere) = (id, ws.flows.shown(), led) {
                ws.show_server(&id, ServerTab::State);
            }
        }
    }
}

/// The person left the flow for good (Cancel). The key stays for the next one: it may be at a vendor already.
pub(crate) fn left(ws: &mut Ws, out: &mut Vec<Effect>) {
    ended(ws);
    ws.errand = None;
    let _from = back_to_setup(ws, None); // drop: the page under the flow is shown again in both cases
    start(ws, "azworkspace-vmp-busy-key", Job::Leave { dir: ws.dir.clone() }, out);
}

/// Enter in a text of the flow.
pub(crate) fn enter(_field: VmField) -> Act {
    Act::Vm(VmAct::Add)
}

/// Enter in the password of a server: the page of the flow that asks for it.
pub(crate) fn enter_password(ws: &Ws) -> Option<Act> {
    if ws.flows.shown() != Some(Flow::Server) || ws.sheet != Sheet::None {
        return None;
    }
    match ws.vm.step {
        Step::Address(_) => Some(Act::Vm(VmAct::Add)),
        Step::Look(_) => Some(Act::Vm(VmAct::LogIn)),
        Step::List(_) | Step::Make(_) | Step::Tasks(_) => None,
    }
}

/// The timer reads the servers of an earlier version and the key that waits, once after a sign-in: both need the key store, so this
/// waits until the person has opened it. A sample run never does it by itself.
pub(crate) fn due(ws: &Ws) -> Option<VmAct> {
    let waits = ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || !ws.services.keys_ready();
    (!waits && !ws.vm.loaded).then_some(VmAct::Load)
}

/// The time between two DNS lookups for the names of deleted servers, in seconds.
const NAMES_EVERY: u64 = 4 * 60 * 60;

/// Whether it is time to ask DNS again for the names of deleted servers.
pub(crate) fn names_due(ws: &Ws, now: u64) -> bool {
    ws.services.sample_dns.is_none() && ws.running == 0 && !ws.onboarding_open && !ws.workspace.leftovers.is_empty() && now.saturating_sub(ws.vm.names_at) >= NAMES_EVERY
}

/// One line for each name that still points to a deleted server. Its button opens the domain, where the DNS record can be deleted.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let still = ws.workspace.leftovers.iter().filter(|left| left.seen == Seen::StillThere);
    still
        .map(|left| Line {
            id: format!("leftover:{}:{}", left.name, left.address),
            level: Level::Fail,
            source: left.zone.clone().unwrap_or_else(|| left.name.clone()),
            words: left.words(),
            fix: None,
            place: left.zone.clone().map_or(ws_lines::Place::Alerts, ws_lines::Place::Domain),
        })
        .collect()
}

// ---- the answers ----

/// The servers of the list are what the page shows. One that cannot be read is said, and what was shown stays.
fn keep_list(ws: &mut Ws, file: Result<VmJournalFile, Words>) {
    match file {
        Ok(file) => ws.vm.made = file.intents,
        Err(words) => ws.notice = Some(words),
    }
}

/// What became of the tokens that an earlier version kept to order servers: what was taken out of the key store is said, once and in
/// the log, and so is a token that is still there.
fn say_swept(ws: &mut Ws, sweep: Sweep) {
    let (mut removed, mut stays) = (Vec::new(), None);
    match sweep {
        Sweep::Looked(swept) => {
            for (provider, one) in swept {
                match one {
                    Swept::Removed => removed.push(provider.display().to_string()),
                    Swept::NotRemoved(words) => stays = Some(words),
                    Swept::Absent | Swept::InUse => {}
                }
            }
        }
        Sweep::ListUnreadable => stays = Some(Words::new("azworkspace-vmp-tokens-kept")),
    }
    if !removed.is_empty() {
        let words = Words::new("azworkspace-vmp-token-removed").arg("providers", removed.join(", "));
        ws.log(azul_appkit::update::unix_now(), words.clone());
        ws.notice = Some(words);
    }
    // a token that is still there is the line that needs the person
    if let Some(words) = stays {
        ws.notice = Some(words);
    }
}

/// A flow that was open when the program ended goes on: the note names its place. One that the person has begun since is left alone.
fn go_on(ws: &mut Ws, pending: Pending) {
    if ws.vm.key != KeyState::NotMade || ws.vm.step != Step::default() {
        return;
    }
    if let Some(place) = Place::of(&pending.at) {
        ws.vm.role = role_of(pending.role);
        ws.vm.key = KeyState::Ready(Box::new(pending));
        ws.vm.step = Step::after_list(place);
        ws.flows.begin(Flow::Server);
    }
}

/// The key of the flow goes into the list of the keys. Answers whether that is new.
fn note(ws: &mut Ws, pending: &Pending) -> bool {
    crate::ws_sshkeys::note_key(ws, &pending.key, Name::ForNow(String::new())) == Listed::New
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Looked { file, pending, sweep } => {
            say_swept(ws, sweep);
            keep_list(ws, file);
            match pending {
                Ok(Some(pending)) => {
                    // the app may have ended between the making of the key and the save of the list
                    next.save |= note(ws, &pending);
                    go_on(ws, pending);
                }
                Ok(None) => {}
                Err(words) => ws.notice = Some(words),
            }
            // somebody signed in again, and the question about the code went with the sign-out
            next.jobs.extend(look_again(ws));
        }
        Answer::Key(Ok(pending)) => {
            // the flow was left meanwhile: the note must not bring it back
            if !ws.flows.is_begun(Flow::Server) {
                next.jobs.push(job(Job::Leave { dir: ws.dir.clone() }));
            }
            // in the list from now on, whether a server gets it or not
            next.save |= note(ws, &pending);
            // a server that was added meanwhile has the key already
            if !matches!(ws.vm.step, Step::Look(_) | Step::Tasks(_)) {
                ws.vm.key = KeyState::Ready(Box::new(pending));
            }
        }
        Answer::Key(Err(words)) => {
            ws.notice = Some(words.clone());
            ws.vm.key = KeyState::Failed(words);
        }
        Answer::Ended { seq, deletion, file, sweep } => {
            keep_list(ws, file);
            // first the token, then what the delete came to: that is the line that stays at the top
            if deletion == Deletion::Deleted {
                say_swept(ws, sweep);
            }
            crate::ws_vm_delete::ended(ws, seq, deletion, &mut next);
        }
        Answer::Names(looked) => {
            let before = ws.workspace.leftovers.clone();
            ws.workspace.note_leftovers(&looked);
            next.save |= ws.workspace.leftovers != before;
        }
        Answer::NotNoted(words) => ws.notice = Some(words),
        Answer::Noted => {}
    }
    next
}

#[cfg(test)]
#[path = "ws_vm_picker_test.rs"]
mod tests;
