//! The line with which a mail server gets its place in the drive of the team: the form where a person pastes it, and what comes out of it.
//!
//! ```text
//! this app asks the server for its public key                         ("Get server key", an order)
//! the person, on a computer that is signed in to the drive:
//!     echo SENDER=... | azdrive cloud mail-server - --out mail-copy.txt --domain example.org
//! the person pastes the line of mail-copy.txt here
//!     -> where the copies go: kept in the workspace, and no secret
//!     -> a key for this server alone: it goes to the server with the last order of the run, and stays in no file here
//! ```
//!
//! The team drive lets the server put sealed mail into one file request and nothing else, so this app needs no key of the drive for it.
//!
//! A server that copies already keeps its file request when a new line is made for it (`azdrive` sees to that). So a second paste changes the key, and mail
//! that waits on the server still goes where it was meant to go.

use azlin_deliver::{
    dropfile::Dropped,
    proof::Place,
    setup::{NoSetUp, SetUp},
};
use azul::prelude::*;
use azul_appkit::l10n::{t, t_args, Arg};
use azworkspace_core::{
    dns::normalize_name,
    mail_setup::triple_of,
    server_files::{chosen_binary, ServerBinary},
    server_orders::drive::{Base64, Cluster, Drive, Key, Number, Root, SecretText, StorageText},
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Services, Ws},
    ws_actions::{work, Effect},
    ws_drive::{act, mail_server_id, pinned_list, refused, DriveAct, DriveField, Job},
    ws_group_sheets::said,
    ws_jobs::{mail_domain_of, Next, WsJob, WsResult},
    ws_look::{button, controls, field, muted, plain, primary, secret_field},
    ws_orders::Way,
};

/// The most characters that the field takes. A line has about 4,000.
pub(crate) const LINE_MAX: usize = 16 * 1024;

// ---- the line ----

/// Where the copies go, and the key of the server.
///
/// # Errors
///
/// `azworkspace-drive-line-bad` with `why`: `other`, `newer` or `damaged`.
pub(crate) fn read(line: &str) -> Outcome<(Drive, Key)> {
    let bad = |why: &str| Words::new("azworkspace-drive-line-bad").arg("why", why);
    let set_up = SetUp::read(line).map_err(|no| {
        bad(match no {
            NoSetUp::OtherText => "other",
            NoSetUp::Newer => "newer",
            NoSetUp::Damaged => "damaged",
        })
    })?;
    orders_of(set_up).ok_or_else(|| bad("damaged"))
}

/// The same in the types of the orders. `None`: a part is longer than an order takes.
fn orders_of(set_up: SetUp) -> Option<(Drive, Key)> {
    let SetUp { storage, drop, account, member, key } = set_up;
    let seal_to = Base64::try_from(drop.key_text()).ok()?;
    let Dropped { place: Place { anchors, space, request }, key: _ } = drop;
    let number = |digits: String| Number::try_from(digits).ok();
    let drive = Drive {
        storage: StorageText::try_from(storage).ok()?,
        cluster: Cluster::try_from(anchors.cluster?).ok()?,
        root: Root::try_from(anchors.root.to_string()).ok()?,
        space: number(space.to_string())?,
        request: number(request.to_string())?,
        seal_to,
    };
    let key = Key { account: number(account.to_string())?, member: number(member.to_string())?, key: SecretText::new(key.as_str().to_owned()) };
    key.check().ok()?;
    Some((drive, key))
}

// ---- the key with which the server signs ----

/// The public key of a mail server, as it was asked for since the app started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sender {
    pub(crate) server: String,
    pub(crate) key: Base64,
}

/// What the person runs on a computer that is signed in to the drive. The key is public, and its letters mean nothing to a shell; so do those of the
/// domain, for `normalize_name` lets no others through. With the domain everybody's AzMail finds the server, which is at `mail.<domain>`.
pub(crate) fn command(sender: &Sender, domain: Option<&str>) -> String {
    let domain = domain.map(|domain| format!(" --domain {domain}")).unwrap_or_default();
    format!("echo SENDER={} | azdrive cloud mail-server - --out mail-copy.txt{domain}", sender.key.as_str())
}

/// The key of the mail server of today, when it is known.
fn sender_of(ws: &Ws) -> Option<&Sender> {
    let server = mail_server_id(ws)?;
    ws.drive_ui.sender.as_ref().filter(|sender| sender.server == server)
}

/// Asks the server for it. The program that makes the key goes there first.
#[derive(Clone)]
pub(crate) struct SenderJob {
    server: String,
    way: Way,
    binaries: Vec<ServerBinary>,
    services: Services,
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: SenderJob, emit: &mut dyn FnMut(WsResult)) -> Outcome<Sender> {
    let SenderJob { server, way, binaries, services } = job;
    let key = triple_of(&way).and_then(|triple| chosen_binary(&binaries, triple)).and_then(|binary| {
        way.give(|door, at| door.bring_drive(at, binary, services.http.as_ref()))?;
        way.give(|door, at| door.show_sender(at))
    });
    way.tell(emit);
    Ok(Sender { server, key: key? })
}

/// Puts the answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Outcome<Sender>) -> Next {
    match answer {
        Ok(sender) => ws.drive_ui.sender = Some(sender),
        Err(words) => ws.notice = Some(words),
    }
    Next::default()
}

/// "Get server key".
pub(crate) fn ask(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    let made = (|| {
        let (server, way) = crate::ws_sync::server_way(ws).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
        if !ws.workspace.server(&server).is_some_and(|s| s.install.finished()) {
            return Err(Words::new("azworkspace-drive-needs-mail"));
        }
        Ok(SenderJob { services: ws.services_for(&server), binaries: pinned_list()?, server, way })
    })();
    match made {
        Ok(job) => {
            ws.notice = None;
            work(ws, "azworkspace-busy-drive-sender", WsJob::Drive(Box::new(Job::Sender(Box::new(job)))), out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// "Copy command".
pub(crate) fn copy(ws: &mut Ws, out: &mut Vec<Effect>) {
    let domain = mail_server_id(ws).and_then(|server| mail_domain_of(ws, &server));
    let domain = domain.and_then(|domain| normalize_name(&domain, &ws.limits).ok());
    if let Some(command) = sender_of(ws).map(|sender| command(sender, domain.as_deref())) {
        out.push(Effect::CopySays(command, Words::new("azworkspace-drive-command-copied")));
    }
}

// ---- what stops the copying ----

/// The words of a code that `azdrive` or the program that reads the mail prints about the file request, the key or the servers of the storage. `None` for
/// every other code.
pub(crate) fn code_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "storage-other" => "azworkspace-sync-code-storage-other",
        "request-missing" | "request-over" | "request-full" | "other-sender" => "azworkspace-sync-code-request",
        // the key of a request never changes, so somebody gave the server one of his own
        "request-key-changed" => "azworkspace-sync-code-request-key",
        "key-missing" | "key-unreadable" | "key-bad" => "azworkspace-sync-code-credentials",
        "program-too-old" | "map-needs-update" => "azworkspace-sync-code-update",
        "map-not-signed" | "map-old" | "map-two-with-one-number" => "azworkspace-sync-code-map",
        _ => return None,
    })
}

// ---- the form ----

/// The rows of the form: the command for the other computer, the line that came out of it, and what a drive from before needs.
pub(crate) fn form(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let drafts = &ws.drafts.drive;
    let mut rows: Vec<Dom> = Vec::new();
    rows.extend(said(ws));
    if sender_of(ws).is_some() {
        rows.push(plain(&t("azworkspace-drive-command")).with_id("workspace-drive-command"));
        rows.push(controls(vec![button(app, "azworkspace-drive-command-copy", "workspace-drive-command-copy", act(DriveAct::CopyCommand))]));
    } else {
        rows.push(controls(vec![button(app, "azworkspace-drive-sender-ask", "workspace-drive-sender-ask", act(DriveAct::AskSender))]));
    }
    rows.push(secret_field(app, Field::Drive(DriveField::Line), &drafts.line.0, "azworkspace-drive-line", "azworkspace-drive-line-placeholder", "workspace-drive-line", "gap: 3px;"));
    if let Some(short) = ws.workspace.drive.request_short() {
        rows.push(muted(&t_args("azworkspace-drive-line-kept", &[("request", Arg::from(short.as_str()))])).with_id("workspace-drive-line-kept"));
    }
    rows.push(field(app, Field::Drive(DriveField::Bucket), &drafts.bucket, "azworkspace-drive-bucket", "azworkspace-drive-bucket-placeholder", "workspace-drive-bucket", "gap: 3px;"));
    rows.push(field(app, Field::Drive(DriveField::Region), &drafts.region, "azworkspace-drive-region", "azworkspace-drive-region-placeholder", "workspace-drive-region", "gap: 3px;"));
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DriveAct::Back)),
        primary(app, "azworkspace-drive-save", "workspace-drive-save", act(DriveAct::Save)),
    ]));
    rows
}

#[cfg(test)]
#[path = "ws_mail_copy_test.rs"]
mod ws_mail_copy_test;
