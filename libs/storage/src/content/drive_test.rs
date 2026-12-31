use super::*;
use crate::{
    content::shared_test::{chunk_files, newest_entry, noise, Lab, MIB},
    encrypted::MemoryIndex,
    ops::list_all,
    Precondition,
};

/// A program with the old way of writing and one with the new way have the same drive open.
#[test]
fn files_of_both_kinds_lie_beside_each_other() {
    let lab = Lab::new();
    let old = lab.computer_with("old", NewFiles::Objects, None, lab.own_shelf());
    let new = lab.computer("new");
    old.put("a.bin", &noise(1, 100_000)).unwrap();
    new.put("b.bin", &noise(2, 100_000)).unwrap();
    for computer in [&old, &new] {
        assert_eq!(computer.get("a.bin").unwrap(), noise(1, 100_000));
        assert_eq!(computer.get("b.bin").unwrap(), noise(2, 100_000));
        let sizes: Vec<u64> = list_all(computer, "").unwrap().iter().map(|object| object.size).collect();
        assert_eq!(sizes, [100_000, 100_000]);
    }
    assert!(new.entry("a.bin").unwrap().chunks().is_none());
    // A file changes its kind when it is saved again.
    new.put("a.bin", &noise(3, 100_000)).unwrap();
    old.put("b.bin", &noise(4, 100_000)).unwrap();
    assert!(old.entry("a.bin").unwrap().chunks().is_some());
    assert!(old.entry("b.bin").unwrap().chunks().is_none());
    assert_eq!(old.get("a.bin").unwrap(), noise(3, 100_000));
    assert_eq!(new.get("b.bin").unwrap(), noise(4, 100_000));
}

#[test]
fn a_drive_that_was_opened_without_its_chunks_says_so() {
    let lab = Lab::new();
    lab.computer("laptop").put("a.txt", b"a").unwrap();
    let index = Arc::clone(lab.computer("phone").index());
    let bare = EncryptedDrive::new(lab.bucket(), lab.key.clone(), index);
    let why = bare.get("a.txt").unwrap_err();
    assert!(matches!(&why, DriveError::Unsupported(text) if text.contains("a.txt")), "{why}");
}

#[test]
fn an_index_without_places_for_chunks_refuses_a_new_file() {
    let lab = Lab::new();
    let drive = EncryptedDrive::new(lab.bucket(), lab.key.clone(), Arc::new(MemoryIndex::new())).with_content(crate::content::ContentSetup {
        shelf: lab.own_shelf(),
        new_files: NewFiles::Chunks,
        device: azlin_keys::DeviceId::from_bytes([1; 16]),
        folder: None,
    });
    let why = drive.put("a.txt", b"a").unwrap_err();
    assert!(matches!(why, DriveError::Unsupported(_)), "{why}");
    assert!(lab.shop.stored().is_empty());
}

#[test]
fn a_file_is_moved_and_copied_without_its_bytes() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = noise(1, 3 * MIB);
    laptop.put("film.mp4", &film).unwrap();
    let before = lab.shop.stored();
    laptop.rename("film.mp4", "films/may.mp4").unwrap();
    laptop.copy("films/may.mp4", "films/copy.mp4").unwrap();
    assert_eq!(lab.shop.stored(), before);
    let phone = lab.computer("phone");
    assert!(matches!(phone.get("film.mp4"), Err(DriveError::NotFound { .. })));
    assert_eq!(phone.get("films/may.mp4").unwrap(), film);
    laptop.delete("films/may.mp4").unwrap();
    assert_eq!(phone.get("films/copy.mp4").unwrap(), film);
}

#[test]
fn a_condition_is_kept() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let first = laptop.put_if("a.txt", b"one", &Precondition::Absent).unwrap().expect("a tag");
    assert!(matches!(laptop.put_if("a.txt", b"two", &Precondition::Absent), Err(DriveError::Conflict { .. })));
    let phone = lab.computer("phone");
    assert_eq!(phone.head("a.txt").unwrap().etag.as_deref(), Some(first.as_str()));
    phone.put_if("a.txt", b"two", &Precondition::Matches(first.clone())).unwrap();
    assert!(matches!(laptop.put_if("a.txt", b"three", &Precondition::Matches(first)), Err(DriveError::Conflict { .. })));
    assert_eq!(laptop.get("a.txt").unwrap(), b"two");
}

#[test]
fn a_batch_answers_in_its_order() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let absent = Precondition::Absent;
    laptop.put("there.txt", b"there").unwrap();
    let answers = laptop.put_many(&[
        BatchPut::new("a.txt", b"a"),
        BatchPut::new("/not a name", b"b"),
        BatchPut::new("folder/", b""),
        BatchPut {
            key: "there.txt",
            bytes: b"new",
            condition: Some(&absent),
        },
        BatchPut::new("c.txt", b"c"),
    ]);
    assert_eq!(answers.len(), 5);
    assert!(answers[0].is_ok() && answers[2].is_ok() && answers[4].is_ok(), "{answers:?}");
    assert!(matches!(answers[1], Err(DriveError::InvalidKey { .. })), "{answers:?}");
    assert!(matches!(answers[3], Err(DriveError::Conflict { .. })), "{answers:?}");
    assert_eq!(answers[0].as_ref().unwrap(), &laptop.head("a.txt").unwrap().etag);
    let names: Vec<String> = list_all(&laptop, "").unwrap().into_iter().map(|object| object.key).filter(|key| !key.ends_with('/')).collect();
    assert_eq!(names, ["a.txt", "c.txt", "there.txt"]);
}

#[test]
fn a_batch_of_readers_goes_into_one_entry() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("first.txt", b"first").unwrap();
    let before = newest_entry(&laptop);
    let files: Vec<(String, Vec<u8>)> = (0..12).map(|nth| (format!("{nth:02}.bin"), noise(nth, 400_000))).collect();
    let mut bodies: Vec<&[u8]> = files.iter().map(|(_, bytes)| bytes.as_slice()).collect();
    let mut items: Vec<BatchStream<'_>> = files.iter().zip(&mut bodies).map(|((path, _), body)| BatchStream::new(path, body)).collect();
    let answers = laptop.write_streams_as_chunks(laptop.writes_chunks().unwrap(), &mut items);
    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
    assert_eq!(Some(newest_entry(&laptop)), before.next());
    let phone = lab.computer("phone");
    for (path, bytes) in &files {
        assert_eq!(&phone.get(path).unwrap(), bytes, "{path}");
    }
}

/// The person who looks at the drive, or lists it, does not see the index of the chunks.
#[test]
fn the_files_of_the_chunks_are_in_no_list() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("a.txt", b"a").unwrap();
    assert!(!chunk_files(&laptop).is_empty());
    for request in [crate::ListRequest::recursive(""), crate::ListRequest::folder(""), crate::ListRequest::recursive(".azlin/")] {
        let page = laptop.list(&request).unwrap();
        assert!(page.objects.iter().all(|object| !object.key.starts_with(".azlin")), "{page:?}");
        assert!(page.folders.iter().all(|folder| !folder.starts_with(".azlin")), "{page:?}");
    }
}
