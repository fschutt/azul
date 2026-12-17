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
    assert!(why.contains("usage: azci network remove MACHINE"), "{why}");
    let why = command(&store, "network", &words("wat")).unwrap_err();
    assert!(why.contains("azci network create NAME") && why.contains("not `network wat`"), "{why}");
    let why = command(&store, "network", &words("create a b")).unwrap_err();
    assert!(why.contains("usage: azci network create"), "{why}");
    // asked for JSON, a refusal is one line of JSON and exit code 1
    assert_eq!(command(&store, "network", &words("create a b --json")), Ok(1));
}

#[test]
fn set_port_refuses_a_port_of_the_system_and_says_the_usage_for_an_unknown_key() {
    let store = store("set");
    let why = command(&store, "set", &words("port 80")).unwrap_err();
    assert!(why.contains("not a port"), "{why}");
    let why = command(&store, "set", &words("colour red")).unwrap_err();
    assert!(why.contains("usage: azci set KEY VALUE") && why.contains("`azci set --help`"), "{why}");
    let help = crate::help::text_of("set");
    assert!(help.contains("azci set port") && help.contains("azci set disk-max"), "{help}");
}

#[test]
fn a_machine_of_a_view_shows_what_it_answered_about_the_device() {
    let yes = json!({"kvm": true, "kvm_why": "/dev/kvm opens"});
    let vps = json!({"kvm": false, "kvm_why": "there is no /dev/kvm on this machine"});
    let older = json!({"name": "old"});
    assert_eq!(kvm_word(&yes), "kvm yes");
    assert_eq!(kvm_word(&vps), "kvm no (there is no /dev/kvm on this machine)");
    assert!(kvm_word(&older).starts_with("kvm unknown"), "{}", kvm_word(&older));
    assert!(kvm_word(&json!({"kvm": false})).contains("it gave no reason"));
}
