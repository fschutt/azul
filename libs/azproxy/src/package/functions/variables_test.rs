use super::*;

/// A section of the kind 0. The lengths of these tests fit into one byte each, or are written with two.
fn section(name: &str, text: &str) -> Vec<u8> {
    let body: Vec<u8> = [&[u8::try_from(name.len()).unwrap()], name.as_bytes(), text.as_bytes()].concat();
    let size = u16::try_from(body.len()).unwrap();
    let low = u8::try_from(size & 0x7f).unwrap() | 0x80;
    [&[0, low, u8::try_from(size >> 7).unwrap()], body.as_slice()].concat()
}

/// A program without code that asks for these variables.
pub(crate) fn program(names: &[&str]) -> Vec<u8> {
    let text: String = names.iter().map(|name| format!("{name}\n")).collect();
    [HEAD, &section("producers", "PAY_OTHER\n"), &section(SECTION, &text)].concat()
}

fn list(names: &BTreeSet<String>) -> Vec<&str> {
    names.iter().map(String::as_str).collect()
}

#[test]
fn the_names_of_the_section_are_read_and_no_other_text_of_the_file() {
    assert_eq!(list(&asked_for(&program(&["PAY_KEY", "MAIL_FROM", "PAY_KEY"]))), ["MAIL_FROM", "PAY_KEY"]);
    // More than 127 bytes: the length has two bytes that count.
    let many: Vec<String> = (0..60).map(|at| format!("VARIABLE_{at}")).collect();
    assert_eq!(asked_for(&program(&many.iter().map(String::as_str).collect::<Vec<_>>())).len(), 60);
    assert_eq!(list(&asked_for(&program(&["GOOD", "with space", "\u{1b}[31mred", ""]))), ["GOOD"]);
}

#[test]
fn a_file_that_is_cut_or_that_lies_about_a_length_is_read_as_far_as_it_goes() {
    let whole = program(&["PAY_KEY"]);
    for end in 0..whole.len() {
        assert!(asked_for(&whole[..end]).is_empty(), "{end}");
    }
    let lies: [&[u8]; 4] = [&[0, 0xff, 0xff, 0xff, 0xff, 0x0f], &[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01], &[0, 2, 0x7f, b'a'], &[0, 0]];
    for lie in lies {
        // What stands before the lie counts.
        assert_eq!(list(&asked_for(&[whole.as_slice(), lie].concat())), ["PAY_KEY"], "{lie:?}");
    }
    assert!(asked_for(b"<?php").is_empty());
}
