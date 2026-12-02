//! What the exports folder does: names that stay in it, the newest copies kept, the size a file may have.

use std::time::{Duration, SystemTime};

use azul_storage::testing::TempDir;

use super::*;

#[test]
fn a_name_stays_in_the_folder_and_keeps_its_extension() {
    assert_eq!(file_name("Alice - Chapter I.pdf"), "Alice - Chapter I.pdf");
    assert_eq!(file_name("alice.epub"), "alice.epub");
    // separators and controls become underscores, a leading dot goes, the extension is kept
    let cleaned = file_name("../../etc/passwd: the book\n.pdf");
    assert!(!cleaned.contains('/') && !cleaned.contains('\\') && !cleaned.contains('\n'), "{cleaned}");
    assert!(cleaned.ends_with(".pdf"), "{cleaned}");
    assert!(!cleaned.starts_with('.'), "{cleaned}");
}

#[test]
fn a_name_with_no_extension_or_a_strange_one_is_all_stem() {
    assert_eq!(file_name("notes"), "notes");
    // "a/b" after the last dot is no extension: the slash is cleaned out of the whole name
    let cleaned = file_name("odd.a/b");
    assert!(!cleaned.contains('/'), "{cleaned}");
    // nothing left of a name: the stem of an empty title
    assert_eq!(file_name(""), "book");
    // a long extension is part of the stem, and the stem is cut at 80 characters
    let long = file_name(&format!("{}.pdf", "x".repeat(300)));
    assert!(long.chars().count() <= 80 + ".pdf".len(), "{}", long.chars().count());
}

#[test]
fn a_book_over_the_limit_is_too_large_one_at_it_is_not() {
    assert!(!too_large(0));
    assert!(!too_large(3 * 1024 * 1024), "the 3 MiB of the limits' rows");
    assert!(!too_large(MAX_BOOK_BYTES));
    assert!(too_large(MAX_BOOK_BYTES + 1));
    assert!(too_large(u64::MAX));
}

#[test]
fn only_a_phone_that_can_show_a_share_sheet_shares_the_others_ask_where_to_save() {
    assert!(by_share_sheet(true, true));
    assert!(!by_share_sheet(true, false), "a phone with no sheet has no other way: the dialog answers no");
    // a desktop asks where the copy goes: a scripted run (which records every share, so `can_share` is true there) and a desktop with a share
    // service of its own take the same road
    assert!(!by_share_sheet(false, true));
    assert!(!by_share_sheet(false, false));
}

#[test]
fn a_copy_is_written_under_the_exports_folder() {
    let root = TempDir::new("azreader-exports");
    let path = write(root.path(), "A book: part 1.pdf", b"%PDF-").expect("written");
    assert_eq!(path, root.path().join(FOLDER).join("A book_ part 1.pdf"));
    assert_eq!(std::fs::read(&path).expect("read back"), b"%PDF-");
}

#[test]
fn the_same_name_again_replaces_the_copy() {
    let root = TempDir::new("azreader-exports");
    let first = write(root.path(), "b.pdf", b"one").expect("written");
    let second = write(root.path(), "b.pdf", b"two").expect("written");
    assert_eq!(first, second);
    assert_eq!(std::fs::read(&second).expect("read back"), b"two");
}

#[test]
fn the_oldest_copies_beyond_the_ones_kept_are_removed() {
    let root = TempDir::new("azreader-exports");
    let dir = root.path().join(FOLDER);
    std::fs::create_dir_all(&dir).expect("folder");
    let now = SystemTime::now();
    // twenty copies, the 0th the oldest: modification times an hour apart, so the order does not depend on the file system's clock
    for i in 0..20_u64 {
        let path = dir.join(format!("copy-{i:02}.pdf"));
        std::fs::write(&path, b"x").expect("copy");
        let file = std::fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(now - Duration::from_secs((20 - i) * 3600)).expect("time");
    }
    prune(&dir, KEPT);
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .expect("folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left.len(), KEPT, "{left:?}");
    assert_eq!(left.first().map(String::as_str), Some("copy-08.pdf"), "the eight oldest went");
    assert_eq!(left.last().map(String::as_str), Some("copy-19.pdf"), "the newest stays");
}

#[test]
fn pruning_a_folder_that_is_not_there_does_nothing() {
    let root = TempDir::new("azreader-exports");
    prune(&root.path().join("no-such-folder"), 1);
}

fn opened(kind: OpenedKind, path: Option<&str>, error: Option<&str>) -> OpenedItem {
    OpenedItem {
        name: "a book".into(),
        mime: "application/epub+zip".into(),
        uri: "".into(),
        text: "".into(),
        path: path.map(azul::str::String::from).into(),
        error: error.map(azul::str::String::from).into(),
        size: None.into(),
        kind,
        writable: false,
    }
}

#[test]
fn the_files_of_an_open_request_that_arrived_go_to_the_library_in_order() {
    let items = [
        opened(OpenedKind::File, Some("/app/open/one.epub"), None),
        opened(OpenedKind::File, Some("/app/open/two.txt"), None),
    ];
    let (paths, error) = books_of(&items);
    assert_eq!(paths, vec![PathBuf::from("/app/open/one.epub"), PathBuf::from("/app/open/two.txt")]);
    assert_eq!(error, None);
}

#[test]
fn a_link_or_a_text_is_no_book_and_is_left_alone() {
    let items = [
        opened(OpenedKind::Url, Some("/never"), None),
        opened(OpenedKind::Text, None, Some("never")),
        opened(OpenedKind::File, Some("/app/open/one.epub"), None),
    ];
    let (paths, error) = books_of(&items);
    assert_eq!(paths, vec![PathBuf::from("/app/open/one.epub")]);
    assert_eq!(error, None, "the text's error is not a file's");
}

#[test]
fn a_file_that_arrived_with_an_error_is_not_imported_and_the_first_reason_is_kept() {
    let items = [
        opened(OpenedKind::File, None, Some("the copy was cut short")),
        opened(OpenedKind::File, Some("/app/open/good.epub"), None),
        opened(OpenedKind::File, Some("/app/open/never.epub"), Some("a second reason")),
    ];
    let (paths, error) = books_of(&items);
    assert_eq!(paths, vec![PathBuf::from("/app/open/good.epub")], "the good one still goes in");
    assert_eq!(error.as_deref(), Some("the copy was cut short"));
}

#[test]
fn a_file_with_neither_a_path_nor_an_error_is_skipped_and_an_empty_request_has_nothing() {
    let (paths, error) = books_of(&[opened(OpenedKind::File, None, None)]);
    assert!(paths.is_empty());
    assert_eq!(error, None);
    assert_eq!(books_of(&[]), (Vec::new(), None));
}
