use super::*;

fn request(id: &str, name: &str, code: &str, expires_at: u64) -> JoinRequest {
    JoinRequest {
        id: id.to_string(),
        name: name.to_string(),
        code: code.to_string(),
        fingerprint: "7f3a 91bc".to_string(),
        from: "192.0.2.77".to_string(),
        os: "Linux".to_string(),
        arch: "x86-64".to_string(),
        can_accept: true,
        asked: false,
        asked_at: 100,
        expires_at,
    }
}

fn machine(name: &str) -> Machine {
    Machine { kind: MachineKind::Ssh, id: name.to_string(), name: name.to_string(), login: "root@192.0.2.55".to_string(), os: "Linux".to_string(), arch: "x86-64".to_string(), version: None, update: UpdateState::Unknown, state: MachineState::Idle }
}

// ---- text of a machine that is not ours ----

#[test]
fn text_of_a_machine_loses_control_characters_and_new_lines() {
    assert_eq!(clean_text("studio\nlaptop", 40), "studio laptop");
    assert_eq!(clean_text("a\u{0}b\u{7}c", 40), "abc");
    assert_eq!(clean_text("  many   spaces\t\there  ", 40), "many spaces here");
    assert_eq!(clean_text("line1\r\nline2\u{2028}line3", 40), "line1 line2 line3");
    assert_eq!(clean_text("", 40), "");
}

#[test]
fn text_of_a_machine_loses_the_characters_that_turn_text_around() {
    assert_eq!(clean_text("box\u{202e}1", 40), "box1");
    assert_eq!(clean_text("a\u{200b}b\u{2066}c\u{feff}d\u{200f}e", 40), "abcde");
    assert_eq!(clean_text("Zoë", 40), "Zoë", "a letter with an accent stays");
}

#[test]
fn text_of_a_machine_is_cut_and_says_so() {
    let long = "x".repeat(100);
    let cut = clean_text(&long, 10);
    assert_eq!(cut.chars().count(), 10);
    assert!(cut.ends_with('…'));
    assert_eq!(clean_text(&"é".repeat(NAME_CHARS + 1), NAME_CHARS).chars().count(), NAME_CHARS);
    assert_eq!(clean_text("exactly ten", 11), "exactly ten");
}

#[test]
fn a_code_shows_letters_digits_spaces_and_dashes_only() {
    assert_eq!(clean_code("481 927"), "481 927");
    assert_eq!(clean_code(" 48-19\n27;rm -rf / "), "48-1927rm -rf");
    assert_eq!(clean_code(&"9".repeat(80)).chars().count(), CODE_CHARS);
    assert_eq!(code_digits("481 927"), "481927");
    assert_eq!(code_digits("7f-3a"), "7f3a");
}

#[test]
fn codes_are_the_same_when_only_spaces_dashes_and_case_differ() {
    assert!(same_code("481 927", "481927"));
    assert!(same_code("7F3A", "7f-3a"));
    assert!(!same_code("481 927", "481 928"));
    assert!(!same_code("", ""), "an empty code is no code");
    assert!(!same_code("", "481"));
}

#[test]
fn a_request_is_shown_cleaned_and_only_while_it_is_open() {
    let evil = request("req-1", "box\u{202e}1\nfree money", "48\u{0}1 927", 500);
    let shown = evil.cleaned();
    assert_eq!((shown.name.as_str(), shown.code.as_str(), shown.id.as_str()), ("box1 free money", "481 927", "req-1"));
    assert!(evil.open_at(499) && !evil.open_at(500) && !evil.open_at(501));
    let limits = Limits::default();
    let (list, note) = request_list(&[request("a", "one", "1", 500), request("b", "two", "2", 50), request("c", "three", "3", 600)], 100, &limits);
    assert_eq!(list.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["a", "c"]);
    assert!(note.is_none());
}

#[test]
fn the_lists_are_cut_at_their_caps_and_say_so() {
    let limits = Limits { machines: 2, join_requests: 2, ..Limits::default() };
    let (machines, note) = machine_list(vec![machine("a"), machine("b"), machine("c")], &limits);
    assert_eq!(machines.len(), 2);
    let note = note.expect("a note");
    assert_eq!((note.key.as_str(), note.get("max")), ("azworkspace-mesh-limit", Some("2")));
    let (requests, note) = request_list(&[request("a", "a", "1", 500), request("b", "b", "2", 500), request("c", "c", "3", 500)], 100, &limits);
    assert_eq!(requests.len(), 2);
    assert!(note.is_some());
    let (all, none) = machine_list(vec![machine("a")], &limits);
    assert_eq!((all.len(), none), (1, None));
}

#[test]
fn the_names_of_machines_are_cleaned_in_the_list() {
    let limits = Limits::default();
    let (machines, _) = machine_list(vec![machine("box\u{202e}1\n")], &limits);
    assert_eq!(machines[0].name, "box1");
}

#[test]
fn the_lines_for_a_terminal_name_the_request_and_never_the_code() {
    let r = request("studio-laptop", "studio-laptop", "481 927", 500);
    assert_eq!(r.accept_command(), "azci accept studio-laptop");
    assert_eq!(r.refuse_command(), "azci refuse studio-laptop");
    assert_eq!(r.ask_command(), "azci node ask studio-laptop", "passing on has no top-level word yet");
    assert_eq!(requests_command(), "azci requests");
    for line in [r.accept_command(), r.refuse_command(), r.ask_command()] {
        assert!(!line.contains("481") && !line.contains("7f3a"), "{line}");
    }
    let odd = request("a;rm -rf /", "x", "1", 500);
    assert_eq!(odd.accept_command(), "azci accept 'a;rm -rf /'");
}

#[test]
fn what_a_request_says_of_the_machine_is_cleaned_too() {
    let mut r = request("r", "x", "1", 500);
    r.os = "Li\u{202e}nux\n".to_string();
    r.arch = "x86\u{0}-64".to_string();
    r.can_accept = false;
    let shown = r.cleaned();
    assert_eq!((shown.os.as_str(), shown.arch.as_str(), shown.can_accept, shown.asked), ("Linux", "x86-64", false, false));
}

// ---- when a request is worth a notification ----

fn due(requests: &[JoinRequest], notified: &[&str], now: u64, enabled: bool) -> Vec<String> {
    let notified: BTreeSet<String> = notified.iter().map(ToString::to_string).collect();
    notify_due(requests, &notified, now, enabled, &Limits::default()).into_iter().map(|n| n.id).collect()
}

#[test]
fn a_new_open_request_is_due_once() {
    let requests = [request("a", "studio-laptop", "1", 500)];
    assert_eq!(due(&requests, &[], 100, true), vec!["a".to_string()]);
    assert!(due(&requests, &["a"], 100, true).is_empty(), "the same request is not announced twice");
}

#[test]
fn nothing_is_due_for_a_request_that_ended_or_when_the_setting_is_off() {
    let requests = [request("a", "one", "1", 500), request("b", "two", "2", 100)];
    assert_eq!(due(&requests, &[], 100, true), vec!["a".to_string()], "b ended");
    assert!(due(&requests, &[], 100, false).is_empty());
    assert!(due(&requests, &[], 600, true).is_empty());
}

#[test]
fn the_order_is_the_order_the_requests_came_in_and_a_repeated_id_counts_once() {
    let requests = [request("b", "two", "2", 500), request("a", "one", "1", 500), request("b", "two again", "2", 500)];
    assert_eq!(due(&requests, &[], 100, true), vec!["b".to_string(), "a".to_string()]);
}

#[test]
fn a_flood_of_requests_makes_a_few_notifications() {
    let limits = Limits { join_requests: 3, ..Limits::default() };
    let requests: Vec<JoinRequest> = (0..10).map(|n| request(&format!("r{n}"), "x", "1", 500)).collect();
    assert_eq!(notify_due(&requests, &BTreeSet::new(), 100, true, &limits).len(), 3);
}

#[test]
fn the_text_of_a_notification_is_the_name_of_the_machine_and_nothing_else() {
    let requests = [request("req-1", "stu\u{202e}dio\nlaptop with a very long name that goes on and on and on", "481 927", 500)];
    let notices = notify_due(&requests, &BTreeSet::new(), 100, true, &Limits::default());
    assert_eq!(notices.len(), 1);
    let notice = &notices[0];
    assert_eq!(notice.id, "req-1", "the id of the notification is the id of the request, so that a second post replaces the first");
    assert!(notice.name.chars().count() <= NAME_CHARS && !notice.name.contains('\n') && !notice.name.contains('\u{202e}'));
    assert_eq!(notice.title().key, "azworkspace-mesh-notify-title");
    let body = notice.body();
    assert_eq!((body.key.as_str(), body.get("name")), ("azworkspace-mesh-notify-body", Some(notice.name.as_str())));
    let all = format!("{:?}{:?}", notice.title(), body);
    assert!(!all.contains("481") && !all.contains("7f3a") && !all.contains("192.0.2.77"), "no code, no fingerprint, no address: {all}");
}

#[test]
fn the_notified_ids_forget_requests_that_are_gone() {
    let mut notified: BTreeSet<String> = ["a", "b", "c"].iter().map(ToString::to_string).collect();
    prune_notified(&mut notified, &[request("b", "x", "1", 500)]);
    assert_eq!(notified.into_iter().collect::<Vec<_>>(), vec!["b".to_string()]);
}

#[test]
fn a_mesh_error_says_what_happened_and_keeps_a_program_text_for_the_log() {
    assert_eq!(MeshError::Unreachable.words().key, "azworkspace-mesh-unreachable");
    assert_eq!(MeshError::Gone.words().key, "azworkspace-mesh-gone");
    assert_eq!(MeshError::CodeDiffers.words().key, "azworkspace-mesh-code-differs");
    let host_key = MeshError::HostKey { host: "10.0.0.2".to_string(), fingerprint: "SHA256:abc".to_string() }.words();
    assert_eq!((host_key.key.as_str(), host_key.get("host")), ("azworkspace-mesh-host-key-new", Some("10.0.0.2")));
    let not_built = MeshError::NotBuilt("azci accept").words();
    assert_eq!((not_built.key.as_str(), not_built.get("what")), ("azworkspace-mesh-not-built", Some("azci accept")));
    let refused = Words::new("azworkspace-mesh-no-machine").arg("name", "box1");
    assert_eq!(MeshError::Refused(refused.clone()).words(), refused);
    let failed = MeshError::Failed("token=abc at /root".to_string());
    assert_eq!(failed.words().key, "azworkspace-mesh-failed");
    assert!(failed.to_string().contains("token=abc") && !format!("{:?}", failed.words()).contains("token"));
    assert!(!MeshError::Gone.to_string().is_empty());
}
