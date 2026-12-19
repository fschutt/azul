use azul_storage::testing::TempDir;

use super::*;
use crate::ssh_agent_proto::Destination;

fn host(blob: &[u8], forwarded: bool) -> Destination {
    Destination::Host { host_key: blob.to_vec(), user: "root".into(), forwarded }
}

#[test]
fn the_policy_matrix() {
    let a = host(b"host-a", false);
    let b = host(b"host-b", false);
    let fp_a = destination_key(&a);
    let none = Grants::default();
    let open = KeyPolicy::default();
    // no rules: everything is asked
    assert_eq!(decide(&open, "K", &a, &none, 0), Verdict::Ask);
    assert_eq!(decide(&open, "K", &Destination::Unknown, &none, 0), Verdict::Ask);
    assert_eq!(decide(&open, "K", &Destination::File { namespace: "git".into() }, &none, 0), Verdict::Ask);
    // listed hosts: others refused, listed asked unless automation or never
    let listed = KeyPolicy { hosts: vec![fp_a.clone()], ..KeyPolicy::default() };
    assert_eq!(decide(&listed, "K", &b, &none, 0), Verdict::Deny);
    assert_eq!(decide(&listed, "K", &a, &none, 0), Verdict::Ask);
    let auto = KeyPolicy { automation: true, ..listed.clone() };
    assert_eq!(decide(&auto, "K", &a, &none, 0), Verdict::Allow);
    assert_eq!(decide(&auto, "K", &b, &none, 0), Verdict::Deny);
    let never = KeyPolicy { confirm: Confirm::NeverForHosts, ..listed.clone() };
    assert_eq!(decide(&never, "K", &a, &none, 0), Verdict::Allow);
    // automation never covers an unknown destination or a forwarded hop
    assert_eq!(decide(&auto, "K", &Destination::Unknown, &none, 0), Verdict::Ask);
    assert_eq!(decide(&auto, "K", &host(b"host-a", true), &none, 0), Verdict::Ask);
    // NeverForHosts without hosts is still asked
    let never_open = KeyPolicy { confirm: Confirm::NeverForHosts, ..KeyPolicy::default() };
    assert_eq!(decide(&never_open, "K", &a, &none, 0), Verdict::Ask);
    // the red switch
    let any = KeyPolicy { automation_any_destination: true, ..KeyPolicy::default() };
    assert_eq!(decide(&any, "K", &Destination::Unknown, &none, 0), Verdict::Allow);
}

#[test]
fn grants_run_out_and_are_capped() {
    let a = host(b"host-a", false);
    let fp_a = destination_key(&a);
    let mut grants = Grants::default();
    grants.grant("K", &fp_a, 10, 1000);
    let open = KeyPolicy::default();
    assert_eq!(decide(&open, "K", &a, &grants, 1000 + 599), Verdict::Allow);
    assert_eq!(decide(&open, "K", &a, &grants, 1000 + 600), Verdict::Ask);
    assert_eq!(decide(&open, "OTHER", &a, &grants, 1001), Verdict::Ask);
    // a grant never covers an unknown destination
    grants.grant("K", "unknown", 10, 1000);
    assert_eq!(decide(&open, "K", &Destination::Unknown, &grants, 1001), Verdict::Ask);
    // at most one day
    grants.grant("K", "x", u32::MAX, 0);
    assert!(grants.holds("K", "x", 24 * 3600 - 1));
    assert!(!grants.holds("K", "x", 24 * 3600));
    for i in 0..(MAX_GRANTS + 10) {
        grants.grant("K", &format!("d{i}"), 5, 0);
    }
    assert!(grants.grants.len() <= MAX_GRANTS);
    assert!(grants.holds("K", &format!("d{}", MAX_GRANTS + 9), 1));
    grants.clear();
    assert!(!grants.holds("K", &fp_a, 1001));
}

#[test]
fn the_log_rotates_once_and_reads_newest_first() {
    let dir = TempDir::new("agent-log");
    let mut log = SignLog::new(dir.path().join("signatures.jsonl"));
    log.cap = 600;
    let line = |i: u64| LogLine {
        time: i,
        key: "SHA256:key".into(),
        dest: "SHA256:host".into(),
        name: "root".into(),
        peer: Peer { pid: Some(42), program: "/usr/bin/ssh".into(), parents: vec!["zsh".into()] },
        verdict: Verdict::Allow,
        asked: i % 2 == 0,
    };
    for i in 0..20 {
        log.append(&line(i)).unwrap();
    }
    let size = std::fs::metadata(&log.path).unwrap().len();
    assert!(size <= 600, "{size}");
    let old = std::fs::metadata(dir.path().join("signatures.jsonl.1")).unwrap().len();
    assert!(old <= 600 && old > 0);
    assert!(!dir.path().join("signatures.jsonl.2").exists());
    let newest = log.newest(3);
    assert_eq!(newest.iter().map(|l| l.time).collect::<Vec<_>>(), vec![19, 18, 17]);
    assert_eq!(newest[0].peer.program, "/usr/bin/ssh");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&log.path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn the_wait_and_the_login_are_per_key() {
    let plain = KeyPolicy::default();
    assert_eq!((plain.wait_seconds(), plain.held_at_login()), (ASK_SECONDS, false));
    assert_eq!(KeyPolicy { ask_seconds: 1, ..KeyPolicy::default() }.wait_seconds(), ASK_SECONDS_MIN);
    assert_eq!(KeyPolicy { ask_seconds: 86_400, ..KeyPolicy::default() }.wait_seconds(), ASK_SECONDS_MAX);
    assert_eq!(KeyPolicy { ask_seconds: 300, ..KeyPolicy::default() }.wait_seconds(), 300);
    // the default at login: held only when a program may use it alone
    assert!(KeyPolicy { automation: true, ..KeyPolicy::default() }.held_at_login());
    assert!(KeyPolicy { automation_any_destination: true, ..KeyPolicy::default() }.held_at_login());
    assert!(!KeyPolicy { automation: true, at_login: AtLogin::Off, ..KeyPolicy::default() }.held_at_login());
    assert!(KeyPolicy { at_login: AtLogin::AskInWindow, ..KeyPolicy::default() }.held_at_login());
    // the defaults are not written: an old workspace file reads the same
    let json = serde_json::to_string(&plain).unwrap();
    assert!(!json.contains("ask_seconds"), "{json}");
    let read: KeyPolicy = serde_json::from_str(r#"{"confirm":"always","automation":false,"automation_any_destination":false}"#).unwrap();
    assert_eq!(read, plain);
}

#[test]
fn no_setting_makes_an_unanswered_question_allow() {
    // nobody answers in time, and the asking side went away: both are a no
    let (keep, silent) = std::sync::mpsc::channel::<Answer>();
    assert_eq!(answer_within(&silent, std::time::Duration::from_millis(20)), Answer::Deny);
    drop(keep);
    assert_eq!(answer_within(&silent, std::time::Duration::from_secs(5)), Answer::Deny);
    // a workspace file that tries to name another outcome: the word is not read and not written back
    for text in [
        r#"{"unanswered":"allow-once"}"#,
        r#"{"unanswered":"allow-once","automation":true,"at_login":"ask-in-window","ask_seconds":600}"#,
        r#"{"on_timeout":"allow","confirm":{"for-minutes":10}}"#,
    ] {
        let policy: KeyPolicy = serde_json::from_str(text).unwrap();
        let back = serde_json::to_string(&policy).unwrap();
        assert!(!back.contains("unanswered") && !back.contains("allow-once") && !back.contains("on_timeout"), "{back}");
    }
    // a person's answer that comes in time is the answer
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Answer::AllowOnce).unwrap();
    assert_eq!(answer_within(&rx, std::time::Duration::from_millis(20)), Answer::AllowOnce);
}
