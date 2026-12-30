use std::{path::PathBuf, sync::Mutex};

use azul_storage::{config::keyring_key, keyring::MemoryKeyring};
use azworkspace_core::{
    admin_model::{self, StorageAnswer},
    limits::Limits,
};

use super::*;
use crate::{
    ws::Sheet,
    ws_actions,
    ws_drive::DriveSheet,
    ws_e2e::{made_key, press},
    ws_e2e_drive::line_of_nobody,
};

/// Copies that remember what they were asked for, or that say why there are none.
struct Told {
    asks: Mutex<Vec<CopyAsk>>,
    refuse: Option<&'static str>,
}

impl MailCopies for Told {
    fn open(&self, ask: &CopyAsk) -> Outcome<Box<dyn Copies>> {
        self.asks.lock().expect("the asks").push(ask.clone());
        match self.refuse {
            Some(key) => Err(Words::new(key)),
            None => SampleCopies.open(ask),
        }
    }

    fn tell(&self, job: &TellJob) -> Outcome<bool> {
        SampleCopies.tell(job)
    }
}

fn window(refuse: Option<&'static str>) -> (Ws, Arc<Told>, String) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.example.org".to_string(), drive: " d_team ".to_string() };
    let told = Arc::new(Told { asks: Mutex::new(Vec::new()), refuse });
    ws.services.copies = told.clone();
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "d-team".to_string();
    ws.drafts.drive.line.0 = line_of_nobody([0, 1]);
    let _saved = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    let anna = ws.workspace.people.first().and_then(admin_model::Person::address).expect("a person");
    (ws, told, anna)
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

#[test]
fn a_mailbox_comes_back_after_the_question_and_the_window_says_how_many() {
    let (mut ws, told, anna) = window(None);
    press(&mut ws, act(DriveAct::AskBack(anna.clone())));
    assert_eq!(ws.sheet, Sheet::Drive(DriveSheet::BringBack));
    assert!(told.asks.lock().expect("the asks").is_empty(), "nothing happens before the question is answered");
    press(&mut ws, act(DriveAct::BringBack));
    assert_eq!((notice(&ws), ws.notice.as_ref().and_then(|w| w.get("count"))), (Some("azworkspace-back-done"), Some("3")));
    let asks = told.asks.lock().expect("the asks");
    assert_eq!((asks[0].drive.as_str(), asks[0].endpoint.as_str(), asks[0].bucket.as_str(), &asks[0].address), ("d_team", "https://storage.example.org", "d-team", &anna));
    assert_eq!((ws.running, ws.drive_ui.back.is_none()), (0, true));
}

#[test]
fn a_drive_that_cannot_be_opened_says_why_and_a_member_may_not_start() {
    let (mut ws, _told, anna) = window(Some("azworkspace-back-sign-in"));
    press(&mut ws, act(DriveAct::AskBack(anna.clone())));
    press(&mut ws, act(DriveAct::BringBack));
    assert_eq!(notice(&ws), Some("azworkspace-back-sign-in"));
    let (mut ws, told, anna) = window(None);
    press(&mut ws, act(DriveAct::AskBack(anna)));
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone());
    assert!(ws_actions::reduce(&mut ws, act(DriveAct::BringBack)).is_empty());
    assert_eq!(notice(&ws), Some("azworkspace-drive-not-allowed"));
    assert!(told.asks.lock().expect("the asks").is_empty());
}

fn ask() -> CopyAsk {
    CopyAsk { drive: "d_team".to_string(), endpoint: "https://storage.example.org".to_string(), region: "auto".to_string(), bucket: "d-team".to_string(), address: "anna@example.org".to_string() }
}

/// The entry as AzDrive writes it: no word of where the drive is.
fn entry(drive: &str, expires: u64) -> String {
    serde_json::json!({ "drive_id": drive, "drive_token": "dt_x", "access_key_id": "AZT1", "secret_access_key": "s", "session_token": "t", "expires_at": expires }).to_string()
}

#[test]
fn the_sign_in_of_azdrive_is_used_while_it_works_and_never_changed() {
    let keyring = MemoryKeyring::new();
    let words = |keyring: &MemoryKeyring| session_of(keyring, &ask()).map(|_| ()).unwrap_err().key;
    assert_eq!(words(&keyring), "azworkspace-back-sign-in");
    let now = azul_appkit::update::unix_now();
    keyring.set(&keyring_key("d_team"), &entry("d_team", now + 7200)).expect("kept");
    let session = session_of(&keyring, &ask()).expect("a sign-in");
    let config = session.s3_config(None);
    assert_eq!((config.endpoint.as_str(), config.bucket.as_str(), config.region.as_str()), ("https://storage.example.org", "d-team", "auto"));
    assert_eq!(keyring.get(&keyring_key("d_team")).expect("read"), Some(entry("d_team", now + 7200)), "the entry is AzDrive's");
    // run out, or of another drive
    keyring.set(&keyring_key("d_team"), &entry("d_team", now)).expect("kept");
    assert_eq!(words(&keyring), "azworkspace-back-sign-in");
    keyring.set(&keyring_key("d_team"), &entry("d_other", now + 7200)).expect("kept");
    assert_eq!(words(&keyring), "azworkspace-back-sign-in");
}

/// Opening a drive may want to finish a key change of AzDrive and keep the new key. Not from here.
#[test]
fn the_keyring_of_azdrive_is_read_and_never_written() {
    let theirs: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    theirs.set("a", "kept").expect("kept");
    let ours = ReadOnly(theirs.clone());
    assert_eq!(ours.get("a").expect("read").as_deref(), Some("kept"));
    assert!(ours.set("a", "other").is_err() && ours.set("b", "new").is_err() && ours.delete("a").is_err());
    assert_eq!((theirs.get("a").expect("read").as_deref(), theirs.get("b").expect("read")), (Some("kept"), None));
}
