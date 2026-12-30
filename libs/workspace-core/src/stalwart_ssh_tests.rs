//! The look at a computer that does not take orders yet, against a stand-in for its answers.

use std::{net::TcpListener, path::PathBuf, sync::Mutex, time::Duration};

use crate::{
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_ssh::{check_host, Reach, TcpReach},
    words::{Outcome, Words},
};

type Handler = Box<dyn Fn(&str) -> Outcome<Output> + Send + Sync>;

struct Fake {
    log: Mutex<Vec<String>>,
    handler: Handler,
}

impl Fake {
    fn new(handler: impl Fn(&str) -> Outcome<Output> + Send + Sync + 'static) -> Fake {
        Fake { log: Mutex::new(Vec::new()), handler: Box::new(handler) }
    }

    fn calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl SshTransport for Fake {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.log.lock().unwrap().push(script.to_string());
        (self.handler)(script)
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn ok(stdout: &str) -> Outcome<Output> {
    Ok(Output { code: 0, stdout: stdout.to_string(), ..Output::default() })
}

fn failed(code: i32, stderr: &str) -> Outcome<Output> {
    Ok(Output { code, stderr: stderr.to_string(), ..Output::default() })
}

const PROBE_OUTPUT: &str = "KERNEL=Linux\nARCH=x86_64\nOS=Debian GNU/Linux 12\nRAM_KB=2035000\nDISK_KB=31457280\nIPV4=203.0.113.7\nPRIVILEGE=root\nSYSTEMD=1\nLISTEN=0.0.0.0:22 users:((\"sshd\",pid=1,fd=3))\nINSTALLED=\nSERVICE=inactive\n";

#[test]
fn the_host_check_reads_the_server_and_says_whether_the_install_can_go_on() {
    let ssh = Fake::new(|_| ok(PROBE_OUTPUT));
    let found = check_host(&ssh, &target(), &Limits::default()).unwrap();
    assert!(found.can_install());
    assert_eq!(found.report.ipv4, "203.0.113.7");
    assert_eq!(ssh.calls().len(), 1);
    let blocked = Fake::new(|_| ok(&PROBE_OUTPUT.replace("SYSTEMD=1", "SYSTEMD=0")));
    assert!(!check_host(&blocked, &target(), &Limits::default()).unwrap().can_install());
}

#[test]
fn a_host_check_that_cannot_connect_or_fails_says_why() {
    let down = Fake::new(|_| Err(Words::new("azworkspace-ssh-auth-failed").arg("host", "203.0.113.7").arg("user", "root")));
    assert_eq!(check_host(&down, &target(), &Limits::default()).unwrap_err().key, "azworkspace-ssh-auth-failed");
    let broken = Fake::new(|_| failed(2, "sh: 1: ss: not found\n"));
    let words = check_host(&broken, &target(), &Limits::default()).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("step")), ("azworkspace-install-failed", Some("host-check")));
}

#[test]
fn what_a_computer_said_is_cut_to_a_line_and_has_no_secret() {
    let detail = |said: String| check_host(&Fake::new(move |_| failed(1, &said)), &target(), &Limits::default()).unwrap_err().get("detail").unwrap().to_string();
    let secret = "0123456789abcdef".repeat(3);
    let said = detail(format!("first line\nthe key is {secret}\n\n"));
    assert!(said.starts_with("the key is") && !said.contains(&secret), "{said}");
    assert_eq!(detail("x".repeat(5_000)).chars().count(), 160);
}

#[test]
fn tcp_reach_tells_an_open_port_from_a_closed_one() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = listener.local_addr().unwrap().port();
    let reach = TcpReach { timeout: Duration::from_secs(2) };
    assert!(reach.can_connect("127.0.0.1", open));
    drop(listener);
    assert!(!reach.can_connect("127.0.0.1", open));
    assert!(!reach.can_connect("not a host name", 25));
}
