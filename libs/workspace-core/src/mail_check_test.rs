use super::*;

use std::{path::PathBuf, sync::Mutex};

use crate::{
    mail_check_fake::{answer, GoodNames, Sick},
    ssh::{HostKey, Output},
};

struct Server {
    sick: Sick,
    scripts: Mutex<Vec<String>>,
}

impl Server {
    fn new(sick: Sick) -> Server {
        Server { sick, scripts: Mutex::new(Vec::new()) }
    }
}

impl SshTransport for Server {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        let stdout = answer(script, self.sick).unwrap_or_else(|| "DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n".to_string());
        Ok(Output { stdout, ..Output::default() })
    }
}

struct Ports(Vec<u16>);

impl Reach for Ports {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        self.0.contains(&port)
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".into(), port: 22, user: "root".into(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

fn checked(server: &Server, ports: &[u16], accounts: &[Account], mailboxes: usize) -> Checked {
    let (target, reach, limits) = (target(), Ports(ports.to_vec()), Limits::default());
    MailCheck { ssh: server, target: &target, reach: &reach, names: &GoodNames, domain: "example.org", mail_host: "mail.example.org", accounts, mailboxes, limits: &limits }.run().unwrap()
}

const ALL: [u16; 4] = [25, 443, 465, 993];

fn found(checked: &Checked, key: &str) -> Vec<Found> {
    checked.lines.iter().filter(|line| line.words.key == key).map(|line| line.found.clone()).collect()
}

#[test]
fn a_server_that_works_is_all_good_and_says_what_was_not_tested() {
    let server = Server::new(Sick::Nothing);
    let anna = Account { address: "anna@example.org".into(), password: Secret::new("a \"quoted\" one\\") };
    let seen = checked(&server, &ALL, std::slice::from_ref(&anna), 5);
    assert!(seen.works(), "{seen:?}");
    assert_eq!(signed_in(&seen), 3, "two test mailboxes and anna");
    assert_eq!(found(&seen, "azworkspace-mailcheck-mail-ok").len(), 3, "each one writes to the next");
    let others = seen.lines.iter().find(|l| l.proof == Proof::Others).unwrap();
    assert_eq!((others.found.clone(), others.words.get("count")), (Found::NotTested, Some("4")));
    assert_eq!(found(&seen, "azworkspace-mailcheck-outside"), [Found::NotTested]);
    let scripts = server.scripts.lock().unwrap();
    assert!(scripts.last().unwrap().starts_with("# azlin-mail-check:end"), "the test mailboxes go");
    let ask = scripts.iter().find(|s| s.starts_with("# azlin-mail-check:ask")).unwrap();
    assert!(ask.contains(r#"user = "anna@example.org:a \"quoted\" one\\""#));
    assert!(!format!("{seen:?}").contains("quoted") && !format!("{seen:?}").contains("0123456789abcdef"), "no password in a result");
}

#[test]
fn what_is_broken_is_named_and_only_what_worked_before_counts() {
    let good = checked(&Server::new(Sick::Nothing), &ALL, &[], 0).good();
    for (sick, key) in [
        (Sick::Certificate, "azworkspace-mailcheck-sign-certificate"),
        (Sick::SignIn, "azworkspace-mailcheck-sign-refused"),
        (Sick::Closed, "azworkspace-mailcheck-sign-closed"),
        (Sick::Stranger, "azworkspace-mailcheck-stranger-bad"),
        (Sick::Arrival, "azworkspace-mailcheck-mail-late"),
    ] {
        let now = checked(&Server::new(sick), &ALL, &[], 0);
        assert!(!now.works());
        assert_eq!(now.worse_than(&good)[0].key, key, "{sick:?}");
        assert!(now.worse_than(&now.good()).is_empty(), "{sick:?}: broken before is not blamed on the update");
    }
}

#[test]
fn a_port_that_closed_counts_but_not_port_25_which_most_networks_close_themselves() {
    let before = checked(&Server::new(Sick::Nothing), &ALL, &[], 0).good();
    let after = checked(&Server::new(Sick::Nothing), &[443, 465], &[], 0);
    let worse: Vec<_> = after.worse_than(&before).iter().map(|w| (w.key.clone(), w.get("port").map(str::to_string))).collect();
    assert_eq!(worse, [("azworkspace-mailcheck-port-bad".to_string(), Some("993".to_string()))]);
}

#[test]
fn a_record_that_changed_is_told_and_decides_nothing() {
    struct Other;
    impl Names for Other {
        fn signature(&self, _bytes: &[u8], _domain: &str) -> Signature {
            Signature::Unknown
        }
        fn txt(&self, name: &str) -> Option<Vec<String>> {
            Some(if name.starts_with("_dmarc.") { Vec::new() } else { vec!["v=spf1 mx -all".into()] })
        }
    }
    let before = checked(&Server::new(Sick::Nothing), &ALL, &[], 0);
    let (server, target, reach, limits) = (Server::new(Sick::Nothing), target(), Ports(ALL.to_vec()), Limits::default());
    let after = MailCheck { ssh: &server, target: &target, reach: &reach, names: &Other, domain: "example.org", mail_host: "mail.example.org", accounts: &[], mailboxes: 0, limits: &limits }.run().unwrap();
    assert!(after.worse_than(&before.good()).is_empty());
    let changed = records_changed(&before, &after);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].get("what"), Some("DMARC"));
}

#[test]
fn an_address_or_a_password_that_could_leave_its_line_is_not_asked() {
    let server = Server::new(Sick::Nothing);
    let bad = [Account { address: "a'; id@example.org".into(), password: Secret::new("x") }, Account { address: "b@example.org".into(), password: Secret::new("x\nurl = \"file:///etc/passwd\"") }];
    assert_eq!(signed_in(&checked(&server, &ALL, &bad, 2)), 2, "the test mailboxes only");
}

/// Stalwart refuses the sixth connection in a second from one address: a check that is refused for its own haste would take an update back.
#[test]
fn every_smtp_connection_waits_a_moment_first() {
    let server = Server::new(Sick::Nothing);
    let _checked = checked(&server, &ALL, &[], 2);
    let scripts = server.scripts.lock().unwrap();
    let asks: Vec<&str> = scripts.iter().flat_map(|script| script.lines()).filter(|line| line.contains("smtp://") || line.contains("smtps://")).collect();
    assert!(asks.len() >= 4, "{asks:?}");
    assert!(asks.iter().all(|line| line.contains("smtp -K") || line.contains("smtp -o") || line.contains("smtp \"smtp://")), "{asks:?}");
}

/// Runs a part of the check in a real `sh`; `cli` is what the tool of the server does.
#[cfg(unix)]
fn in_sh(cli: &str, script: &str) -> String {
    let out = std::process::Command::new("sh").arg("-c").arg(format!("set -eu\n{cli}\n{script}")).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[cfg(unix)]
#[test]
fn a_server_that_does_not_answer_does_not_say_that_the_test_mailboxes_are_gone() {
    let said = in_sh("cli() { return 7; }", END);
    assert!(!said.contains("AZ-LEFT=0"), "{said}");
    let said = in_sh("cli() { case \"$1\" in query) : ;; esac; }", END);
    assert!(said.contains("AZ-LEFT=0"), "{said}");
}

#[test]
fn a_mailbox_of_a_person_gets_no_test_mail() {
    let server = Server::new(Sick::Nothing);
    let anna = Account { address: "anna@example.org".into(), password: Secret::new("x") };
    let _checked = checked(&server, &ALL, &[anna], 1);
    let scripts = server.scripts.lock().unwrap();
    let sent: Vec<&str> = scripts.iter().flat_map(|script| script.lines()).filter(|line| line.starts_with("hand_in ")).collect();
    assert!(!sent.is_empty() && sent.iter().all(|line| !line.contains("anna@example.org")), "{sent:?}");
}

#[test]
fn the_password_of_a_test_mailbox_is_in_no_argument() {
    let server = Server::new(Sick::Nothing);
    let _checked = checked(&server, &ALL, &[], 0);
    let scripts = server.scripts.lock().unwrap();
    let begin = scripts.iter().find(|script| script.starts_with("# azlin-mail-check:begin")).unwrap();
    assert!(!begin.lines().any(|line| line.starts_with("sed ") && line.contains("$PASSWORD")), "{begin}");
}
