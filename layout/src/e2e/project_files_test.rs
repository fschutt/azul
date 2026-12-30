use super::{write_bytes, Over};
use crate::own_folder::NewFolder;

/// "New file" looks whether the name is free and then makes the file. One that another program made in
/// between is kept, and the answer is the same as for one that was there before.
#[test]
fn a_file_that_must_be_new_is_not_written_over() {
    let folder = NewFolder::in_temp("azul-project-files-").expect("a new folder");
    let path = folder.path().join("a.txt");
    std::fs::write(&path, "of the other program").unwrap();
    let read = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();

    let refused = write_bytes(&path, "a.txt", b"mine", Over::NoFile);
    assert_eq!(refused, Err("\"a.txt\" already exists".to_string()));
    assert_eq!(read(&path), "of the other program");

    assert_eq!(write_bytes(&path, "a.txt", b"mine", Over::TheOldFile), Ok(()));
    assert_eq!(read(&path), "mine");

    let deeper = folder.path().join("sub/b.txt");
    assert_eq!(write_bytes(&deeper, "sub/b.txt", b"new", Over::NoFile), Ok(()));
    assert_eq!(read(&deeper), "new");
}
