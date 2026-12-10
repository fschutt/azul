//! What the publish of the runner settings shows: one card on the Runners tab with the folder, where
//! the published file stands, and the button.
//!
//! The button is there for everybody and is dim, with one line that says why, when the person may
//! not change the runners, when there is no folder yet, or while work runs.

use azul::prelude::*;
use azul_appkit::l10n::{t, t_args, Arg};
use azworkspace_core::runner_publish::PublishState;

use crate::{
    ws::Ws,
    ws_groups_ui::gbutton,
    ws_look::{button, card, controls, heading, idle_button, muted, plain},
    ws_publish::{act, state, PublishAct},
};

/// The card of the Runners tab.
pub(crate) fn card_of(ws: &Ws, app: &RefAny) -> Dom {
    let may = ws.may_change_runners();
    let folder = ws.publish_folder();
    let mut rows = vec![heading(&t("azworkspace-publish-title")), plain(&t("azworkspace-publish-lead")).with_id("workspace-publish-lead")];
    match &folder {
        Some(folder) => rows.push(muted(&t_args("azworkspace-publish-folder", &[("folder", Arg::from(folder.display().to_string().as_str()))])).with_id("workspace-publish-folder")),
        None => rows.push(muted(&t("azworkspace-publish-no-folder")).with_id("workspace-publish-no-folder")),
    }
    let line = match state(ws) {
        PublishState::Never => t("azworkspace-publish-state-never"),
        PublishState::Current(rev) => t_args("azworkspace-publish-state-current", &[("rev", Arg::from(rev))]),
        PublishState::Changed(rev) => t_args("azworkspace-publish-state-changed", &[("rev", Arg::from(rev))]),
    };
    rows.push(plain(&line).with_id("workspace-publish-state"));
    let label = if matches!(state(ws), PublishState::Never) { "azworkspace-publish-go" } else { "azworkspace-publish-again" };
    let go = if ws.running > 0 {
        idle_button(app, label, "workspace-publish-go", act(PublishAct::Run), "azworkspace-busy")
    } else if !may {
        idle_button(app, label, "workspace-publish-go", act(PublishAct::Run), "azworkspace-runners-not-allowed")
    } else if folder.is_none() {
        idle_button(app, label, "workspace-publish-go", act(PublishAct::Run), "azworkspace-publish-needs-folder")
    } else {
        button(app, label, "workspace-publish-go", act(PublishAct::Run))
    };
    let mut buttons = vec![go];
    if folder.is_none() {
        buttons.push(gbutton(app, "azworkspace-publish-give-folder", "workspace-publish-give-folder", act(PublishAct::Folder), ws.may_change_drive(), "azworkspace-drive-not-allowed"));
    }
    rows.push(controls(buttons));
    if !may {
        rows.push(muted(&t("azworkspace-runners-not-allowed")).with_id("workspace-publish-not-allowed"));
    }
    rows.push(muted(&t("azworkspace-publish-key-note")).with_id("workspace-publish-key-note"));
    card("workspace-publish", rows)
}

#[cfg(test)]
#[path = "ws_publish_ui_test.rs"]
mod ws_publish_ui_test;
