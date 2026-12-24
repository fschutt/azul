//! The window as the host of the pages screen (`ws_pages`, `ws_pages_ui`, `ws_page_sheets`): what it hands the screen, and
//! what it does with what the screen asks. The key store that keeps what opens a share link is reached through a job.

use azul::prelude::*;
use azworkspace_core::page_link::share_store_name;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Effect,
    ws_deploy::DeployAct,
    ws_host::{carry, facts, Pre},
    ws_jobs::WsJob,
    ws_lines::Line,
    ws_nav::{Section, View},
    ws_page_sheets,
    ws_pages::{self, Out, PageSheet, PagesAct},
    ws_pages_ui, Manager,
};

impl Ws {
    /// Whether the person who acts may change the pages (what the model asks of them).
    #[cfg(test)]
    pub(crate) fn may_change_pages(&self) -> bool {
        self.actor_role().is_some_and(|role| role.allows(azworkspace_core::admin_model::Action::ManageServers))
    }
}

/// What the window does with what the screen asks only for itself: the key store, the form of a server, a server shown.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::KeepShare { page, part } => {
            let keyring = ws.services.keyring_for_jobs();
            crate::ws_actions::work_quietly(ws, WsJob::KeepShare { name: share_store_name(&page), part, keyring }, out);
        }
        Out::AddServer(role) => {
            ws.drafts.server_role = Some(role);
            crate::ws_actions::open_server_form(ws);
            crate::ws_actions::make_key(ws, out);
        }
        Out::OpenServer(id) => {
            ws.open_section(Section::Servers);
            ws.server_open = Some(id);
        }
        Out::Deploy { page, folder } => crate::ws_host_deploy::reduce(ws, DeployAct::Form { page, folder }, out),
    }
}

/// The page the window shows: the one chosen if it is still a page, else the first.
pub(crate) fn open_page(ws: &Ws) -> Option<String> {
    ws_pages::open_page(&ws.pages_ui, &ws.workspace)
}

/// The page a sheet was opened from (a phone only).
#[cfg(test)]
pub(crate) fn page_behind(ws: &Ws) -> Option<String> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_pages::page_behind(&f, &ws.pages_ui, &ws.workspace)
}

/// The name of a page, or what stands for one that is gone.
#[cfg(test)]
pub(crate) fn page_name(ws: &Ws, id: &str) -> String {
    ws_pages::page_name(&ws.workspace, id)
}

/// The lines of the pages that need a look.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    ws_pages::lines(&ws.workspace, ws.today())
}

/// What the buttons of the Pages section do.
pub(crate) fn reduce(ws: &mut Ws, act: PagesAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Pages;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Pages(sheet) => Some(sheet),
            _ => None,
        };
        ws_pages::update(&mut ws.pages_ui, &mut ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::Pages, carry_out, out);
}

/// The page of the open view of the Pages section.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let view = ws.view();
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, view == View::Pages);
    match view {
        View::PagesVms => ws_pages_ui::pages_vms(&ws.workspace, &f, app),
        View::Links => ws_pages_ui::links(&ws.workspace, &f, app),
        _ => ws_pages_ui::pages(&ws.pages_ui, &ws.workspace, &ws.deploy_ui, &ws.file_ui, &ws.connect_ui, &crate::ws_fleet::sites_beside(&ws.fleet_ui, &ws.workspace), &f, app),
    }
}

/// One page: how it is served, its address and machines or its share link, its versions, and what can be done with it.
#[cfg(test)]
pub(crate) fn page_card(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_pages_ui::page_card(&ws.workspace, &ws.deploy_ui, &ws.file_ui, &ws.connect_ui, &f, app, id)
}

/// The title (a key) and the content of a sheet of the pages.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &PageSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_page_sheets::sheet(&ws.pages_ui, &ws.workspace, &ws.deploy_ui, &ws.file_ui, &ws.connect_ui, &f, app, sheet)
}

#[cfg(test)]
#[path = "ws_host_pages_test.rs"]
mod ws_host_pages_test;

#[cfg(test)]
#[path = "ws_host_pages_ui_test.rs"]
mod ws_host_pages_ui_test;

#[cfg(test)]
#[path = "ws_host_pages_sheets_test.rs"]
mod ws_host_pages_sheets_test;
