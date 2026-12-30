use azlin_space_log::{EntryNumber, LogPoint};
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
    // An entry has one commit. A program that wrote two branches would lose one of them without a word.
    for other in [update("refs/heads/other", Some(&new)), update(MAIN, None), update(MAIN, Some("0a"))] {
        let said = after(vec![other]);
        assert!(matches!(said, Err(DriveError::Unsupported(_))), "{said:?}");
    }
}

#[test]
fn the_version_of_a_manifest_changes_with_everything_that_the_index_has_to_read_again() {
    let point = |hash: u8| EntryRef {
        point: LogPoint {
            number: EntryNumber::FIRST,
            hash: Hash48::from_bytes([hash; 48]),
        },
        name: EntryName::from_bytes([1; 16]),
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
