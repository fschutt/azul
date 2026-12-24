//! "Get server": the person needs a server and orders one on the page of a vendor. This file is the state of the flow and what its
//! buttons do; the pages are `ws_vm_page`, the sheets are `ws_vm_sheets`, the work that waits is `ws_vm_jobs`, and the vendors are the
//! core crate's (`azworkspace_core::vm`).
//!
//! **What the buttons never do.** No button orders anything. "Open Hetzner" opens a page of the vendor in the browser, and only an
//! address of the table is ever opened. The person orders there, comes back with the address of the server, and it is added as a server
//! that was typed by hand: its host key is shown and confirmed, and it is looked at.
//!
//! The flow has three steps in the frame of every flow (`ws_flow`): the vendor, the server (what to choose there and the key to paste),
//! the address. The app makes the key when a vendor is opened. The key waits in a note beside the workspace, so the flow goes on after
//! a restart, and a key that was pasted once is still the right one.
//!
//! An earlier version ordered servers itself. The page still lists those and can end them (`ws_vm_delete`).

use azworkspace_core::{
    admin_model::{Action, NewServer, ServerRole},
    ssh_keys::KeyRef,
    vm::{
        address::{parse_server_address, SSH_PORT},
        lights::{Direction, Role},
        list::Sort,
        ordered::{Deletion, ShownDelete, VmIntent, VmJournalFile},
        token::Swept,
        vendors::{self, PageLanguage, Vendor},
    },
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_flow::Flow,
    ws_jobs::{Next, WsJob},
    ws_nav::{Section, View},
    ws_vm_jobs::{Answer, Env, Job, Pending, Sweep},
};

/// Where the flow is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Step {
    /// The list of the vendors.
    #[default]
    Vendor,
    /// What to choose on the page of the vendor, and the key to paste there.
    Server(&'static Vendor),
    /// The address of the server the person made there.
    Address(&'static Vendor),
    /// The list again, after a vendor was opened: the flow can go on with it.
    Again(&'static Vendor),
}

/// The key of the next server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Key {
    #[default]
    NotMade,
    /// A worker makes it.
    Making,
    Ready(Box<Pending>),
    Failed(Words),
}

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VmSheet {
    /// What the (?) of a light says: the row of the vendor (its id in the table of the networks).
    Light { entry: &'static str, direction: Direction },
    /// What ending the server of an order means, before it is done ([`crate::ws_vm_delete`]).
    End { seq: u64 },
}

/// What the buttons of "Get server" do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VmAct {
    /// The servers of an earlier version and the key that waits are read (the timer, once a run).
    Load,
    /// The flow is shown, and begun when it was not.
    Start,
    /// What the server is for.
    Role(Role),
    /// What the list is sorted by.
    SortBy(Sort),
    /// The page of the vendor with this id opens in the browser, and the flow goes on with it.
    Open(&'static str),
    /// The next step, with what was made so far.
    Next,
    /// One step back. What was typed stays.
    Back,
    /// The server with the typed address is added.
    Add,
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
    /// The server of the workspace is shown.
    OpenServer(String),
}

/// What the flow holds while the window runs. Nothing of it is saved but the note about the key.
#[derive(Clone, Debug, Default)]
pub(crate) struct VmUi {
    pub(crate) role: Role,
    pub(crate) step: Step,
    pub(crate) sort: Sort,
    pub(crate) key: Key,
    /// The servers an earlier version ordered, oldest first.
    pub(crate) made: Vec<VmIntent>,
    /// The order whose server is being deleted.
    pub(crate) ending: Option<u64>,
    /// The order whose server only the person can end: the app cannot ask the provider, or the provider does not know the server.
    pub(crate) by_hand: Option<u64>,
    /// The servers and the key were read since somebody signed in.
    pub(crate) loaded: bool,
    /// The server the flow added last, until it was looked at once.
    pub(crate) fresh: Option<String>,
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

/// The same the other way round; a role that no light is about is that of a mail server.
const fn role_of(role: ServerRole) -> Role {
    match role {
        ServerRole::Pages => Role::Pages,
        ServerRole::Runner => Role::Runner,
        _ => Role::Mail,
    }
}

/// The language of the pages that open: German for a German window, English for every other.
pub(crate) fn page_language() -> PageLanguage {
    if azul_appkit::l10n::locale().starts_with("de") { PageLanguage::German } else { PageLanguage::English }
}

/// The server of the workspace that is the one of `intent`, if it was added.
pub(crate) fn server_of<'a>(ws: &'a Ws, intent: &VmIntent) -> Option<&'a azworkspace_core::admin_model::Server> {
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

/// Whether leaving the flow loses something: only an address is typed in it.
pub(crate) fn has_input(ws: &Ws) -> bool {
    !ws.drafts.vm_address.trim().is_empty()
}

fn env(ws: &Ws) -> Env {
    Env { http: ws.services.http.clone(), vm: ws.services.vm.clone(), keyring: ws.services.keyring.clone(), dir: ws.dir.clone(), home: ws.home.clone() }
}

/// Starts `job` on a worker; `words` is the line that says what it is doing.
fn start(ws: &mut Ws, words: &str, job: Job, out: &mut Vec<Effect>) {
    work(ws, words, WsJob::Vm(Box::new(job)), out);
}

/// The same job as a follow-up of an answer.
fn follow_up(job: Job) -> WsJob {
    WsJob::Vm(Box::new(job))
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

/// What the buttons of "Get server" do.
pub(crate) fn reduce(ws: &mut Ws, act: VmAct, out: &mut Vec<Effect>) {
    match act {
        VmAct::Load => {
            ws.vm.loaded = true;
            start(ws, "azworkspace-vmp-busy-look", Job::Look { env: env(ws) }, out);
        }
        VmAct::Start => ws.flows.open(Flow::Server),
        VmAct::Role(role) => ws.vm.role = role,
        VmAct::SortBy(sort) => ws.vm.sort = sort,
        VmAct::Open(id) => open_vendor(ws, id, out),
        VmAct::Next => match ws.vm.step {
            Step::Again(vendor) => {
                ws.vm.step = Step::Server(vendor);
                // the server may be for something else now, and the note says what for
                make_key(ws, vendor, out);
            }
            Step::Server(vendor) => ws.vm.step = Step::Address(vendor),
            Step::Vendor | Step::Address(_) => {}
        },
        VmAct::Back => match ws.vm.step {
            Step::Address(vendor) => ws.vm.step = Step::Server(vendor),
            Step::Server(vendor) => ws.vm.step = Step::Again(vendor),
            Step::Vendor | Step::Again(_) => {}
        },
        VmAct::Add => add_typed(ws, out),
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
        VmAct::OpenServer(id) => show_server(ws, id),
    }
}

/// The page of the server `id` of the workspace.
fn show_server(ws: &mut Ws, id: String) {
    ws.open_section(Section::Servers);
    ws.server_open = Some(id);
}

/// The page of a vendor opens in the person's own browser. What must hold for the server to be added later is asked first: nobody
/// pays for a server that has no place here.
fn open_vendor(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    let Some(vendor) = vendors::vendor(id) else { return };
    if let Some(words) = refused(ws).or_else(|| no_room(ws)) {
        ws.notice = Some(words);
        return;
    }
    ws.notice = None;
    ws.vm.step = Step::Server(vendor);
    ws.flows.open(Flow::Server);
    out.push(Effect::OpenUrl(vendor.page(page_language()).to_string()));
    make_key(ws, vendor, out);
}

/// The key of the server is made, or the one that waits is taken. One that is on the page already stays there meanwhile: it is the same.
fn make_key(ws: &mut Ws, vendor: &'static Vendor, out: &mut Vec<Effect>) {
    if !matches!(ws.vm.key, Key::Ready(_)) {
        ws.vm.key = Key::Making;
    }
    let job = Job::Key { env: env(ws), role: server_role(ws.vm.role), vendor: vendor.id };
    start(ws, "azworkspace-vmp-busy-key", job, out);
}

/// A name for a server at `vendor` that no other server has.
fn free_name(ws: &Ws, vendor: &Vendor) -> String {
    let taken = |name: &str| ws.workspace.servers.iter().any(|server| server.name == name);
    if !taken(vendor.name) {
        return vendor.name.to_string();
    }
    (2..=ws.limits.servers + 2).map(|n| format!("{} {n}", vendor.name)).find(|name| !taken(name)).unwrap_or_else(|| vendor.name.to_string())
}

/// The typed address: the server is added with the key made for it, and the flow is done.
fn add_typed(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Step::Address(vendor) = ws.vm.step else { return };
    let text = ws.drafts.vm_address.clone();
    if text.trim().is_empty() {
        ws.notice = Some(Words::new("azworkspace-vmp-address-empty"));
        return;
    }
    let key = match &ws.vm.key {
        Key::Ready(pending) => pending.key.clone(),
        Key::Making => {
            ws.notice = Some(Words::new("azworkspace-vendor-key-wait"));
            return;
        }
        Key::NotMade => {
            ws.notice = Some(Words::new("azworkspace-vmp-no-key"));
            return;
        }
        Key::Failed(words) => {
            ws.notice = Some(words.clone());
            return;
        }
    };
    let address = match parse_server_address(&text, &ws.limits) {
        Ok(address) => address.to_string(),
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    let name = free_name(ws, vendor);
    match add_server(ws, &name, &address, key) {
        Ok(jobs) => {
            out.push(Effect::Save);
            for job in jobs {
                work(ws, "azworkspace-busy-server", job, out);
            }
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// Puts the server among the servers of the workspace. The jobs are the ones a server typed by hand starts: the key it shows is read,
/// and the person confirms it.
///
/// # Errors
///
/// The words that say why it cannot be added.
fn add_server(ws: &mut Ws, name: &str, host: &str, key: KeyRef) -> Result<Vec<WsJob>, Words> {
    let role = server_role(ws.vm.role);
    let new = NewServer { name: name.to_string(), host: host.to_string(), port: SSH_PORT, user: "root".to_string(), roles: vec![role] };
    let added = ws.workspace.add_server(new, &ws.limits)?;
    let Some(entry) = ws.workspace.server_mut(&added.id) else { return Err(Words::new("azworkspace-vmp-no-key")) };
    entry.key = Some(key);
    let (host, port) = (entry.host.clone(), entry.port);
    let scan = WsJob::ScanHostKey { server: added.id.clone(), host, port, known_hosts: ws.known_hosts(), services: ws.services.clone() };
    ws.vm.key = Key::NotMade;
    ws.vm.fresh = Some(added.id.clone());
    ended(ws);
    show_server(ws, added.id);
    ws.notice = Some(Words::new("azworkspace-vmp-server-added").arg("name", name));
    Ok(vec![scan, follow_up(Job::ForgetKey { dir: ws.dir.clone() })])
}

/// The flow is over: nothing of it is left on the page.
fn ended(ws: &mut Ws) {
    ws.vm.step = Step::Vendor;
    ws.drafts.vm_address.clear();
    ws.flows.end(Flow::Server);
}

/// The person left the flow for good (Cancel). The key stays for the next one: it may be at a vendor already.
pub(crate) fn left(ws: &mut Ws, out: &mut Vec<Effect>) {
    ended(ws);
    if ws.section == Section::Servers && ws.view() == View::Order && ws.flows.shown().is_none() {
        ws.open_section(Section::Servers);
    }
    start(ws, "azworkspace-vmp-busy-key", Job::Leave { dir: ws.dir.clone() }, out);
}

/// The first look at the server that the flow added is through. A server that does not take the key was made without it, as every
/// server of a vendor that sends a password: the app asks for that password, signs in with it once and puts the key there.
pub(crate) fn looked_at(ws: &mut Ws, server: &str, takes_key: TakesKey) {
    if ws.vm.fresh.as_deref() != Some(server) {
        return;
    }
    ws.vm.fresh = None;
    match takes_key {
        TakesKey::No if ws.sheet == Sheet::None => crate::ws_actions::ask_password_once(ws, server),
        TakesKey::No | TakesKey::Yes | TakesKey::NotReached => {}
    }
}

/// What the first look at a server says about its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TakesKey {
    Yes,
    /// It answered and refused the key.
    No,
    /// It did not answer, or something else is wrong.
    NotReached,
}

/// The timer reads the servers of an earlier version and the key that waits, once after a sign-in: both need the key store, so this
/// waits until the person has opened it. A sample run never does it by itself.
pub(crate) fn due(ws: &Ws) -> Option<VmAct> {
    let waits = ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || !ws.services.keys_ready();
    (!waits && !ws.vm.loaded).then_some(VmAct::Load)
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
    if let Some(words) = stays {
        ws.notice = Some(words);
    }
    if !removed.is_empty() {
        let words = Words::new("azworkspace-vmp-token-removed").arg("providers", removed.join(", "));
        ws.log(azul_appkit::update::unix_now(), words.clone());
        ws.notice = Some(words);
    }
}

/// A flow that was open when the program ended goes on: the note names its vendor. One that the person has begun since is left alone.
fn go_on(ws: &mut Ws, pending: Pending) {
    if ws.vm.key != Key::NotMade || ws.vm.step != Step::Vendor {
        return;
    }
    let vendor = pending.vendor.as_deref().and_then(vendors::vendor);
    let role = role_of(pending.role);
    if let Some(vendor) = vendor {
        ws.vm.key = Key::Ready(Box::new(pending));
        ws.vm.role = role;
        ws.vm.step = Step::Server(vendor);
        ws.flows.begin(Flow::Server);
    }
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Looked { file, pending, sweep } => {
            say_swept(ws, sweep);
            keep_list(ws, file);
            if let Some(pending) = pending {
                go_on(ws, pending);
            }
        }
        Answer::Key(Ok(pending)) => {
            // the flow was left meanwhile: the note must not bring it back
            if !ws.flows.is_begun(Flow::Server) {
                next.jobs.push(follow_up(Job::Leave { dir: ws.dir.clone() }));
            }
            ws.vm.key = Key::Ready(Box::new(pending));
        }
        Answer::Key(Err(words)) => {
            ws.notice = Some(words.clone());
            ws.vm.key = Key::Failed(words);
        }
        Answer::Ended { seq, deletion, file, sweep } => {
            keep_list(ws, file);
            let gone = deletion == Deletion::Deleted;
            crate::ws_vm_delete::ended(ws, seq, deletion, &mut next);
            // what the delete came to is the more important line
            if gone {
                say_swept(ws, sweep);
            }
        }
        Answer::Noted => {}
    }
    next
}

#[cfg(test)]
#[path = "ws_vm_picker_test.rs"]
mod tests;
