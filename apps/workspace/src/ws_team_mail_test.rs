use std::{path::PathBuf, sync::{Arc, Mutex}};

use azworkspace_core::{
    admin_model::{self, Mailbox, StorageAnswer},
    mail_back::Copies,
    server_key::KeyNote,
};

use super::*;
use crate::{ws::Services, ws_jobs, ws_mail_back::MailCopies};

/// A drive that keeps what it is told, or has no sign-in for work that nobody asked for.
#[derive(Default)]
struct Drive {
    files: Mutex<Vec<(CopyAsk, SettingsFile)>>,
    asks_first: bool,
    /// What another administrator wrote.
    there: Option<Vec<u8>>,
}

impl MailCopies for Drive {
    fn open(&self, _ask: &CopyAsk) -> Outcome<Box<dyn Copies>> {
        Err(Words::new("azworkspace-back-storage"))
    }

    fn tell(&self, job: &TellJob) -> Outcome<bool> {
        if self.asks_first && !job.ask_person {
            return Err(Words::new("azworkspace-back-sign-in"));
        }
        let missing = self.there.as_ref().map_or(0, |there| job.takes_away(there));
        if missing > 0 {
            return Err(others(missing));
        }
        self.files.lock().unwrap().push((job.ask.clone(), job.file.clone()));
        Ok(true)
    }
}

fn window(drive: Drive) -> (Ws, Arc<Drive>) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    let drive = Arc::new(drive);
    ws.services.copies = drive.clone();
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.example.org".into(), drive: "d_team".into() };
    ws.workspace.drive.bucket = "d-team".into();
    ws.workspace.drive.region = "auto".into();
    let server = ws.workspace.servers[0].id.clone();
    ws.workspace.drive.upload = Some(KeyNote { tail: "0001".into(), server, since: 1, expires: None });
    for person in &mut ws.workspace.people {
        person.mail.as_mut().unwrap().mailbox = Mailbox::Yes;
    }
    (ws, drive)
}

fn done(ws: &mut Ws, job: Option<WsJob>) -> bool {
    let Some(job) = job else { return false };
    let ws_jobs::WsResult::Drive(answer) = ws_jobs::run(job, &ws.limits) else { panic!("another answer") };
    let _next = crate::ws_drive::apply(ws, *answer);
    true
}

/// AzMail's own reader takes the file, for each person with a mailbox, and nothing is written twice.
#[test]
fn the_drive_names_the_server_and_the_mailboxes_once() {
    let (mut ws, drive) = window(Drive::default());
    let first = job(&mut ws);
    assert!(done(&mut ws, first));
    let files = drive.files.lock().unwrap().clone();
    let (ask, file) = &files[0];
    assert_eq!((ask.drive.as_str(), ask.bucket.as_str(), file.path.as_str()), ("d_team", "d-team", ".azlin/mail/settings/server.json"));
    let read = azmail_core::server_settings::ServerSettings::parse(&file.bytes).expect("AzMail reads it");
    for address in ws.workspace.people.iter().filter(|p| p.mail.as_ref().is_some_and(|mail| mail.is_at(&read.domain))).filter_map(|p| p.address()) {
        assert!(read.mailbox(&address).is_some(), "{address}");
    }
    assert!(job(&mut ws).is_none(), "it says nothing new");
    ws.workspace.people[0].mail.as_mut().unwrap().mailbox = Mailbox::No;
    let changed = job(&mut ws);
    assert!(done(&mut ws, changed));
    let last = drive.files.lock().unwrap().last().unwrap().1.clone();
    let read = azmail_core::server_settings::ServerSettings::parse(&last.bytes).unwrap();
    assert!(read.mailbox(&ws.workspace.people[0].address().unwrap()).is_none(), "who has no mailbox is not in it");
}

/// Work that nobody asked for asks the keyring nothing: the page says what is missing, and the button does it.
#[test]
fn a_keyring_that_would_ask_waits_for_the_button() {
    let (mut ws, drive) = window(Drive { asks_first: true, ..Drive::default() });
    let by_itself = job(&mut ws);
    assert!(done(&mut ws, by_itself));
    assert_eq!(ws.team_mail.problem.as_ref().map(|w| w.key.as_str()), Some("azworkspace-back-sign-in"));
    assert!(drive.files.lock().unwrap().is_empty());
    let pressed = made(&mut ws, true);
    assert!(done(&mut ws, pressed));
    assert!(ws.team_mail.problem.is_none() && drive.files.lock().unwrap().len() == 1);
}

/// Without the copy to the drive AzMail reads the mail from the server: the drive says nothing.
#[test]
fn a_drive_without_the_copy_is_told_nothing() {
    let (mut ws, _drive) = window(Drive::default());
    ws.workspace.drive.upload = None;
    assert!(job(&mut ws).is_none() && ws.team_mail.problem.is_none());
}

/// What the drive was told is in the saved workspace: a new start looks once whether it is there still, and a drive that
/// cannot be asked then is no reason for a card.
#[test]
fn a_new_start_looks_once_and_knows_what_the_drive_was_told() {
    let (mut ws, drive) = window(Drive::default());
    let first = job(&mut ws);
    assert!(done(&mut ws, first));
    let saved = ws.workspace.clone();
    let (mut again, _) = window(Drive { asks_first: true, ..Drive::default() });
    again.workspace = saved;
    let look = job(&mut again);
    assert!(done(&mut again, look));
    assert!(again.team_mail.problem.is_none() && job(&mut again).is_none());
    let text = String::from_utf8(drive.files.lock().unwrap()[0].1.bytes.clone()).unwrap();
    assert!(!text.contains("\"name\""), "the names of the people are not in it: {text}");
}

/// Another administrator's file names somebody this workspace does not know: only the button writes over it.
#[test]
fn mailboxes_of_another_administrator_go_only_with_the_button() {
    let limits = Limits::default();
    let (ws, _) = window(Drive::default());
    let domain = mail_domain_of(&ws, &ws.workspace.servers[0].id.clone()).unwrap();
    let theirs = MailServerSettings::for_domain(&domain, MailMode::Drive, vec![MailServerSettings::login(&format!("only.theirs@{domain}"), None)], &limits).unwrap();
    let there = Some(mail_settings_file(&theirs, &limits).unwrap().bytes);
    let (mut ws, drive) = window(Drive { there, asks_first: true, ..Drive::default() });
    let by_itself = job(&mut ws);
    assert!(done(&mut ws, by_itself));
    let pressed = made(&mut ws, true);
    assert!(done(&mut ws, pressed));
    assert_eq!(ws.team_mail.problem.as_ref().map(|w| w.key.as_str()), Some(OTHERS), "the first press was about the sign-in");
    assert!(drive.files.lock().unwrap().is_empty());
    let again = made(&mut ws, true);
    assert!(done(&mut ws, again));
    assert!(ws.team_mail.problem.is_none() && drive.files.lock().unwrap().len() == 1);
}

/// A problem goes when there is nothing left to say.
#[test]
fn the_card_goes_with_the_copy() {
    let (mut ws, _) = window(Drive { asks_first: true, ..Drive::default() });
    let by_itself = job(&mut ws);
    assert!(done(&mut ws, by_itself) && ws.team_mail.problem.is_some());
    ws.workspace.drive.upload = None;
    assert!(job(&mut ws).is_none() && ws.team_mail.problem.is_none());
}
