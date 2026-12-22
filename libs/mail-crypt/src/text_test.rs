use super::*;

#[test]
fn every_line_end_becomes_cr_lf_once() {
    assert_eq!(crlf(b"a\nb\r\nc\r\rd\n\n"), b"a\r\nb\r\nc\r\rd\r\n\r\n");
    assert_eq!(crlf(&crlf(b"a\nb\r\n")), crlf(b"a\nb\r\n"));
    assert_eq!(crlf(b""), b"");
}

#[test]
fn the_lines_cover_the_text() {
    let text = b"one\r\ntwo\n\nlast";
    let lines: Vec<Line<'_>> = Lines::new(text).collect();
    let bytes: Vec<&[u8]> = lines.iter().map(|l| l.bytes).collect();
    assert_eq!(bytes, [&b"one"[..], b"two", b"", b"last"]);
    assert_eq!(lines.iter().map(|l| l.range.clone()).collect::<Vec<_>>(), [0..5, 5..9, 9..10, 10..14]);
    assert_eq!(Lines::from(text, 99).next(), None);
}

#[test]
fn a_shown_name_has_no_control_and_no_direction_characters() {
    assert_eq!(shown("Ada\u{202e}\r\n\u{0} L", 80), "Ada L");
    assert_eq!(shown("abcdef", 3), "abc");
}
