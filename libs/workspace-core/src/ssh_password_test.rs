use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    io::Write,
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::ssh::{HostKey, LetIn, Output};

/// Runs scripts in `sh` with HOME in a temporary folder; `answer` replaces the run of a script that
/// holds the given text (the sshd parts cannot run here).
struct LocalSh {
    home: PathBuf,
    signs_in: bool,
    answer: Option<(&'static str, &'static str)>,
    scripts: Mutex<Vec<String>>,
}

impl SshTransport for LocalSh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        if !self.signs_in {
            return Err(Words::new("azworkspace-ssh-denied"));
        }
        if let Some((has, stdout)) = self.answer.filter(|(has, _)| script.contains(has)) {
            let _ = has;
            return Ok(Output { code: 0, stdout: stdout.to_string(), ..Output::default() });
        }
        let mut child = Command::new("sh").arg("-s").env("HOME", &self.home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), let_in: LetIn::OnlyKey, ..Output::default() })
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

fn sh(home: &Path, signs_in: bool, answer: Option<(&'static str, &'static str)>) -> LocalSh {
    LocalSh { home: home.to_path_buf(), signs_in, answer, scripts: Mutex::new(Vec::new()) }
}

fn target() -> Target {
    Target { host: "203.0.113.8".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

const LINE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGk2Qm7Xv0cD9fT1pL3sH8nW4eRzY6uJ5aB2xKq7NtVo";

/// A server that answers every script with this, or refuses the sign-in.
struct Says(Result<Output, Words>);

impl SshTransport for Says {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        self.0.clone()
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

#[test]
fn a_password_that_is_wrong_or_too_old_is_said_as_that() {
    let expired = Output { code: 1, stderr: "WARNING: Your password has expired.\nPassword change required but no TTY available.\n".to_string(), ..Output::default() };
    for (says, key) in [
        (Err(Words::new("azworkspace-ssh-auth-failed")), "azworkspace-ssh-password-refused"),
        (Ok(expired), "azworkspace-ssh-password-expired"),
        (Err(Words::new("azworkspace-ssh-unreachable")), "azworkspace-ssh-unreachable"),
    ] {
        let server = Says(says);
        let words = first_login(&server, &server, &target(), LINE, &Limits::default()).unwrap_err();
        assert_eq!(words.key, key);
    }
}

#[test]
fn the_password_puts_the_key_there_and_the_key_is_tested() {
    let home = TempDir::new("pw-first");
    let password = sh(home.path(), true, None);
    let key = sh(home.path(), true, None);
    first_login(&password, &key, &target(), LINE, &Limits::default()).unwrap();
    let authorized = std::fs::read_to_string(home.path().join(".ssh/authorized_keys")).unwrap();
    assert!(authorized.contains(LINE));
    assert_eq!(key.scripts.lock().unwrap().len(), 1, "the key signed in once");
    // a wrong password: nothing more is tried
    let denied = sh(home.path(), false, None);
    let unused = sh(home.path(), true, None);
    assert_eq!(first_login(&denied, &unused, &target(), LINE, &Limits::default()).unwrap_err().key, "azworkspace-ssh-denied");
    assert!(unused.scripts.lock().unwrap().is_empty());
    // the key does not sign in afterwards
    let key_fails = sh(home.path(), false, None);
    assert_eq!(first_login(&password, &key_fails, &target(), LINE, &Limits::default()).unwrap_err().key, "azworkspace-ssh-denied");
}

#[test]
fn password_sign_in_is_turned_off_only_after_the_key_worked() {
    let home = TempDir::new("pw-off");
    let off = sh(home.path(), true, Some(("00-azlin-no-password", "AZ-PW=off\n")));
    turn_off_password(&off, &target(), &Limits::default()).unwrap();
    let scripts = off.scripts.lock().unwrap().clone();
    assert_eq!(scripts.len(), 2);
    assert!(scripts[0].contains("AZ-SIGNED-IN"), "the key is tested first");
    // the key does not sign in: the script never runs
    let no_key = sh(home.path(), false, None);
    assert!(turn_off_password(&no_key, &target(), &Limits::default()).is_err());
    assert_eq!(no_key.scripts.lock().unwrap().len(), 1);
    // the reasons
    for (said, key) in [("AZ-PW=still-on", "azworkspace-password-off-still-on"), ("AZ-PW=no-dropin", "azworkspace-password-off-no-dropin"), ("nothing", "azworkspace-password-off-failed")] {
        let reply: &'static str = Box::leak(format!("{said}\n").into_boxed_str());
        let server = sh(home.path(), true, Some(("00-azlin-no-password", reply)));
        assert_eq!(turn_off_password(&server, &target(), &Limits::default()).unwrap_err().key, key);
    }
    let back = sh(home.path(), true, Some(("00-azlin-no-password", "AZ-PW=on\n")));
    turn_on_password(&back, &target(), &Limits::default()).unwrap();
}

#[test]
fn the_script_checks_before_it_keeps_the_file() {
    // the file is removed on every failure path, and the effective config is read back
    let s = PASSWORD_OFF_SCRIPT;
    assert_eq!(s.matches("rm -f \"$f\"").count(), 3);
    assert!(s.contains("-T 2>/dev/null | grep -qi '^passwordauthentication no'"));
    assert!(s.find("-t >/dev/null").unwrap() < s.find("reload()").unwrap());
    // the shell reads it
    let status = Command::new("sh").args(["-n", "-c", s]).status().unwrap();
    assert!(status.success());
    let status = Command::new("sh").args(["-n", "-c", PASSWORD_ON_SCRIPT]).status().unwrap();
    assert!(status.success());
}
