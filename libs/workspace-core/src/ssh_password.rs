//! A server that has only a password (a fresh machine whose company mailed its root password): the
//! app signs in with the password once, puts the key there and tests a sign-in with the key. After
//! that test, and only then, it offers to turn password sign-in off (a drop-in file of sshd, checked
//! with `sshd -t` and `sshd -T` before it stays, looked at from outside after it, and taken back by the undo).
//!
//! The password of the e-mail is used for that one connection and kept nowhere. A server that wants a new one before it does anything gets
//! one that the app makes ([`first_login`]), and on a press a server gets a new one in place of the mailed one ([`new_password`]): the console
//! of the provider and `su` go on taking the mailed one otherwise. A password that the app makes is in the key store before the server hears of
//! it, goes to the server on the standard input of a script or as the answer to a question, and is in no argument, no log and no words.
//!
//! The host key comes before all of it: a transport sends nothing to a server whose key is not the one that was confirmed.

use std::time::Duration;

use crate::{
    key_store::KeyStore,
    limits::Limits,
    ssh::{validate, Offers, SshTransport, TakesPasswords, Target},
    ssh_upgrade::{add_line_script, test_key, test_sign_in},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The drop-in file that turns password sign-in off.
pub const DROP_IN: &str = "/etc/ssh/sshd_config.d/00-azlin-no-password.conf";

/// Turns password sign-in off. Answers `AZ-PW=off`, or the reason it did nothing (and left the
/// server as it was): `not-root`, `no-dropin` (sshd reads no `sshd_config.d`), `invalid` (sshd -t
/// refused the file), `reload-failed`, `still-on` (an earlier line of the config wins). Both ways that take a password have to be off:
/// `PasswordAuthentication`, and `KbdInteractiveAuthentication`, which asks for the same password as a question.
pub const PASSWORD_OFF_SCRIPT: &str = r#"set -u
f=/etc/ssh/sshd_config.d/00-azlin-no-password.conf
if [ "$(id -u)" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi
if ! $SUDO true 2>/dev/null; then echo 'AZ-PW=not-root'; exit 3; fi
if [ ! -d /etc/ssh/sshd_config.d ] || ! $SUDO grep -Eiq '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/' /etc/ssh/sshd_config; then echo 'AZ-PW=no-dropin'; exit 3; fi
SSHD=$(command -v sshd || echo /usr/sbin/sshd)
printf '# Written by AzWorkspace: sign-in with a key only.\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n' | $SUDO tee "$f.tmp" >/dev/null && $SUDO chmod 0644 "$f.tmp" && $SUDO mv "$f.tmp" "$f"
if ! $SUDO "$SSHD" -t >/dev/null 2>&1; then $SUDO rm -f "$f"; echo 'AZ-PW=invalid'; exit 4; fi
says=$($SUDO "$SSHD" -T 2>/dev/null)
off() { printf '%s\n' "$says" | grep -qix "$1 no"; }
if ! off passwordauthentication || ! off kbdinteractiveauthentication; then $SUDO rm -f "$f"; echo 'AZ-PW=still-on'; exit 6; fi
reload() { $SUDO systemctl reload ssh 2>/dev/null || $SUDO systemctl reload sshd 2>/dev/null || $SUDO service ssh reload 2>/dev/null || $SUDO service sshd reload 2>/dev/null; }
if ! reload >/dev/null 2>&1; then $SUDO rm -f "$f"; echo 'AZ-PW=reload-failed'; exit 5; fi
echo 'AZ-PW=off'
"#;

/// Takes the drop-in file away again: password sign-in is as the server had it.
pub const PASSWORD_ON_SCRIPT: &str = r#"set -u
f=/etc/ssh/sshd_config.d/00-azlin-no-password.conf
if [ "$(id -u)" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi
if ! $SUDO true 2>/dev/null; then echo 'AZ-PW=not-root'; exit 3; fi
$SUDO rm -f "$f"
($SUDO systemctl reload ssh 2>/dev/null || $SUDO systemctl reload sshd 2>/dev/null || $SUDO service ssh reload 2>/dev/null || $SUDO service sshd reload 2>/dev/null) >/dev/null 2>&1
echo 'AZ-PW=on'
"#;

/// Gives a user a new password. The line of the user is on the standard input of `chpasswd`, so no list of processes shows it.
const NEW_PASSWORD_SCRIPT: &str = r#"set -u
if [ "$(id -u)" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi
if ! $SUDO true 2>/dev/null; then echo 'AZ-NEW=not-root'; exit 3; fi
CHPASSWD=$(command -v chpasswd || echo /usr/sbin/chpasswd)
if $SUDO "$CHPASSWD" >/dev/null 2>&1 <<'AZ_END'
@@USER@@:@@PASSWORD@@
AZ_END
then echo 'AZ-NEW=done'; else echo 'AZ-NEW=refused'; exit 4; fi
"#;

/// The characters of a password that the app makes. The console of a provider is a keyboard whose layout nobody knows: these lie on the same
/// key with every layout of the languages of the app, and none looks like another one.
const LETTERS: &[u8] = b"abcdefghijkmnopqrstuvwxABCDEFGHJKLMNPQRSTUVWX23456789";
/// Four groups of six: about 137 bits.
const GROUPS: usize = 4;
const GROUP: usize = 6;

/// Makes a password.
///
/// # Errors
///
/// `azworkspace-ssh-random-failed` when the system gives no random bytes.
pub fn make_password() -> Outcome<Secret> {
    // the bytes that map to every letter equally often
    let fair = 256 - 256 % LETTERS.len();
    loop {
        let mut text = zeroize::Zeroizing::new(String::with_capacity(GROUPS * (GROUP + 1)));
        while text.len() < GROUPS * (GROUP + 1) - 1 {
            if text.len() % (GROUP + 1) == GROUP {
                text.push('.');
                continue;
            }
            let mut byte = [0u8; 1];
            getrandom::getrandom(&mut byte).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
            if usize::from(byte[0]) < fair {
                text.push(char::from(LETTERS[usize::from(byte[0]) % LETTERS.len()]));
            }
        }
        // a server may want one of each kind
        let has = |kind: fn(&u8) -> bool| text.as_bytes().iter().any(kind);
        if has(u8::is_ascii_lowercase) && has(u8::is_ascii_uppercase) && has(u8::is_ascii_digit) {
            return Ok(Secret::new(&text));
        }
    }
}

/// The password that a server gets next.
#[must_use]
pub enum Offered {
    New(Secret),
    /// It was offered before, and no answer came: the server may have it already.
    Again(Secret),
}

impl Offered {
    #[must_use]
    pub fn password(&self) -> &Secret {
        match self {
            Offered::New(password) | Offered::Again(password) => password,
        }
    }
}

/// The passwords that the app made for one login, by their names in the key store: the one that counts, and one that the server was not seen to take
/// yet. A new password is in the store before the server hears of it, so a connection that breaks in between locks nobody out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    now: String,
    next: String,
}

impl Kept {
    fn of(target: &Target) -> Kept {
        Kept::login(&target.user, &target.host, target.port)
    }

    /// The login of `user` at `host`. The port tells ssh and remote desktop apart: `22` and `3389`.
    #[must_use]
    pub fn login(user: &str, host: &str, port: u16) -> Kept {
        let now = format!("azlin-workspace-login-{user}-{host}-{port}");
        Kept { next: format!("{now}-next"), now }
    }

    /// The password that the server gets next. One from an earlier try that got no answer is taken again: the server may have it already.
    ///
    /// # Errors
    ///
    /// The words of the store; `azworkspace-ssh-random-failed`.
    pub fn offer(&self, store: &dyn KeyStore) -> Outcome<Offered> {
        if let Some(next) = store.get(&self.next)? {
            return Ok(Offered::Again(next));
        }
        let new = make_password()?;
        store.put(&self.next, &new)?;
        Ok(Offered::New(new))
    }

    /// The server took it.
    ///
    /// # Errors
    ///
    /// The words of the store.
    pub fn settle(&self, store: &dyn KeyStore, password: &Secret) -> Outcome<()> {
        store.put(&self.now, password)?;
        store.remove(&self.next)
    }

    /// The server refused it, and the one before still counts.
    ///
    /// # Errors
    ///
    /// The words of the store.
    pub fn withdraw(&self, store: &dyn KeyStore) -> Outcome<()> {
        store.remove(&self.next)
    }

    /// What may open the login, the likelier one first.
    ///
    /// # Errors
    ///
    /// The words of the store.
    pub fn passwords(&self, store: &dyn KeyStore) -> Outcome<Vec<Secret>> {
        Ok([store.get(&self.now)?, store.get(&self.next)?].into_iter().flatten().collect())
    }
}

/// The name in the key store of the password that the app made for the login of `target`.
#[must_use]
pub fn password_name(target: &Target) -> String {
    Kept::of(target).now
}

/// The password that the app made for the login of `target`.
///
/// # Errors
///
/// `azworkspace-login-password-none` when it made none; the words of the store.
pub fn kept_password(store: &dyn KeyStore, target: &Target) -> Outcome<Secret> {
    Kept::of(target).passwords(store)?.into_iter().next().ok_or_else(|| Words::new("azworkspace-login-password-none").arg("host", target.host.as_str()))
}

/// What a server wants with a question that hides the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The password as it is.
    Current,
    /// A new one, the first or the second time.
    New,
    /// The question says neither ("Password:").
    Something,
}

/// Reads such a question, in the languages a fresh server speaks.
#[must_use]
pub fn asked_for(question: &str) -> Asked {
    let question = question.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| question.contains(word));
    if has(&["new", "neu", "nouveau", "nuev", "nuov", "nieuw", "retype"]) {
        Asked::New
    } else if has(&["current", "old", "aktuell", "alte", "derzeit", "bisherig", "actuel", "actual", "attuale", "huidig"]) {
        Asked::Current
    } else {
        Asked::Something
    }
}

/// What to say to `passwd` on a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// It has not asked yet.
    Wait,
    Old,
    New,
    /// It asks more than it should: the new password was refused, or this is another program.
    GiveUp,
}

/// The talk with `passwd`, which a server runs in place of the command when a password has to be changed.
#[derive(Debug)]
pub struct Dialog {
    is_root: IsRoot,
    line: String,
    old: usize,
    new: usize,
}

/// Root is not asked for the password it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IsRoot {
    Yes,
    No,
}

/// The longest line of the terminal that is kept to be read.
const LINE_MAX: usize = 2000;

impl Dialog {
    #[must_use]
    pub fn new(user: &str) -> Dialog {
        Dialog { is_root: if user == "root" { IsRoot::Yes } else { IsRoot::No }, line: String::new(), old: 0, new: 0 }
    }

    /// The next piece of what the terminal shows.
    pub fn heard(&mut self, text: &str) -> Reply {
        for c in text.chars() {
            match c {
                '\n' | '\r' => self.line.clear(),
                c if self.line.len() < LINE_MAX => self.line.push(c),
                _ => {}
            }
        }
        // a question is a line without an end, and it ends with a colon
        if !self.line.trim_end().ends_with(':') {
            return Reply::Wait;
        }
        let asked = match (asked_for(&self.line), self.is_root, self.old + self.new) {
            (Asked::Something, IsRoot::No, 0) => Asked::Current,
            (Asked::Something, IsRoot::Yes | IsRoot::No, _) => Asked::New,
            (asked @ (Asked::Current | Asked::New), _, _) => asked,
        };
        self.line.clear();
        match asked {
            Asked::Current if self.old == 0 && self.new == 0 => {
                self.old += 1;
                Reply::Old
            }
            Asked::New if self.new < 2 => {
                self.new += 1;
                Reply::New
            }
            Asked::Current | Asked::New | Asked::Something => Reply::GiveUp,
        }
    }

    /// Whether it asked for the new password twice.
    #[must_use]
    pub fn gave_new(&self) -> bool {
        self.new == 2
    }
}

/// A transport that signs in with a password.
pub trait PasswordWay: SshTransport {
    /// The same transport with another password.
    fn again_with(&self, password: &Secret) -> Box<dyn PasswordWay>;

    /// Signs in to a server that wants a new password first, and gives it `new`.
    ///
    /// # Errors
    ///
    /// The words of the connection; `azworkspace-ssh-password-expired` when the server did not take the new one.
    fn renew(&self, target: &Target, new: &Secret, timeout: Duration) -> Outcome<()>;
}

/// How the key got in.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstIn {
    /// With the password, which stays as it was.
    KeyAdded,
    /// The password had to be changed first: the new one is in the key store.
    Renewed,
    /// The server lets the key in already, and did not take the password.
    KeyWasThere,
}

/// What a server did with the key that a password should put there.
enum Put {
    Done,
    /// It wants a new password first.
    Expired,
    /// It did not take the password.
    Refused(Words),
}

fn marker<'a>(stdout: &'a str, name: &str) -> Option<&'a str> {
    stdout.lines().rev().find_map(|l| l.trim().strip_prefix(name))
}

fn with_target(key: &str, target: &Target) -> Words {
    Words::new(key).arg("host", target.host.as_str()).arg("user", target.user.as_str())
}

fn put_key(password: &dyn PasswordWay, target: &Target, public_line: &str, limits: &Limits) -> Outcome<Put> {
    let out = match password.run(target, &add_line_script(public_line)?, Duration::from_secs(limits.command_seconds)) {
        Ok(out) => out,
        Err(words) => {
            return match words.key.as_str() {
                "azworkspace-ssh-auth-failed" => Ok(Put::Refused(why_refused(password, target))),
                "azworkspace-ssh-password-expired" => Ok(Put::Expired),
                _ => Err(words),
            }
        }
    };
    // a company that mails a root password has it changed at the first sign-in: such a server runs nothing before that
    if [&out.stderr, &out.stdout].iter().any(|text| text.contains("Password change required") || text.contains("password has expired")) {
        return Ok(Put::Expired);
    }
    if matches!(marker(&out.stdout, "AZ-KEY="), Some("added" | "there")) {
        Ok(Put::Done)
    } else {
        Err(Words::new("azworkspace-ssh-key-add-failed").arg("host", target.host.as_str()).arg("code", out.code))
    }
}

/// A server that takes no password at all is told apart from a wrong one.
fn why_refused(password: &dyn PasswordWay, target: &Target) -> Words {
    // drop: the password was refused, and why it was is a better sentence only when the server says it
    match password.offers(target).unwrap_or(Offers::NotSaid).takes_passwords() {
        TakesPasswords::No => with_target("azworkspace-ssh-keys-only", target),
        TakesPasswords::Yes | TakesPasswords::NotSaid => with_target("azworkspace-ssh-password-refused", target),
    }
}

/// How often and how long the app waits for a server that reads its config again.
const RELOAD_TRIES: usize = 10;
const RELOAD_WAIT: Duration = Duration::from_millis(500);

/// The first sign-in with the password: puts `public_line` into `authorized_keys`, then signs in
/// with the key (`key_ssh`) to show it works. A server that wants a new password first gets one, which is in `store` from before that.
///
/// # Errors
///
/// The words of the connection; `azworkspace-ssh-password-refused` when the server did not take the password, `azworkspace-ssh-keys-only` when it
/// takes none; `azworkspace-ssh-password-expired` when it wants a new one and took none of ours; `azworkspace-ssh-key-add-failed`; or the words of
/// the key's test. Password sign-in is as it was after each of them.
pub fn first_login(password: &dyn PasswordWay, key_ssh: &dyn SshTransport, store: &dyn KeyStore, target: &Target, public_line: &str, limits: &Limits) -> Outcome<FirstIn> {
    let first_in = match put_key(password, target, public_line, limits)? {
        Put::Done => FirstIn::KeyAdded,
        Put::Expired => {
            renew_expired(password, store, target, public_line, limits)?;
            FirstIn::Renewed
        }
        Put::Refused(words) => {
            if test_key(key_ssh, target, public_line, limits).is_ok() {
                return Ok(FirstIn::KeyWasThere);
            }
            // the app may have given it a new one, and the person types the one of the e-mail
            match try_kept(password, store, target, public_line, limits)? {
                OwnPassword::Took => FirstIn::Renewed,
                OwnPassword::NoneTook => return Err(words),
            }
        }
    };
    test_key(key_ssh, target, public_line, limits)?;
    Ok(first_in)
}

/// Whether the server took a password that the app made for it.
enum OwnPassword {
    Took,
    NoneTook,
}

/// Puts the key there with one of the passwords that the app made for this login.
fn try_kept(password: &dyn PasswordWay, store: &dyn KeyStore, target: &Target, public_line: &str, limits: &Limits) -> Outcome<OwnPassword> {
    let kept = Kept::of(target);
    for own in kept.passwords(store)? {
        match put_key(password.again_with(&own).as_ref(), target, public_line, limits)? {
            Put::Done => {
                kept.settle(store, &own)?;
                return Ok(OwnPassword::Took);
            }
            Put::Expired | Put::Refused(_) => {}
        }
    }
    Ok(OwnPassword::NoneTook)
}

/// Gives the server a new password in place of the expired one, and puts the key there with it. That the new one signs in is the proof.
fn renew_expired(password: &dyn PasswordWay, store: &dyn KeyStore, target: &Target, public_line: &str, limits: &Limits) -> Outcome<()> {
    let (new, kept) = (make_password()?, Kept::of(target));
    store.put(&kept.next, &new)?;
    let said = password.renew(target, &new, Duration::from_secs(limits.command_seconds));
    // no answer now: the server may have taken it, and it stays in the store
    match put_key(password.again_with(&new).as_ref(), target, public_line, limits)? {
        Put::Done => kept.settle(store, &new),
        Put::Expired | Put::Refused(_) => {
            store.remove(&kept.next)?;
            Err(said.err().unwrap_or_else(|| with_target("azworkspace-ssh-password-expired", target)))
        }
    }
}

/// Gives the login of `target` a new password, over a sign-in with the key: the mailed one opens nothing any more. The new one is in `store`
/// from before the server hears of it.
///
/// # Errors
///
/// The words of the key's test, of the store or of the connection; `azworkspace-login-password-<reason>`.
pub fn new_password(key_ssh: &dyn SshTransport, store: &dyn KeyStore, target: &Target, limits: &Limits) -> Outcome<()> {
    // the name of the user goes into a script
    validate(target, limits)?;
    test_sign_in(key_ssh, target, limits)?;
    let (new, kept) = (make_password()?, Kept::of(target));
    store.put(&kept.next, &new)?;
    let script = Secret::from_string(NEW_PASSWORD_SCRIPT.replace("@@USER@@", &target.user).replace("@@PASSWORD@@", new.expose()));
    let out = key_ssh.run(target, script.expose(), Duration::from_secs(limits.command_seconds))?;
    let refused = |key: &str| Words::new(key).arg("host", target.host.as_str()).arg("code", out.code);
    match marker(&out.stdout, "AZ-NEW=") {
        Some("done") => kept.settle(store, &new),
        Some("not-root") => store.remove(&kept.next).and(Err(refused("azworkspace-login-password-not-root"))),
        Some("refused") => store.remove(&kept.next).and(Err(refused("azworkspace-login-password-refused"))),
        // nobody knows whether it was changed: both stay
        _ => Err(refused("azworkspace-login-password-failed")),
    }
}

/// Turns password sign-in off on the server, after a sign-in with the key worked in the same go. Then the key signs in once more, and the
/// server is asked from outside whether it still takes a password.
///
/// # Errors
///
/// The words of the key's test, or `azworkspace-password-off-<reason>`.
pub fn turn_off_password(key_ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    test_sign_in(key_ssh, target, limits)?;
    let out = key_ssh.run(target, PASSWORD_OFF_SCRIPT, Duration::from_secs(limits.command_seconds))?;
    match marker(&out.stdout, "AZ-PW=") {
        Some("off") => {
            sign_in_after_reload(key_ssh, target, limits)?;
            match key_ssh.offers(target)?.takes_passwords() {
                TakesPasswords::Yes => Err(Words::new("azworkspace-password-off-still-offered").arg("host", target.host.as_str())),
                // the config of the server was read back: both ways are off in it
                TakesPasswords::No | TakesPasswords::NotSaid => Ok(()),
            }
        }
        Some("not-root") => Err(Words::new("azworkspace-password-off-not-root").arg("host", target.host.as_str())),
        Some("no-dropin") => Err(Words::new("azworkspace-password-off-no-dropin").arg("host", target.host.as_str())),
        Some("invalid") => Err(Words::new("azworkspace-password-off-invalid").arg("host", target.host.as_str())),
        Some("still-on") => Err(Words::new("azworkspace-password-off-still-on").arg("host", target.host.as_str())),
        Some("reload-failed") => Err(Words::new("azworkspace-password-off-reload-failed").arg("host", target.host.as_str())),
        _ => Err(Words::new("azworkspace-password-off-failed").arg("host", target.host.as_str()).arg("code", out.code)),
    }
}

/// The key signs in to a server that has just read its config again. It closes its port for a moment then.
fn sign_in_after_reload(key_ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    for _ in 0..RELOAD_TRIES {
        match test_sign_in(key_ssh, target, limits) {
            Err(words) if matches!(words.key.as_str(), "azworkspace-ssh-refused" | "azworkspace-ssh-failed") => std::thread::sleep(RELOAD_WAIT),
            answer => return answer,
        }
    }
    test_sign_in(key_ssh, target, limits)
}

/// Undo: password sign-in as the server had it.
///
/// # Errors
///
/// The words of the connection, or `azworkspace-password-off-failed`.
pub fn turn_on_password(key_ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    let out = key_ssh.run(target, PASSWORD_ON_SCRIPT, Duration::from_secs(limits.command_seconds))?;
    match marker(&out.stdout, "AZ-PW=") {
        Some("on") => Ok(()),
        Some("not-root") => Err(Words::new("azworkspace-password-off-not-root").arg("host", target.host.as_str())),
        _ => Err(Words::new("azworkspace-password-off-failed").arg("host", target.host.as_str()).arg("code", out.code)),
    }
}

#[cfg(test)]
#[path = "ssh_password_test.rs"]
mod ssh_password_test;

#[cfg(all(test, target_os = "linux", feature = "russh"))]
#[path = "ssh_password_live_test.rs"]
mod ssh_password_live_test;
