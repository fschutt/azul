use std::io::{BufReader, Cursor};

use super::*;

fn lines_of(bytes: &[u8]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    read_lines(Cursor::new(bytes.to_vec()), |l, cut| {
        out.push((l, cut));
        true
    })
    .unwrap();
    out
}

#[test]
fn lines_are_split_at_line_breaks_with_or_without_a_carriage_return() {
    let got = lines_of(b"one\ntwo\r\n\nthree");
    let texts: Vec<&str> = got.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, ["one", "two", "", "three"]);
    assert!(got.iter().all(|(_, cut)| *cut == 0));
}

#[test]
fn no_bytes_are_no_lines_and_a_final_break_adds_none() {
    assert!(lines_of(b"").is_empty());
    assert_eq!(lines_of(b"a\n").len(), 1);
}

#[test]
fn invalid_utf8_is_replaced_not_refused() {
    let got = lines_of(b"ok \xff\xfe end\n");
    assert_eq!(got[0].0, "ok \u{fffd}\u{fffd} end");
}

#[test]
fn a_line_over_the_cap_is_cut_and_the_cut_is_counted() {
    let mut bytes = vec![b'x'; MAX_LINE_BYTES + 1000];
    bytes.push(b'\n');
    bytes.extend_from_slice(b"after\n");
    let got = lines_of(&bytes);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].0.len(), MAX_LINE_BYTES);
    assert_eq!(got[0].1, 1000);
    assert_eq!(got[1], ("after".to_string(), 0));
}

#[test]
fn a_stream_of_bytes_with_no_break_ends_as_one_cut_line() {
    let bytes = vec![b'y'; MAX_LINE_BYTES * 3];
    let got = lines_of(&bytes);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1, MAX_LINE_BYTES * 2);
}

#[test]
fn a_small_buffer_gives_the_same_lines() {
    let text = b"alpha\nbeta gamma\n\ndelta";
    let mut out = Vec::new();
    read_lines(BufReader::with_capacity(3, Cursor::new(text.to_vec())), |l, _| {
        out.push(l);
        true
    })
    .unwrap();
    assert_eq!(out, ["alpha", "beta gamma", "", "delta"]);
}

#[test]
fn the_reader_stops_when_the_caller_says_so() {
    let mut seen = 0;
    read_lines(Cursor::new(b"1\n2\n3\n4\n".to_vec()), |_, _| {
        seen += 1;
        seen < 2
    })
    .unwrap();
    assert_eq!(seen, 2);
}
