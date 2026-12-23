//! The sample account (`--sample`): the test server's sample mail filed as if it had been
//! synced, so AzMail can be tried (and screenshotted) without a mail account or a network.
//!
//! `ada@example.org` ("Ada Lovelace"), IMAP `localhost:1143` without TLS (Send / Receive
//! reaches a server only when one runs there: `scripts/imap_server.py`), sending through an SMTP
//! server on `localhost:2525` without STARTTLS (`scripts/azmail_smtp_sink.py`). The mail is
//! `scripts/sample_mail/` (built into the binary): a reply with three quote levels, an HTML
//! newsletter with pictures, an attachment, a Latin-1 message, Sent, a phishing mail in Junk,
//! a draft and a nested folder. The Inbox starts with the showcase mail of `sample_showcase.rs`
//! (dated from today), the test server's four messages follow it. Nothing is written when the
//! account is there already.

use std::path::PathBuf;

use crate::{
    account::{self, Account, AuthKind, Protocol, Security, Server},
    message, sample_de, sample_showcase,
    send::{SendRoute, SendSettings, TlsPolicy},
    store::{self, DriveFolder, FolderState, IndexEntry, MailStore},
};

/// The sample account's address.
pub const SAMPLE_EMAIL: &str = "ada@example.org";

/// `(folder key, server name, display, the messages)`.
const MAIL: &[(&str, &str, &str, &[&[u8]])] = &[
    (
        "inbox",
        "INBOX",
        "Inbox",
        &[
            include_bytes!("../scripts/sample_mail/INBOX/0001-plain-reply.eml"),
            include_bytes!("../scripts/sample_mail/INBOX/0002-newsletter.eml"),
            include_bytes!("../scripts/sample_mail/INBOX/0003-attachment.eml"),
            include_bytes!("../scripts/sample_mail/INBOX/0004-latin1.eml"),
        ],
    ),
    (
        "sent",
        "Sent",
        "Sent",
        &[include_bytes!("../scripts/sample_mail/Sent/0001-garden-plan.eml")],
    ),
    (
        "spam",
        "Spam",
        "Spam",
        &[include_bytes!("../scripts/sample_mail/Spam/0001-phishing.eml")],
    ),
    (
        "drafts",
        "Drafts",
        "Drafts",
        &[include_bytes!("../scripts/sample_mail/Entwürfe/0001-draft.eml")],
    ),
    ("Work", "Work", "Work", &[]),
    (
        "Work.Projects",
        "Work/Projects",
        "Work/Projects",
        &[include_bytes!("../scripts/sample_mail/Work/Projects/0001-kickoff.eml")],
    ),
];

/// The sample account.
pub fn sample_account() -> Account {
    Account {
        id: String::from(SAMPLE_EMAIL),
        email: String::from(SAMPLE_EMAIL),
        name: String::from("Ada Lovelace"),
        username: String::from(SAMPLE_EMAIL),
        imap: Server {
            host: String::from("localhost"),
            port: 1143,
        },
        smtp: Server {
            host: String::from("localhost"),
            port: 2525,
        },
        security: Security::Plain,
        auth: AuthKind::Password,
        folder: None,
        azlin: None,
        protocol: Protocol::Imap,
    }
}

/// Writes the sample account and its mail under the AzMail folder `root`, through its drive
/// (nothing when the account is there already), in `language` (a tag; its German is in `sample_de.rs`). Returns the account's folder.
pub fn install(root: &DriveFolder, language: &str) -> std::io::Result<PathBuf> {
    let account = sample_account();
    let dir = account::account_dir(root, &account.id).path();
    if account::load(root, &account.id).is_some() {
        return Ok(dir);
    }
    let store = MailStore::new(account::mail_root(root, &account));
    // The test server's messages are old; a folder other than the Inbox is read already.
    let seen = [String::from("\\Seen")];
    for (key, server_name, display, messages) in MAIL {
        let display = &azul_appkit::sample::content(language, display, sample_de::FOLDERS);
        let messages: Vec<Vec<u8>> = messages.iter().map(|bytes| said(language, bytes)).collect();
        // a test build can swap the Inbox for a long mailbox (the list's scroll scenarios)
        #[cfg(feature = "test-hooks")]
        if *key == "inbox" {
            if let Some(long) = synthetic_inbox() {
                let filed: Vec<Filed<'_>> = long.iter().map(|bytes| (bytes.as_slice(), &NO_FLAGS[..])).collect();
                file_folder(&store, key, server_name, display, &filed)?;
                continue;
            }
        }
        if *key == "inbox" {
            // the showcase first (a clock time of each day back from today), then the four of the test server, unread
            let showcase = sample_showcase::mails(chrono::Local::now().date_naive(), &chrono::Local, language);
            let mut filed: Vec<Filed<'_>> = showcase
                .iter()
                .map(|mail| (mail.bytes.as_slice(), mail.flags.as_slice()))
                .collect();
            filed.extend(messages.iter().map(|bytes| (bytes.as_slice(), &NO_FLAGS[..])));
            file_folder(&store, key, server_name, display, &filed)?;
            continue;
        }
        let filed: Vec<Filed<'_>> = messages.iter().map(|bytes| (bytes.as_slice(), &seen[..])).collect();
        file_folder(&store, key, server_name, display, &filed)?;
    }
    file_held(&store)?;
    account::save(root, &account)?;
    let settings = SendSettings {
        route: SendRoute::Smtp {
            host: String::from("localhost"),
            port: 2525,
        },
        tls: TlsPolicy::Off,
        ..SendSettings::default()
    };
    settings.save(root, &account.id)?;
    Ok(dir)
}

/// The mail `bytes` of the test server in `language`: its words are said in German, a mail in another encoding stays.
fn said(language: &str, bytes: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) if azul_appkit::sample::is_german(language) => {
            sample_de::MAILS.iter().fold(text.replace("\r\n", "\n"), |text, (english, german)| text.replace(english, german)).into_bytes()
        }
        Ok(_) | Err(_) => bytes.to_vec(),
    }
}

/// What a Send/Receive of yesterday took out of the Inbox: File > Info > Restore Mail has something to show.
fn file_held(store: &MailStore) -> std::io::Result<()> {
    let day = 24 * 60 * 60;
    let yesterday = chrono::Utc::now().timestamp() - day;
    let stamp = azul_storage::time::amz_date(u64::try_from(yesterday).unwrap_or(0));
    let held = store::removed_prefix("inbox", &stamp);
    let mut lines = Vec::new();
    for (uid, (from, subject)) in (1..).zip([
        ("Ben Okafor <ben@example.org>", "Tickets for Saturday"),
        ("Cleo Winter <cleo@example.org>", "The recipe you asked for"),
    ]) {
        let sent = yesterday - i64::from(uid) * day;
        let date = chrono::DateTime::from_timestamp(sent, 0).unwrap_or_default().to_rfc2822();
        let bytes = format!(
            "From: {from}\r\nTo: {SAMPLE_EMAIL}\r\nSubject: {subject}\r\nDate: {date}\r\n\
             Message-ID: <held-{uid}@example.org>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSee you soon.\r\n"
        )
        .into_bytes();
        store.put(&format!("{held}/{uid}.eml"), &bytes)?;
        let path = format!("{}/{uid}.eml", store::folder_prefix("inbox"));
        lines.push(message::index_entry(uid, &bytes, &[], Some(sent), &path));
    }
    store.put(&format!("{held}/{}", store::INDEX_FILE), store::index_to_jsonl(&lines).as_bytes())
}

/// A message of the sample as it is filed: its bytes and its flags.
pub(crate) type Filed<'a> = (&'a [u8], &'a [String]);

/// The flags of an unread message: none.
pub(crate) static NO_FLAGS: [String; 0] = [];

/// One folder: every message under UIDs 1.., its index and its state.
pub(crate) fn file_folder(
    store: &MailStore,
    key: &str,
    server_name: &str,
    display: &str,
    messages: &[Filed<'_>],
) -> std::io::Result<()> {
    let mut index: Vec<IndexEntry> = Vec::with_capacity(messages.len());
    for (i, (bytes, flags)) in messages.iter().enumerate() {
        let uid = i as u32 + 1;
        // Filed under the month of its Date header (the server's arrival time would be used
        // by a sync).
        let date = message::parse_view(bytes)
            .map(|v| v.date)
            .unwrap_or_default();
        let secs = chrono::DateTime::parse_from_rfc3339(&date)
            .map(|d| d.timestamp())
            .unwrap_or(0);
        let (year, month) = message::year_month(secs);
        let path = store::message_key(key, year, month, uid);
        store.put(&path, bytes)?;
        index.push(message::index_entry(uid, bytes, flags, Some(secs), &path));
    }
    store.put(
        &store::index_key(key),
        store::index_to_jsonl(&index).as_bytes(),
    )?;
    let mut state = FolderState::create(server_name, display, 1);
    state.last_uid = messages.len() as u32;
    state.messages = messages.len() as u64;
    store.put(&store::state_key(key), state.to_json().as_bytes())
}

/// The variable that makes the sample's Inbox a long mailbox: the number of messages (a test build
/// only: `--features test-hooks`).
#[cfg(feature = "test-hooks")]
const SAMPLE_MESSAGES_VAR: &str = "AZMAIL_SAMPLE_MESSAGES";

/// The most messages a long sample mailbox takes: it is a test of the list, not a mailbox.
#[cfg(feature = "test-hooks")]
const MAX_SYNTHETIC: usize = 20_000;

/// `AZMAIL_SAMPLE_MESSAGES=<n>`: the Inbox of the sample holds `n` synthetic messages instead of
/// its four, newest first ([`synthetic_message`]); `None` where the variable is unset, is no number
/// or is 0. More than [`MAX_SYNTHETIC`] is cut to it, with a line on stderr.
#[cfg(feature = "test-hooks")]
fn synthetic_inbox() -> Option<Vec<Vec<u8>>> {
    let asked: usize = std::env::var(SAMPLE_MESSAGES_VAR).ok()?.trim().parse().ok()?;
    if asked == 0 {
        return None;
    }
    let count = asked.min(MAX_SYNTHETIC);
    if count < asked {
        eprintln!(
            "[azmail] {SAMPLE_MESSAGES_VAR}={asked} is more than a test mailbox takes: {count} messages made"
        );
    }
    Some((1..=count).map(synthetic_message).collect())
}

/// Message `n` of a long sample mailbox (1 is the newest): plain text, dated in 2020 a minute apart,
/// so that every one stands in the same date group ("Older") and the order of the list is the
/// number of the message.
#[cfg(any(test, feature = "test-hooks"))]
fn synthetic_message(n: usize) -> Vec<u8> {
    // 2020-12-31 23:00:00 UTC, less a minute for every message
    let seconds = 1_609_455_600_i64 - i64::try_from(n).unwrap_or(0) * 60;
    let date = chrono::DateTime::from_timestamp(seconds, 0)
        .unwrap_or_default()
        .to_rfc2822();
    format!(
        "From: Sender {n:04} <sender{n:04}@example.org>\r\nTo: ada@example.org\r\n\
         Subject: Message {n:04}\r\nDate: {date}\r\nMessage-ID: <synthetic-{n:04}@example.org>\r\n\
         MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
         Body of message {n:04}.\r\n"
    )
    .into_bytes()
}

#[cfg(test)]
#[path = "sample_long_test.rs"]
mod sample_long_test;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MailFolder, TempDir};

    #[test]
    fn the_sample_account_is_filed_like_a_synced_one_once() {
        let dir = TempDir::new("sample");
        let at = install(&dir.folder(), "en").unwrap();
        assert_eq!(at, dir.0.join(SAMPLE_EMAIL));
        let (accounts, skipped) = account::load_all(&dir.folder());
        assert!(skipped.is_empty());
        assert_eq!(accounts, vec![sample_account()]);
        let store = MailStore::new(account::mail_root(&dir.folder(), &sample_account()));
        assert_eq!(
            store.folders(),
            vec!["Work", "Work.Projects", "drafts", "inbox", "sent", "spam"]
        );
        let inbox = store::index_from_jsonl(
            &String::from_utf8(store.get(&store::index_key("inbox")).unwrap()).unwrap(),
        );
        assert_eq!(inbox.len(), 16, "the showcase's twelve and the test server's four");
        assert!(inbox.iter().any(|e| e.subject == "Offer for Q4"));
        let garden = inbox
            .iter()
            .find(|e| e.subject == "Garden Weekly: bulbs, frost and a sale")
            .expect("a message of the test server");
        assert!(garden.flags.is_empty(), "the test server's messages are unread");
        assert!(
            inbox.iter().any(|e| e.flags.iter().any(|f| f == "\\Seen")),
            "some of the showcase is read"
        );
        let settings = SendSettings::load(&dir.folder(), SAMPLE_EMAIL);
        assert_eq!(settings.tls, TlsPolicy::Off);
        // A second run leaves it alone.
        std::fs::write(at.join("marker"), b"x").unwrap();
        install(&dir.folder(), "en").unwrap();
        assert!(at.join("marker").is_file());
    }
}
