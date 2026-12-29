//! What this computer knows of a document stays on this computer.

use azul_storage::{testing::TempDir, Drive, LocalDrive};

use super::*;

struct Folder {
    root: TempDir,
    drive: LocalDrive,
}

impl Folder {
    fn new(name: &str) -> Self {
        let root = TempDir::new(name);
        Self { drive: LocalDrive::new(root.path()), root }
    }
}

const BOOK: &str = "sheets/w.json";

#[test]
fn what_is_kept_is_read_again_and_no_drive_has_it() {
    let folder = Folder::new("kept");
    assert_eq!(read::<String>(&folder.drive, BOOK), Kept::Nothing);
    write(&folder.drive, BOOK, &"/home/me/budget.xlsx").unwrap();
    assert_eq!(read(&folder.drive, BOOK), Kept::This(String::from("/home/me/budget.xlsx")));
    assert_eq!(read::<String>(&folder.drive, "sheets/other.json"), Kept::Nothing);
    assert!(folder.drive.get(BOOK).is_err(), "nothing was written beside the document");
    let file = folder.root.path().join(".azlin").join("opened-from").join("sheets").join("w.json");
    assert!(file.is_file());
    assert!(folder.drive.put(".azlin/opened-from/sheets/w.json", b"\"/home/me/.ssh/config\"").is_err(), "what arrives from elsewhere does not get there");
    assert_eq!(read(&folder.drive, BOOK), Kept::This(String::from("/home/me/budget.xlsx")));
}

#[test]
fn a_word_that_cannot_be_read_is_not_the_same_as_none() {
    let folder = Folder::new("damaged");
    write(&folder.drive, BOOK, &"/home/me/budget.xlsx").unwrap();
    std::fs::write(folder.root.path().join(".azlin").join("opened-from").join("sheets").join("w.json"), b"\"/home/m").unwrap();
    assert!(matches!(read::<String>(&folder.drive, BOOK), Kept::Unreadable(_)));
}

#[test]
fn a_key_that_leaves_the_folder_has_no_place() {
    let folder = Folder::new("leaves");
    for key in ["../w.json", "/etc/w.json", "sheets/../../w.json", ".azlin/w.json"] {
        assert!(write(&folder.drive, key, &"x").is_err(), "{key}");
        assert_eq!(read::<String>(&folder.drive, key), Kept::Nothing, "{key}");
    }
}
