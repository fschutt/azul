//! "Replace key": a new key takes the place of an old one on every server that the old one is known to open.
//!
//! 1. each server says its OpenSSH version, reached with the old key; the new key is of the strongest type that all of them take;
//! 2. the new key is made: in a file beside the old one (`<file>.azlin-new`), or in the key store;
//! 3. on each server its public line is added with the old key, then a sign-in with the new key is tried, and the server must have let in
//!    this very key: the config of ssh may name the old one for the same host;
//! 4. when one server does not take it, the new line is taken out again where it got in, the new key is removed, and nothing else
//!    has changed;
//! 5. when all took it, the new key takes the place of the old file, and the line of the old key is taken off each server, signed in
//!    with the new one.
//!
//! A key of the key store is replaced in two halves, since nothing but the list of the keys says that the new one is there:
//! [`put_new_kept`] ends after step 4. Once the new key is in the list and that is written down, [`take_old_off`] does the rest.
//!
//! The old key is not deleted here: a server that nobody thought of may know no other one. A file stays beside the new one as
//! `<file>.old`, a key of the key store stays there. It is deleted by a press of its own, behind a question.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{self as run, Cap, Env, Input, Program, Run, Time};
use azul_crypto::ids::SuiteId;
use zeroize::Zeroizing;

use crate::{
    key_store::KeyStore,
    ssh::{let_in, Account, Output},
    ssh_keys::{generate_as, generate_in_store_as, openssh_version, strongest_for, KeyRef},
    ssh_move::{MoveFs, MAX_KEY_FILE},
    ssh_upgrade::{is_signed_in, Came, KeyChange, SIGNED_IN_SCRIPT},
    words::{Outcome, Words},
};

/// Servers one replace goes to at most.
pub const MAX_SPOTS: usize = 32;

/// A server on which a key is replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// A host of the config of ssh, reached with the person's own `ssh`.
    Host(String),
    /// A server of the workspace.
    Server { id: String, name: String },
}

impl Spot {
    /// The name that the person knows it by.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Spot::Host(name) | Spot::Server { name, .. } => name,
        }
    }
}

/// The key that a script signs in with.
#[derive(Clone, Copy, Debug)]
pub enum SignIn<'a> {
    File(&'a Path),
    /// A key of the key store.
    Kept(&'a KeyRef),
}

/// The way to the servers.
pub trait Reach {
    /// The output of `script` on `spot`, signed in with this key only.
    ///
    /// # Errors
    ///
    /// Why nobody was signed in, as the program said it.
    fn run(&self, spot: &Spot, with: SignIn<'_>, script: &'static str) -> Result<Output, String>;

    /// Makes a change to the keys that `spot` lets in, signed in with this key only.
    ///
    /// # Errors
    ///
    /// As [`Reach::run`].
    fn change(&self, spot: &Spot, with: SignIn<'_>, change: &KeyChange) -> Result<Came, String>;
}

/// What a host of the config of ssh is to do.
#[derive(Clone, Copy, Debug)]
pub enum Sent<'a> {
    /// A script without a value in it.
    Script(&'static str),
    Change(&'a KeyChange),
}

/// How long one of the short scripts here may take, with the sign-in.
const OWN_SSH_LIMIT: Duration = Duration::from_secs(120);

/// Runs a script or a change on a host of the config of ssh with the person's own `ssh`: batch mode, no agent, no connection that is open already. The
/// config may name more key files for the host, and [`Output::let_in`] says which key it was.
///
/// # Errors
///
/// The last line `ssh` wrote when it did not sign in.
pub fn own_ssh(host: &str, identity: &Path, sent: Sent<'_>) -> Result<Output, String> {
    if host.is_empty() || host.starts_with('-') || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("host".to_string());
    }
    let (command, input) = match sent {
        Sent::Script(script) => ("sh -s".to_string(), script),
        Sent::Change(change) => (change.command().text(), change.input()),
    };
    let options = ["-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-o", "ConnectTimeout=10"]
        .into_iter()
        .chain(["-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4", "-o", "ControlMaster=no", "-o", "ControlPath=none"])
        .chain(["-o", "LogLevel=DEBUG1", "-o", "FingerprintHash=sha256", "-i"])
        .map(OsStr::new)
        .chain([identity.as_os_str()])
        .chain(["--", host, command.as_str()].map(OsStr::new));
    let ran = Run::new(Program::on_path("ssh"), options, Env::ours(crate::ssh::SSH_OURS), Time::AtMost(OWN_SSH_LIMIT))
        .input(Input::Bytes(Zeroizing::new(input.as_bytes().to_vec())))
        .out(run::Output::Kept(Cap::first(64 * 1024)))
        // the log names the key that was let in among many other lines
        .err(run::Output::Kept(Cap::first(1024 * 1024)))
        .run()
        .map_err(|e| e.to_string())?;
    let log = ran.err.text();
    let stderr: String = log.lines().filter(|line| !line.starts_with("debug")).flat_map(|line| line.chars().chain(['\n'])).take(64 * 1024).collect();
    let code = match ran.end {
        run::End::Code(255) => return Err(stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh failed").chars().take(200).collect()),
        run::End::Code(code) => code,
        end => return Err(format!("ssh {end}")),
    };
    Ok(Output { code, stdout: ran.out.text().into_owned(), stderr, let_in: let_in(&log), ..Output::default() })
}

/// The script that names the OpenSSH version of a host.
pub const VERSION_SCRIPT: &str = "echo \"OPENSSH=$( { /usr/sbin/sshd -V 2>&1; sshd -V 2>&1; ssh -V 2>&1; } | grep -m1 -o 'OpenSSH_[0-9][0-9.p]*' || true)\"\n";

/// What came of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpotState {
    /// It takes the new key.
    Done,
    /// It does not take the new key, for this reason.
    Refused(String),
    /// It takes the new key, and the line of the old one is still there, for this reason.
    OldLineKept(String),
}

/// One server of a replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpotResult {
    pub spot: Spot,
    pub state: SpotState,
}

/// Where the keys are at the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// A server did not take the new key: everything is as it was.
    AsBefore,
    /// The same, but the key store did not let the new key go. The servers `on` did not say that they gave up its line.
    Left { new: KeyRef, on: Vec<Spot> },
    /// The new key lies in `file`, the old one in the file `old` beside it.
    File { public_line: String, file: PathBuf, old: PathBuf },
    /// The new key is in the key store, beside the old one, and every server lets both in.
    Kept(KeyRef),
}

/// The outcome of a replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    /// Every server, in the order they were given.
    pub spots: Vec<SpotResult>,
    pub end: End,
}

impl Replaced {
    /// The servers that do not take the new key.
    #[must_use]
    pub fn refused(&self) -> Vec<&str> {
        self.spots.iter().filter(|one| matches!(one.state, SpotState::Refused(_))).map(|one| one.spot.name()).collect()
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn marker<'a>(out: &'a Output, name: &str) -> Option<&'a str> {
    out.stdout.lines().rev().find_map(|l| l.trim().strip_prefix(name))
}

/// The servers, the way to them and the public line of the old key.
struct Round<'a> {
    reach: &'a dyn Reach,
    spots: &'a [Spot],
    old_line: &'a str,
}

impl<'a> Round<'a> {
    fn new(reach: &'a dyn Reach, spots: &'a [Spot], old_line: &'a str) -> Outcome<Round<'a>> {
        if spots.is_empty() {
            return Err(Words::new("azworkspace-rotate-no-hosts"));
        }
        if spots.len() > MAX_SPOTS {
            return Err(Words::new("azworkspace-rotate-too-many").arg("max", MAX_SPOTS));
        }
        Ok(Round { reach, spots, old_line })
    }

    /// The strongest type that every server takes. One that does not say its version is taken for an old one.
    fn strongest(&self, old: SignIn<'_>) -> SuiteId {
        let versions = self.spots.iter().map(|spot| self.reach.run(spot, old, VERSION_SCRIPT).ok().and_then(|out| marker(&out, "OPENSSH=").map(str::to_string)).unwrap_or_default());
        strongest_for(&versions.min_by_key(|version| openssh_version(version).unwrap_or((0, 0))).unwrap_or_default())
    }

    fn add_and_try(&self, spot: &Spot, old: SignIn<'_>, new: SignIn<'_>, new_line: &str, add: &KeyChange) -> SpotState {
        match self.reach.change(spot, old, add) {
            Err(why) => return SpotState::Refused(why),
            Ok(Came::Not { code }) => return SpotState::Refused(format!("exit {code}")),
            Ok(Came::Made) => {}
        }
        match self.reach.run(spot, new, SIGNED_IN_SCRIPT) {
            Ok(out) if is_signed_in(&out) && out.let_in.is_of(new_line) => SpotState::Done,
            Ok(out) if is_signed_in(&out) => SpotState::Refused("another key was let in".to_string()),
            Ok(out) => SpotState::Refused(format!("exit {}", out.code)),
            Err(why) => SpotState::Refused(why),
        }
    }

    /// The new line on every server, each tried with the new key. When one does not take it, the line goes off again everywhere.
    ///
    /// # Errors
    ///
    /// One of the two lines is no public key. No server was asked then.
    fn put(&self, old: SignIn<'_>, new: SignIn<'_>, new_line: &str) -> Outcome<Put> {
        let (add, take_out) = (KeyChange::let_in(Account::Own, new_line)?, KeyChange::take_out(new_line, self.old_line)?);
        let spots: Vec<SpotResult> = self.spots.iter().map(|spot| SpotResult { spot: spot.clone(), state: self.add_and_try(spot, old, new, new_line, &add) }).collect();
        if spots.iter().all(|one| one.state == SpotState::Done) {
            return Ok(Put::Everywhere(spots));
        }
        Ok(Put::Refused { spots, still_on: self.take_back(old, &take_out) })
    }

    /// The new line off every server again, signed in with the old key. Answers the servers that did not say that it is off.
    fn take_back(&self, old: SignIn<'_>, take_out: &KeyChange) -> Vec<Spot> {
        let is_off = |spot: &Spot| self.reach.change(spot, old, take_out) == Ok(Came::Made);
        self.spots.iter().filter(|spot| !is_off(spot)).cloned().collect()
    }

    /// The old line off every server, signed in with the new key.
    fn take_old_off(&self, new: SignIn<'_>, new_line: &str) -> Outcome<Vec<SpotResult>> {
        let take_out = KeyChange::take_out(self.old_line, new_line)?;
        let state = |spot: &Spot| match self.reach.change(spot, new, &take_out) {
            Ok(Came::Made) => SpotState::Done,
            Ok(Came::Not { code }) => SpotState::OldLineKept(format!("exit {code}")),
            Err(why) => SpotState::OldLineKept(why),
        };
        Ok(self.spots.iter().map(|spot| SpotResult { spot: spot.clone(), state: state(spot) }).collect())
    }
}

/// What came of putting the new line on the servers.
enum Put {
    Everywhere(Vec<SpotResult>),
    /// A server did not take the new key, and `still_on` did not say that they gave up its line.
    Refused { spots: Vec<SpotResult>, still_on: Vec<Spot> },
}

/// Copies of an old key beside a file at most (`<file>.old`, `<file>.old2` ..).
const MAX_OLD: usize = 9;

/// The first name for the old key that is free.
fn free_name(fs: &dyn MoveFs, file: &Path) -> Option<PathBuf> {
    (1..=MAX_OLD).map(|n| with_suffix(file, &if n == 1 { ".old".to_string() } else { format!(".old{n}") })).find(|name| !fs.exists(name) && !fs.exists(&with_suffix(name, ".pub")))
}

/// Replaces the key in `file` on `spots` (see the module).
///
/// # Errors
///
/// `azworkspace-rotate-no-hosts`, `azworkspace-rotate-too-many`, `azworkspace-rotate-write-failed` (then every server and the file are as
/// before). A server that does not take the new key is no error: the end is [`End::AsBefore`] and its [`SpotState`] says why.
pub fn replace_file(reach: &dyn Reach, fs: &dyn MoveFs, file: &Path, old_line: &str, spots: &[Spot]) -> Outcome<Replaced> {
    let round = Round::new(reach, spots, old_line)?;
    let write_failed = |e: std::io::Error| Words::new("azworkspace-rotate-write-failed").arg("path", file.display().to_string()).arg("reason", e.to_string());
    let aside = free_name(fs, file).ok_or_else(|| write_failed(std::io::ErrorKind::AlreadyExists.into()))?;
    let old_text = Zeroizing::new(fs.read(file, MAX_KEY_FILE).map_err(write_failed)?);
    let old = SignIn::File(file);
    let comment = old_line.split_whitespace().nth(2).unwrap_or("azlin-workspace");
    let pair = generate_as(comment, round.strongest(old))?;
    let pem = Zeroizing::new(pair.private_pem);
    let public = format!("{}\n", pair.public_line);
    let (new_file, new_pub) = (with_suffix(file, ".azlin-new"), with_suffix(file, ".azlin-new.pub"));
    let sweep = || {
        for left in [&new_file, &new_pub] {
            // drop: most of the time it is not there; a new file that is in the way is the error below
            let _ = fs.wipe(left);
        }
    };
    // what a replace that was cut off left behind opens nothing: the file is changed before an old line goes
    sweep();
    let written = fs.write_new(&new_file, pem.as_bytes()).and_then(|()| fs.write_new(&new_pub, public.as_bytes()));
    if let Err(e) = written {
        sweep();
        return Err(write_failed(e));
    }
    match round.put(old, SignIn::File(&new_file), &pair.public_line) {
        Ok(Put::Everywhere(_)) => {}
        // a server that keeps the line lets in a key that is nowhere any more
        Ok(Put::Refused { spots, still_on: _ }) => {
            sweep();
            return Ok(Replaced { spots, end: End::AsBefore });
        }
        Err(words) => {
            sweep();
            return Err(words);
        }
    }
    // the file before the servers: from here on both keys open every server, and both are on the disk
    let aside_pub = with_suffix(&aside, ".pub");
    let swapped = fs.write_new(&aside, &old_text).and_then(|()| {
        let done = fs.write_new(&aside_pub, format!("{old_line}\n").as_bytes()).and_then(|()| fs.replace(file, pem.as_bytes()));
        if done.is_err() {
            for left in [&aside, &aside_pub] {
                // drop: a second copy of the key that still lies in its file
                let _ = fs.wipe(left);
            }
        }
        done
    });
    if let Err(e) = swapped {
        // drop: as for a server that refused, the key of a line that stays is nowhere any more
        let _ = round.take_back(old, &KeyChange::take_out(&pair.public_line, old_line)?);
        sweep();
        return Err(write_failed(e));
    }
    let pub_file = with_suffix(file, ".pub");
    if fs.replace(&pub_file, public.as_bytes()).is_err() {
        // drop: ssh reads the public half from the key when there is no such file, and a wrong one would mislead it
        let _ = fs.wipe(&pub_file);
    }
    let spots = round.take_old_off(SignIn::File(file), &pair.public_line)?;
    sweep();
    Ok(Replaced { spots, end: End::File { public_line: pair.public_line, file: file.to_path_buf(), old: aside } })
}

/// The first half of replacing the key `old` of the key store (see the module): the new key is in the store and opens every one of `spots`,
/// and the old one opens them too.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` for a key without its public half, `azworkspace-rotate-no-hosts`, `azworkspace-rotate-too-many`, or the
/// key store refuses to take the new key. A server that does not take it is no error, as in [`replace_file`].
pub fn put_new_kept(reach: &dyn Reach, store: &dyn KeyStore, old: &KeyRef, spots: &[Spot]) -> Outcome<Replaced> {
    let old_line = old.public_line.as_deref().ok_or_else(|| Words::new("azworkspace-ssh-key-invalid"))?;
    let round = Round::new(reach, spots, old_line)?;
    let new = generate_in_store_as(store, &old.label, round.strongest(SignIn::Kept(old)))?;
    let new_line = new.public_line.clone().unwrap_or_default();
    let is_gone = || new.store_name().is_none_or(|name| store.remove(&name).is_ok());
    match round.put(SignIn::Kept(old), SignIn::Kept(&new), &new_line) {
        Ok(Put::Everywhere(spots)) => Ok(Replaced { spots, end: End::Kept(new) }),
        Ok(Put::Refused { spots, still_on }) => {
            let end = if is_gone() { End::AsBefore } else { End::Left { new, on: still_on } };
            Ok(Replaced { spots, end })
        }
        Err(words) if is_gone() => Err(words),
        Err(_) => Ok(Replaced { spots: Vec::new(), end: End::Left { new, on: Vec::new() } }),
    }
}

/// The second half: the line of `old` goes off every one of `spots`, signed in with `new`. [`SpotState::Done`] is a server that no longer
/// lets the old key in.
///
/// # Errors
///
/// As [`put_new_kept`], before a server was asked.
pub fn take_old_off(reach: &dyn Reach, old: &KeyRef, new: &KeyRef, spots: &[Spot]) -> Outcome<Vec<SpotResult>> {
    let invalid = || Words::new("azworkspace-ssh-key-invalid");
    let (old_line, new_line) = (old.public_line.as_deref().ok_or_else(invalid)?, new.public_line.as_deref().ok_or_else(invalid)?);
    Round::new(reach, spots, old_line)?.take_old_off(SignIn::Kept(new), new_line)
}

#[cfg(test)]
#[path = "ssh_rotate_test.rs"]
mod ssh_rotate_test;
