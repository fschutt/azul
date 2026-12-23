//! What a computer that loses its power leaves, and what is read of it.

use azul_storage::testing::TempDir;

use super::*;

fn load(at: &Path) -> std::io::Result<Option<Vec<u8>>> {
    Folder::new(at).unwrap().load("steps")
}

#[test]
fn the_newest_whole_one_counts() {
    let dir = TempDir::new("together-files");
    let mut files = Folder::new(dir.path()).unwrap();
    assert_eq!(files.load("steps").unwrap(), None);
    files.save("steps", b"one").unwrap();
    files.save("steps", b"two").unwrap();
    assert_eq!(load(dir.path()).unwrap().unwrap(), b"two", "a killed program loses nothing");
    // The power goes: what had not gone to the disk itself is torn, or empty, or not there.
    let newer = dir.path().join("steps.live");
    let whole = std::fs::read(&newer).unwrap();
    for torn in [&whole[..whole.len() - 1], &whole[..10], b""] {
        std::fs::write(&newer, torn).unwrap();
        assert_eq!(load(dir.path()).unwrap().unwrap(), b"one");
    }
    // It goes on behind the older one, and the torn one does not come back.
    let mut files = Folder::new(dir.path()).unwrap();
    files.save("steps", b"three").unwrap();
    assert_eq!(load(dir.path()).unwrap().unwrap(), b"three");
}

#[test]
fn what_is_synced_needs_no_newer_file() {
    let dir = TempDir::new("together-files");
    let mut files = Folder::new(dir.path()).unwrap();
    files.save("steps", b"one").unwrap();
    files.save("steps", b"two").unwrap();
    files.sync().unwrap();
    std::fs::remove_file(dir.path().join("steps.live")).unwrap();
    assert_eq!(load(dir.path()).unwrap().unwrap(), b"two");
}

#[test]
fn a_file_with_no_whole_one_is_damaged_and_goes_beside() {
    let dir = TempDir::new("together-files");
    let own = dir.path().join("own");
    let mut files = Folder::new(&own).unwrap();
    files.save("steps", b"one").unwrap();
    std::fs::write(own.join("steps"), b"on").unwrap();
    let mut files = Folder::new(&own).unwrap();
    assert_eq!(files.load("steps").unwrap_err().kind(), ErrorKind::InvalidData);
    files.put_aside().unwrap();
    assert_eq!(files.load("steps").unwrap(), None);
    files.save("steps", b"new").unwrap();
    assert_eq!(load(&own).unwrap().unwrap(), b"new");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "the damaged one is kept");
}
