use std::sync::Arc;

use crate::{
    saf::{
        memory::{Fault, MemoryTree},
        SafDrive, MAX_WRITE,
    },
    ByteRange, Drive, DriveError, ListPage, ListRequest,
};

fn keys(page: &ListPage) -> Vec<&str> {
    page.objects.iter().map(|o| o.key.as_str()).collect()
}

/// A drive over a tree with `mail/inbox/0001.eml`, `mail/inbox/0002.eml`, `mail/sent/0003.eml` and `readme.txt`, and the tree itself.
fn seeded() -> (SafDrive, Arc<MemoryTree>, String) {
    let (tree, root) = MemoryTree::with_root();
    let tree = Arc::new(tree);
    let drive = SafDrive::new(tree.clone(), root.clone());
    drive.put("mail/inbox/0001.eml", b"first").unwrap();
    drive.put("mail/inbox/0002.eml", b"second!").unwrap();
    drive.put("mail/sent/0003.eml", b"third").unwrap();
    drive.put("readme.txt", b"hello").unwrap();
    (drive, tree, root)
}

#[test]
fn a_put_makes_the_folders_above_the_key_and_a_get_reads_it_back() {
    let (drive, _tree, _) = seeded();
    assert_eq!(drive.get("mail/inbox/0001.eml").unwrap(), b"first");
    // a second put replaces the content, in the same file
    drive.put("mail/inbox/0001.eml", b"changed").unwrap();
    assert_eq!(drive.get("mail/inbox/0001.eml").unwrap(), b"changed");
    assert_eq!(drive.head("mail/inbox/0001.eml").unwrap().size, 7);
    let page = drive.list(&ListRequest::folder("mail/inbox/")).unwrap();
    assert_eq!(keys(&page), ["mail/inbox/0001.eml", "mail/inbox/0002.eml"], "one file of that name, not two");
}

#[test]
fn a_listing_with_a_delimiter_shows_the_folders_and_files_of_one_level() {
    let (drive, _tree, _) = seeded();
    let root = drive.list(&ListRequest::folder("")).unwrap();
    assert_eq!(root.folders, ["mail/"]);
    assert_eq!(keys(&root), ["readme.txt"]);
    assert_eq!(root.objects[0].size, 5);
    let mail = drive.list(&ListRequest::folder("mail/")).unwrap();
    assert_eq!(mail.folders, ["mail/inbox/", "mail/sent/"]);
    assert!(mail.objects.is_empty());
    // the start of a name filters the level
    let by_name = drive.list(&ListRequest::folder("mail/in")).unwrap();
    assert_eq!(by_name.folders, ["mail/inbox/"]);
    // a folder that is not there is an empty page, as in an object store
    let none = drive.list(&ListRequest::folder("nowhere/")).unwrap();
    assert!(none.folders.is_empty() && none.objects.is_empty());
}

#[test]
fn a_recursive_listing_walks_every_folder_in_key_order_and_pages_continue_after_the_last_key() {
    let (drive, _tree, _) = seeded();
    let all = drive.list(&ListRequest::recursive("")).unwrap();
    assert_eq!(keys(&all), ["mail/inbox/0001.eml", "mail/inbox/0002.eml", "mail/sent/0003.eml", "readme.txt"]);
    let first = drive.list(&ListRequest::recursive("").with_max_keys(3)).unwrap();
    assert_eq!(keys(&first), ["mail/inbox/0001.eml", "mail/inbox/0002.eml", "mail/sent/0003.eml"]);
    let token = first.next.expect("another page follows");
    let second = drive.list(&ListRequest::recursive("").with_max_keys(3).with_continuation(token)).unwrap();
    assert_eq!(keys(&second), ["readme.txt"]);
    assert!(second.next.is_none());
    // the same through the helper every caller uses
    let listed = crate::ops::list_all_paged(&drive, "", 2).unwrap();
    assert_eq!(listed.len(), 4);
    // another delimiter collapses what is below it into one folder, as an object store does
    let by_letter = drive.list(&ListRequest { prefix: String::from("mail/inbox/"), delimiter: Some(String::from("0")), ..ListRequest::default() }).unwrap();
    assert_eq!(by_letter.folders, ["mail/inbox/0"], "the first zero of both names, once");
    assert!(by_letter.objects.is_empty());
}

#[test]
fn a_range_is_read_in_pieces_and_a_range_past_the_end_is_refused() {
    let (tree, root) = MemoryTree::with_root();
    let drive = SafDrive::new(Arc::new(tree), root);
    // more than one chunk of the drive's reads
    let big: Vec<u8> = (0..9 * 1024 * 1024_u32).map(|i| (i % 251) as u8).collect();
    drive.put("big.bin", &big).unwrap();
    assert_eq!(drive.get("big.bin").unwrap(), big);
    let range = drive.get_range("big.bin", ByteRange::new(8 * 1024 * 1024 - 5, Some(8 * 1024 * 1024 + 4))).unwrap();
    assert_eq!(range, &big[8 * 1024 * 1024 - 5..=8 * 1024 * 1024 + 4], "a range across the chunk edge");
    assert_eq!(drive.get_range("big.bin", ByteRange::new(0, Some(3))).unwrap(), &big[..4]);
    // to the end, and an end past the end is the end
    let tail = drive.get_range("big.bin", ByteRange::new(big.len() as u64 - 2, None)).unwrap();
    assert_eq!(tail, &big[big.len() - 2..]);
    let clipped = drive.get_range("big.bin", ByteRange::new(big.len() as u64 - 2, Some(u64::MAX - 1))).unwrap();
    assert_eq!(clipped, tail);
    assert!(matches!(drive.get_range("big.bin", ByteRange::new(big.len() as u64, None)), Err(DriveError::InvalidRange { .. })));
    assert!(matches!(drive.get_range("big.bin", ByteRange::new(10, Some(5))), Err(DriveError::InvalidRange { .. })));
}

#[test]
fn a_key_that_is_not_there_is_not_found_and_a_folder_is_no_file() {
    let (drive, _tree, _) = seeded();
    assert!(matches!(drive.get("nothing.txt"), Err(DriveError::NotFound { .. })));
    assert!(matches!(drive.head("mail/missing/x.eml"), Err(DriveError::NotFound { .. })));
    // `mail` is a folder: not an object
    assert!(matches!(drive.get("mail"), Err(DriveError::NotFound { .. })));
    // and a file is no folder to walk into
    assert!(matches!(drive.get("readme.txt/x"), Err(DriveError::NotFound { .. })));
    assert!(matches!(drive.put("mail", b"x"), Err(DriveError::InvalidKey { .. })), "a folder has this name");
    assert!(matches!(drive.put("readme.txt/x", b"x"), Err(DriveError::InvalidKey { .. })), "a file has this name");
}

#[test]
fn a_delete_of_what_is_not_there_is_not_an_error_and_a_folder_name_deletes_nothing() {
    let (drive, _tree, _) = seeded();
    drive.delete("readme.txt").unwrap();
    assert!(matches!(drive.get("readme.txt"), Err(DriveError::NotFound { .. })));
    drive.delete("readme.txt").unwrap();
    drive.delete("a/b/c.txt").unwrap();
    drive.delete("mail").unwrap();
    assert_eq!(drive.get("mail/sent/0003.eml").unwrap(), b"third", "a folder is no object: nothing was deleted");
}

#[test]
fn hostile_keys_are_refused_before_the_tree_is_asked() {
    let (drive, tree, _) = seeded();
    let before = tree.calls();
    for key in ["../x", "a/../x", "/abs", "a//b", "a\\b", "", "trailing/"] {
        assert!(matches!(drive.put(key, b"x"), Err(DriveError::InvalidKey { .. })), "put {key:?}");
        assert!(matches!(drive.get(key), Err(DriveError::InvalidKey { .. })), "get {key:?}");
    }
    assert_eq!(tree.calls(), before, "no call reached the tree");
}

#[test]
fn a_write_over_the_cap_is_refused_with_the_cap_and_a_write_that_fails_leaves_no_empty_file() {
    let (drive, tree, root) = seeded();
    let too_big = vec![0_u8; usize::try_from(MAX_WRITE).unwrap() + 1];
    match drive.put("huge.bin", &too_big) {
        Err(DriveError::Unsupported(why)) => assert!(why.contains("128 MiB"), "{why}"),
        other => panic!("{other:?}"),
    }
    let mut body = std::io::Cursor::new(too_big);
    assert!(matches!(drive.put_from("huge.bin", &mut body), Err(DriveError::Unsupported(_))));
    assert!(matches!(drive.head("huge.bin"), Err(DriveError::NotFound { .. })), "nothing was made");
    // a provider that refuses the write: the empty file this call made is removed again
    tree.set_fault(Some(Fault::WriteFails));
    assert!(matches!(drive.put("new.txt", b"x"), Err(DriveError::Io(_))));
    tree.set_fault(None);
    drive.list(&ListRequest::folder("").refreshed()).unwrap();
    assert!(matches!(drive.head("new.txt"), Err(DriveError::NotFound { .. })), "no empty file is left");
    // a failed replace keeps the old content: the tree changed nothing
    tree.set_fault(Some(Fault::WriteFails));
    assert!(drive.put("readme.txt", b"changed").is_err());
    tree.set_fault(None);
    assert_eq!(drive.get("readme.txt").unwrap(), b"hello");
    let _ = root;
}

#[test]
fn put_from_streams_a_body_in_and_says_how_many_bytes() {
    let (drive, _tree, _) = seeded();
    let mut body = std::io::Cursor::new(b"streamed in".to_vec());
    assert_eq!(drive.put_from("docs/streamed.txt", &mut body).unwrap(), 11);
    assert_eq!(drive.get("docs/streamed.txt").unwrap(), b"streamed in");
}

#[test]
fn a_file_renamed_in_its_folder_is_the_trees_rename_and_never_over_a_name_that_is_taken() {
    let (drive, _tree, _) = seeded();
    let before = drive.head("mail/inbox/0001.eml").unwrap();
    drive.rename("mail/inbox/0001.eml", "mail/inbox/first.eml").unwrap();
    // the same document under another name: its version (size and time) is the one it had, nothing was written
    assert_eq!(drive.head("mail/inbox/first.eml").unwrap().etag, before.etag);
    assert_eq!(drive.get("mail/inbox/first.eml").unwrap(), b"first");
    assert!(matches!(drive.get("mail/inbox/0001.eml"), Err(DriveError::NotFound { .. })));
    assert!(matches!(drive.rename("mail/inbox/0002.eml", "mail/inbox/first.eml"), Err(DriveError::InvalidKey { .. })), "taken");
    assert!(matches!(drive.rename("mail/inbox/ghost.eml", "mail/inbox/x.eml"), Err(DriveError::NotFound { .. })));
}

#[test]
fn a_file_moved_to_another_folder_is_copied_and_the_source_deleted() {
    let (drive, _tree, _) = seeded();
    drive.rename("mail/inbox/0002.eml", "archive/2026/0002.eml").unwrap();
    assert_eq!(drive.get("archive/2026/0002.eml").unwrap(), b"second!");
    assert!(matches!(drive.get("mail/inbox/0002.eml"), Err(DriveError::NotFound { .. })));
}

#[test]
fn a_folder_renamed_in_its_parent_keeps_what_is_in_it_and_a_folder_moved_away_leaves_nothing_behind() {
    let (drive, _tree, _) = seeded();
    drive.rename("mail/inbox/", "mail/received/").unwrap();
    assert_eq!(drive.get("mail/received/0001.eml").unwrap(), b"first");
    assert!(drive.list(&ListRequest::folder("mail/")).unwrap().folders.contains(&"mail/received/".to_string()));
    // to another parent: copied object by object, the folder it left is gone
    drive.rename("mail/sent/", "archive/sent/").unwrap();
    assert_eq!(drive.get("archive/sent/0003.eml").unwrap(), b"third");
    let mail = drive.list(&ListRequest::folder("mail/")).unwrap();
    assert!(!mail.folders.contains(&"mail/sent/".to_string()), "the emptied folder was removed: {:?}", mail.folders);
    // never into itself, never over a folder that is there
    assert!(matches!(drive.rename("mail/", "mail/inner/"), Err(DriveError::InvalidKey { .. })));
    assert!(matches!(drive.rename("archive/sent/", "mail/received/"), Err(DriveError::InvalidKey { .. })));
}

#[test]
fn an_empty_folder_is_made_removed_and_moved() {
    let (drive, _tree, _) = seeded();
    drive.create_folder("empty/inside/").unwrap();
    drive.create_folder("empty/inside/").unwrap();
    assert_eq!(drive.list(&ListRequest::folder("empty/")).unwrap().folders, ["empty/inside/"]);
    drive.rename("empty/", "moved/").unwrap();
    assert!(drive.list(&ListRequest::folder("moved/")).unwrap().folders.contains(&"moved/inside/".to_string()));
    // a folder with a file in it stays
    assert!(!drive.remove_empty_folder("mail/").unwrap());
    // one with folders only goes
    assert!(drive.remove_empty_folder("moved/").unwrap());
    assert!(drive.list(&ListRequest::folder("")).unwrap().folders.iter().all(|f| f != "moved/"));
    // one that is not there is gone already
    assert!(drive.remove_empty_folder("never/").unwrap());
}

#[test]
fn a_folder_is_deleted_with_everything_in_it_and_the_root_is_not_a_folder_to_delete() {
    let (drive, _tree, _) = seeded();
    drive.delete_folder("mail/").unwrap();
    assert!(drive.list(&ListRequest::recursive("mail/")).unwrap().objects.is_empty());
    assert_eq!(drive.get("readme.txt").unwrap(), b"hello");
    assert!(matches!(drive.delete_folder(""), Err(DriveError::InvalidKey { .. })));
    drive.delete_folder("mail/").unwrap();
}

#[test]
fn a_copy_leaves_the_source_and_a_listing_that_is_asked_again_sees_what_another_app_did() {
    let (drive, tree, root) = seeded();
    drive.copy("readme.txt", "docs/readme-copy.txt").unwrap();
    assert_eq!(drive.get("docs/readme-copy.txt").unwrap(), b"hello");
    assert_eq!(drive.get("readme.txt").unwrap(), b"hello");
    // another app adds a file behind the drive's back: a refresh sees it
    let _ = tree.put_file(&root, "from-elsewhere.txt", b"hi");
    let page = drive.list(&ListRequest::folder("").refreshed()).unwrap();
    assert!(keys(&page).contains(&"from-elsewhere.txt"), "{:?}", keys(&page));
    assert_eq!(drive.get("from-elsewhere.txt").unwrap(), b"hi");
}

#[test]
fn a_file_another_app_removed_is_not_found_once_the_listing_is_asked_again() {
    let (drive, tree, root) = seeded();
    let page = drive.list(&ListRequest::folder("").refreshed()).unwrap();
    assert_eq!(keys(&page), ["readme.txt"]);
    let readme = tree.put_file(&root, "gone-soon.txt", b"x");
    drive.list(&ListRequest::folder("").refreshed()).unwrap();
    assert_eq!(drive.get("gone-soon.txt").unwrap(), b"x");
    tree.vanish(&readme);
    // the walk still holds the old listing: the read of the vanished document says so, as an error of its own
    match drive.get("gone-soon.txt") {
        Err(DriveError::NotFound { .. }) => {}
        other => panic!("{other:?}"),
    }
    let page = drive.list(&ListRequest::folder("").refreshed()).unwrap();
    assert!(!keys(&page).contains(&"gone-soon.txt"));
}

#[test]
fn a_revoked_grant_is_denied_with_what_to_do_and_a_slow_provider_is_a_transport_error() {
    let (drive, tree, _) = seeded();
    tree.set_fault(Some(Fault::Revoked));
    drive.list(&ListRequest::folder("").refreshed()).expect_err("denied");
    match drive.get("readme.txt") {
        Err(DriveError::Denied { message }) => assert!(message.contains("ask for the folder again"), "{message}"),
        other => panic!("{other:?}"),
    }
    tree.set_fault(Some(Fault::Slow));
    drive.list(&ListRequest::folder("").refreshed()).ok();
    assert!(matches!(drive.put("x.txt", b"x"), Err(DriveError::Transport(_))));
    tree.set_fault(None);
    assert_eq!(drive.get("readme.txt").unwrap(), b"hello", "the provider is back");
}

#[test]
fn the_tag_of_a_version_changes_with_a_write_and_a_conditional_call_is_not_offered() {
    let (drive, _tree, _) = seeded();
    let before = drive.head("readme.txt").unwrap();
    assert!(before.etag.is_some() && before.modified.is_some());
    drive.put("readme.txt", b"hello again").unwrap();
    let after = drive.head("readme.txt").unwrap();
    assert_ne!(before.etag, after.etag);
    assert!(matches!(
        drive.put_if("readme.txt", b"x", &crate::Precondition::Absent),
        Err(DriveError::Unsupported(_))
    ));
}

#[test]
fn what_the_drive_says_of_a_file_names_where_it_is() {
    let (drive, _tree, _) = seeded();
    let rows = drive.metadata("readme.txt").unwrap();
    assert!(rows.iter().any(|(name, _)| name == "Source"), "{rows:?}");
    assert!(drive.local_path("readme.txt").is_none(), "a granted folder has no path");
}
