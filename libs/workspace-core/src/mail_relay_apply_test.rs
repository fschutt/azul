//! Switching a relay on and off: the look comes first, a relay that is not ready changes nothing,
//! the plan holds the other domains' relays, and a failure is told without the secrets. The server
//! is a stand-in that writes the scripts down.

use std::{path::PathBuf, sync::Mutex};

use super::*;
use crate::ssh::{HostKey, Output};

struct Fake {
    scripts: Mutex<Vec<String>>,
    probe: Vec<&'static str>,
    apply_code: i32,
    apply_stderr: String,
    down: bool,
}

impl Fake {
    fn ready() -> Fake {
        Fake { scripts: Mutex::new(Vec::new()), probe: vec!["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok", "auth=ok", "code=235"], apply_code: 0, apply_stderr: String::new(), down: false }
    }

    fn saying(probe: &[&'static str]) -> Fake {
        Fake { probe: probe.to_vec(), ..Fake::ready() }
    }

    fn scripts(&self) -> Vec<String> {
        self.scripts.lock().expect("the list").clone()
    }
}

impl SshTransport for Fake {
    fn scan_host_key(&self, host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", host))
    }

    fn run(&self, target: &Target, script: &str, _timeout: std::time::Duration) -> Outcome<Output> {
        self.scripts.lock().expect("the list").push(script.to_string());
        if self.down {
            return Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host));
        }
        if script.contains("AZPROBE") {
            let stdout: String = self.probe.iter().map(|l| format!("AZ-RELAY={l}\n")).collect();
            return Ok(Output { stdout, ..Output::default() });
        }
        Ok(Output { code: self.apply_code, stdout: "AZ-STATE=changed\n".to_string(), stderr: self.apply_stderr.clone(), ..Output::default() })
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/mail.key"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn limits() -> Limits {
    Limits::default()
}

fn mailgun(domain: &str, host: &str) -> RelayEntry {
    RelayEntry::new(domain, Some("mailgun"), host, 587, "postmaster@mg.example.org", &limits()).expect("an entry")
}

fn own(domain: &str) -> RelayEntry {
    RelayEntry::new(domain, None, "relay.example.net", 465, "sender", &limits()).expect("an entry")
}

#[test]
fn a_ready_relay_is_put_on_the_server_after_the_look() {
    let ssh = Fake::ready();
    let entry = mailgun("example.org", "smtp.mailgun.org");
    let secret = Secret::new("key-123456");
    let done = switch_on(&ssh, &target(), Active { entry: &entry, secret: &secret }, &[], &limits()).expect("a result");
    assert_eq!(done, Switch::On);
    let scripts = ssh.scripts();
    assert_eq!(scripts.len(), 2, "one look and one plan");
    assert!(scripts[0].contains("AZPROBE") && !scripts[0].contains("MtaRoute"));
    assert!(scripts[1].contains("MtaRoute") && scripts[1].contains("smtp.mailgun.org") && scripts[1].contains("key-123456"));
}

#[test]
fn a_relay_that_is_not_ready_changes_nothing_on_the_server() {
    for (lines, verdict) in [
        (vec!["started", "connect=failed"], RelayVerdict::PortBlocked),
        (vec!["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok", "auth=refused", "code=535"], RelayVerdict::WrongPassword),
        (vec!["started", "connect=ok", "banner=220", "starttls=not-offered"], RelayVerdict::NoTls),
    ] {
        let ssh = Fake::saying(&lines);
        let entry = mailgun("example.org", "smtp.mailgun.org");
        let secret = Secret::new("key-123456");
        let done = switch_on(&ssh, &target(), Active { entry: &entry, secret: &secret }, &[], &limits()).expect("a result");
        assert_eq!(done, Switch::NotReady(verdict), "{lines:?}");
        let scripts = ssh.scripts();
        assert_eq!(scripts.len(), 1, "{lines:?}: only the look ran");
        assert!(!scripts[0].contains("MtaRoute"));
    }
}

#[test]
fn a_look_alone_says_what_the_relay_is_and_sends_no_plan() {
    let ssh = Fake::ready();
    let entry = own("example.net");
    let secret = Secret::new("key-123456");
    assert_eq!(look_at_relay(&ssh, &target(), &entry, &secret, &limits()).expect("a verdict"), RelayVerdict::Ready);
    assert_eq!(ssh.scripts().len(), 1);
}

#[test]
fn a_refused_plan_is_told_with_the_secrets_blanked_and_is_not_repeated() {
    let ssh = Fake { apply_code: 1, apply_stderr: "invalid value key-123456 in the plan\n".to_string(), ..Fake::ready() };
    let entry = mailgun("example.org", "smtp.mailgun.org");
    let secret = Secret::new("key-123456");
    let error = switch_on(&ssh, &target(), Active { entry: &entry, secret: &secret }, &[], &limits()).expect_err("the server refused");
    assert_eq!(error.key, "azworkspace-relay-apply-failed");
    assert!(!error.get("detail").unwrap_or_default().contains("key-123456"), "{error:?}");
    assert_eq!(ssh.scripts().len(), 2, "the plan was sent once");
}

#[test]
fn the_relays_of_the_other_domains_stay_and_the_old_relay_of_the_same_domain_is_replaced() {
    let ssh = Fake::ready();
    let old = mailgun("example.org", "smtp.eu.mailgun.org");
    let other = own("example.net");
    let old_secret = Secret::new("old-secret-111");
    let other_secret = Secret::new("other-secret-222");
    let new = mailgun("example.org", "smtp.mailgun.org");
    let new_secret = Secret::new("new-secret-333");
    switch_on(
        &ssh,
        &target(),
        Active { entry: &new, secret: &new_secret },
        &[Active { entry: &old, secret: &old_secret }, Active { entry: &other, secret: &other_secret }],
        &limits(),
    )
    .expect("a result");
    let plan = ssh.scripts().pop().expect("the plan");
    assert!(plan.contains("smtp.mailgun.org") && plan.contains("new-secret-333"));
    assert!(plan.contains("relay.example.net") && plan.contains("other-secret-222"));
    assert!(!plan.contains("smtp.eu.mailgun.org") && !plan.contains("old-secret-111"));
}

#[test]
fn switching_off_puts_the_rest_back_or_nothing() {
    let ssh = Fake::ready();
    switch_off(&ssh, &target(), &[], &limits()).expect("done");
    let plan = ssh.scripts().pop().expect("a plan");
    assert!(plan.contains("MtaOutboundStrategy") && !plan.contains("MtaRoute"), "every domain sends directly again");
    let other = own("example.net");
    let secret = Secret::new("other-secret-222");
    switch_off(&ssh, &target(), &[Active { entry: &other, secret: &secret }], &limits()).expect("done");
    let plan = ssh.scripts().pop().expect("a plan");
    assert!(plan.contains("relay.example.net") && plan.contains("other-secret-222"));
    assert_eq!(ssh.scripts().len(), 2, "no look is made when a relay is taken off");
}

#[test]
fn a_server_that_cannot_be_reached_is_an_error_and_nothing_follows() {
    let ssh = Fake { down: true, ..Fake::ready() };
    let entry = mailgun("example.org", "smtp.mailgun.org");
    let secret = Secret::new("key-123456");
    let error = switch_on(&ssh, &target(), Active { entry: &entry, secret: &secret }, &[], &limits()).expect_err("no connection");
    assert_eq!(error.key, "azworkspace-ssh-unreachable");
    assert_eq!(ssh.scripts().len(), 1, "the look was the only try");
    assert!(switch_off(&ssh, &target(), &[], &limits()).is_err());
}

#[test]
fn a_secret_that_cannot_go_into_a_script_is_refused_before_anything_runs() {
    let ssh = Fake::ready();
    let entry = mailgun("example.org", "smtp.mailgun.org");
    for text in ["", "a\nb", "a\nAZPROBE\nb"] {
        let secret = Secret::new(text);
        let error = switch_on(&ssh, &target(), Active { entry: &entry, secret: &secret }, &[], &limits()).expect_err("refused");
        assert_eq!(error.key, "azworkspace-relay-setup-invalid", "{text:?}");
    }
    assert!(ssh.scripts().is_empty());
}

#[test]
fn the_debug_of_a_relay_with_its_secret_hides_the_secret() {
    let entry = own("example.net");
    let secret = Secret::new("hidden-secret-444");
    let shown = format!("{:?}", Active { entry: &entry, secret: &secret });
    assert!(shown.contains("example.net") && !shown.contains("hidden-secret-444"), "{shown}");
}
