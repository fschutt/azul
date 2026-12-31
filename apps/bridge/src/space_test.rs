//! What the bridge says about mails that stay in the storage, and how it asks for the line of the other computer.

use azlin_regbase::DropId;
use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

use super::*;
use crate::secrets::FileKeyring;

fn stay(n: u8, why: Stays) -> Stay {
    Stay {
        first: DropId::from_bytes([n; 16]),
        pieces: Vec::new(),
        why,
        sender: None,
    }
}

#[test]
fn each_thing_that_stays_is_said_once_while_it_lasts() {
    let mut told = Told::default();
    let both = [stay(1, Stays::FalseKey), stay(2, Stays::TooLong)];
    let first = told.news(&both);
    assert_eq!(first.len(), 2);
    assert!(first[0].starts_with("ALARM"), "{}", first[0]);
    assert!(first[1].contains("longer"), "{}", first[1]);
    assert!(told.news(&both).is_empty(), "a mail program lists its folders every few seconds");
    // Another reason is something new, and what went and comes back is new too.
    assert_eq!(told.news(&[stay(2, Stays::Changed)]).len(), 1);
    assert_eq!(told.news(&both).len(), 2);
}

#[test]
fn a_mail_on_its_way_is_no_news_and_one_that_stopped_in_the_middle_is() {
    let mut told = Told::default();
    let on_its_way = [stay(1, Stays::OnItsWay), stay(2, Stays::OnItsWay), stay(3, Stays::Kept)];
    assert!(told.news(&on_its_way).is_empty());
    let missing = Stays::NotComplete { there: 1, of: Some(3) };
    let late = [stay(1, missing), stay(2, Stays::NoFirst), stay(3, Stays::Kept)];
    let said = told.news(&late);
    assert_eq!(said.len(), 2, "a mail that is in its folder is never said: {said:?}");
    assert!(said[0].contains("only 1 of its 3 pieces"), "{}", said[0]);
    assert!(told.news(&late).is_empty());
}

#[test]
fn what_is_wrong_with_the_keys_is_said_once_while_it_lasts() {
    let mut told = Told::default();
    let waits = || Some(String::from("a manager has to be on"));
    assert_eq!(told.keys(None), None);
    assert_eq!(told.keys(waits()), waits());
    assert_eq!(told.keys(waits()), None);
    assert_eq!(told.keys(None), None);
    assert_eq!(told.keys(waits()), waits(), "it came back");
}

#[test]
fn the_code_goes_into_a_file_and_the_line_comes_from_the_input() {
    let dir = TempDir::new("bridge-space-ask");
    let shown = Shown {
        code: String::from("AZ1\nAZ2"),
        words: String::from("one two three four five six"),
    };
    let out = dir.0.join("shown.json");
    let line = ask(&shown, Some(&out), &b"azlin://line\nsomething behind it\n"[..]).unwrap();
    assert_eq!(line.trim(), "azlin://line");
    let read: serde_json::Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(read, serde_json::json!({"code": shown.code, "words": shown.words}));
    assert!(ask(&shown, Some(&dir.0), &b""[..]).is_err(), "a folder is no file");
}

#[test]
fn a_bridge_that_is_in_no_account_has_no_mailbox_there() {
    let dir = TempDir::new("bridge-space-none");
    let secrets: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    assert!(open(&StateDir::open(&dir.0).unwrap(), &secrets).unwrap().is_none());
}

/// Without this the person lets a bridge in, and its key is nowhere afterwards.
#[test]
fn a_plain_file_that_may_keep_no_key_is_said_before_a_code_is_shown() {
    let dir = TempDir::new("bridge-space-plain");
    let state = StateDir::open(&dir.0).unwrap();
    let secrets: Arc<dyn KeyringStore> = Arc::new(FileKeyring(state.secrets()));
    let mut was_shown = false;
    let joined = join(&state, &secrets, |_| {
        was_shown = true;
        Ok(String::new())
    });
    assert!(matches!(joined, Err(NotIn::Fault(Fault::PlainSecrets(_)))), "{joined:?}");
    assert!(!was_shown);
}

#[test]
fn the_bridge_has_a_version_that_a_storage_reads() {
    assert_eq!(PROGRAM.version().to_string(), env!("CARGO_PKG_VERSION"));
}
