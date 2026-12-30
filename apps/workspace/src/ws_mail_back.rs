//! "Bring back": the copies of a mailbox out of the drive and into the mailbox on the server.
//!
//! This computer opens the drive with the sign-in and the key that AzDrive keeps in the keyring here; without
//! them the person is told to open the drive in AzDrive first. The sign-in is read and used as it is: this app
//! never renews it, so it cannot take a token away from the app that owns it. What the server gets is mail for
//! the mailbox that is brought back, with orders ([`crate::ws_orders`]); neither the key nor the sign-in goes there.

use std::sync::Arc;

use azul::prelude::*;
use azul_appkit::{commands::Command, l10n::t};
use azmail_core::{
    azlin::AzlinSession,
    mail_drive::{self, SettingsPut},
    mail_restore,
};
use azul_storage::{
    config::keyring_key,
    keyring::{KeyringError, KeyringStore, Protection},
    Drive, DriveError,
};
use azul_storage_azul::azul_transport::AzulTransport;
use azworkspace_core::{
    drive_setup::endpoint_of,
    server_orders::drive::{Back, Batch, Copies, GoOn},
    words::{Outcome, Words},
};

use crate::{
    ws::{Busy, Services, Ws},
    ws_actions::{work, Act, Effect},
    ws_commands::BUSY,
    ws_drive::{act, close_sheet, refused, Answer, DriveAct, Job},
    ws_group_sheets::said,
    ws_jobs::{Next, WsJob, WsResult},
    ws_look::{button, controls, plain, primary},
    ws_orders::Way,
    ws_team_mail::TellJob,
};

/// The bytes of one batch.
const BATCH_BYTES: u64 = mail_restore::BATCH_BYTES;

/// Which copies are asked for, and where the drive is.
#[derive(Clone, Debug)]
pub(crate) struct CopyAsk {
    pub(crate) drive: String,
    pub(crate) endpoint: String,
    pub(crate) region: String,
    pub(crate) bucket: String,
    pub(crate) address: String,
}

/// Opens the copies of a mailbox. Blocking.
pub(crate) trait MailCopies: Send + Sync {
    /// # Errors
    ///
    /// This computer has no sign-in or no key of the drive, or the storage did not answer.
    fn open(&self, ask: &CopyAsk) -> Outcome<Box<dyn Copies>>;

    /// Puts a settings file for AzMail into the drive (`crate::ws_team_mail`): `false` when it is there already.
    ///
    /// # Errors
    ///
    /// As [`MailCopies::open`]; the drive names mailboxes this workspace does not know ([`crate::ws_team_mail::others`]).
    fn tell(&self, job: &TellJob) -> Outcome<bool>;
}

// ---- the drive ----

/// The copies in the drive, opened with what AzDrive keeps in the keyring of this computer.
pub(crate) struct DriveCopies {
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The same, which never shows a question.
    pub(crate) quiet: Arc<dyn KeyringStore>,
}

/// The keyring of this computer as AzDrive left it: read, and never written. Opening a drive can finish a key
/// change that was cut off and keep the new key; that is AzDrive's to do.
struct ReadOnly(Arc<dyn KeyringStore>);

impl KeyringStore for ReadOnly {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.0.get(key)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }

    fn protection(&self) -> Protection {
        self.0.protection()
    }

    fn hold(&self, key: &str) -> Result<azul_storage::lock::HeldLock, KeyringError> {
        self.0.hold(key)
    }
}

/// The words of a drive that did not open or answer.
fn drive_words(e: &DriveError) -> Words {
    match e {
        DriveError::Transport(_) | DriveError::NotArrived { .. } => Words::new("azworkspace-sync-code-storage-down"),
        DriveError::Locked { .. } | DriveError::KeyRefused { .. } => Words::new("azworkspace-back-no-key"),
        DriveError::Denied { .. } => Words::new("azworkspace-back-sign-in"),
        DriveError::InvalidKey { .. }
        | DriveError::NotFound { .. }
        | DriveError::InvalidRange { .. }
        | DriveError::Service(_)
        | DriveError::Io(_)
        | DriveError::Protocol(_)
        | DriveError::Unsupported(_)
        | DriveError::InvalidConfig(_)
        | DriveError::Conflict { .. }
        | DriveError::Corrupt { .. }
        | DriveError::Cancelled => Words::new("azworkspace-back-storage"),
    }
}

/// The sign-in of the drive as AzDrive keeps it, when it still works.
fn session_of(keyring: &dyn KeyringStore, ask: &CopyAsk) -> Outcome<AzlinSession> {
    let sign_in = || Words::new("azworkspace-back-sign-in");
    let text = keyring.get(&keyring_key(&ask.drive)).map_err(|_| Words::new("azworkspace-back-keyring"))?.ok_or_else(sign_in)?;
    let mut session = AzlinSession::from_secret(&text, &ask.drive);
    if session.drive_id != ask.drive {
        return Err(sign_in());
    }
    // AzDrive's entry does not say where the drive is: the workspace knows
    session.endpoint.clone_from(&ask.endpoint);
    session.region.clone_from(&ask.region);
    session.bucket.clone_from(&ask.bucket);
    session.path_style = true;
    if session.is_valid_at(azul_appkit::update::unix_now()) {
        Ok(session)
    } else {
        Err(sign_in())
    }
}

/// The poison pill of the decoders, as AzMail and AzDrive name their folder: a file of a member of the
/// drive that ended this program three times is refused by name and not read again.
fn name_the_pill_folder() {
    let cache = azul::file::FilePath::get_cache_dir().into_option();
    let folder = cache
        .map(|dir| std::path::PathBuf::from(dir.inner.as_str()))
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join("AzWorkspace").join("analysis"));
    azul_storage::crypto::codec::set_analysis_marker_dir(folder);
}

/// The Azlin drive `ask`, opened with the sign-in that AzDrive keeps on this computer. The keyring is only read. Blocking.
///
/// # Errors
///
/// This computer has no sign-in or no key of the drive, or the storage did not answer.
pub(crate) fn open_drive(keyring: &Arc<dyn KeyringStore>, ask: &CopyAsk) -> Outcome<Arc<dyn Drive>> {
    let keyring: Arc<dyn KeyringStore> = Arc::new(ReadOnly(keyring.clone()));
    let session = session_of(keyring.as_ref(), ask)?;
    name_the_pill_folder();
    mail_drive::open(&session, None, Box::new(AzulTransport::azlin("AzWorkspace")), keyring).map_err(|e| drive_words(&e))
}

impl MailCopies for DriveCopies {
    fn open(&self, ask: &CopyAsk) -> Outcome<Box<dyn Copies>> {
        let keyring: Arc<dyn KeyringStore> = Arc::new(ReadOnly(self.keyring.clone()));
        let session = session_of(keyring.as_ref(), ask)?;
        let transport = || Box::new(AzulTransport::azlin("AzWorkspace"));
        name_the_pill_folder();
        // what came in just before the loss is still sealed in the drop folder: it is filed first, or said
        let filed = mail_drive::receive_drops(&session, None, transport(), keyring.as_ref()).map_err(|e| drive_words(&e))?;
        if filed.waiting.is_some() {
            return Err(Words::new("azworkspace-back-no-key"));
        }
        let drive = mail_drive::open(&session, None, transport(), keyring).map_err(|e| drive_words(&e))?;
        let messages = mail_restore::list(drive.as_ref(), &ask.address).map_err(|e| drive_words(&e))?;
        Ok(Box::new(FromDrive { total: messages.len() as u64, left: messages.into(), drive }))
    }

    fn tell(&self, job: &TellJob) -> Outcome<bool> {
        let keyring = ReadOnly(if job.ask_person { self.keyring.clone() } else { self.quiet.clone() });
        let session = session_of(&keyring, &job.ask)?;
        let transport = Box::new(AzulTransport::azlin("AzWorkspace"));
        let missing = std::cell::Cell::new(0);
        let keep = |there: &[u8]| {
            missing.set(job.takes_away(there));
            missing.get() > 0
        };
        match mail_drive::write_settings_file(&session, None, transport, &job.file.path, &job.file.bytes, &keep) {
            Ok(SettingsPut::Kept) => Err(crate::ws_team_mail::others(missing.get())),
            Ok(put) => Ok(put == SettingsPut::Written),
            Err(e) => Err(drive_words(&e)),
        }
    }
}

/// The messages of one mailbox, read as they are asked for.
struct FromDrive {
    drive: Arc<dyn Drive>,
    total: u64,
    left: std::collections::VecDeque<mail_restore::Kept>,
}

impl Copies for FromDrive {
    fn total(&self) -> u64 {
        self.total
    }

    fn next_batch(&mut self) -> Outcome<Option<Batch>> {
        let batch = mail_restore::next_batch(self.drive.as_ref(), &mut self.left, BATCH_BYTES).map_err(|e| drive_words(&e))?;
        Ok(batch.map(|b| Batch { frames: b.bytes, messages: b.messages }))
    }
}

/// The copies of a sample run: three made-up messages.
pub(crate) struct SampleCopies;

struct Few(Vec<Batch>);

impl Copies for Few {
    fn total(&self) -> u64 {
        3
    }

    fn next_batch(&mut self) -> Outcome<Option<Batch>> {
        Ok(self.0.pop())
    }
}

impl MailCopies for SampleCopies {
    fn open(&self, _ask: &CopyAsk) -> Outcome<Box<dyn Copies>> {
        Ok(Box::new(Few(vec![Batch { frames: b"sample".to_vec(), messages: 3 }])))
    }

    fn tell(&self, _job: &TellJob) -> Outcome<bool> {
        Ok(false)
    }
}

// ---- the work ----

/// A mailbox that is brought back.
#[derive(Clone)]
pub(crate) struct BackJob {
    pub(crate) way: Way,
    pub(crate) ask: CopyAsk,
    pub(crate) services: Services,
}

/// How far it is, or what came of it.
#[derive(Clone, Debug)]
pub(crate) enum BackAnswer {
    /// This many messages of so many.
    Going(u64, u64),
    Done { address: String, result: Result<Back, Words> },
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: BackJob, emit: &mut dyn FnMut(WsResult)) -> BackAnswer {
    let result = job.services.copies.open(&job.ask).and_then(|mut copies| {
        if copies.total() == 0 {
            return Err(Words::new("azworkspace-back-nothing"));
        }
        let mut told = |back: Back, total: u64| {
            emit(WsResult::Drive(Box::new(Answer::Back(BackAnswer::Going(back.done(), total)))));
            GoOn::Yes
        };
        job.way.give(|door, at| door.bring_back(at, &job.ask.address, copies.as_mut(), &mut told))
    });
    job.way.tell(emit);
    BackAnswer::Done { address: job.ask.address, result }
}

/// Puts the answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: BackAnswer) -> Next {
    match answer {
        BackAnswer::Going(done, total) => {
            ws.busy = Some(Busy { words: Words::new("azworkspace-busy-back").arg("done", done).arg("total", total) });
            Next::default()
        }
        BackAnswer::Done { address, result } => {
            let mut next = Next::default();
            ws.notice = Some(match result {
                Ok(back) if back.failed > 0 => Words::new("azworkspace-back-some").arg("address", address).arg("count", back.failed),
                Ok(back) => Words::new("azworkspace-back-done").arg("address", address).arg("count", back.restored + back.present),
                Err(words) => words,
            });
            next.jobs.extend(crate::ws_sync::look_job(ws));
            next
        }
    }
}

/// Where the drive of the team is; `address`: whose copies are asked for.
pub(crate) fn ask_of(ws: &Ws, address: String) -> Outcome<CopyAsk> {
    let storage = &ws.workspace.onboarding.storage;
    let ask = CopyAsk {
        drive: storage.drive.trim().to_string(),
        endpoint: endpoint_of(&storage.server)?,
        region: ws.workspace.drive.region.clone(),
        bucket: ws.workspace.drive.bucket.clone(),
        address,
    };
    if ask.bucket.is_empty() {
        return Err(Words::new("azworkspace-drive-needs-key"));
    }
    Ok(ask)
}

/// "Bring back", after the question.
pub(crate) fn start(ws: &mut Ws, out: &mut Vec<Effect>) {
    if refused(ws) {
        return;
    }
    let made = (|| {
        let address = ws.drive_ui.back.clone().ok_or_else(|| Words::new("azworkspace-sync-nothing"))?;
        let (server, way) = crate::ws_sync::server_way(ws).ok_or_else(|| Words::new("azworkspace-sync-needs-server"))?;
        let ask = ask_of(ws, address)?;
        Ok(BackJob { way, ask, services: ws.services_for(&server) })
    })();
    match made {
        Ok(job) => {
            close_sheet(ws);
            ws.drive_ui.back = None;
            ws.notice = None;
            work(ws, "azworkspace-busy-back-start", WsJob::Drive(Box::new(Job::Back(Box::new(job)))), out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

// ---- what is shown ----

/// The command of one mailbox.
pub(crate) fn ask(ws: &Ws, address: &str, id: &str) -> Command<Act> {
    Command::new(id, "azworkspace-back-ask", "restore", act(DriveAct::AskBack(address.to_string())))
        .held_while(!ws.may_change_drive(), "azworkspace-drive-not-allowed")
        .held_while(ws.running > 0, BUSY)
}

/// The question.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let address = ws.drive_ui.back.as_deref().unwrap_or_default();
    let mut rows = vec![plain(address).with_id("workspace-back-address"), plain(&t("azworkspace-back-mailbox-first"))];
    rows.extend(said(ws));
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DriveAct::Back)),
        primary(app, "azworkspace-back-go", "workspace-back-go", act(DriveAct::BringBack)),
    ]));
    rows
}

#[cfg(test)]
#[path = "ws_mail_back_test.rs"]
mod ws_mail_back_test;
