//! Mode B in AzMail: the drive's file about its mail server is read after the Send/Receive of the drive, and an Azlin
//! account that the file concerns sends through the server's submission with the mailbox password. The file's own
//! format and its reading from a bucket are checked in azlin-mail-core's `server_settings_test`.

use crate::{
    account::{Account, AuthKind, AzlinLink, Protocol, Security, Server},
    azlin_sync::{drive_sentences, note_server_file},
    send::{SendRoute, SendSettings},
    sending::{settings_for, settings_for_account},
    server_settings::ServerSettings,
    sync::SyncReport,
};

const FILE: &str = r#"{
  "format": 1, "kind": "server", "mode": "drive", "domain": "example.org", "mail_host": "mail.example.org",
  "mailboxes": [ { "address": "anna@example.org", "login": "anna@example.org" } ],
  "submission": { "host": "mail.example.org", "port": 465, "security": "tls" },
  "secret": "keyring"
}
"#;

fn account(azlin: bool) -> Account {
    Account {
        id: String::from("anna-example-org"),
        email: String::from("anna@example.org"),
        name: String::new(),
        username: String::from("anna@example.org"),
        imap: Server { host: String::new(), port: 0 },
        smtp: Server { host: String::from("mail.example.org"), port: 465 },
        security: Security::Tls,
        auth: AuthKind::Password,
        protocol: Protocol::Imap,
        folder: None,
        azlin: azlin.then(|| AzlinLink { at: crate::account::DriveAt::Bucket, token_url: String::new(), drive_id: String::from("d_1") }),
    }
}

fn mode_b() -> SendSettings {
    SendSettings { route: SendRoute::Submission, azlin_submission: true, ..SendSettings::default() }
}

#[test]
fn what_the_drive_gave_is_put_into_the_report() {
    let file = ServerSettings::parse(FILE.as_bytes()).expect("the file");
    let mut report = SyncReport::default();
    note_server_file(&mut report, Ok(None));
    assert!(report.server.is_none() && report.server_problem.is_none(), "no file: nothing to report");
    note_server_file(&mut report, Ok(Some(file.clone())));
    assert_eq!(report.server, Some(file));
    assert!(report.server_problem.is_none());
    let mut refused = SyncReport::default();
    note_server_file(&mut refused, Err(String::from("it is no JSON")));
    assert!(refused.server.is_none());
    assert_eq!(refused.server_problem.as_deref(), Some("it is no JSON"));
}

#[test]
fn a_file_that_cannot_be_used_is_said_in_the_words_of_the_window() {
    let _words = crate::l10n::in_english();
    let report = SyncReport { server_problem: Some(String::from("it is no JSON")), ..SyncReport::default() };
    let said = drive_sentences(&report);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("cannot be used") && said[0].contains("it is no JSON"), "{}", &*said[0]);
    assert!(drive_sentences(&SyncReport::default()).is_empty());
}

#[test]
fn a_mode_b_account_keeps_the_submission_route_and_no_other_azlin_account_has_it() {
    // An Azlin account sends from this computer: a submission route is made a direct one ...
    let plain = SendSettings { route: SendRoute::Submission, ..SendSettings::default() };
    assert_eq!(settings_for_account(&account(true), plain.clone()).route, SendRoute::Direct);
    assert_eq!(settings_for_account(&account(true), plain.clone()), settings_for(true, plain));
    // ... unless the drive names its mail server (mode B).
    assert_eq!(settings_for_account(&account(true), mode_b()), mode_b());
    // An IMAP account is not touched.
    let imap = SendSettings { route: SendRoute::Submission, ..SendSettings::default() };
    assert_eq!(settings_for_account(&account(false), imap.clone()), imap);
}

/// The password was typed for the server that the window showed. When the team names another one, it goes there only after she has typed it again.
#[test]
fn a_password_that_was_typed_for_one_server_goes_to_no_other_one() {
    use azul_storage::keyring::{KeyringStore, MemoryKeyring};
    let keyring = MemoryKeyring::new();
    let before = account(true);
    let entry = crate::send::relay_keyring_key(&before.id);
    keyring.set(&entry, "typed for mail.example.org").unwrap();
    let with = |host: &str, port: u16| Account { smtp: Server { host: host.to_string(), port }, ..before.clone() };

    crate::forget_other_password(&keyring, &before, &with("Mail.example.org", 587)).unwrap();
    assert!(keyring.get(&entry).unwrap().is_some(), "the same server at another door");
    crate::forget_other_password(&keyring, &before, &with("mx2.example.org", 465)).unwrap();
    assert!(keyring.get(&entry).unwrap().is_none());
}
