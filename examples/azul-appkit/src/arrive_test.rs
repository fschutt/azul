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
