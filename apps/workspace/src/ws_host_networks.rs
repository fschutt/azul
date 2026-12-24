//! The window as the host of the networks screen (`ws_networks`, `ws_networks_ui`): what it hands the screen, and what it
//! does with what the screen asks. Their page is under the servers, from the second network of a kind on.

use azul::prelude::*;
use azworkspace_core::{
    admin_model::Server,
    networks::{MemberChange, NetworkKind},
    pages::PageMode,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, Pre},
    ws_jobs::WsJob,
    ws_nav::{Section, View},
    ws_networks::{self, NetworkSheet, NetworksAct, Out},
    ws_networks_ui, Manager,
};

impl Ws {
    /// The views of the open section.
    pub(crate) fn views(&self) -> Vec<View> {
        self.views_of(self.section)
    }

    /// The views of `section`: its own, and under the servers the networks from the second one of a kind. The share links while there is
    /// a page that has one, or can be given one.
    pub(crate) fn views_of(&self, section: Section) -> Vec<View> {
        let mut views = section.views().to_vec();
        let links = PageMode::OFFERED.contains(&PageMode::Link) || self.workspace.pages.list.iter().any(|page| page.mode == PageMode::Link);
        views.retain(|view| links || *view != View::Links);
        if section == Section::Servers && NetworkKind::ALL.iter().any(|kind| self.workspace.networks_shown(*kind)) {
            views.push(View::Networks);
        }
        views
    }
}

/// The network that the page shows.
#[cfg(test)]
pub(crate) fn open_network(ws: &Ws) -> Option<azworkspace_core::admin_model::Id> {
    ws_networks::open_network(&ws.networks_ui, &ws.workspace)
}

/// Goes to the networks: their page when it is there, else the list of the machines of the kind, where a card says how to make one.
pub(crate) fn open_networks(ws: &mut Ws, kind: NetworkKind) {
    let (section, view) = match kind {
        _ if ws.views_of(Section::Servers).contains(&View::Networks) => (Section::Servers, View::Networks),
        NetworkKind::Pages => (Section::Servers, View::Servers),
        NetworkKind::Runners => (Section::Runners, View::Runners),
    };
    ws.open_view(section, view);
    ws.server_open = None;
}

/// The job that carries a change of a network of pages to its machines; none for a network of runners (the program has no verb for it).
pub(crate) fn sync_job(ws: &Ws, id: &str, change: MemberChange) -> Option<WsJob> {
    crate::ws_host_deploy::sync_job(ws, id, change)
}

/// What the buttons of the networks do.
pub(crate) fn reduce(ws: &mut Ws, act: NetworksAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Networks;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Networks(sheet) => Some(sheet),
            _ => None,
        };
        ws_networks::update(&mut ws.networks_ui, &mut ws.workspace, &f, sheet, act)
    };
    carry(
        ws,
        cmds,
        Sheet::Networks,
        |ws, asked, out| match asked {
            Out::Sync(id, change) => {
                if let Some(job) = sync_job(ws, &id, change) {
                    work(ws, "azworkspace-busy-network", job, out);
                }
            }
        },
        out,
    );
}

/// The page of the networks.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Networks);
    ws_networks_ui::page(&ws.networks_ui, &ws.workspace, &f, app)
}

/// The open network: its servers, the pages it serves, and what can be done with it.
#[cfg(test)]
pub(crate) fn network_card(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Networks);
    ws_networks_ui::network_card(&ws.workspace, &f, app, id)
}

/// Under the list of the servers, once two of them have websites and are in one network: how to make another.
pub(crate) fn second_network(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    (ws.workspace.pages_vm_servers().len() > 1).then(|| ws_networks_ui::hint(&ws.workspace, &f, app, NetworkKind::Pages)).flatten()
}

/// How much memory the websites of a server may take.
pub(crate) fn memory_of(ws: &Ws, app: &RefAny, server: &Server) -> Vec<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_networks_ui::memory_of(&ws.workspace, &f, app, &server.id)
}

/// The small card beside the machines of a kind while they are all in one network: how to make another.
#[cfg(test)]
pub(crate) fn hint(ws: &Ws, app: &RefAny, kind: NetworkKind) -> Option<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_networks_ui::hint(&ws.workspace, &f, app, kind)
}

/// The title (a key) and the content of a sheet of the networks.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &NetworkSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Networks);
    ws_networks_ui::sheet(&ws.networks_ui, &ws.workspace, &f, app, sheet)
}

/// The chips of the networks a page is served by, or the one switch while there is one network. `None` when there is none.
#[cfg(test)]
pub(crate) fn served_by(ws: &Ws, app: &RefAny, page: &azworkspace_core::pages::Page) -> Option<Vec<Dom>> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_networks_ui::served_by(&ws.workspace, &f, app, page)
}

#[cfg(test)]
#[path = "ws_host_networks_test.rs"]
mod ws_host_networks_test;

#[cfg(test)]
#[path = "ws_host_networks_ui_test.rs"]
mod ws_host_networks_ui_test;
