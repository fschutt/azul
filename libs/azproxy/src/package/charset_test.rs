use super::*;

#[test]
fn the_files_say_how_their_letters_are_written() {
    let site = |files: &[&[u8]]| {
        let mut charsets = Charsets::default();
        for (at, bytes) in files.iter().enumerate() {
            charsets.add(&format!("{at}.php"), bytes);
        }
        charsets
    };
    assert_eq!(site(&[b"plain", "Gr\u{fc}\u{df}e".as_bytes()]).old_set(), None);
    assert_eq!(site(&[b"plain", b"Gr\xfc\xdfe"]).old_set().as_deref(), Some("iso-8859-1"));
    assert_eq!(site(&[b"<META content='text/html; charset=Windows-1251'>\xcf\xf0"]).old_set().as_deref(), Some("windows-1251"));
    assert_eq!(site(&[b"charset=utf-7 \xfc"]).old_set().as_deref(), Some("iso-8859-1"), "a name that PHP does not know");
    let mixed = site(&["\u{fc}".as_bytes(), b"\xfc"]);
    assert!(mixed.is_mixed() && mixed.old_set().is_none() && mixed.first_other.as_deref() == Some("1.php"));
    assert_eq!(site(&[b"\x00\xfc\xff"]).others, 0, "a binary file says nothing");
}
