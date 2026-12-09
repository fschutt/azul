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
//! A command is a script on the standard input of `sh -s`: nothing of it (no password, no key) is in
//! the argument list of any process, local or remote.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    ssh_keys::{fingerprint_of_line, write_private_file},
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

/// What a command printed. Both texts are cut at the cap of [`Limits::command_output_bytes`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Output {
    /// The exit code of the command on the server.
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Something was cut.
    pub truncated: bool,
}

/// Runs commands on a server and reads its host key.
pub trait SshTransport: Send + Sync {
    /// The host key `host:port` shows.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or shows no key.
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey>;

    /// Runs `script` (the text goes to the standard input of `sh -s`) on the server, for at most
    /// `timeout`. A command that ends with an error is an `Ok` with its exit code; `Err` is
    /// "could not run it": no connection, no permission, a host key that does not match, a
    /// timeout.
    ///
    /// # Errors
    ///
    /// As said.
    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output>;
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
    let key = if text.contains("permission denied") || text.contains("no more authentication methods") {
        "azworkspace-ssh-auth-failed"
    } else if text.contains("host key verification failed") || text.contains("remote host identification has changed") {
        "azworkspace-ssh-host-key-changed"
    } else if text.contains("connection refused") {
        "azworkspace-ssh-refused"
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
    Words::new(key).arg("host", host).arg("user", &target.user)
}

/// The result of running a program: its output cut at the cap.
struct Raw {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

/// Reads a pipe to its end, keeps the first `max` bytes and drops the rest (the child must never
/// block on a full pipe).
fn drain(source: Option<impl Read + Send + 'static>, max: usize) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut cut = false;
        let Some(mut source) = source else { return (kept, cut) };
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match source.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = max.saturating_sub(kept.len());
                    if n > room {
                        cut = true;
                    }
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
        }
        (kept, cut)
    })
}

/// Runs `program`, feeds it `input` and waits at most `timeout`. `None`: it ran past the time (and
/// was killed). `Err`: it could not be started.
fn run_program(program: &str, args: &[String], input: &[u8], timeout: Duration, max: usize) -> Result<Option<Raw>, std::io::Error> {
    let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let stdin = child.stdin.take();
    let bytes = input.to_vec();
    let writer = thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            // a program that ends early closes the pipe: the error is not interesting
            let _ = stdin.write_all(&bytes);
        }
    });
    let out = drain(child.stdout.take(), max);
    let err = drain(child.stderr.take(), max);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break Some(status),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => thread::sleep(Duration::from_millis(15)),
        }
    };
    let _ = writer.join();
    let (stdout, cut_out) = out.join().unwrap_or_default();
    let (stderr, cut_err) = err.join().unwrap_or_default();
    Ok(status.map(|status| Raw { code: status.code().unwrap_or(-1), stdout, stderr, truncated: cut_out || cut_err }))
}

/// The real transport: the computer's own OpenSSH client.
#[derive(Clone, Debug)]
pub struct OpenSsh {
    /// The program: `ssh`.
    pub ssh: String,
    /// The program: `ssh-keyscan`.
    pub keyscan: String,
    pub limits: Limits,
}

impl Default for OpenSsh {
    fn default() -> OpenSsh {
        OpenSsh { ssh: "ssh".to_string(), keyscan: "ssh-keyscan".to_string(), limits: Limits::default() }
    }
}

impl OpenSsh {
    /// The arguments of one connection (never the script).
    #[must_use]
    pub fn arguments(&self, target: &Target) -> Vec<String> {
        let option = |text: String| ["-o".to_string(), text];
        let no_global_file = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut args: Vec<String> = Vec::new();
        for text in [
            "BatchMode=yes".to_string(),
            "StrictHostKeyChecking=yes".to_string(),
            format!("UserKnownHostsFile={}", target.known_hosts.display()),
            format!("GlobalKnownHostsFile={no_global_file}"),
            "IdentitiesOnly=yes".to_string(),
            "PasswordAuthentication=no".to_string(),
            "KbdInteractiveAuthentication=no".to_string(),
            "ConnectTimeout=15".to_string(),
            "ServerAliveInterval=15".to_string(),
            "ServerAliveCountMax=4".to_string(),
            "LogLevel=ERROR".to_string(),
        ] {
            args.extend(option(text));
        }
        args.push("-p".to_string());
        args.push(target.port.to_string());
        args.push("-i".to_string());
        args.push(target.key_path.display().to_string());
        args.push(format!("{}@{}", target.user, target.host));
        args.push("sh -s".to_string());
        args
    }
}

impl SshTransport for OpenSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        if !valid_host(host, &self.limits) {
            return Err(Words::new("azworkspace-ssh-host-invalid"));
        }
        let args = vec![
            "-T".to_string(),
            "8".to_string(),
            "-p".to_string(),
            port.to_string(),
            "-t".to_string(),
            "ed25519,ecdsa,rsa".to_string(),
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
        let rank = |k: &HostKey| match k.algorithm.as_str() {
            "ssh-ed25519" => 0,
            a if a.starts_with("ecdsa-") => 1,
            _ => 2,
        };
        keys.sort_by_key(rank);
        keys.into_iter().next().ok_or_else(unreachable)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        validate(target, &self.limits)?;
        let args = self.arguments(target);
        let max = self.limits.command_output_bytes;
        let raw = match run_program(&self.ssh, &args, script.as_bytes(), timeout, max) {
            Ok(Some(raw)) => raw,
            Ok(None) => return Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Err(_) => return Err(Words::new("azworkspace-ssh-no-client")),
        };
        let stderr = String::from_utf8_lossy(&raw.stderr).into_owned();
        if raw.code == 255 {
            return Err(classify_ssh_failure(&stderr, target));
        }
        Ok(Output { code: raw.code, stdout: String::from_utf8_lossy(&raw.stdout).into_owned(), stderr, truncated: raw.truncated })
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

/// The fingerprints pinned for `host:port` in the `known_hosts` file (none when there is no file
/// or no line for the host).
#[must_use]
pub fn pinned_fingerprints(known_hosts: &Path, host: &str, port: u16) -> Vec<String> {
    let name = known_host_name(host, port);
    let Ok(text) = fs::read_to_string(known_hosts) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| line.split_whitespace().next().is_some_and(|hosts| hosts.split(',').any(|h| h == name)))
        .filter_map(|line| fingerprint_of_line(line).ok())
        .collect()
}

/// Writes the key the user confirmed into the workspace's `known_hosts` (once: the same line is
/// not written twice). The file is readable by its owner only.
///
/// # Errors
///
/// `azworkspace-ssh-key-write-failed` when the file cannot be written.
pub fn pin(known_hosts: &Path, key: &HostKey) -> Outcome<()> {
    let failed = || Words::new("azworkspace-ssh-key-write-failed").arg("folder", known_hosts.display());
    let mut text = fs::read_to_string(known_hosts).unwrap_or_default();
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

/// Reads the server's key and compares it with `known_hosts`.
///
/// # Errors
///
/// The server cannot be reached or shows no key.
pub fn check_host_key(ssh: &dyn SshTransport, known_hosts: &Path, host: &str, port: u16) -> Outcome<HostTrust> {
    let seen = ssh.scan_host_key(host, port)?;
    let pinned = pinned_fingerprints(known_hosts, host, port);
    Ok(if pinned.is_empty() {
        HostTrust::New(seen)
    } else if pinned.contains(&seen.fingerprint) {
        HostTrust::Pinned { fingerprint: seen.fingerprint }
    } else {
        HostTrust::Changed { pinned, seen }
    })
}
