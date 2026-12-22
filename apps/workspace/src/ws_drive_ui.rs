//! What the copy to the drive shows: the card on the Sync tab (what is given, the four steps and
//! where each stands, the buttons) and the two sheets (the form and the question before the inputs
//! are forgotten).
//!
//! One content for both forms: a phone draws a sheet as a bottom sheet, a desktop as a dialog.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::checks::Level;

use crate::{
    ws::{Field, Ws},
    ws_actions::PathKind,
    ws_drive::{act, all_done, steps_of, DriveAct, DriveField, DriveSheet},
    ws_group_sheets::said,
    ws_groups_ui::gbutton,
    ws_look::{self, area, button, card, controls, danger, dot, field, heading, muted, path_field, plain, primary},
    ws_servers::step_row,
};

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: DriveSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        DriveSheet::Form => ("azworkspace-drive-sheet-form", form(ws, app)),
        DriveSheet::Remove => ("azworkspace-drive-sheet-remove", remove(ws, app)),
        DriveSheet::UploadKey => ("azworkspace-drive-sheet-upload-key", crate::ws_drive_key::give_sheet(ws, app)),
        DriveSheet::TakeKey => ("azworkspace-drive-sheet-take-key", crate::ws_drive_key::take_sheet(ws, app)),
        DriveSheet::BringBack => ("azworkspace-back-sheet", crate::ws_mail_back::sheet(ws, app)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// "Cancel" and the button that does it.
fn foot(app: &RefAny, go: Dom) -> Dom {
    controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DriveAct::Back)), go])
}

fn form(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = Vec::new();
    rows.extend(said(ws));
    let drafts = &ws.drafts.drive;
    rows.push(field(app, Field::Drive(DriveField::Bucket), &drafts.bucket, "azworkspace-drive-bucket", "azworkspace-drive-bucket-placeholder", "workspace-drive-bucket", "gap: 3px;"));
    rows.push(field(app, Field::Drive(DriveField::Region), &drafts.region, "azworkspace-drive-region", "azworkspace-drive-region-placeholder", "workspace-drive-region", "gap: 3px;"));
    rows.push(area(app, Field::Drive(DriveField::Key), &drafts.key, "azworkspace-drive-key", "azworkspace-drive-key-placeholder", "workspace-drive-key"));
    if let Some(short) = ws.workspace.drive.key_short() {
        rows.push(muted(&t_args("azworkspace-drive-key-kept", &[("key", Arg::from(short.as_str()))])).with_id("workspace-drive-key-kept"));
    }
    rows.push(path_field(app, Field::Drive(DriveField::Folder), &drafts.folder, "azworkspace-drive-folder", "azworkspace-drive-folder-placeholder", "workspace-drive-folder", PathKind::Folder));
    rows.push(muted(&t("azworkspace-drive-folder-note")));
    rows.push(foot(app, primary(app, "azworkspace-drive-save", "workspace-drive-save", act(DriveAct::Save))));
    rows
}

fn remove(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![heading(&t("azworkspace-drive-sheet-remove")), plain(&t("azworkspace-drive-remove-lead"))];
    rows.extend(said(ws));
    rows.push(foot(app, danger(app, "azworkspace-drive-remove-go", "workspace-drive-remove-go", act(DriveAct::Remove))));
    rows
}

/// The card of the Sync tab: what to give, or what was given and how far the steps got.
pub(crate) fn card_of(ws: &Ws, app: &RefAny) -> Dom {
    let busy = ws.running > 0;
    let may = ws.may_change_drive();
    let setup = &ws.workspace.drive;
    let mut rows = vec![heading(&t("azworkspace-drive-title"))];
    let not_allowed = "azworkspace-drive-not-allowed";
    if setup.is_complete() {
        let key = setup.key_short().unwrap_or_default();
        rows.push(plain(&t_args("azworkspace-drive-summary", &[("bucket", Arg::from(setup.bucket.as_str())), ("region", Arg::from(setup.region.as_str())), ("key", Arg::from(key.as_str()))])).with_id("workspace-drive-summary"));
        let steps = steps_of(ws);
        if !steps.is_empty() {
            let list: Vec<Dom> = steps.iter().map(|(step, status)| step_row(*step, status).with_id(format!("workspace-drive-step-{}", step.name()).as_str())).collect();
            rows.push(pieces::column("gap: 2px;", list));
        }
        if ws.drive_ui.waiting {
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-drive-waiting"))]).with_id("workspace-drive-waiting"));
        }
        let run_label = if all_done(ws) { "azworkspace-drive-run-again" } else { "azworkspace-drive-run" };
        let run = if busy {
            ws_look::idle_button(app, run_label, "workspace-drive-run", act(DriveAct::Run), "azworkspace-busy")
        } else {
            gbutton(app, run_label, "workspace-drive-run", act(DriveAct::Run), may, not_allowed)
        };
        let mut buttons = vec![run];
        if ws.drive_ui.waiting {
            buttons.push(button(app, "azworkspace-drive-open-names", "workspace-drive-open-names", act(DriveAct::OpenNames)));
        }
        buttons.push(gbutton(app, "azworkspace-drive-change", "workspace-drive-change", act(DriveAct::Sheet(DriveSheet::Form)), may, not_allowed));
        buttons.push(gbutton(app, "azworkspace-drive-remove", "workspace-drive-remove", act(DriveAct::Sheet(DriveSheet::Remove)), may, not_allowed));
        rows.push(controls(buttons));
    } else {
        rows.push(plain(&t("azworkspace-drive-lead")).with_id("workspace-drive-lead"));
        rows.push(controls(vec![gbutton(app, "azworkspace-drive-enter", "workspace-drive-open", act(DriveAct::Sheet(DriveSheet::Form)), may, not_allowed)]));
    }
    if !may {
        rows.push(muted(&t(not_allowed)).with_id("workspace-drive-not-allowed"));
    }
    rows.extend(crate::ws_drive_key::rows(ws, app));
    card("workspace-drive", rows)
}

/// Whether the card is shown: the user has given something, or the copy program is not on the
/// server (or has written nothing yet). A server where the program already runs, set up another
/// way, is not asked again.
pub(crate) fn shown(ws: &Ws) -> bool {
    if !ws.workspace.drive.is_empty() {
        return true;
    }
    let Some(server) = crate::ws_lines::mail_server(&ws.workspace) else { return false };
    matches!(
        crate::ws_sync::look_of(ws, &server.id).and_then(|look| look.result.as_ref().ok()).map(|found| &found.program),
        Some(crate::ws_sync::Program::Missing | crate::ws_sync::Program::Idle)
    )
}

#[cfg(test)]
#[path = "ws_drive_ui_test.rs"]
mod ws_drive_ui_test;
