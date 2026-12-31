use azlin_content::pack::pack_name;
use azlin_space_log::{EntryNumber, LogPoint, Replaced};
use azlin_seams::Hash48;
use azul_storage::meta::{wal::EntryKind, RefUpdate};

use super::*;

fn entry(updates: Vec<RefUpdate>) -> LogEntry {
    LogEntry {
        seq: 1,
        kind: EntryKind::Push,
        pack: None,
        updates,
        supersedes: Vec::new(),
        writer: String::from("Laptop"),
        created_at: 0,
        message: String::new(),
    }
}

fn update(name: &str, new: Option<&str>) -> RefUpdate {
    RefUpdate {
        name: name.to_string(),
        old: None,
        new: new.map(str::to_string),
    }
}

#[test]
fn the_commit_of_a_change_goes_into_the_entry() {
    let new = "0a".repeat(32);
    let after = |updates| root_after(NO_COMMIT, &entry(updates));
    assert_eq!(after(Vec::new()).unwrap(), NO_COMMIT);
    assert_eq!(after(vec![update(MAIN, Some(&new))]).unwrap(), FilesRoot::from_bytes([10; 32]));
    let second = "0b".repeat(32);
    let on_top = RefUpdate {
        old: Some(new.clone()),
        ..update(MAIN, Some(&second))
    };
    assert_eq!(after(vec![update(MAIN, Some(&new)), on_top.clone()]).unwrap(), FilesRoot::from_bytes([11; 32]));
    let said = after(vec![on_top]);
    assert!(matches!(said, Err(DriveError::Unsupported(_))), "it was made on top of a state that is not the one before: {said:?}");
    // An entry has one commit. A program that wrote two branches would lose one of them without a word.
    for other in [update("refs/heads/other", Some(&new)), update(MAIN, None), update(MAIN, Some("0a"))] {
        let said = after(vec![other]);
        assert!(matches!(said, Err(DriveError::Unsupported(_))), "{said:?}");
    }
}

fn piece(name: &str) -> Named {
    Named {
        name: ObjectName::Repository {
            name: RepositoryName::parse(name).unwrap(),
        },
        hash: pack_name(name.as_bytes()),
    }
}

/// A change with many films runs, and a letter is saved meanwhile. The head with the letter names all that has gone up, and the storage says that it
/// has the first film no more.
#[test]
fn a_change_with_a_lost_object_is_no_head_and_every_other_one_goes_on() {
    let mut waiting = Waiting::default();
    waiting.needs.insert(String::from("data/01"), vec![piece("data/01"), piece("data/01.1")]);
    waiting.needs.insert(String::from("data/02"), vec![piece("data/02")]);
    waiting.naming.push(String::from("data/02"));
    waiting.are_gone(&[piece("data/01.1").name]);
    assert_eq!(waiting.needs.keys().collect::<Vec<_>>(), ["data/02"], "the next head asks for it no more");
    assert!(waiting.gone.contains("data/01"));
    assert!(!waiting.names_what_is_gone(), "the change with the letter goes on");
    waiting.naming.push(String::from("data/01"));
    assert!(waiting.names_what_is_gone());
    // A head has named it, so the storage keeps it from now on.
    waiting.are_named(&[piece("data/02")]);
    assert!(waiting.needs.is_empty());
    assert!(!waiting.gone.contains("data/02"));
}

#[test]
fn the_version_of_a_manifest_changes_with_everything_that_the_index_has_to_read_again() {
    let point = |hash: u8| EntryRef {
        point: LogPoint {
            number: EntryNumber::FIRST,
            hash: Hash48::from_bytes([hash; 48]),
        },
        name: EntryName::from_bytes([1; 16]),
        replaced: Replaced::Nothing,
    };
    let mut note = Note::default();
    let mut versions = vec![
        version(0, None, &note, 0),
        version(1, Some(&point(1)), &note, 0),
        version(1, Some(&point(2)), &note, 0),
        // The same entry after a restore: its head has a higher number.
        version(3, Some(&point(2)), &note, 0),
        version(1, Some(&point(2)), &note, 1),
    ];
    note.leave(Left::SetBack, 5);
    versions.push(version(1, Some(&point(2)), &note, 0));
    assert_eq!(versions[0], "0-none-0-0");
    assert_eq!(versions[1], version(1, Some(&point(1)), &Note::default(), 0));
    let count = versions.len();
    versions.sort();
    versions.dedup();
    assert_eq!(versions.len(), count);
}
