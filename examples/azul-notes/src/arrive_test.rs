use super::*;

use std::path::PathBuf;

/// A file of its own under the system's temp folder (the name carries the process and the test).
fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aznotes-arrive-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp folder");
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("temp file");
    path
}

#[test]
fn markdown_and_text_files_are_meant_whatever_the_case_of_the_extension() {
    for name in ["a.md", "a.MD", "notes.markdown", "Plan.Markdown", "list.txt", "LIST.TXT", "x.y.md"] {
        assert!(is_text_file(Path::new(name)), "{name}");
    }
    for name in ["a.png", "a", "md", ".md", "a.mdx", "a.txt.zip", "a.docx", "folder/"] {
        assert!(!is_text_file(Path::new(name)), "{name}");
    }
}

#[test]
fn the_declared_document_types_are_the_ones_read() {
    assert_eq!(TEXT_EXTENSIONS, ["md", "markdown", "txt"]);
}

#[test]
fn only_txt_is_plain_text() {
    assert!(is_plain(Path::new("a.txt")));
    assert!(is_plain(Path::new("A.TXT")));
    assert!(!is_plain(Path::new("a.md")));
    assert!(!is_plain(Path::new("a.markdown")));
    assert!(!is_plain(Path::new("a")));
}

#[test]
fn a_notice_calls_a_file_by_its_name() {
    assert_eq!(file_label(Path::new("/home/me/notes/ideas.md")), "ideas.md");
    assert_eq!(file_label(Path::new("ideas.md")), "ideas.md");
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
    assert_eq!(decode("Grüße \u{1F600}".as_bytes()).unwrap(), "Grüße \u{1F600}");
}

#[test]
fn bytes_with_a_nul_in_the_first_8_kib_are_no_text() {
    assert_eq!(decode(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), Err(Refusal::NotText));
    let mut late = vec![b'a'; SNIFF_BYTES + 10];
    late[SNIFF_BYTES + 5] = 0;
    assert!(decode(&late).is_ok(), "a NUL past the sniffed bytes is not looked for");
}

#[test]
fn an_empty_file_is_an_empty_text() {
    assert_eq!(decode(b"").unwrap(), "");
}

#[test]
fn every_line_of_a_plain_text_file_is_a_paragraph() {
    assert_eq!(lines_as_paragraphs("milk\neggs\n\n\nbread  \n"), "milk\n\neggs\n\nbread\n");
    assert_eq!(lines_as_paragraphs("  indented\n\ttabbed\n"), "indented\n\ntabbed\n");
    assert_eq!(lines_as_paragraphs(""), "\n");
    assert_eq!(lines_as_paragraphs("\n \n"), "\n");
    assert_eq!(lines_as_paragraphs("one"), "one\n");
}

#[test]
fn a_markdown_file_is_read_as_it_is_with_its_date() {
    let path = temp_file("plan.md", "# Plan\n\n- one\n- two\n".as_bytes());
    let page = read_page(&path).unwrap();
    assert_eq!(page.markdown, "# Plan\n\n- one\n- two\n");
    assert!(page.modified.is_some_and(|t| t > 1_000_000_000), "{:?}", page.modified);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_text_file_keeps_its_lines() {
    let path = temp_file("shopping.txt", b"Shopping\r\nmilk\r\neggs\r\n");
    let page = read_page(&path).unwrap();
    assert_eq!(page.markdown, "Shopping\n\nmilk\n\neggs\n");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_file_over_the_limit_is_refused_with_its_size_not_cut() {
    let big = vec![b'a'; usize::try_from(MAX_FILE_BYTES).unwrap() + 1];
    let path = temp_file("huge.md", &big);
    match read_page(&path) {
        Err(Refusal::TooLarge { bytes }) => assert!(bytes > MAX_FILE_BYTES, "{bytes}"),
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_file_of_exactly_the_limit_is_read() {
    let exact = vec![b'a'; usize::try_from(MAX_FILE_BYTES).unwrap()];
    let path = temp_file("exact.md", &exact);
    let page = read_page(&path).unwrap();
    assert_eq!(u64::try_from(page.markdown.len()).unwrap(), MAX_FILE_BYTES);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_binary_file_is_refused_as_no_text() {
    let path = temp_file("picture.md", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    assert_eq!(read_page(&path), Err(Refusal::NotText));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_missing_file_and_a_folder_are_refused_with_the_systems_reason() {
    let missing = std::env::temp_dir().join(format!("aznotes-arrive-{}-missing", std::process::id())).join("none.md");
    assert!(matches!(read_page(&missing), Err(Refusal::Unreadable(_))));
    assert!(matches!(read_page(&std::env::temp_dir()), Err(Refusal::Unreadable(_))));
}

#[test]
fn the_size_a_notice_names_is_rounded_up_in_mebibytes() {
    assert_eq!(mebibytes(0), 1);
    assert_eq!(mebibytes(1), 1);
    assert_eq!(mebibytes(1024 * 1024), 1);
    assert_eq!(mebibytes(1024 * 1024 + 1), 2);
    assert_eq!(mebibytes(MAX_FILE_BYTES), 4);
    assert_eq!(mebibytes(MAX_FILE_BYTES + 1), 5);
}
