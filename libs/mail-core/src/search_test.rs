//! Searching the files of an account.

use super::*;
use crate::{
    send::file_message,
    testutil::{MailFolder, TempDir},
};

const NOW: i64 = 1_790_757_720;

fn letter(id: &str, subject: &str, body: &str) -> Vec<u8> {
    format!(
        "Message-ID: <{id}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: Ben <ben@example.net>\r\n\
         To: ada@example.org\r\nSubject: {subject}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

fn file(dir: &TempDir, folder: &str, bytes: &[u8]) -> u32 {
    file_message(&dir.folder(), folder, bytes, &[], NOW).unwrap().uid
}

fn find(store: &MailStore, query: &str, scope: &Scope, options: &Options) -> Vec<Hit> {
    search(store, query, scope, options, &mut || false)
}

fn setup(name: &str) -> (TempDir, MailStore) {
    let dir = TempDir::new(name);
    let store = MailStore::new(dir.folder());
    (dir, store)
}

#[test]
fn a_word_in_the_text_is_found_when_the_body_is_asked_for_and_not_otherwise() {
    let (dir, store) = setup("search-body");
    let planted = file(&dir, "inbox", &letter("a", "Saturday", "Bring the long ladder to the greenhouse."));
    file(&dir, "inbox", &letter("b", "Lunch", "Nothing about plants."));
    let both = Options::default();
    let hits = find(&store, "ladder", &Scope::Folder(String::from("inbox")), &both);
    assert_eq!(
        hits,
        vec![Hit {
            folder: String::from("inbox"),
            uid: planted
        }]
    );
    let header_only = Options { body: false, ..Options::default() };
    assert!(find(&store, "ladder", &Scope::Folder(String::from("inbox")), &header_only).is_empty());
    // The subject is found either way.
    assert_eq!(find(&store, "lunch", &Scope::AllFolders, &header_only).len(), 1);
}

#[test]
fn every_word_must_be_there_any_case_and_diacritics_folded_across_header_and_text() {
    let (dir, store) = setup("search-words");
    let uid = file(&dir, "inbox", &letter("a", "Grüße aus Tübingen", "Der Preis ist größer als gedacht."));
    file(&dir, "inbox", &letter("b", "Tübingen", "Nichts."));
    let scope = Scope::Folder(String::from("inbox"));
    let o = Options::default();
    // "tubingen" is in the subject, "groesser" is not a fold of "größer" ("grosser"), "grosser" is.
    assert_eq!(find(&store, "TUBINGEN grosser", &scope, &o).iter().map(|h| h.uid).collect::<Vec<_>>(), vec![uid]);
    assert!(find(&store, "tubingen elephant", &scope, &o).is_empty(), "every word, not any");
    assert!(find(&store, "", &scope, &o).is_empty(), "an empty search finds nothing here");
}

#[test]
fn a_legacy_charset_is_searched_as_the_text_it_is() {
    let (dir, store) = setup("search-latin1");
    let mut bytes = b"Message-ID: <l@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: A <a@example.net>\r\n\
        To: ada@example.org\r\nSubject: Cafe\r\nContent-Type: text/plain; charset=iso-8859-1\r\n\
        Content-Transfer-Encoding: 8bit\r\n\r\nUn caf".to_vec();
    bytes.push(0xE9); // é
    bytes.extend_from_slice(b", tr");
    bytes.push(0xE8); // è
    bytes.extend_from_slice(b"s bien.\r\n");
    let uid = file(&dir, "inbox", &bytes);
    let hits = find(&store, "tres", &Scope::AllFolders, &Options::default());
    assert_eq!(hits.iter().map(|h| h.uid).collect::<Vec<_>>(), vec![uid]);
}

#[test]
fn all_folders_look_in_each_and_a_folder_scope_in_one() {
    let (dir, store) = setup("search-scope");
    let a = file(&dir, "inbox", &letter("a", "One", "needle in the inbox"));
    let b = file(&dir, "Work", &letter("b", "Two", "needle in work"));
    let o = Options::default();
    let mut all: Vec<(String, u32)> = find(&store, "needle", &Scope::AllFolders, &o)
        .into_iter()
        .map(|h| (h.folder, h.uid))
        .collect();
    all.sort();
    assert_eq!(all, vec![(String::from("Work"), b), (String::from("inbox"), a)]);
    let one = find(&store, "needle", &Scope::Folder(String::from("Work")), &o);
    assert_eq!(one.len(), 1);
    assert!(find(&store, "needle", &Scope::Folder(String::from("nothing")), &o).is_empty());
}

#[test]
fn the_hits_are_capped_and_a_cancel_ends_the_search_with_what_it_has() {
    let (dir, store) = setup("search-caps");
    for n in 0..6 {
        file(&dir, "inbox", &letter(&format!("m{n}"), "Seed", "needle"));
    }
    let scope = Scope::Folder(String::from("inbox"));
    let capped = Options { max_hits: 4, ..Options::default() };
    assert_eq!(find(&store, "needle", &scope, &capped).len(), 4);
    let mut asked = 0;
    let hits = search(&store, "needle", &scope, &Options::default(), &mut || {
        asked += 1;
        asked > 3
    });
    assert_eq!(hits.len(), 3, "stopped at the fourth question");
}

#[test]
fn a_message_too_big_to_read_or_a_file_that_is_gone_is_left_out_and_does_not_end_the_search() {
    let (dir, store) = setup("search-skips");
    let big = file(&dir, "inbox", &letter("big", "Big", "needle"));
    let gone = file(&dir, "inbox", &letter("gone", "Gone", "needle"));
    let fine = file(&dir, "inbox", &letter("fine", "Fine", "needle"));
    let entries = index_of(&store, "inbox");
    let path_of = |uid: u32| entries.iter().find(|e| e.uid == uid).unwrap().path.clone();
    store.delete(&path_of(gone)).unwrap();
    let small = Options { max_file_bytes: 10, ..Options::default() };
    assert!(find(&store, "needle", &Scope::Folder(String::from("inbox")), &small).is_empty());
    let hits = find(&store, "needle", &Scope::Folder(String::from("inbox")), &Options::default());
    let uids: Vec<u32> = hits.iter().map(|h| h.uid).collect();
    assert_eq!(uids, vec![big, fine]);
}

#[test]
fn a_folder_with_older_mail_on_the_server_needs_the_server_for_the_rest() {
    let (dir, store) = setup("search-server");
    file(&dir, "inbox", &letter("a", "One", "x"));
    assert!(!needs_the_server(&store, "inbox"));
    let mut state = FolderState::create("INBOX", "Inbox", 1);
    state.not_downloaded = 40;
    store.put(&store::state_key("inbox"), state.to_json().as_bytes()).unwrap();
    assert!(needs_the_server(&store, "inbox"));
    state.not_downloaded = 0;
    store.put(&store::state_key("inbox"), state.to_json().as_bytes()).unwrap();
    assert!(!needs_the_server(&store, "inbox"));
    assert!(!needs_the_server(&store, "no-such-folder"));
}
