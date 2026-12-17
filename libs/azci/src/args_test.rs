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
