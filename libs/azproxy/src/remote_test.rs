use azul_storage::testing::TempDir;

use super::*;
use crate::scripted::{output, Scripted};

#[test]
fn every_key_the_ssh_layer_returns_has_a_sentence_and_an_exit_status() {
    let words = |key: &str| Words::new(key).arg("host", "h.example").arg("user", "u").arg("offer", "a, b").arg("folder", "/x").arg("known_hosts", "/home/u/known_hosts");
    for key in ["azworkspace-ssh-kex-refused", "azworkspace-ssh-local-no-pq-kex", "azworkspace-ssh-auth-failed", "azworkspace-ssh-only-orders", "azworkspace-ssh-host-key-changed", "azworkspace-ssh-refused", "azworkspace-ssh-unreachable", "azworkspace-ssh-no-such-host", "azworkspace-ssh-key-unusable", "azworkspace-ssh-timeout", "azworkspace-ssh-no-client", "azworkspace-ssh-copy-failed", "azworkspace-ssh-copy-unsupported", "azworkspace-ssh-host-invalid", "azworkspace-ssh-user-invalid", "azworkspace-ssh-port-invalid", "azworkspace-ssh-key-write-failed", "azworkspace-ssh-failed"] {
        let text = describe(&words(key));
        assert!(!text.contains("azworkspace-") && !text.contains('?'), "{key}: {text}");
    }
    assert_eq!(failure_of(&words("azworkspace-ssh-auth-failed")).exit, 77);
    assert_eq!(failure_of(&words("azworkspace-ssh-unreachable")).exit, 75);
    assert_eq!(failure_of(&words("azworkspace-ssh-only-orders")).exit, exit::REFUSED);
    assert_eq!(failure_of(&words("azworkspace-ssh-key-unusable")).exit, 78);
    // ssh ended or ran out of time without a reason: the script may have done its work, so it is "look again", not "failed"
    for key in ["azworkspace-ssh-failed", "azworkspace-ssh-timeout"] {
        let failure = failure_of(&words(key));
        assert_eq!((failure.code.as_str(), failure.exit), (outcome::SSH_LOST, exit::TRY_LATER), "{key}");
    }
    assert_eq!(failure_of(&words("azworkspace-other")).exit, exit::FAILED);
    // a server or an ssh without a post-quantum key exchange is a refusal that names the flag for the exception
    for key in ["azworkspace-ssh-kex-refused", "azworkspace-ssh-local-no-pq-kex"] {
        let failure = failure_of(&words(key));
        assert_eq!((failure.code.as_str(), failure.exit), ("ssh-kex", exit::REFUSED), "{key}");
        assert!(failure.message.contains("--allow-classical-kex"), "{key}: {}", failure.message);
    }
    assert!(describe(&words("azworkspace-ssh-kex-refused")).contains("it offers: a, b"));
    assert!(describe(&Words::new("azworkspace-other")).contains("azworkspace-other"));
}

#[test]
fn a_script_that_failed_says_why_in_a_sentence() {
    let failed = |stderr: &str| script_failure(&Output { code: 40, stderr: stderr.to_string(), ..Output::default() }, "connect");
    assert!(failed("AZ-ERROR=not-installed\n").message.contains("run azproxy install first"));
    assert_eq!(failed("AZ-ERROR=checksum\n").code, "checksum");
    assert_eq!(failed("AZ-ERROR=no-certificate\n").code, "no-certificate");
    assert!(failed("AZ-ERROR=no-certificate\n").message.contains("no certificate for the site to give"));
    assert_eq!(failed("AZ-ERROR=sites-unread\n").code, "sites-unread");
    assert_eq!(failed("AZ-ERROR=weird\n").message, "connect: the script said weird");
    assert!(failed("a\nb\nc\nd\n").message.contains("status 40: b / c / d"), "{}", failed("a\nb\nc\nd\n").message);
}

#[test]
fn a_new_host_key_is_pinned_only_when_it_is_the_expected_one_or_the_user_says_so_and_a_changed_one_is_refused() {
    let dir = TempDir::new("azproxy-remote");
    let home = Home::new(dir.path());
    let ssh = Scripted::new(1);
    let good = ssh.key.fingerprint.clone();
    let never = &mut |_: &HostKey| false;
    assert_eq!(trust_host(&ssh, &home, "example.org", 22, None, never).unwrap_err().code, "host-key-unconfirmed");
    assert_eq!(trust_host(&ssh, &home, "example.org", 22, Some("SHA256:other"), never).unwrap_err().code, "host-key-mismatch");
    assert!(!home.known_hosts().exists(), "nothing was pinned yet");
    assert_eq!(trust_host(&ssh, &home, "example.org", 22, Some(good.as_str()), never).unwrap(), good);
    let yes = &mut |_: &HostKey| true;
    assert_eq!(trust_host(&ssh, &home, "example.org", 22, None, yes).unwrap(), good, "a pinned key needs no question");
    let changed = Scripted::new(2);
    let evil = changed.key.fingerprint.clone();
    let error = trust_host(&changed, &home, "example.org", 22, Some(evil.as_str()), yes).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (77, "host-key-changed"));
}

#[test]
fn a_public_key_of_suite_three_is_read_whole_and_any_other_value_is_cut_at_300_characters() {
    let key = "ab".repeat(azlin_sdt::Suite::V3.slot_public_bytes());
    let answer = Output { stdout: format!("BRIDGE_PUBLIC={key}\nOTHER={key}\nAZ-STATE=changed\n"), ..Output::default() };
    assert_eq!(pick_key(&answer, "BRIDGE_PUBLIC").as_deref(), Some(key.as_str()));
    assert_eq!(pick(&answer, "OTHER").map(|value| value.len()), Some(300));
    let long = Output { stdout: format!("BRIDGE_PUBLIC={}\n", "ab".repeat(4000)), ..Output::default() };
    assert_eq!(pick_key(&long, "BRIDGE_PUBLIC").map(|value| value.len()), Some(azlin_sdt::keys::public_digits_max()), "a longer value is cut, and what is left is no key");
    assert_eq!(pick_key(&answer, "NONE"), None);
}

#[test]
fn picked_lines_and_the_state_come_from_the_answer() {
    let answer = Output { stdout: "A=1\nBRIDGE_PUBLIC=ab\nAZ-STATE=unchanged\n".to_string(), ..Output::default() };
    assert_eq!(pick(&answer, "BRIDGE_PUBLIC").as_deref(), Some("ab"));
    assert_eq!(pick(&answer, "B"), None);
    assert_eq!(state(&answer), StepState::Unchanged);
    assert_eq!(state(&Output::default()), StepState::Changed);
    let scripted = Scripted::new(3);
    let remote = Remote::new(&scripted, Target { host: "h".to_string(), port: 22, user: "u".to_string(), key_path: "/k".into(), known_hosts: "/kh".into() });
    assert!(remote.validate().is_ok());
    assert_eq!(output(0, "x", "").unwrap().stdout, "x");
}
