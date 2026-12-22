//! The host key of an order: the cloud-config, the first connection that has to show it, and the
//! rotation in the first session. The rotation script runs for real with `sh` and `ssh-keygen`
//! against folders of the test that stand in for `/etc/ssh`, cloud-init's folder and `/run`.

use std::{
    collections::VecDeque,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    ssh::{HostTrust, Output},
    ssh_keys::{fingerprint_of_line, generate},
};

const HOST: &str = "203.0.113.10";

/// A server that shows the keys of `shows` one per look (the last one stays), and answers every
/// command with `out`.
struct Scripted {
    shows: Mutex<VecDeque<HostKey>>,
    out: Output,
    runs: Mutex<Vec<String>>,
}

impl Scripted {
    fn new(shows: Vec<HostKey>, out: Output) -> Scripted {
        Scripted { shows: Mutex::new(shows.into()), out, runs: Mutex::new(Vec::new()) }
    }
}

impl SshTransport for Scripted {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        let mut shows = self.shows.lock().unwrap();
        if shows.len() > 1 {
            return Ok(shows.pop_front().unwrap());
        }
        shows.front().cloned().ok_or_else(|| Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.runs.lock().unwrap().push(script.to_string());
        Ok(self.out.clone())
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

fn key_line() -> String {
    generate("mail1").unwrap().public_line
}

fn target(known_hosts: &Path) -> Target {
    Target { host: HOST.to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: known_hosts.to_path_buf() }
}

fn no_wait(_: Duration) {}

#[test]
fn the_order_carries_a_cloud_config_with_the_host_key_and_no_log_shows_it() {
    let seed = host_key_seed().unwrap();
    let text = seed.user_data().expose();
    assert!(text.starts_with("#cloud-config\nssh_deletekeys: true\nssh_genkeytypes: []\nssh_keys:\n  ed25519_private: |\n    -----BEGIN OPENSSH PRIVATE KEY-----\n"), "{}", &text[..60]);
    // the private key is a block of the YAML: every line of it is indented by four
    let block: Vec<&str> = text.lines().skip_while(|l| !l.ends_with("ed25519_private: |")).skip(1).take_while(|l| !l.starts_with("  ed25519_public:")).collect();
    assert!(block.len() >= 3 && block.iter().all(|l| l.starts_with("    ") && !l[4..].starts_with(' ')));
    assert!(block.last().unwrap().ends_with("-----END OPENSSH PRIVATE KEY-----"));
    assert!(text.ends_with(&format!("  ed25519_public: {}\n", seed.public_line())));
    assert!(seed.public_line().starts_with("ssh-ed25519 ") && seed.public_line().ends_with(ORDER_HOST_KEY_COMMENT));
    assert_eq!(fingerprint_of_line(seed.public_line()).unwrap(), seed.fingerprint());
    for shown in [format!("{seed:?}"), format!("{:?}", seed.user_data())] {
        assert!(!shown.contains("PRIVATE") && !shown.contains("cloud-config"), "{shown}");
    }
    // two orders, two keys
    assert_ne!(host_key_seed().unwrap().public_line(), seed.public_line());
}

#[test]
fn the_first_connection_pins_the_key_of_the_order_without_a_question() {
    let home = TempDir::new("ci-first");
    let known = home.path().join("known_hosts");
    let order = key_line();
    let shown = host_key_of(HOST, 22, &order).unwrap();
    let ssh = Scripted::new(vec![shown.clone()], Output::default());
    let trust = first_contact(&ssh, &known, HOST, 22, &order).unwrap();
    assert_eq!(trust, HostTrust::Pinned { fingerprint: shown.fingerprint.clone() });
    let text = fs::read_to_string(&known).unwrap();
    assert_eq!(text, format!("{}\n", shown.line));
    assert!(text.starts_with("203.0.113.10 ssh-ed25519 ") && !text.contains(ORDER_HOST_KEY_COMMENT));
    // a second look finds it pinned and writes nothing more
    assert_eq!(first_contact(&ssh, &known, HOST, 22, &order).unwrap(), HostTrust::Pinned { fingerprint: shown.fingerprint });
    assert_eq!(fs::read_to_string(&known).unwrap(), text);
}

#[test]
fn another_key_on_the_first_connection_is_a_changed_key_and_nothing_is_pinned() {
    let home = TempDir::new("ci-other");
    let known = home.path().join("known_hosts");
    let order = key_line();
    let other = host_key_of(HOST, 22, &key_line()).unwrap();
    let ssh = Scripted::new(vec![other.clone()], Output::default());
    match first_contact(&ssh, &known, HOST, 22, &order).unwrap() {
        HostTrust::Changed { pinned, seen } => {
            assert_eq!(seen, other);
            assert_eq!(pinned, vec![host_key_of(HOST, 22, &order).unwrap().fingerprint]);
        }
        trust => panic!("{trust:?}"),
    }
    assert!(!known.exists());
    // a key of another type is no match either, whatever its bytes
    assert!(first_contact(&ssh, &known, HOST, 22, "no key").is_err());
}

#[test]
fn the_first_session_pins_the_servers_own_key_and_forgets_the_order_key() {
    let home = TempDir::new("ci-rotate");
    let known = home.path().join("known_hosts");
    let order = host_key_of(HOST, 22, &key_line()).unwrap();
    let elsewhere = host_key_of("192.0.2.20", 22, &key_line()).unwrap();
    fs::write(&known, format!("{}\n{}\n", elsewhere.line, order.line)).unwrap();
    let fresh = key_line();
    let new = host_key_of(HOST, 22, &fresh).unwrap();
    let out = Output { code: 0, stdout: format!("{NEW_HOST_KEY_MARK} {fresh}\n"), ..Output::default() };
    // sshd shows the old key once more before it has reloaded
    let ssh = Scripted::new(vec![order.clone(), new.clone()], out);
    let rotated = rotate(&ssh, &target(&known), &Limits::default(), &no_wait).unwrap();
    assert_eq!(rotated, new);
    assert_eq!(ssh.runs.lock().unwrap().as_slice(), [ROTATE_SCRIPT.to_string()]);
    assert_eq!(fs::read_to_string(&known).unwrap(), format!("{}\n{}\n", elsewhere.line, new.line));
}

#[test]
fn a_server_that_keeps_the_order_key_keeps_both_pinned_and_says_so() {
    let home = TempDir::new("ci-stuck");
    let known = home.path().join("known_hosts");
    let order = host_key_of(HOST, 22, &key_line()).unwrap();
    fs::write(&known, format!("{}\n", order.line)).unwrap();
    let fresh = key_line();
    let out = Output { code: 0, stdout: format!("{NEW_HOST_KEY_MARK} {fresh}\n"), ..Output::default() };
    let ssh = Scripted::new(vec![order.clone()], out);
    let words = rotate(&ssh, &target(&known), &Limits::default(), &no_wait).unwrap_err();
    assert_eq!(words.key, "azworkspace-ssh-host-rotate-failed");
    let text = fs::read_to_string(&known).unwrap();
    assert!(text.contains(&order.line) && text.contains(&host_key_of(HOST, 22, &fresh).unwrap().line));
    // a failed script pins nothing
    let failed = Scripted::new(vec![order.clone()], Output { code: 1, ..Output::default() });
    fs::write(&known, format!("{}\n", order.line)).unwrap();
    assert!(rotate(&failed, &target(&known), &Limits::default(), &no_wait).is_err());
    assert_eq!(fs::read_to_string(&known).unwrap(), format!("{}\n", order.line));
}

#[test]
fn only_one_ed25519_line_after_the_mark_is_a_new_key() {
    let line = key_line();
    assert_eq!(new_host_key_in(&format!("noise\n{NEW_HOST_KEY_MARK} {line}\n")).unwrap(), line);
    for bad in [
        String::new(),
        line.clone(),
        format!("{NEW_HOST_KEY_MARK} {line}\n{NEW_HOST_KEY_MARK} {line}\n"),
        format!("{NEW_HOST_KEY_MARK} ssh-rsa AAAAB3NzaC1yc2E=\n"),
        format!("{NEW_HOST_KEY_MARK} ssh-ed25519 !!!\n"),
        format!("{NEW_HOST_KEY_MARK} {}\n", "ssh-ed25519 A".repeat(60)),
    ] {
        assert!(new_host_key_in(&bad).is_err(), "{bad}");
    }
}

#[test]
fn the_rotation_script_makes_a_new_key_in_place_and_removes_the_user_data() {
    let root = TempDir::new("ci-script");
    let dir = |name: &str| {
        let path = root.path().join(name);
        fs::create_dir_all(&path).unwrap();
        path
    };
    let (etc, cloud, run, home) = (dir("keys"), dir("cloud"), dir("run"), dir("home"));
    fs::write(etc.join("ssh_host_ed25519_key"), "the order's key").unwrap();
    fs::write(etc.join("ssh_host_ed25519_key.pub"), "the order's public key").unwrap();
    fs::write(cloud.join("user-data.txt"), "#cloud-config").unwrap();
    fs::write(run.join("instance-data-sensitive.json"), "{}").unwrap();
    let script = ROTATE_SCRIPT
        .replace("/etc/ssh/", &format!("{}/", etc.display()))
        .replace("/var/lib/cloud/instance/", &format!("{}/", cloud.display()))
        .replace("/run/cloud-init/", &format!("{}/", run.display()))
        .replace("sshd -t", "true")
        .replace("systemctl reload ssh 2> /dev/null || systemctl reload sshd 2> /dev/null || kill -HUP \"$(cat /run/sshd.pid)\"", "echo reloaded");
    assert!(!script.contains("/etc/ssh/") && !script.contains("systemctl"), "{script}");
    let mut child = Command::new("sh").arg("-s").env("HOME", &home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout} {}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.trim_end().ends_with("reloaded"));
    let line = new_host_key_in(&stdout).unwrap();
    assert_eq!(fs::read_to_string(etc.join("ssh_host_ed25519_key.pub")).unwrap().trim(), line);
    assert!(fs::read_to_string(etc.join("ssh_host_ed25519_key")).unwrap().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(etc.join("ssh_host_ed25519_key")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(!cloud.join("user-data.txt").exists() && !run.join("instance-data-sensitive.json").exists());
    assert!(!etc.join("ssh_host_ed25519_key.az-new").exists());
    assert!(fs::read_dir(&home).unwrap().next().is_none(), "nothing was written into the home folder");
}
