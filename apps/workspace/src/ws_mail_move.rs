//! The last step of the mail: new mail of a domain comes here. Until this press the domain keeps the mail it has
//! ([`azworkspace_core::mail_move`]). The card says who has the mail today and what the press changes, and it has the one button for it.

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};
use azworkspace_core::{
    admin_model::Action,
    checks::Level,
    mail_move::{Holder, MailMove, MoveStand, Wait},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::{Act, Effect},
    ws_jobs::Next,
    ws_look::{self, button, card, controls, dot, grey_dot, heading, idle_button, muted, plain, primary},
};

/// Whether the mail of `domain` was moved here.
pub(crate) fn is_moved(ws: &Ws, domain: &str) -> bool {
    ws.workspace.domain(domain).is_some_and(|entry| entry.mail_move == MailMove::Moved)
}

/// The servers of `MX` lines without their numbers.
fn servers_of(found: &str) -> String {
    found.split(',').filter_map(|line| line.split_whitespace().last()).map(|host| host.trim_end_matches('.')).collect::<Vec<_>>().join(", ")
}

/// Who has the mail today, in a sentence.
fn holder_words(domain: &str, holder: &Holder) -> Words {
    match holder {
        Holder::Unknown => Words::new("azworkspace-mailmove-holder-unknown").arg("domain", domain),
        Holder::Nobody => Words::new("azworkspace-mailmove-holder-nobody").arg("domain", domain),
        Holder::Us => Words::new("azworkspace-mailmove-holder-us").arg("domain", domain),
        Holder::Other(found) => Words::new("azworkspace-mailmove-holder-other").arg("domain", domain).arg("server", servers_of(found)),
        Holder::OtherAtOurName(address) => Words::new("azworkspace-mailmove-holder-other").arg("domain", domain).arg("server", address),
    }
}

/// What the question before the press says: where the mail goes today, and who gets none after it.
pub(crate) fn question(ws: &Ws, domain: &str) -> Words {
    let without = ws.workspace.without_mailbox_at(domain).join(", ");
    let holder = ws.workspace.domain(domain).map(|entry| entry.holder.clone()).unwrap_or_default();
    let server = match &holder {
        Holder::Other(found) => servers_of(found),
        Holder::OtherAtOurName(address) => address.clone(),
        Holder::Unknown | Holder::Nobody | Holder::Us => String::new(),
    };
    let key = match (server.is_empty(), without.is_empty()) {
        (true, true) => "azworkspace-mailmove-ask-new",
        (true, false) => "azworkspace-mailmove-ask-new-without",
        (false, true) => "azworkspace-mailmove-ask",
        (false, false) => "azworkspace-mailmove-ask-without",
    };
    Words::new(key).arg("domain", domain).arg("server", server).arg("without", without)
}

/// The server cannot send yet: its provider keeps outgoing port 25 shut. It stands here because the mail that people write leaves from here
/// after the move.
fn sending(ws: &Ws) -> Vec<Dom> {
    let row = |line: crate::ws_lines::Line| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(line.level), plain(&ws_look::say(&line.words))]).with_id("workspace-mail-move-sending");
    crate::ws_port25::lines(ws).into_iter().map(row).collect()
}

/// The card that moves the mail of a domain to the new server. `None` when the domain has no mail server, or its mail already arrives there.
pub(crate) fn card_of(ws: &Ws, app: &RefAny, domain: &str) -> Option<Dom> {
    let entry = ws.workspace.domain(domain)?;
    let stand = ws.workspace.move_stands(domain);
    let go = |act: Act| match stand {
        MoveStand::Ready if ws.running > 0 => Some(idle_button(app, "azworkspace-mailmove-go", "workspace-mail-move-go", act, "azworkspace-busy")),
        MoveStand::Ready => Some(primary(app, "azworkspace-mailmove-go", "workspace-mail-move-go", act)),
        MoveStand::Waits(wait) => Some(idle_button(app, "azworkspace-mailmove-go", "workspace-mail-move-go", act, wait.key())),
        MoveStand::NoServer | MoveStand::Moved => None,
    };
    let is_here = entry.holder == Holder::Us;
    let mark = match stand {
        MoveStand::NoServer => return None,
        MoveStand::Moved if is_here => dot(Level::Ok),
        MoveStand::Moved | MoveStand::Ready => dot(Level::Warn),
        MoveStand::Waits(_) => grey_dot(),
    };
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center;", vec![mark, heading(&t("azworkspace-mailmove-title"))])];
    rows.push(plain(&ws_look::say(&holder_words(domain, &entry.holder))).with_id("workspace-mail-move-holder"));
    rows.extend(sending(ws));
    match stand {
        MoveStand::Moved if !is_here => rows.push(muted(&t("azworkspace-mailmove-lines-left"))),
        MoveStand::Waits(wait) => rows.push(muted(&t(wait.key())).with_id("workspace-mail-move-waits")),
        MoveStand::NoServer | MoveStand::Ready | MoveStand::Moved => {}
    }
    let mut row: Vec<Dom> = go(Act::Ask(Box::new(Act::MailMove(domain.to_string())))).into_iter().collect();
    // the first mailbox is made in the set-up
    if stand == MoveStand::Waits(Wait::Mailbox) && !ws.onboarding_open {
        row.push(button(app, "azworkspace-setup-address", "workspace-mail-move-mailbox", Act::OpenView(crate::ws_nav::Section::Mail, 1)));
    }
    if !row.is_empty() {
        rows.push(controls(row));
    }
    Some(card("workspace-mail-move", rows))
}

/// The press, after the question. The lines that were left out are planned, and DNS is read again. Where the provider's page writes, it is one
/// press more on the same page: the lines are never changed without the person seeing them.
pub(crate) fn press(ws: &mut Ws, domain: &str, out: &mut Vec<Effect>) {
    match ws.workspace.move_mail(domain) {
        Ok(()) => {
            out.push(Effect::Save);
            crate::ws_actions::look_at(ws, domain, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// A look said who has the mail. Only somebody who may change servers changes what follows from it: the others would refuse what the computer
/// of a member writes by itself.
pub(crate) fn looked(ws: &mut Ws, domain: &str, holder: Holder) -> Next {
    let may = ws.actor_role().is_some_and(|role| role.allows(Action::ManageServers));
    if may && ws.workspace.note_holder(domain, holder) {
        // other lines than the ones that were looked at
        return Next { jobs: crate::ws_actions::look_job(ws, domain).into_iter().collect(), ..Next::save() };
    }
    Next::save()
}

#[cfg(test)]
#[path = "ws_mail_move_test.rs"]
mod ws_mail_move_test;
