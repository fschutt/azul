use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn a_flag_is_taken_out_of_the_arguments_and_answered_once() {
    let mut args = words("--name mac --json extra");
    assert!(take_flag(&mut args, "--json"));
    assert!(!take_flag(&mut args, "--json"));
    assert_eq!(args, words("--name mac extra"));
}

#[test]
fn a_flag_that_stands_twice_is_taken_out_twice() {
    let mut args = words("--json a --json");
    assert!(take_flag(&mut args, "--json"));
    assert_eq!(args, words("a"));
}

#[test]
fn a_flag_takes_the_next_word_and_a_missing_word_names_the_flag() {
    let args = words("--ref main --json --node");
    let mut cursor = Cursor::new(&args);
    assert_eq!(cursor.next().map(String::as_str), Some("--ref"));
    assert_eq!(cursor.value("--ref").unwrap(), "main");
    assert_eq!(cursor.next().map(String::as_str), Some("--json"));
    assert_eq!(cursor.next().map(String::as_str), Some("--node"));
    assert_eq!(cursor.value("--node").unwrap_err(), "--node needs a value");
    assert_eq!(cursor.next(), None);
}
