//! The judgement about a folder, on folders of a few files.

use super::*;

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("azctl-tree-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn a_missing_a_changed_and_an_extra_file_are_each_said() {
    let (ours, theirs) = (folder("ours"), folder("theirs"));
    for place in [&ours, &theirs] {
        first(place, "one").unwrap();
    }
    let whole = Tree::of(&ours).unwrap();
    assert_eq!(whole.files(), 45);
    assert!(whole.bytes() > ByteSize::mb(9).get());
    assert_eq!(whole.same_as(&Tree::of(&theirs).unwrap()), Ok(()));

    // the length is right and one byte is not
    let film = theirs.join("film.bin");
    let mut bytes = std::fs::read(&film).unwrap();
    bytes[4_000_000] ^= 1;
    std::fs::write(&film, bytes).unwrap();
    std::fs::remove_file(theirs.join("empty.txt")).unwrap();
    write(&theirs, "photos/new.jpg", ByteSize::kb(1), "one").unwrap();
    let why = whole.same_as(&Tree::of(&theirs).unwrap()).unwrap_err();
    for part in [
        "3 of 45",
        "film.bin has other bytes",
        "empty.txt is missing",
        "photos/new.jpg is too much",
    ] {
        assert!(why.contains(part), "{why}");
    }
    for place in [ours, theirs] {
        std::fs::remove_dir_all(place).unwrap();
    }
}

#[test]
fn a_part_of_a_file_is_never_a_version_of_it() {
    let place = folder("versions");
    let mut versions = Versions::default();
    write(&place, "a.bin", ByteSize::kb(9), "first").unwrap();
    versions.note(&Tree::of(&place).unwrap());
    write(&place, "a.bin", ByteSize::kb(5), "second").unwrap();
    versions.note(&Tree::of(&place).unwrap());
    let (first, second) = (place.join("first"), place.join("second"));
    for (computer, text, length) in [(&first, "first", 9), (&second, "second", 5)] {
        write(computer, "a.bin", ByteSize::kb(length), text).unwrap();
        assert_eq!(versions.knows_all_of(&Tree::of(computer).unwrap()), Ok(()));
    }
    // the first 5 KB of the first version
    write(&first, "a.bin", ByteSize::kb(5), "first").unwrap();
    let half = Tree::of(&first).unwrap();
    assert!(versions.knows_all_of(&half).unwrap_err().contains("HALF"));
    // what the sync has not finished lies beside it under a name of its own
    std::fs::rename(
        first.join("a.bin"),
        first.join(".a.bin.azul-storage-7-1.tmp"),
    )
    .unwrap();
    assert_eq!(Tree::of(&first).unwrap(), Tree::default());
    std::fs::remove_dir_all(place).unwrap();
}
