use std::{fs, path::PathBuf};

use super::*;

/// A folder of this test alone: the crate has no dependencies, not even for its tests.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("azlin-known-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_no_such_file_is_not_there() {
    let folder = Folder::new("files");
    let at = |name: &str| folder.0.join(name);
    fs::write(at("text"), "one\n").unwrap();
    fs::write(at("empty"), "").unwrap();
    fs::write(at("bytes"), [0xff, 0xfe]).unwrap();
    assert_eq!(text_of(&at("text"), 4), Read::Known("one\n".to_string()));
    assert_eq!(text_of(&at("text"), 3), Read::NotKnown(Why::TooLong { most: 3 }));
    assert_eq!(text_of(&at("empty"), 0), Read::Known(String::new()));
    assert_eq!(text_of(&at("none"), 9), Read::NotThere);
    assert_eq!(text_of(&at("none/further"), 9), Read::NotThere);
    assert_eq!(text_of(&at("bytes"), 9), Read::NotKnown(Why::Unreadable));
    assert_eq!(bytes_of(&at("bytes"), 9), Read::Known(vec![0xff, 0xfe]));
    // a folder in the place of the file: something is there, and nobody can say what the file would hold
    assert!(matches!(text_of(&folder.0, 9), Read::NotKnown(_)));
}

#[test]
fn nothing_there_can_be_empty_and_not_known_cannot() {
    assert_eq!(Read::Known(3).or_empty(0), Ok(3));
    assert_eq!(Read::NotThere.or_empty(0), Ok(0));
    assert_eq!(Read::NotKnown(Why::Refused).or_empty(0), Err(Why::Refused));
    assert_eq!(Read::<u8>::NotKnown(Why::NoAnswer).map(|n| n + 1), Read::NotKnown(Why::NoAnswer));
    assert_eq!(Read::Known(1).and_then(|_| Read::<u8>::NotThere), Read::NotThere);
}
