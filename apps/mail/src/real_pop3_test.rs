//! AzMail's POP3 path against a real server: Dovecot, started with its fixture mailboxes by
//! `scripts/ci/mail_server_job.sh` (the variables it writes are `AZMAIL_REAL_*`). Ignored unless the cargo feature
//! `real-server` is on. The users `t21` to `t24` hold the fixture's Inbox (14 messages) and are these tests'.

use std::path::PathBuf;

use azmail_core::pop3::Pop3;

use crate::{
    account::{Account, AuthKind, Protocol, Secret, Security, Server},
    imap_client::{ImapSource, Transport},
    pop3_source::Pop3Source,
    store::{index_from_jsonl, index_key, MailStore},
    sync::{self, MailSource, SyncError, SyncOptions},
    testutil::{MailFolder, TempDir},
};

const INBOX_MESSAGES: usize = 14;

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: these tests run through scripts/ci/mail_server_job.sh"))
}

fn ca() -> PathBuf {
    PathBuf::from(var("AZMAIL_REAL_CA"))
}

fn account(user: &str, security: Security, delete_after_download: bool) -> Account {
    let port = match security {
        Security::Tls => var("AZMAIL_REAL_POP3_TLS_PORT"),
        _ => var("AZMAIL_REAL_POP3_PLAIN_PORT"),
    };
    Account {
        id: format!("{user}@example.org"),
        email: format!("{user}@example.org"),
        name: String::new(),
        username: user.to_string(),
        imap: Server {
            host: var("AZMAIL_REAL_HOST"),
            port: port.parse().expect("a port number"),
        },
        smtp: Server {
            host: var("AZMAIL_REAL_HOST"),
            port: 2525,
        },
        security,
        auth: AuthKind::Password,
        folder: None,
        azlin: None,
        protocol: Protocol::Pop3 { delete_after_download },
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn connect(account: &Account, password: &str, store: &MailStore) -> Result<Pop3Source<Transport>, SyncError> {
    Pop3Source::connect(account, &Secret::new(password.to_string()), None, Some(ca().as_path()), store.clone(), now())
}

fn options() -> SyncOptions {
    SyncOptions {
        now: now(),
        ..SyncOptions::default()
    }
}

/// How many messages the user has in the Inbox on the server, asked over IMAP.
fn on_server(user: &str) -> u32 {
    let imap = Account {
        imap: Server {
            host: var("AZMAIL_REAL_HOST"),
            port: var("AZMAIL_REAL_IMAP_TLS_PORT").parse().unwrap(),
        },
        protocol: Protocol::Imap,
        security: Security::Tls,
        ..account(user, Security::Tls, false)
    };
    let mut source = ImapSource::connect(&imap, &Secret::new(var("AZMAIL_REAL_PASSWORD")), None, Some(ca().as_path()))
        .expect("the IMAP sign-in");
    let exists = source.select("INBOX").expect("INBOX").exists;
    source.logout();
    exists
}

fn indexed(store: &MailStore) -> Vec<crate::store::IndexEntry> {
    match store.get(&index_key("inbox")) {
        Ok(bytes) => index_from_jsonl(&String::from_utf8(bytes).unwrap()),
        Err(_) => Vec::new(),
    }
}

fn sync_once(account: &Account, store: &MailStore) -> u64 {
    let mut source = connect(account, &var("AZMAIL_REAL_PASSWORD"), store).unwrap_or_else(|e| panic!("sign-in: {e}"));
    let report = match sync::sync_account(&mut source, store, &options(), &mut |_| true) {
        Ok(report) => report,
        Err(e) => panic!("the sync failed: {e}"),
    };
    source.close();
    report.fetched()
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Dovecot and aiosmtpd job (scripts/ci/mail_server_job.sh)")]
#[test]
fn pop3_over_tls_downloads_the_inbox_once_and_leaves_it_on_the_server() {
    let dir = TempDir::new("real-pop3-tls");
    let store = MailStore::new(dir.folder());
    let account = account("t21", Security::Tls, false);
    assert_eq!(sync_once(&account, &store), INBOX_MESSAGES as u64);
    let index = indexed(&store);
    assert_eq!(index.len(), INBOX_MESSAGES);
    assert!(index.iter().any(|e| e.subject == "Garden plan for Saturday"), "{index:?}");
    assert_eq!(on_server("t21") as usize, INBOX_MESSAGES, "nothing was deleted on the server");
    // A new session downloads nothing: the unique ids are what keeps it.
    assert_eq!(sync_once(&account, &store), 0);
    assert_eq!(indexed(&store).len(), INBOX_MESSAGES);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Dovecot and aiosmtpd job (scripts/ci/mail_server_job.sh)")]
#[test]
fn pop3_with_delete_after_download_takes_the_mail_off_the_server_after_it_is_stored() {
    let dir = TempDir::new("real-pop3-delete");
    let store = MailStore::new(dir.folder());
    let account = account("t22", Security::Tls, true);
    assert_eq!(on_server("t22") as usize, INBOX_MESSAGES);
    assert_eq!(sync_once(&account, &store), INBOX_MESSAGES as u64);
    assert_eq!(on_server("t22"), 0, "the server carried out the deletions when the session ended");
    assert_eq!(indexed(&store).len(), INBOX_MESSAGES, "and everything is here");
    assert_eq!(sync_once(&account, &store), 0);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Dovecot and aiosmtpd job (scripts/ci/mail_server_job.sh)")]
#[test]
fn pop3_with_stls_signs_in_over_an_encrypted_connection_and_a_wrong_password_is_refused() {
    let dir = TempDir::new("real-pop3-stls");
    let store = MailStore::new(dir.folder());
    let starttls = account("t23", Security::StartTls, false);
    assert_eq!(sync_once(&starttls, &store), INBOX_MESSAGES as u64);
    let Err(refused) = connect(&starttls, "not the password", &store) else {
        panic!("a wrong password must be refused");
    };
    assert!(matches!(refused, SyncError::Auth(_)), "{refused}");
    // A certificate nobody trusts is no connection, and a closed port is none either.
    let untrusted = Pop3Source::connect(
        &account("t23", Security::Tls, false),
        &Secret::new(var("AZMAIL_REAL_PASSWORD")),
        None,
        None,
        store.clone(),
        now(),
    );
    assert!(matches!(untrusted, Err(SyncError::Connect(_))), "the fixture's certificate is not a root");
    let closed = Account {
        imap: Server {
            host: var("AZMAIL_REAL_HOST"),
            port: 9,
        },
        ..account("t23", Security::Tls, false)
    };
    assert!(matches!(connect(&closed, &var("AZMAIL_REAL_PASSWORD"), &store), Err(SyncError::Connect(_))));
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Dovecot and aiosmtpd job (scripts/ci/mail_server_job.sh)")]
#[test]
fn pop3_commands_by_hand_list_the_unique_ids_show_a_header_and_sign_in_by_sasl() {
    let dir = TempDir::new("real-pop3-hand");
    let store = MailStore::new(dir.folder());
    let tls = account("t24", Security::Tls, false);
    let mut source = connect(&tls, &var("AZMAIL_REAL_PASSWORD"), &store).expect("sign-in");
    assert!(source.capabilities().uidl, "{:?}", source.capabilities());
    assert!(source.capabilities().top, "{:?}", source.capabilities());
    let selected = source.select("INBOX").unwrap();
    assert_eq!(selected.exists as usize, INBOX_MESSAGES);
    let first = source.search_from(1).unwrap()[0];
    let head = source.preview(first, 0).unwrap().expect("TOP works");
    let head = String::from_utf8_lossy(&head).into_owned();
    assert!(head.contains("Subject:"), "{head}");
    source.close();
    // The same unique ids in a second session.
    let mut again = connect(&tls, &var("AZMAIL_REAL_PASSWORD"), &store).unwrap();
    assert_eq!(again.select("INBOX").unwrap().exists as usize, INBOX_MESSAGES);
    again.close();
    // AUTH PLAIN and a sign-in over the client alone (no sync around it).
    let tcp = crate::imap_client::connect_tcp(&var("AZMAIL_REAL_HOST"), tls.imap.port).unwrap();
    let stream = crate::imap_client::tls_stream(&var("AZMAIL_REAL_HOST"), tcp, None, Some(ca().as_path())).unwrap();
    let mut pop = Pop3::new(Transport::Tls(Box::new(stream)));
    pop.greeting().unwrap();
    let caps = pop.capabilities().unwrap();
    if caps.has_sasl("PLAIN") {
        pop.auth_plain("t24", &var("AZMAIL_REAL_PASSWORD")).expect("AUTH PLAIN");
    } else {
        pop.login("t24", &var("AZMAIL_REAL_PASSWORD")).expect("USER and PASS");
    }
    let (count, _) = pop.stat().unwrap();
    assert_eq!(count as usize, INBOX_MESSAGES);
    assert_eq!(pop.uidl().unwrap().len(), INBOX_MESSAGES);
    pop.quit().unwrap();
}
