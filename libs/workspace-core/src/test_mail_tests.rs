//! The test mail against a stand-in server: the check line is `Ok` only when the mail was read
//! back with the nonce of this test, a late mail is a warning, a refused one a failure, and the
//! password is in no result and no problem. No network, no process.

use std::{path::PathBuf, sync::Mutex, time::Duration};

use crate::{
    checks::Level,
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::Secret,
    test_mail::{check_of, test_mail, TestMail},
    words::{Outcome, Words},
};

const PASSWORD: &str = "pa'ss-word-that-must-stay-secret";

/// What a fake server makes of the nonce of a test.
type Answer = Box<dyn Fn(&str) -> Outcome<Output> + Send + Sync>;

/// A server that answers the script with what `answer` makes of the nonce of the test.
struct Server {
    scripts: Mutex<Vec<String>>,
    answer: Answer,
}

impl Server {
    fn new(answer: impl Fn(&str) -> Outcome<Output> + Send + Sync + 'static) -> Server {
        Server { scripts: Mutex::new(Vec::new()), answer: Box::new(answer) }
    }

    fn scripts(&self) -> Vec<String> {
        self.scripts.lock().unwrap().clone()
    }
}

impl SshTransport for Server {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        let nonce = script.lines().find_map(|l| l.strip_prefix("NONCE=")).unwrap_or("").trim_matches('\'');
        (self.answer)(nonce)
    }
}

fn out(stdout: String) -> Outcome<Output> {
    Ok(Output { code: 0, stdout, ..Output::default() })
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn run(server: &Server, address: &str) -> Outcome<TestMail> {
    test_mail(server, &target(), address, &Secret::new(PASSWORD), &Limits::default())
}

#[test]
fn a_mail_that_was_read_back_with_its_nonce_is_an_ok_line() {
    let server = Server::new(|nonce| out(format!("AZ-TEST-SENT=1\nAZ-TEST-ARRIVED={nonce}\nAZ-TEST-WAITED=4\n")));
    let result = run(&server, "anna@example.org").unwrap();
    assert!(result.sent && result.arrived);
    assert_eq!(result.waited_seconds, 4);
    let check = check_of(&result);
    assert_eq!((check.id.as_str(), check.level), ("test-mail", Level::Ok));
    assert_eq!(check.words.key, "azworkspace-test-mail-ok");
}

#[test]
fn a_mail_the_server_took_that_did_not_arrive_is_a_warning_and_never_ok() {
    let server = Server::new(|_| out("AZ-TEST-SENT=1\nAZ-TEST-ARRIVED=0\nAZ-TEST-WAITED=30\n".to_string()));
    let result = run(&server, "anna@example.org").unwrap();
    assert!(result.sent && !result.arrived);
    let check = check_of(&result);
    assert_eq!(check.level, Level::Warn);
    assert_eq!(check.words.key, "azworkspace-test-mail-late");
}

#[test]
fn a_mail_the_server_did_not_take_is_a_failure() {
    let server = Server::new(|_| out("AZ-TEST-SENT=0\n".to_string()));
    let result = run(&server, "anna@example.org").unwrap();
    assert!(!result.sent && !result.arrived);
    let check = check_of(&result);
    assert_eq!(check.level, Level::Fail);
    assert_eq!(check.words.key, "azworkspace-test-mail-not-sent");
}

#[test]
fn an_answer_with_another_nonce_or_without_the_sent_line_is_never_a_read_back() {
    // a stale or invented answer: the nonce is not the one of this test
    let server = Server::new(|_| out("AZ-TEST-SENT=1\nAZ-TEST-ARRIVED=azt0000000000000000\nAZ-TEST-WAITED=2\n".to_string()));
    let result = run(&server, "anna@example.org").unwrap();
    assert!(!result.arrived);
    assert_eq!(check_of(&result).level, Level::Warn);
    // the right nonce, but no word that the server took the mail
    let server = Server::new(|nonce| out(format!("AZ-TEST-ARRIVED={nonce}\n")));
    let result = run(&server, "anna@example.org").unwrap();
    assert!(!result.arrived && !result.sent);
    assert_eq!(check_of(&result).level, Level::Fail);
    // nothing printed at all
    let server = Server::new(|_| out(String::new()));
    let result = run(&server, "anna@example.org").unwrap();
    assert!(!result.arrived);
    assert_ne!(check_of(&result).level, Level::Ok);
}

#[test]
fn every_test_uses_a_new_nonce_in_the_script() {
    let server = Server::new(|_| out("AZ-TEST-SENT=0\n".to_string()));
    run(&server, "anna@example.org").unwrap();
    run(&server, "anna@example.org").unwrap();
    let nonces: Vec<String> = server.scripts().iter().filter_map(|s| s.lines().find_map(|l| l.strip_prefix("NONCE=")).map(str::to_string)).collect();
    assert_eq!(nonces.len(), 2);
    assert_ne!(nonces[0], nonces[1]);
}

#[test]
fn the_script_sends_to_the_address_and_reads_back_from_the_same_mailbox() {
    let server = Server::new(|_| out("AZ-TEST-SENT=0\n".to_string()));
    run(&server, "anna+test@example.org").unwrap();
    let script = &server.scripts()[0];
    assert!(script.contains("ADDRESS='anna+test@example.org'"));
    assert!(script.contains("--mail-rcpt \"$ADDRESS\""));
    assert!(script.contains("-K \"$TMP/auth\"") && script.contains("'user = \"anna+test@example.org:"), "the read-back uses the mailbox's own login");
    assert!(script.contains("Email/query") && script.contains("Email/set"), "it looks for the mail and deletes it again");
}

#[test]
fn the_password_is_quoted_in_the_script_and_in_no_result_no_problem_and_no_check() {
    let server = Server::new(|_| Ok(Output { code: 1, stderr: format!("curl said: bad login {PASSWORD}\n"), ..Output::default() }));
    let error = run(&server, "anna@example.org").unwrap_err();
    assert!(!format!("{error:?}").contains(PASSWORD), "{error:?}");
    let script = &server.scripts()[0];
    assert!(script.contains("'user = \"anna@example.org:pa'\\''ss-word-that-must-stay-secret\"'"), "a quote in the password is escaped for the shell");
    let server = Server::new(|nonce| out(format!("AZ-TEST-SENT=1\nAZ-TEST-ARRIVED={nonce}\nAZ-TEST-WAITED=1\n")));
    let result = run(&server, "anna@example.org").unwrap();
    let shown = format!("{result:?} {:?}", check_of(&result));
    assert!(!shown.contains("secret"), "{shown}");
}

#[test]
fn an_address_that_cannot_go_into_a_script_is_refused_before_anything_runs() {
    let server = Server::new(|_| out(String::new()));
    for bad in ["", "no-at-sign", "a@b@c", "@example.org", "anna@", "an na@example.org", "anna@example.org'; rm", "ANNA@example.org", &format!("{}@example.org", "a".repeat(300))] {
        let error = run(&server, bad).unwrap_err();
        assert_eq!(error.key, "azworkspace-test-mail-address-bad", "{bad:?}");
    }
    assert!(server.scripts().is_empty());
}

#[test]
fn a_connection_that_fails_is_the_words_of_the_connection() {
    let server = Server::new(|_| Err(Words::new("azworkspace-ssh-unreachable")));
    assert_eq!(run(&server, "anna@example.org").unwrap_err().key, "azworkspace-ssh-unreachable");
}
