//! The sample account (`--sample`): the test server's sample mail filed as if it had been
//! synced, so AzMail can be tried (and screenshotted) without a mail account or a network.
//!
//! `ada@example.org` ("Ada Lovelace"), IMAP `localhost:1143` without TLS (Send / Receive
//! reaches a server only when one runs there: `scripts/imap_server.py`), sending through an SMTP
//! server on `localhost:2525` without STARTTLS (`scripts/azmail_smtp_sink.py`). The mail is
//! `scripts/sample_mail/` (built into the binary): a reply with three quote levels, an HTML
//! newsletter with pictures, an attachment, a Latin-1 message, Sent, a phishing mail in Junk,
//! a draft and a nested folder. Nothing is written when the account is there already.

use std::path::PathBuf;

use crate::{
    account::{self, Account, AuthKind, Security, Server},
    message,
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

/// The variable that picks the sample mailbox: unset, the test server's sample mail; `showcase`,
/// the made-up mailbox of the website's pictures ([`SHOWCASE`]).
pub const SAMPLE_SET_VAR: &str = "AZMAIL_SAMPLE_SET";

/// The showcase mailbox: twelve messages in the Inbox (six unread, one flagged; a thread of three,
/// attachments, a newsletter with a picture of its own), two sent, a draft and a junk mail, from
/// invented people at example.org and example.net. Written by `scripts/ci/azmail_showcase_mail.py`.
const SHOWCASE: &[(&str, &str, &str, &[&[u8]])] = &[
    (
        "inbox",
        "INBOX",
        "Inbox",
        &[
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0001-seed-swap.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0002-invoice.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0003-trail-map.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0004-trail-map-reply.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0005-library.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0006-newsletter.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0007-photos.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0008-minutes.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0009-lunch.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0010-welcome.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0011-frost.eml"),
            include_bytes!("../scripts/sample_mail_showcase/INBOX/0012-trail-map-last.eml"),
        ],
    ),
    (
        "sent",
        "Sent",
        "Sent",
        &[
            include_bytes!("../scripts/sample_mail_showcase/Sent/0001-seed-swap.eml"),
            include_bytes!("../scripts/sample_mail_showcase/Sent/0002-order.eml"),
        ],
    ),
    (
        "spam",
        "Spam",
        "Spam",
        &[include_bytes!("../scripts/sample_mail_showcase/Spam/0001-junk.eml")],
    ),
    (
        "drafts",
        "Drafts",
        "Drafts",
        &[include_bytes!("../scripts/sample_mail_showcase/Drafts/0001-draft.eml")],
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
    }
}

/// Writes the sample account and its mail under the AzMail folder `root`, through its drive
/// (nothing when the account is there already). Returns the account's folder.
pub fn install(root: &DriveFolder) -> std::io::Result<PathBuf> {
    let showcase = std::env::var(SAMPLE_SET_VAR).is_ok_and(|set| set.trim() == "showcase");
    install_set(root, if showcase { SHOWCASE } else { MAIL })
}

/// [`install`] with the mail `set` (`MAIL` or `SHOWCASE`).
fn install_set(
    root: &DriveFolder,
    set: &[(&str, &str, &str, &[&[u8]])],
) -> std::io::Result<PathBuf> {
    let account = sample_account();
    let dir = account::account_dir(root, &account.id).path();
    if account::load(root, &account.id).is_some() {
        return Ok(dir);
    }
    let store = MailStore::new(account::mail_root(root, &account));
    for (key, server_name, display, messages) in set {
        // a test build can swap the Inbox for a long mailbox (the list's scroll scenarios)
        #[cfg(feature = "test-hooks")]
        if *key == "inbox" {
            if let Some(long) = synthetic_inbox() {
                let refs: Vec<&[u8]> = long.iter().map(Vec::as_slice).collect();
                file_folder(&store, key, server_name, display, &refs)?;
                continue;
            }
        }
        file_folder(&store, key, server_name, display, messages)?;
    }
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

/// One folder: every message under UIDs 1.., its index and its state.
fn file_folder(
    store: &MailStore,
    key: &str,
    server_name: &str,
    display: &str,
    messages: &[&[u8]],
) -> std::io::Result<()> {
    let mut index: Vec<IndexEntry> = Vec::with_capacity(messages.len());
    let flags = if key == "inbox" {
        Vec::new()
    } else {
        vec![String::from("\\Seen")]
    };
    for (i, bytes) in messages.iter().enumerate() {
        let flags = flags_in(bytes).unwrap_or_else(|| flags.clone());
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
        index.push(message::index_entry(uid, bytes, &flags, Some(secs), &path));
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

/// The flags a sample message names for itself in its header `X-Sample-Flags` (`\Seen \Flagged`);
/// `None` for a message without one (the folder's default holds: the Inbox unread, the rest read).
fn flags_in(bytes: &[u8]) -> Option<Vec<String>> {
    let text = String::from_utf8_lossy(bytes);
    let head = text.split("\r\n\r\n").next().unwrap_or_default();
    head.lines().find_map(|line| {
        let value = line.strip_prefix("X-Sample-Flags:")?;
        Some(value.split_whitespace().map(str::to_string).collect())
    })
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
    fn the_showcase_mailbox_is_made_up_has_six_unread_a_thread_and_attachments() {
        let dir = TempDir::new("sample-showcase");
        install_set(&dir.folder(), SHOWCASE).unwrap();
        let store = MailStore::new(account::mail_root(&dir.folder(), &sample_account()));
        let inbox = store::index_from_jsonl(
            &String::from_utf8(store.get(&store::index_key("inbox")).unwrap()).unwrap(),
        );
        assert_eq!(inbox.len(), 12);
        let unread = inbox.iter().filter(|e| !e.flags.iter().any(|f| f == "\\Seen")).count();
        assert_eq!(unread, 6, "six unread of twelve");
        assert_eq!(inbox.iter().filter(|e| e.flags.iter().any(|f| f == "\\Flagged")).count(), 1);
        let thread = inbox.iter().filter(|e| e.subject.contains("Trail map for the spring walk")).count();
        assert_eq!(thread, 3, "a thread of three");
        // Attachments: a PDF, a document and two photos; one newsletter with a picture of its own.
        let attachments = |subject: &str| {
            let entry = inbox.iter().find(|e| e.subject == subject).unwrap();
            message::attachment_parts(&store.get(&entry.path).unwrap())
                .into_iter()
                .map(|p| p.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(attachments("Invoice 2026-114: cold frame and bulbs"), vec!["invoice-2026-114.pdf"]);
        assert_eq!(attachments("Photos from the orchard").len(), 2);
        let letter = inbox.iter().find(|e| e.subject.starts_with("Garden Weekly")).unwrap();
        assert_eq!(message::inline_pictures(&store.get(&letter.path).unwrap()).len(), 1);
        // Everybody in it is made up: no address outside the domains reserved for examples.
        for entry in &inbox {
            for address in [&entry.from, &entry.to] {
                for part in address.split(',') {
                    let host = part.trim().trim_end_matches('>').rsplit('@').next().unwrap_or_default();
                    assert!(
                        host.is_empty() || host == "example.org" || host.ends_with(".example.net") || host == "example.net",
                        "{address}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_sample_account_is_filed_like_a_synced_one_once() {
        let dir = TempDir::new("sample");
        let at = install(&dir.folder()).unwrap();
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
        assert_eq!(inbox.len(), 4);
        assert!(inbox.iter().any(|e| e.subject == "Garden Weekly: bulbs, frost and a sale"));
        assert!(inbox.iter().all(|e| e.flags.is_empty()), "the inbox is unread");
        let settings = SendSettings::load(&dir.folder(), SAMPLE_EMAIL);
        assert_eq!(settings.tls, TlsPolicy::Off);
        // A second run leaves it alone.
        std::fs::write(at.join("marker"), b"x").unwrap();
        install(&dir.folder()).unwrap();
        assert!(at.join("marker").is_file());
    }
}
