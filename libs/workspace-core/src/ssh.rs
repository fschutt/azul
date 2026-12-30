//! The connection to a server: a command over SSH, and the server's host key.
//!
//! The seam is [`SshTransport`]. [`OpenSsh`] is the real one: it runs the machine's own `ssh` and
//! `ssh-keyscan` (a computer has them; a phone does not, and gets a transport of its own behind the
//! same trait). The unit tests use a stand-in program or a scripted transport, never a network.
//!
//! The host key comes first. [`check_host_key`] reads what the server shows; the app shows its
//! fingerprint and asks "is this your server?"; only then [`pin`] writes it to the workspace's own
//! `known_hosts`, and from then on every command is `StrictHostKeyChecking=yes`. A key that
//! changes later is [`HostTrust::Changed`]: a red line, never a silent accept.
//!
//! A command is one of the constant commands of `azlin-orders`, and the order goes to its standard input ([`SshTransport::start`]). The older way
//! is a script on the standard input of `sh -s` ([`SshTransport::run`]); it goes when the last script is an order. In both, nothing that was typed (no
//! password, no key) is in the argument list of any process, local or remote.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{self as run, Cap, End, Env, Input, NotStarted, Program, Rest, Run, Time, Zeroizing, NETWORK, SSH, SYSTEM};
pub use azlin_orders::send::{Account, Command, Door, Reached};
use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    policy::{choose_kex, negotiated_kex, parse_kex_query, their_offer, KexList, PeerRule},
    record::{Header, Kind},
    ssh_keys::{blob_of_line, fingerprint_of_line, fingerprint_sha384, key_id, write_private_file},
    words::{Outcome, Words},
};

/// A server and how to sign in to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    /// The private key file.
    pub key_path: PathBuf,
    /// The workspace's own `known_hosts`.
    pub known_hosts: PathBuf,
}

/// What a server shows as its host key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKey {
    /// The line as `known_hosts` holds it: `[host]:port algorithm key`.
    pub line: String,
    pub algorithm: String,
    /// `SHA256:...`, as `ssh-keygen -l` and the server's provider show it.
    pub fingerprint: String,
}

/// What the workspace keeps of a host key: the key's algorithm and both fingerprints, under the
/// header every record has. A connection may continue only when BOTH fingerprints match
/// ([`HostKeyRecord::matches`]); the second one stays checkable when the first one is retired.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKeyRecord {
    pub header: Header,
    pub algorithm: String,
    /// `SHA256:...`, as OpenSSH and the provider show it.
    pub sha256: String,
    /// `SHA384:...`.
    pub sha384: String,
}

/// The layout of [`HostKeyRecord`].
pub const HOST_KEY_RECORD_VERSION: u8 = 1;

impl HostKeyRecord {
    /// The record of a key the server showed.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-key-invalid` when the line holds no key.
    pub fn from_host_key(key: &HostKey) -> Outcome<HostKeyRecord> {
        let blob = blob_of_line(&key.line)?;
        let mut header = Header::plain(Kind::KeyRecord, HOST_KEY_RECORD_VERSION);
        header.key_id = key_id(&blob);
        Ok(HostKeyRecord { header, algorithm: key.algorithm.clone(), sha256: crate::ssh_keys::fingerprint(&blob), sha384: fingerprint_sha384(&blob) })
    }

    /// Whether `key` is the key this record is of: the algorithm and both fingerprints are equal.
    #[must_use]
    pub fn matches(&self, key: &HostKey) -> bool {
        match blob_of_line(&key.line) {
            Ok(blob) => key.algorithm == self.algorithm && crate::ssh_keys::fingerprint(&blob) == self.sha256 && fingerprint_sha384(&blob) == self.sha384,
            Err(_) => false,
        }
    }
}

/// The key that a server let in, as far as the transport knows it. A sign-in alone does not say it: the config of ssh may name a second key
/// for the host, and that one may be the key that opened it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum LetIn {
    /// Not said: a password, a server that asks for nothing, or a client that keeps no log.
    #[default]
    NotSaid,
    /// The transport has one key and knows of no other.
    OnlyKey,
    /// The key with this fingerprint (`SHA256:...`).
    Key(String),
}

impl LetIn {
    /// Whether it was the key of this public line. What is not said is no yes.
    #[must_use]
    pub fn is_of(&self, line: &str) -> bool {
        match self {
            LetIn::NotSaid => false,
            LetIn::OnlyKey => true,
            LetIn::Key(fingerprint) => fingerprint_of_line(line).is_ok_and(|own| own == *fingerprint),
        }
    }
}

/// The key that the server let in, from ssh's own log (`debug1: Server accepts key: FILE TYPE SHA256:...`): the last one that it accepted
/// before the sign-in. What the log says after it may come from the server.
#[must_use]
pub fn let_in(log: &str) -> LetIn {
    let mut accepted = LetIn::NotSaid;
    for line in log.lines() {
        if line.contains("Authenticated to ") || line.contains("Authentication succeeded") {
            return accepted;
        }
        if let Some((_, key)) = line.split_once("Server accepts key:") {
            accepted = key.split_whitespace().rev().find(|word| word.starts_with("SHA256:")).map_or(LetIn::NotSaid, |fingerprint| LetIn::Key(fingerprint.to_string()));
        }
    }
    LetIn::NotSaid
}

/// What a command printed. Both texts are cut at the cap of [`Limits::command_output_bytes`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Output {
    /// The exit code of the command on the server.
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Something was cut.
    pub truncated: bool,
    /// The key exchange the connection used, when the transport could tell (OpenSSH says it in
    /// its own log). `None`: not known.
    pub kex: Option<String>,
    pub let_in: LetIn,
}

impl Output {
    /// What a script came to. A key that opens only the program for orders starts that one instead of the shell: it reads the script as an order, prints
    /// that it is none, and ends with 0. Read as the answer of the script, that would say that everything it looks for is missing.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-only-orders`: the script did not run.
    pub(crate) fn of_script(self, target: &Target) -> Outcome<Output> {
        if azlin_orders::is_answer(self.stdout.as_bytes()) { Err(Words::new("azworkspace-ssh-only-orders").arg("host", &target.host)) } else { Ok(self) }
    }
}

/// A value of an option of `ssh` (`-o NAME=VALUE`) that names a file, such as `UserKnownHostsFile`. `ssh` reads such a value as words that are split at white space, so
/// a value that holds white space or a quote is written in double quotes, with a backslash and a double quote in it written after a backslash.
/// `ssh` also reads `%` and a letter in such a value as a token (`%h` is the host, `%d` the home folder), so a `%` of the path is written `%%`.
#[must_use]
pub fn option_value(text: &str) -> String {
    let text = text.replace('%', "%%");
    if text.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text
    }
}

/// What a machine printed, made safe for a terminal and for a status line: the new lines and the tabs stay, every other control character
/// (ESC, a carriage return) and the marks that turn text around or hide it are dropped. Every [`Output`] of a transport goes through this,
/// so that a server cannot rewrite the screen of the operator with the lines of its answer.
#[must_use]
pub fn plain_lines(text: &str) -> String {
    text.chars().filter(|c| *c == '\n' || *c == '\t' || !(c.is_control() || crate::mesh::is_bidi(*c))).collect()
}

/// The kind of a host key, as `ssh-keyscan -t` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    Ed25519,
    Ecdsa,
    Rsa,
}

impl KeyKind {
    /// Every kind, the best one first.
    pub const ALL: [KeyKind; 3] = [KeyKind::Ed25519, KeyKind::Ecdsa, KeyKind::Rsa];

    /// The kind of the algorithm in a line of `known_hosts`; `None` for one that is not asked for.
    #[must_use]
    pub fn of(algorithm: &str) -> Option<KeyKind> {
        match algorithm {
            "ssh-ed25519" => Some(KeyKind::Ed25519),
            "ssh-rsa" => Some(KeyKind::Rsa),
            name if name.starts_with("ecdsa-") => Some(KeyKind::Ecdsa),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            KeyKind::Ed25519 => "ed25519",
            KeyKind::Ecdsa => "ecdsa",
            KeyKind::Rsa => "rsa",
        }
    }
}

/// Runs commands on a server and reads its host key.
pub trait SshTransport: Send + Sync {
    /// The host key `host:port` shows.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or shows no key.
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey>;

    /// Every key the server shows, the best one first. A transport that sees one key has one.
    ///
    /// # Errors
    ///
    /// As [`SshTransport::scan_host_key`].
    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        self.scan_host_key(host, port).map(|key| vec![key])
    }

    /// The keys of these kinds that the server shows; none when it answers and has no key of them. Each kind costs a connection on which nobody
    /// signs in, and a server counts those against the address they come from (`PerSourcePenalties` of OpenSSH 9.8) until it hangs up on it.
    /// A transport that cannot ask for less reads every key.
    ///
    /// # Errors
    ///
    /// As [`SshTransport::scan_host_key`].
    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        let _ = kinds;
        self.scan_host_keys(host, port)
    }

    /// Runs `script` (the text goes to the standard input of `sh -s`) on the server, for at most
    /// `timeout`. A command that ends with an error is an `Ok` with its exit code; `Err` is
    /// "could not run it": no connection, no permission, a host key that does not match, a key
    /// that opens no shell there, a timeout.
    ///
    /// # Errors
    ///
    /// As said.
    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output>;

    /// Starts one of the constant commands of `azlin-orders`, writes `input` to its standard input and returns what it printed. The answer says
    /// whether the command was started: only then can an order that has no answer have been carried out.
    fn start(&self, _target: &Target, _command: Command, _input: Zeroizing<Vec<u8>>, _timeout: Duration) -> Reached<Words> {
        Reached::NotStarted(Words::new("azworkspace-ssh-orders-unsupported"))
    }

    /// Copies the file `local` to `remote` (an absolute path on the server) for at most `timeout`.
    /// The file keeps no secret: it is a program the user chose to install. A transport that cannot
    /// copy says so (the default), and the steps that need a copy are not offered.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-copy-unsupported`, or the words of a failed connection or copy.
    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        let _ = (target, local, remote, timeout);
        Err(Words::new("azworkspace-ssh-copy-unsupported"))
    }
}

/// Whether `remote` may be the path of a copied file: absolute, and only characters that need no
/// quoting for any shell or for `scp`.
#[must_use]
pub fn valid_remote_path(remote: &str) -> bool {
    remote.starts_with('/') && remote.len() <= 300 && !remote.contains("..") && remote.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/' | b'-' | b'_'))
}

/// Whether `host` may be given to `ssh`: a name or an address, never an option.
#[must_use]
pub fn valid_host(host: &str, limits: &Limits) -> bool {
    !host.is_empty()
        && host.chars().count() <= limits.host_chars
        && !host.starts_with('-')
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'_'))
}

/// Whether `user` may be given to `ssh`.
#[must_use]
pub fn valid_user(user: &str, limits: &Limits) -> bool {
    !user.is_empty()
        && user.chars().count() <= limits.user_chars
        && !user.starts_with('-')
        && user.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Checks a target before any process is started.
///
/// # Errors
///
/// `azworkspace-ssh-host-invalid`, `azworkspace-ssh-user-invalid` or `azworkspace-ssh-port-invalid`.
pub fn validate(target: &Target, limits: &Limits) -> Outcome<()> {
    if !valid_host(&target.host, limits) {
        return Err(Words::new("azworkspace-ssh-host-invalid"));
    }
    if !valid_user(&target.user, limits) {
        return Err(Words::new("azworkspace-ssh-user-invalid"));
    }
    if target.port == 0 {
        return Err(Words::new("azworkspace-ssh-port-invalid"));
    }
    Ok(())
}

/// What `ssh` said when it could not run the command, as words. `stderr` is ssh's own message
/// (exit code 255): nothing of the remote command.
#[must_use]
pub fn classify_ssh_failure(stderr: &str, target: &Target) -> Words {
    let text = stderr.to_ascii_lowercase();
    let host = target.host.as_str();
    if text.contains("no matching key exchange method found") {
        return Words::new("azworkspace-ssh-kex-refused").arg("host", host).arg("offer", their_offer(stderr).join(", "));
    }
    if text.contains("bad ssh2 kexalgorithms") || text.contains("bad key exchange") {
        return Words::new("azworkspace-ssh-local-no-pq-kex");
    }
    let key = if text.contains("permission denied") || text.contains("no more authentication methods") {
        "azworkspace-ssh-auth-failed"
    } else if text.contains("host key verification failed") || text.contains("remote host identification has changed") {
        "azworkspace-ssh-host-key-changed"
    } else if text.contains("connection refused") {
        "azworkspace-ssh-refused"
    } else if text.contains("not responding") {
        // the connection was there and the server fell silent (`Timeout, server HOST not responding.`): what was asked may be done
        "azworkspace-ssh-timeout"
    } else if text.contains("timed out") || text.contains("timeout") {
        "azworkspace-ssh-unreachable"
    } else if text.contains("could not resolve") || text.contains("name or service not known") || text.contains("nodename nor servname") {
        "azworkspace-ssh-no-such-host"
    } else if text.contains("no route to host") || text.contains("network is unreachable") {
        "azworkspace-ssh-unreachable"
    } else if text.contains("load key") || text.contains("invalid format") || text.contains("bad permissions") {
        "azworkspace-ssh-key-unusable"
    } else {
        "azworkspace-ssh-failed"
    };
    let words = Words::new(key).arg("host", host).arg("user", &target.user);
    // The file that holds the key that was confirmed: a sentence that says the key is not the one that was confirmed names it.
    if key == "azworkspace-ssh-host-key-changed" {
        words.arg("known_hosts", &target.known_hosts.display().to_string())
    } else {
        words
    }
}

/// The result of running a program: its output cut at the cap.
pub(crate) struct Raw {
    pub(crate) code: i32,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) truncated: bool,
}

/// Runs `program`, feeds it `input` and waits at most `timeout`. `None`: it ran past the time (and was ended, together with what it
/// started, for example the program that `ProxyCommand` of the ssh config names). `Err`: it could not be started.
fn run_program(program: &str, args: &[String], input: &[u8], timeout: Duration, max: usize) -> Result<Option<Raw>, NotStarted> {
    run_program_env(program, args, &[], input, timeout, max)
}

/// Which of our own variables `ssh` and its tools get: the home with its config, the agent with the keys, and the proxy for a `ProxyCommand`.
pub(crate) static SSH_OURS: &[&[&str]] = &[SYSTEM, NETWORK, SSH];

/// [`run_program`] with environment variables for the child besides [`SSH_OURS`] (a path, never a secret).
pub(crate) fn run_program_env(program: &str, args: &[String], env: &[(&str, &Path)], input: &[u8], timeout: Duration, max: usize) -> Result<Option<Raw>, NotStarted> {
    let mut run = Run::new(Program::named(program), args, Env::ours(SSH_OURS), Time::AtMost(timeout))
        // the input may hold a secret (a key for `ssh-add`, a password in a script): the copy is wiped
        .input(Input::Bytes(Zeroizing::new(input.to_vec())))
        .out(run::Output::Kept(Cap::first(max)))
        .err(run::Output::Kept(Cap::first(max)));
    for (name, value) in env {
        run = run.variable(name, value);
    }
    let ran = run.run()?;
    let truncated = [&ran.out, &ran.err].into_iter().any(|printed| matches!(printed.rest, Rest::Dropped(1..) | Rest::StillOpen { dropped: 1.. }));
    let code = match ran.end {
        End::OverTime(_) => return Ok(None),
        End::Code(code) => code,
        End::Signal(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => -1,
    };
    Ok(Some(Raw { code, stdout: ran.out.bytes, stderr: ran.err.bytes, truncated }))
}

/// The real transport: the computer's own OpenSSH client.
#[derive(Clone, Debug)]
pub struct OpenSsh {
    /// The program: `ssh`.
    pub ssh: String,
    /// The program: `scp` (copies a file to the server).
    pub scp: String,
    /// The program: `ssh-keyscan`.
    pub keyscan: String,
    pub limits: Limits,
}

impl Default for OpenSsh {
    fn default() -> OpenSsh {
        OpenSsh { ssh: "ssh".to_string(), scp: "scp".to_string(), keyscan: "ssh-keyscan".to_string(), limits: Limits::default() }
    }
}

impl OpenSsh {
    /// The arguments of one connection (never the script).
    #[must_use]
    pub fn arguments(&self, target: &Target) -> Vec<String> {
        self.arguments_with(target, None, None)
    }

    /// The arguments of one connection with a key exchange list and a file for ssh's own log (the
    /// log says which exchange was used).
    #[must_use]
    pub fn arguments_with(&self, target: &Target, kex: Option<&KexList>, log: Option<&Path>) -> Vec<String> {
        self.arguments_for(target, "sh -s", kex, log)
    }

    fn arguments_for(&self, target: &Target, command: &str, kex: Option<&KexList>, log: Option<&Path>) -> Vec<String> {
        let mut args = self.connection_options(target, kex, log);
        args.push("-p".to_string());
        args.push(target.port.to_string());
        args.push("-i".to_string());
        args.push(target.key_path.display().to_string());
        args.push(format!("{}@{}", target.user, target.host));
        args.push(command.to_string());
        args
    }

    /// The `-o` options every connection has (the same for `ssh` and for `scp`), and the log file.
    fn connection_options(&self, target: &Target, kex: Option<&KexList>, log: Option<&Path>) -> Vec<String> {
        let option = |text: String| ["-o".to_string(), text];
        let no_global_file = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut args: Vec<String> = Vec::new();
        let mut options = vec![
            "BatchMode=yes".to_string(),
            "StrictHostKeyChecking=yes".to_string(),
            format!("UserKnownHostsFile={}", option_value(&target.known_hosts.display().to_string())),
            format!("GlobalKnownHostsFile={no_global_file}"),
            // the line is found by the name it was written with, whatever HostName or HostKeyAlias of the user's own config make of the host
            format!("HostKeyAlias={}", known_host_name(&target.host, target.port)),
            "IdentitiesOnly=yes".to_string(),
            "PasswordAuthentication=no".to_string(),
            "KbdInteractiveAuthentication=no".to_string(),
            "ConnectTimeout=15".to_string(),
            "ServerAliveInterval=15".to_string(),
            "ServerAliveCountMax=4".to_string(),
            // a connection that is open already was opened by some key of the person, not by this one
            "ControlMaster=no".to_string(),
            "ControlPath=none".to_string(),
            // how the log names the key ([`let_in`])
            "FingerprintHash=sha256".to_string(),
            if log.is_some() { "LogLevel=DEBUG1".to_string() } else { "LogLevel=ERROR".to_string() },
        ];
        options.extend(kex.and_then(KexList::option));
        for text in options {
            args.extend(option(text));
        }
        if let Some(log) = log {
            args.push("-E".to_string());
            args.push(log.display().to_string());
        }
        args
    }

    /// The arguments of `scp` for one file: the same options, the port as `-P`, the key, quiet, the
    /// local file and `user@host:remote`. An IPv6 address is written in brackets.
    #[must_use]
    pub fn copy_arguments(&self, target: &Target, kex: Option<&KexList>, local: &Path, remote: &str) -> Vec<String> {
        let mut args = self.connection_options(target, kex, None);
        args.push("-P".to_string());
        args.push(target.port.to_string());
        args.push("-i".to_string());
        args.push(target.key_path.display().to_string());
        args.push("-q".to_string());
        args.push("--".to_string());
        args.push(local.display().to_string());
        let host = if target.host.contains(':') { format!("[{}]", target.host) } else { target.host.clone() };
        args.push(format!("{}@{host}:{remote}", target.user));
        args
    }

    pub(crate) fn copy_with(&self, target: &Target, local: &Path, remote: &str, timeout: Duration, kex: Option<&KexList>, env: &[(&str, &Path)]) -> Outcome<()> {
        validate(target, &self.limits)?;
        if !valid_remote_path(remote) {
            return Err(Words::new("azworkspace-ssh-copy-failed").arg("host", &target.host));
        }
        // a path that starts with a dash is not a file name for scp: it is read from the folder
        let local = if local.is_absolute() { local.to_path_buf() } else { Path::new(".").join(local) };
        let args = self.copy_arguments(target, kex, &local, remote);
        let raw = match run_program_env(&self.scp, &args, env, &[], timeout, 64 * 1024) {
            Ok(Some(raw)) => raw,
            Ok(None) => return Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Err(_) => return Err(Words::new("azworkspace-ssh-no-client")),
        };
        if raw.code == 0 {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&raw.stderr).into_owned();
        let words = classify_ssh_failure(&stderr, target);
        // `scp` ends with 1 for its own failures and 255 for the connection's
        Err(if words.key == "azworkspace-ssh-failed" { Words::new("azworkspace-ssh-copy-failed").arg("host", &target.host) } else { words })
    }

    /// The key exchanges this computer's `ssh` knows (`ssh -Q kex`).
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-no-client` when `ssh` cannot be started.
    pub fn supported_kex(&self) -> Outcome<Vec<String>> {
        match run_program(&self.ssh, &["-Q".to_string(), "kex".to_string()], &[], Duration::from_secs(10), 64 * 1024) {
            Ok(Some(raw)) => Ok(parse_kex_query(&String::from_utf8_lossy(&raw.stdout))),
            Ok(None) => Ok(Vec::new()),
            Err(_) => Err(Words::new("azworkspace-ssh-no-client")),
        }
    }

    pub(crate) fn start_with(&self, target: &Target, command: Command, input: &[u8], timeout: Duration, kex: Option<&KexList>, env: &[(&str, &Path)]) -> Reached<Words> {
        if let Err(words) = validate(target, &self.limits) {
            return Reached::NotStarted(words);
        }
        let log = debug_log_path(target);
        let args = self.arguments_for(target, &command.text(), kex, Some(&log));
        let raw = run_program_env(&self.ssh, &args, env, input, timeout, self.limits.command_output_bytes);
        let said = fs::read_to_string(&log);
        // drop: the log is ours alone and holds nothing secret
        let _ = fs::remove_file(&log);
        let failed = |words: Words| match signed_in(said.as_deref().ok()) {
            SignedIn::No => Reached::NotStarted(words),
            SignedIn::Yes | SignedIn::NotKnown => Reached::Broke(words),
        };
        match raw {
            Err(_) => Reached::NotStarted(Words::new("azworkspace-ssh-no-client")),
            Ok(None) => failed(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            // 255 is ssh's own, and -1 an ssh that was ended
            Ok(Some(raw)) if raw.code == 255 || raw.code == -1 => {
                failed(classify_ssh_failure(&with_log_errors(&String::from_utf8_lossy(&raw.stderr), said.as_deref().ok()), target))
            }
            Ok(Some(raw)) => Reached::Ran { code: raw.code, printed: raw.stdout },
        }
    }

    pub(crate) fn run_with(&self, target: &Target, script: &str, timeout: Duration, kex: Option<&KexList>, env: &[(&str, &Path)]) -> Outcome<Output> {
        validate(target, &self.limits)?;
        let log = kex.map(|_| debug_log_path(target));
        let args = self.arguments_with(target, kex, log.as_deref());
        let max = self.limits.command_output_bytes;
        let raw = run_program_env(&self.ssh, &args, env, script.as_bytes(), timeout, max);
        let log_text = log.as_deref().and_then(|path| fs::read_to_string(path).ok());
        let negotiated = log_text.as_deref().and_then(negotiated_kex);
        let let_in = log_text.as_deref().map(let_in).unwrap_or_default();
        if let Some(path) = log.as_deref() {
            // the log is ours alone; it held nothing secret, and it is not kept
            let _ = fs::remove_file(path);
        }
        let raw = match raw {
            Ok(Some(raw)) => raw,
            Ok(None) => return Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Err(_) => return Err(Words::new("azworkspace-ssh-no-client")),
        };
        let stderr = String::from_utf8_lossy(&raw.stderr).into_owned();
        if raw.code == 255 {
            return Err(classify_ssh_failure(&with_log_errors(&stderr, log_text.as_deref()), target));
        }
        Output { code: raw.code, stdout: plain_lines(&String::from_utf8_lossy(&raw.stdout)), stderr: plain_lines(&stderr), truncated: raw.truncated, kex: negotiated, let_in }.of_script(target)
    }
}

/// Whether the server let us in before a connection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SignedIn {
    Yes,
    No,
    /// There is no log.
    NotKnown,
}

/// Reads it in ssh's own log. The line comes before the command is started: `Authenticated to example.org ([203.0.113.7]:22) using "publickey".`
pub(crate) fn signed_in(log: Option<&str>) -> SignedIn {
    match log {
        Some(log) if log.lines().any(|line| line.contains("Authenticated to ") || line.contains("Authentication succeeded")) => SignedIn::Yes,
        // an ssh that wrote nothing at all did not come as far as its first line
        Some("") | None => SignedIn::NotKnown,
        Some(_) => SignedIn::No,
    }
}

/// What `ssh` said about a failure: its standard error and, when it wrote a log (`-E`), the lines
/// of the log that are not debug lines. With `-E`, ssh writes its own errors (no matching key
/// exchange, permission denied) into the log and not on the standard error.
pub(crate) fn with_log_errors(stderr: &str, log: Option<&str>) -> String {
    let mut text = stderr.to_string();
    for line in log.unwrap_or_default().lines().filter(|line| !line.starts_with("debug")) {
        text.push('\n');
        text.push_str(line);
    }
    text
}

/// A name for ssh's log of one connection, next to the workspace's `known_hosts`.
fn debug_log_path(target: &Target) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = target.known_hosts.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    dir.join(format!("ssh-{}-{nanos}.log", std::process::id()))
}

/// The computer's own OpenSSH, with the post-quantum rule: the key exchanges it offers come from
/// [`choose_kex`], and what a connection really used is in [`Output::kex`].
#[derive(Clone, Debug)]
pub struct PolicySsh {
    pub ssh: OpenSsh,
    pub kex: KexList,
}

impl PolicySsh {
    /// The transport for one server. `rule` is the server's exception, if it has one.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-no-client`, or `azworkspace-ssh-local-no-pq-kex` (see [`choose_kex`]).
    pub fn new(ssh: OpenSsh, rule: Option<&PeerRule>, now: u64) -> Outcome<PolicySsh> {
        let local = ssh.supported_kex()?;
        let kex = choose_kex(&local, rule, now)?;
        Ok(PolicySsh { ssh, kex })
    }
}

impl SshTransport for PolicySsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.ssh.scan_host_key(host, port)
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        self.ssh.scan_host_keys(host, port)
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        self.ssh.scan_host_keys_of(host, port, kinds)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.ssh.run_with(target, script, timeout, Some(&self.kex), &[])
    }

    fn start(&self, target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        self.ssh.start_with(target, command, &input, timeout, Some(&self.kex), &[])
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.ssh.copy_with(target, local, remote, timeout, Some(&self.kex), &[])
    }
}

impl SshTransport for OpenSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        let unreachable = || Words::new("azworkspace-ssh-unreachable").arg("host", host).arg("port", port);
        self.scan_host_keys(host, port)?.into_iter().next().ok_or_else(unreachable)
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        let keys = self.scan_host_keys_of(host, port, &KeyKind::ALL)?;
        if keys.is_empty() { Err(Words::new("azworkspace-ssh-unreachable").arg("host", host).arg("port", port)) } else { Ok(keys) }
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        if !valid_host(host, &self.limits) {
            return Err(Words::new("azworkspace-ssh-host-invalid"));
        }
        let args = vec![
            "-T".to_string(),
            "8".to_string(),
            "-p".to_string(),
            port.to_string(),
            "-t".to_string(),
            kinds.iter().map(|kind| kind.word()).collect::<Vec<_>>().join(","),
            host.to_string(),
        ];
        let unreachable = || Words::new("azworkspace-ssh-unreachable").arg("host", host).arg("port", port);
        let raw = match run_program(&self.keyscan, &args, &[], Duration::from_secs(20), 64 * 1024) {
            Ok(Some(raw)) => raw,
            Ok(None) => return Err(unreachable()),
            Err(_) => return Err(Words::new("azworkspace-ssh-no-client")),
        };
        let text = String::from_utf8_lossy(&raw.stdout);
        let mut keys: Vec<HostKey> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|line| {
                let algorithm = line.split_whitespace().nth(1)?.to_string();
                let fingerprint = fingerprint_of_line(line).ok()?;
                Some(HostKey { line: line.to_string(), algorithm, fingerprint })
            })
            .collect();
        keys.sort_by_key(|key| KeyKind::ALL.iter().position(|kind| KeyKind::of(&key.algorithm) == Some(*kind)).unwrap_or(KeyKind::ALL.len()));
        // The line with the greeting of the server (on the standard error, in older programs on the output) says that it is there.
        let greeted = [text.as_ref(), String::from_utf8_lossy(&raw.stderr).as_ref()].iter().any(|said| said.contains("SSH-2.0"));
        if keys.is_empty() && !greeted { Err(unreachable()) } else { Ok(keys) }
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.run_with(target, script, timeout, None, &[])
    }

    fn start(&self, target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        self.start_with(target, command, &input, timeout, None, &[])
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.copy_with(target, local, remote, timeout, None, &[])
    }
}

/// A boxed transport is a transport: a tool that picks the transport at run time (a key file, or
/// a key in memory) holds a `Box<dyn SshTransport>` and passes it on.
impl SshTransport for Box<dyn SshTransport> {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        (**self).scan_host_key(host, port)
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        (**self).scan_host_keys(host, port)
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        (**self).scan_host_keys_of(host, port, kinds)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        (**self).run(target, script, timeout)
    }

    fn start(&self, target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        (**self).start(target, command, input, timeout)
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        (**self).copy_file(target, local, remote, timeout)
    }
}

/// The name a `known_hosts` line uses for `host:port`.
#[must_use]
pub fn known_host_name(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

/// The size limit for a `known_hosts` file.
const KNOWN_HOSTS_BYTES: u64 = 4 * 1024 * 1024;

/// Reads the `known_hosts` file. A missing file gives an empty text. If reading fails, the caller has to stop: treating it as empty would
/// make every known server look new and would overwrite the stored keys.
fn known_hosts_text(known_hosts: &Path) -> Outcome<String> {
    crate::known::text_of(known_hosts, KNOWN_HOSTS_BYTES)
        .or_empty(String::new())
        .map_err(|why| Words::new("azworkspace-ssh-known-hosts-unread").arg("file", known_hosts.display()).arg("why", why))
}

/// The lines pinned for `host:port` in the `known_hosts` file (none when there is no file or no
/// line for the host).
fn pinned_lines(known_hosts: &Path, host: &str, port: u16) -> Outcome<Vec<String>> {
    let name = known_host_name(host, port);
    let of_host = |line: &&str| line.split_whitespace().next().is_some_and(|hosts| hosts.split(',').any(|h| h == name));
    Ok(known_hosts_text(known_hosts)?.lines().map(str::trim).filter(of_host).map(str::to_string).collect())
}

/// The fingerprints pinned for `host:port` in the `known_hosts` file (none when there is no file
/// or no line for the host).
///
/// # Errors
///
/// `azworkspace-ssh-known-hosts-unread` when the file is there and cannot be read.
pub fn pinned_fingerprints(known_hosts: &Path, host: &str, port: u16) -> Outcome<Vec<String>> {
    Ok(pinned_lines(known_hosts, host, port)?.iter().filter_map(|line| fingerprint_of_line(line).ok()).collect())
}

/// The public key blobs pinned for `host:port` in the `known_hosts` file: what a transport that
/// checks the host key itself compares the server's key with, byte for byte.
///
/// # Errors
///
/// As [`pinned_fingerprints`].
pub fn pinned_blobs(known_hosts: &Path, host: &str, port: u16) -> Outcome<Vec<Vec<u8>>> {
    Ok(pinned_lines(known_hosts, host, port)?.iter().filter_map(|line| blob_of_line(line).ok()).collect())
}

/// Writes the key the user confirmed into the workspace's `known_hosts` (once: the same line is
/// not written twice). The file is readable by its owner only.
///
/// # Errors
///
/// `azworkspace-ssh-key-write-failed` when the file cannot be written, `azworkspace-ssh-known-hosts-unread` when it cannot be read. The file is left
/// unchanged in both cases.
pub fn pin(known_hosts: &Path, key: &HostKey) -> Outcome<()> {
    let failed = || Words::new("azworkspace-ssh-key-write-failed").arg("folder", known_hosts.display());
    let mut text = known_hosts_text(known_hosts)?;
    if text.lines().any(|l| l.trim() == key.line.trim()) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(key.line.trim());
    text.push('\n');
    let dir = known_hosts.parent().ok_or_else(failed)?;
    let stem = known_hosts.file_stem().and_then(|s| s.to_str()).ok_or_else(failed)?;
    let temporary = write_private_file(dir, &format!("{stem}-new"), "tmp", text.as_bytes())?;
    fs::rename(&temporary, known_hosts).map_err(|_| failed())
}

/// Takes the lines of `host:port` out of `known_hosts`: the server was removed, and one that is set up again shows a new key.
///
/// # Errors
///
/// `azworkspace-ssh-key-write-failed` when the file cannot be written, `azworkspace-ssh-known-hosts-unread` when it cannot be read. The file is left
/// unchanged in both cases.
pub fn unpin(known_hosts: &Path, host: &str, port: u16) -> Outcome<()> {
    let name = known_host_name(host, port);
    let text = known_hosts_text(known_hosts)?;
    let of_host = |line: &str| line.split_whitespace().next().is_some_and(|hosts| hosts.split(',').any(|one| one == name));
    if !text.lines().any(of_host) {
        return Ok(());
    }
    let kept: String = text.lines().filter(|line| !of_host(line)).flat_map(|line| [line, "\n"]).collect();
    let failed = || Words::new("azworkspace-ssh-key-write-failed").arg("folder", known_hosts.display());
    let dir = known_hosts.parent().ok_or_else(failed)?;
    let stem = known_hosts.file_stem().and_then(|s| s.to_str()).ok_or_else(failed)?;
    let temporary = write_private_file(dir, &format!("{stem}-new"), "tmp", kept.as_bytes())?;
    fs::rename(&temporary, known_hosts).map_err(|_| failed())
}

/// What the server's key says against what the user confirmed before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostTrust {
    /// The server shows a key that was confirmed.
    Pinned { fingerprint: String },
    /// Nothing was confirmed for this server yet: show the fingerprint and ask.
    New(HostKey),
    /// The server shows another key than the one confirmed: do not connect.
    Changed { pinned: Vec<String>, seen: HostKey },
}

/// Reads the server's key and compares it with `known_hosts`. A server with a confirmed key is asked for keys of that kind alone, and
/// for all of them only when it has none: only a new server, or one with other keys, costs a connection for each kind.
///
/// # Errors
///
/// The server cannot be reached or shows no key, or `known_hosts` cannot be read.
pub fn check_host_key(ssh: &dyn SshTransport, known_hosts: &Path, host: &str, port: u16) -> Outcome<HostTrust> {
    let lines = pinned_lines(known_hosts, host, port)?;
    let pinned: Vec<String> = lines.iter().filter_map(|line| fingerprint_of_line(line).ok()).collect();
    let kinds: Vec<KeyKind> = KeyKind::ALL.into_iter().filter(|kind| lines.iter().any(|line| line.split_whitespace().nth(1).and_then(KeyKind::of) == Some(*kind))).collect();
    let mut shown = if kinds.is_empty() { Vec::new() } else { ssh.scan_host_keys_of(host, port, &kinds)? };
    if shown.is_empty() {
        shown = ssh.scan_host_keys(host, port)?;
    }
    // the person may have confirmed a key that is not the best one the server has
    if let Some(at) = shown.iter().position(|key| pinned.contains(&key.fingerprint)) {
        return Ok(HostTrust::Pinned { fingerprint: shown.swap_remove(at).fingerprint });
    }
    let seen = shown.into_iter().next().ok_or_else(|| Words::new("azworkspace-ssh-unreachable").arg("host", host).arg("port", port))?;
    Ok(if pinned.is_empty() { HostTrust::New(seen) } else { HostTrust::Changed { pinned, seen } })
}
