//! Rules at work on this computer: which new mail they look at, what they decide, and what is left to a server.

use super::*;
use crate::{
    rules::{Condition, Match, Rule},
    store::{index_key, index_to_jsonl, IndexEntry},
    sync::{MessageMeta, Selected},
    testutil::{MailFolder, TempDir},
};

fn letter(n: u32, from: &str) -> Vec<u8> {
    format!(
        "Message-ID: <m{n}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: {from}\r\nTo: ben@example.org\r\n\
         Subject: Message {n}\r\n\r\nBody {n}\r\n"
    )
    .into_bytes()
}

/// An Inbox of this computer: the messages `(uid, from)` in its index and as files, with the sync's state file.
fn inbox(name: &str, messages: &[(u32, &str)], last_uid: u32, uidvalidity: u32) -> (TempDir, MailStore) {
    let dir = TempDir::new(name);
    let store = MailStore::new(dir.folder());
    let mut state = FolderState::create("INBOX", "Inbox", uidvalidity);
    state.last_uid = last_uid;
    store.put(&state_key(FOLDER), state.to_json().as_bytes()).unwrap();
    let entries: Vec<IndexEntry> = messages
        .iter()
        .map(|(uid, from)| {
            let bytes = letter(*uid, from);
            let path = format!("mail/inbox/2026/09/{uid}.eml");
            store.put(&path, &bytes).unwrap();
            IndexEntry {
                uid: *uid,
                message_id: format!("m{uid}@example.org"),
                from: from.to_string(),
                path,
                size: bytes.len() as u64,
                ..IndexEntry::default()
            }
        })
        .collect();
    store.put(&index_key(FOLDER), index_to_jsonl(&entries).as_bytes()).unwrap();
    (dir, store)
}

fn rule(from: &str, actions: Vec<Action>) -> Rule {
    Rule {
        id: String::from("r1"),
        name: String::from("A rule"),
        enabled: true,
        all: true,
        conditions: vec![Condition::From {
            how: Match::Contains,
            value: from.to_string(),
        }],
        actions,
        stop: false,
    }
}

fn set(rules: Vec<Rule>) -> RuleSet {
    RuleSet { rules, ..RuleSet::default() }
}

fn state(uidvalidity: u32, seen: u32) -> State {
    State { uidvalidity, seen, ..State::default() }
}

#[test]
fn what_the_inbox_holds_when_the_rules_start_is_left_alone() {
    let (_dir, store) = inbox("rules-run-start", &[(1, "ada@example.org"), (2, "ada@example.org")], 2, 7);
    assert_eq!(State::read(&store), None);
    let started = watch_from_now(&store).unwrap();
    assert_eq!((started.uidvalidity, started.seen), (7, 2));
    assert_eq!(State::read(&store).map(|s| (s.uidvalidity, s.seen)), Some((7, 2)));
    let empty_dir = TempDir::new("rules-run-none");
    let nothing_yet = MailStore::new(empty_dir.folder());
    assert_eq!(watch_from_now(&nothing_yet).unwrap().seen, 0, "an Inbox that was never synced has nothing to leave alone");
}

#[test]
fn only_mail_after_the_state_is_looked_at_and_the_rules_decide_for_each() {
    let (_dir, store) = inbox(
        "rules-run-plan",
        &[(1, "billing@shop.example"), (2, "billing@shop.example"), (3, "ben@example.org"), (4, "billing@shop.example")],
        4,
        7,
    );
    let rules = set(vec![rule("billing@shop.example", vec![Action::MarkRead])]);
    let planned = plan(&store, &rules, &state(7, 1)).unwrap();
    assert_eq!(planned.looked_at, 3, "{planned:?}");
    assert_eq!(planned.last, 4);
    assert_eq!(planned.steps.keys().copied().collect::<Vec<_>>(), [2, 4], "{planned:?}");
    assert_eq!(planned.steps[&2], vec![Action::MarkRead]);
    let again = plan(&store, &rules, &state(7, 4)).unwrap();
    assert_eq!((again.looked_at, again.last, again.steps.len()), (0, 4, 0));
}

#[test]
fn a_rule_that_is_off_decides_nothing() {
    let (_dir, store) = inbox("rules-run-off", &[(1, "billing@shop.example")], 1, 7);
    let mut off = rule("billing@shop.example", vec![Action::Delete]);
    off.enabled = false;
    let planned = plan(&store, &set(vec![off]), &state(7, 0)).unwrap();
    assert_eq!((planned.looked_at, planned.steps.len()), (1, 0));
}

#[test]
fn a_folder_the_server_renumbered_starts_again_from_what_is_there() {
    let (_dir, store) = inbox("rules-run-renumbered", &[(1, "billing@shop.example"), (2, "billing@shop.example")], 2, 9);
    let rules = set(vec![rule("billing@shop.example", vec![Action::Delete])]);
    let planned = plan(&store, &rules, &state(7, 0)).unwrap();
    assert_eq!((planned.looked_at, planned.steps.len()), (0, 0), "the old UIDs mean other mail now");
    assert_eq!((planned.last, planned.uidvalidity), (2, 9));
}

#[test]
fn a_message_whose_file_cannot_be_read_stops_the_pass_before_it() {
    let (_dir, store) = inbox("rules-run-missing", &[(1, "a@example.org"), (2, "a@example.org"), (3, "a@example.org")], 3, 7);
    store.delete("mail/inbox/2026/09/2.eml").unwrap();
    let planned = plan(&store, &set(vec![rule("a@example.org", vec![Action::MarkRead])]), &state(7, 0)).unwrap();
    assert_eq!((planned.looked_at, planned.last), (1, 1), "{planned:?}");
    assert_eq!(planned.steps.keys().copied().collect::<Vec<_>>(), [1]);
}

#[test]
fn a_message_is_filed_or_deleted_once_and_what_a_server_alone_can_do_is_said() {
    let mut steps: BTreeMap<u32, Vec<Action>> = BTreeMap::new();
    steps.insert(
        1,
        vec![
            Action::MarkRead,
            Action::MoveTo { folder: String::from("Receipts") },
            Action::Delete,
            Action::MoveTo { folder: String::from("Other") },
            Action::Flag,
        ],
    );
    steps.insert(2, vec![Action::Delete, Action::MoveTo { folder: String::from("Receipts") }]);
    steps.insert(3, vec![Action::Tag { tag: String::from("bills") }, Action::Forward { address: String::from("ada@example.org") }]);
    let sorted = sort(&Plan { steps, ..Plan::default() });
    assert_eq!(sorted.read, [1]);
    assert_eq!(sorted.star, [1]);
    assert_eq!(sorted.moves.get("Receipts").cloned(), Some(vec![1]), "the first folder wins: {sorted:?}");
    assert!(!sorted.moves.contains_key("Other"));
    assert_eq!(sorted.delete, [2], "a delete that comes first is the message's end: {sorted:?}");
    assert_eq!(sorted.notes.len(), 2, "{:?}", sorted.notes);
    assert!(sorted.notes[0].contains("bills") && sorted.notes[1].contains("ada@example.org"), "{:?}", sorted.notes);
}

/// A server that is asked for nothing: any call is an error the test shows.
struct Silent;

fn unexpected() -> SyncError {
    SyncError::Protocol(String::from("no call was expected"))
}

impl MailSource for Silent {
    fn list(&mut self) -> Result<Vec<folders::ServerMailbox>, SyncError> {
        Err(unexpected())
    }
    fn select(&mut self, _server_name: &str) -> Result<Selected, SyncError> {
        Err(unexpected())
    }
    fn search_from(&mut self, _first: u32) -> Result<Vec<u32>, SyncError> {
        Err(unexpected())
    }
    fn fetch_meta(&mut self, _uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        Err(unexpected())
    }
    fn fetch_bodies(&mut self, _uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        Err(unexpected())
    }
}

#[test]
fn without_a_rule_that_is_on_the_server_is_not_asked_and_the_state_follows_the_inbox() {
    let (_dir, store) = inbox("rules-run-no-rules", &[(1, "a@example.org"), (2, "a@example.org")], 2, 7);
    State { uidvalidity: 7, seen: 0, ..State::default() }.write(&store).unwrap();
    let options = SyncOptions::default();
    let mut off = rule("a@example.org", vec![Action::Delete]);
    off.enabled = false;
    for rules in [None, Some(set(vec![])), Some(set(vec![off]))] {
        State { uidvalidity: 7, seen: 0, ..State::default() }.write(&store).unwrap();
        let outcome = after_sync(&mut Silent, &store, rules.as_ref(), &options).expect("no command was needed");
        assert_eq!(outcome, Outcome::default());
        let after = State::read(&store).unwrap();
        assert_eq!((after.uidvalidity, after.seen), (7, 2), "mail that arrived while no rule was on is nobody's");
    }
}

#[test]
fn the_first_pass_with_no_state_looks_at_nothing() {
    let (_dir, store) = inbox("rules-run-first", &[(1, "a@example.org")], 1, 7);
    let rules = set(vec![rule("a@example.org", vec![Action::Delete])]);
    let outcome = after_sync(&mut Silent, &store, Some(&rules), &SyncOptions::default()).expect("nothing to do");
    assert_eq!(outcome.looked_at, 0);
    assert_eq!(State::read(&store).map(|s| s.seen), Some(1));
}

#[test]
fn a_server_that_refuses_a_command_leaves_the_state_as_it_was() {
    let (_dir, store) = inbox("rules-run-refused", &[(1, "a@example.org"), (2, "a@example.org")], 2, 7);
    State { uidvalidity: 7, seen: 1, ..State::default() }.write(&store).unwrap();
    let rules = set(vec![rule("a@example.org", vec![Action::Delete])]);
    // `Silent` refuses every command: the delete of message 2 cannot be done.
    let failed = after_sync(&mut Silent, &store, Some(&rules), &SyncOptions::default());
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(State::read(&store).map(|s| s.seen), Some(1), "the next Send / Receive tries again");
}

#[test]
fn the_rules_file_is_written_read_back_and_a_damaged_one_says_why() {
    let dir = TempDir::new("rules-run-file");
    let root = dir.folder();
    assert_eq!(read_rules(&root, "ada@example.org"), Ok(RuleSet::default()), "no file is no rules");
    let rules = set(vec![rule("a@example.org", vec![Action::Delete])]);
    write_rules(&root, "ada@example.org", &rules.to_json()).unwrap();
    assert_eq!(read_rules(&root, "ada@example.org").map(|r| r.rules), Ok(rules.rules.clone()));
    assert_eq!(read_rules(&root, "ben@example.org"), Ok(RuleSet::default()), "another account has its own file");
    // A file that is no rules file, and one with a rule that cannot run, are told, not read as "no rules".
    write_rules(&root, "ada@example.org", "{ not json").unwrap();
    assert!(read_rules(&root, "ada@example.org").is_err());
    let mut bad = rules;
    bad.rules[0].conditions.clear();
    write_rules(&root, "ada@example.org", &bad.to_json()).unwrap();
    assert!(read_rules(&root, "ada@example.org").unwrap_err().contains("no condition"));
}

/// RED before: a rule whose folder was renamed or deleted filed nothing, and only the console said so.
#[test]
fn a_rule_that_files_in_a_folder_the_server_does_not_have_is_named_until_it_is_there_or_the_rule_is_off() {
    let folder = |server_name: &str, display: &str| FolderReport {
        server_name: server_name.to_string(),
        display: display.to_string(),
        ..FolderReport::default()
    };
    let files_in = |name: &str| Action::MoveTo { folder: name.to_string() };
    let mut off = rule("c@example.org", vec![files_in("Old")]);
    off.enabled = false;
    let rules = set(vec![
        rule("a@example.org", vec![Action::MarkRead, files_in("Receipts")]),
        rule("b@example.org", vec![files_in("INBOX/Work")]),
        rule("d@example.org", vec![files_in("Receipts")]),
        off,
    ]);
    assert_eq!(folders_gone(&rules, &[folder("INBOX", "Inbox")]), ["Receipts", "INBOX/Work"], "each once, and none of a rule that is off");
    // by the server's name, or by the name in the window in any case
    assert_eq!(folders_gone(&rules, &[folder("INBOX/Work", "Work"), folder("INBOX/R", "receipts")]), Vec::<String>::new());
}
