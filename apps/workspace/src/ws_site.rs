//! The state and the messages of the screens that watch one site (Monitor, Versions, Health: `ws_site_ui`), and the way to the
//! advanced part of the databases (`ws_advdb`). Every look at the servers is a job; the screens show the last answer and its age.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azworkspace_core::{
    admin_model::Workspace,
    pages::PageMode,
    secret_stores::SecretStores,
    site_day::{ServerDay, SiteDay},
    site_numbers::tally::View,
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_advdb::{AdvAct, AdvAnswer, AdvCall, AdvUi, End},
    ws_changes::{ChangesAct, ChangesUi, Scope, Seen},
    ws_nav,
    ws_numbers::{NumbersAct, NumbersUi},
    ws_outside::{OutAct, OutAnswer, OutCall, OutUi},
    ws_sign_out::Kind,
    ws_site_backend::SiteBackend,
    ws_site_keys::{self, After, KeySheet, KeysAct, KeysAnswer, KeysCall, KeysUi, Step},
};

/// The seconds after which an open screen asks again.
pub(crate) const LOOK_EVERY: u64 = 60;

/// A site that servers of a network serve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) page: String,
    pub(crate) name: String,
    pub(crate) host: String,
    /// The names of the networks that serve it. Each of them has servers of its own.
    pub(crate) networks: Vec<String>,
}

/// The sites that can be watched: the pages with an address and a network.
pub(crate) fn sites(model: &Workspace) -> Vec<Site> {
    model
        .pages
        .list
        .iter()
        .filter(|page| page.mode == PageMode::Proxy && !page.address.is_empty())
        .filter_map(|page| {
            let networks: Vec<String> = page.networks.iter().filter_map(|id| model.network(id)).map(|network| network.name.clone()).collect();
            (!networks.is_empty()).then(|| Site { page: page.id.clone(), name: page.name.clone(), host: page.address.clone(), networks })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SiteAct {
    /// Shows another site.
    Pick(String),
    /// Opens a tab of the website `page`: `view` is the page of the window that shows it.
    Open { page: String, view: ws_nav::View },
    /// Asks the servers now.
    Look,
    /// Makes every page of the site again, for a change that no server saw.
    Refresh,
    /// Something on the Visitors or the Load screen.
    Numbers(NumbersAct),
    /// Something on the Changes screen.
    Changes(ChangesAct),
    /// Something about the deploy keys, or a version that one of them uploaded.
    Keys(KeysAct),
    Adv(AdvAct),
    /// Something about what its app reaches outside: its mail server.
    Out(OutAct),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SiteUi {
    /// The address of the site that is shown; the first one when none was picked.
    pub(crate) host: Option<String>,
    pub(crate) days: BTreeMap<String, SiteDay>,
    /// When each site was asked last, answered or not: a server that is down is not asked in a loop.
    pub(crate) asked: BTreeMap<String, u64>,
    pub(crate) problem: BTreeMap<String, Words>,
    pub(crate) numbers: NumbersUi,
    pub(crate) changes: ChangesUi,
    pub(crate) keys: KeysUi,
    pub(crate) adv: AdvUi,
    pub(crate) out: OutUi,
    /// The sites whose database is being changed: one change at a time.
    pub(crate) running: BTreeSet<String>,
    /// How the last change of the database of each site ended. It stays until the next one, also when another site is open by then.
    pub(crate) told: BTreeMap<String, Words>,
}

impl SiteUi {
    /// The site that is shown.
    pub(crate) fn shown(&self, model: &Workspace) -> Option<Site> {
        let mut all = sites(model);
        let at = all.iter().position(|site| Some(&site.host) == self.host.as_ref()).unwrap_or(0);
        (at < all.len()).then(|| all.swap_remove(at))
    }

    /// Makes the advanced part the one of `host`. What was typed for another site is gone: it must not reach this one. Says whether it was another one.
    fn turn_to(&mut self, host: &str) -> bool {
        let other = self.adv.host.as_deref() != Some(host);
        if other {
            self.adv = AdvUi { open: self.adv.open, host: Some(host.to_string()), ..AdvUi::default() };
        }
        other
    }
}

/// One blocking call.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) backend: Arc<dyn SiteBackend>,
    /// The stores of secrets, for a new deploy key: the window puts them in.
    pub(crate) stores: Option<Arc<dyn SecretStores>>,
    pub(crate) site: Site,
    pub(crate) call: Call,
}

#[derive(Clone)]
pub(crate) enum Call {
    Day,
    Refresh,
    /// The numbers of the last days, this many.
    Numbers(u32),
    /// The changes of the servers: of this site, or of all.
    Changes(Scope),
    Keys(KeysCall),
    Adv(AdvCall),
    Out(OutCall),
}

impl Job {
    /// Whether a closed window would stop it in the middle.
    pub(crate) fn is_change(&self) -> bool {
        match &self.call {
            Call::Keys(call) => call.is_change(),
            Call::Out(call) => call.is_change(),
            Call::Day | Call::Refresh | Call::Numbers(_) | Call::Changes(_) | Call::Adv(_) => false,
        }
    }

    /// What it does, as far as a sign-out goes.
    pub(crate) fn kind(&self) -> Kind {
        if self.is_change() {
            Kind::Changes
        } else {
            Kind::Looks
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Day { host: String, result: Result<SiteDay, Words> },
    /// What to tell when every page is made again.
    Refresh(Words),
    Numbers { host: String, days: u32, result: Box<Result<View, Words>> },
    Changes { scope: Scope, result: Result<Seen, Words> },
    Keys { host: String, answer: Box<KeysAnswer> },
    Adv { host: String, answer: Box<AdvAnswer> },
    Out { host: String, answer: Box<OutAnswer> },
}

/// The day on the servers of all networks. A network that does not answer is a server that does not; the reason counts when none does.
fn day(backend: &dyn SiteBackend, networks: &[String], host: &str) -> Result<SiteDay, Words> {
    let mut out = SiteDay { host: host.to_string(), servers: Vec::new() };
    let mut why = None;
    for network in networks {
        match backend.day(network, host) {
            Ok(day) => {
                for server in day.servers {
                    if !out.servers.iter().any(|one| one.name == server.name) {
                        out.servers.push(server);
                    }
                }
            }
            Err(words) => {
                out.servers.push(ServerDay { name: network.clone(), ..ServerDay::default() });
                why.get_or_insert(words);
            }
        }
    }
    match why {
        Some(words) if !out.servers.iter().any(|server| server.reachable) => Err(words),
        _ => Ok(out),
    }
}

/// The numbers of the last days on the servers of all networks. A network that does not answer is named; the reason counts when none does.
fn numbers(backend: &dyn SiteBackend, networks: &[String], host: &str, days: u32) -> Result<View, Words> {
    let (mut views, mut missed, mut why) = (Vec::new(), Vec::new(), None);
    for network in networks {
        match backend.numbers(network, host, days) {
            Ok(view) => views.push(view),
            Err(words) => {
                missed.push(network.clone());
                why.get_or_insert(words);
            }
        }
    }
    // `joined` may give the view of one network as it is: the silent servers of the others are named here.
    let silent: Vec<String> = views.iter().flat_map(|view| view.missed.iter().cloned()).chain(missed).collect();
    let mut out = View::joined(&views).ok_or_else(|| why.unwrap_or_else(|| Words::new("azworkspace-pages-backend-unreachable")))?;
    for name in silent {
        if !out.missed.contains(&name) {
            out.missed.push(name);
        }
    }
    Ok(out)
}

/// The changes on the servers of all networks. A network that does not answer is named; the reason counts when none does.
fn changes(backend: &dyn SiteBackend, (networks, host): &Scope) -> Result<Seen, Words> {
    let (mut out, mut why) = (Seen::default(), None);
    for network in networks {
        match backend.changes(network, host.as_deref()) {
            Ok(seen) => {
                for log in seen.logs {
                    // A server can be in two of the networks: it has one log.
                    if !out.logs.iter().any(|have| have.server == log.server) {
                        out.logs.push(log);
                    }
                }
                out.missed.extend(seen.missed);
            }
            Err(words) => {
                out.missed.push(network.clone());
                why.get_or_insert(words);
            }
        }
    }
    let Seen { logs, missed } = &mut out;
    missed.sort();
    missed.dedup();
    missed.retain(|name| !logs.iter().any(|log| log.server == *name));
    match why {
        Some(words) if out.logs.is_empty() => Err(words),
        _ => Ok(out),
    }
}

/// Makes every page again on the servers of all networks, and says how that ended.
fn refresh(backend: &dyn SiteBackend, networks: &[String], host: &str) -> Words {
    let (mut all, mut why) = (Vec::new(), None);
    for network in networks {
        match backend.refresh(network, host) {
            Ok(said) => all.extend(said),
            Err(words) => why = why.or(Some(words)),
        }
    }
    why.or_else(|| crate::ws_advdb::missed(&all)).unwrap_or_else(|| Words::new("azworkspace-site-refreshed").arg("site", host))
}

/// Runs a call. Blocking: on a worker.
pub(crate) fn run(job: Job) -> Answer {
    let host = job.site.host.clone();
    match job.call {
        Call::Day => Answer::Day { result: day(&*job.backend, &job.site.networks, &host), host },
        Call::Refresh => Answer::Refresh(refresh(&*job.backend, &job.site.networks, &host)),
        Call::Numbers(days) => Answer::Numbers { result: Box::new(numbers(&*job.backend, &job.site.networks, &host, days)), host, days },
        Call::Changes(scope) => Answer::Changes { result: changes(&*job.backend, &scope), scope },
        // A change goes to a page with one network only (`update`), and a look asks the first one.
        Call::Keys(call) => Answer::Keys { answer: Box::new(ws_site_keys::run(&*job.backend, job.stores.as_deref(), job.site.networks.first().map_or("", String::as_str), &host, call)), host },
        Call::Adv(call) => Answer::Adv { answer: Box::new(crate::ws_advdb::run(&*job.backend, job.site.networks.first().map_or("", String::as_str), &host, call)), host },
        // The servers of all networks: the app runs on each of them.
        Call::Out(call) => Answer::Out { answer: Box::new(crate::ws_outside::run(&*job.backend, &job.site.networks, &host, call)), host },
    }
}

/// What the screens ask of the window.
#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, job: Job },
}

pub(crate) type Cmd = screen::Cmd<KeySheet, Out>;

fn ask(st: &mut SiteUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    if let Some(site) = st.shown(model) {
        st.asked.insert(site.host.clone(), f.now);
        cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-site", job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Day } }));
    }
}

/// Whether the numbers of the site that is shown are old, and nothing else is going on.
pub(crate) fn due(st: &SiteUi, model: &Workspace, f: &Facts<'_>) -> bool {
    f.calm && st.shown(model).is_some_and(|site| st.asked.get(&site.host).is_none_or(|at| f.now.saturating_sub(*at) >= LOOK_EVERY))
}

/// Whether the numbers of the last days are old, and nothing else is going on.
pub(crate) fn numbers_due(st: &SiteUi, model: &Workspace, f: &Facts<'_>) -> bool {
    f.calm && st.shown(model).is_some_and(|site| st.numbers.is_due(&site.host, f.now))
}

/// Whether what the servers said of the deploy keys is old, and nothing else is going on.
pub(crate) fn keys_due(st: &SiteUi, model: &Workspace, f: &Facts<'_>) -> bool {
    f.calm && st.shown(model).is_some_and(|site| st.keys.is_due(&site.host, f.now))
}

/// Whether the changes are old, and nothing else is going on.
pub(crate) fn changes_due(st: &SiteUi, model: &Workspace, f: &Facts<'_>) -> bool {
    f.calm && st.shown(model).is_some_and(|site| st.changes.is_due(&st.changes.scope(&site.networks, &site.host), f.now))
}

pub(crate) fn update(st: &mut SiteUi, model: &Workspace, f: &Facts<'_>, act: SiteAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        // the window goes there, and then picks the site
        SiteAct::Open { .. } => {}
        SiteAct::Pick(host) => {
            st.turn_to(&host);
            st.out.turn_to(&host);
            st.host = Some(host);
            if st.adv.open {
                return update(st, model, f, SiteAct::Adv(AdvAct::Look));
            }
            if st.out.open {
                cmds.extend(update(st, model, f, SiteAct::Out(OutAct::Look)));
            }
            // On the pages of the longer times the timer asks for what they show.
            if f.shown && due(st, model, f) {
                ask(st, model, f, &mut cmds);
            }
        }
        SiteAct::Look => ask(st, model, f, &mut cmds),
        SiteAct::Refresh if !f.may_manage_servers(model) => cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed")))),
        SiteAct::Refresh => {
            if let Some(site) = st.shown(model) {
                cmds.push(Cmd::Notice(None));
                cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-refresh", job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Refresh } }));
            }
        }
        SiteAct::Numbers(act) => {
            let Some(site) = st.shown(model) else { return cmds };
            match act {
                NumbersAct::Range(days) => st.numbers.range(days),
                NumbersAct::Apart => st.numbers.apart = !st.numbers.apart,
                // The file is shown by the window ([`crate::ws_host_site`]).
                NumbersAct::Export(_) | NumbersAct::Look => {}
            }
            let is_asked = act == NumbersAct::Look || matches!(act, NumbersAct::Range(_)) && st.numbers.is_due(&site.host, f.now);
            if is_asked {
                let days = st.numbers.ask(&site.host, f.now);
                cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-site", job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Numbers(days) } }));
            }
        }
        SiteAct::Changes(act) => {
            let Some(site) = st.shown(model) else { return cmds };
            match act {
                ChangesAct::All(all) => st.changes.choose(all),
                ChangesAct::More => st.changes.more(),
                // The file is shown by the window ([`crate::ws_host_site`]).
                ChangesAct::Export | ChangesAct::Look => {}
            }
            let scope = st.changes.scope(&site.networks, &site.host);
            if act == ChangesAct::Look || matches!(act, ChangesAct::All(_)) && st.changes.is_due(&scope, f.now) {
                st.changes.ask(&scope, f.now);
                cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-site", job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Changes(scope) } }));
            }
        }
        SiteAct::Keys(act) => {
            let Some(site) = st.shown(model) else { return cmds };
            match ws_site_keys::update(&mut st.keys, model, f, site.networks.len(), act) {
                Step::Nothing => {}
                Step::Open(sheet) => cmds.extend([Cmd::Notice(None), Cmd::Open(sheet)]),
                Step::Copy(text) => cmds.push(Cmd::CopySecret(text)),
                Step::Refused(words) => cmds.push(Cmd::Notice(Some(words))),
                Step::Call(call) => {
                    st.keys.ask(&site.host, f.now);
                    if call.is_change() {
                        cmds.push(Cmd::Notice(None));
                    }
                    cmds.push(Cmd::Out(Out::Job { busy: call.busy(), job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Keys(call) } }));
                }
            }
        }
        SiteAct::Adv(act) => {
            let Some(site) = st.shown(model) else { return cmds };
            let may = f.may_manage_servers(model);
            // The page that was open is gone or has another address: what is on the screen belongs to that one.
            let act = if st.turn_to(&site.host) && !matches!(act, AdvAct::Toggle) { AdvAct::Look } else { act };
            if act == AdvAct::SaveSettings {
                let refused = if st.running.contains(&site.host) {
                    Some("azworkspace-advdb-running")
                } else if site.networks.len() > 1 {
                    // Each network has its own proxies. One that is not told goes on with the caps of before.
                    Some("azworkspace-advdb-several-networks")
                } else {
                    None
                };
                if let Some(key) = refused {
                    return vec![Cmd::Notice(Some(Words::new(key)))];
                }
            }
            match crate::ws_advdb::update(&mut st.adv, act, may) {
                Ok(None) => cmds.push(Cmd::Notice(None)),
                Ok(Some(call)) => {
                    if matches!(call, AdvCall::Settings(_)) {
                        st.running.insert(site.host.clone());
                        st.told.remove(&site.host);
                    }
                    cmds.push(Cmd::Notice(None));
                    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-databases", job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Adv(call) } }));
                }
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
        SiteAct::Out(act) => {
            let Some(site) = st.shown(model) else { return cmds };
            // As above: what is on the screen may belong to a page that is gone.
            let act = if st.out.turn_to(&site.host) && act != OutAct::Toggle { OutAct::Look } else { act };
            match crate::ws_outside::update(&mut st.out, act, f.may_manage_servers(model)) {
                Ok(None) => cmds.push(Cmd::Notice(None)),
                Ok(Some(call)) => {
                    if !matches!(call, OutCall::Look) {
                        st.out.running.insert(site.host.clone());
                        st.out.told.remove(&site.host);
                    }
                    cmds.push(Cmd::Notice(None));
                    cmds.push(Cmd::Out(Out::Job { busy: call.busy(), job: Job { backend: f.backends.site.clone(), stores: None, site, call: Call::Out(call) } }));
                }
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
    }
    cmds
}

pub(crate) fn apply(st: &mut SiteUi, model: &Workspace, answer: Answer) -> Vec<Cmd> {
    match answer {
        Answer::Day { host, result } => {
            match result {
                Ok(day) => {
                    st.problem.remove(&host);
                    st.days.insert(host, day);
                }
                // The last numbers stay, with their age; the reason is over them.
                Err(words) => {
                    st.problem.insert(host, words);
                }
            }
            Vec::new()
        }
        Answer::Refresh(words) => vec![Cmd::Notice(Some(words))],
        Answer::Numbers { host, days, result } => {
            st.numbers.take(host, days, *result);
            Vec::new()
        }
        Answer::Changes { scope, result } => {
            st.changes.take(scope, result);
            Vec::new()
        }
        Answer::Keys { host, answer } => match ws_site_keys::apply(&mut st.keys, &host, *answer) {
            After::Nothing => Vec::new(),
            After::Stored(words) => vec![Cmd::Close, Cmd::Notice(Some(words))],
            After::Say(words) | After::Fault(words) => vec![Cmd::Notice(Some(words))],
            After::Show => vec![Cmd::Notice(None), Cmd::Open(KeySheet::Shown)],
        },
        Answer::Adv { host, answer } => {
            if answer.end != End::Looked {
                st.running.remove(&host);
                // How a change ended is never dropped: a server may have missed it.
                if let Some(tell) = &answer.tell {
                    st.told.insert(host.clone(), tell.clone());
                }
            }
            if st.shown(model).is_none_or(|site| site.host != host) || st.adv.host.as_deref() != Some(host.as_str()) {
                return if answer.end == End::Looked { Vec::new() } else { vec![Cmd::Notice(Some(Words::new("azworkspace-advdb-elsewhere").arg("site", host)))] };
            }
            vec![Cmd::Notice(crate::ws_advdb::apply(&mut st.adv, *answer))]
        }
        Answer::Out { host, answer } => match crate::ws_outside::apply(&mut st.out, &host, *answer) {
            Some(words) => vec![Cmd::Notice(Some(words))],
            None => Vec::new(),
        },
    }
}

#[cfg(test)]
#[path = "ws_site_test.rs"]
mod ws_site_test;
