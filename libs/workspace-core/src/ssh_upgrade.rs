//! The sign-in key of a server moves to the strongest type the server takes.
//!
//! A provider's page and its programming interface take an Ed25519 key, and almost no server takes
//! a post-quantum key today: only OpenSSH 10.6 and newer take `ssh-mldsa44-ed25519`. So a server is
//! added with an Ed25519 key, and the first look at it (the host check) reads its OpenSSH version.
//! When the server takes the hybrid, [`upgrade_to_hybrid`] makes a hybrid key in the key store, puts
//! its public line into the server's `authorized_keys` over the Ed25519 connection, and signs in
//! with the hybrid key alone. Only a sign-in that worked makes it the key of the server; the Ed25519
//! line stays on the server until the person removes it, behind a confirmation.
//! A server that cannot take the hybrid keeps Ed25519 and says so in [`auth_check`]: a named
//! exception, never a silent one.

use std::time::Duration;

use azul_crypto::registry::SUITE_COMPAT_SSH_MLDSA44_ED25519;
use zeroize::Zeroizing;

use crate::{
    checks::{Check, Level},
    key_store::KeyStore,
    limits::Limits,
    ssh::{Account, Command, Door, Output, Reached, SshTransport, Target},
    ssh_keys::{blob_of_line, generate_in_store_as, is_post_quantum, openssh_takes_hybrid, openssh_version, KeyRef},
    words::{Outcome, Words},
};

/// How long one of the small commands here may take.
const SCRIPT_SECONDS: u64 = 60;
/// The longest public line that is taken (a hybrid line is about 1.9 KB).
const LINE_BYTES: usize = 8 * 1024;

/// The base64 key of a public line, checked to be plain base64: one word, without a line break.
fn plain_key(line: &str) -> Outcome<String> {
    let invalid = || Words::new("azworkspace-ssh-key-invalid");
    if line.len() > LINE_BYTES {
        return Err(invalid());
    }
    blob_of_line(line)?;
    let key = line.split_whitespace().find(|t| t.len() > 40 && t.starts_with("AAAA")).ok_or_else(invalid)?;
    if key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=') {
        Ok(key.to_string())
    } else {
        Err(invalid())
    }
}

/// The type and the key of a public line, without its comment.
pub(crate) fn key_words(line: &str) -> Outcome<(&str, String)> {
    let key = plain_key(line)?;
    let kind = line.split_whitespace().next().unwrap_or_default();
    if kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'@' || b == b'.') {
        Ok((kind, key))
    } else {
        Err(Words::new("azworkspace-ssh-key-invalid"))
    }
}

/// What goes into `authorized_keys`.
fn bare_line(line: &str) -> Outcome<String> {
    key_words(line).map(|(kind, key)| format!("{kind} {key} azlin-workspace"))
}

/// A change to the file of the SSH keys of an account on a server. The server starts a constant command, and the keys go to its standard input, so a
/// key is never a part of a text that a shell reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyChange {
    command: Command,
    /// The lines that this [`Door`] reads.
    input: String,
}

/// Whose options a new key gets: `from="192.0.2.1"` and the like stand before a key in the file and say what it may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Like<'a> {
    /// Those of the key of this public line. It is the one that signs in for the change.
    Line(&'a str),
    /// None: a password signed in, or it is the first key of an account.
    NoKey,
}

/// What came of a [`KeyChange`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// The file is as it was asked for, now or already before.
    Made,
    /// The command ended with this code. A key that was to go out is still there.
    Not { code: i32 },
}

impl KeyChange {
    /// `line` goes into the file of `account`, once: when its key is there already, nothing changes.
    /// The options of the key `like` are put before it.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-key-invalid` for a line that is no public key, also when it is the one of `like`.
    pub fn let_in(account: Account, line: &str, like: Like<'_>) -> Outcome<KeyChange> {
        let like = match like {
            Like::Line(own) => key_words(own).map(|(kind, key)| format!("{kind} {key}"))?,
            Like::NoKey => String::new(),
        };
        Ok(KeyChange { command: Command::let_key_in(account), input: format!("{}\n{}\n{like}\n", bare_line(line)?, plain_key(line)?) })
    }

    /// Every line with the key of `old` goes out of the file of the account that signs in, only while a line with the key of `keep` is there. So the
    /// server never ends without the key that signed in.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-key-invalid` for a line that is no public key, or when both are the same key.
    pub fn take_out(old: &str, keep: &str) -> Outcome<KeyChange> {
        let (old, keep) = (plain_key(old)?, plain_key(keep)?);
        if old == keep {
            return Err(Words::new("azworkspace-ssh-key-invalid"));
        }
        Ok(KeyChange { command: Command::take_key_out(), input: format!("{old}\n{keep}\n") })
    }

    #[must_use]
    pub fn command(&self) -> Command {
        self.command
    }

    /// What goes to the standard input of the command.
    #[must_use]
    pub fn input(&self) -> &str {
        &self.input
    }

    /// What the end of the command means. `printed` can have other lines before the last one, for example a greeting of the server.
    #[must_use]
    pub fn came(&self, code: i32, printed: &[u8]) -> Came {
        let printed = String::from_utf8_lossy(printed);
        let last = printed.lines().map(str::trim).rfind(|line| !line.is_empty());
        let is_made = match self.command.door() {
            Door::LetKeyIn(_) => matches!(last, Some("added" | "there")),
            Door::TakeKeyOut => last == Some("removed"),
            Door::Machine | Door::Place | Door::Claim | Door::Order | Door::IsThere | Door::Fixed(_) => false,
        };
        if code == 0 && is_made {
            Came::Made
        } else {
            Came::Not { code }
        }
    }

    /// Makes the change on the server.
    ///
    /// # Errors
    ///
    /// The words of the transport.
    pub fn send(&self, ssh: &dyn SshTransport, target: &Target, timeout: Duration) -> Outcome<Came> {
        match ssh.start(target, self.command, Zeroizing::new(self.input.clone().into_bytes()), timeout) {
            Reached::Ran { code, printed } => Ok(self.came(code, &printed)),
            Reached::NotStarted(words) | Reached::Broke(words) => Err(words),
        }
    }
}

/// Changes the keys that one server lets in, signed in with one of them: the own key of this way.
pub trait KeyWay {
    /// The key of the public line `line` signs in from now on.
    ///
    /// # Errors
    ///
    /// Nobody was signed in, or the server did not take it.
    fn let_in(&self, line: &str) -> Outcome<()>;

    /// Signs in and changes nothing. It fails when another key than the own one was let in.
    ///
    /// # Errors
    ///
    /// Nobody was signed in, or nobody knows that it was this key.
    fn signs_in(&self) -> Outcome<()>;

    /// The key of the public line `old` signs in no more. The own key stays.
    ///
    /// # Errors
    ///
    /// Nobody was signed in, or the server did not do it.
    fn take_out(&self, old: &str) -> Outcome<()>;
}

/// The way to a server that takes no orders: constant commands in its shell.
pub struct ByShell<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    /// The public line of the key that `ssh` signs in with.
    pub own: &'a str,
    pub limits: &'a Limits,
}

impl KeyWay for ByShell<'_> {
    fn let_in(&self, line: &str) -> Outcome<()> {
        put_line(self.ssh, self.target, line, Like::Line(self.own), self.limits)
    }

    fn signs_in(&self) -> Outcome<()> {
        test_key(self.ssh, self.target, self.own, self.limits)
    }

    fn take_out(&self, old: &str) -> Outcome<()> {
        match KeyChange::take_out(old, self.own)?.send(self.ssh, self.target, timeout(self.limits))? {
            Came::Made => Ok(()),
            Came::Not { code } => Err(Words::new("azworkspace-ssh-key-remove-failed").arg("host", &self.target.host).arg("code", code)),
        }
    }
}

/// The script of a sign-in test: it changes nothing.
pub const SIGNED_IN_SCRIPT: &str = "echo 'AZ-SIGNED-IN=1'\n";

fn timeout(limits: &Limits) -> Duration {
    Duration::from_secs(SCRIPT_SECONDS.min(limits.command_seconds.max(1)))
}

/// Signs in with the transport of a key and runs [`SIGNED_IN_SCRIPT`]. The config of ssh may have let another key in: when this very key must
/// work, it is [`test_key`].
///
/// # Errors
///
/// The words of the transport, or `azworkspace-ssh-key-test-failed` when the server answered
/// something else.
pub fn test_sign_in(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    signed_in(ssh, target, limits).map(|_| ())
}

/// Signs in, and the key that the server let in is the one of the public line `line`.
///
/// # Errors
///
/// As [`test_sign_in`], and `azworkspace-ssh-key-test-failed` when another key was let in or the transport cannot say which.
pub fn test_key(ssh: &dyn SshTransport, target: &Target, line: &str, limits: &Limits) -> Outcome<()> {
    let output = signed_in(ssh, target, limits)?;
    if output.let_in.is_of(line) {
        Ok(())
    } else {
        Err(Words::new("azworkspace-ssh-key-test-failed").arg("host", &target.host).arg("code", output.code))
    }
}

fn signed_in(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<Output> {
    let output = ssh.run(target, SIGNED_IN_SCRIPT, timeout(limits))?;
    if is_signed_in(&output) {
        Ok(output)
    } else {
        Err(Words::new("azworkspace-ssh-key-test-failed").arg("host", &target.host).arg("code", output.code))
    }
}

/// Whether [`SIGNED_IN_SCRIPT`] ran.
pub(crate) fn is_signed_in(output: &Output) -> bool {
    output.code == 0 && output.stdout.lines().any(|line| line.trim() == "AZ-SIGNED-IN=1")
}

/// Puts the public line of a key into the `authorized_keys` of the user that `ssh` signs in as, with the options of the key `like`. A line that is
/// there already stays as it is.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` for a line that is no public key, the words of the transport, or `azworkspace-ssh-key-add-failed`.
pub fn put_line(ssh: &dyn SshTransport, target: &Target, line: &str, like: Like<'_>, limits: &Limits) -> Outcome<()> {
    match KeyChange::let_in(Account::Own, line, like)?.send(ssh, target, timeout(limits))? {
        Came::Made => Ok(()),
        Came::Not { code } => Err(Words::new("azworkspace-ssh-key-add-failed").arg("host", &target.host).arg("code", code)),
    }
}

/// Moves the sign-in of a server to a new hybrid key: made in `store`, its line added over `old`
/// (the way of the key the server has now), then a sign-in with the new key alone through
/// the way that `with` makes of it. The new key is returned only when that sign-in worked; on any failure the new key is
/// taken out of the store again (and its line out of the server when it got there), and the server
/// keeps the key it had.
///
/// # Errors
///
/// The server does not take the hybrid (`azworkspace-ssh-hybrid-not-taken`), the key cannot be made
/// or kept, the server does not take the line, or the sign-in with the new key fails.
pub fn upgrade_to_hybrid(
    old: &dyn KeyWay,
    host: &str,
    current: &KeyRef,
    store: &dyn KeyStore,
    with: &dyn Fn(&KeyRef) -> Box<dyn KeyWay>,
) -> Outcome<KeyRef> {
    let new = generate_in_store_as(store, &format!("{}-pq", current.label), SUITE_COMPAT_SSH_MLDSA44_ED25519)?;
    let undo_store = |words: Words| {
        let _ = new.store_name().map(|name| store.remove(&name));
        words
    };
    let line = new.public_line.clone().ok_or_else(|| undo_store(Words::new("azworkspace-ssh-key-invalid")))?;
    old.let_in(&line).map_err(undo_store)?;
    match with(&new).signs_in() {
        Ok(()) => Ok(new),
        Err(words) => {
            // The line of a key that does not sign in goes again; the old key still signs in.
            // drop: the words below say what went wrong first, and a line that stays opens the server to a key that is nowhere any more
            let _ = old.take_out(&line);
            Err(undo_store(Words::new("azworkspace-ssh-hybrid-not-taken").arg("host", host).arg("reason", &words.key)))
        }
    }
}

/// What the sign-in key of a server is, as a line of its checks: the hybrid (fine), Ed25519 on a
/// server that cannot take more (a named exception, a line of its own on every look: the server's
/// OpenSSH is older than 10.6), or Ed25519 on a server that could take the hybrid (a warning). `openssh` is what the host check read.
#[must_use]
pub fn auth_check(key: &KeyRef, openssh: &str) -> Check {
    let version = openssh_version(openssh).map_or_else(String::new, |(major, minor)| format!("{major}.{minor}"));
    if is_post_quantum(&key.algorithm) {
        return Check::new("auth-key", Level::Ok, Words::new("azworkspace-check-auth-hybrid").arg("type", &key.algorithm));
    }
    if version.is_empty() {
        return Check::new("auth-key", Level::Ok, Words::new("azworkspace-check-auth-unknown").arg("type", &key.algorithm));
    }
    if openssh_takes_hybrid(openssh) {
        Check::new("auth-key", Level::Warn, Words::new("azworkspace-check-auth-can-upgrade").arg("type", &key.algorithm).arg("version", version))
    } else {
        // the named exception: shown on every look, and not a warning, since nothing on this side can do better
        Check::new("auth-key-classical", Level::Ok, Words::new("azworkspace-check-auth-classical").arg("type", &key.algorithm).arg("version", version))
    }
}

#[cfg(test)]
#[path = "ssh_upgrade_test.rs"]
pub(crate) mod ssh_upgrade_test;
