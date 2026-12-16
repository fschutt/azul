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
    for word in ["azci join", "azci node requests", "azci node accept", "azci run --node", "azci mesh set disk-max", "azci mesh serve", "azci network create", "azci install", "azci remove --service", "azci set port"] {
        assert!(HELP.contains(word), "{word}");
    }
}

fn store(name: &str) -> Store {
    Store { root: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-cli-test-{name}-{}", std::process::id())) }
}

#[test]
fn a_port_is_a_whole_number_from_1024_to_65535() {
    assert_eq!(port_in_range("7477"), Ok(7477));
    assert_eq!(port_in_range("1024"), Ok(1024));
    assert_eq!(port_in_range("65535"), Ok(65535));
    for bad in ["", "80", "1023", "65536", "x", "-1", "7477 ", "0x1d35"] {
        assert!(port_in_range(bad).is_err(), "{bad:?}");
    }
    assert!(port_in_range("80").unwrap_err().contains("from 1024 to 65535"));
    let mut args = words("--port 4000 rest");
    assert_eq!(take_port(&mut args).unwrap(), Some(4000));
    assert_eq!(args, words("rest"));
    assert!(take_port(&mut words("--port 80")).is_err());
    assert_eq!(take_port(&mut words("rest")).unwrap(), None);
}

#[test]
fn the_hidden_word_takes_a_port_only_and_a_network_has_one_verb() {
    let store = store("words");
    let why = command(&store, "__serve", &words("--wat")).unwrap_err();
    assert!(why.contains("takes --port N only"), "{why}");
    let why = command(&store, "network", &words("remove")).unwrap_err();
    assert!(why.contains("usage: azci network create") && why.contains("no `network remove`"), "{why}");
    let why = command(&store, "network", &words("create extra")).unwrap_err();
    assert!(why.contains("usage: azci network create"), "{why}");
    // asked for JSON, a refusal is one line of JSON and exit code 1
    assert_eq!(command(&store, "network", &words("create extra --json")), Ok(1));
}

#[test]
fn set_port_refuses_a_port_of_the_system_and_says_the_usage_for_an_unknown_key() {
    let store = store("set");
    let why = command(&store, "set", &words("port 80")).unwrap_err();
    assert!(why.contains("not a port"), "{why}");
    let why = command(&store, "set", &words("colour red")).unwrap_err();
    assert!(why.contains("azci set port"), "{why}");
}
