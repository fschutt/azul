use super::*;

fn limits() -> Limits {
    Limits::default()
}

fn answer(lines: &[&str]) -> Port25 {
    let text: String = lines.iter().map(|l| format!("AZ-P25={l}\n")).collect();
    parse_port25(&text, &limits())
}

#[test]
fn the_script_only_connects_and_reads_the_greeting() {
    let script = port25_script(&HOSTS, SMTP_PORT).unwrap();
    assert!(script.contains("/dev/tcp/\"$0\"/25"));
    for host in HOSTS {
        assert!(script.contains(&format!("try '{host}'")), "{host}");
    }
    // nothing is written to the connection: no HELO, no EHLO, no MAIL
    for word in ["HELO", "EHLO", "MAIL FROM", ">&3", "QUIT"] {
        assert!(!script.contains(word), "{word}");
    }
    assert!(script.contains(&format!("timeout {HOST_SECONDS}")) && script.contains(&format!("read -r -t {GREETING_SECONDS}")));
}

#[test]
fn a_name_the_shell_could_read_is_left_out_and_no_name_is_no_script() {
    let script = port25_script(&["a.example", "b c", "d'e", "$(x)", "f;g", ""], 25).unwrap();
    assert!(script.contains("try 'a.example'") && !script.contains("b c") && !script.contains("d'e") && !script.contains("$(x)") && !script.contains("f;g"));
    assert!(port25_script(&["a b"], 25).is_none());
    assert!(port25_script(&[], 25).is_none());
    let many: Vec<String> = (0..20).map(|i| format!("h{i}.example")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(port25_script(&many, 25).unwrap().matches("\ntry '").count(), MAX_HOSTS);
}

#[test]
fn the_answers_are_read_one_per_host() {
    let a = answer(&["a.example=greeted:220", "b.example=refused", "c.example=timeout", "d.example=silent", "e.example=noname", "f.example=error"]);
    assert_eq!(
        a.hosts,
        vec![
            ("a.example".to_string(), HostResult::Greeted(220)),
            ("b.example".to_string(), HostResult::Refused),
            ("c.example".to_string(), HostResult::Timeout),
            ("d.example".to_string(), HostResult::Silent),
            ("e.example".to_string(), HostResult::NoName),
            ("f.example".to_string(), HostResult::Error),
        ]
    );
}

#[test]
fn a_line_that_is_not_understood_is_an_error_or_left_out() {
    let a = answer(&["a.example=greeted:abc", "b.example=greeted:999", "c.example=whatever", "no equals sign", "bad host=refused", "d.example=greeted:554"]);
    assert_eq!(a.hosts.len(), 4, "the line with a bad host and the one with no host are left out");
    assert_eq!(a.hosts[0].1, HostResult::Error);
    assert_eq!(a.hosts[1].1, HostResult::Error);
    assert_eq!(a.hosts[2].1, HostResult::Error);
    assert_eq!(a.hosts[3].1, HostResult::Greeted(554), "a host that speaks, even to refuse, shows the way is open");
}

#[test]
fn one_greeting_is_open_whatever_the_others_said() {
    assert_eq!(answer(&["a=refused", "b=timeout", "c=greeted:220"]).verdict(), Port25Verdict::Open);
}

#[test]
fn two_hosts_that_did_not_greet_are_shut() {
    assert_eq!(answer(&["a=refused", "b=timeout", "c=noname"]).verdict(), Port25Verdict::Shut);
    assert_eq!(answer(&["a=silent", "b=silent"]).verdict(), Port25Verdict::Shut);
}

#[test]
fn too_few_answers_are_unclear_never_shut() {
    assert_eq!(answer(&[]).verdict(), Port25Verdict::Unclear);
    assert_eq!(answer(&["a=noname", "b=noname", "c=noname"]).verdict(), Port25Verdict::Unclear, "no DNS at all is not a closed port");
    assert_eq!(answer(&["a=timeout", "b=noname"]).verdict(), Port25Verdict::Unclear);
    assert_eq!(answer(&["a=error", "b=error"]).verdict(), Port25Verdict::Unclear);
}

#[test]
fn the_words_are_the_same_whatever_the_provider() {
    assert_eq!(answer(&["a=greeted:220"]).words().key, "azworkspace-port25-open");
    assert_eq!(answer(&["a=refused", "b=refused"]).words().key, "azworkspace-port25-shut");
    assert_eq!(answer(&[]).words().key, "azworkspace-port25-unclear");
}

#[test]
fn the_probe_is_not_run_by_itself_until_the_ticket_is_filed() {
    let state = Port25State::new();
    assert!(!state.due(1_000_000));
}

#[test]
fn after_filing_the_probe_is_due_at_once_then_every_four_hours() {
    let mut state = Port25State::new();
    state.filed(1000);
    assert!(state.due(1000), "no probe since filing");
    state.recorded(1000, Port25Verdict::Shut);
    assert!(!state.due(1000 + REPROBE_SECONDS - 1));
    assert!(state.due(1000 + REPROBE_SECONDS));
    // a probe from before the filing does not count as one after it
    let mut older = Port25State::new();
    older.recorded(10, Port25Verdict::Shut);
    older.filed(5000);
    assert!(older.due(5001));
}

#[test]
fn an_open_way_ends_the_probing() {
    let mut state = Port25State::new();
    state.filed(0);
    state.recorded(100, Port25Verdict::Open);
    assert!(state.is_open() && !state.due(100 + 10 * REPROBE_SECONDS));
}

#[test]
fn the_probe_gives_up_after_thirty_days_and_says_so() {
    let mut state = Port25State::new();
    state.filed(0);
    state.recorded(GIVE_UP_SECONDS - 10, Port25Verdict::Shut);
    assert!(!state.gave_up(GIVE_UP_SECONDS - 1));
    assert!(!state.due(GIVE_UP_SECONDS - 10 + REPROBE_SECONDS - 1));
    assert!(state.gave_up(GIVE_UP_SECONDS));
    assert!(!state.due(GIVE_UP_SECONDS * 2));
}

#[test]
fn an_unclear_probe_does_not_replace_a_verdict() {
    let mut state = Port25State::new();
    state.recorded(1, Port25Verdict::Shut);
    state.recorded(2, Port25Verdict::Unclear);
    assert_eq!(state.last, Some((1, Port25Verdict::Shut)));
    let mut fresh = Port25State::new();
    fresh.recorded(3, Port25Verdict::Unclear);
    assert_eq!(fresh.last, Some((3, Port25Verdict::Unclear)));
}

#[test]
fn the_state_file_is_versioned_and_a_damaged_one_starts_again() {
    let mut state = Port25State::new();
    state.filed(7);
    state.recorded(9, Port25Verdict::Shut);
    assert_eq!(Port25State::from_json(&state.to_json()), state);
    for bad in ["", "not json", "{}", "{\"fmt_ver\":99,\"last\":null,\"filed_at\":5}", "[1,2]"] {
        assert_eq!(Port25State::from_json(bad), Port25State::new(), "{bad:?}");
    }
}
