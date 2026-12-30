use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    io::Write,
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;
use zeroize::Zeroizing;

use super::*;
use crate::{
    ssh::{Command as OurCommand, HostKey, LetIn, Output, Reached},
    ssh_upgrade::ssh_upgrade_test::in_home,
};

/// Runs scripts in `sh` with HOME in a temporary folder.
struct LocalSh {
    home: PathBuf,
    signs_in: bool,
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
        let mut child = Command::new("sh").arg("-s").env("HOME", &self.home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), let_in: LetIn::OnlyKey, ..Output::default() })
    }

    fn start(&self, _target: &Target, command: OurCommand, input: Zeroizing<Vec<u8>>, _timeout: Duration) -> Reached<Words> {
        let (code, printed) = in_home(&self.home, &command.text(), &input);
        Reached::Ran { code, printed }
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

fn sh(home: &Path, signs_in: bool) -> LocalSh {
    LocalSh { home: home.to_path_buf(), signs_in, scripts: Mutex::new(Vec::new()) }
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
    let password = sh(home.path(), true);
    let key = sh(home.path(), true);
    first_login(&password, &key, &target(), LINE, &Limits::default()).unwrap();
    let authorized = std::fs::read_to_string(home.path().join(".ssh/authorized_keys")).unwrap();
    assert!(authorized.contains(LINE));
    assert_eq!(key.scripts.lock().unwrap().len(), 1, "the key signed in once");
    // a wrong password: nothing more is tried
    let denied = sh(home.path(), false);
    let unused = sh(home.path(), true);
    assert_eq!(first_login(&denied, &unused, &target(), LINE, &Limits::default()).unwrap_err().key, "azworkspace-ssh-denied");
    assert!(unused.scripts.lock().unwrap().is_empty());
    // the key does not sign in afterwards
    let key_fails = sh(home.path(), false);
    assert_eq!(first_login(&password, &key_fails, &target(), LINE, &Limits::default()).unwrap_err().key, "azworkspace-ssh-denied");
}
