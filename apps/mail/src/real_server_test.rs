//! AzMail's IMAP paths against a real server: Dovecot, started with its fixture mailboxes by
//! `scripts/ci/mail_server_job.sh` (the variables it writes are `AZMAIL_REAL_*`). Every test is
//! ignored unless the cargo feature `real-server` is on: nothing listens on a developer's computer, and the
//! job runs them with `--features real-server`. Each test has a user (and so a mailbox) of its own: `t01`.. in the order of the
//! file, so a test changes its mailbox without meeting the others.
//!
//! What it covers: signing in (TLS, plain, a wrong password, a certificate nobody trusts, a port
//! that is closed), the first sync (every folder, special use, a hierarchy, folder names in
//! modified UTF-7), every fixture message read as the fixture says (headers in other charsets, HTML,
//! inline pictures, attachments, a broken message), flags in both directions, move, delete,
//! messages another client expunged, new mail, a 9 MB message, and 2000 messages.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{
    account::{Account, AuthKind, Protocol, Secret, Security, Server},
    imap_actions::{self, ImapAction},
    imap_client::ImapSource,
    imap_watch,
    message,
    store::{index_from_jsonl, index_key, IndexEntry, MailStore},
    sync::{self, IdleEvent, MailSource, SyncError, SyncOptions, SyncReport},
    testutil::{MailFolder, TempDir},
};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: these tests run through scripts/ci/mail_server_job.sh")
    })
}

fn account(user: &str, tls: bool) -> Account {
    let port = var(if tls {
        "AZMAIL_REAL_IMAP_TLS_PORT"
    } else {
        "AZMAIL_REAL_IMAP_PLAIN_PORT"
    });
    Account {
        id: format!("{user}@example.org"),
        email: format!("{user}@example.org"),
        name: String::from("Fixture"),
        username: user.to_string(),
        imap: Server {
            host: var("AZMAIL_REAL_HOST"),
            port: port.parse().expect("a port number"),
        },
        smtp: Server {
            host: var("AZMAIL_REAL_HOST"),
            port: 2525,
        },
        security: if tls { Security::Tls } else { Security::Plain },
        auth: AuthKind::Password,
        folder: None,
        azlin: None,
        protocol: Protocol::Imap,
    }
}

fn ca() -> PathBuf {
    PathBuf::from(var("AZMAIL_REAL_CA"))
}

fn try_connect(account: &Account, password: &str, trust: bool) -> Result<ImapSource, SyncError> {
    let ca = ca();
    ImapSource::connect(
        account,
        &Secret::new(password.to_string()),
        None,
        trust.then_some(ca.as_path()),
    )
}

/// A signed-in session of `user` over TLS (the fixture's certificate trusted).
fn connect(user: &str) -> ImapSource {
    match try_connect(&account(user, true), &var("AZMAIL_REAL_PASSWORD"), true) {
        Ok(source) => source,
        Err(e) => panic!("{user} could not sign in: {e}"),
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn options() -> SyncOptions {
    SyncOptions {
        now: now(),
        ..SyncOptions::default()
    }
}

fn sync_all(source: &mut ImapSource, store: &MailStore) -> SyncReport {
    match sync::sync_account(source, store, &options(), &mut |_| true) {
        Ok(report) => report,
        Err(e) => panic!("the sync failed: {e}"),
    }
}

fn index(store: &MailStore, folder: &str) -> Vec<IndexEntry> {
    match store.get(&index_key(folder)) {
        Ok(bytes) => index_from_jsonl(&String::from_utf8(bytes).unwrap()),
        Err(_) => Vec::new(),
    }
}

fn entry(store: &MailStore, folder: &str, subject: &str) -> IndexEntry {
    index(store, folder)
        .into_iter()
        .find(|e| e.subject == subject)
        .unwrap_or_else(|| panic!("no {subject:?} in {folder}"))
}

/// The server's flags of `uid` in the folder `server_name`, asked on a session of its own.
fn server_flags(user: &str, server_name: &str, uid: u32) -> Vec<String> {
    let mut source = connect(user);
    let exists = source.select(server_name).unwrap().exists;
    let all = source.all_flags(exists).unwrap().expect("the server lists flags");
    source.logout();
    all.into_iter()
        .find(|(u, _)| *u == uid)
        .map(|(_, flags)| flags)
        .unwrap_or_default()
}

fn has(flags: &[String], flag: &str) -> bool {
    flags.iter().any(|f| f.eq_ignore_ascii_case(flag))
}

/// The folders of the fixture, by local key, with the number of messages each holds.
const FOLDERS: [(&str, usize); 11] = [
    ("inbox", 14),
    ("sent", 2),
    ("drafts", 1),
    ("spam", 1),
    ("trash", 1),
    ("archive", 1),
    ("Entwürfe", 1),
    ("Work", 0),
    ("Work.Projects", 1),
    ("Ünïcödé", 0),
    ("Ünïcödé.日本語", 1),
];

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn the_first_sync_files_every_folder_with_the_servers_exact_bytes() {
    let dir = TempDir::new("real-first-sync");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t01");
    let report = sync_all(&mut source, &store);
    let mut seen: Vec<(String, usize)> = report
        .folders
        .iter()
        .map(|f| (f.key.clone(), f.messages as usize))
        .collect();
    seen.sort();
    let mut want: Vec<(String, usize)> = FOLDERS
        .iter()
        .map(|(key, n)| (key.to_string(), *n))
        .collect();
    want.sort();
    assert_eq!(seen, want, "the folders and their messages");
    // The names a person sees: the roles by label, the others as the server names them.
    let mut shown: Vec<&str> = report.folders.iter().map(|f| f.display.as_str()).collect();
    shown.sort_unstable();
    assert!(shown.contains(&"Junk") || shown.contains(&"Spam"), "{shown:?}");
    assert!(shown.contains(&"Ünïcödé/日本語"), "a name in modified UTF-7: {shown:?}");
    assert!(shown.contains(&"Work/Projects"), "{shown:?}");
    // Every message file is what the server holds.
    source.select("INBOX").unwrap();
    for e in index(&store, "inbox") {
        let local = store.get(&e.path).unwrap();
        let remote = source.fetch_bodies(&[e.uid]).unwrap();
        assert_eq!(remote.len(), 1, "uid {}", e.uid);
        assert_eq!(local, remote[0].1, "the bytes of uid {} ({})", e.uid, e.subject);
    }
    source.logout();
    // The second sync fetches nothing.
    let mut again = connect("t01");
    assert_eq!(sync_all(&mut again, &store).fetched(), 0);
    again.logout();
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn every_message_of_the_fixture_reads_as_the_fixture_says() {
    let dir = TempDir::new("real-reads");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t02");
    sync_all(&mut source, &store);
    source.logout();
    let expect: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(var("AZMAIL_REAL_EXPECT")).unwrap()).unwrap();
    let mut checked = 0;
    for (key, want) in expect.as_object().unwrap() {
        let subject = want["subject"].as_str().unwrap();
        let Some(e) = index(&store, "inbox").into_iter().find(|e| e.subject == subject) else {
            // The 9 MB message is another user's.
            assert_eq!(key, "huge", "no message {subject:?} ({key}) in the Inbox");
            continue;
        };
        let bytes = store.get(&e.path).unwrap();
        let view = message::parse_view(&bytes)
            .unwrap_or_else(|| panic!("{key}: the message does not parse"));
        assert_eq!(view.subject, subject, "{key}");
        let word = want["word"].as_str().unwrap();
        assert!(
            view.text.contains(word),
            "{key}: {word:?} is not in the text {:?}",
            view.text
        );
        if let Some(n) = want["attachments"].as_u64() {
            assert_eq!(view.attachments.len() as u64, n, "{key}: attachments {:?}", view.attachments);
        }
        assert_eq!(
            message::inline_pictures(&bytes).len() as u64,
            want["inline"].as_u64().unwrap(),
            "{key}: pictures it carries itself"
        );
        checked += 1;
    }
    assert_eq!(checked, 11, "messages checked");
    // The HTML part of the newsletter is HTML; a plain message has none.
    let html = entry(&store, "inbox", "Garden Weekly: bulbs, frost and a sale");
    let view = message::parse_view(&store.get(&html.path).unwrap()).unwrap();
    assert!(view.html.as_deref().is_some_and(|h| h.contains("<b>on sale</b>")));
    let plain = entry(&store, "inbox", "Garden plan for Saturday");
    assert!(message::parse_view(&store.get(&plain.path).unwrap()).unwrap().html.is_none());
    // The attachments keep their names and bytes, the name in UTF-8 included.
    let with = entry(&store, "inbox", "Invoice and the minutes");
    let parts = message::attachment_parts(&store.get(&with.path).unwrap());
    let names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"invoice-2026-09.pdf"), "{names:?}");
    assert!(names.contains(&"Übersicht Größe.zip"), "{names:?}");
    assert!(parts[0].bytes.starts_with(b"%PDF-1.4"));
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_plain_connection_signs_in_and_a_wrong_password_is_a_sign_in_error() {
    let plain = account("t03", false);
    let source = try_connect(&plain, &var("AZMAIL_REAL_PASSWORD"), false).expect("plain sign-in");
    source.logout();
    let refused = try_connect(&account("t03", true), "not-the-password", true);
    assert!(matches!(refused, Err(SyncError::Auth(_))), "a wrong password: {:?}", refused.err());
}

/// RED before: an account on port 143 could not connect (TLS from the first byte is port 993's).
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn starttls_encrypts_a_connection_that_starts_in_the_clear() {
    let mut starttls = account("t03", false);
    starttls.security = Security::StartTls;
    let mut source = try_connect(&starttls, &var("AZMAIL_REAL_PASSWORD"), true).expect("STARTTLS sign-in");
    assert!(source.list().expect("the folders over STARTTLS").len() >= 5);
    source.logout();
    // Without the certificate in the trusted set the upgrade fails, and the password is not sent.
    let refused = try_connect(&starttls, &var("AZMAIL_REAL_PASSWORD"), false);
    assert!(matches!(refused, Err(SyncError::Connect(_))), "{:?}", refused.err());
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_certificate_nobody_trusts_and_a_closed_port_are_connect_errors() {
    let untrusted = try_connect(&account("t03", true), &var("AZMAIL_REAL_PASSWORD"), false);
    match untrusted {
        Err(SyncError::Connect(why)) => {
            assert!(why.to_lowercase().contains("tls") || why.to_lowercase().contains("certificate"), "{why}");
        }
        other => panic!("an untrusted certificate must be a connect error: {:?}", other.err()),
    }
    let mut closed = account("t03", true);
    closed.imap.port = 1;
    let refused = try_connect(&closed, &var("AZMAIL_REAL_PASSWORD"), true);
    assert!(matches!(refused, Err(SyncError::Connect(_))), "{:?}", refused.err());
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn marks_made_here_reach_the_server_and_flags_set_elsewhere_reach_the_index() {
    let dir = TempDir::new("real-flags");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t04");
    sync_all(&mut source, &store);
    let target = entry(&store, "inbox", "Garden plan for Saturday");
    assert!(!has(&target.flags, "\\Seen"), "the fixture leaves it unread");
    // Read here, starred here: the marks file says so.
    let mut marks = crate::listing::LocalFlags::create();
    marks.read.insert(target.uid, true);
    marks.flagged.insert(target.uid, true);
    store
        .put(&crate::listing::flags_key("inbox"), marks.to_json().as_bytes())
        .unwrap();
    let report = sync_all(&mut source, &store);
    assert_eq!(report.folders.iter().map(|f| f.marks_pushed).sum::<u64>(), 2);
    let on_server = server_flags("t04", "INBOX", target.uid);
    assert!(has(&on_server, "\\Seen") && has(&on_server, "\\Flagged"), "{on_server:?}");
    let kept = crate::read_flags(&store, "inbox").unwrap();
    assert!(kept.read.is_empty() && kept.flagged.is_empty(), "the marks are the server's now");
    // Another client reads it as unread and takes the star off.
    source.select_rw("INBOX").unwrap();
    source.store_flags(&[target.uid], "\\Seen", false).unwrap();
    source.store_flags(&[target.uid], "\\Flagged", false).unwrap();
    let report = sync_all(&mut source, &store);
    assert!(report.folders.iter().map(|f| f.flags_updated).sum::<u64>() >= 1);
    let now = entry(&store, "inbox", "Garden plan for Saturday");
    assert!(!has(&now.flags, "\\Seen") && !has(&now.flags, "\\Flagged"), "{:?}", now.flags);
    source.logout();
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn move_delete_and_a_message_another_client_expunged() {
    let dir = TempDir::new("real-actions");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t05");
    sync_all(&mut source, &store);
    let a = entry(&store, "inbox", "Garden plan for Saturday").uid;
    let b = entry(&store, "inbox", "Café et thé").uid;
    let c = entry(&store, "inbox", "Preis: 5 € “brutto”").uid;
    let inbox_before = index(&store, "inbox").len();
    // Move into a folder whose name is modified UTF-7 on the wire.
    let grüße = entry(&store, "inbox", "Grüße aus Tübingen – Ünïcödé 日本語").uid;
    imap_actions::run(
        &mut source,
        &store,
        &ImapAction::Move {
            from: String::from("inbox"),
            uids: vec![grüße],
            to: String::from("Ünïcödé.日本語"),
        },
        now(),
    )
    .expect("move into a folder with a UTF-7 name");
    assert!(index(&store, "Ünïcödé.日本語").iter().any(|e| e.subject.starts_with("Grüße")));
    let inbox_before = inbox_before - 1;
    // Move to the Archive.
    let moved = imap_actions::run(
        &mut source,
        &store,
        &ImapAction::Move {
            from: String::from("inbox"),
            uids: vec![a],
            to: String::from("archive"),
        },
        now(),
    )
    .expect("move");
    assert_eq!(moved, 1);
    assert_eq!(index(&store, "inbox").len(), inbox_before - 1);
    assert!(index(&store, "archive").iter().any(|e| e.subject == "Garden plan for Saturday"));
    // Delete: into the Trash, and from the Trash for good.
    imap_actions::run(
        &mut source,
        &store,
        &ImapAction::Delete {
            folder: String::from("inbox"),
            uids: vec![b],
        },
        now(),
    )
    .expect("delete");
    let in_trash = entry(&store, "trash", "Café et thé").uid;
    imap_actions::run(
        &mut source,
        &store,
        &ImapAction::Delete {
            folder: String::from("trash"),
            uids: vec![in_trash],
        },
        now(),
    )
    .expect("delete for good");
    assert!(!index(&store, "trash").iter().any(|e| e.subject == "Café et thé"));
    // The server agrees: a fresh sync into a new store finds neither.
    let fresh_dir = TempDir::new("real-actions-fresh");
    let fresh = MailStore::new(fresh_dir.folder());
    sync_all(&mut source, &fresh);
    assert!(!index(&fresh, "inbox").iter().any(|e| e.uid == a || e.subject == "Café et thé"));
    assert!(!index(&fresh, "trash").iter().any(|e| e.subject == "Café et thé"));
    // Another client expunges a message: this copy lets it go, and holds the file.
    let mut other = connect("t05");
    other.select_rw("INBOX").unwrap();
    other.delete_messages(&[c]).unwrap();
    other.logout();
    let report = sync_all(&mut source, &store);
    assert_eq!(report.removed(), 1, "{:?}", report.folders);
    assert!(!index(&store, "inbox").iter().any(|e| e.uid == c));
    assert!(
        store
            .keys(crate::store::REMOVED_PREFIX)
            .iter()
            .any(|k| k.ends_with(&format!("/{c}.eml"))),
        "the message is held under removed/"
    );
    source.logout();
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn new_mail_arrives_and_a_message_can_be_filed_on_the_server() {
    let dir = TempDir::new("real-new-mail");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t06");
    sync_all(&mut source, &store);
    let letter = b"Message-ID: <arrived@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\n\
                   From: Ben <ben@example.net>\r\nTo: ada@example.org\r\nSubject: Just arrived\r\n\r\nHello.\r\n";
    source.append("INBOX", letter, &[], Some(1_789_200_000)).expect("append");
    source.append("Sent", letter, &["\\Seen"], None).expect("append with a flag");
    let report = sync_all(&mut source, &store);
    assert_eq!(report.fetched(), 2);
    let got = entry(&store, "inbox", "Just arrived");
    assert_eq!(store.get(&got.path).unwrap(), letter.to_vec());
    assert!(!has(&got.flags, "\\Seen"));
    assert!(has(&entry(&store, "sent", "Just arrived").flags, "\\Seen"));
    source.logout();
}

/// RED before: a mail sent from an IMAP account stayed a local copy; no other program saw it.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_sent_copy_is_filed_in_the_servers_sent_folder_and_comes_back_as_the_servers() {
    let dir = TempDir::new("real-sent");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t07");
    sync_all(&mut source, &store);
    let before = index(&store, "sent").len();
    let letter = b"Message-ID: <sent-copy@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\n\
                   From: Ada <ada@example.org>\r\nTo: ben@example.net\r\nSubject: Sent from AzMail\r\n\r\nHello.\r\n";
    crate::send::file_message(&dir.folder(), "sent", letter, &[String::from("\\Seen")], now()).unwrap();
    assert_eq!(imap_actions::upload_sent_copies(&mut source, &store).unwrap(), 1);
    sync_all(&mut source, &store);
    let sent = index(&store, "sent");
    assert_eq!(sent.len(), before + 1, "one more, and it is the server's");
    assert!(sent.iter().all(|e| e.uid < crate::send::LOCAL_UID_FLOOR));
    assert!(has(&entry(&store, "sent", "Sent from AzMail").flags, "\\Seen"));
    source.logout();
    // Another program of the user sees it too.
    let mut other = connect("t07");
    other.select("Sent").unwrap();
    assert_eq!(other.search_from(1).unwrap().len(), before + 1);
    other.logout();
}

/// IDLE: the wait ends at once when another program files a message, and not before.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn idle_tells_of_a_new_message_and_of_nothing_when_nothing_comes() {
    let mut watcher = connect("t08");
    watcher.select("INBOX").unwrap();
    let started = Instant::now();
    assert_eq!(watcher.idle_wait(Duration::from_secs(2)).unwrap(), IdleEvent::Quiet);
    assert!(started.elapsed() >= Duration::from_secs(2), "the wait was kept");
    let mut other = connect("t08");
    let letter = b"Message-ID: <idle@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\n\
                   From: Ben <ben@example.net>\r\nTo: ada@example.org\r\nSubject: Told by IDLE\r\n\r\nHello.\r\n";
    let started = Instant::now();
    let seen = std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            other.append("INBOX", letter, &[], None).expect("append");
            other.logout();
        });
        watcher.idle_wait(Duration::from_secs(25)).unwrap()
    });
    assert_eq!(seen, IdleEvent::Changed);
    assert!(started.elapsed() < Duration::from_secs(15), "told within seconds, not at the end of the wait: {:?}", started.elapsed());
    watcher.logout();
}

/// The watch loop and the refresh it asks for: a message another program files is told, and the
/// refresh brings it into the folder here.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn the_watch_tells_of_new_mail_and_a_refresh_brings_it() {
    let dir = TempDir::new("real-watch");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t09");
    sync_all(&mut source, &store);
    let before = index(&store, "inbox").len();
    let mut other = connect("t09");
    let letter = b"Message-ID: <watched@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\n\
                   From: Ben <ben@example.net>\r\nTo: ada@example.org\r\nSubject: Seen by the watch\r\n\r\nHello.\r\n";
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut told = 0;
    let ended = std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            other.append("INBOX", letter, &[], None).expect("append");
            other.logout();
        });
        imap_watch::watch(
            &mut source,
            "INBOX",
            Duration::from_secs(5),
            &mut || Instant::now() > deadline,
            &mut || {
                told += 1;
                false
            },
        )
    });
    assert_eq!(ended, Ok(imap_watch::Ended::Stopped));
    assert!(told >= 1, "the watch told of the new message");
    let fetched = imap_actions::run(
        &mut source,
        &store,
        &ImapAction::Refresh {
            folder: String::from("inbox"),
        },
        now(),
    )
    .expect("refresh");
    assert_eq!(fetched, 1);
    assert_eq!(index(&store, "inbox").len(), before + 1);
    source.logout();
}

/// Folders on the server: made (a name that needs modified UTF-7, inside a folder that is not there yet),
/// copied into, renamed, emptied into the Trash and deleted.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn folders_are_made_copied_into_renamed_emptied_and_deleted_on_the_server() {
    let dir = TempDir::new("real-folders");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t10");
    sync_all(&mut source, &store);
    let act = |source: &mut ImapSource, action: ImapAction| imap_actions::run(source, &store, &action, now());
    act(&mut source, ImapAction::CreateFolder { name: String::from("Neu/Ordner ä") }).expect("create");
    assert!(store.size_of(&index_key("Neu.Ordner ä")).is_some(), "the new folder is listed here");
    let uid = entry(&store, "inbox", "Garden plan for Saturday").uid;
    let copied = act(
        &mut source,
        ImapAction::CopyTo {
            from: String::from("inbox"),
            uids: vec![uid],
            to: String::from("Neu.Ordner ä"),
        },
    )
    .expect("copy");
    assert_eq!(copied, 1);
    assert_eq!(index(&store, "Neu.Ordner ä").len(), 1);
    assert!(index(&store, "inbox").iter().any(|e| e.uid == uid), "a copy leaves the original");
    act(
        &mut source,
        ImapAction::RenameFolder {
            folder: String::from("Neu.Ordner ä"),
            name: String::from("Neu/Ordner ö"),
        },
    )
    .expect("rename");
    assert_eq!(index(&store, "Neu.Ordner ö").len(), 1, "the messages went with the name");
    assert!(store.size_of(&index_key("Neu.Ordner ä")).is_none());
    // The server has it under the new name: a store of its own, synced from nothing.
    let other_dir = TempDir::new("real-folders-other");
    let other = MailStore::new(other_dir.folder());
    let report = sync_all(&mut source, &other);
    assert!(report.folders.iter().any(|f| f.key == "Neu.Ordner ö" && f.messages == 1));
    assert!(!report.folders.iter().any(|f| f.key == "Neu.Ordner ä"));
    // Delete All: into the Trash.
    let all: Vec<u32> = index(&store, "Neu.Ordner ö").iter().map(|e| e.uid).collect();
    act(
        &mut source,
        ImapAction::Delete {
            folder: String::from("Neu.Ordner ö"),
            uids: all,
        },
    )
    .expect("delete all");
    assert!(index(&store, "Neu.Ordner ö").is_empty());
    assert!(index(&store, "trash").iter().any(|e| e.subject == "Garden plan for Saturday"));
    // Delete the folder: gone on the server, held here.
    act(&mut source, ImapAction::DeleteFolder { folder: String::from("Neu.Ordner ö") }).expect("delete folder");
    let third_dir = TempDir::new("real-folders-third");
    let third = MailStore::new(third_dir.folder());
    let report = sync_all(&mut source, &third);
    assert!(!report.folders.iter().any(|f| f.key == "Neu.Ordner ö"), "{:?}", report.folders.iter().map(|f| &f.key).collect::<Vec<_>>());
    source.logout();
}

/// The first Send/Receive of a folder downloads recent mail only; "Load older mail" brings the rest.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn the_first_sync_downloads_the_newest_and_load_older_brings_the_rest() {
    let dir = TempDir::new("real-window");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t11");
    // The server's own date search: the fixture's mail is of September 2026.
    source.select("INBOX").unwrap();
    assert_eq!(source.search_since("1-Sep-2026").unwrap().expect("SEARCH SINCE").len(), 14);
    assert!(source.search_since("1-Jan-2027").unwrap().expect("SEARCH SINCE").is_empty());
    let windowed = SyncOptions {
        window: Some(sync::Window {
            months: 0,
            max_messages: 5,
        }),
        ..options()
    };
    let report = sync::sync_account(&mut source, &store, &windowed, &mut |_| true).expect("sync");
    let inbox = report.folders.iter().find(|f| f.key == "inbox").unwrap();
    assert_eq!((inbox.messages, inbox.not_downloaded), (5, 9));
    let answer = |count: usize| {
        imap_actions::run_with(
            &mut connect("t11"),
            &store,
            &ImapAction::LoadOlder {
                folder: String::from("inbox"),
                count,
            },
            &windowed,
        )
        .expect("load older")
    };
    assert_eq!(answer(4), 4);
    assert_eq!(index(&store, "inbox").len(), 9);
    assert_eq!(answer(100), 5);
    assert_eq!(index(&store, "inbox").len(), 14, "all of the folder is here");
    assert_eq!(answer(100), 0);
    // Mail that arrives later is fetched as usual, windowed or not.
    let mut other = connect("t11");
    let letter = b"Message-ID: <later@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\n\
                   From: Ben <ben@example.net>\r\nTo: ada@example.org\r\nSubject: Later\r\n\r\nHello.\r\n";
    other.append("INBOX", letter, &[], None).unwrap();
    other.logout();
    assert_eq!(sync::sync_account(&mut source, &store, &windowed, &mut |_| true).unwrap().fetched(), 1);
    source.logout();
}

/// The server's own search over header and text, with a word that needs UTF-8.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn the_server_searches_header_and_text_and_a_folder_with_older_mail_asks_it() {
    let mut source = connect("t12");
    source.select("INBOX").unwrap();
    let in_text = source.search_text(&["greenhouse"]).unwrap().expect("SEARCH TEXT");
    assert_eq!(in_text.len(), 2, "the text of two messages: {in_text:?}");
    let both = source.search_text(&["greenhouse", "saturday"]).unwrap().unwrap();
    assert_eq!(both.len(), 2, "every word, any place: the subject says Saturday");
    assert!(source.search_text(&["greenhouse", "elephant"]).unwrap().unwrap().is_empty());
    let umlaut = source.search_text(&["Tübingen"]).unwrap().expect("a UTF-8 word");
    assert_eq!(umlaut.len(), 1, "{umlaut:?}");
    assert_eq!(source.search_text(&["he said \"hi\""]).unwrap().unwrap().len(), 0, "a quote is quoted, not a command");
    // A folder with older mail left on the server: its server search names what the files here lack.
    let dir = TempDir::new("real-search");
    let store = MailStore::new(dir.folder());
    let windowed = SyncOptions {
        window: Some(sync::Window {
            months: 0,
            max_messages: 4,
        }),
        ..options()
    };
    sync::sync_account(&mut source, &store, &windowed, &mut |_| true).expect("sync");
    let left_out = imap_actions::server_search(&mut source, &store, "inbox", "greenhouse").unwrap();
    let here: Vec<u32> = index(&store, "inbox").iter().map(|e| e.uid).collect();
    assert!(left_out.iter().all(|uid| !here.contains(uid)), "{left_out:?} not in {here:?}");
    source.logout();
}

/// A draft is filed in the server's Drafts folder, replaced by a later save, and deleted when it is sent.
#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_draft_is_filed_on_the_server_replaced_by_the_next_save_and_gone_when_sent() {
    let dir = TempDir::new("real-drafts");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t08");
    sync_all(&mut source, &store);
    let before = index(&store, "drafts").len();
    let flags = [String::from("\\Seen"), String::from("\\Draft")];
    let letter = |n: u32| format!("Message-ID: <draft-{n}@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\nFrom: Ada <ada@example.org>\r\nTo: ben@example.net\r\nSubject: Draft version {n}\r\n\r\nText {n}\r\n").into_bytes();
    crate::send::file_message(&dir.folder(), "drafts", &letter(1), &flags, now()).unwrap();
    assert_eq!(imap_actions::upload_local_drafts(&mut source, &store).unwrap(), 1);
    sync_all(&mut source, &store);
    assert_eq!(index(&store, "drafts").len(), before + 1);
    let first = entry(&store, "drafts", "Draft version 1");
    assert!(first.uid < crate::send::LOCAL_UID_FLOOR && has(&first.flags, "\\Draft"), "the server's copy, flagged: {first:?}");
    // The next save: a new draft here, the old one noted for deletion; the next Send/Receive does both.
    crate::send::file_message(&dir.folder(), "drafts", &letter(2), &flags, now()).unwrap();
    imap_actions::note_server_delete(&store, first.uid).unwrap();
    assert_eq!(imap_actions::apply_draft_deletes(&mut source, &store).unwrap(), 1);
    assert_eq!(imap_actions::upload_local_drafts(&mut source, &store).unwrap(), 1);
    sync_all(&mut source, &store);
    let now_drafts = index(&store, "drafts");
    assert_eq!(now_drafts.len(), before + 1, "one draft, not two: {:?}", now_drafts.iter().map(|e| &e.subject).collect::<Vec<_>>());
    assert!(now_drafts.iter().any(|e| e.subject == "Draft version 2"));
    assert!(!now_drafts.iter().any(|e| e.subject == "Draft version 1"));
    // Sent: the draft is not a draft any more.
    let second = entry(&store, "drafts", "Draft version 2");
    imap_actions::note_server_delete(&store, second.uid).unwrap();
    imap_actions::apply_draft_deletes(&mut source, &store).unwrap();
    sync_all(&mut source, &store);
    assert_eq!(index(&store, "drafts").len(), before, "gone from the server's Drafts folder and from here");
    source.logout();
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_nine_megabyte_message_syncs_whole() {
    let dir = TempDir::new("real-huge");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t13");
    let started = Instant::now();
    sync_all(&mut source, &store);
    eprintln!("the 9 MB message synced with the rest in {:?}", started.elapsed());
    let big = entry(&store, "inbox", "The big file");
    assert!(big.size > 9 * 1024 * 1024, "{}", big.size);
    let bytes = store.get(&big.path).unwrap();
    assert_eq!(bytes.len() as u64, big.size);
    let parts = message::attachment_parts(&bytes);
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].bytes.len(), 9 * 1024 * 1024);
    source.logout();
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn two_thousand_messages_sync_and_the_second_sync_is_quick() {
    let want: usize = var("AZMAIL_REAL_BULK").parse().unwrap();
    let dir = TempDir::new("real-bulk");
    let store = MailStore::new(dir.folder());
    let mut source = connect("t20");
    let started = Instant::now();
    let report = sync_all(&mut source, &store);
    let first = started.elapsed();
    let folder = report.folders.iter().find(|f| f.key == "inbox").expect("the inbox");
    assert_eq!(folder.messages as usize, want);
    assert_eq!(report.fetched() as usize, want);
    let started = Instant::now();
    let again = sync_all(&mut source, &store);
    let second = started.elapsed();
    assert_eq!(again.fetched(), 0);
    eprintln!("{want} messages: first sync {first:?}, second sync {second:?}");
    assert!(first < Duration::from_secs(300), "the first sync took {first:?}");
    assert!(second < Duration::from_secs(20), "the second sync took {second:?}");
    // The unread count the window shows: every third message is unread.
    let flags = crate::listing::LocalFlags::create();
    let unread = crate::listing::unread_count(&index(&store, "inbox"), &flags);
    assert_eq!(unread, want / 3);
    source.logout();
}
