//! The move of a server's sign-in to the hybrid key. The scripts run for real with `sh` against a
//! folder of the test that stands in for the server's home folder.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_storage::testing::TempDir;

use crate::{
    checks::Level,
    key_store::{KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::{HostKey, LetIn, Output, SshTransport, Target},
    ssh_keys::{generate_in_store, KeyRef},
    ssh_upgrade::{add_line_script, auth_check, remove_line, remove_line_script, test_key, test_sign_in, upgrade_to_hybrid},
    words::{Outcome, Words},
};

/// A "server" that runs each script with `sh` in a home folder of the test, and counts them.
struct LocalSh {
    home: PathBuf,
    scripts: Mutex<Vec<String>>,
    signs_in: bool,
    let_in: LetIn,
}

impl LocalSh {
    fn new(home: &Path, signs_in: bool) -> LocalSh {
        LocalSh { home: home.to_path_buf(), scripts: Mutex::new(Vec::new()), signs_in, let_in: LetIn::OnlyKey }
    }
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
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), let_in: self.let_in.clone(), ..Output::default() })
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

fn authorized(home: &Path) -> String {
    fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap_or_default()
}

fn ed25519(store: &MemoryKeyStore) -> KeyRef {
    generate_in_store(store, "server").unwrap()
}

#[test]
fn a_line_is_added_once_and_without_the_comment_it_came_with() {
    let home = TempDir::new("auth-add");
    let ssh = LocalSh::new(home.path(), true);
    let store = MemoryKeyStore::new();
    let key = ed25519(&store);
    let line = format!("{} somebody@laptop", key.public_line.as_deref().unwrap().rsplit_once(' ').unwrap().0);
    let first = ssh.run(&target(), &add_line_script(&line).unwrap(), Duration::from_secs(5)).unwrap();
    let second = ssh.run(&target(), &add_line_script(&line).unwrap(), Duration::from_secs(5)).unwrap();
    assert_eq!((first.stdout.trim(), second.stdout.trim()), ("AZ-KEY=added", "AZ-KEY=there"));
    let text = authorized(home.path());
    assert_eq!(text.lines().count(), 1);
    assert!(text.ends_with(" azlin-workspace\n") && !text.contains("somebody"));
}

#[test]
fn a_line_that_could_run_in_the_script_is_refused() {
    for line in ["ssh-ed25519 AAAAC3Nza'$(reboot)' x", "ssh-ed25519' AAAAC3NzaC1lZDI1NTE5AAAAIK3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM", "", &"A".repeat(9000)] {
        assert!(add_line_script(line).is_err(), "{line}");
    }
}

#[test]
fn the_old_line_goes_only_while_the_kept_one_is_there() {
    let home = TempDir::new("auth-remove");
    let ssh = LocalSh::new(home.path(), true);
    let store = MemoryKeyStore::new();
    let (old, keep, other) = (ed25519(&store), ed25519(&store), ed25519(&store));
    let (old_line, keep_line, other_line) = (old.public_line.unwrap(), keep.public_line.unwrap(), other.public_line.unwrap());
    fs::create_dir_all(home.path().join(".ssh")).unwrap();
    // the old key twice, once with options before it, and a key of someone else
    fs::write(home.path().join(".ssh/authorized_keys"), format!("from=\"192.0.2.1\" {old_line}\n{other_line}\n{old_line}\n")).unwrap();
    let refused = ssh.run(&target(), &remove_line_script(&old_line, &keep_line).unwrap(), Duration::from_secs(5)).unwrap();
    assert_eq!((refused.code, refused.stdout.trim()), (3, "AZ-KEY=keep-missing"));
    assert_eq!(authorized(home.path()).lines().count(), 3);
    ssh.run(&target(), &add_line_script(&keep_line).unwrap(), Duration::from_secs(5)).unwrap();
    let removed = ssh.run(&target(), &remove_line_script(&old_line, &keep_line).unwrap(), Duration::from_secs(5)).unwrap();
    assert_eq!(removed.stdout.trim(), "AZ-KEY=removed");
    let text = authorized(home.path());
    let old_key = old_line.split_whitespace().nth(1).unwrap();
    assert!(!text.contains(old_key) && text.contains(other_line.split_whitespace().nth(1).unwrap()));
    assert_eq!(text.lines().count(), 2);
    assert!(remove_line_script(&old_line, &old_line).is_err());
}

#[test]
fn the_hybrid_key_becomes_the_key_only_after_it_signed_in() {
    let home = TempDir::new("auth-upgrade");
    let ssh: Arc<dyn SshTransport> = Arc::new(LocalSh::new(home.path(), true));
    let store = MemoryKeyStore::new();
    let current = ed25519(&store);
    ssh.run(&target(), &add_line_script(current.public_line.as_deref().unwrap()).unwrap(), Duration::from_secs(5)).unwrap();
    let connect = |_: &KeyRef| -> Outcome<Arc<dyn SshTransport>> { Ok(Arc::clone(&ssh)) };
    let new = upgrade_to_hybrid(ssh.as_ref(), &target(), &current, &store, &connect, &Limits::default()).unwrap();
    assert_eq!(new.algorithm, "ssh-mldsa44-ed25519");
    assert_eq!(new.label, "server-pq");
    assert!(store.get(&new.store_name().unwrap()).unwrap().is_some());
    let text = authorized(home.path());
    assert!(text.lines().any(|l| l.starts_with("ssh-mldsa44-ed25519 ")) && text.lines().any(|l| l.starts_with("ssh-ed25519 ")));
    // the person removes the Ed25519 line later, signed in with the hybrid key
    remove_line(ssh.as_ref(), &target(), &current, &new, &Limits::default()).unwrap();
    assert!(authorized(home.path()).lines().all(|l| l.starts_with("ssh-mldsa44-ed25519 ")));
}

#[test]
fn a_hybrid_key_that_does_not_sign_in_leaves_no_trace() {
    let home = TempDir::new("auth-upgrade-fail");
    let ssh: Arc<dyn SshTransport> = Arc::new(LocalSh::new(home.path(), true));
    let refusing: Arc<dyn SshTransport> = Arc::new(LocalSh::new(home.path(), false));
    let store = MemoryKeyStore::new();
    let current = ed25519(&store);
    ssh.run(&target(), &add_line_script(current.public_line.as_deref().unwrap()).unwrap(), Duration::from_secs(5)).unwrap();
    let connect = |_: &KeyRef| -> Outcome<Arc<dyn SshTransport>> { Ok(Arc::clone(&refusing)) };
    let words = upgrade_to_hybrid(ssh.as_ref(), &target(), &current, &store, &connect, &Limits::default()).unwrap_err();
    assert_eq!(words.key, "azworkspace-ssh-hybrid-not-taken");
    assert_eq!(words.get("reason"), Some("azworkspace-ssh-denied"));
    assert_eq!(store.names().len(), 1, "only the Ed25519 key is kept");
    let text = authorized(home.path());
    assert_eq!(text.lines().count(), 1);
    assert!(text.starts_with("ssh-ed25519 "));
    assert!(test_sign_in(refusing.as_ref(), &target(), &Limits::default()).is_err());
}

#[test]
fn the_check_names_the_key_type_and_the_exception() {
    let store = MemoryKeyStore::new();
    let classical = ed25519(&store);
    let hybrid = KeyRef { algorithm: "ssh-mldsa44-ed25519".to_string(), ..classical.clone() };
    let ok = auth_check(&hybrid, "OpenSSH_10.6p1");
    assert_eq!((ok.id.as_str(), ok.level, ok.words.key.as_str()), ("auth-key", Level::Ok, "azworkspace-check-auth-hybrid"));
    let old = auth_check(&classical, "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5");
    assert_eq!((old.id.as_str(), old.level, old.words.key.as_str()), ("auth-key-classical", Level::Ok, "azworkspace-check-auth-classical"));
    assert_eq!(old.words.get("version"), Some("9.6"));
    let can = auth_check(&classical, "OpenSSH_10.6p2");
    assert_eq!((can.level, can.words.key.as_str()), (Level::Warn, "azworkspace-check-auth-can-upgrade"));
    assert_eq!(auth_check(&classical, "").level, Level::Ok);
}

/// The file ended without a new line: the new key became a part of the line before it, and taking it back took the old key with it.
#[test]
fn a_file_whose_last_line_has_no_end_keeps_that_line() {
    let store = MemoryKeyStore::new();
    let (old, new) = (ed25519(&store).public_line.unwrap(), ed25519(&store).public_line.unwrap());
    let blob = |line: &str| line.split_whitespace().nth(1).unwrap().to_string();
    let bare = old.rsplit_once(' ').unwrap().0.to_string();
    for last in [old.clone(), bare] {
        let home = TempDir::new("auth-no-end");
        let ssh = LocalSh::new(home.path(), true);
        fs::create_dir_all(home.path().join(".ssh")).unwrap();
        fs::write(home.path().join(".ssh/authorized_keys"), &last).unwrap();
        let run = |script: String| ssh.run(&target(), &script, Duration::from_secs(5)).unwrap().stdout.trim().to_string();
        assert_eq!(run(add_line_script(&new).unwrap()), "AZ-KEY=added");
        let text = authorized(home.path());
        assert!(text.lines().count() == 2 && text.lines().next() == Some(last.as_str()) && text.lines().nth(1).unwrap().contains(&blob(&new)), "{text}");
        assert_eq!(run(remove_line_script(&new, &old).unwrap()), "AZ-KEY=removed");
        assert_eq!(authorized(home.path()).trim_end(), last);
        assert_eq!(fs::read_dir(home.path().join(".ssh")).unwrap().count(), 1, "nothing is left beside the file");
    }
}

#[test]
fn a_line_that_holds_both_keys_is_not_touched() {
    let store = MemoryKeyStore::new();
    let (old, new) = (ed25519(&store).public_line.unwrap(), ed25519(&store).public_line.unwrap());
    let home = TempDir::new("auth-glued");
    let ssh = LocalSh::new(home.path(), true);
    fs::create_dir_all(home.path().join(".ssh")).unwrap();
    let glued = format!("{old}{new}\n");
    fs::write(home.path().join(".ssh/authorized_keys"), &glued).unwrap();
    let refused = ssh.run(&target(), &remove_line_script(&new, &old).unwrap(), Duration::from_secs(5)).unwrap();
    assert_eq!((refused.code, refused.stdout.trim()), (4, "AZ-KEY=one-line"));
    assert_eq!(authorized(home.path()), glued);
}

/// The config of ssh may name a second key for the host: somebody was signed in, but not with the key that is tested.
#[test]
fn the_test_of_a_key_passes_with_that_key_only() {
    let home = TempDir::new("auth-which");
    let store = MemoryKeyStore::new();
    let (tested, other) = (ed25519(&store), ed25519(&store));
    let line = tested.public_line.unwrap();
    let passes = |let_in: LetIn| {
        let ssh = LocalSh { let_in, ..LocalSh::new(home.path(), true) };
        assert!(test_sign_in(&ssh, &target(), &Limits::default()).is_ok());
        test_key(&ssh, &target(), &line, &Limits::default()).is_ok()
    };
    assert!(passes(LetIn::Key(tested.fingerprint.unwrap())) && passes(LetIn::OnlyKey));
    assert!(!passes(LetIn::Key(other.fingerprint.unwrap())) && !passes(LetIn::NotSaid));
}
