use super::plain;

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
    ] {
        assert_eq!(one(name), shown, "{name:?}");
    }
    let long = one(&format!("{}ü.txt", "x".repeat(239)));
    assert!(long.len() <= 240 && long.is_char_boundary(long.len()));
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
