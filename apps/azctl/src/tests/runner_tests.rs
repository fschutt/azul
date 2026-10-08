//! No azul types here: how the runner turns a subprocess' bytes into lines.

use super::*;

#[test]
fn bytes_become_lines_across_reads() {
    let mut b = LineBuffer::default();
    assert_eq!(b.push(b"one\ntw"), vec!["one".to_string()]);
    assert_eq!(b.push(b"o\r\nthree"), vec!["two".to_string()], "a CR before the LF is dropped");
    assert!(b.push(b"").is_empty());
    assert_eq!(b.finish(), Some("three".to_string()));
    let empty = LineBuffer::default();
    assert_eq!(empty.finish(), None);
    let mut many = LineBuffer::default();
    assert_eq!(
        many.push(b"a\nb\n\nc\n"),
        vec!["a".to_string(), "b".to_string(), String::new(), "c".to_string()]
    );
}

#[test]
fn a_line_with_invalid_utf8_is_kept() {
    let mut b = LineBuffer::default();
    assert_eq!(b.push(b"caf\xc3"), Vec::<String>::new(), "a character split across reads");
    assert_eq!(b.push(b"\xa9 \xff\n"), vec!["caf\u{e9} \u{fffd}".to_string()]);
}

#[test]
fn the_tail_keeps_the_last_lines_and_counts_them_all() {
    let mut t = Tail::new(3);
    for i in 0..5 {
        t.push(i.to_string());
    }
    assert_eq!(t.lines(), vec!["2".to_string(), "3".to_string(), "4".to_string()]);
    assert_eq!(t.total(), 5);
    let mut none = Tail::new(0);
    none.push("x".to_string());
    assert!(none.lines().is_empty());
    assert_eq!(none.total(), 1);
}
