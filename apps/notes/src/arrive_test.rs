use super::*;

use std::path::PathBuf;

/// A file of its own under the system's temp folder (the name carries the process).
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
    for name in ["a.png", "a", "md", ".md", "a.mdx", "a.txt.zip", "a.docx", "folder/", "contact.vcf"] {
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
fn a_file_over_the_limit_is_refused_with_its_size_and_the_limit_not_cut() {
    let big = vec![b'a'; usize::try_from(MAX_FILE_BYTES).unwrap() + 1];
    let path = temp_file("huge.md", &big);
    match read_page(&path) {
        Err(Refusal::TooLarge { bytes, limit }) => {
            assert!(bytes > MAX_FILE_BYTES, "{bytes}");
            assert_eq!(limit, MAX_FILE_BYTES);
        }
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
fn a_binary_file_a_missing_file_and_a_folder_are_refused_with_their_reasons() {
    let picture = temp_file("picture.md", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    assert_eq!(read_page(&picture), Err(Refusal::NotText));
    let _ = std::fs::remove_file(&picture);
    let gone = std::env::temp_dir()
        .join(format!("aznotes-arrive-{}-gone", std::process::id()))
        .join("none.md");
    assert_eq!(read_page(&gone), Err(Refusal::Missing));
    assert!(matches!(
        read_page(&std::env::temp_dir()),
        Err(Refusal::NotAFile | Refusal::Unreadable(_))
    ));
}

#[test]
fn a_shared_text_is_a_page_with_each_line_its_own_paragraph() {
    let page = shared_text_page("A title\r\nhttps://example.org/a_b_c\n\n  \nlast line").expect("a text is a page");
    assert_eq!(page.markdown, "A title\n\nhttps://example.org/a_b_c\n\nlast line\n");
    assert_eq!(page.modified, None, "a text carries no date of its own");
}

#[test]
fn a_shared_text_over_the_limit_is_refused_with_its_size_never_cut() {
    let big = "x".repeat(usize::try_from(MAX_FILE_BYTES).expect("the limit fits") + 1);
    assert_eq!(
        shared_text_page(&big),
        Err(Refusal::TooLarge {
            bytes: MAX_FILE_BYTES + 1,
            limit: MAX_FILE_BYTES
        })
    );
    let exactly = "y".repeat(usize::try_from(MAX_FILE_BYTES).expect("the limit fits"));
    assert!(shared_text_page(&exactly).is_ok(), "the limit itself is allowed");
}
