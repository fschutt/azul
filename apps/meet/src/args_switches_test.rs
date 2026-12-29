//! The switch table as a whole: this replaces the test of the same name without the tone pair
//! (`every_azmeet_variable_has_a_switch_that_wins_over_it`), which gave every switch there was and
//! so could not know `--tone-hz` and `--tone-pulse`.

use super::*;

/// Every `AZMEET_*` variable a script set is a switch now: the E2E starts Ben with
/// `--worker <url> --join <link> --waiting-room --relay <url> --relay-only --test-tone
/// --test-pattern --panel statistics`.
#[test]
fn every_azmeet_variable_has_a_switch_that_wins_over_it_with_the_tone_pair() {
    let args = parse([
        "--worker",
        "http://127.0.0.1:8790",
        "--join=azlin://meet/abc",
        "--waiting-room",
        "--relay",
        "http://127.0.0.1:3340",
        "--relay-only",
        "--test-tone",
        "--tone-hz",
        "523",
        "--tone-pulse",
        "--test-pattern",
        "--no-echo-cancel",
        "--video-codec=JPEG",
        "--mesh-cap",
        "2",
        "--uplink-kbps=1000",
        "--no-forward",
        "--on-battery",
        "--layout",
        "Speaker",
        "--stage",
        "Ben",
        "--panel=statistics",
        "--autocreate",
        "--open",
        "azlin://meet/def#secret",
        "--chat-room",
        "--starts-at=2026-10-09T14:00:00Z",
        "--ends-at",
        "2026-10-09T15:00:00Z",
        "--identity-file",
        "/tmp/ada.identity.json",
    ])
    .expect("valid");
    let given: Vec<&str> = args.switches.keys().copied().collect();
    let every: Vec<&str> = {
        let mut vars: Vec<&str> = SWITCHES.iter().map(|s| s.var).collect();
        vars.sort_unstable();
        vars
    };
    assert_eq!(given, every, "one switch per variable, all given here");
    let none = |_: &str| None;
    assert_eq!(args.setting_with("AZMEET_WORKER", none).as_deref(), Some("http://127.0.0.1:8790"));
    assert_eq!(args.setting_with("AZMEET_JOIN", none).as_deref(), Some("azlin://meet/abc"));
    assert_eq!(args.setting_with("AZMEET_RELAY", none).as_deref(), Some("http://127.0.0.1:3340"));
    assert_eq!(args.setting_with("AZMEET_RELAY_ONLY", none).as_deref(), Some("1"));
    assert_eq!(args.setting_with("AZMEET_ECHO_CANCEL", none).as_deref(), Some("0"));
    assert_eq!(args.setting_with("AZMEET_VIDEO_CODEC", none).as_deref(), Some("jpeg"));
    assert_eq!(args.setting_with("AZMEET_MESH_CAP", none).as_deref(), Some("2"));
    assert_eq!(args.setting_with("AZMEET_LAYOUT", none).as_deref(), Some("speaker"));
    assert_eq!(args.setting_with("AZMEET_PANEL", none).as_deref(), Some("statistics"));
    assert_eq!(args.setting_with("AZMEET_TONE_HZ", none).as_deref(), Some("523"));
    assert_eq!(args.setting_with("AZMEET_TONE_PULSE", none).as_deref(), Some("1"));
    assert_eq!(
        args.setting_with("AZMEET_OPEN", none).as_deref(),
        Some("azlin://meet/def#secret")
    );
    assert_eq!(args.setting_with("AZMEET_CHAT_ROOM", none).as_deref(), Some("1"));
    assert_eq!(
        args.setting_with("AZMEET_STARTS_AT", none).as_deref(),
        Some("2026-10-09T14:00:00Z")
    );
    assert_eq!(
        args.setting_with("AZMEET_ENDS_AT", none).as_deref(),
        Some("2026-10-09T15:00:00Z")
    );
    assert_eq!(
        args.setting_with("AZMEET_IDENTITY_FILE", none).as_deref(),
        Some("/tmp/ada.identity.json")
    );
    // A switch wins over its variable.
    let env = |_: &str| Some(String::from("off"));
    assert_eq!(args.setting_with("AZMEET_RELAY", env).as_deref(), Some("http://127.0.0.1:3340"));
    assert_eq!(args.switch("AZMEET_WORKER"), Some("http://127.0.0.1:8790"));
    for switch in SWITCHES {
        assert!(usage().contains(switch.flag), "--help lists {}", switch.flag);
        assert_eq!(
            usage().contains(switch.var),
            !TYPED_ONLY.contains(&switch.var),
            "--help names the variable of a switch that has one: {}",
            switch.var
        );
    }
}

/// A variable that stands in a shell profile does not move the device's private key into a file: only the typed switch does.
#[test]
fn the_key_file_is_typed_and_never_taken_from_the_environment() {
    let asked = std::cell::RefCell::new(Vec::new());
    let env = |name: &str| {
        asked.borrow_mut().push(name.to_string());
        Some(String::from("/tmp/somebody.identity.json"))
    };
    let plain = parse(Vec::<String>::new()).expect("valid");
    assert_eq!(plain.setting_with("AZMEET_IDENTITY_FILE", env), None);
    assert!(asked.borrow().is_empty(), "read: {:?}", asked.borrow());
    let typed = parse(["--identity-file", "/tmp/ada.identity.json"]).expect("valid");
    assert_eq!(typed.setting_with("AZMEET_IDENTITY_FILE", env).as_deref(), Some("/tmp/ada.identity.json"));
    for var in TYPED_ONLY {
        assert!(SWITCHES.iter().any(|switch| switch.var == *var), "{var} is no switch");
    }
}

#[test]
fn the_tone_switches_take_a_pitch_and_a_pulse_and_say_what_is_wrong() {
    let args = parse(["--test-tone", "--tone-hz=660", "--tone-pulse"]).expect("valid");
    assert_eq!(args.switch("AZMEET_TONE_HZ"), Some("660"));
    assert_eq!(args.switch("AZMEET_TONE_PULSE"), Some("1"));
    assert!(parse(["--tone-hz", "high"]).unwrap_err().contains("--tone-hz"));
    assert!(parse(["--tone-hz"]).unwrap_err().contains("--tone-hz"));
    assert!(parse(["--tone-pulse=yes"]).unwrap_err().contains("takes no value"));
    assert!(usage().contains("--tone-hz") && usage().contains("AZMEET_TONE_PULSE"));
}
