//! A draft that went out while the drive was away does not come back from it.

use azul_storage::LocalDrive;

use super::*;
use crate::testutil::{MailFolder, TempDir};

#[test]
fn what_waits_is_deleted_once_and_the_list_goes() {
    let dir = TempDir::new("gone");
    let store = MailStore::new(dir.folder());
    let bucket = TempDir::new("gone-drive");
    let drive = LocalDrive::without_manifest(bucket.0.clone());
    drive.put("mail/Drafts/a.eml", b"a").unwrap();
    drive.put("mail/Drafts/b.eml", b"b").unwrap();
    settle(&store, &drive).unwrap();
    assert!(drive.get("mail/Drafts/a.eml").is_ok(), "nothing waits");
    note(&store, "mail/Drafts/a.eml").unwrap();
    note(&store, "mail/Drafts/a.eml").unwrap();
    note(&store, "mail/Drafts/never-there.eml").unwrap();
    assert_eq!(read(&store).unwrap().len(), 2);
    settle(&store, &drive).unwrap();
    assert!(matches!(drive.get("mail/Drafts/a.eml"), Err(DriveError::NotFound { .. })));
    assert!(drive.get("mail/Drafts/b.eml").is_ok());
    assert!(store.get(FILE).is_err(), "no empty list stays");
}

#[test]
fn a_drive_that_does_not_answer_keeps_the_rest_waiting() {
    let dir = TempDir::new("gone-offline");
    let store = MailStore::new(dir.folder());
    for key in ["a", "b", "c"] {
        note(&store, key).unwrap();
    }
    let mut asked = 0;
    let failed = settle_with(&store, &mut |_| {
        asked += 1;
        if asked == 2 {
            Err(DriveError::Transport(String::from("no route")))
        } else {
            Ok(())
        }
    });
    assert!(failed.is_err());
    assert_eq!(read(&store).unwrap(), ["b"], "one that is refused holds up no other");
}
