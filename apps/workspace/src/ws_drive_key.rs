//! The key with which the mail server signs in at the storage: the row of the card, the question before it is taken off the server, and that work.
//!
//! The key comes with the line of [`crate::ws_mail_copy`] and goes to the server at the end of the steps ([`crate::ws_drive`]), where it is locked up. This
//! computer keeps the last four digits of the number under which the team has the server. The server tries the key before it is kept: when the storage does
//! not let it in, the key from before goes on.

use azul::prelude::*;
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    server_key::KeyNote,
    words::{Outcome, Words},
};

use crate::{
    ws::Ws,
    ws_actions::{work, Effect},
    ws_commands::{card_bar, BUSY},
    ws_drive::{act, all_done, close_sheet, mail_server_id, refused, DriveAct, DriveSheet, Job},
    ws_group_sheets::said,
    ws_jobs::{Next, WsJob, WsResult},
    ws_look::{self, button, controls, danger, dot, heading, muted, plain},
    ws_orders::Way,
};

/// The key the mail server has, when it has one.
pub(crate) fn note_of(ws: &Ws) -> Option<&KeyNote> {
    let server = mail_server_id(ws)?;
    ws.workspace.drive.upload.as_ref().filter(|note| note.server == server)
}

// ---- the work ----

/// The key goes off the server.
#[derive(Clone)]
pub(crate) struct KeyJob {
    way: Way,
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: KeyJob, emit: &mut dyn FnMut(WsResult)) -> Outcome<()> {
    let taken = job.way.give(|door, at| door.take_key(at));
    job.way.tell(emit);
    taken
}

/// Puts the answer into the state. A look at the copy follows a change.
pub(crate) fn apply(ws: &mut Ws, taken: Outcome<()>) -> Next {
    let mut next = Next::default();
    ws.notice = Some(match taken {
        Ok(()) => {
            ws.workspace.drive.upload = None;
            next.save = true;
            next.jobs.extend(crate::ws_sync::look_job(ws));
            Words::new("azworkspace-drive-key-taken")
        }
        Err(words) => words,
    });
    next
}

/// "Take it off", after the question.
pub(crate) fn take(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    let Some((_, way)) = crate::ws_sync::server_way(ws) else {
        ws.notice = Some(Words::new("azworkspace-sync-needs-server"));
        return;
    };
    close_sheet(ws);
    ws.notice = None;
    work(ws, "azworkspace-busy-drive-key", WsJob::Drive(Box::new(Job::Key(Box::new(KeyJob { way })))), out);
}

// ---- what is shown ----

/// The rows of the card: which key the server has, or that it has none, and the buttons.
pub(crate) fn rows(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let note = note_of(ws);
    if note.is_none() && !all_done(ws) {
        return Vec::new();
    }
    let press = |label: &str, id: &str, icon: &'static str, sheet: DriveSheet| {
        Command::new(id, label, icon, act(DriveAct::Sheet(sheet))).held_while(!ws.may_change_drive(), "azworkspace-drive-not-allowed").held_while(ws.running > 0, BUSY)
    };
    let list = Commands::of("workspace-drive-key", t("azworkspace-drive-key-title"));
    let Some(note) = note else {
        return vec![
            pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-drive-key-missing"))]).with_id("workspace-drive-key-missing"),
            card_bar(app, &list.main(press("azworkspace-drive-key-add", "workspace-drive-key-add", "key", DriveSheet::Form))),
        ];
    };
    let now = azul_appkit::update::unix_now();
    let ago = ws_look::ago_seconds(now.saturating_sub(note.since));
    vec![
        pieces::flex_row(
            "gap: 8px; align-items: center;",
            vec![dot(Level::Ok), plain(&t_args("azworkspace-drive-key-there", &[("key", Arg::from(note.tail.as_str())), ("ago", Arg::from(ago.as_str()))]))],
        )
        .with_id("workspace-drive-key-there"),
        // the sheet asks before the key is taken away
        card_bar(app, &list.danger(press("azworkspace-drive-key-take", "workspace-drive-key-take", "delete", DriveSheet::TakeKey))),
    ]
}

/// The question before the key is taken off the server.
pub(crate) fn take_sheet(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![heading(&t("azworkspace-drive-sheet-take-key")), plain(&t("azworkspace-drive-key-take-lead"))];
    rows.extend(said(ws));
    rows.push(foot(app, danger(app, "azworkspace-drive-key-take", "workspace-drive-key-take-go", act(DriveAct::TakeKey))));
    rows
}

fn foot(app: &RefAny, go: Dom) -> Dom {
    controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DriveAct::Back)), go])
}

#[cfg(test)]
#[path = "ws_drive_key_test.rs"]
mod ws_drive_key_test;
