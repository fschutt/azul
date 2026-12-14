use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn the_exit_code_is_the_jobs() {
    assert_eq!(exit_code("passed", Some(0)), 0);
    assert_eq!(exit_code("failed", Some(3)), 3);
    assert_eq!(exit_code("failed", Some(300)), 255);
    assert_eq!(exit_code("failed", Some(-9)), 1);
    assert_eq!(exit_code("cancelled", None), 1);
    assert_eq!(exit_code("passed", None), 0);
}

#[test]
fn the_flags_before_the_double_dash_are_taken_and_the_command_is_left_alone() {
    let (on, out, rest) = take_run_flags(&words("--on pc --out dist --use rust -- cargo build --on x")).unwrap();
    assert_eq!(on.as_deref(), Some("pc"));
    assert_eq!(out, Some(PathBuf::from("dist")));
    assert_eq!(rest, words("--use rust -- cargo build --on x"));
    assert!(take_run_flags(&words("--on")).is_err());
    assert!(take_run_flags(&words("--on -- ls")).is_err(), "a flag at the double dash has no value");
}

#[test]
fn values_and_flags_come_out_of_the_arguments() {
    let mut args = words("--name mac --json extra");
    assert_eq!(take_value(&mut args, "--name").unwrap().as_deref(), Some("mac"));
    assert!(take_flag(&mut args, "--json"));
    assert!(!take_flag(&mut args, "--json"));
    assert_eq!(args, words("extra"));
    assert!(take_value(&mut words("--name"), "--name").is_err());
    assert_eq!(take_value(&mut words("x"), "--name").unwrap(), None);
}

#[test]
fn the_help_names_the_words_of_the_first_tip() {
    for word in ["azci join", "azci node requests", "azci node accept", "azci mesh run", "azci mesh set disk-max", "azci mesh serve"] {
        assert!(HELP.contains(word), "{word}");
    }
}
