//! The spam check at work: which mail of the Inbox and of Junk it suggests moving, and what it leaves alone.

use super::*;
use crate::{
    folders::Role,
    store::{index_key, index_to_jsonl, state_key, FolderState, IndexEntry},
    testutil::{MailFolder, TempDir},
};

/// What the server writes into a message it took for spam, and into one the sender's domain disowns.
const SPAMMY: &str = "X-Spam-Status: Yes, score=12.0\r\nAuthentication-Results: mx.example.org; dmarc=fail; spf=fail\r\n";
/// What a message carries that the server took for mail.
const SCORED_LOW: &str = "X-Spam-Score: -1.5\r\nAuthentication-Results: mx.example.org; spf=pass; dkim=pass; dmarc=pass\r\n";

/// A message: its number, the sender and the headers the server added.
struct Letter {
    uid: u32,
    from: &'static str,
    headers: &'static str,
    flags: &'static [&'static str],
}

fn letter(uid: u32, from: &'static str, headers: &'static str) -> Letter {
    Letter {
        uid,
        from,
        headers,
        flags: &[],
    }
}

/// Writes the folder `key` of `store`: a state file, an index and the messages.
fn write_folder(store: &MailStore, key: &str, letters: &[Letter]) {
    let state = FolderState::create(key, key, 1);
    store.put(&state_key(key), state.to_json().as_bytes()).unwrap();
    let entries: Vec<IndexEntry> = letters
        .iter()
        .map(|l| {
            let bytes = format!(
                "Message-ID: <s{uid}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: {from}\r\nTo: ben@example.org\r\n\
                 Subject: Message {uid}\r\n{headers}\r\nBody {uid}\r\n",
                uid = l.uid,
                from = l.from,
                headers = l.headers,
            )
            .into_bytes();
            let path = format!("mail/{key}/2026/09/{}.eml", l.uid);
            store.put(&path, &bytes).unwrap();
            IndexEntry {
                uid: l.uid,
                message_id: format!("s{}@example.org", l.uid),
                from: l.from.to_string(),
                subject: format!("Message {}", l.uid),
                flags: l.flags.iter().map(|f| (*f).to_string()).collect(),
                size: bytes.len() as u64,
                path,
                ..IndexEntry::default()
            }
        })
        .collect();
    store.put(&index_key(key), index_to_jsonl(&entries).as_bytes()).unwrap();
}

fn store_of(dir: &TempDir) -> MailStore {
    MailStore::new(dir.folder())
}

#[test]
fn the_folder_keys_are_the_ones_the_sidebar_gives_the_roles() {
    assert_eq!(Role::Inbox.key(), Some(INBOX));
    assert_eq!(Role::Spam.key(), Some(JUNK));
}

#[test]
fn spam_in_the_inbox_and_mail_in_junk_are_suggested_and_the_rest_is_left() {
    let dir = TempDir::new("spam-run-both");
    let store = store_of(&dir);
    write_folder(
        &store,
        INBOX,
        &[letter(1, "Friend <friend@example.net>", SCORED_LOW), letter(2, "Shop <win@spam.example>", SPAMMY), letter(3, "Ada <ada@example.net>", "")],
    );
    write_folder(&store, JUNK, &[letter(1, "Bank <bank@example.com>", SCORED_LOW), letter(2, "Pill <pill@spam.example>", SPAMMY)]);
    let rows = scan(&store, &Learned::default(), &crate::phish::Surroundings::new(), "imap.example.org").unwrap().rows;
    let seen: Vec<(&str, u32, Suggestion)> = rows.iter().map(|r| (r.folder.as_str(), r.uid, r.suggestion)).collect();
    assert_eq!(
        seen,
        [(INBOX, 2, Suggestion::ToJunk), (JUNK, 1, Suggestion::ToInbox)],
        "the spam of the Inbox goes to Junk, the mail of Junk the server scored low goes to the Inbox, a message with no sign stays: {rows:?}"
    );
    assert_eq!(rows[0].address, "win@spam.example");
    assert_eq!(rows[0].from, "Shop <win@spam.example>");
    assert!(rows[0].reasons.contains(&Reason::ServerMarked) && rows[0].reasons.contains(&Reason::DmarcFail), "{rows:?}");
    assert_eq!(rows[1].reasons, vec![Reason::ScoreLow]);
}

#[test]
fn a_message_the_person_decided_is_not_suggested_again() {
    let dir = TempDir::new("spam-run-decided");
    let store = store_of(&dir);
    let mut kept = letter(2, "Shop <win@spam.example>", SPAMMY);
    kept.flags = &["$notjunk"];
    write_folder(&store, INBOX, &[kept, letter(3, "Other <more@spam.example>", SPAMMY)]);
    let mut put_back = letter(1, "Bank <bank@example.com>", SCORED_LOW);
    put_back.flags = &["$junk"];
    write_folder(&store, JUNK, &[put_back]);
    let rows = scan(&store, &Learned::default(), &crate::phish::Surroundings::new(), "imap.example.org").unwrap().rows;
    assert_eq!(rows.iter().map(|r| (r.folder.as_str(), r.uid)).collect::<Vec<_>>(), [(INBOX, 3)], "{rows:?}");
}

#[test]
fn no_junk_folder_means_no_suggestion_to_move_into_it() {
    let dir = TempDir::new("spam-run-no-junk");
    let store = store_of(&dir);
    write_folder(&store, INBOX, &[letter(1, "Shop <win@spam.example>", SPAMMY)]);
    assert!(scan(&store, &Learned::default(), &crate::phish::Surroundings::new(), "imap.example.org").unwrap().rows.is_empty());
    assert!(scan(&store, &Learned::default(), &crate::phish::Surroundings::new(), "imap.example.org").is_ok(), "a folder that is not there is no error");
}

#[test]
fn what_the_person_decided_before_changes_the_look() {
    let dir = TempDir::new("spam-run-learned");
    let store = store_of(&dir);
    write_folder(&store, INBOX, &[letter(1, "Pill <pill@spam.example>", ""), letter(2, "Ada <ada@example.net>", SPAMMY)]);
    write_folder(&store, JUNK, &[letter(1, "Ada <ada@example.net>", "")]);
    let mut learned = Learned::default();
    learned.moved("pill@spam.example", true);
    learned.moved("ada@example.net", false);
    let rows = scan(&store, &learned, &crate::phish::Surroundings::new(), "imap.example.org").unwrap().rows;
    assert_eq!(
        rows.iter().map(|r| (r.folder.as_str(), r.uid, r.suggestion)).collect::<Vec<_>>(),
        [(INBOX, 1, Suggestion::ToJunk), (JUNK, 1, Suggestion::ToInbox)],
        "a sender moved into Junk is spam wherever they are, a sender moved out of it is mail: {rows:?}"
    );
}

#[test]
fn at_most_fifty_suggestions_are_made_and_the_newest_mail_comes_first() {
    let dir = TempDir::new("spam-run-many");
    let store = store_of(&dir);
    let letters: Vec<Letter> = (1..=120).map(|n| letter(n, "Shop <win@spam.example>", SPAMMY)).collect();
    write_folder(&store, INBOX, &letters);
    write_folder(&store, JUNK, &[letter(1, "Bank <bank@example.com>", SCORED_LOW)]);
    let rows = scan(&store, &Learned::default(), &crate::phish::Surroundings::new(), "imap.example.org").unwrap().rows;
    assert_eq!(rows.len(), SpamLimits::standard().suggestions);
    assert_eq!(rows[0].uid, 120, "the newest first");
    assert!(rows.iter().all(|r| r.folder == INBOX), "the Inbox filled the list before Junk was looked at");
}

/// The page said "Nothing to move" of a folder it had read a part of.
#[test]
fn a_look_says_what_it_did_not_get_to() {
    let dir = TempDir::new("spam-run-left");
    let store = store_of(&dir);
    let limits = SpamLimits { messages: 3, suggestions: 2 };
    let look = || scan_within(&store, &Learned::default(), &crate::phish::Surroundings::new(), "imap.example.org", &limits).unwrap();
    let fine = |n: u32| letter(n, "Friend <friend@example.net>", SCORED_LOW);
    let spam = |n: u32| letter(n, "Shop <win@spam.example>", SPAMMY);
    write_folder(&store, JUNK, &[]);
    write_folder(&store, INBOX, &[spam(1), spam(2), fine(3)]);
    let whole = look();
    assert_eq!((whole.rows.len(), whole.left_out), (2, vec![]), "as many as the limits allow: all of it");
    write_folder(&store, INBOX, &[spam(1), fine(2), fine(3), fine(4)]);
    let older = look();
    assert_eq!((older.rows.len(), older.left_out), (0, vec![LeftOut::Older]));
    write_folder(&store, INBOX, &[fine(1), spam(2), spam(3), spam(4)]);
    assert_eq!(look().left_out, [LeftOut::ListFull]);
    write_folder(&store, INBOX, &[fine(1), fine(2)]);
    store.delete("mail/inbox/2026/09/2.eml").unwrap();
    assert_eq!(look().left_out, [LeftOut::NotHere(1)]);
}

#[test]
fn the_list_of_senders_is_written_read_back_and_a_damaged_one_says_why() {
    let dir = TempDir::new("spam-run-file");
    let root = dir.folder();
    assert_eq!(read_learned(&root, "ada@example.org"), Ok(Learned::default()), "no file is none decided");
    let mut learned = Learned::default();
    learned.moved("pill@spam.example", true);
    learned.moved("ada@example.net", false);
    write_learned(&root, "ada@example.org", &learned_json(&learned)).unwrap();
    assert_eq!(read_learned(&root, "ada@example.org"), Ok(learned));
    assert_eq!(read_learned(&root, "ben@example.org"), Ok(Learned::default()), "another account has its own file");
    write_learned(&root, "ada@example.org", "{ not json").unwrap();
    assert!(read_learned(&root, "ada@example.org").is_err());
}

#[test]
fn a_suggestion_names_the_folder_the_message_goes_to() {
    assert_eq!(target_of(Suggestion::ToJunk), JUNK);
    assert_eq!(target_of(Suggestion::ToInbox), INBOX);
}

#[test]
fn a_look_reads_the_list_of_senders_first_and_a_list_that_cannot_be_used_stops_the_suggestions() {
    let dir = TempDir::new("spam-run-look");
    let root = dir.folder();
    let mut account = crate::sample::sample_account();
    // the server whose word is in the mail
    account.imap.host = "imap.example.org".into();
    let store = MailStore::new(account::mail_root(&root, &account));
    write_folder(&store, INBOX, &[letter(1, "Shop <win@spam.example>", SPAMMY)]);
    write_folder(&store, JUNK, &[]);
    let found = look(&root, &account, &[], &[]);
    assert_eq!(found.learned, Ok(Learned::default()));
    assert_eq!(found.rows.as_ref().map(|found| found.rows.len()), Ok(1), "{found:?}");
    write_learned(&root, &account.id, "{ not json").unwrap();
    let found = look(&root, &account, &[], &[]);
    assert!(found.learned.is_err());
    assert_eq!(found.rows, Ok(Scanned::default()), "nothing is suggested over a list that cannot be read");
}

/// The person's answers and what the model said are signs of the look: without them it would call a mail a fraud that the person
/// called honest, or miss one.
#[test]
fn a_look_without_the_answers_or_the_models_word_suggests_nothing_and_says_why() {
    let dir = TempDir::new("spam-run-signs");
    let root = dir.folder();
    let mut account = crate::sample::sample_account();
    account.imap.host = "imap.example.org".into();
    let store = MailStore::new(account::mail_root(&root, &account));
    write_folder(&store, INBOX, &[letter(1, "Shop <win@spam.example>", SPAMMY)]);
    write_folder(&store, JUNK, &[]);
    let own = MailStore::new(account::account_dir(&root, &account.id));
    for (folder, name) in [(&own, crate::fraud_run::ANSWERS), (&store, crate::ai_run::SUSPECTS_FILE)] {
        folder.put(name, b"{ not json").unwrap();
        let found = look(&root, &account, &[], &[]);
        assert!(found.rows.as_ref().is_err_and(|why| why.starts_with(name)), "{name}: {found:?}");
        folder.delete(name).unwrap();
        assert_eq!(look(&root, &account, &[], &[]).rows.map(|found| found.rows.len()), Ok(1), "{name} is gone");
    }
}
