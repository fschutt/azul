use super::{is_ordinary, plain};

fn one(name: &str) -> String {
    plain([name].into_iter()).remove(0)
}

#[test]
fn a_name_is_no_way_out_and_looks_like_what_it_is() {
    for (name, shown) in [
        ("Photos/2026/a.jpg", "Photos/2026/a.jpg"),
        ("Müller & Söhne.pdf", "Müller & Söhne.pdf"),
        ("../../etc/passwd", "etc/passwd"),
        ("/abs/x", "abs/x"),
        ("a\\..\\b.txt", "a/b.txt"),
        ("C:\\x", "C_/x"),
        ("a//b/./c", "a/b/c"),
        ("report\u{202e}fdp.exe", "reportfdp.exe"),
        ("tab\there\n", "tab_here_"),
        ("trailing. . ", "trailing"),
        ("...", "file"),
        ("con", "_con"),
        ("a/NUL.txt", "a/_NUL.txt"),
        ("com1.tar.gz", "_com1.tar.gz"),
        ("console.txt", "console.txt"),
        ("in\u{ad}voice\u{3164}.pdf", "invoice.pdf"),
        ("", "file"),
        ("a\u{2028}b.txt", "a_b.txt"),
        ("a\u{e0041}b.txt", "ab.txt"),
    ] {
        assert_eq!(one(name), shown, "{name:?}");
    }
    let long = one(&format!("{}ü.txt", "x".repeat(239)));
    assert!(long.len() <= 240 && long.is_char_boundary(long.len()));
}

/// Git starts the programs in `.git/hooks`, and Windows opens a device for `COM¹`. A name that is any of these for some
/// disk gets a sign in front of it.
#[test]
fn a_saved_name_is_nothing_that_a_program_looks_for() {
    for (name, shown) in [
        (".git/hooks/pre-commit", "_.git/hooks/pre-commit"),
        (".GIT/config", "_.GIT/config"),
        ("git~1/config", "_git~1/config"),
        (".g\u{200d}it/config", "_.git/config"),
        (".azlin/x", "_.azlin/x"),
        ("CONIN$", "_CONIN$"),
        ("conout$.txt", "_conout$.txt"),
        ("COM¹", "_COM¹"),
        (".gitignore", ".gitignore"),
        ("a.git/x", "a.git/x"),
    ] {
        let saved = one(name);
        assert_eq!(saved, shown, "{name:?}");
        assert!(saved.split('/').all(is_ordinary), "{saved:?}");
    }
}

#[test]
fn two_files_have_two_names() {
    let names = plain(["a.txt", "A.TXT", "a (2).txt", "x/../a.txt", "b/c", "b/c"].into_iter());
    assert_eq!(names, ["a.txt", "A (2).TXT", "a (2) (2).txt", "x/a.txt", "b/c", "b/c (2)"]);
}

/// Ten thousand equal names took a billion tries before the next number was remembered.
#[test]
fn many_equal_names_are_no_work() {
    let names = plain(std::iter::repeat_n("a", 10_000));
    assert_eq!((names[1].as_str(), names[9_999].as_str()), ("a (2)", "a (10000)"));
}
