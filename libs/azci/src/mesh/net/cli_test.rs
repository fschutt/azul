use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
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
    for word in ["azci join", "azci node requests", "azci node accept", "azci run --node", "azci mesh set disk-max", "azci mesh serve"] {
        assert!(HELP.contains(word), "{word}");
    }
}
