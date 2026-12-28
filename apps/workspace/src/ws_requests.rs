//! The requests of the people who send a page to the admin: what the screen holds, and what its buttons do.
//!
//! The list is what the last look at the shared drive found ([`crate::ws_requests_work`]). A request is opened as a sheet, "What this page
//! asks for": the page is copied and checked first, and the sheet shows nothing of a page that did not hold. Approve needs the code of a
//! sender that this computer does not know; a refusal needs a reason. The work goes to a worker, the answer comes back through [`apply`].

use azlin_page_approval::{
    admin::MAX_REASON,
    ledger::{Standing, Who},
    request::{SignedRequest, MAX_NAME},
};
use azlin_mesh::heard::Stand;
use azworkspace_core::{
    access::{plan::wanted, Cause, Place, Ref, RefKind, Work as AccessWork},
    admin_model::Workspace,
    networks::NetworkKind,
    pages::{PageMode, PagesCtx},
    pages_net::version_number,
    words::Words,
};

use crate::{
    screen::{self, Facts},
    ws_requests_work::{Answer, Did, Item, Me, OutSender, Say, Seen, Served, Shown, Waiting, Work, ELSEWHERE},
};

/// How often the folder is looked at by itself.
const LOOK_EVERY_SECS: u64 = 60;

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RequestSheet {
    /// "What this page asks for".
    Review,
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RequestsAct {
    Take,
    Stop,
    Look,
    /// The timer's look.
    LookAgain,
    /// Opens the request at this place of the list.
    Open(usize),
    Close,
    /// Later versions that ask for nothing new may follow.
    Later(bool),
    /// The code of the sender was compared.
    Compared(bool),
    /// The page is approved although its sender is out.
    Despite(bool),
    /// Every row of a long list is shown.
    ShowAll,
    Approve,
    /// Refuse was pressed: the reason is asked. `false`: back.
    AskReason(bool),
    Refuse,
    /// Puts the approved page at this place of the waiting ones on the servers.
    Place(usize),
    /// Later versions of the page at this place of the following ones ask again.
    AskAgain(usize),
}

/// The texts that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestField {
    Folder,
    Name,
    Reason,
}

/// The drafts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestDrafts {
    pub(crate) folder: String,
    pub(crate) name: String,
    pub(crate) reason: String,
}

impl RequestDrafts {
    #[cfg(test)]
    pub(crate) fn get(&self, field: RequestField) -> &str {
        match field {
            RequestField::Folder => &self.folder,
            RequestField::Name => &self.name,
            RequestField::Reason => &self.reason,
        }
    }

    pub(crate) fn set(&mut self, field: RequestField, text: &str) {
        let (slot, max) = match field {
            RequestField::Folder => (&mut self.folder, 1024),
            RequestField::Name => (&mut self.name, MAX_NAME),
            RequestField::Reason => (&mut self.reason, MAX_REASON),
        };
        *slot = text.chars().take(max).collect();
    }
}

/// How the check of the open page stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    Running,
    /// The page did not hold: nothing of it is shown.
    Failed(Words),
    Ready(Box<Shown>),
}

/// The request that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Opened {
    pub(crate) signed: SignedRequest,
    pub(crate) who: Who,
    pub(crate) check: Check,
    pub(crate) later: bool,
    pub(crate) compared: bool,
    /// Said once more for a sender who is out.
    pub(crate) despite: bool,
    pub(crate) asks_reason: bool,
    /// Every row is shown. A list that is cut has to be opened before the page can be approved.
    pub(crate) all: bool,
    /// The answer is on its way.
    pub(crate) busy: bool,
}

impl Opened {
    /// Whether the person was removed, may not send pages any more, or lost the device with the key.
    pub(crate) fn is_out(&self) -> bool {
        matches!(self.who, Who::Out { .. })
    }

    /// Why the page cannot be approved now, as a key of the resources; `None` when it can.
    pub(crate) fn why_not(&self) -> Option<&'static str> {
        match &self.check {
            _ if self.busy => Some("azworkspace-busy"),
            Check::Running => Some("azworkspace-requests-checking"),
            Check::Failed(_) => Some("azworkspace-requests-not-checked"),
            Check::Ready(_) if !matches!(self.who, Who::Known(_)) && !self.compared => Some("azworkspace-requests-err-compare"),
            Check::Ready(_) if self.is_out() && !self.despite => Some("azworkspace-requests-err-out"),
            Check::Ready(shown) if !self.all && crate::ws_requests_ui::is_cut(shown) => Some("azworkspace-requests-err-more"),
            Check::Ready(_) => None,
        }
    }
}

/// What the screen holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestsUi {
    pub(crate) drafts: RequestDrafts,
    /// `None` before the first look, and while no requests are taken.
    pub(crate) me: Option<Me>,
    pub(crate) items: Vec<Item>,
    pub(crate) waiting: Vec<Waiting>,
    pub(crate) following: Vec<Waiting>,
    pub(crate) unreadable: usize,
    pub(crate) more: bool,
    pub(crate) looked_at: u64,
    pub(crate) busy: bool,
    pub(crate) open: Option<Opened>,
    /// Why the last look did not work.
    pub(crate) trouble: Option<Words>,
}

impl RequestsUi {
    /// The requests that wait for the admin.
    pub(crate) fn open_count(&self) -> usize {
        self.items.iter().filter(|item| item.standing == Standing::Open).count()
    }
}

/// What only this screen asks of its host.
#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, work: Work, by_timer: bool },
    /// The servers hold something else now: look at them.
    LookAtServers,
}

pub(crate) type Cmd = screen::Cmd<RequestSheet, Out>;

/// Which networks serve each site of the workspace, and its live version.
pub(crate) fn served(model: &Workspace) -> Vec<Served> {
    model
        .pages
        .list
        .iter()
        .filter(|page| page.mode == PageMode::Proxy && !page.address.is_empty())
        .map(|page| Served {
            host: page.address.clone(),
            networks: model.networks_of_page(page).into_iter().filter(|network| !network.members.is_empty()).map(|network| network.name.clone()).collect(),
            live: page.live.as_deref().and_then(version_number),
        })
        .collect()
}

/// The senders who are out: the person is not in the lists any more or lost the right to send pages, the key was on a device that is lost,
/// or its access is being taken away right now. It counts at once, before any server heard of it.
pub(crate) fn senders_out(model: &Workspace, today: u32) -> Vec<OutSender> {
    let book = &model.access;
    let here = |person: &str| wanted(model, book, person, &Place::Pages, today);
    let mut out: Vec<OutSender> = Vec::new();
    let mut add = |item: &Ref, name: &str, lost: bool| {
        if item.kind == RefKind::PageSender && !out.iter().any(|one| one.key == item.id) {
            let name = if name.is_empty() { item.label.clone() } else { name.to_string() };
            out.push(OutSender { key: item.id.clone(), name, lost });
        }
    };
    for job in book.open_jobs() {
        for step in job.open() {
            if let AccessWork::Take { place: Place::Pages, items, .. } | AccessWork::Look { place: Place::Pages, items } = &step.work {
                items.iter().for_each(|item| add(item, &job.name, matches!(job.cause, Cause::Device(_))));
            }
        }
    }
    book.gone.iter().filter(|gone| gone.place == Place::Pages && (gone.lost || !here(&gone.person))).for_each(|gone| add(&gone.item, &gone.name, gone.lost));
    book.holdings.iter().filter(|held| held.place == Place::Pages && !here(&held.person)).for_each(|held| add(&held.item, "", false));
    out
}

/// The network a new site goes to: the only one with servers.
pub(crate) fn only_network(model: &Workspace) -> Option<String> {
    let networks: Vec<_> = model.networks_of_kind(NetworkKind::Pages).into_iter().filter(|network| !network.members.is_empty()).collect();
    match networks.as_slice() {
        [one] => Some(one.name.clone()),
        _ => None,
    }
}

/// The look that runs by itself: once when the screen is on show, then once a minute.
pub(crate) fn due(st: &RequestsUi, model: &Workspace, f: &Facts<'_>) -> Option<RequestsAct> {
    if !f.calm || st.busy || st.open.as_ref().is_some_and(|open| open.busy) || !f.may_manage_servers(model) {
        return None;
    }
    let first = st.looked_at == 0;
    let again = st.me.is_some() && f.now.saturating_sub(st.looked_at) >= LOOK_EVERY_SECS;
    ((first && f.shown) || again).then_some(RequestsAct::LookAgain)
}

fn job(st: &mut RequestsUi, busy: &'static str, work: Work, cmds: &mut Vec<Cmd>) {
    st.busy = true;
    cmds.push(Cmd::Out(Out::Job { busy, work, by_timer: false }));
}

/// What the buttons do.
pub(crate) fn update(st: &mut RequestsUi, model: &Workspace, f: &Facts<'_>, act: RequestsAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    if !f.may_manage_servers(model) && !matches!(act, RequestsAct::Close) {
        cmds.push(Cmd::Notice(Some(Words::new("azworkspace-pages-not-allowed"))));
        return cmds;
    }
    match act {
        RequestsAct::Take => {
            let work = Work::Take { folder: st.drafts.folder.clone(), name: st.drafts.name.clone() };
            job(st, "azworkspace-busy-requests", work, &mut cmds);
        }
        RequestsAct::Stop => job(st, "azworkspace-busy-requests", Work::Stop, &mut cmds),
        RequestsAct::Look => job(st, "azworkspace-busy-requests", Work::Look, &mut cmds),
        RequestsAct::LookAgain => {
            st.busy = true;
            st.looked_at = f.now;
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-requests", work: Work::Look, by_timer: true }));
        }
        RequestsAct::Open(at) => {
            let Some(item) = st.items.get(at).filter(|item| item.standing == Standing::Open) else { return cmds };
            st.drafts.reason.clear();
            st.open = Some(Opened { signed: item.signed.clone(), who: item.who.clone(), check: Check::Running, later: false, compared: false, despite: false, asks_reason: false, all: false, busy: false });
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Open(RequestSheet::Review));
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-requests-read", work: Work::Read { signed: Box::new(item.signed.clone()) }, by_timer: false }));
        }
        RequestsAct::Close => cmds.push(Cmd::Close),
        RequestsAct::Later(on) => {
            if let Some(open) = &mut st.open {
                open.later = on;
            }
        }
        RequestsAct::Compared(on) => {
            if let Some(open) = &mut st.open {
                open.compared = on;
            }
        }
        RequestsAct::Despite(on) => {
            if let Some(open) = &mut st.open {
                open.despite = on;
            }
        }
        RequestsAct::ShowAll => {
            if let Some(open) = &mut st.open {
                open.all = true;
            }
        }
        RequestsAct::AskReason(on) => {
            if let Some(open) = &mut st.open {
                open.asks_reason = on;
            }
        }
        RequestsAct::Approve => {
            let Some(open) = &mut st.open else { return cmds };
            if let Some(why) = open.why_not() {
                cmds.push(Cmd::Notice(Some(Words::new(why))));
                return cmds;
            }
            open.busy = true;
            let say = Say::Approve { later: open.later && !open.is_out(), compared: open.compared, despite: open.despite };
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-requests-approve", work: Work::Answer { signed: Box::new(open.signed.clone()), say }, by_timer: false }));
        }
        RequestsAct::Refuse => {
            let Some(open) = &mut st.open else { return cmds };
            if open.busy {
                return cmds;
            }
            if azlin_page_approval::plain(&st.drafts.reason, MAX_REASON).is_empty() {
                cmds.push(Cmd::Notice(Some(Words::new("azworkspace-requests-err-reason"))));
                return cmds;
            }
            open.busy = true;
            let say = Say::Refuse { reason: st.drafts.reason.clone() };
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-requests-refuse", work: Work::Answer { signed: Box::new(open.signed.clone()), say }, by_timer: false }));
        }
        RequestsAct::Place(at) => {
            if let Some(waiting) = st.waiting.get(at) {
                let work = Work::Place { build: waiting.build.clone() };
                job(st, "azworkspace-busy-requests-approve", work, &mut cmds);
            }
        }
        RequestsAct::AskAgain(at) => {
            if let Some(following) = st.following.get(at) {
                let work = Work::AskAgain { build: following.build.clone() };
                job(st, "azworkspace-busy-requests-approve", work, &mut cmds);
            }
        }
    }
    cmds
}

fn seen(st: &mut RequestsUi, f: &Facts<'_>, found: Seen, cmds: &mut Vec<Cmd>) {
    if let Some(me) = &found.me {
        st.drafts.folder.clone_from(&me.folder);
        st.drafts.name.clone_from(&me.name);
    }
    for (host, version) in &found.followed {
        let words = Words::new("azworkspace-requests-followed").arg("host", host).arg("version", version);
        cmds.push(Cmd::Log(f.now, words.clone()));
        cmds.push(Cmd::Notice(Some(words)));
    }
    if !found.followed.is_empty() {
        cmds.push(Cmd::Out(Out::LookAtServers));
    }
    st.me = found.me;
    st.items = found.items;
    st.waiting = found.waiting;
    st.following = found.following;
    st.unreadable = found.unreadable;
    st.more = found.more;
    st.trouble = None;
}

/// The page of an approved request is in the list of the pages, with its address and its networks.
fn note_page(model: &mut Workspace, f: &Facts<'_>, did: &Did, cmds: &mut Vec<Cmd>) {
    if model.pages.list.iter().any(|page| did.hosts.contains(&page.address)) {
        return;
    }
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let file = format!("{}.sdt", did.host);
    // two pages may have one name: the host is a name that no other page has
    let added = model.add_page(&c, &did.site, &file, PageMode::Proxy).or_else(|_| model.add_page(&c, &did.host, &file, PageMode::Proxy));
    let Ok(added) = added else { return };
    let _ = model.set_page_address(&c, &added.id, &did.host);
    if let Some(id) = did.network.as_ref().and_then(|name| model.networks_of_kind(NetworkKind::Pages).into_iter().find(|network| network.name == *name).map(|network| network.id.clone())) {
        let _ = model.set_page_network(&c, &added.id, &id, true);
    }
    cmds.push(Cmd::Save);
}

/// Whose key it is, noted for the day the person leaves: the one person with the name under which the key was compared. With none or two of
/// that name it stays with nobody, and People asks whose it is.
fn note_sender(model: &mut Workspace, key: &str, name: &str) -> bool {
    let folded = |name: &str| name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let mut same = model.people.iter().filter(|person| folded(&person.name) == folded(name)).map(|person| person.id.clone());
    let (Some(person), None) = (same.next(), same.next()) else { return false };
    let before = model.access.holdings.len();
    model.access.hold(&Place::Pages, Ref::new(RefKind::PageSender, key, name), &person);
    model.access.holdings.len() != before
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut RequestsUi, model: &mut Workspace, f: &Facts<'_>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match answer {
        Answer::Seen(result) => {
            st.busy = false;
            st.looked_at = f.now;
            match result {
                Ok(found) => seen(st, f, *found, &mut cmds),
                Err(words) => {
                    // another computer answers now: what this one shows is not how things stand
                    if words.key == ELSEWHERE {
                        (st.me, st.items, st.waiting, st.following) = (None, Vec::new(), Vec::new(), Vec::new());
                    }
                    st.trouble = Some(words);
                }
            }
        }
        Answer::Read { id, result } => {
            if let Some(open) = st.open.as_mut().filter(|open| open.signed.request.id == id) {
                open.check = match result {
                    Ok(shown) => Check::Ready(shown),
                    Err(words) => Check::Failed(words),
                };
            }
        }
        Answer::Did { id, result } => {
            st.busy = false;
            if let Some(open) = &mut st.open {
                open.busy = false;
            }
            match result {
                Ok(did) => {
                    let mine = id.is_some() && st.open.as_ref().map(|open| open.signed.request.id) == id;
                    if mine {
                        st.open = None;
                        cmds.push(Cmd::Close);
                    }
                    if did.sender.as_ref().is_some_and(|(key, name)| note_sender(model, key, name)) {
                        cmds.push(Cmd::Save);
                    }
                    if did.approved {
                        note_page(model, f, &did, &mut cmds);
                        cmds.push(Cmd::Out(Out::LookAtServers));
                    }
                    let words = said(&did);
                    cmds.push(Cmd::Log(f.now, words.clone()));
                    cmds.push(Cmd::Notice(Some(did.trouble.clone().unwrap_or(words))));
                    // the list is read again: the request is answered
                    st.busy = true;
                    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-requests", work: Work::Look, by_timer: true }));
                }
                Err(words) => {
                    cmds.push(Cmd::Notice(Some(words)));
                    // an approved page may have changed here although a server did not answer
                    if id.is_none() {
                        st.busy = true;
                        cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-requests", work: Work::Look, by_timer: true }));
                    }
                }
            }
        }
    }
    cmds
}

/// What an answer did, in words.
pub(crate) fn said(did: &Did) -> Words {
    let key = match (did.approved, &did.delivery, did.unsaid) {
        _ if did.ended => "azworkspace-requests-did-ask-again",
        (_, _, true) => "azworkspace-requests-did-unsaid",
        (false, _, _) => "azworkspace-requests-did-refuse",
        (true, None, _) => "azworkspace-requests-did-no-server",
        (true, Some(delivery), _) => match delivery.stand() {
            Stand::NobodyAsked => "azworkspace-requests-did-no-server",
            Stand::Everybody(_) => "azworkspace-requests-did-approve",
            Stand::Some { missed, unsure, .. } | Stand::Nobody { missed, unsure } => match (missed.is_empty(), unsure.is_empty()) {
                (_, true) => "azworkspace-requests-did-missed",
                (true, false) => "azworkspace-requests-did-unsure",
                (false, false) => "azworkspace-requests-did-missed-and-unsure",
            },
        },
    };
    let (missed, unsure) = did.delivery.as_ref().map(|delivery| (delivery.missed().join(", "), delivery.unsure().join(", "))).unwrap_or_default();
    Words::new(key).arg("host", &did.host).arg("version", did.version).arg("missed", missed).arg("unsure", unsure)
}

/// A sheet was closed, by whatever way.
pub(crate) fn closed(st: &mut RequestsUi) {
    if st.open.as_ref().is_some_and(|open| !open.busy) {
        st.open = None;
        st.drafts.reason.clear();
    }
}

#[cfg(test)]
#[path = "ws_requests_test.rs"]
mod ws_requests_test;
