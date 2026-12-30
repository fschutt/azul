use super::*;

/// What curl reads between the quotes of a value (`man curl`, `--config`).
fn unquoted(value: &str) -> String {
    let mut letters = value.strip_prefix('"').unwrap().chars();
    let mut text = String::new();
    loop {
        match letters.next().expect("the quote at the end") {
            '"' => return letters.next().map_or(text, |more| panic!("{more:?} behind the value")),
            '\\' => text.push(match letters.next().unwrap() {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                letter => letter,
            }),
            letter => text.push(letter),
        }
    }
}

#[test]
fn a_value_stays_one_value() {
    for hostile in ["plain", "a\"\nurl = \"http://elsewhere.example", "\\", "\\\"", "$(id) `id` 'x'", "tab\tand\r\nlines", ""] {
        let quoted = quoted(hostile);
        assert_eq!(unquoted(&quoted), hostile);
        assert_eq!(quoted.lines().count(), 1, "{hostile:?}");
    }
}

#[test]
fn the_number_is_the_last_line() {
    assert_eq!(split(b"{\n}\n200"), Ok((200, &b"{\n}"[..])));
    assert_eq!(split(b"\n404"), Ok((404, &b""[..])));
    assert!(split(b"no line").is_err() && split(b"a\nb").is_err());
    let lines = config(&[("url", "https://example.org")]);
    assert_eq!(std::str::from_utf8(&lines).unwrap(), "url = \"https://example.org\"\nwrite-out = \"\\n%{http_code}\"\n");
}
