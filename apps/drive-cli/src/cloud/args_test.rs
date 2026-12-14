use super::*;

/// Every drive is encrypted as it is made: a plaintext one is refused with why.
#[test]
fn a_signup_makes_an_encrypted_drive_and_refuses_a_plaintext_one() {
    assert!(Args::parse(&argv("signup --name Photos")).is_ok());
    let refused = Args::parse(&argv("signup --plaintext --name Old"))
        .err()
        .expect("no plaintext drive");
    assert!(refused.contains("encrypted"), "{refused}");
}

/// "We always encrypt and compress": the command line's default build makes, opens and
/// writes encrypted drives.
#[test]
fn a_default_build_of_azcloud_speaks_encrypted_drives() {
    assert!(
        cfg!(feature = "encryption"),
        "azcloud's default features take `encryption`"
    );
}

fn argv(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

#[test]
fn flags_go_anywhere_in_both_forms_and_an_unknown_one_is_refused() {
    let a = Args::parse(&argv(
        "--json up ./notes.txt --key=azlin/notes --key other --dry-run",
    ))
    .unwrap();
    assert_eq!(a.positional, vec!["up", "./notes.txt"]);
    assert_eq!(a.value("--key"), Some("other"), "the last one counts");
    assert!(a.on("--json") && a.on("--dry-run"));
    assert!(Args::parse(&argv("ls --bogus")).is_err());
    assert!(
        Args::parse(&argv("up --key")).is_err(),
        "a value is missing"
    );
    assert!(Args::parse(&argv("ls --json=1")).is_err());
    let b = Args::parse(&argv("join - -- --not-a-flag")).unwrap();
    assert_eq!(b.positional, vec!["join", "-", "--not-a-flag"]);
}

#[test]
fn the_endpoint_flags_reach_the_settings_layer() {
    let a = Args::parse(&argv(
        "--token-url http://t:1 --profile trial --relay off --transport https config",
    ))
    .unwrap();
    let f = a.flags();
    assert_eq!(f.endpoints.token.as_deref(), Some("http://t:1"));
    assert_eq!(f.endpoints.profile.as_deref(), Some("trial"));
    assert_eq!(f.endpoints.relay.as_deref(), Some("off"));
    assert_eq!(f.transport.as_deref(), Some("https"));
}
