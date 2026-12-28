use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use azworkspace_core::{
    key_store::MemoryKeyStore,
    ssh::{HostKey, LetIn, Output},
};

use super::*;
use crate::scratch::Scratch;

/// What happened, in its order.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    fn add(&self, what: impl Into<String>) {
        self.0.lock().unwrap().push(what.into());
    }

    fn has(&self, what: &str) -> bool {
        self.at(what).is_some()
    }

    fn at(&self, what: &str) -> Option<usize> {
        self.0.lock().unwrap().iter().position(|seen| seen.contains(what))
    }
}

struct Typist {
    seen: Seen,
    send: bool,
    off: bool,
}

impl Person for Typist {
    fn says_yes(&mut self, question: &str) -> bool {
        self.seen.add(question);
        if question.starts_with("Send the password") { self.send } else { self.off }
    }

    fn password(&mut self, question: &str) -> Result<Secret, String> {
        self.seen.add(question);
        Ok(Secret::new("mailed-to-me"))
    }

    fn tell(&mut self, line: &str) {
        self.seen.add(line);
    }
}

#[derive(Clone)]
struct Machine {
    seen: Seen,
    host_key: String,
    public_line: String,
    /// Whether the sign-in with the key works.
    key_works: bool,
    who: &'static str,
}

impl SshTransport for Machine {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        Ok(HostKey { line: format!("[{host}]:{port} {}", self.host_key), algorithm: "ssh-ed25519".to_string(), fingerprint: ssh_keys::fingerprint_of_line(&self.host_key)? })
    }

    fn run(&self, target: &Target, script: &str, _: Duration) -> Outcome<Output> {
        assert!(!script.contains("mailed-to-me"), "a password stands in no script");
        let what = if script.contains("AZ-PW=off") { "turns off" } else if script.contains("AZ-KEY=") { "adds the key" } else { "signs in" };
        self.seen.add(format!("{} {what}", self.who));
        if self.who == "key" && !self.key_works {
            return Err(Words::new("azworkspace-ssh-auth-failed").arg("host", &target.host).arg("user", &target.user));
        }
        let let_in = LetIn::Key { fingerprint: ssh_keys::fingerprint_of_line(&self.public_line)? };
        Ok(Output { code: 0, stdout: "AZ-SIGNED-IN=1\nAZ-KEY=added\nAZ-PW=off\n".to_string(), stderr: String::new(), truncated: false, kex: None, let_in })
    }
}

impl PasswordWay for Machine {
    fn again_with(&self, _: &Secret) -> Box<dyn PasswordWay> {
        Box::new(self.clone())
    }

    fn renew(&self, _: &Target, _: &Secret, _: Duration) -> Outcome<()> {
        self.seen.add("renew");
        Ok(())
    }
}

struct Bed {
    seen: Seen,
    target: Target,
    machine: Machine,
    _folder: Scratch,
}

fn bed(name: &str, key_works: bool) -> Bed {
    let folder = Scratch::new(std::env::temp_dir().join(format!("azci-password-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    let line = |text: String| text.split_whitespace().take(2).collect::<Vec<&str>>().join(" ");
    let (host, mine) = (ssh_keys::generate("host").unwrap(), ssh_keys::generate("mine").unwrap());
    let seen = Seen::default();
    let machine = Machine { seen: seen.clone(), host_key: line(host.public_line), public_line: mine.public_line, key_works, who: "password" };
    let target = Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: folder.join("key"), known_hosts: folder.join("known_hosts") };
    Bed { seen, target, machine, _folder: folder }
}

impl Bed {
    fn go(&self, send: bool, off: bool) -> Result<(), String> {
        let key = Machine { who: "key", ..self.machine.clone() };
        let with = |password: Secret| -> Outcome<Box<dyn PasswordWay>> {
            assert_eq!(password.expose(), "mailed-to-me");
            Ok(Box::new(self.machine.clone()))
        };
        bring_key(&mut Typist { seen: self.seen.clone(), send, off }, &self.machine, &with, &key, &MemoryKeyStore::new(), &self.target, &self.machine.public_line)
    }
}

#[test]
fn the_fingerprint_comes_first_then_the_password_then_the_key_and_only_then_passwords_go_off() {
    let bed = bed("order", true);
    bed.go(true, true).unwrap();
    let order: Vec<usize> = ["shows the fingerprint SHA256:", "Send the password", "Password of root@203.0.113.7", "password adds the key", "key signs in", "Turn password sign-in off", "key turns off"].iter().map(|what| bed.seen.at(what).unwrap_or_else(|| panic!("{what}: {:?}", bed.seen.0.lock().unwrap()))).collect();
    assert!(order.windows(2).all(|two| two[0] < two[1]), "{order:?}");
    assert!(!bed.seen.has("mailed-to-me"));
}

#[test]
fn a_no_sends_nothing() {
    let bed = bed("no", true);
    assert!(bed.go(false, true).unwrap_err().contains("nothing was changed"));
    assert!(!bed.seen.has("Password of") && !bed.seen.has("adds the key") && !bed.target.known_hosts.exists());
}

#[test]
fn another_fingerprint_than_before_stops_it() {
    let bed = bed("changed", true);
    let other = ssh_keys::generate("other").unwrap().public_line;
    std::fs::write(&bed.target.known_hosts, format!("203.0.113.7 {}\n[203.0.113.7]:22 {}\n", other, other)).unwrap();
    assert!(bed.go(true, true).unwrap_err().contains("another fingerprint"));
    assert!(!bed.seen.has("Password of") && !bed.seen.has("adds the key"));
}

#[test]
fn password_sign_in_stays_on_without_a_yes_and_while_the_key_does_not_work() {
    let stays = bed("stays", true);
    stays.go(true, false).unwrap();
    assert!(stays.seen.has("Turn password sign-in off") && !stays.seen.has("turns off"));
    let broken = bed("broken", false);
    assert!(broken.go(true, true).is_err());
    assert!(!broken.seen.has("Turn password sign-in off") && !broken.seen.has("turns off"));
}
