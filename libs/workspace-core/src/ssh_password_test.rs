use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    io::Write,
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    key_store::MemoryKeyStore,
    ssh::{HostKey, LetIn, Output, SignInWay},
};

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

impl PasswordWay for LocalSh {
    fn again_with(&self, _password: &Secret) -> Box<dyn PasswordWay> {
        Box::new(sh(&self.home, self.signs_in, self.answer))
    }

    fn renew(&self, _target: &Target, _new: &Secret, _timeout: Duration) -> Outcome<()> {
        panic!("this server wants no new password")
    }
}

/// What the first sign-in says, with an empty key store.
fn login(password: &dyn PasswordWay, key: &dyn SshTransport) -> Outcome<FirstIn> {
    first_login(password, key, &MemoryKeyStore::new(), &target(), LINE, &Limits::default())
}

fn sh(home: &Path, signs_in: bool, answer: Option<(&'static str, &'static str)>) -> LocalSh {
    LocalSh { home: home.to_path_buf(), signs_in, answer, scripts: Mutex::new(Vec::new()) }
}

fn target() -> Target {
    Target { host: "203.0.113.8".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

const LINE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGk2Qm7Xv0cD9fT1pL3sH8nW4eRzY6uJ5aB2xKq7NtVo";

/// A server that answers every script with this, or refuses the sign-in, and names these ways to sign in.
#[derive(Clone)]
struct Says(Result<Output, Words>, Offers);

impl PasswordWay for Says {
    fn again_with(&self, _password: &Secret) -> Box<dyn PasswordWay> {
        Box::new(self.clone())
    }

    fn renew(&self, target: &Target, _new: &Secret, _timeout: Duration) -> Outcome<()> {
        Err(with_target("azworkspace-ssh-password-expired", target))
    }
}

impl SshTransport for Says {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        self.0.clone()
    }

    fn offers(&self, _target: &Target) -> Outcome<Offers> {
        Ok(self.1.clone())
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

#[test]
fn a_password_that_is_wrong_or_too_old_is_said_as_that() {
    let expired = Output { code: 1, stderr: "WARNING: Your password has expired.\nPassword change required but no TTY available.\n".to_string(), ..Output::default() };
    let refused = || Err(Words::new("azworkspace-ssh-auth-failed"));
    for (says, offers, key) in [
        (refused(), Offers::NotSaid, "azworkspace-ssh-password-refused"),
        (refused(), Offers::Ways(vec![SignInWay::Key, SignInWay::Questions]), "azworkspace-ssh-password-refused"),
        (refused(), Offers::Ways(vec![SignInWay::Key]), "azworkspace-ssh-keys-only"),
        (Ok(expired), Offers::NotSaid, "azworkspace-ssh-password-expired"),
        (Err(Words::new("azworkspace-ssh-unreachable")), Offers::NotSaid, "azworkspace-ssh-unreachable"),
    ] {
        let server = Says(says, offers);
        let store = MemoryKeyStore::new();
        let words = first_login(&server, &server, &store, &target(), LINE, &Limits::default()).unwrap_err();
        assert_eq!(words.key, key);
        assert!(kept_password(&store, &target()).is_err(), "no password is kept that the server did not take");
    }
}

#[test]
fn the_password_puts_the_key_there_and_the_key_is_tested() {
    let home = TempDir::new("pw-first");
    let password = sh(home.path(), true, None);
    let key = sh(home.path(), true, None);
    assert_eq!(login(&password, &key).unwrap(), FirstIn::KeyAdded);
    let authorized = std::fs::read_to_string(home.path().join(".ssh/authorized_keys")).unwrap();
    assert!(authorized.contains(LINE));
    assert_eq!(key.scripts.lock().unwrap().len(), 1, "the key signed in once");
    // a wrong password: nothing more is tried
    let denied = sh(home.path(), false, None);
    let unused = sh(home.path(), true, None);
    assert_eq!(login(&denied, &unused).unwrap_err().key, "azworkspace-ssh-denied");
    assert!(unused.scripts.lock().unwrap().is_empty());
    // the key does not sign in afterwards
    let key_fails = sh(home.path(), false, None);
    assert_eq!(login(&password, &key_fails).unwrap_err().key, "azworkspace-ssh-denied");
}

#[test]
fn password_sign_in_is_turned_off_only_after_the_key_worked() {
    let home = TempDir::new("pw-off");
    let off = sh(home.path(), true, Some(("00-azlin-no-password", "AZ-PW=off\n")));
    turn_off_password(&off, &target(), &Limits::default()).unwrap();
    let scripts = off.scripts.lock().unwrap().clone();
    assert_eq!(scripts.len(), 3);
    assert!(scripts[0].contains("AZ-SIGNED-IN") && scripts[2].contains("AZ-SIGNED-IN"), "the key is tested first, and once more at the end");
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
    assert!(s.contains("! off passwordauthentication || ! off kbdinteractiveauthentication"), "both ways");
    assert!(s.find("-t >/dev/null").unwrap() < s.find("reload()").unwrap());
    // the shell reads it
    let status = Command::new("sh").args(["-n", "-c", s]).status().unwrap();
    assert!(status.success());
    let status = Command::new("sh").args(["-n", "-c", PASSWORD_ON_SCRIPT]).status().unwrap();
    assert!(status.success());
}

#[test]
fn a_server_that_still_takes_a_password_is_not_called_closed() {
    let off = Output { code: 0, stdout: "AZ-SIGNED-IN=1\nAZ-PW=off\n".to_string(), ..Output::default() };
    for (ways, open) in [(vec![SignInWay::Key], false), (vec![SignInWay::Key, SignInWay::Questions], true), (vec![SignInWay::Key, SignInWay::Password], true), (vec![SignInWay::Nothing], true)] {
        let answer = turn_off_password(&Says(Ok(off.clone()), Offers::Ways(ways)), &target(), &Limits::default());
        assert_eq!(answer.err().map(|words| words.key), open.then(|| "azworkspace-password-off-still-offered".to_string()));
    }
}

#[test]
fn a_made_password_can_be_typed_on_any_keyboard_and_is_another_one_each_time() {
    let (one, two) = (make_password().unwrap(), make_password().unwrap());
    assert!(one != two);
    for text in [one.expose(), two.expose()] {
        assert_eq!(text.len(), 27);
        assert!(text.bytes().all(|b| b == b'.' || LETTERS.contains(&b)));
        // z and y change places between keyboards, and these look like each other
        assert!(!text.contains(['y', 'z', 'Y', 'Z', 'l', 'I', 'O', '0', '1']));
    }
}

#[test]
fn the_questions_of_passwd_are_answered_and_nothing_else_is() {
    for (user, talk) in [
        ("ubuntu", vec![("Changing password for ubuntu.\r\nCurrent password: ", Reply::Old), ("\r\nNew password: ", Reply::New), ("\r\nRetype new password: ", Reply::New), ("\r\npasswd: password updated successfully\r\n", Reply::Wait)]),
        ("root", vec![("New pass", Reply::Wait), ("word: ", Reply::New), ("\r\nRetype new password: ", Reply::New)]),
        ("root", vec![("Geben Sie ein neues Passwort ein: ", Reply::New), ("\r\nGeben Sie das neue Passwort erneut ein: ", Reply::New)]),
        ("ubuntu", vec![("Aktuelles Passwort: ", Reply::Old), ("\r\nNeues Passwort: ", Reply::New), ("\r\nNeues Passwort erneut eingeben: ", Reply::New)]),
    ] {
        let mut dialog = Dialog::new(user);
        for (text, reply) in talk {
            assert_eq!(dialog.heard(text), reply, "{user}: {text}");
        }
        assert!(dialog.gave_new());
        assert_eq!(dialog.heard("\r\nNew password: "), Reply::GiveUp, "it was refused");
    }
    // the old password is said once
    let mut dialog = Dialog::new("ubuntu");
    assert_eq!((dialog.heard("Password: "), dialog.heard("\nCurrent password: ")), (Reply::Old, Reply::GiveUp));
}

#[test]
fn a_new_password_is_in_the_store_and_in_no_words() {
    let store = MemoryKeyStore::new();
    let server = |said: &str| Says(Ok(Output { code: 0, stdout: format!("AZ-SIGNED-IN=1\n{said}\n"), ..Output::default() }), Offers::NotSaid);
    new_password(&server("AZ-NEW=done"), &store, &target(), &Limits::default()).unwrap();
    let first = kept_password(&store, &target()).unwrap();
    // refused: the one that counts stays
    let words = new_password(&server("AZ-NEW=refused"), &store, &target(), &Limits::default()).unwrap_err();
    assert_eq!(words.key, "azworkspace-login-password-refused");
    assert!(kept_password(&store, &target()).unwrap() == first);
    // the server gave no answer: the new password is kept beside the old one
    let words = new_password(&server(""), &store, &target(), &Limits::default()).unwrap_err();
    assert_eq!(words.key, "azworkspace-login-password-failed");
    assert!(store.get(&format!("{}-next", password_name(&target()))).unwrap().is_some());
    assert!(!format!("{words:?}").contains(first.expose()));
    let status = Command::new("sh").args(["-n", "-c", NEW_PASSWORD_SCRIPT]).status().unwrap();
    assert!(status.success());
}
