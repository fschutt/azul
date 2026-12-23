//! Only a file that nobody wrote yet starts empty; every other end has its own name.

use serde::Deserialize;

use super::*;
use crate::testutil::{MailFolder, TempDir};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Notes {
    lines: Vec<String>,
}

impl Contents for Notes {
    const FILE: &'static str = "notes.json";
    const VERSION: u64 = 3;
}

#[test]
fn each_state_of_a_file_has_its_own_name() {
    let dir = TempDir::new("kept");
    let folder = MailStore::new(dir.folder());
    assert_eq!(read::<Notes>(&folder), Kept::NotThereYet);
    assert_eq!(read::<Notes>(&folder).or_empty(), Ok(Notes::default()));
    let notes = Notes {
        lines: vec!["a".into()],
    };
    write(&folder, &notes).unwrap();
    assert_eq!(read::<Notes>(&folder), Kept::Read(notes));
    let fault = |text: &str| {
        folder.put(Notes::FILE, text.as_bytes()).unwrap();
        match read::<Notes>(&folder) {
            Kept::Unusable(Unusable::CannotBeRead { file, fault }) => {
                assert_eq!(file, Notes::FILE);
                fault
            }
            other => panic!("{text}: {other:?}"),
        }
    };
    for text in ["", "{\"version\":3,\"lin", "[]", "null"] {
        assert!(matches!(fault(text), Fault::NotJson(_)), "{text}");
    }
    assert_eq!(fault("{}"), Fault::NoVersion);
    assert_eq!(fault("{\"version\":\"3\",\"lines\":[]}"), Fault::NoVersion);
    assert_eq!(fault("{\"version\":2,\"lines\":[]}"), Fault::Older(2));
    assert!(matches!(fault("{\"version\":3}"), Fault::Contents(_)));
    folder
        .put(Notes::FILE, b"{\"version\":4,\"pages\":[]}")
        .unwrap();
    assert_eq!(
        read::<Notes>(&folder),
        Kept::Unusable(Unusable::Newer {
            file: Notes::FILE,
            version: 4
        })
    );
    assert!(read::<Notes>(&folder).or_empty().is_err());
}

#[cfg(unix)]
#[test]
fn a_file_that_the_disk_does_not_give_is_not_an_empty_one() {
    let dir = TempDir::new("kept-disk");
    write(&MailStore::new(dir.folder()), &Notes::default()).unwrap();
    // a link that leads to itself: it is there, and nobody can open it
    let path = dir.folder().path().join(Notes::FILE);
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(Notes::FILE, &path).unwrap();
    let kept = read::<Notes>(&MailStore::new(dir.folder()));
    assert!(
        matches!(
            kept,
            Kept::Unusable(Unusable::CannotBeRead {
                fault: Fault::Disk(_),
                ..
            })
        ),
        "{kept:?}"
    );
}
