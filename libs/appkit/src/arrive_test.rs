use super::*;

use std::path::PathBuf;

use crate::phrase::Arg;

/// A file of its own under the system's temp folder (the name carries the process).
fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azul-appkit-arrive-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp folder");
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("temp file");
    path
}

const LIMIT: u64 = 1024;

#[test]
fn a_file_is_meant_by_its_extension_whatever_the_case() {
    let md = ["md", "markdown", "txt"];
    for name in ["a.md", "a.MD", "notes.markdown", "Plan.Markdown", "list.txt", "LIST.TXT", "x.y.md"] {
        assert!(has_extension(Path::new(name), &md), "{name}");
    }
    for name in ["a.png", "a", "md", ".md", "a.mdx", "a.txt.zip", "folder/"] {
        assert!(!has_extension(Path::new(name), &md), "{name}");
    }
    assert!(!has_extension(Path::new("a.md"), &[]), "no extension is meant: nothing is");
}

#[test]
fn a_notice_calls_a_file_by_its_last_part() {
    assert_eq!(file_label(Path::new("/home/me/notes/ideas.md")), "ideas.md");
    assert_eq!(file_label(Path::new("ideas.md")), "ideas.md");
}

#[test]
fn the_size_a_notice_names_is_rounded_up_in_mebibytes_and_never_zero() {
    let mib = 1024 * 1024;
    assert_eq!(mebibytes(0), 1);
    assert_eq!(mebibytes(1), 1);
    assert_eq!(mebibytes(mib), 1);
    assert_eq!(mebibytes(mib + 1), 2);
    assert_eq!(mebibytes(4 * mib), 4);
    assert_eq!(mebibytes(u64::MAX), u64::MAX.div_ceil(mib));
}

#[test]
fn a_byte_order_mark_and_the_windows_line_ends_are_dropped() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(b"# Title\r\nline\r\n\r\nlast\rold mac\n");
    assert_eq!(decode(&bytes).unwrap(), "# Title\nline\n\nlast\nold mac\n");
}

#[test]
fn a_stray_invalid_byte_is_shown_as_the_replacement_character() {
    assert_eq!(decode(b"caf\xE9 au lait").unwrap(), "caf\u{FFFD} au lait");
    assert_eq!(decode("Gr\u{fc}\u{df}e \u{1F600}".as_bytes()).unwrap(), "Gr\u{fc}\u{df}e \u{1F600}");
}

#[test]
fn bytes_with_a_nul_in_the_first_8_kib_are_no_text() {
    assert_eq!(decode(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), Err(Refusal::NotText));
    let mut late = vec![b'a'; SNIFF_BYTES + 10];
    late[SNIFF_BYTES + 5] = 0;
    assert!(decode(&late).is_ok(), "a NUL past the sniffed bytes is not looked for");
    assert_eq!(decode(b"").unwrap(), "");
}

#[test]
fn a_text_file_is_read_with_its_date() {
    let path = temp_file("plan.md", "# Plan\n\n- one\n".as_bytes());
    let read = read_text(&path, LIMIT).unwrap();
    assert_eq!(read.text, "# Plan\n\n- one\n");
    assert!(read.modified.is_some_and(|t| t > 1_000_000_000), "{:?}", read.modified);
    assert_eq!(check(&path, LIMIT), Ok(14));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_file_over_the_limit_is_refused_with_its_size_and_the_limit_and_not_cut() {
    let big = vec![b'a'; usize::try_from(LIMIT).unwrap() + 1];
    let path = temp_file("huge.md", &big);
    match read_text(&path, LIMIT) {
        Err(Refusal::TooLarge { bytes, limit }) => {
            assert!(bytes > LIMIT, "{bytes}");
            assert_eq!(limit, LIMIT);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(check(&path, LIMIT), Err(Refusal::TooLarge { .. })));
    let _ = std::fs::remove_file(&path);
}

/// A picture that a person picks can be a film of an hour: it is refused by its size, and no byte of it is held.
#[test]
fn a_picked_file_is_read_as_it_is_and_one_over_the_limit_is_refused_by_its_size() {
    let picture = temp_file("small.png", b"\x89PNG\r\n\0");
    assert_eq!(read_bytes(&picture, LIMIT), Ok(b"\x89PNG\r\n\0".to_vec()));
    let _ = std::fs::remove_file(&picture);
    let film = temp_file("film.png", b"");
    // (the file says this size and takes no room on the disk)
    std::fs::File::options().write(true).open(&film).and_then(|file| file.set_len(64 << 20)).expect("a long file");
    assert_eq!(read_bytes(&film, LIMIT), Err(Refusal::TooLarge { bytes: 64 << 20, limit: LIMIT }));
    let _ = std::fs::remove_file(&film);
}

#[test]
fn a_file_of_exactly_the_limit_is_read() {
    let exact = vec![b'a'; usize::try_from(LIMIT).unwrap()];
    let path = temp_file("exact.md", &exact);
    let read = read_text(&path, LIMIT).unwrap();
    assert_eq!(u64::try_from(read.text.len()).unwrap(), LIMIT);
    assert_eq!(check(&path, LIMIT), Ok(LIMIT));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_binary_file_is_refused_as_no_text() {
    let path = temp_file("picture.md", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    assert_eq!(read_text(&path, LIMIT), Err(Refusal::NotText));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_missing_file_a_folder_and_a_file_that_cannot_be_read_each_have_their_reason() {
    let gone = std::env::temp_dir()
        .join(format!("azul-appkit-arrive-{}-gone", std::process::id()))
        .join("none.md");
    assert_eq!(read_text(&gone, LIMIT), Err(Refusal::Missing));
    assert_eq!(check(&gone, LIMIT), Err(Refusal::Missing));
    // a folder is no file, on every platform that can open one
    let folder = std::env::temp_dir();
    assert!(matches!(check(&folder, LIMIT), Err(Refusal::NotAFile)));
    assert!(matches!(
        read_text(&folder, LIMIT),
        Err(Refusal::NotAFile | Refusal::Unreadable(_))
    ));
}

#[test]
fn every_refusal_has_a_phrase_of_the_kits_resources_that_names_the_file() {
    let name = "huge.md";
    let cases = [
        (Refusal::Missing, "kit-arrive-missing"),
        (Refusal::NotAFile, "kit-arrive-not-a-file"),
        (Refusal::TooLarge { bytes: 9 * 1024 * 1024, limit: 4 * 1024 * 1024 }, "kit-arrive-too-large"),
        (Refusal::NotText, "kit-arrive-not-text"),
        (Refusal::Unreadable("denied".to_string()), "kit-arrive-unreadable"),
    ];
    for (refusal, key) in cases {
        let phrase = refusal.phrase(name);
        assert_eq!(phrase.key, key);
        assert_eq!(phrase.get("name"), Some(&Arg::from(name)), "{key}");
    }
    let large = Refusal::TooLarge { bytes: 9 * 1024 * 1024 + 1, limit: 4 * 1024 * 1024 }.phrase(name);
    assert_eq!(large.get("size"), Some(&Arg::from(10_u64)), "the size is rounded up");
    assert_eq!(large.get("limit"), Some(&Arg::from(4_u64)));
    assert_eq!(
        Refusal::Unreadable("denied".to_string()).phrase(name).get("why"),
        Some(&Arg::from("denied"))
    );
}

// ==== What the system asked the app to open ====

/// A file the engine made a working copy of.
fn file_item(name: &str) -> Item {
    Item {
        kind: ItemKind::File,
        name: name.to_string(),
        path: Some(PathBuf::from(format!("/inbox/{name}"))),
        text: String::new(),
        error: None,
    }
}

/// A file the engine could not copy, with its reason.
fn failed_item(name: &str, error: Option<&str>) -> Item {
    Item {
        path: None,
        error: error.map(str::to_string),
        ..file_item(name)
    }
}

fn text_item(kind: ItemKind, text: &str) -> Item {
    Item {
        kind,
        name: String::new(),
        path: None,
        text: text.to_string(),
        error: None,
    }
}

#[test]
fn a_request_is_sorted_by_kind_in_the_order_the_system_gave_it() {
    let items = [
        file_item("b.md"),
        text_item(ItemKind::Text, "a line"),
        file_item("a.md"),
        text_item(ItemKind::Link, "mailto:a@b.c"),
        text_item(ItemKind::Text, "another"),
    ];
    let opened = Opened::from_items(&items, 0, false);
    assert_eq!(opened.files, [PathBuf::from("/inbox/b.md"), PathBuf::from("/inbox/a.md")]);
    assert_eq!(opened.texts, ["a line", "another"]);
    assert_eq!(opened.links, ["mailto:a@b.c"]);
    assert!(opened.failed.is_empty());
    assert!(!opened.is_empty());
}

#[test]
fn a_file_without_a_working_copy_is_a_failure_with_the_engines_reason_never_dropped() {
    let items = [
        failed_item("huge.pdf", Some("too large for a copy (300 MiB; the limit is 256 MiB)")),
        failed_item("odd.md", None),
        failed_item("blank.md", Some("  ")),
        file_item("fine.md"),
    ];
    let opened = Opened::from_items(&items, 0, false);
    assert_eq!(opened.files, [PathBuf::from("/inbox/fine.md")]);
    assert_eq!(
        opened.failed,
        [
            (
                "huge.pdf".to_string(),
                Refusal::Unreadable("too large for a copy (300 MiB; the limit is 256 MiB)".to_string())
            ),
            ("odd.md".to_string(), Refusal::Missing),
            ("blank.md".to_string(), Refusal::Missing),
        ],
        "a reason that says nothing is no reason"
    );
    let words = opened.failures();
    assert_eq!(words.len(), 3, "one sentence per failed file");
    assert_eq!(words[0].key, "kit-arrive-unreadable");
    assert_eq!(words[0].get("name"), Some(&Arg::from("huge.pdf")));
    assert_eq!(words[1].key, "kit-arrive-missing");
}

#[test]
fn a_failed_file_with_no_name_is_called_a_question_mark_not_nothing() {
    let opened = Opened::from_items(&[failed_item("", Some("denied"))], 0, false);
    assert_eq!(opened.failures()[0].get("name"), Some(&Arg::from("?")));
}

#[test]
fn the_request_that_started_the_app_and_the_items_left_out_are_kept() {
    let opened = Opened::from_items(&[file_item("a.md")], 14, true);
    assert!(opened.launched_app);
    assert_eq!(opened.skipped, 14);
    let only_skipped = Opened::from_items(&[], 3, false);
    assert!(!only_skipped.is_empty(), "left-out items are something to say");
    assert!(Opened::default().is_empty());
    assert!(Opened::from_items(&[], 0, true).is_empty(), "a request with nothing in it has nothing to act on");
}
