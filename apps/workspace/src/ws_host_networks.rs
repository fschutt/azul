//! The window as the host of the networks screen (`ws_networks`, `ws_networks_ui`): what it hands the screen, and what it
//! does with what the screen asks. The tab of the networks is there from the second network of a kind on.

use azul::prelude::*;
use azworkspace_core::{networks::{MemberChange, NetworkKind}, pages::PageMode};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Effect},
    ws_host::{carry, facts, Pre},
    ws_jobs::WsJob,
    ws_nav::{Section, View},
    ws_networks::{self, NetworkSheet, NetworksAct, Out},
    ws_networks_ui, Manager,
};

/// The kind of network a section is about, when it is about one.
pub(crate) fn kind_of(section: Section) -> Option<NetworkKind> {
    match section {
        Section::Pages => Some(NetworkKind::Pages),
        Section::Runners => Some(NetworkKind::Runners),
        _ => None,
    }
}

impl Ws {
    /// The views of the open section.
    pub(crate) fn views(&self) -> Vec<View> {
        self.views_of(self.section)
    }

    /// The views of `section`: its own, and the networks from the second one of its kind. The share links while there is
    /// a page that has one, or can be given one.
    pub(crate) fn views_of(&self, section: Section) -> Vec<View> {
        let mut views = section.views().to_vec();
        let links = PageMode::OFFERED.contains(&PageMode::Link) || self.workspace.pages.list.iter().any(|page| page.mode == PageMode::Link);
        views.retain(|view| links || *view != View::Links);
        if kind_of(section).is_some_and(|kind| self.workspace.networks_shown(kind)) {
            views.push(View::Networks);
        }
        views
    }
}

/// The network the tab shows: the one chosen if it is still there and of the kind, else the first of the kind.
#[cfg(test)]
pub(crate) fn open_network(ws: &Ws, kind: NetworkKind) -> Option<azworkspace_core::admin_model::Id> {
    ws_networks::open_network(&ws.networks_ui, &ws.workspace, kind)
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

/// The tab of the networks of the open section.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Networks);
    ws_networks_ui::page(&ws.networks_ui, &ws.workspace, &f, kind_of(ws.section), app)
}

/// The open network: its servers, the pages it serves, and what can be done with it.
#[cfg(test)]
pub(crate) fn network_card(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Networks);
    ws_networks_ui::network_card(&ws.workspace, &f, app, id)
}

/// The small card on the machines tab while there is one network of a kind: how to make another.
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
