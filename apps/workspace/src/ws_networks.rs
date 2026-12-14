//! The networks of servers: the machines of the pages (azproxy) that serve the same sites, and the
//! machines of the runners (azci) that build together. What the window holds of them while it runs,
//! and what its buttons do.
//!
//! The model is the core crate's (`networks`): this file only decides who acts, what is open and
//! what a form holds, and it calls the model's commands. A refusal of the model is words; they go
//! to the notice and the sheet shows them. A command that worked asks for a save, and for a
//! network of pages it also asks the machines to match (`ws_deploy::sync_job`).
//!
//! While there is one network of a kind the screens do not show the word: the first server that
//! gets its program joins `main` (`ws_programs`), and that is all a person needs. From the second
//! network on, the section has a tab for them, built like the groups of the people sections: the
//! list of networks beside the open one, a bottom sheet on a phone.

use azworkspace_core::{
    admin_model::Id,
    networks::NetworkKind,
    pages::PagesCtx,
    words::Words,
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::WsJob,
    ws_nav::{Section, View},
};

/// What lies over the page for a network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NetworkSheet {
    /// One network (a phone shows it as a sheet, a desktop beside the list).
    Network { id: String },
    /// The form that makes a network.
    New { kind: NetworkKind },
    /// The servers that could join, and the ones that need their program first.
    AddServer { id: String },
    /// The question before a server leaves a network.
    RemoveServer { id: String, server: String },
}

/// What the buttons of the networks do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NetworksAct {
    Open(String),
    /// Opens a sheet with its form empty.
    Sheet(NetworkSheet),
    /// A sheet is left: a phone goes back to the network it was opened from.
    Back(Option<String>),
    /// "Create" of the form that makes a network.
    Create(NetworkKind),
    /// A server joins a network or leaves it.
    Member { id: String, server: String, on: bool },
    /// A page is served by a network or not any more.
    PageNetwork { page: String, network: String, on: bool },
    /// Enter in the field of the form.
    Enter,
}

/// What the networks have open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NetworksUi {
    /// The network the tab shows.
    pub(crate) open: Option<String>,
}

/// The kind of network a section is about, when it is about one.
pub(crate) fn kind_of(section: Section) -> Option<NetworkKind> {
    match section {
        Section::Pages => Some(NetworkKind::Pages),
        Section::Runners => Some(NetworkKind::Runners),
        _ => None,
    }
}

impl Ws {
    /// The tabs of the open section: its own, and the networks from the second one of its kind.
    pub(crate) fn views(&self) -> Vec<View> {
        let mut views = self.section.views().to_vec();
        if kind_of(self.section).is_some_and(|kind| self.workspace.networks_shown(kind)) {
            views.push(View::Networks);
        }
        views
    }
}

/// The network the tab shows: the one chosen if it is still there and of the kind, else the first of the kind.
pub(crate) fn open_network(ws: &Ws, kind: NetworkKind) -> Option<Id> {
    let chosen = ws.networks_ui.open.clone().filter(|id| ws.workspace.network(id).is_some_and(|n| n.kind == kind));
    chosen.or_else(|| ws.workspace.networks_of_kind(kind).first().map(|n| n.id.clone()))
}

/// The network a sheet was opened from: only a phone's sheet of a network leads on to other sheets, and the sheet that is
/// done goes back to it.
fn behind(ws: &Ws) -> Option<String> {
    match &ws.sheet {
        Sheet::Networks(NetworkSheet::AddServer { id } | NetworkSheet::RemoveServer { id, .. }) if ws.phone => Some(id.clone()),
        _ => None,
    }
}

/// Goes to the networks of a kind: their tab when it is shown, else the tab of the machines where the card says how to make one.
pub(crate) fn open_networks(ws: &mut Ws, kind: NetworkKind) {
    let (section, fallback) = match kind {
        NetworkKind::Pages => (Section::Pages, View::PagesVms),
        NetworkKind::Runners => (Section::Runners, View::Runners),
    };
    ws.open_section(section);
    let views = ws.views();
    ws.tab = views.iter().position(|v| *v == View::Networks).or_else(|| views.iter().position(|v| *v == fallback)).unwrap_or(0);
}

/// The job that makes the machines of a network of pages match the model; none for a network of runners (the program has no verb for it).
pub(crate) fn sync_job(ws: &Ws, id: &str) -> Option<WsJob> {
    crate::ws_deploy::sync_job(ws, id)
}

/// Where the window goes after a sheet is done: a phone back to the network, a desktop to the page.
fn back_to(ws: &mut Ws, network: Option<&str>) {
    ws.sheet = match (ws.phone, network) {
        (true, Some(id)) => Sheet::Networks(NetworkSheet::Network { id: id.to_string() }),
        _ => Sheet::None,
    };
}

/// Opens a sheet with its form empty.
fn open_sheet(ws: &mut Ws, sheet: NetworkSheet) {
    if !ws.may_change_pages() {
        ws.notice = Some(Words::new("azworkspace-networks-not-allowed"));
        return;
    }
    ws.drafts.network_name.clear();
    ws.field = Field::None;
    ws.notice = None;
    ws.sheet = Sheet::Networks(sheet);
}

/// The name a sheet of the networks has: for the state op.
pub(crate) fn name(sheet: &NetworkSheet) -> &'static str {
    match sheet {
        NetworkSheet::Network { .. } => "network",
        NetworkSheet::New { .. } => "network-new",
        NetworkSheet::AddServer { .. } => "network-add-server",
        NetworkSheet::RemoveServer { .. } => "network-remove-server",
    }
}

/// What the buttons of the networks do.
pub(crate) fn reduce(ws: &mut Ws, act: NetworksAct, out: &mut Vec<Effect>) {
    let actor = ws.actor();
    let today = ws.today();
    match act {
        NetworksAct::Open(id) => {
            ws.networks_ui.open = Some(id.clone());
            if ws.phone {
                ws.sheet = Sheet::Networks(NetworkSheet::Network { id });
            }
        }
        NetworksAct::Sheet(sheet) => open_sheet(ws, sheet),
        NetworksAct::Back(network) => back_to(ws, network.as_deref()),
        NetworksAct::Enter => {
            if let Sheet::Networks(NetworkSheet::New { kind }) = ws.sheet.clone() {
                create(ws, &actor, today, kind, out);
            }
        }
        NetworksAct::Create(kind) => create(ws, &actor, today, kind, out),
        NetworksAct::Member { id, server, on } => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            let result = ws.workspace.set_network_member(&c, &id, &server, on);
            match result {
                Ok(_) => {
                    ws.notice = None;
                    out.push(Effect::Save);
                    if let Some(job) = sync_job(ws, &id) {
                        work(ws, "azworkspace-busy-network", job, out);
                    }
                    let behind = behind(ws);
                    back_to(ws, behind.as_deref());
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        NetworksAct::PageNetwork { page, network, on } => {
            let c = PagesCtx { actor: &actor, today, limits: &ws.limits };
            // the command that takes the site off the servers of the network, for the sentence that says they keep serving it
            let unserve = if on { None } else { ws.workspace.plan_page_unserve(&c, &page, &network).ok().map(|site| site.remove_command()) };
            let result = ws.workspace.set_page_network(&c, &page, &network, on);
            match result {
                Ok(()) => {
                    out.push(Effect::Save);
                    ws.notice = Some(match unserve {
                        Some(command) => Words::new("azworkspace-pages-network-removed").arg("command", command),
                        None => Words::new("azworkspace-pages-network-added"),
                    });
                }
                Err(words) => ws.notice = Some(words),
            }
        }
    }
}

/// "Create" of the form: the network is made, the machines are asked to match, and it is the one that is open.
fn create(ws: &mut Ws, actor: &str, today: u32, kind: NetworkKind, out: &mut Vec<Effect>) {
    let typed = ws.drafts.network_name.clone();
    let c = PagesCtx { actor, today, limits: &ws.limits };
    match ws.workspace.add_network(&c, &typed, kind) {
        Ok(added) => {
            ws.notice = None;
            ws.drafts.network_name.clear();
            ws.networks_ui.open = Some(added.id.clone());
            out.push(Effect::Save);
            if let Some(job) = sync_job(ws, &added.id) {
                work(ws, "azworkspace-busy-network", job, out);
            }
            ws.sheet = if ws.phone { Sheet::Networks(NetworkSheet::Network { id: added.id }) } else { Sheet::None };
        }
        Err(words) => ws.notice = Some(words),
    }
}

#[cfg(test)]
#[path = "ws_networks_test.rs"]
mod ws_networks_test;
