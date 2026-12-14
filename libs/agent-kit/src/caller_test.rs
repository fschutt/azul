use std::collections::HashMap;

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |name| map.get(name).cloned()
}

fn agent(session: &str) -> Caller {
    Caller::Agent { session: Some(session.to_string()) }
}

const OVERRIDE: &str = "AZCI_AGENT";

#[test]
fn a_shell_with_no_marker_is_a_person() {
    assert_eq!(detect(OVERRIDE, &env(&[])), Caller::Person);
    assert_eq!(detect(OVERRIDE, &env(&[("HOME", "/home/a"), ("TERM", "xterm")])), Caller::Person);
    // a variable that only looks like one is none
    assert_eq!(detect(OVERRIDE, &env(&[("CLAUDE", "1"), ("CLAUDECODE_X", "1")])), Caller::Person);
}

#[test]
fn each_of_the_three_markers_alone_makes_an_agent() {
    for name in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"] {
        assert_eq!(detect(OVERRIDE, &env(&[(name, "1")])), Caller::Agent { session: None }, "{name}");
    }
    assert_eq!(detect(OVERRIDE, &env(&[("CLAUDE_CODE_SESSION_ID", "s-1")])), agent("s-1"));
    // the session id comes with the others
    let all = env(&[("CLAUDECODE", "1"), ("CLAUDE_CODE_ENTRYPOINT", "cli"), ("CLAUDE_CODE_SESSION_ID", "abc")]);
    assert_eq!(detect(OVERRIDE, &all), agent("abc"));
    assert_eq!(detect(OVERRIDE, &all).session(), Some("abc"));
    assert_eq!(Caller::Person.session(), None);
    assert!(agent("x").is_agent() && !Caller::Person.is_agent());
}

#[test]
fn a_session_id_that_is_empty_is_none_and_a_long_one_is_cut() {
    assert_eq!(detect(OVERRIDE, &env(&[("CLAUDECODE", "1"), ("CLAUDE_CODE_SESSION_ID", "  ")])), Caller::Agent { session: None });
    let long = "x".repeat(1000);
    let caller = detect(OVERRIDE, &env(&[("CLAUDE_CODE_SESSION_ID", &long)]));
    assert_eq!(caller.session().map(str::len), Some(LONGEST_SESSION));
}

#[test]
fn the_variable_of_the_program_decides_when_it_is_set_and_only_that_one() {
    assert_eq!(detect(OVERRIDE, &env(&[("CLAUDECODE", "1"), ("AZCI_AGENT", "off")])), Caller::Person);
    assert_eq!(detect(OVERRIDE, &env(&[("CLAUDE_CODE_SESSION_ID", "s"), ("AZCI_AGENT", "0")])), Caller::Person);
    assert_eq!(detect(OVERRIDE, &env(&[("AZCI_AGENT", "on")])), Caller::Agent { session: None });
    // anything else is no decision
    assert_eq!(detect(OVERRIDE, &env(&[("AZCI_AGENT", "maybe")])), Caller::Person);
    assert_eq!(detect(OVERRIDE, &env(&[("AZCI_AGENT", "maybe"), ("CLAUDECODE", "1")])), Caller::Agent { session: None });
    // another program has its own variable: the one of azci says nothing to it
    assert_eq!(detect("AZPROXY_AGENT", &env(&[("CLAUDECODE", "1"), ("AZCI_AGENT", "off")])), Caller::Agent { session: None });
    assert_eq!(detect("AZPROXY_AGENT", &env(&[("CLAUDECODE", "1"), ("AZPROXY_AGENT", "off")])), Caller::Person);
}

#[test]
fn the_caller_of_this_process_is_read_from_its_own_variables() {
    // the process of the test has no variable of this name: nothing decides, and the markers are what the shell of the test has
    let caller = from_env("AZLIN_AGENT_KIT_TEST_NEVER_SET");
    let marked = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID"].iter().any(|name| std::env::var_os(name).is_some());
    assert_eq!(caller.is_agent(), marked);
}
