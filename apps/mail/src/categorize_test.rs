//! Writing categories into the files of a folder, and correcting one.

use super::*;
use crate::{
    send,
    testutil::{MailFolder, TempDir},
};

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn file(dir: &TempDir, folder: &str, from: &str, subject: &str, extra: &str, flags: &[&str]) -> u32 {
    let text = format!(
        "Message-ID: <{subject}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: {from}\r\nTo: ada@example.org\r\n{extra}Subject: {subject}\r\n\r\nBody\r\n"
    );
    let flags: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
    send::file_message(&dir.folder(), folder, text.as_bytes(), &flags, SEP_30).unwrap().uid
}

fn store(dir: &TempDir) -> MailStore {
    MailStore::new(dir.folder())
}

fn bytes_of(store: &MailStore, folder: &str, uid: u32) -> Vec<u8> {
    let entry = sync::read_index(store, folder).unwrap()[&uid].clone();
    store.get(&entry.path).unwrap()
}

#[test]
fn a_new_folder_gets_a_header_in_every_file_the_rules_and_the_keywords_decide() {
    let dir = TempDir::new("categorize-new");
    let promo = file(&dir, "inbox", "news@garden.example.net", "Bulbs: 20% off", "List-Unsubscribe: <https://x/u>\r\n", &[]);
    let person = file(&dir, "inbox", "ben@example.net", "Saturday", "", &["\\Seen"]);
    // A message that came back from the server with its category as a keyword and no header.
    let from_server = file(&dir, "inbox", "ben@example.net", "Moved", "", &["azlin.cat.forums"]);
    let store = store(&dir);
    let before = bytes_of(&store, "inbox", person);
    let report = categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    assert_eq!(report.known, 0);
    assert_eq!(report.written.get(&promo), Some(&Category::Promotions));
    assert_eq!(report.written.get(&person), Some(&Category::Primary));
    assert_eq!(report.written.get(&from_server), Some(&Category::Forums), "the keyword decides when there is no header");
    assert_eq!(categories::category_in(&bytes_of(&store, "inbox", promo)), Some(Category::Promotions));
    // The file is the message as it was, with one header more; the index says the new size.
    let after = bytes_of(&store, "inbox", person);
    assert_eq!(categories::strip(&after), before);
    assert_eq!(sync::read_index(&store, "inbox").unwrap()[&person].size, after.len() as u64);
}

#[test]
fn a_second_pass_finds_the_headers_and_changes_nothing() {
    let dir = TempDir::new("categorize-twice");
    file(&dir, "inbox", "ben@example.net", "Saturday", "", &[]);
    let store = store(&dir);
    categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    let once = bytes_of(&store, "inbox", sync::read_index(&store, "inbox").unwrap().keys().copied().next().unwrap());
    let report = categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    assert_eq!((report.known, report.written.len()), (1, 0));
    let again = bytes_of(&store, "inbox", sync::read_index(&store, "inbox").unwrap().keys().copied().next().unwrap());
    assert_eq!(once, again);
}

#[test]
fn a_correction_writes_the_header_teaches_the_sender_and_names_the_keywords() {
    let dir = TempDir::new("categorize-correct");
    let uid = file(&dir, "inbox", "News <news@garden.example.net>", "Bulbs: 20% off", "List-Unsubscribe: <https://x/u>\r\n", &["azlin.cat.promotions"]);
    let store = store(&dir);
    let mut learned = Learned::default();
    let change = set_category(&store, "inbox", uid, Category::Primary, &mut learned).unwrap();
    assert_eq!(change, KeywordChange { add: None, remove: vec![String::from("azlin.cat.promotions")] });
    assert_eq!(categories::category_in(&bytes_of(&store, "inbox", uid)), Some(Category::Primary));
    let line = sync::read_index(&store, "inbox").unwrap()[&uid].clone();
    assert!(!line.flags.iter().any(|f| f.starts_with("azlin.cat.")), "{line:?}");
    assert_eq!(line.size, bytes_of(&store, "inbox", uid).len() as u64);
    assert_eq!(learned.of("news@garden.example.net"), Some(Category::Primary));
    // The next mail of the sender is Primary by the rules too, without a header of its own.
    let next = file(&dir, "inbox", "News <news@garden.example.net>", "Bulbs again", "List-Unsubscribe: <https://x/u>\r\n", &[]);
    let report = categorize_folder(&store, "inbox", &learned).unwrap();
    assert_eq!(report.written.get(&next), Some(&Category::Primary));
}

#[test]
fn a_correction_to_a_category_sets_its_keyword_in_the_line_and_a_message_that_is_not_here_is_refused() {
    let dir = TempDir::new("categorize-keyword");
    let uid = file(&dir, "inbox", "ben@example.net", "Hello", "", &["\\Seen"]);
    let store = store(&dir);
    let mut learned = Learned::default();
    let change = set_category(&store, "inbox", uid, Category::Social, &mut learned).unwrap();
    assert_eq!(change.add.as_deref(), Some("azlin.cat.social"));
    let line = sync::read_index(&store, "inbox").unwrap()[&uid].clone();
    assert!(line.flags.iter().any(|f| f == "azlin.cat.social") && line.flags.iter().any(|f| f == "\\Seen"), "{line:?}");
    assert!(matches!(set_category(&store, "inbox", 999, Category::Social, &mut learned), Err(SyncError::Protocol(_))));
}

#[test]
fn a_message_without_a_file_is_skipped_and_the_rest_goes_on() {
    let dir = TempDir::new("categorize-missing");
    let gone = file(&dir, "inbox", "ben@example.net", "Gone", "", &[]);
    let kept = file(&dir, "inbox", "ben@example.net", "Kept", "", &[]);
    let store = store(&dir);
    let line = sync::read_index(&store, "inbox").unwrap()[&gone].clone();
    store.delete(&line.path).unwrap();
    let report = categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    assert_eq!(report.written.keys().copied().collect::<Vec<_>>(), vec![kept]);
    assert!(report.failed.is_empty());
}

#[test]
fn the_pass_fills_the_list_cache_and_a_second_pass_reads_no_file() {
    let dir = TempDir::new("categorize-cache");
    let promo = file(&dir, "inbox", "news@garden.example.net", "Bulbs: 20% off", "List-Unsubscribe: <https://x/u>\r\n", &[]);
    let person = file(&dir, "inbox", "ben@example.net", "Saturday", "", &[]);
    let store = store(&dir);
    assert!(Cache::read(&store, "inbox").of.is_empty(), "no file: nothing known");
    categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    let cache = Cache::read(&store, "inbox");
    assert_eq!(cache.of.get(&promo), Some(&Category::Promotions));
    assert_eq!(cache.of.get(&person), Some(&Category::Primary));
    // The cache is the answer: the file of a cached message is not opened again.
    let line = sync::read_index(&store, "inbox").unwrap()[&person].clone();
    store.delete(&line.path).unwrap();
    let report = categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    assert_eq!((report.known, report.written.len(), report.failed.len()), (2, 0, 0), "{report:?}");
}

#[test]
fn the_cache_follows_a_message_that_is_gone_and_a_folder_the_server_renumbered_and_a_damaged_file() {
    let dir = TempDir::new("categorize-cache-gone");
    let first = file(&dir, "inbox", "ben@example.net", "One", "", &[]);
    let second = file(&dir, "inbox", "ben@example.net", "Two", "", &[]);
    let store = store(&dir);
    store
        .put(&store::state_key("inbox"), FolderState::create("Inbox", "INBOX", 7).to_json().as_bytes())
        .unwrap();
    categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    assert_eq!(Cache::read(&store, "inbox").of.len(), 2);
    // A message the sync took out leaves the cache at the next pass.
    drop_one(&store, second);
    categorize_folder(&store, "inbox", &Learned::default()).unwrap();
    assert_eq!(Cache::read(&store, "inbox").of.keys().copied().collect::<Vec<_>>(), vec![first]);
    // The server numbers the folder again: the UIDs of before mean other messages.
    store
        .put(&store::state_key("inbox"), FolderState::create("Inbox", "INBOX", 8).to_json().as_bytes())
        .unwrap();
    assert!(Cache::read(&store, "inbox").of.is_empty());
    // A file that is no cache is none.
    store.put(&Cache::key("inbox"), b"{ not json").unwrap();
    assert!(Cache::read(&store, "inbox").of.is_empty());
}

fn drop_one(store: &MailStore, uid: u32) {
    crate::imap_actions::drop_local(store, "inbox", &[uid]).unwrap();
}

#[test]
fn a_correction_changes_the_cache_and_the_senders_list_and_cuts_a_long_selection() {
    let dir = TempDir::new("categorize-correct-many");
    let root = dir.folder();
    let account = crate::sample::sample_account();
    let mail = account::mail_root(&root, &account);
    let one = send::file_message(&mail, "inbox", b"Message-ID: <a@x>\r\nFrom: News <news@garden.example.net>\r\nSubject: A\r\n\r\nB\r\n", &[], SEP_30).unwrap().uid;
    let two = send::file_message(&mail, "inbox", b"Message-ID: <b@x>\r\nFrom: Ben <ben@example.net>\r\nSubject: B\r\n\r\nB\r\n", &[], SEP_30).unwrap().uid;
    let done = correct(&root, &account, "inbox", &[one, two, 999], Category::Forums).unwrap();
    assert_eq!(done.done, vec![one, two]);
    assert_eq!(done.failed.len(), 1, "{done:?}");
    assert!(done.failed[0].starts_with("999"), "{done:?}");
    let store = MailStore::new(mail);
    let cache = Cache::read(&store, "inbox");
    assert_eq!((cache.of.get(&one), cache.of.get(&two)), (Some(&Category::Forums), Some(&Category::Forums)));
    let learned = read_learned(&root, &account.id).unwrap();
    assert_eq!(learned.of("news@garden.example.net"), Some(Category::Forums));
    // A list of senders that cannot be read: nothing is changed.
    write_learned_text(&root, &account.id, "{ not json");
    assert!(correct(&root, &account, "inbox", &[one], Category::Social).is_err());
    assert_eq!(Cache::read(&store, "inbox").of.get(&one), Some(&Category::Forums));
    // A selection of more than the most is cut, and says how much was left out.
    write_learned(&root, &account.id, &Learned::default()).unwrap();
    let many: Vec<u32> = (0..(MOST_PER_CORRECTION as u32 + 3)).map(|n| 5000 + n).collect();
    let done = correct(&root, &account, "inbox", &many, Category::Social).unwrap();
    assert_eq!(done.left_out, 3);
    assert_eq!(done.failed.len(), MOST_PER_CORRECTION, "none of them is there");
}

fn write_learned_text(root: &DriveFolder, account_id: &str, text: &str) {
    MailStore::new(account::account_dir(root, account_id)).put(categories::FILE, text.as_bytes()).unwrap();
}

#[test]
fn the_senders_list_is_written_read_back_and_a_damaged_one_says_why() {
    let dir = TempDir::new("categorize-learned");
    let root = dir.folder();
    assert_eq!(read_learned(&root, "ada@example.org"), Ok(Learned::default()));
    let mut learned = Learned::default();
    learned.teach("shop@example.net", Category::Updates);
    write_learned(&root, "ada@example.org", &learned).unwrap();
    assert_eq!(read_learned(&root, "ada@example.org"), Ok(learned));
    assert_eq!(read_learned(&root, "ben@example.org"), Ok(Learned::default()));
    write_learned_text(&root, "ada@example.org", "{ not json");
    assert!(read_learned(&root, "ada@example.org").is_err());
}

