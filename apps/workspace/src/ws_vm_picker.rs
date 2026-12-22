//! "Get a server": the user has a domain and no server, and orders one at a hosting company with
//! their own account. This file is the state of the page and what its buttons do; the page is
//! `ws_vm_page`, the sheets are `ws_vm_sheets`, the work that waits for the outside world is
//! `ws_vm_jobs`, and the rules of the order are the core crate's (`azworkspace_core::vm`).
//!
//! **What the buttons never do.** A button never sends the call that makes a server. The one
//! press that can is "Order for ... a month" on the confirmation sheet: the sheet shows the
//! provider, the place, the size, the system, the price, the currency and the period, the press
//! hands back what was shown, and the worker makes the confirmation from it. While an order is
//! sent, waiting or not known, no other order can be made. A lost answer is looked at by the name
//! of the server and is never ordered again. The caps of the spending are the order engine's.
//!
//! The app takes no payment: the hosting company charges the user's own account. The token is
//! the user's own and is kept in the key store only.

use azworkspace_core::{
    admin_model::{Action, NewServer, ServerRole},
    ssh_keys::KeyRef,
    stalwart_plan::{Release, Secret, Spec},
    vm::{
        guided::{self, parse_server_address},
        lights::{Direction, Role},
        model::{ImageWish, Offer, OfferKey, ProviderId},
        order::{Followed, Looked, Order, OrderSettings, Placed, Shown, ShownDelete, VmIntent, VmJournalFile, SSH_PORT},
        picker::{Sort, Wish, EUROPE},
        stock::{WatchEvent, Watcher, Wants, MIN_INTERVAL_SECS},
    },
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{Next, WsJob},
    ws_nav::{Section, View},
    ws_vm_jobs::{self, Answer, Env, Job, Keep, Opened, Pending},
};

/// Where the page is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The providers, each with its two lights.
    List,
    /// The offers of one provider.
    Offers(ProviderId),
    /// The token of one provider is asked for.
    Token(ProviderId),
    /// BuyVM: the order page opens in the browser and the address is pasted back.
    Guided,
}

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VmSheet {
    /// What the (?) of a light says: the row of the provider (its id in the table of the facts).
    Light { entry: &'static str, direction: Direction },
    /// The confirmation of the order that is shown (`VmUi::confirm`).
    Confirm,
    /// What ending the server of an order means, before it is done ([`crate::ws_vm_delete`]).
    End { seq: u64 },
}

/// What the buttons of "Get a server" do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VmAct {
    /// The tab was opened: the journal is read and the open orders are looked at.
    Load,
    /// What the server is for.
    Role(Role),
    /// A provider of the list: its offers, its token, or the guided page.
    Provider(ProviderId),
    /// Back to the list of the providers.
    Back,
    /// The offers of the open provider are read again.
    Reload,
    HideOutOfStock(bool),
    SortBy(Sort),
    /// Only the places in Europe.
    Europe(bool),
    /// The token typed is checked and kept.
    TokenSave,
    TokenForget(ProviderId),
    /// An offer was chosen: the confirmation opens.
    Choose(OfferKey),
    /// The button of the confirmation, with what the sheet showed.
    Order(Shown),
    /// The confirmation or the (?) is left.
    Cancel,
    /// The (?) of a light of the provider with this id in the table of the facts.
    Light { entry: &'static str, direction: Direction },
    /// The user looked at the account and there is no server: the order is closed.
    Dismiss(u64),
    /// Opens the sheet that ends the server of an order.
    AskEnd(u64),
    /// The button of that sheet, with what it showed.
    End(ShownDelete),
    /// The provider knew no such server, and the person looked: it is gone there.
    Gone(u64),
    /// The server that was made is added to the servers and its key is asked for.
    SetUp(u64),
    /// The server of the workspace is shown.
    OpenServer(String),
    /// The place of BuyVM.
    Region(String),
    /// The order page of one plan opens in the browser.
    OpenShop(u32),
    /// The address of the server from BuyVM was pasted.
    Paste,
    /// Azlin looks at the order page of BuyVM, politely, while this tab is open.
    Watch(bool),
    /// One look at the order page (the timer).
    WatchTick,
}

/// What the page holds while the window runs. Nothing of it is saved but what the order engine
/// saves in its journal.
#[derive(Clone, Debug)]
pub(crate) struct VmUi {
    pub(crate) role: Role,
    pub(crate) step: Step,
    /// The offers read so far, of every provider that was opened.
    pub(crate) offers: Vec<Offer>,
    pub(crate) read: Vec<ProviderId>,
    pub(crate) wish: Wish,
    /// The offer the user chose, while the key is made and the sheet opens.
    pub(crate) choice: Option<OfferKey>,
    /// The order the confirmation shows.
    pub(crate) confirm: Option<Order>,
    /// The key made for the server, and what the server is for.
    pub(crate) key: Option<Pending>,
    /// The orders of the journal, oldest first.
    pub(crate) made: Vec<VmIntent>,
    /// The call that makes the server is on its way.
    pub(crate) sending: bool,
    /// The order the worker waits for.
    pub(crate) following: Option<u64>,
    /// The order whose server is being deleted.
    pub(crate) ending: Option<u64>,
    /// The order whose server its provider did not know with the token that is kept.
    pub(crate) not_known: Option<u64>,
    /// What the last look at an order said.
    pub(crate) said: Option<Words>,
    /// The journal was read since the tab was opened.
    pub(crate) loaded: bool,
    pub(crate) settings: OrderSettings,
    /// A token the key store would not keep, held for this run.
    pub(crate) session: Option<(ProviderId, Secret)>,
    /// The place of BuyVM the page shows.
    pub(crate) region: String,
    pub(crate) watcher: Option<Watcher>,
    pub(crate) watching: bool,
    /// When the order page was asked last (seconds since 1970; 0: never).
    pub(crate) last_look: i64,
    pub(crate) watch_said: Option<Words>,
}

impl Default for VmUi {
    fn default() -> VmUi {
        VmUi {
            role: Role::Mail,
            step: Step::List,
            offers: Vec::new(),
            read: Vec::new(),
            wish: Wish::default(),
            choice: None,
            confirm: None,
            key: None,
            made: Vec::new(),
            sending: false,
            following: None,
            ending: None,
            not_known: None,
            said: None,
            loaded: false,
            settings: OrderSettings::default(),
            session: None,
            region: guided::BUYVM_REGIONS[0].id.to_string(),
            watcher: None,
            watching: false,
            last_look: 0,
            watch_said: None,
        }
    }
}

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &VmSheet) -> &'static str {
    match sheet {
        VmSheet::Light { .. } => "order-light",
        VmSheet::Confirm => "order-confirm",
        VmSheet::End { .. } => "order-end",
    }
}

/// What a server is for, as the workspace has it.
pub(crate) fn server_role(role: Role) -> ServerRole {
    match role {
        Role::Mail => ServerRole::Mail,
        Role::Pages => ServerRole::Pages,
        Role::Runner => ServerRole::Runner,
    }
}

/// The order that is sent, waiting or not known, if there is one in the journal.
pub(crate) fn open_order(ws: &Ws) -> Option<&VmIntent> {
    ws.vm.made.iter().find(|intent| intent.state.open())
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

/// The tab is opened: the journal is read again.
pub(crate) fn opened(ws: &mut Ws) {
    ws.vm.loaded = false;
}

fn env(ws: &Ws) -> Env {
    Env {
        http: ws.services.http.clone(),
        reach: ws.services.reach.clone(),
        vm: ws.services.vm.clone(),
        keyring: ws.services.keyring.clone(),
        dir: ws.dir.clone(),
        settings: ws.vm.settings.clone(),
        session: ws.vm.session.clone(),
    }
}

/// Starts `job` on a worker; `words` is the line that says what it is doing.
fn start(ws: &mut Ws, words: &str, job: Job, out: &mut Vec<Effect>) {
    work(ws, words, WsJob::Vm(Box::new(job)), out);
}

/// The same job as a follow-up of an answer.
fn follow_up(job: Job) -> WsJob {
    WsJob::Vm(Box::new(job))
}

/// Why this person may not order, when they may not. Somebody who is not in the workspace yet is
/// the first owner.
fn refused(ws: &Ws) -> Option<Words> {
    match ws.actor_role() {
        Some(role) if !role.allows(Action::ManageServers) => Some(Words::new("azworkspace-vmp-not-allowed")),
        _ => None,
    }
}

/// The same for ending a server.
fn may_end(ws: &Ws) -> Option<Words> {
    refused(ws).map(|_| Words::new("azworkspace-vmp-end-not-allowed"))
}

/// The words that say an order is open, when it is.
fn open_words(ws: &Ws) -> Option<Words> {
    if let Some(intent) = open_order(ws) {
        return Some(Words::new("azworkspace-vm-order-open").arg("name", &intent.name).arg("provider", intent.provider.display()));
    }
    (ws.vm.sending || ws.vm.following.is_some()).then(|| Words::new("azworkspace-vmp-order-sending"))
}

/// What the buttons of "Get a server" do.
pub(crate) fn reduce(ws: &mut Ws, act: VmAct, out: &mut Vec<Effect>) {
    match act {
        VmAct::Load => look(ws, out),
        VmAct::Role(role) => ws.vm.role = role,
        VmAct::Provider(provider) => open_provider(ws, provider, out),
        VmAct::Back => {
            ws.vm.step = Step::List;
            ws.notice = None;
        }
        VmAct::Reload => {
            if let Step::Offers(provider) = ws.vm.step.clone() {
                start(ws, "azworkspace-vmp-busy-open", Job::Open { env: env(ws), provider }, out);
            }
        }
        VmAct::HideOutOfStock(on) => ws.vm.wish.hide_out_of_stock = on,
        VmAct::SortBy(sort) => ws.vm.wish.sort = sort,
        VmAct::Europe(on) => ws.vm.wish.countries = if on { EUROPE.iter().map(|c| (*c).to_string()).collect() } else { Vec::new() },
        VmAct::TokenSave => token_save(ws, out),
        VmAct::TokenForget(provider) => start(ws, "azworkspace-vmp-busy-forget", Job::Forget { env: env(ws), provider }, out),
        VmAct::Choose(key) => choose(ws, key, out),
        VmAct::Order(shown) => order(ws, shown, out),
        VmAct::Cancel => {
            ws.sheet = Sheet::None;
            ws.vm.confirm = None;
            ws.vm.choice = None;
        }
        VmAct::Light { entry, direction } => ws.sheet = Sheet::Vm(VmSheet::Light { entry, direction }),
        VmAct::Dismiss(seq) => start(ws, "azworkspace-vmp-busy-look", Job::Dismiss { env: env(ws), seq }, out),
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
        VmAct::SetUp(seq) => set_up(ws, seq, out),
        VmAct::OpenServer(id) => {
            ws.section = Section::Servers;
            ws.tab = 0;
            ws.sheet = Sheet::None;
            ws.server_open = Some(id);
        }
        VmAct::Region(id) => region(ws, &id),
        VmAct::OpenShop(pid) => open_shop(ws, pid, out),
        VmAct::Paste => paste_address(ws, out),
        VmAct::Watch(on) => watch(ws, on),
        VmAct::WatchTick => watch_tick(ws, out),
    }
}

/// Reads the journal and looks, by name, at the orders that may or may not have gone through.
fn look(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.vm.loaded = true;
    start(ws, "azworkspace-vmp-busy-look", Job::Look { env: env(ws) }, out);
}

fn open_provider(ws: &mut Ws, provider: ProviderId, out: &mut Vec<Effect>) {
    ws.notice = None;
    if provider == ProviderId::BuyVm {
        ws.vm.step = Step::Guided;
        if ws.vm.key.is_none() {
            let job = Job::Key { env: env(ws), role: server_role(ws.vm.role), label: "buyvm-server".to_string() };
            start(ws, "azworkspace-vmp-busy-key", job, out);
        }
        return;
    }
    ws.vm.step = Step::Offers(provider);
    if !ws.vm.read.contains(&provider) {
        start(ws, "azworkspace-vmp-busy-open", Job::Open { env: env(ws), provider }, out);
    }
}

/// The pasted token is checked, kept in the key store, and the offers are read with it. The text
/// leaves the draft at once.
fn token_save(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Step::Token(provider) = ws.vm.step.clone() else { return };
    match ws_vm_jobs::typed_token(&ws.drafts.vm_token) {
        Ok(token) => {
            ws.drafts.vm_token.clear();
            ws.notice = None;
            start(ws, "azworkspace-vmp-busy-token", Job::Token { env: env(ws), provider, token }, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// An offer was chosen: what must hold before money can be asked for is checked, the key of the
/// server is made, and then the confirmation opens.
fn choose(ws: &mut Ws, key: OfferKey, out: &mut Vec<Effect>) {
    if let Some(words) = refused(ws) {
        ws.notice = Some(words);
        return;
    }
    if let Some(words) = open_words(ws) {
        ws.notice = Some(words);
        return;
    }
    // a server that cannot be added after it was paid for must not be ordered
    if ws.workspace.servers.len() >= ws.limits.servers {
        ws.notice = Some(Words::new("azworkspace-limit-servers").arg("max", ws.limits.servers));
        return;
    }
    let role = server_role(ws.vm.role);
    if role == ServerRole::Runner {
        if let Err(words) = ws.workspace.can_add_runner(&ws.limits) {
            ws.notice = Some(words);
            return;
        }
    }
    ws.notice = None;
    ws.vm.choice = Some(key.clone());
    if ws.vm.key.as_ref().is_some_and(|pending| pending.role == role) {
        open_confirm(ws);
    } else {
        let job = Job::Key { env: env(ws), role, label: format!("{}-server", key.provider.as_str()) };
        start(ws, "azworkspace-vmp-busy-key", job, out);
    }
}

/// The confirmation sheet opens for the offer that was chosen, with the numbers of the offer as
/// the provider listed them.
fn open_confirm(ws: &mut Ws) {
    let Some(choice) = ws.vm.choice.clone() else { return };
    let Some(offer) = ws.vm.offers.iter().find(|offer| offer.key() == choice).cloned() else {
        ws.vm.choice = None;
        ws.notice = Some(Words::new("azworkspace-vmp-offer-gone"));
        return;
    };
    match Order::from_offer(&offer, ImageWish::Debian12, &ws.vm.settings) {
        Ok(order) => {
            ws.vm.confirm = Some(order);
            ws.sheet = Sheet::Vm(VmSheet::Confirm);
        }
        Err(words) => {
            ws.vm.choice = None;
            ws.notice = Some(words);
        }
    }
}

/// The button of the confirmation sheet. Nothing is sent unless the sheet is open, an order is on
/// it, nobody else's order is open, and what was on the screen is what the order says.
fn order(ws: &mut Ws, shown: Shown, out: &mut Vec<Effect>) {
    if !matches!(ws.sheet, Sheet::Vm(VmSheet::Confirm)) {
        return;
    }
    let Some(order) = ws.vm.confirm.clone() else { return };
    if let Some(words) = refused(ws).or_else(|| open_words(ws)) {
        ws.notice = Some(words);
        return;
    }
    if shown != order.shown() {
        ws.notice = Some(Words::new("azworkspace-vm-confirm-mismatch").arg("provider", order.offer().provider.display()));
        return;
    }
    let Some(public_key) = ws.vm.key.as_ref().and_then(|pending| pending.key.public_line.clone()) else {
        ws.notice = Some(Words::new("azworkspace-vmp-no-key"));
        return;
    };
    // from here on there is no second press: the sheet is gone and the order is sent
    ws.vm.sending = true;
    ws.vm.confirm = None;
    ws.vm.choice = None;
    ws.vm.said = None;
    ws.notice = None;
    ws.sheet = Sheet::None;
    let job = Job::Place { env: env(ws), order: Box::new(order), shown, public_key };
    start(ws, "azworkspace-vmp-busy-order", job, out);
}

/// The jobs that put a server of an order, or an address pasted, among the servers of the
/// workspace with the key made for it. They are the ones a hand-added server starts: the key the
/// server shows is read and the user confirms it. `None` (with the words in the notice) when the
/// server cannot be added. A server whose order carried a host key (`host_key`, the public line)
/// has to show that key and is not asked about; the first session then replaces it.
fn add_server(ws: &mut Ws, name: &str, host: &str, role: ServerRole, key: KeyRef, host_key: Option<String>, order: Option<u64>) -> Option<Vec<WsJob>> {
    let new = NewServer { name: name.to_string(), host: host.to_string(), port: SSH_PORT, user: "root".to_string(), roles: vec![role] };
    match ws.workspace.add_server(new, &ws.limits) {
        Ok(added) => {
            let known_hosts = ws.known_hosts();
            let services = ws.services.clone();
            let entry = ws.workspace.server_mut(&added.id)?;
            entry.key = Some(key);
            entry.host_key_from_order = host_key.is_some();
            entry.order = order;
            let (host, port) = (entry.host.clone(), entry.port);
            ws.server_open = Some(added.id.clone());
            if role == ServerRole::Runner {
                ws.runners_ui.runner = Some(added.id.clone());
            }
            ws.notice = Some(Words::new("azworkspace-vmp-server-added").arg("name", name));
            ws.vm.key = None;
            let first = match host_key {
                Some(expected) => WsJob::FirstContact { server: added.id, host, port, known_hosts, expected, services },
                None => WsJob::ScanHostKey { server: added.id, host, port, known_hosts, services },
            };
            Some(vec![first, follow_up(Job::ForgetKey { dir: ws.dir.clone() })])
        }
        Err(words) => {
            ws.notice = Some(words);
            None
        }
    }
}

/// The server of the order `seq` is added to the servers of the workspace.
fn set_up(ws: &mut Ws, seq: u64, out: &mut Vec<Effect>) {
    let Some(intent) = ws.vm.made.iter().find(|intent| intent.seq == seq).cloned() else { return };
    let Some(address) = intent.ipv4.clone() else {
        ws.notice = Some(Words::new("azworkspace-vmp-no-address"));
        return;
    };
    let Some(pending) = ws.vm.key.clone() else {
        ws.notice = Some(Words::new("azworkspace-vmp-no-key"));
        return;
    };
    if let Some(jobs) = add_server(ws, &intent.name, &address, pending.role, pending.key, intent.host_key.clone(), Some(seq)) {
        out.push(Effect::Save);
        for job in jobs {
            work(ws, "azworkspace-busy-server", job, out);
        }
    }
}

fn region(ws: &mut Ws, id: &str) {
    if guided::region(id).is_none() {
        return;
    }
    ws.vm.region = id.to_string();
    if ws.vm.watcher.is_some() {
        ws.vm.watcher = Some(new_watcher(ws));
    }
}

fn new_watcher(ws: &Ws) -> Watcher {
    Watcher::new(&[ws.vm.region.as_str()], Wants::default(), MIN_INTERVAL_SECS, ws.limits.clone())
}

/// The order page of one plan of the shop opens in the user's own browser. Only a plan of the
/// table of the app is opened, never an address from anywhere else.
fn open_shop(ws: &mut Ws, pid: u32, out: &mut Vec<Effect>) {
    if !guided::BUYVM_PLANS.iter().any(|plan| plan.pid == pid) {
        ws.notice = Some(Words::new("azworkspace-vmp-plan-unknown"));
        return;
    }
    ws.notice = None;
    out.push(Effect::OpenUrl(guided::order_url(pid)));
}

/// The address pasted back from the order of BuyVM: the server is added with the key made for it.
fn paste_address(ws: &mut Ws, out: &mut Vec<Effect>) {
    let text = ws.drafts.vm_address.clone();
    if text.trim().is_empty() {
        ws.notice = Some(Words::new("azworkspace-vmp-address-empty"));
        return;
    }
    let Some(pending) = ws.vm.key.clone() else {
        ws.notice = Some(Words::new("azworkspace-vmp-no-key"));
        return;
    };
    let address = match parse_server_address(&text, &ws.limits) {
        Ok(address) => address,
        Err(words) => {
            ws.notice = Some(words);
            return;
        }
    };
    let city = guided::region(&ws.vm.region).map_or("", |region| region.city);
    let name = format!("BuyVM {city}").trim().to_string();
    if let Some(jobs) = add_server(ws, &name, &address.to_string(), server_role(ws.vm.role), pending.key, None, None) {
        ws.drafts.vm_address.clear();
        out.push(Effect::Save);
        for job in jobs {
            work(ws, "azworkspace-busy-server", job, out);
        }
    }
}

fn watch(ws: &mut Ws, on: bool) {
    if on && ws.vm.watcher.is_none() {
        ws.vm.watcher = Some(new_watcher(ws));
    }
    ws.vm.watching = on;
}

fn watch_tick(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(watcher) = ws.vm.watcher.clone() else { return };
    start(ws, "azworkspace-vmp-busy-watch", Job::Watch { env: env(ws), watcher: Box::new(watcher) }, out);
}

/// The tab asks for work when it needs it: the journal is read when the tab is opened, and the
/// order page of BuyVM is looked at, politely, while the user watches the stock. A sample run
/// never does either by itself.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<VmAct> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open {
        return None;
    }
    // The journal's look reads the provider's token: it waits for the person.
    if !ws.services.keys_ready() {
        return None;
    }
    if ws.section != Section::Servers || ws.view() != View::Order {
        return None;
    }
    if !ws.vm.loaded {
        return Some(VmAct::Load);
    }
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    let waited = now.saturating_sub(ws.vm.last_look) >= i64::try_from(MIN_INTERVAL_SECS).unwrap_or(i64::MAX);
    (ws.vm.watching && ws.vm.step == Step::Guided && ws.vm.watcher.is_some() && waited).then_some(VmAct::WatchTick)
}

// ---- the answers ----

/// The orders of the journal are what the page lists.
fn keep_journal(ws: &mut Ws, file: VmJournalFile) {
    ws.vm.made = file.intents;
}

/// The offers of one provider replace the ones read before.
fn keep_offers(ws: &mut Ws, provider: ProviderId, list: Vec<Offer>) {
    ws.vm.offers.retain(|offer| offer.provider != provider);
    ws.vm.offers.extend(list);
    if !ws.vm.read.contains(&provider) {
        ws.vm.read.push(provider);
    }
}

/// The name of the mail server of the domain the workspace is for, when there is a domain: the
/// provider sets the reverse name of the new address to it.
fn mail_host(ws: &Ws, role: ServerRole) -> Option<String> {
    if role != ServerRole::Mail {
        return None;
    }
    let onboarding = ws.workspace.onboarding.domain.trim();
    let domain = if onboarding.is_empty() { ws.workspace.domains.first().map(|d| d.name.clone())? } else { onboarding.to_string() };
    Spec::new(&domain, Release::default(), &ws.limits).ok().map(|spec| spec.mail_host)
}

/// Puts an answer into the state.
#[allow(clippy::too_many_lines)] // one match: an answer, its effect
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Opened { provider, result } => match result {
            Ok(Opened::NeedToken) => {
                ws.drafts.vm_token.clear();
                ws.vm.step = Step::Token(provider);
            }
            Ok(Opened::Offers(list)) => {
                keep_offers(ws, provider, list);
                ws.vm.step = Step::Offers(provider);
            }
            Err(words) => {
                ws.vm.step = if words.key == "azworkspace-vm-err-token" { Step::Token(provider) } else { Step::List };
                ws.notice = Some(words);
            }
        },
        Answer::Token { provider, result, keep } => {
            let kept = matches!(keep, Keep::Kept);
            if let Keep::NotKept(words, secret) = keep {
                ws.vm.session = Some((provider, secret));
                ws.notice = Some(words);
            }
            match result {
                Ok(list) => {
                    keep_offers(ws, provider, list);
                    ws.vm.step = Step::Offers(provider);
                    if kept {
                        ws.notice = None;
                    }
                }
                Err(words) => {
                    ws.vm.step = Step::Token(provider);
                    ws.notice = Some(words);
                }
            }
        }
        Answer::Forgotten { provider, result } => {
            if ws.vm.session.as_ref().is_some_and(|(id, _)| *id == provider) {
                ws.vm.session = None;
            }
            match result {
                Ok(()) => {
                    ws.vm.step = Step::Token(provider);
                    ws.notice = Some(Words::new("azworkspace-vmp-token-forgotten").arg("provider", provider.display()));
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        Answer::Key(result) => match result {
            Ok(pending) => {
                ws.vm.key = Some(pending);
                if ws.vm.choice.is_some() {
                    open_confirm(ws);
                }
            }
            Err(words) => {
                ws.vm.choice = None;
                ws.notice = Some(words);
            }
        },
        Answer::Placed { provider, placed, file } => {
            ws.vm.sending = false;
            if let Some(file) = file {
                keep_journal(ws, file);
            }
            placed_answer(ws, provider, placed, &mut next);
        }
        Answer::Followed { seq, followed, file } => {
            if ws.vm.following == Some(seq) {
                ws.vm.following = None;
            }
            if let Some(file) = file {
                keep_journal(ws, file);
            }
            followed_answer(ws, seq, followed, &mut next);
        }
        Answer::Looked { file, looked, pending } => {
            ws.vm.loaded = true;
            if ws.vm.key.is_none() {
                ws.vm.key = pending;
            }
            match file {
                Ok(file) => keep_journal(ws, file),
                Err(words) => ws.notice = Some(words),
            }
            for (intent, found) in looked {
                match found {
                    Looked::Found(_) => {
                        if ws.vm.following.is_none() {
                            ws.vm.following = Some(intent.seq);
                            let mail = mail_host(ws, ws.vm.key.as_ref().map_or_else(|| server_role(ws.vm.role), |pending| pending.role));
                            next.jobs.push(follow_up(Job::Follow { env: env(ws), seq: intent.seq, mail_host: mail }));
                        }
                    }
                    Looked::DoNotKnow(words) | Looked::Unreachable(words) => ws.vm.said = Some(words),
                }
            }
        }
        Answer::Dismissed { result, file } => {
            if let Some(file) = file {
                keep_journal(ws, file);
            }
            match result {
                Ok(true) => {
                    ws.vm.said = None;
                    ws.notice = Some(Words::new("azworkspace-vmp-dismissed"));
                }
                Ok(false) => ws.notice = Some(Words::new("azworkspace-vmp-dismiss-none")),
                Err(words) => ws.notice = Some(words),
            }
        }
        Answer::Ended { seq, deletion, file } => {
            if let Some(file) = file {
                keep_journal(ws, file);
            }
            crate::ws_vm_delete::ended(ws, seq, deletion, &mut next);
        }
        Answer::Watched { watcher, events } => {
            ws.vm.last_look = ws.vm.last_look.max(watcher.status().last_look);
            ws.vm.watcher = Some(*watcher);
            for event in events {
                match event {
                    WatchEvent::InStock(found) => ws.notice = Some(found.words()),
                    WatchEvent::LayoutChanged(words) | WatchEvent::Waiting { why: words, .. } => ws.vm.watch_said = Some(words),
                    WatchEvent::Looked { .. } => ws.vm.watch_said = None,
                    WatchEvent::WentOut { .. } => {}
                }
            }
        }
        Answer::Forgot => {}
    }
    next
}

/// What the call that makes the server came to.
fn placed_answer(ws: &mut Ws, provider: ProviderId, placed: Placed, next: &mut Next) {
    match placed {
        Placed::Accepted(seq) => {
            // the provider took the order: from here on the app only looks
            ws.vm.following = Some(seq);
            let role = ws.vm.key.as_ref().map_or_else(|| server_role(ws.vm.role), |pending| pending.role);
            next.jobs.push(follow_up(Job::Follow { env: env(ws), seq, mail_host: mail_host(ws, role) }));
        }
        Placed::PriceChanged(fresh) => {
            // nothing was made: the new offer is shown and the user is asked again
            let words = Words::new("azworkspace-vmp-price-changed").arg("price", fresh.price.monthly).arg("currency", &fresh.price.currency);
            ws.vm.offers.retain(|offer| offer.key() != fresh.key());
            ws.vm.choice = Some(fresh.key());
            ws.vm.offers.push(*fresh);
            open_confirm(ws);
            if ws.vm.choice.is_some() {
                ws.notice = Some(words);
            }
        }
        Placed::NotAvailable(words) => {
            ws.notice = Some(words);
            next.jobs.push(follow_up(Job::Open { env: env(ws), provider }));
        }
        Placed::Refused(words) | Placed::Failed(words) => ws.notice = Some(words),
        Placed::Unknown(words) => {
            // the answer was lost: the server is looked for by its name, and nothing is sent again
            ws.vm.said = Some(words.clone());
            ws.notice = Some(words);
            next.jobs.push(follow_up(Job::Look { env: env(ws) }));
        }
    }
}

/// What the waiting for the server came to.
fn followed_answer(ws: &mut Ws, seq: u64, followed: Followed, next: &mut Next) {
    match followed {
        Followed::Ready { receipt: _, ssh_up } => {
            ws.vm.said = None;
            let Some(intent) = ws.vm.made.iter().find(|intent| intent.seq == seq).cloned() else { return };
            match (intent.ipv4.clone(), ws.vm.key.clone()) {
                (Some(address), Some(pending)) => {
                    if let Some(jobs) = add_server(ws, &intent.name, &address, pending.role, pending.key, intent.host_key.clone(), Some(seq)) {
                        next.save = true;
                        next.jobs.extend(jobs);
                        if !ssh_up {
                            ws.notice = Some(Words::new("azworkspace-vmp-ssh-late").arg("name", &intent.name));
                        }
                    }
                }
                (None, _) => ws.notice = Some(Words::new("azworkspace-vmp-no-address")),
                (_, None) => ws.notice = Some(Words::new("azworkspace-vmp-no-key")),
            }
        }
        // the answer of the delete says what became of it
        Followed::Ended => {}
        Followed::NeedsYou(words) | Followed::TimedOut(words) | Followed::Unreachable(words) | Followed::Gone(words) => {
            ws.vm.said = Some(words.clone());
            ws.notice = Some(words);
        }
    }
}

#[cfg(test)]
#[path = "ws_vm_picker_test.rs"]
mod tests;
