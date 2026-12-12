//! AzMail used like a person uses it, on an account of each kind - IMAP, POP3 and JMAP - against Stalwart, the mail
//! server of the self-hosted setup (started with its users by `scripts/ci/stalwart_setup.py`; the variables are
//! `AZMAIL_STALWART_*`). Ignored unless the cargo feature `real-server` is on.
//!
//! One scenario for the three kinds: sign in and download, read (text, HTML, attachments, in another charset), look
//! for a word (here, and on the server where it can), mark read and starred (the other device sees them where the
//! server keeps flags), file mail in a folder, delete to the Trash and for good, make, rename and delete a folder,
//! write and send a mail with an attachment, receive and answer it (one conversation), save a draft, and read it all
//! again without a connection. What differs by kind is what the scenario asserts: a POP3 account's folders are files
//! on this computer, so another device does not see them.

use std::{path::PathBuf, sync::Arc};

use azmail_core::testutil::LoopbackHttp;

use crate::{
    account::{self, Account, AuthKind, Protocol, Secret, Security, Server},
    folders,
    imap_actions::ImapAction,
    imap_client::ImapSource,
    imap_watch::Waiter,
    jmap_source::JmapSource,
    listing::{flags_key, LocalFlags},
    message,
    pop3_source::Pop3Source,
    rules::{Action, Condition, Match, Rule, RuleSet},
    search::{self, Scope},
    send::{self, JmapLink, OutgoingMail, SendRoute, SendSettings, SendStatus, TlsPolicy},
    sources,
    store::{index_from_jsonl, index_key, DriveFolder, IndexEntry, MailStore},
    sync::{IdleEvent, MailSource, SyncOptions, SyncReport},
    testutil::{MailFolder, TempDir},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Imap,
    Pop3,
    Jmap,
}

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: these tests run through scripts/ci/mail_server_job.sh"))
}

fn port(name: &str) -> u16 {
    var(name).parse().expect("a port number")
}

fn ca() -> PathBuf {
    PathBuf::from(var("AZMAIL_STALWART_CA"))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn address(n: u32) -> String {
    format!("t{n:02}@{}", var("AZMAIL_STALWART_DOMAIN"))
}

fn account(kind: Kind, n: u32) -> Account {
    let host = var("AZMAIL_STALWART_HOST");
    let (incoming_port, security, protocol) = match kind {
        Kind::Imap => (port("AZMAIL_STALWART_IMAP_TLS_PORT"), Security::Tls, Protocol::Imap),
        Kind::Pop3 => (
            port("AZMAIL_STALWART_POP3_TLS_PORT"),
            Security::Tls,
            Protocol::Pop3 { delete_after_download: false },
        ),
        // JMAP over plain HTTP on this computer: the test's own client speaks http only to a loopback server.
        Kind::Jmap => (port("AZMAIL_STALWART_HTTP_PORT"), Security::Plain, Protocol::Jmap { session_url: String::new() }),
    };
    Account {
        id: address(n),
        email: address(n),
        name: format!("Tester {n}"),
        username: address(n),
        imap: Server { host: host.clone(), port: incoming_port },
        smtp: match kind {
            Kind::Jmap => Server { host: String::new(), port: 0 },
            _ => Server { host, port: port("AZMAIL_STALWART_SUBMISSIONS_PORT") },
        },
        security,
        auth: AuthKind::Password,
        folder: None,
        azlin: None,
        protocol,
    }
}

fn secret() -> Secret {
    Secret::new(var("AZMAIL_STALWART_PASSWORD"))
}

fn open(account: &Account, store: &MailStore) -> Result<Box<dyn MailSource>, crate::sync::SyncError> {
    let ca = ca();
    Ok(match &account.protocol {
        Protocol::Imap => Box::new(ImapSource::connect(account, &secret(), None, Some(ca.as_path()))?),
        Protocol::Pop3 { .. } => Box::new(Pop3Source::connect(account, &secret(), None, Some(ca.as_path()), store.clone(), now())?),
        Protocol::Jmap { .. } => Box::new(JmapSource::connect(account, &secret(), Arc::new(LoopbackHttp), store.clone(), now())?),
    })
}

fn options() -> SyncOptions {
    SyncOptions { now: now(), ..SyncOptions::default() }
}

/// Send / Receive, as the program runs it.
fn sync(account: &Account, store: &MailStore) -> SyncReport {
    let mut source = open(account, store).unwrap_or_else(|e| panic!("{} cannot sign in: {e}", account.id));
    sources::sync(&mut *source, account, store, &options(), &Ok(crate::rules::RuleSet::default()), &mut |_| true)
        .unwrap_or_else(|e| panic!("the sync of {} failed: {e}", account.id))
}

/// A folder command or a mark push, as the program runs it.
fn act(account: &Account, store: &MailStore, action: ImapAction) -> u64 {
    let describe = format!("{action:?}");
    sources::act(account, store, &action, &options(), &|| open(account, store))
        .unwrap_or_else(|e| panic!("{describe} on {} failed: {e}", account.id))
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
        .unwrap_or_else(|| panic!("no {subject:?} in {folder}: {:?}", index(store, folder).iter().map(|e| &e.subject).collect::<Vec<_>>()))
}

fn has(entry: &IndexEntry, flag: &str) -> bool {
    entry.flags.iter().any(|f| f.eq_ignore_ascii_case(flag))
}

/// The sending settings of an account: its own server, signed in, and the program's trust in this server's
/// certificate; a JMAP account sends by JMAP over the loopback client.
fn settings(account: &Account) -> SendSettings {
    SendSettings {
        route: SendRoute::Submission,
        tls: TlsPolicy::Implicit,
        extra_ca_file: Some(ca()),
        sign_in: Some(secret()),
        jmap: matches!(account.protocol, Protocol::Jmap { .. }).then(|| JmapLink(Arc::new(LoopbackHttp))),
        ..SendSettings::default()
    }
}

/// Sends `mail` from the account, which is saved under `root` like the program saves it.
fn send_from(root: &DriveFolder, account: &Account, mail: &OutgoingMail) -> SendStatus {
    account::save(root, account).expect("the account file");
    send::send_mail(root, &account.id, &settings(account), mail)
}

fn letter(from: &Account, to: &Account, subject: &str) -> OutgoingMail {
    OutgoingMail {
        from: from.sender(),
        to: vec![to.sender()],
        subject: subject.to_string(),
        text_body: String::from("Hello from the loop test.\nA second line with a ladder.\n"),
        html_body: Some(String::from("<p>Hello from the <b>loop</b> test.</p>")),
        attachments: vec![send::Attachment {
            file_name: String::from("note.txt"),
            mime_type: String::from("text/plain"),
            bytes: b"an attachment\n".to_vec(),
        }],
        ..OutgoingMail::default()
    }
}

/// The whole loop of one account kind. `me` and `peer` are user numbers; the peer reads with IMAP.
fn the_whole_loop(kind: Kind, me: u32, peer: u32) {
    let root_dir = TempDir::new(&format!("stalwart-loop-{kind:?}"));
    let root = root_dir.folder();
    let mine = account(kind, me);
    let theirs = account(Kind::Imap, peer);
    account::save(&root, &mine).unwrap();
    let store = MailStore::new(account::mail_root(&root, &mine));
    let inbox_size: usize = var("AZMAIL_STALWART_INBOX").parse().unwrap();

    // ---- sign in and download
    let first = sync(&mine, &store);
    assert!(first.fetched() >= inbox_size as u64, "{kind:?}: {first:?}");
    assert_eq!(index(&store, "inbox").len(), inbox_size, "{kind:?}: the Inbox is the fixture's");
    // Nothing is downloaded twice.
    assert_eq!(sync(&mine, &store).fetched(), 0, "{kind:?}");

    // ---- read: text, HTML, attachments, another charset
    let plain = entry(&store, "inbox", "Garden plan for Saturday");
    let view = message::parse_view(&store.get(&plain.path).unwrap()).expect("a message");
    assert!(view.text.contains("ladder"), "{view:?}");
    let html = entry(&store, "inbox", "Garden Weekly: bulbs, frost and a sale");
    assert!(message::parse_view(&store.get(&html.path).unwrap()).unwrap().html.is_some());
    let invoice = entry(&store, "inbox", "Invoice and the minutes");
    assert_eq!(message::parse_view(&store.get(&invoice.path).unwrap()).unwrap().attachments.len(), 3, "{kind:?}");
    let latin = entry(&store, "inbox", "Café et thé");
    assert!(message::parse_view(&store.get(&latin.path).unwrap()).unwrap().text.contains("très"));

    // ---- look for a word: here, and on the server where there is one to ask
    let hits = search::search(&store, "ladder", &Scope::AllFolders, &search::Options::default(), &mut || false);
    assert!(hits.iter().any(|h| h.uid == plain.uid), "{kind:?}: {hits:?}");
    {
        let mut source = open(&mine, &store).unwrap();
        source.select("INBOX").unwrap();
        let found = source.search_text(&["ladder"]).unwrap();
        match kind {
            Kind::Pop3 => assert_eq!(found, None, "a POP3 server cannot search"),
            _ => assert!(found.is_some_and(|uids| uids.contains(&plain.uid)), "{kind:?} server search"),
        }
        source.close();
    }

    // ---- mark read and starred; another device sees it where the server keeps flags
    let mut marks = LocalFlags::create();
    marks.read.insert(plain.uid, true);
    marks.flagged.insert(plain.uid, true);
    store.put(&flags_key("inbox"), marks.to_json().as_bytes()).unwrap();
    assert!(act(&mine, &store, ImapAction::PushMarks { folder: String::from("inbox") }) >= 2, "{kind:?}");
    let marked = entry(&store, "inbox", "Garden plan for Saturday");
    assert!(has(&marked, "\\Seen") && has(&marked, "\\Flagged"), "{kind:?}: {marked:?}");
    let other_dir = TempDir::new(&format!("stalwart-loop-{kind:?}-other-device"));
    let other = MailStore::new(other_dir.folder());
    if kind != Kind::Pop3 {
        sync(&mine, &other);
        let there = entry(&other, "inbox", "Garden plan for Saturday");
        assert!(has(&there, "\\Seen") && has(&there, "\\Flagged"), "{kind:?}: the second device: {there:?}");
    }

    // ---- file mail in a folder of my own, copy, delete to the Trash, and for good
    act(&mine, &store, ImapAction::CreateFolder { name: String::from("Loop Receipts") });
    assert!(store.folders().iter().any(|f| f == "Loop Receipts"), "{kind:?}: {:?}", store.folders());
    let invoice_uid = entry(&store, "inbox", "Invoice and the minutes").uid;
    act(&mine, &store, ImapAction::Move { from: String::from("inbox"), uids: vec![invoice_uid], to: String::from("Loop Receipts") });
    assert!(index(&store, "inbox").iter().all(|e| e.subject != "Invoice and the minutes"), "{kind:?}");
    entry(&store, "Loop Receipts", "Invoice and the minutes");
    let latin_uid = entry(&store, "inbox", "Café et thé").uid;
    act(&mine, &store, ImapAction::CopyTo { from: String::from("inbox"), uids: vec![latin_uid], to: String::from("Loop Receipts") });
    entry(&store, "inbox", "Café et thé");
    entry(&store, "Loop Receipts", "Café et thé");
    let doomed = entry(&store, "inbox", "Preis: 5 € “brutto”").uid;
    act(&mine, &store, ImapAction::Delete { folder: String::from("inbox"), uids: vec![doomed] });
    assert!(index(&store, "inbox").iter().all(|e| e.subject != "Preis: 5 € “brutto”"), "{kind:?}");
    let trashed = entry(&store, "trash", "Preis: 5 € “brutto”").uid;
    act(&mine, &store, ImapAction::Delete { folder: String::from("trash"), uids: vec![trashed] });
    assert!(index(&store, "trash").iter().all(|e| e.subject != "Preis: 5 € “brutto”"), "{kind:?}");
    // The folder commands: rename, then delete.
    act(&mine, &store, ImapAction::RenameFolder { folder: String::from("Loop Receipts"), name: String::from("Loop Bills") });
    assert!(store.folders().iter().any(|f| f == "Loop Bills"), "{kind:?}: {:?}", store.folders());
    if kind != Kind::Pop3 {
        // A second device finds the folder and its mail where the server keeps them.
        sync(&mine, &other);
        entry(&other, "Loop Bills", "Invoice and the minutes");
    }
    let bills_uid = entry(&store, "Loop Bills", "Café et thé").uid;
    act(&mine, &store, ImapAction::Move { from: String::from("Loop Bills"), uids: vec![bills_uid], to: String::from("inbox") });
    act(&mine, &store, ImapAction::DeleteFolder { folder: String::from("Loop Bills") });
    assert!(!store.folders().iter().any(|f| f == "Loop Bills"), "{kind:?}: {:?}", store.folders());

    // ---- write: a mail with an attachment, to the peer; the peer reads it and answers; one conversation
    let subject = format!("Loop test {kind:?}");
    let status = send_from(&root, &mine, &letter(&mine, &theirs, &subject));
    assert!(matches!(status, SendStatus::Sent { .. }), "{kind:?}: {status:?}");
    let peer_root = TempDir::new(&format!("stalwart-loop-{kind:?}-peer"));
    let peer_store = MailStore::new(account::mail_root(&peer_root.folder(), &theirs));
    let mut got = None;
    for _ in 0..30 {
        sync(&theirs, &peer_store);
        if let Some(found) = index(&peer_store, "inbox").into_iter().find(|e| e.subject == subject) {
            got = Some(found);
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let got = got.unwrap_or_else(|| panic!("{kind:?}: the peer got no mail"));
    let received = message::parse_view(&peer_store.get(&got.path).unwrap()).unwrap();
    assert!(received.from.contains(&address(me)), "{received:?}");
    assert_eq!(received.attachments.len(), 1, "{kind:?}: {received:?}");
    assert!(received.html.is_some() && received.text.contains("ladder"), "{kind:?}: {received:?}");
    let reply = crate::compose::reply_fields(&received, &address(peer), false);
    assert_eq!(reply.subject, format!("Re: {subject}"));
    let mut answer = letter(&theirs, &mine, &reply.subject);
    answer.in_reply_to = reply.in_reply_to.clone();
    answer.references = reply.references.clone();
    answer.attachments.clear();
    let status = send_from(&peer_root.folder(), &theirs, &answer);
    assert!(matches!(status, SendStatus::Sent { .. }), "{kind:?}: the reply: {status:?}");
    let mut answered = false;
    for _ in 0..30 {
        sync(&mine, &store);
        if index(&store, "inbox").iter().any(|e| e.subject == format!("Re: {subject}")) {
            answered = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    assert!(answered, "{kind:?}: the reply did not come");
    // My Sent folder has what I sent: one copy, whatever kind of account.
    let sent: Vec<IndexEntry> = index(&store, "sent").into_iter().filter(|e| e.subject == subject).collect();
    assert_eq!(sent.len(), 1, "{kind:?}: {sent:?}");
    // The sent mail and its answer are one conversation.
    let mut both = index(&store, "inbox");
    both.extend(sent);
    // The UIDs of two folders may meet: one number for each line.
    for (n, line) in both.iter_mut().enumerate() {
        line.uid = u32::try_from(n + 1).unwrap();
    }
    let conversations = crate::thread::conversations(&both);
    let together = conversations.iter().any(|c| {
        let subjects: Vec<&str> = both.iter().filter(|e| c.contains(&e.uid)).map(|e| e.subject.as_str()).collect();
        subjects.contains(&subject.as_str()) && subjects.contains(&format!("Re: {subject}").as_str())
    });
    assert!(together, "{kind:?}: {conversations:?}");

    // ---- a draft: kept on the server for the kinds that have one, on this computer for POP3
    let draft = letter(&mine, &theirs, &format!("Draft {kind:?}"));
    let bytes = crate::compose::draft_bytes(&draft, now());
    crate::compose::save_draft(&store.folder().clone(), None, &bytes, now()).expect("the draft is saved");
    sync(&mine, &store);
    assert_eq!(index(&store, "drafts").iter().filter(|e| e.subject == format!("Draft {kind:?}")).count(), 1, "{kind:?}");
    if kind != Kind::Pop3 {
        sync(&mine, &other);
        entry(&other, "drafts", &format!("Draft {kind:?}"));
    }

    // ---- offline: everything above is on this computer and reads without a connection
    let again = entry(&store, "inbox", "Garden plan for Saturday");
    assert!(message::parse_view(&store.get(&again.path).unwrap()).is_some());
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn an_imap_account_does_the_whole_loop() {
    the_whole_loop(Kind::Imap, 1, 2);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn a_pop3_account_does_the_whole_loop() {
    the_whole_loop(Kind::Pop3, 3, 4);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn a_jmap_account_does_the_whole_loop() {
    the_whole_loop(Kind::Jmap, 5, 6);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn three_accounts_of_three_kinds_side_by_side_keep_their_own_mail() {
    let dir = TempDir::new("stalwart-three-accounts");
    let root = dir.folder();
    let accounts = [account(Kind::Imap, 7), account(Kind::Pop3, 8), account(Kind::Jmap, 9)];
    let mut stores = Vec::new();
    for a in &accounts {
        account::save(&root, a).unwrap();
        stores.push(MailStore::new(account::mail_root(&root, a)));
    }
    let (loaded, skipped) = account::load_all(&root);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(loaded.len(), 3);
    assert_eq!(
        loaded.iter().map(|a| a.protocol.name()).collect::<Vec<_>>(),
        vec!["imap", "pop3", "jmap"],
        "the accounts come back as kinds"
    );
    for (a, store) in accounts.iter().zip(&stores) {
        sync(a, store);
        assert_eq!(index(store, "inbox").len(), var("AZMAIL_STALWART_INBOX").parse::<usize>().unwrap(), "{}", a.id);
    }
    // One account's mark touches no other.
    let mut marks = LocalFlags::create();
    marks.read.insert(index(&stores[0], "inbox")[0].uid, true);
    stores[0].put(&flags_key("inbox"), marks.to_json().as_bytes()).unwrap();
    act(&accounts[0], &stores[0], ImapAction::PushMarks { folder: String::from("inbox") });
    for store in &stores[1..] {
        assert!(crate::read_flags(store, "inbox").unwrap().read.is_empty());
    }
}

/// A message with an ID of its own, so that no other account has it.
fn moving_letter(n: u32) -> Vec<u8> {
    format!(
        "Message-ID: <moving-{n}@migrate.example.org>\r\nDate: Wed, 30 Sep 2026 10:{n:02}:00 +0200\r\n\
         From: Ada <ada@example.net>\r\nTo: tester@example.org\r\nSubject: Moving {n}\r\n\r\nBody {n}\r\n"
    )
    .into_bytes()
}

/// Mail moved from an IMAP account into `new`, which another server speaks for: its folder made, its messages filed
/// with their read marks, the Inbox the new account has already left alone, and a second run that copies nothing.
fn moves_mail(old_kind: Kind, old_n: u32, new_kind: Kind, new_n: u32) {
    let root_dir = TempDir::new(&format!("stalwart-move-{old_kind:?}-{new_kind:?}"));
    let root = root_dir.folder();
    let (old, new) = (account(old_kind, old_n), account(new_kind, new_n));
    for a in [&old, &new] {
        account::save(&root, a).unwrap();
    }
    let old_store = MailStore::new(account::mail_root(&root, &old));
    let new_store = MailStore::new(account::mail_root(&root, &new));
    // The old account has a folder the new one lacks, with two messages in it.
    {
        let mut source = open(&old, &old_store).unwrap();
        source.create_folder("Moving").unwrap();
        for n in [1, 2] {
            source
                .append("Moving", &moving_letter(n), &["\\Seen"], Some(1_790_000_000 + i64::from(n)))
                .unwrap();
        }
        source.close();
    }
    // The new account has been read before: its own Inbox is in its local copy.
    sync(&new, &new_store);
    let run = || {
        let mut from = open(&old, &old_store).unwrap();
        let mut to = open(&new, &new_store).unwrap();
        let existing = crate::migrate::existing_ids(&new_store);
        let report = crate::migrate::copy_all(&mut *from, &mut *to, &new_store, &existing, &mut |_, _| true)
            .unwrap_or_else(|e| panic!("{old_kind:?} to {new_kind:?}: {e}"));
        from.close();
        to.close();
        report
    };
    let first = run();
    assert!(first.failed.is_empty(), "{old_kind:?} to {new_kind:?}: {first:?}");
    assert!(first.copied >= 2, "{old_kind:?} to {new_kind:?}: {first:?}");
    assert!(first.skipped > 0, "the Inbox both accounts have is not copied again: {first:?}");
    assert_eq!(first.folders_made, vec![String::from("Moving")], "{first:?}");
    // The new account's next Send / Receive brings the folder and the two messages.
    sync(&new, &new_store);
    let folder = new_store
        .folders()
        .into_iter()
        .find(|f| index(&new_store, f).iter().any(|e| e.subject == "Moving 1"))
        .unwrap_or_else(|| panic!("{new_kind:?}: no folder with the moved mail: {:?}", new_store.folders()));
    let moved = index(&new_store, &folder);
    assert_eq!(moved.len(), 2, "{moved:?}");
    assert!(moved.iter().all(|e| has(e, "\\Seen")), "the read marks went along: {moved:?}");
    // A second run finds everything there.
    let again = run();
    assert_eq!(again.copied, 0, "{again:?}");
    assert!(again.skipped >= 2, "{again:?}");
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn mail_is_moved_from_an_imap_account_into_another_imap_account() {
    moves_mail(Kind::Imap, 11, Kind::Imap, 12);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn mail_is_moved_from_an_imap_account_into_a_jmap_account() {
    moves_mail(Kind::Imap, 13, Kind::Jmap, 14);
}

/// A message for the rules to look at.
fn rule_letter(n: u32, from: &str, subject: &str) -> Vec<u8> {
    format!(
        "Message-ID: <rules-{n}@rules.example.org>\r\nDate: Wed, 30 Sep 2026 11:{n:02}:00 +0200\r\n\
         From: {from}\r\nTo: tester@example.org\r\nSubject: {subject}\r\n\r\nBody {n}\r\n"
    )
    .into_bytes()
}

fn rule(id: &str, condition: Condition, actions: Vec<Action>) -> Rule {
    Rule {
        id: id.to_string(),
        name: id.to_string(),
        enabled: true,
        all: true,
        conditions: vec![condition],
        actions,
        stop: false,
    }
}

/// Send / Receive with the account's rules (`Err`: a rules file that cannot be used).
fn sync_with_rules(account: &Account, store: &MailStore, rules: &Result<RuleSet, String>) -> SyncReport {
    let mut source = open(account, store).unwrap_or_else(|e| panic!("{} cannot sign in: {e}", account.id));
    sources::sync(&mut *source, account, store, &options(), rules, &mut |_| true)
        .unwrap_or_else(|e| panic!("the sync of {} failed: {e}", account.id))
}

/// The rules of an account at work: mail that arrives after the rules are there is filed in a folder, marked read and
/// starred, the mail that was in the Inbox before is left alone, and the next Send / Receive looks at nothing twice.
fn rules_file_the_new_mail(kind: Kind, n: u32) {
    let root_dir = TempDir::new(&format!("stalwart-rules-{kind:?}"));
    let root = root_dir.folder();
    let me = account(kind, n);
    account::save(&root, &me).unwrap();
    let store = MailStore::new(account::mail_root(&root, &me));
    let ok = |rules: &RuleSet| Ok::<RuleSet, String>(rules.clone());
    // The Inbox the account has when the rules start.
    sync_with_rules(&me, &store, &ok(&RuleSet::default()));
    let before = index(&store, "inbox").len();
    assert!(before > 0, "{kind:?}: the fixture's Inbox");
    // A folder for the invoices, and two messages that come after.
    {
        let mut source = open(&me, &store).unwrap();
        let inbox = folders::local_mailboxes(&source.list().unwrap())
            .into_iter()
            .find(|m| m.key == "inbox")
            .expect("an Inbox")
            .server_name;
        source.create_folder("Receipts").unwrap();
        for (n, from, subject) in [(1, "Shop <billing@shop.example>", "Invoice 1"), (2, "Ada <ada@example.net>", "Hello from Ada")] {
            source.append(&inbox, &rule_letter(n, from, subject), &[], Some(1_790_000_000 + i64::from(n))).unwrap();
        }
        source.close();
    }
    let rules = RuleSet {
        rules: vec![
            rule(
                "r1",
                Condition::From { how: Match::Contains, value: String::from("billing@shop.example") },
                vec![Action::MoveTo { folder: String::from("Receipts") }],
            ),
            rule(
                "r2",
                Condition::Subject { how: Match::Contains, value: String::from("Hello") },
                vec![Action::MarkRead, Action::Flag],
            ),
            // The mail of the Inbox from before the rules is nobody's.
            rule("r3", Condition::Subject { how: Match::Contains, value: String::from("Garden") }, vec![Action::Delete]),
        ],
        ..RuleSet::default()
    };
    let report = sync_with_rules(&me, &store, &ok(&rules));
    assert!(report.rules_problem.is_none(), "{kind:?}: {report:?}");
    let outcome = report.rules.clone().unwrap_or_else(|| panic!("{kind:?}: the rules did not run: {report:?}"));
    assert_eq!((outcome.looked_at, outcome.moved, outcome.deleted), (2, 1, 0), "{kind:?}: {outcome:?}");
    assert!(outcome.marked >= 1, "{kind:?}: {outcome:?}");
    // The server agrees: the next Send / Receive changes nothing and looks at nothing.
    let again = sync_with_rules(&me, &store, &ok(&rules));
    assert_eq!(again.rules.as_ref().map(|o| o.looked_at), Some(0), "{kind:?}: {again:?}");
    let inbox = index(&store, "inbox");
    assert_eq!(inbox.len(), before + 1, "{kind:?}: the invoice left, the greeting and the old mail stayed");
    assert!(inbox.iter().any(|e| e.subject.starts_with("Garden")), "{kind:?}: the old mail is still there");
    let hello = entry(&store, "inbox", "Hello from Ada");
    assert!(has(&hello, "\\Seen") && has(&hello, "\\Flagged"), "{kind:?}: {hello:?}");
    let receipts = store
        .folders()
        .into_iter()
        .find(|f| index(&store, f).iter().any(|e| e.subject == "Invoice 1"))
        .unwrap_or_else(|| panic!("{kind:?}: the invoice is in no folder: {:?}", store.folders()));
    assert_ne!(receipts, "inbox", "{kind:?}");
    // A rules file that cannot be used stops the rules, not the sync.
    let broken = sync_with_rules(&me, &store, &Err(String::from("not a rules file")));
    assert!(broken.rules.is_none(), "{kind:?}: {broken:?}");
    assert_eq!(broken.rules_problem.as_deref(), Some("not a rules file"), "{kind:?}");
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn rules_file_the_new_mail_of_an_imap_account() {
    rules_file_the_new_mail(Kind::Imap, 15);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn rules_file_the_new_mail_of_a_jmap_account() {
    rules_file_the_new_mail(Kind::Jmap, 16);
}

/// The keywords AzMail sets (a category, the word on spam) are the server's: another device sees them, a change takes
/// the old one off, and a message that is moved takes its keywords along.
fn keywords_are_kept_by_the_server(kind: Kind, n: u32) {
    let root_dir = TempDir::new(&format!("stalwart-keywords-{kind:?}"));
    let root = root_dir.folder();
    let me = account(kind, n);
    account::save(&root, &me).unwrap();
    let store = MailStore::new(account::mail_root(&root, &me));
    sync(&me, &store);
    let inbox = index(&store, "inbox");
    assert!(inbox.len() >= 2, "{kind:?}: the fixture's Inbox");
    let (first, second) = (inbox[0].clone(), inbox[1].clone());
    // What another device sees: a new copy of the account each time.
    let mut devices = Vec::new();
    let mut elsewhere = |folder: &str, which: &IndexEntry| -> IndexEntry {
        let dir = TempDir::new(&format!("stalwart-keywords-{kind:?}-device-{}", devices.len()));
        let other = MailStore::new(dir.folder());
        devices.push(dir);
        sync(&me, &other);
        index(&other, folder)
            .into_iter()
            .find(|e| e.subject == which.subject && e.date == which.date)
            .unwrap_or_else(|| panic!("{kind:?}: {:?} is not in {folder} of the other device", which.subject))
    };
    let set = |uid: u32, add: &[&str], remove: &[&str]| {
        act(
            &me,
            &store,
            ImapAction::SetKeywords {
                folder: String::from("inbox"),
                uids: vec![uid],
                add: add.iter().map(|k| k.to_string()).collect(),
                remove: remove.iter().map(|k| k.to_string()).collect(),
            },
        )
    };
    // A category: set, seen by the other device, changed.
    assert_eq!(set(first.uid, &["azlin.cat.shop"], &[]), 1, "{kind:?}");
    assert!(has(&entry(&store, "inbox", &first.subject), "azlin.cat.shop"), "{kind:?}");
    let there = elsewhere("inbox", &first);
    assert!(has(&there, "azlin.cat.shop"), "{kind:?}: the other device: {there:?}");
    assert!(!has(&elsewhere("inbox", &second), "azlin.cat.shop"), "{kind:?}: the other message has none");
    set(first.uid, &["azlin.cat.news"], &["azlin.cat.shop"]);
    let there = elsewhere("inbox", &first);
    assert!(has(&there, "azlin.cat.news") && !has(&there, "azlin.cat.shop"), "{kind:?}: {there:?}");
    // The word on spam: the message is judged to be junk and moved; both words and the category go along.
    act(&me, &store, ImapAction::CreateFolder { name: String::from("Judged") });
    let moved = act(
        &me,
        &store,
        ImapAction::Judge {
            folder: String::from("inbox"),
            uids: vec![first.uid],
            junk: true,
            to: Some(String::from("Judged")),
        },
    );
    assert_eq!(moved, 1, "{kind:?}");
    assert!(index(&store, "inbox").iter().all(|e| e.uid != first.uid), "{kind:?}: it left the Inbox");
    let here = entry(&store, "Judged", &first.subject);
    assert!(has(&here, "$junk") && !has(&here, "$notjunk") && has(&here, "azlin.cat.news"), "{kind:?}: {here:?}");
    let there = elsewhere("Judged", &first);
    assert!(has(&there, "$junk") && has(&there, "azlin.cat.news"), "{kind:?}: the other device: {there:?}");
    // The person leaves the other message where it is: it is marked as not junk, and stays.
    let kept = act(
        &me,
        &store,
        ImapAction::Judge {
            folder: String::from("inbox"),
            uids: vec![second.uid],
            junk: false,
            to: None,
        },
    );
    assert_eq!(kept, 1, "{kind:?}");
    assert!(has(&entry(&store, "inbox", &second.subject), "$notjunk"), "{kind:?}");
    let there = elsewhere("inbox", &second);
    assert!(has(&there, "$notjunk") && !has(&there, "$junk"), "{kind:?}: the other device: {there:?}");
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn keywords_and_the_word_on_spam_are_kept_by_an_imap_server() {
    keywords_are_kept_by_the_server(Kind::Imap, 17);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn keywords_and_the_word_on_spam_are_kept_by_a_jmap_server() {
    keywords_are_kept_by_the_server(Kind::Jmap, 18);
}

fn sieve_target<'a>(account: &'a Account, secret: &'a Secret, ca: &'a std::path::Path) -> crate::sieve_run::Target<'a> {
    crate::sieve_run::Target {
        account,
        secret,
        roots: None,
        extra_ca: Some(ca),
        port: port("AZMAIL_STALWART_SIEVE_PORT"),
        transport: Arc::new(LoopbackHttp),
    }
}

/// The rules of an account are put on the server as a Sieve script, and the server files the next mail itself: the
/// mail comes into the folder with the mark, and the Inbox never holds it. A script of the person's own that is
/// active is left alone.
fn rules_on_the_server(kind: Kind, n: u32, sender_n: u32, other_n: u32) {
    let root_dir = TempDir::new(&format!("stalwart-sieve-{kind:?}"));
    let root = root_dir.folder();
    let (me, sender, other) = (account(kind, n), account(Kind::Imap, sender_n), account(Kind::Imap, other_n));
    let (secret, ca) = (secret(), ca());
    account::save(&root, &me).unwrap();
    let store = MailStore::new(account::mail_root(&root, &me));
    sync(&me, &store);
    let rules = RuleSet {
        rules: vec![rule(
            "r1",
            Condition::Subject { how: Match::Contains, value: String::from("Sieve invoice") },
            vec![Action::MoveTo { folder: String::from("Receipts") }, Action::MarkRead],
        )],
        ..RuleSet::default()
    };
    let outcome = crate::sieve_run::after_sync(&sieve_target(&me, &secret, &ca), &store, &rules)
        .unwrap_or_else(|e| panic!("{kind:?}: the script was refused: {e}"));
    assert!(matches!(outcome, crate::sieve_run::Outcome::Uploaded(_)), "{kind:?}: {outcome:?}");
    // The same rules: nothing is put again.
    let again = crate::sieve_run::after_sync(&sieve_target(&me, &secret, &ca), &store, &rules);
    assert_eq!(again, Ok(crate::sieve_run::Outcome::Current), "{kind:?}");
    // Mail that comes now is filed by the server (no rule runs here: this Send / Receive has none).
    let subject = format!("Sieve invoice {kind:?}");
    let sender_root = TempDir::new(&format!("stalwart-sieve-{kind:?}-sender"));
    let status = send_from(&sender_root.folder(), &sender, &letter(&sender, &me, &subject));
    assert!(matches!(status, SendStatus::Sent { .. }), "{kind:?}: {status:?}");
    let mut filed = None;
    for _ in 0..30 {
        sync(&me, &store);
        filed = store.folders().into_iter().find(|f| f != "inbox" && index(&store, f).iter().any(|e| e.subject == subject));
        if filed.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let folder = filed.unwrap_or_else(|| panic!("{kind:?}: the server did not file the mail: {:?}", store.folders()));
    let mail = entry(&store, &folder, &subject);
    assert!(has(&mail, "\\Seen"), "{kind:?}: {mail:?}");
    assert!(index(&store, "inbox").iter().all(|e| e.subject != subject), "{kind:?}: the Inbox never held it");

    // Another account has a script of its own that runs: AzMail leaves it as it is.
    account::save(&root, &other).unwrap();
    let other_store = MailStore::new(account::mail_root(&root, &other));
    {
        let target = sieve_target(&other, &secret, &ca);
        let mut session = crate::sieve_run::managesieve_session(&target)
            .unwrap_or_else(|e| panic!("{e}"))
            .expect("the server has ManageSieve");
        session.put("mine", "keep;").unwrap();
        session.set_active("mine").unwrap();
        session.logout();
    }
    let declined = crate::sieve_run::after_sync(&sieve_target(&other, &secret, &ca), &other_store, &rules);
    assert_eq!(declined, Ok(crate::sieve_run::Outcome::Declined(String::from("mine"))), "{kind:?}");
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn the_rules_of_an_imap_account_are_put_on_the_server_over_managesieve_and_it_files_the_mail() {
    rules_on_the_server(Kind::Imap, 19, 20, 21);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn the_rules_of_a_jmap_account_are_put_on_the_server_and_it_files_the_mail() {
    rules_on_the_server(Kind::Jmap, 22, 23, 24);
}

/// A JMAP account that listens on the server's event stream hears of a new mail by itself: no Send / Receive runs
/// until the stream says that mail changed, and then the mail is there.
fn the_stream_says_that_mail_came(n: u32, sender_n: u32) {
    let root_dir = TempDir::new("stalwart-push");
    let root = root_dir.folder();
    let (me, sender) = (account(Kind::Jmap, n), account(Kind::Imap, sender_n));
    let (secret, ca) = (secret(), ca());
    account::save(&root, &me).unwrap();
    let store = MailStore::new(account::mail_root(&root, &me));
    sync(&me, &store);
    let mut push = crate::event_stream::JmapPush::connect(&me, &secret, Arc::new(LoopbackHttp), None, Some(ca.as_path()))
        .unwrap_or_else(|e| panic!("the push cannot sign in: {e}"));
    Waiter::open(&mut push, "").unwrap_or_else(|e| panic!("the stream cannot be opened: {e}"));
    let subject = String::from("Push, the stream says so");
    let sender_root = TempDir::new("stalwart-push-sender");
    let status = send_from(&sender_root.folder(), &sender, &letter(&sender, &me, &subject));
    assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
    // Only the stream's word makes the account look: no timer, no polling.
    let started = std::time::Instant::now();
    let mut found = false;
    while !found && started.elapsed() < std::time::Duration::from_secs(60) {
        match Waiter::wait(&mut push, std::time::Duration::from_secs(2)).unwrap_or_else(|e| panic!("the stream broke: {e}")) {
            IdleEvent::Changed => {
                sync(&me, &store);
                found = index(&store, "inbox").iter().any(|e| e.subject == subject);
            }
            IdleEvent::Quiet => {}
            IdleEvent::Unsupported => panic!("the server has no event stream"),
        }
    }
    assert!(found, "the stream did not say that the mail came");
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn a_jmap_account_hears_of_new_mail_over_the_event_stream() {
    the_stream_says_that_mail_came(25, 26);
}

#[cfg_attr(not(feature = "real-server"), ignore = "needs the Stalwart job (scripts/ci/mail_server_job.sh)")]
#[test]
fn a_wrong_password_and_a_closed_port_are_told_for_every_kind() {
    for kind in [Kind::Imap, Kind::Pop3, Kind::Jmap] {
        let dir = TempDir::new(&format!("stalwart-refused-{kind:?}"));
        let store = MailStore::new(dir.folder());
        let a = account(kind, 10);
        let ca = ca();
        let wrong = Secret::new(String::from("not the password"));
        let refused = match &a.protocol {
            Protocol::Imap => ImapSource::connect(&a, &wrong, None, Some(ca.as_path())).err(),
            Protocol::Pop3 { .. } => Pop3Source::connect(&a, &wrong, None, Some(ca.as_path()), store.clone(), now()).err(),
            Protocol::Jmap { .. } => JmapSource::connect(&a, &wrong, Arc::new(LoopbackHttp), store.clone(), now()).err(),
        };
        assert!(matches!(refused, Some(crate::sync::SyncError::Auth(_))), "{kind:?}: {refused:?}");
        let closed = Account { imap: Server { host: var("AZMAIL_STALWART_HOST"), port: 9 }, ..a.clone() };
        let down = open(&closed, &store);
        assert!(matches!(down, Err(crate::sync::SyncError::Connect(_))), "{kind:?}: {:?}", down.err());
    }
}
