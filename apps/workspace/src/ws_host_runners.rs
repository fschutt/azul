//! The window as the host of the Runners screen (`ws_runners`, `ws_runners_ui`, `ws_runner_sheets`): what it hands the screen,
//! and what it does with what the screen asks. The mesh of the runners has its own host (`ws_host_mesh`).

use azul::prelude::*;
use azworkspace_core::admin_model::Action;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Effect,
    ws_host::{carry, facts, Pre},
    ws_nav::View,
    ws_runner_sheets,
    ws_runners::{self, Out, RunnerSheet, RunnersAct, RunnersPage},
    ws_runners_ui, Manager,
};

impl Ws {
    /// Whether the person who acts may change the runners (what the model asks of them).
    pub(crate) fn may_change_runners(&self) -> bool {
        self.actor_role().is_some_and(|role| role.allows(Action::ManageServers))
    }
}

/// The runner the page shows: the one chosen if it is still a runner, else the first.
pub(crate) fn open_runner(ws: &Ws) -> Option<String> {
    ws_runners::open_runner(&ws.runners_ui, &ws.workspace)
}

/// What the window does with what the screen asks only for itself: the form that adds a server opens.
fn carry_out(ws: &mut Ws, asked: Out, _out: &mut Vec<Effect>) {
    match asked {
        Out::AddServer(role) => {
            ws.drafts.server_role = Some(role);
            crate::ws_actions::open_server_form(ws);
        }
    }
}

/// What the buttons of the Runners section do.
pub(crate) fn reduce(ws: &mut Ws, act: RunnersAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let shown = ws.view() == View::Runners;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Runners(sheet) => Some(sheet),
            _ => None,
        };
        ws_runners::update(&mut ws.runners_ui, &mut ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::Runners, carry_out, out);
}

/// The page of the open view of the Runners section.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let pre = Pre::of(ws);
    let view = ws.view();
    let f = facts!(ws, pre, view == View::Runners);
    let which = match view {
        View::Secrets => RunnersPage::Secrets,
        View::Agents => RunnersPage::Agents,
        View::Compute => RunnersPage::Compute,
        _ => RunnersPage::Runners,
    };
    // the card of the publish of the settings is the one of the Runners tab
    let publish = (which == RunnersPage::Runners).then(|| crate::ws_publish_ui::card_of(ws, app));
    ws_runners_ui::page(&ws.runners_ui, &ws.mesh_ui, &ws.workspace, &f, app, which, publish)
}

/// The title (a key) and the content of a sheet of the Runners section.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &RunnerSheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Runners);
    ws_runner_sheets::sheet(&ws.runners_ui, &ws.workspace, &f, app, sheet)
}

#[cfg(test)]
#[path = "ws_host_runners_test.rs"]
mod ws_host_runners_test;

#[cfg(test)]
#[path = "ws_host_runners_ui_test.rs"]
mod ws_host_runners_ui_test;

#[cfg(test)]
#[path = "ws_host_runner_sheets_test.rs"]
mod ws_host_runner_sheets_test;
