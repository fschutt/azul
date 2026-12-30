//! The move of a server's sign-in to the hybrid key. The scripts run for real with `sh` against a
//! folder of the test that stands in for the server's home folder.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;
use zeroize::Zeroizing;

use crate::{
    checks::Level,
    key_store::{KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::{Account, Command as OurCommand, HostKey, LetIn, Output, Reached, SshTransport, Target},
    ssh_keys::{generate_in_store, KeyRef},
    ssh_upgrade::{auth_check, put_line, test_key, test_sign_in, upgrade_to_hybrid, ByShell, Came, KeyChange, KeyWay, Like},
    words::{Outcome, Words},
};

/// A "server" that runs each script and command with `sh` in a home folder of the test, and counts the scripts.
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

    fn start(&self, _target: &Target, command: OurCommand, input: Zeroizing<Vec<u8>>, _timeout: Duration) -> Reached<Words> {
        if !self.signs_in {
            return Reached::NotStarted(Words::new("azworkspace-ssh-denied"));
        }
        let (code, printed) = in_home(&self.home, &command.text(), &input);
        Reached::Ran { code, printed }
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

/// Runs the words of a command as a server does, with `home` as the home folder.
pub(crate) fn in_home(home: &Path, words: &str, input: &[u8]) -> (i32, Vec<u8>) {
    let mut child = Command::new("sh").args(["-c", words]).env("HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), out.stdout)
}

fn let_in(home: &Path, line: &str) -> String {
    let change = KeyChange::let_in(Account::Own, line, Like::NoKey).unwrap();
    let (code, printed) = in_home(home, &change.command().text(), change.input().as_bytes());
    assert_eq!(change.came(code, &printed), Came::Made);
    String::from_utf8(printed).unwrap().trim().to_string()
}

fn take_out(home: &Path, old: &str, keep: &str) -> Came {
    let change = KeyChange::take_out(old, keep).unwrap();
    let (code, printed) = in_home(home, &change.command().text(), change.input().as_bytes());
    change.came(code, &printed)
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

fn authorized(home: &Path) -> String {
    fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap_or_default()
}

/// The way of one key to a server of the test, which owns what [`ByShell`] borrows.
struct Way {
    ssh: LocalSh,
    target: Target,
    own: String,
    limits: Limits,
}

impl Way {
    fn of(key: &KeyRef, home: &Path, signs_in: bool) -> Way {
        Way { ssh: LocalSh::new(home, signs_in), target: target(), own: key.public_line.clone().unwrap(), limits: Limits::default() }
    }

    fn shell(&self) -> ByShell<'_> {
        ByShell { ssh: &self.ssh, target: &self.target, own: &self.own, limits: &self.limits }
    }
}

impl KeyWay for Way {
    fn let_in(&self, line: &str) -> Outcome<()> {
        self.shell().let_in(line)
    }

    fn signs_in(&self) -> Outcome<()> {
        self.shell().signs_in()
    }

    fn take_out(&self, old: &str) -> Outcome<()> {
        self.shell().take_out(old)
    }
}

fn ed25519(store: &MemoryKeyStore) -> KeyRef {
    generate_in_store(store, "server").unwrap()
}

#[test]
fn a_line_is_added_once_and_without_the_comment_it_came_with() {
    let home = TempDir::new("auth-add");
    let store = MemoryKeyStore::new();
    let key = ed25519(&store);
    let line = format!("{} somebody@laptop", key.public_line.as_deref().unwrap().rsplit_once(' ').unwrap().0);
    assert_eq!((let_in(home.path(), &line).as_str(), let_in(home.path(), &line).as_str()), ("added", "there"));
    let text = authorized(home.path());
    assert_eq!(text.lines().count(), 1);
    assert!(text.ends_with(" azlin-workspace\n") && !text.contains("somebody"));
}

#[test]
fn a_line_that_is_no_key_is_refused_before_a_server_is_asked() {
    for line in ["ssh-ed25519 AAAAC3Nza'$(reboot)' x", "ssh-ed25519' AAAAC3NzaC1lZDI1NTE5AAAAIK3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM", "", &"A".repeat(9000)] {
        assert!(KeyChange::let_in(Account::Own, line, Like::NoKey).is_err(), "{line}");
    }
    // an end of a line in the comment does not make one more line for the server
    let line = ed25519(&MemoryKeyStore::new()).public_line.unwrap();
    let change = KeyChange::let_in(Account::Own, &format!("{line}\nssh-ed25519 AAAA somebody"), Like::Line(&line)).map(|change| change.input().lines().count());
    assert!(matches!(change, Err(_) | Ok(3)), "{change:?}");
}

/// The app checks the lines, and the command is safe also without that: what comes in is data for it.
#[test]
fn nothing_that_comes_in_runs_on_the_server() {
    let old = ed25519(&MemoryKeyStore::new()).public_line.unwrap();
    for text in azlin_orders::testing::HOSTILE.iter().filter(|text| !text.is_empty() && !text.contains(['\n', '\0'])) {
        let home = TempDir::new("auth-hostile");
        in_home(home.path(), &OurCommand::let_key_in(Account::Own).text(), format!("{old}\n{old}\n").as_bytes());
        assert_eq!(in_home(home.path(), &OurCommand::let_key_in(Account::Own).text(), format!("{text}\n{text}\n").as_bytes()).0, 0, "{text:?}");
        assert!(authorized(home.path()).lines().any(|line| line == *text), "{text:?} is in the file as it came");
        assert_eq!(in_home(home.path(), &OurCommand::take_key_out().text(), format!("{text}\n{old}\n").as_bytes()), (0, b"removed\n".to_vec()), "{text:?}");
        assert_eq!(authorized(home.path()).trim_end(), old, "{text:?}");
        assert_eq!(in_home(home.path(), &OurCommand::let_key_in(Account::Own).text(), format!("ssh-x AAAA\nAAAA\n{text}\n").as_bytes()).0, 0, "{text:?}");
        assert_eq!(authorized(home.path()), format!("{old}\nssh-x AAAA\n"), "{text:?} is no key of the file");
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1, "{text:?} made something beside the folder .ssh");
    }
}

#[test]
fn a_new_key_may_do_no_more_than_the_one_that_signs_in() {
    let store = MemoryKeyStore::new();
    let [own, other, new] = [0; 3].map(|_| ed25519(&store).public_line.unwrap());
    let blob = |line: &str| line.split_whitespace().nth(1).unwrap().to_string();
    for (before, front) in [
        (format!("{own}\n"), ""),
        (format!("restrict {other}\nfrom=\"192.0.2.1\",restrict {own}\n"), "from=\"192.0.2.1\",restrict "),
        // blanks and what looks like the type inside of quotes, two blanks before the key, no end of the last line
        (format!("command=\"echo ssh-ed25519 $(date)\"  ssh-ed25519  {}", blob(&own)), "command=\"echo ssh-ed25519 $(date)\"  "),
        // a line that is switched off says nothing, and of two lines the first counts, as for the server
        (format!("#{own}\n  # {own}\nrestrict {own}\n{own}\n"), "restrict "),
        (format!("restrict {other}\n"), ""),
    ] {
        let home = TempDir::new("auth-like");
        fs::create_dir_all(home.path().join(".ssh")).unwrap();
        fs::write(home.path().join(".ssh/authorized_keys"), &before).unwrap();
        let change = KeyChange::let_in(Account::Own, &new, Like::Line(&own)).unwrap();
        let (code, printed) = in_home(home.path(), &change.command().text(), change.input().as_bytes());
        assert_eq!(change.came(code, &printed), Came::Made);
        assert_eq!(authorized(home.path()), format!("{}\n{front}ssh-ed25519 {} azlin-workspace\n", before.trim_end(), blob(&new)));
    }
}

#[test]
fn the_old_line_goes_only_while_the_kept_one_is_there() {
    let home = TempDir::new("auth-remove");
    let store = MemoryKeyStore::new();
    let (old, keep, other) = (ed25519(&store), ed25519(&store), ed25519(&store));
    let (old_line, keep_line, other_line) = (old.public_line.unwrap(), keep.public_line.unwrap(), other.public_line.unwrap());
    fs::create_dir_all(home.path().join(".ssh")).unwrap();
    // the old key twice, once with options before it, and a key of someone else
    fs::write(home.path().join(".ssh/authorized_keys"), format!("from=\"192.0.2.1\" {old_line}\n{other_line}\n{old_line}\n")).unwrap();
    assert_eq!(take_out(home.path(), &old_line, &keep_line), Came::Not { code: 3 });
    assert_eq!(authorized(home.path()).lines().count(), 3);
    let_in(home.path(), &keep_line);
    assert_eq!(take_out(home.path(), &old_line, &keep_line), Came::Made);
    let text = authorized(home.path());
    let old_key = old_line.split_whitespace().nth(1).unwrap();
    assert!(!text.contains(old_key) && text.contains(other_line.split_whitespace().nth(1).unwrap()));
    assert_eq!(text.lines().count(), 2);
    assert!(KeyChange::take_out(&old_line, &old_line).is_err());
}

#[test]
fn the_hybrid_key_becomes_the_key_only_after_it_signed_in() {
    let home = TempDir::new("auth-upgrade");
    let store = MemoryKeyStore::new();
    let current = ed25519(&store);
    let old_way = Way::of(&current, home.path(), true);
    old_way.let_in(&old_way.own).unwrap();
    let with = |key: &KeyRef| -> Box<dyn KeyWay> { Box::new(Way::of(key, home.path(), true)) };
    let new = upgrade_to_hybrid(&old_way, "web", &current, &store, &with).unwrap();
    assert_eq!(new.algorithm, "ssh-mldsa44-ed25519");
    assert_eq!(new.label, "server-pq");
    assert!(store.get(&new.store_name().unwrap()).unwrap().is_some());
    let text = authorized(home.path());
    assert!(text.lines().any(|l| l.starts_with("ssh-mldsa44-ed25519 ")) && text.lines().any(|l| l.starts_with("ssh-ed25519 ")));
    // the person removes the Ed25519 line later, signed in with the hybrid key
    with(&new).take_out(&old_way.own).unwrap();
    assert!(authorized(home.path()).lines().all(|l| l.starts_with("ssh-mldsa44-ed25519 ")));
}

#[test]
fn a_hybrid_key_that_does_not_sign_in_leaves_no_trace() {
    let home = TempDir::new("auth-upgrade-fail");
    let store = MemoryKeyStore::new();
    let current = ed25519(&store);
    let old_way = Way::of(&current, home.path(), true);
    put_line(&old_way.ssh, &target(), &old_way.own, Like::NoKey, &Limits::default()).unwrap();
    let with = |key: &KeyRef| -> Box<dyn KeyWay> { Box::new(Way::of(key, home.path(), false)) };
    let words = upgrade_to_hybrid(&old_way, "web", &current, &store, &with).unwrap_err();
    assert_eq!(words.key, "azworkspace-ssh-hybrid-not-taken");
    assert_eq!(words.get("reason"), Some("azworkspace-ssh-denied"));
    assert_eq!(store.names().len(), 1, "only the Ed25519 key is kept");
    let text = authorized(home.path());
    assert_eq!(text.lines().count(), 1);
    assert!(text.starts_with("ssh-ed25519 "));
    assert!(test_sign_in(&LocalSh::new(home.path(), false), &target(), &Limits::default()).is_err());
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
        fs::create_dir_all(home.path().join(".ssh")).unwrap();
        fs::write(home.path().join(".ssh/authorized_keys"), &last).unwrap();
        assert_eq!(let_in(home.path(), &new), "added");
        let text = authorized(home.path());
        assert!(text.lines().count() == 2 && text.lines().next() == Some(last.as_str()) && text.lines().nth(1).unwrap().contains(&blob(&new)), "{text}");
        assert_eq!(take_out(home.path(), &new, &old), Came::Made);
        assert_eq!(authorized(home.path()).trim_end(), last);
        assert_eq!(fs::read_dir(home.path().join(".ssh")).unwrap().count(), 1, "nothing is left beside the file");
    }
}

#[test]
fn a_line_that_holds_both_keys_is_not_touched() {
    let store = MemoryKeyStore::new();
    let (old, new) = (ed25519(&store).public_line.unwrap(), ed25519(&store).public_line.unwrap());
    let home = TempDir::new("auth-glued");
    fs::create_dir_all(home.path().join(".ssh")).unwrap();
    let glued = format!("{old}{new}\n");
    fs::write(home.path().join(".ssh/authorized_keys"), &glued).unwrap();
    assert_eq!(take_out(home.path(), &new, &old), Came::Not { code: 4 });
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
