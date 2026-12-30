use super::*;

static FLAGS: [Flag; 3] = [
    Flag { name: "key", value: Some("FILE"), help: "a key file" },
    Flag { name: "limit", value: Some("NAME=VALUE"), help: "a cap" },
    Flag { name: "once", value: None, help: "one time" },
];

static COMMAND: Command = Command { name: "demo", summary: "s", usage: "demo [PLACE]", details: "d", flags: &FLAGS, positionals: 1, examples: &[] };

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_string()).collect()
}

#[test]
fn flags_with_and_without_values_and_the_positional_word() {
    let parsed = parse(&COMMAND, &words(&["place.txt", "--key", "k.pem", "--once", "--limit=a=1", "--limit", "b=2"])).unwrap();
    assert_eq!(parsed.positionals, ["place.txt"]);
    assert_eq!(parsed.value("key"), Some("k.pem"));
    assert!(parsed.has("once") && !parsed.has("limit-none"));
    assert_eq!(parsed.values("limit"), ["a=1", "b=2"]);
    assert_eq!(parsed.value("limit"), Some("b=2"));
    assert_eq!(parsed.value("once"), None);
}

#[test]
fn a_lone_dash_is_a_word() {
    let parsed = parse(&COMMAND, &words(&["-"])).unwrap();
    assert_eq!(parsed.positionals, ["-"]);
}

#[test]
fn a_value_may_start_with_a_dash() {
    let parsed = parse(&COMMAND, &words(&["--key", "-weird"])).unwrap();
    assert_eq!(parsed.value("key"), Some("-weird"));
}

#[test]
fn every_misuse_is_a_usage_failure_that_names_the_help() {
    for bad in [&["--nope"][..], &["--key"], &["--once=1"], &["-k"], &["a", "b"]] {
        let error = parse(&COMMAND, &words(bad)).unwrap_err();
        assert_eq!(error.exit, 64, "{bad:?}");
        assert!(error.message.starts_with("demo: "), "{}", error.message);
    }
    assert!(parse(&COMMAND, &words(&["--nope"])).unwrap_err().message.contains("azproxy help demo"));
}

#[test]
fn the_number_and_the_size_of_the_arguments_are_capped() {
    let many: Vec<String> = (0..MAX_ARGS + 1).map(|_| "--once".to_string()).collect();
    assert_eq!(parse(&COMMAND, &many).unwrap_err().exit, 64);
    let long = vec!["x".repeat(MAX_ARG_BYTES + 1)];
    assert_eq!(parse(&COMMAND, &long).unwrap_err().exit, 64);
}

#[test]
fn flags_are_written_as_a_shell_takes_them() {
    let parsed = parse(&COMMAND, &words(&["--once", "--key", "/srv/state one's"])).unwrap();
    assert_eq!(parsed.flags_text(), r" --once --key '/srv/state one'\''s'");
    assert_eq!(parse(&COMMAND, &words(&["--key", "./state"])).unwrap().flags_text(), " --key ./state");
}
