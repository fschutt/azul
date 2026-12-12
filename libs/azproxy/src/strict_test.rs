use super::*;

const HEADER: &str = "azproxy-test 1";

#[test]
fn lines_are_read_in_order_and_the_end_is_checked() {
    let mut lines = Lines::new("a test file", "azproxy-test 1\nname hello\nport 80\n", HEADER).unwrap();
    assert_eq!(lines.line("name").unwrap(), "hello");
    assert_eq!(lines.line("port").unwrap(), "80");
    assert!(lines.end().is_ok());
}

#[test]
fn a_header_of_another_version_or_kind_is_refused_with_its_own_code() {
    assert_eq!(Lines::new("f", "azproxy-test 2\n", HEADER).err().unwrap().code, "file-version");
    assert_eq!(Lines::new("f", "something else\n", HEADER).err().unwrap().code, "file-kind");
    assert_eq!(Lines::new("f", "", HEADER).err().unwrap().code, "file-kind");
}

#[test]
fn a_line_out_of_order_missing_or_unknown_is_refused() {
    let mut lines = Lines::new("f", "azproxy-test 1\nport 80\n", HEADER).unwrap();
    assert_eq!(lines.line("name").unwrap_err().code, "file-line");
    let mut lines = Lines::new("f", "azproxy-test 1\n", HEADER).unwrap();
    assert_eq!(lines.line("name").unwrap_err().code, "file-line");
    let mut lines = Lines::new("f", "azproxy-test 1\nname x\nextra y\n", HEADER).unwrap();
    lines.line("name").unwrap();
    assert_eq!(lines.end().unwrap_err().code, "file-line");
}

#[test]
fn an_empty_value_and_a_control_character_are_refused() {
    let mut lines = Lines::new("f", "azproxy-test 1\nname \n", HEADER).unwrap();
    assert_eq!(lines.line("name").unwrap_err().code, "file-line");
    let mut lines = Lines::new("f", "azproxy-test 1\nname a\tb\n", HEADER).unwrap();
    assert_eq!(lines.line("name").unwrap_err().code, "file-line");
}

#[test]
fn an_optional_line_is_taken_when_it_is_there_and_left_when_it_is_not() {
    let mut lines = Lines::new("f", "azproxy-test 1\nname x\nextra y\n", HEADER).unwrap();
    lines.line("name").unwrap();
    assert_eq!(lines.optional("other").unwrap(), None);
    assert_eq!(lines.optional("extra").unwrap(), Some("y"));
    assert!(lines.end().is_ok());
    let mut lines = Lines::new("f", "azproxy-test 1\nname x\n", HEADER).unwrap();
    lines.line("name").unwrap();
    assert_eq!(lines.optional("extra").unwrap(), None);
    assert!(lines.end().is_ok());
}

#[test]
fn a_file_over_the_cap_is_refused() {
    let big = format!("azproxy-test 1\nname {}\n", "x".repeat(MAX_BYTES));
    assert_eq!(Lines::new("f", &big, HEADER).err().unwrap().code, "file-too-big");
}
