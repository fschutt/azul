//! "Delete server": a server that an earlier version ordered is deleted at its provider, so that it stops to cost money.
//!
//! The way is: the sheet names the server, its address, its provider and price and what is on it; the person types the name of the server;
//! the list gets `Deleting`, the provider is asked, and the server stays in the list until the provider says that it is gone. A lost
//! answer changes nothing: the button is there again, and a second try at a server that is gone is a success. Where the app cannot ask
//! the provider (no token is kept) the person ends the server there and says so. Only then the server leaves the workspace, its networks
//! and pages. A server that is not in that list is never ended by the window.

use azul::prelude::*;
use azul_appkit::{
    commands::Command,
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Server,
    vm::ordered::{DeleteOrder, Deletion, Ending, ShownDelete, VmIntent},
    words::Words,
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{Act, Effect},
    ws_commands::BUSY,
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

/// Whether the server of an order may still cost money: it can be ended here, or said to be gone.
pub(crate) fn endable(intent: &VmIntent) -> bool {
    intent.ending() != Ending::Over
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

/// The same for the menu of the server's row.
pub(crate) fn end_command(ws: &Ws, intent: &VmIntent) -> Command<Act> {
    Command::new(format!("workspace-order-end-{}", intent.seq), "azworkspace-vmp-end", "delete", act(VmAct::AskEnd(intent.seq))).held_while(ws.vm.ending.is_some(), BUSY)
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
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(VmAct::CloseSheet));
    let Some((intent, order)) = intent(ws, seq).and_then(|intent| Some((intent, DeleteOrder::from_intent(intent).ok()?))) else {
        return vec![muted(&t("azworkspace-vmp-end-none")), controls(vec![cancel])];
    };
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    let by_hand = ws.vm.by_hand == Some(seq);
    rows.push(plain(&say(&order.confirm_words(if by_hand { Ending::ByHand } else { Ending::AtProvider }))));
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
    // only the person can end it: the last button closes the order on the word of the person
    let (label, id, press) = if by_hand { ("azworkspace-vmp-end-gone", "workspace-order-end-gone", act(VmAct::Gone(seq))) } else { ("azworkspace-vmp-end-go", "workspace-order-end-go", act(VmAct::End(order.shown()))) };
    let end = if ws.vm.ending.is_none() { danger(app, label, id, press) } else { idle_button(app, label, id, press, "azworkspace-busy") };
    let console = t_args("azworkspace-vmp-end-console", &[("provider", Arg::from(intent.provider.display()))]);
    rows.push(controls(vec![cancel, button_text(app, &console, "workspace-order-end-console", Act::OpenUrl(intent.provider.console().to_string())), end]));
    rows
}

/// Whether the order `seq` may be closed on the word of the person: only the person can end it, and the name is typed.
pub(crate) fn may_close(ws: &Ws, seq: u64) -> Result<(), Words> {
    let found = intent(ws, seq).filter(|_| ws.vm.by_hand == Some(seq) && ws.sheet == Sheet::Vm(VmSheet::End { seq }) && ws.vm.ending.is_none());
    match found {
        None => Err(Words::new("azworkspace-vmp-end-none")),
        Some(intent) if !typed_right(ws, intent) => Err(Words::new("azworkspace-vmp-end-type").arg("name", &intent.name)),
        Some(_) => Ok(()),
    }
}

/// Opens the sheet of the order `seq`. What was typed for another server is gone.
pub(crate) fn ask(ws: &mut Ws, seq: u64) {
    ws.drafts.vm_end_name.clear();
    ws.vm.by_hand = intent(ws, seq).filter(|intent| intent.ending() == Ending::ByHand).map(|intent| intent.seq);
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
            ws.vm.by_hand = None;
            let server = server_of(ws, &intent).map(|server| server.id.clone());
            let names = server.as_ref().and_then(|id| ws.workspace.on_server(id).names_words());
            if let Some(id) = server {
                let out: Vec<Effect> = crate::ws_actions::reduce(ws, Act::RemoveServer(id));
                let follow = next_of(out);
                next.save |= follow.save;
                next.jobs.extend(follow.jobs);
            }
            ws.sheet = Sheet::None;
            ws.log(azul_appkit::update::unix_now(), done.clone());
            ws.notice = Some(names.unwrap_or(done));
        }
        Deletion::Refused(words) => ws.notice = Some(words),
        // the sheet stays: the person ends the server at the provider and says so
        Deletion::NotKnown(words) | Deletion::ByHand(words) => {
            ws.vm.by_hand = Some(seq);
            ws.notice = Some(words);
        }
        // the journal says `Deleting`: the order stays in the list with the button
        Deletion::Failed(words) => ws.notice = Some(Words::new("azworkspace-vmp-end-failed").arg("name", &intent.name).arg("provider", intent.provider.display()).arg("why", say(&words))),
    }
}

#[cfg(test)]
#[path = "ws_vm_delete_test.rs"]
mod tests;
