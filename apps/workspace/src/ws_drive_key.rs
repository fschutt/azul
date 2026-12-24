//! The upload key of the mail server: the row of the card, the sheet where it is typed, the question before it
//! is taken away, and the work.
//!
//! The key is typed once and goes to the server over SSH, where it is sealed ([`server_key`]). This computer
//! keeps the last four characters of its id, so that a person can tell which key at the storage is meant. The
//! server tries the key before it is kept: a key that the storage refuses, or that may do more than add mail
//! copies, is taken off again and the one before goes on.

use azul::prelude::*;
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    drive_setup::endpoint_of,
    limits::Limits,
    server_key::{self, KeyNote, UploadKey},
    ssh::Target,
    stalwart_plan::Secret,
    words::Words,
};

use crate::{
    ws::{Field, Services, Ws},
    ws_actions::{work, Effect},
    ws_commands::{card_bar, BUSY},
    ws_drive::{act, all_done, close_sheet, mail_server_id, refused, DriveAct, DriveField, DriveSheet, Job},
    ws_group_sheets::said,
    ws_jobs::{Next, WsJob},
    ws_look::{self, button, controls, danger, dot, field, heading, muted, plain, primary, secret_field},
};

/// The key the mail server has, when it has one.
pub(crate) fn note_of(ws: &Ws) -> Option<&KeyNote> {
    let server = mail_server_id(ws)?;
    ws.workspace.drive.upload.as_ref().filter(|note| note.server == server)
}

// ---- the work ----

/// What is done with the key.
#[derive(Clone)]
pub(crate) enum KeyWork {
    Give(UploadKey),
    Take,
}

/// One piece of work about the key.
#[derive(Clone)]
pub(crate) struct KeyJob {
    pub(crate) server: String,
    pub(crate) target: Target,
    pub(crate) what: KeyWork,
    pub(crate) services: Services,
}

/// What came of it. The key is not in it.
#[derive(Clone, Debug)]
pub(crate) enum KeyAnswer {
    Given(Result<KeyNote, Words>),
    Taken(Result<(), Words>),
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: KeyJob, limits: &Limits) -> KeyAnswer {
    let ssh = job.services.ssh.as_ref();
    match job.what {
        KeyWork::Give(key) => KeyAnswer::Given(server_key::give_key(ssh, &job.target, &key, limits).map(|()| KeyNote::of(&key, &job.server, azul_appkit::update::unix_now()))),
        KeyWork::Take => KeyAnswer::Taken(server_key::forget_key(ssh, &job.target, limits)),
    }
}

/// Puts the answer into the state. A look at the copy follows a change.
pub(crate) fn apply(ws: &mut Ws, answer: KeyAnswer) -> Next {
    let mut next = Next::default();
    ws.notice = Some(match answer {
        KeyAnswer::Given(Ok(note)) => {
            let before = ws.workspace.drive.upload.replace(note).filter(|old| Some(&old.tail) != ws.workspace.drive.upload.as_ref().map(|n| &n.tail));
            next.save = true;
            next.jobs.extend(crate::ws_sync::look_job(ws));
            match before {
                // the storage still knows the old key: only its maker can end it there
                Some(old) => Words::new("azworkspace-drive-key-changed").arg("key", old.tail),
                None => Words::new("azworkspace-drive-key-given"),
            }
        }
        KeyAnswer::Taken(Ok(())) => {
            let old = ws.workspace.drive.upload.take();
            next.save = true;
            next.jobs.extend(crate::ws_sync::look_job(ws));
            Words::new("azworkspace-drive-key-taken").arg("key", old.map(|n| n.tail).unwrap_or_default())
        }
        KeyAnswer::Given(Err(words)) | KeyAnswer::Taken(Err(words)) => words,
    });
    next
}

fn job(ws: &Ws, what: KeyWork) -> Result<WsJob, Words> {
    let (server, target) = crate::ws_sync::server_target(ws).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
    let services = ws.services_for(&server);
    Ok(WsJob::Drive(Box::new(Job::Key(Box::new(KeyJob { server, target, what, services })))))
}

// ---- what a button does ----

/// The key as typed. The texts leave the form with it.
fn typed(ws: &mut Ws) -> Result<UploadKey, Words> {
    let form = &mut ws.drafts.drive;
    let key = UploadKey {
        access_key_id: Secret::new(form.upload_id.trim()),
        secret_access_key: Secret::new(form.upload_secret.0.trim()),
        session_token: None,
        expires: None,
    };
    key.check()?;
    drop(Secret::from_string(std::mem::take(&mut form.upload_secret.0)));
    Ok(key)
}

/// "Put it on the server".
pub(crate) fn give(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    if !all_done(ws) {
        ws.notice = Some(Words::new("azworkspace-drive-key-no-link"));
        return;
    }
    match typed(ws).and_then(|key| job(ws, KeyWork::Give(key))) {
        Ok(job) => {
            close_sheet(ws);
            ws.notice = None;
            work(ws, "azworkspace-busy-drive-key", job, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// "Take it off", after the question.
pub(crate) fn take(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    match job(ws, KeyWork::Take) {
        Ok(job) => {
            close_sheet(ws);
            ws.notice = None;
            work(ws, "azworkspace-busy-drive-key", job, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// Copies the rights the key needs.
pub(crate) fn copy_rights(ws: &mut Ws, out: &mut Vec<Effect>) {
    let endpoint = endpoint_of(&ws.workspace.onboarding.storage.server).unwrap_or_default();
    match server_key::policy_text(&ws.workspace.drive.bucket, &endpoint) {
        Some(text) => {
            out.push(Effect::Copy(text));
            ws.notice = Some(Words::new("azworkspace-drive-key-rights-copied"));
        }
        None => ws.notice = Some(Words::new("azworkspace-drive-link-bad").arg("field", "bucket")),
    }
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
    let list = Commands::of("workspace-drive-key", t("azworkspace-drive-sheet-upload-key"));
    let Some(note) = note else {
        return vec![
            pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-drive-key-missing"))]).with_id("workspace-drive-key-missing"),
            card_bar(app, &list.main(press("azworkspace-drive-key-add", "workspace-drive-key-add", "key", DriveSheet::UploadKey))),
        ];
    };
    let now = azul_appkit::update::unix_now();
    let ago = ws_look::ago_seconds(now.saturating_sub(note.since));
    let ended = note.expires.is_some_and(|at| at <= now);
    vec![
        pieces::flex_row(
            "gap: 8px; align-items: center;",
            vec![dot(if ended { Level::Fail } else { Level::Ok }), plain(&t_args("azworkspace-drive-key-there", &[("key", Arg::from(note.tail.as_str())), ("ago", Arg::from(ago.as_str()))]))],
        )
        .with_id("workspace-drive-key-there"),
        // the sheet asks before the key is taken away
        card_bar(app, &list.main(press("azworkspace-drive-key-change", "workspace-drive-key-change", "key", DriveSheet::UploadKey)).danger(press("azworkspace-drive-key-take", "workspace-drive-key-take", "delete", DriveSheet::TakeKey))),
    ]
}

/// The sheet where the key is typed.
pub(crate) fn give_sheet(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let drafts = &ws.drafts.drive;
    let mut rows: Vec<Dom> = Vec::new();
    rows.extend(said(ws));
    rows.push(controls(vec![button(app, "azworkspace-drive-key-rights", "workspace-drive-key-rights", act(DriveAct::CopyRights))]));
    rows.push(field(app, Field::Drive(DriveField::UploadId), &drafts.upload_id, "azworkspace-drive-key-id", "azworkspace-drive-key-id-placeholder", "workspace-drive-key-id", "gap: 3px;"));
    rows.push(secret_field(app, Field::Drive(DriveField::UploadSecret), &drafts.upload_secret.0, "azworkspace-drive-key-secret", "azworkspace-drive-key-secret-placeholder", "workspace-drive-key-secret", "gap: 3px;"));
    rows.push(foot(app, primary(app, "azworkspace-drive-key-go", "workspace-drive-key-go", act(DriveAct::GiveKey))));
    rows
}

/// The question before the key is taken off the server.
pub(crate) fn take_sheet(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![heading(&t("azworkspace-drive-sheet-take-key")), plain(&t("azworkspace-drive-key-take-lead"))];
    rows.extend(said(ws));
    if let Some(note) = note_of(ws) {
        rows.push(muted(&t_args("azworkspace-drive-key-end-it", &[("key", Arg::from(note.tail.as_str()))])));
    }
    rows.push(foot(app, danger(app, "azworkspace-drive-key-take", "workspace-drive-key-take-go", act(DriveAct::TakeKey))));
    rows
}

fn foot(app: &RefAny, go: Dom) -> Dom {
    controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DriveAct::Back)), go])
}

#[cfg(test)]
#[path = "ws_drive_key_test.rs"]
mod ws_drive_key_test;
