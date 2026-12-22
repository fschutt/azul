//! "End this server": a server that was ordered in this window is deleted at its provider, so that it stops to cost money.
//!
//! The way is: the sheet names the server, its address, its provider and price and what is on it; the person types the name of the server;
//! the order engine writes `Deleting` into its journal, asks the provider and keeps the order until the provider says that the server is
//! gone. A lost answer changes nothing: the button is there again, and a second try at a server that is gone is a success. Only then
//! the server leaves the workspace, its networks and pages. A server that was not ordered here is never ended by the window.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Server,
    vm::order::{DeleteOrder, Deletion, ShownDelete, VmIntent},
    words::Words,
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{Act, Effect},
    ws_group_sheets::said,
    ws_host::next_of,
    ws_jobs::Next,
    ws_look::{button, button_text, controls, danger, field, heading, idle_button, muted, plain, say},
    ws_vm_picker::{server_of, VmAct, VmSheet},
};

fn act(a: VmAct) -> Act {
    Act::Vm(a)
}

/// The order of the journal that this server came from, while its provider may still bill it.
pub(crate) fn order_of<'a>(ws: &'a Ws, server: &Server) -> Option<&'a VmIntent> {
    ws.vm.made.iter().find(|intent| endable(intent) && server_of(ws, intent).is_some_and(|found| found.id == server.id))
}

/// Whether the server of an order can be ended here.
pub(crate) fn endable(intent: &VmIntent) -> bool {
    DeleteOrder::from_intent(intent).is_ok()
}

/// The button that opens the sheet; none for an order that has no server.
pub(crate) fn end_button(ws: &Ws, app: &RefAny, intent: &VmIntent) -> Option<Dom> {
    let label = if ws.vm.ending == Some(intent.seq) { "azworkspace-vmp-ending" } else { "azworkspace-vmp-end" };
    let id = format!("workspace-order-end-{}", intent.seq);
    if ws.vm.ending.is_some() {
        return Some(idle_button(app, label, &id, act(VmAct::AskEnd(intent.seq)), "azworkspace-busy"));
    }
    endable(intent).then(|| button(app, label, &id, act(VmAct::AskEnd(intent.seq))))
}

fn intent(ws: &Ws, seq: u64) -> Option<&VmIntent> {
    ws.vm.made.iter().find(|intent| intent.seq == seq)
}

/// Whether the typed text is the name of the server: spaces at its ends do not count.
fn typed_right(ws: &Ws, intent: &VmIntent) -> bool {
    ws.drafts.vm_end_name.trim() == intent.name
}

/// The rows of the sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, seq: u64) -> Vec<Dom> {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(VmAct::Cancel));
    let Some((intent, order)) = intent(ws, seq).and_then(|intent| Some((intent, DeleteOrder::from_intent(intent).ok()?))) else {
        return vec![muted(&t("azworkspace-vmp-end-none")), controls(vec![cancel])];
    };
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(plain(&say(&order.confirm_words())));
    if let Some(server) = server_of(ws, intent) {
        let lines = ws.workspace.on_server(&server.id).lines();
        if !lines.is_empty() {
            let list = lines.iter().map(|words| plain(&say(words))).collect();
            rows.push(heading(&t("azworkspace-vmp-end-on-it")));
            rows.push(pieces::column("gap: 4px; min-width: 0px;", list).with_id("workspace-order-end-lost"));
        }
    }
    let price = intent.price.to_string();
    rows.push(muted(&t_args("azworkspace-vmp-end-price", &[("price", Arg::from(price.as_str())), ("currency", Arg::from(intent.currency.as_str())), ("provider", Arg::from(intent.provider.display()))])));
    rows.push(plain(&t_args("azworkspace-vmp-end-type", &[("name", Arg::from(intent.name.as_str()))])));
    rows.push(field(app, Field::VmEndName, &ws.drafts.vm_end_name, "azworkspace-vmp-end-name", "azworkspace-vmp-end-name-placeholder", "workspace-order-end-name", "gap: 3px;"));
    let press = act(VmAct::End(order.shown()));
    let end = if ws.vm.ending.is_none() { danger(app, "azworkspace-vmp-end-go", "workspace-order-end-go", press) } else { idle_button(app, "azworkspace-vmp-end-go", "workspace-order-end-go", press, "azworkspace-busy") };
    // where a person ends it by hand: without a token, or with one that does not know the server
    let console = t_args("azworkspace-vmp-end-console", &[("provider", Arg::from(intent.provider.display()))]);
    let mut buttons = vec![cancel, button_text(app, &console, "workspace-order-end-console", Act::OpenUrl(intent.provider.console().to_string()))];
    if ws.vm.not_known == Some(seq) {
        buttons.push(button(app, "azworkspace-vmp-end-gone", "workspace-order-end-gone", act(VmAct::Gone(seq))));
    }
    buttons.push(end);
    rows.push(controls(buttons));
    rows
}

/// Whether the order `seq` may be closed on the word of the person: its provider did not know the server, and its name is typed.
pub(crate) fn may_close(ws: &Ws, seq: u64) -> Result<(), Words> {
    let found = intent(ws, seq).filter(|_| ws.vm.not_known == Some(seq) && ws.sheet == Sheet::Vm(VmSheet::End { seq }) && ws.vm.ending.is_none());
    match found {
        None => Err(Words::new("azworkspace-vmp-end-none")),
        Some(intent) if !typed_right(ws, intent) => Err(Words::new("azworkspace-vmp-end-type").arg("name", &intent.name)),
        Some(_) => Ok(()),
    }
}

/// Opens the sheet of the order `seq`. What was typed for another server is gone.
pub(crate) fn ask(ws: &mut Ws, seq: u64) {
    ws.drafts.vm_end_name.clear();
    ws.vm.not_known = None;
    ws.notice = None;
    ws.sheet = Sheet::Vm(VmSheet::End { seq });
}

/// The order that the button of the sheet means, when everything on the sheet still holds.
///
/// # Errors
///
/// The words that say why nothing is sent.
pub(crate) fn pressed(ws: &Ws, shown: &ShownDelete) -> Result<u64, Words> {
    let Sheet::Vm(VmSheet::End { seq }) = &ws.sheet else { return Err(Words::new("azworkspace-vmp-end-none")) };
    let intent = intent(ws, *seq).ok_or_else(|| Words::new("azworkspace-vmp-end-none"))?;
    if DeleteOrder::from_intent(intent)?.shown() != *shown {
        return Err(Words::new("azworkspace-vm-end-mismatch").arg("name", &intent.name));
    }
    if ws.vm.ending.is_some() {
        return Err(Words::new("azworkspace-busy"));
    }
    // the update of a server needs its record until it is through
    if ws.fleet_ui.running() {
        return Err(Words::new("azworkspace-busy"));
    }
    if !typed_right(ws, intent) {
        return Err(Words::new("azworkspace-vmp-end-type").arg("name", &intent.name));
    }
    Ok(*seq)
}

/// What the provider said. A server that is gone leaves the workspace; the names that still point to it are said.
pub(crate) fn ended(ws: &mut Ws, seq: u64, deletion: Deletion, next: &mut Next) {
    ws.vm.ending = None;
    let Some(intent) = intent(ws, seq).cloned() else { return };
    match deletion {
        Deletion::Deleted => {
            let done = Words::new("azworkspace-vmp-ended").arg("name", &intent.name).arg("provider", intent.provider.display());
            ws.vm.not_known = None;
            let server = server_of(ws, &intent).map(|server| server.id.clone());
            let names = server.as_ref().and_then(|id| ws.workspace.on_server(id).names_words());
            if let Some(id) = server {
                // the work that follows is counted by the one that handles the answer
                let running = ws.running;
                let out: Vec<Effect> = crate::ws_actions::reduce(ws, Act::RemoveServer(id));
                ws.running = running;
                let follow = next_of(out);
                next.save |= follow.save;
                next.jobs.extend(follow.jobs);
            }
            ws.sheet = Sheet::None;
            ws.log(azul_appkit::update::unix_now(), done.clone());
            ws.notice = Some(names.unwrap_or(done));
        }
        Deletion::Refused(words) => ws.notice = Some(words),
        // the sheet stays: the person looks at the account, or pastes the right token
        Deletion::NotKnown(words) => {
            ws.vm.not_known = Some(seq);
            ws.notice = Some(words);
        }
        // the journal says `Deleting`: the order stays in the list with the button
        Deletion::Failed(words) => ws.notice = Some(Words::new("azworkspace-vmp-end-failed").arg("name", &intent.name).arg("provider", intent.provider.display()).arg("why", say(&words))),
    }
}

#[cfg(test)]
#[path = "ws_vm_delete_test.rs"]
mod tests;
