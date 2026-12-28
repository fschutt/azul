use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use azworkspace_core::{
    admin_model::{self, StorageAnswer},
    ssh::{HostKey, Output, SshTransport},
    words::Outcome,
};

use super::*;
use crate::{
    has_id,
    ws::Sheet,
    ws_actions::{self, Act},
    ws_e2e::{made_key, press},
    ws_e2e_drive::MADE_UP_KEY,
    ws_fakes::SampleSsh,
    ws_nav::Section,
};

/// The sample server, with every script it was given.
struct Writing {
    inner: SampleSsh,
    scripts: Mutex<Vec<String>>,
}

impl SshTransport for Writing {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.inner.scan_host_key(host, port)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().expect("the scripts").push(script.to_string());
        self.inner.run(target, script, timeout)
    }
}

const SECRET: &str = "a-secret-that-is-nobodys";

/// The window on the Sync tab; `steps`: the four steps are done.
fn window(steps: bool) -> (Ws, Arc<Writing>) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.example.org".to_string(), drive: "team-drive".to_string() };
    let ssh = Arc::new(Writing { inner: SampleSsh::default(), scripts: Mutex::new(Vec::new()) });
    ws.services.ssh = ssh.clone();
    ws.open_section(Section::Mail);
    ws.tab = 3;
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "mail-drops".to_string();
    ws.drafts.drive.key = MADE_UP_KEY.to_string();
    let _saved = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    if steps {
        ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
        press(&mut ws, act(DriveAct::Run));
        assert!(all_done(&ws));
    }
    (ws, ssh)
}

fn type_key(ws: &mut Ws, id: &str) {
    let _opened = ws_actions::reduce(ws, act(DriveAct::Sheet(DriveSheet::UploadKey)));
    ws.drafts.drive.upload_id = format!(" {id}\n");
    ws.drafts.drive.upload_secret = azul_crypto::SecretText::new(SECRET);
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

#[test]
fn a_key_goes_to_the_server_and_only_its_last_characters_stay_here() {
    let (mut ws, ssh) = window(true);
    type_key(&mut ws, "AZKFIRST0001");
    press(&mut ws, act(DriveAct::GiveKey));
    assert_eq!(notice(&ws), Some("azworkspace-drive-key-given"));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(note_of(&ws).map(|n| n.tail.as_str()), Some("0001"));
    let sent = ssh.scripts.lock().expect("the scripts").iter().filter(|s| s.contains(SECRET)).count();
    assert_eq!(sent, 1, "one script carries the key, and none after it");
    // nothing of the key is in what is kept or shown
    let kept = serde_json::to_string(&ws.workspace).expect("the workspace");
    assert!(!kept.contains(SECRET) && !kept.contains("AZKFIRST0001"), "{kept}");
    assert!(!format!("{:?}", ws.drafts).contains(SECRET));
    assert!(ws.drafts.drive.upload_id.is_empty() && ws.drafts.drive.upload_secret.is_empty());
    assert!(!crate::ws_e2e::state_json(&ws).contains(SECRET) && !crate::ws_e2e::state_json(&ws).contains("AZKFIRST"));
}

#[test]
fn a_changed_key_names_the_old_one_to_delete_and_a_refused_one_changes_nothing() {
    let (mut ws, _ssh) = window(true);
    type_key(&mut ws, "AZKFIRST0001");
    press(&mut ws, act(DriveAct::GiveKey));
    type_key(&mut ws, "AZKWIDE0002");
    press(&mut ws, act(DriveAct::GiveKey));
    assert_eq!(notice(&ws), Some("azworkspace-drive-key-wide"));
    assert_eq!(note_of(&ws).map(|n| n.tail.as_str()), Some("0001"));
    type_key(&mut ws, "AZKNEXT0003");
    press(&mut ws, act(DriveAct::GiveKey));
    assert_eq!((notice(&ws), ws.notice.as_ref().and_then(|w| w.get("key"))), (Some("azworkspace-drive-key-changed"), Some("0001")));
    press(&mut ws, act(DriveAct::TakeKey));
    assert_eq!((notice(&ws), ws.notice.as_ref().and_then(|w| w.get("key"))), (Some("azworkspace-drive-key-taken"), Some("0003")));
    assert!(note_of(&ws).is_none());
}

#[test]
fn a_key_is_refused_before_any_connection_when_it_cannot_work() {
    let (mut ws, ssh) = window(false);
    type_key(&mut ws, "AZKFIRST0001");
    assert!(ws_actions::reduce(&mut ws, act(DriveAct::GiveKey)).is_empty());
    assert_eq!(notice(&ws), Some("azworkspace-drive-key-no-link"));
    let (mut ws, _ssh) = window(true);
    let before = ssh.scripts.lock().expect("the scripts").len();
    type_key(&mut ws, "two words");
    assert!(ws_actions::reduce(&mut ws, act(DriveAct::GiveKey)).is_empty());
    assert_eq!((notice(&ws), ws.notice.as_ref().and_then(|w| w.get("field"))), (Some("azworkspace-drive-key-bad"), Some("id")));
    assert_eq!(ws.sheet, Sheet::Drive(DriveSheet::UploadKey), "the sheet stays with what was typed");
    assert_eq!(ssh.scripts.lock().expect("the scripts").len(), before);
}

#[test]
fn a_member_may_neither_give_nor_take_a_key() {
    let (mut ws, ssh) = window(true);
    let before = ssh.scripts.lock().expect("the scripts").len();
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone());
    for press_this in [DriveAct::GiveKey, DriveAct::TakeKey] {
        ws.notice = None;
        assert!(ws_actions::reduce(&mut ws, act(press_this)).is_empty());
        assert_eq!(notice(&ws), Some("azworkspace-drive-not-allowed"));
    }
    assert_eq!(ssh.scripts.lock().expect("the scripts").len(), before);
}

#[test]
fn the_card_asks_for_the_key_after_the_steps_and_names_it_then() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let has = |ws: &Ws, id: &str| rows(ws, &app).iter().any(|dom| has_id(dom, id));
    let (mut ws, _ssh) = window(false);
    assert!(rows(&ws, &app).is_empty(), "the steps come first");
    let (after, _ssh) = window(true);
    ws = after;
    assert!(has(&ws, "workspace-drive-key-missing") && has(&ws, "workspace-drive-key-add"));
    type_key(&mut ws, "AZKFIRST0001");
    press(&mut ws, act(DriveAct::GiveKey));
    assert!(has(&ws, "workspace-drive-key-there") && has(&ws, "workspace-drive-key-take") && !has(&ws, "workspace-drive-key-missing"));
    // the inputs are forgotten, the key is still on the server: it can still be taken off
    let _removed = ws_actions::reduce(&mut ws, act(DriveAct::Remove));
    assert!(has(&ws, "workspace-drive-key-take"));
}

#[test]
fn the_rights_are_copied_for_the_bucket_of_the_form() {
    let (mut ws, _ssh) = window(true);
    let effects = ws_actions::reduce(&mut ws, act(DriveAct::CopyRights));
    assert!(matches!(&effects[..], [Effect::Copy(text)] if text.contains("arn:aws:s3:::mail-drops/.azlin/drop/*")), "{effects:?}");
}

/// The act is one of the window's.
#[test]
fn enter_in_the_two_fields_puts_the_key_on_the_server() {
    assert_eq!(crate::ws_drive::enter(DriveField::UploadId), Some(act(DriveAct::GiveKey)));
    assert_eq!(crate::ws_drive::enter(DriveField::UploadSecret), Some(Act::Drive(DriveAct::GiveKey)));
}
