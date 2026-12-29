//! In-process bindings for `azci install --ssh`, `azci list`, `azci node update`, and `azci remove`
//! over [`azworkspace_core::ssh::SshTransport`].
//!
//! No local `ssh` or `tar` process is invoked anywhere in this module:
//! every remote step runs through `ssh.run` and `ssh.copy_file` using absolute `/tmp/azlin-stage.azci-<hex>`
//! paths that are removed on exit. Host keys are verified and pinned in `<store_root>/known_hosts` before
//! step 1 begins.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
    time::Duration,
};

use azul_crypto::{rng::OsRng, vectors::encode_hex, Rng};
use azworkspace_core::{
    limits::Limits as SshLimits,
    ssh::{self, check_host_key, HostKey, HostTrust, Output, SshTransport, Target},
    stalwart_plan::{parse_state, sh_quote, StepState},
    words::Words,
};

pub use crate::program_source::MachineUpdate;
use crate::{
    clock, fsio,
    job::Store,
    mesh::{
        net::over_ssh::{self, Brought, NoReach, NotJoined},
        verbs,
    },
    node::{self, Node},
    node_bring, private,
    program_source::{self, Source},
    replicate, update, update_record,
};

/// Exit status matching `azproxy::install` / sysexits.
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_REFUSED: i32 = 2;
pub const EXIT_USAGE: i32 = 64;
pub const EXIT_TRY_LATER: i32 = 75;
pub const EXIT_DENIED: i32 = 77;
pub const EXIT_CONFIG: i32 = 78;

/// Timeout for one remote script.
pub const SCRIPT_TIMEOUT: Duration = Duration::from_secs(300);
/// Timeout for copying a binary over SSH.
pub const COPY_TIMEOUT: Duration = Duration::from_secs(600);
/// How long one connection waits for a node that updates itself; after that its answer is asked for.
const BRING_TIMEOUT: Duration = Duration::from_secs(1800);

const THERE_DIR: &str = "\"$HOME\"/.local/bin";
pub(crate) const THERE_BIN: &str = "\"$HOME\"/.local/bin/azci";

/// A structured failure matching `azproxy::install::Failure` (`exit`, `code`, `message`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub exit: i32,
    pub code: String,
    pub message: String,
}

impl Failure {
    pub fn new(exit: i32, code: impl Into<String>, message: impl Into<String>) -> Failure {
        Failure { exit, code: code.into(), message: message.into() }
    }

    pub fn usage(message: impl Into<String>) -> Failure {
        Failure::new(EXIT_USAGE, "usage", message)
    }

    pub fn refused(code: impl Into<String>, message: impl Into<String>) -> Failure {
        Failure::new(EXIT_REFUSED, code, message)
    }

    pub fn denied(code: impl Into<String>, message: impl Into<String>) -> Failure {
        Failure::new(EXIT_DENIED, code, message)
    }

    pub fn failed(code: impl Into<String>, message: impl Into<String>) -> Failure {
        Failure::new(EXIT_FAILED, code, message)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Failure {}

/// Arguments for [`run_in_process`].
#[derive(Clone, Debug, Default)]
pub struct InstallArgs {
    /// `USER@HOST` or `USER@HOST:PORT`.
    pub ssh: String,
    /// Private key file path, or `store:NAME` for a key read from memory by the transport.
    pub key: PathBuf,
    /// Optional node name; defaults to the host part of `ssh`.
    pub name: Option<String>,
    /// Explicit binary path; otherwise looked up beside the exe (`beside`) and in `<store_root>/binaries`.
    pub binary: Option<PathBuf>,
    /// Confirmed SSH host key fingerprint (`SHA256:...`).
    pub host_key: Option<String>,
    /// Allow classical SSH key exchange (saved as `kex=classical` in the node file).
    pub allow_classical_kex: bool,
    /// Optional release public key hex (falls back to compile-time `AZCI_RELEASE_PUBLIC_KEY` when `None`).
    pub release_key: Option<String>,
}

/// Result of a completed in-process `azci install --ssh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub login: String,
    pub ssh_port: u16,
    /// Remote version/build reported by `azci __facts` (for example `azci 0.1.0+g...`).
    pub version: String,
    /// Whether the remote binary changed.
    pub changed: bool,
    /// The signed program of this install, by its digest. A newer one may have stayed on the machine.
    pub sha384: String,
    /// Human-readable `/dev/kvm` summary from `node::kvm_line`.
    pub kvm_line: String,
    /// Whether the machine is in the network of this computer now, or why not. Without it azci is there, and takes jobs over ssh only.
    pub joined: Result<Brought, NotJoined>,
    /// Suggested next command.
    pub next: String,
}

/// Progress reported by [`run_in_process`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Step { step: u8, of: u8, text: String },
    Note(String),
}

impl Event {
    fn step(step: u8, text: String) -> Event {
        Event::Step { step, of: 4, text }
    }

    /// The line formatted like the command line output.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Event::Step { step, of, text } => format!("[{step}/{of}] {text}"),
            Event::Note(note) => format!("azci: {note}"),
        }
    }
}

/// Kind of machine returned by [`list_machines`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachineKind {
    Ssh,
    Mesh,
}

/// One machine in [`MachineList`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineEntry {
    pub kind: MachineKind,
    /// What an update, a removal and a question name: the whole name of an SSH node, the key of a member of the network.
    pub id: String,
    pub name: String,
    pub login: String,
    pub os: String,
    pub arch: String,
    pub version: Option<String>,
    pub update: MachineUpdate,
    /// `Some(true)` online, `Some(false)` offline/damaged, `None` not probed (SSH nodes).
    pub online: Option<bool>,
    /// Running jobs when reported by the mesh.
    pub jobs: Option<u32>,
    /// Last loss note or offline/damaged reason.
    pub why: Option<String>,
    pub this_machine: bool,
}

/// Combined SSH + mesh machine listing without stdout output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineList {
    pub machines: Vec<MachineEntry>,
    pub mesh_error: Option<String>,
}

/// Outcome of [`remove_machine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveOutcome {
    Ssh { name: String },
    /// `not_yet_at`: the members that do not have the new list, by name. They still believe the old one.
    Mesh { name: String, epoch: u64, not_yet_at: Vec<String> },
}

/// Refusal or error from [`remove_machine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveError {
    NotFound(String),
    Ambiguous(String),
    Refused(String),
    Failed(String),
}

impl fmt::Display for RemoveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RemoveError::NotFound(why)
            | RemoveError::Ambiguous(why)
            | RemoveError::Refused(why)
            | RemoveError::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for RemoveError {}

fn split_login(login: &str) -> Result<(&str, &str), Failure> {
    login
        .split_once('@')
        .filter(|(user, host)| !user.is_empty() && !host.is_empty())
        .ok_or_else(|| Failure::usage(format!("{login:?} is not user@host")))
}

fn describe_ssh(words: &Words) -> String {
    let get = |name: &str| words.get(name).unwrap_or("?").to_string();
    match words.key.as_str() {
        "azworkspace-ssh-kex-refused" => format!("{} offers no post-quantum key exchange (it offers: {})", get("host"), get("offer")),
        "azworkspace-ssh-local-no-pq-kex" => "the ssh of this computer knows no post-quantum key exchange".to_string(),
        "azworkspace-ssh-auth-failed" => format!("{} refused the key for {}", get("host"), get("user")),
        "azworkspace-ssh-host-key-changed" => format!("the host key of {} is not the one that was confirmed (confirmed keys are in {}). Nothing was sent", get("host"), get("known_hosts")),
        "azworkspace-ssh-refused" => format!("{} refused the connection", get("host")),
        "azworkspace-ssh-unreachable" => format!("{} did not answer", get("host")),
        "azworkspace-ssh-no-such-host" => format!("the name {} is not known", get("host")),
        "azworkspace-ssh-key-unusable" => "the key cannot be used".to_string(),
        "azworkspace-ssh-timeout" => format!("{} took too long", get("host")),
        "azworkspace-ssh-no-client" => "this computer has no ssh, scp and ssh-keyscan to run".to_string(),
        "azworkspace-ssh-copy-failed" => format!("copying the program to {} failed", get("host")),
        "azworkspace-ssh-copy-unsupported" => "this connection cannot copy a file".to_string(),
        "azworkspace-ssh-host-invalid" => "the host is not a name or an address that ssh takes".to_string(),
        "azworkspace-ssh-user-invalid" => "the user is not a name that ssh takes".to_string(),
        "azworkspace-ssh-port-invalid" => "the ssh port is not from 1 to 65535".to_string(),
        "azworkspace-ssh-key-write-failed" => format!("the known_hosts file in {} cannot be written", get("folder")),
        "azworkspace-ssh-failed" => format!("ssh to {} as {} failed", get("host"), get("user")),
        _ => words.to_string(),
    }
}

fn failure_of_ssh(words: &Words) -> Failure {
    let (code, status) = match words.key.as_str() {
        "azworkspace-ssh-auth-failed" | "azworkspace-ssh-host-key-changed" => ("ssh-denied", EXIT_DENIED),
        "azworkspace-ssh-refused" | "azworkspace-ssh-unreachable" | "azworkspace-ssh-no-such-host" | "azworkspace-ssh-timeout" => ("ssh-unreachable", EXIT_TRY_LATER),
        "azworkspace-ssh-kex-refused" | "azworkspace-ssh-local-no-pq-kex" => ("ssh-kex", EXIT_REFUSED),
        "azworkspace-ssh-key-unusable" | "azworkspace-ssh-host-invalid" | "azworkspace-ssh-user-invalid" | "azworkspace-ssh-port-invalid" | "azworkspace-ssh-no-client" => ("ssh-config", EXIT_CONFIG),
        _ => ("ssh-failed", EXIT_FAILED),
    };
    Failure::new(status, code, describe_ssh(words))
}

fn script_failure(output: &Output, step: &str) -> Failure {
    let word = output.stderr.lines().find_map(|line| line.strip_prefix("AZ-ERROR=")).unwrap_or("");
    let (code, why) = match word {
        "checksum" => ("checksum", "the program that arrived is not the one that was sent (its sha384 differs)".to_string()),
        "smoke" => ("smoke", "the smoke job did not print the expected line".to_string()),
        "store-check" => {
            let said: Vec<&str> = output.stderr.lines().filter(|line| !line.starts_with("AZ-ERROR=")).collect();
            let said: String = said.join("\n").chars().take(400).collect();
            ("store-check", format!("the folders of the node are refused by the new program, and the old program stays in place:\n{said}"))
        }
        other if !other.is_empty() => ("script", format!("the script said {other}")),
        _ => {
            let tail: Vec<&str> = output.stderr.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
            ("script", format!("the script ended with status {}{}", output.code, if tail.is_empty() { String::new() } else { format!(": {}", tail.join(" / ")) }))
        }
    };
    Failure::new(EXIT_FAILED, code, format!("{step}: {why}"))
}

fn hex_token(bytes: usize) -> Result<String, Failure> {
    let mut buf = vec![0u8; bytes];
    OsRng.fill(&mut buf).map_err(|_| Failure::failed("no-rng", "the system gave no randomness"))?;
    Ok(encode_hex(&buf))
}

/// Verifies the server's host key against `<store_root>/known_hosts` and `expected` (or `ask`), pinning new confirmed keys.
pub fn trust_host(
    ssh: &dyn SshTransport,
    store_root: &Path,
    host: &str,
    port: u16,
    expected: Option<&str>,
    ask: &mut dyn FnMut(&HostKey) -> bool,
) -> Result<String, Failure> {
    let known_hosts = store_root.join("known_hosts");
    let trust = check_host_key(ssh, &known_hosts, host, port).map_err(|words| failure_of_ssh(&words))?;
    match trust {
        HostTrust::Pinned { fingerprint } => match expected {
            Some(want) if want != fingerprint => Err(Failure::denied(
                "host-key-mismatch",
                format!("the host key of {host} is {fingerprint} and you expected {want}. Nothing was sent"),
            )),
            _ => Ok(fingerprint),
        },
        HostTrust::Changed { pinned, seen } => Err(Failure::denied(
            "host-key-changed",
            format!(
                "the host key of {host} is {} and the one that was confirmed is {}. Nothing was sent. If the server was set up again, take its line out of {} and run the command again",
                seen.fingerprint,
                pinned.join(", "),
                known_hosts.display()
            ),
        )),
        HostTrust::New(key) => {
            let confirmed = match expected {
                Some(want) if want == key.fingerprint => true,
                Some(want) => {
                    return Err(Failure::denied(
                        "host-key-mismatch",
                        format!("the host key of {host} is {} and you expected {want}. Nothing was sent", key.fingerprint),
                    ));
                }
                None => ask(&key),
            };
            if !confirmed {
                return Err(Failure::denied(
                    "host-key-unconfirmed",
                    format!("the host key of {host} is {} and nobody confirmed it. Nothing was sent", key.fingerprint),
                ));
            }
            private::make_folder(store_root).map_err(|e| Failure::failed("known-hosts", fsio::io_error(store_root, &e)))?;
            fsio::locked(&known_hosts, || ssh::pin(&known_hosts, &key).map_err(|words| describe_ssh(&words)))
                .map_err(|why| Failure::denied("known-hosts", why))?;
            Ok(key.fingerprint)
        }
    }
}

fn validate_key(key: &Path) -> Result<PathBuf, Failure> {
    match node::store_name(key) {
        Some(name) if node::valid_store_name(name) => Ok(key.to_path_buf()),
        Some(_) => Err(Failure::usage("--key store:NAME: the name of a key in the key store is letters, digits, . _ - (at most 200)")),
        None => {
            let abs = std::path::absolute(key).map_err(|e| Failure::refused("no-key", fsio::io_error(key, &e)))?;
            if !abs.is_file() {
                return Err(Failure::refused("no-key", format!("there is no key file {}", abs.display())));
            }
            Ok(abs)
        }
    }
}

fn stage_dir(ssh: &dyn SshTransport, target: &Target) -> Result<String, Failure> {
    let stage = format!("/tmp/azlin-stage.azci-{}", hex_token(8)?);
    if !ssh::valid_remote_path(&stage) {
        return Err(Failure::failed("stage", "generated stage path is invalid"));
    }
    // a connection that dropped before may have left one: those older than a day go
    let old = "find /tmp -maxdepth 1 -type d -name 'azlin-stage.azci-*' -user \"$(id -un)\" -mtime +0 -exec rm -rf {} + 2>/dev/null || :";
    let out = ssh.run(target, &format!("set -eu\n{old}\nmkdir -m 0700 {}\n", sh_quote(&stage)), SCRIPT_TIMEOUT).map_err(|w| failure_of_ssh(&w))?;
    if out.code != 0 {
        return Err(script_failure(&out, "creating stage folder"));
    }
    Ok(stage)
}

fn cleanup_stage(ssh: &dyn SshTransport, target: &Target, stage: &str) {
    let _ = ssh.run(target, &format!("rm -rf {}\n", sh_quote(stage)), SCRIPT_TIMEOUT);
}

/// What root runs once for `account`, after the program was put into its folder: `azci native box`. The account can write that folder, so root runs
/// nothing out of it: it takes a copy into a folder that only root opens, and runs the copy when its digest is the one of the signed program.
pub fn box_script(account: &str, want_sha384: &str) -> String {
    format!(
        "set -eu\n\
         ACCOUNT={account_q}\n\
         WANT={want_q}\n\
         USER_ID=$(id -u \"$ACCOUNT\")\n\
         PROGRAM=$(getent passwd \"$ACCOUNT\" | cut -d: -f6)/.local/bin/azci\n\
         OWN=$(mktemp -d /root/azci-box.XXXXXXXX)\n\
         trap 'rm -rf \"$OWN\"' EXIT\n\
         if [ ! -f \"$PROGRAM\" ]; then echo 'azci is not there' >&2; exit 41; fi\n\
         cp \"$PROGRAM\" \"$OWN/azci\"\n\
         RAW=$({digest})\n\
         GOT=$(printf '%s\\n' \"$RAW\" | tr ' \\t=' '\\n\\n\\n' | grep -E '^[0-9a-fA-F]{{96}}$' | head -n 1 | tr 'A-F' 'a-f')\n\
         if [ \"$GOT\" != \"$WANT\" ]; then echo 'the azci of the server is not the signed program that came with this one' >&2; exit 41; fi\n\
         chmod 0700 \"$OWN/azci\"\n\
         SUDO_USER=\"$ACCOUNT\" SUDO_UID=\"$USER_ID\" \"$OWN/azci\" native box --for \"$PROGRAM\" </dev/null\n",
        account_q = sh_quote(account),
        want_q = sh_quote(want_sha384),
        digest = update::digest_script("\"$OWN/azci\""),
    )
}

fn install_binary_script(stage: &str, want_sha384: &str) -> String {
    let digest = update::digest_script("\"$STAGE/azci\"");
    let mode_like = update::mode_like_script(THERE_BIN, &format!("{THERE_BIN}.new"));
    format!(
        "set -eu\n\
         STAGE={stage_q}\n\
         WANT={want_q}\n\
         trap 'rm -rf \"$STAGE\"' EXIT\n\
         RAW=$({digest})\n\
         GOT=$(printf '%s\\n' \"$RAW\" | tr ' \\t=' '\\n\\n\\n' | grep -E '^[0-9a-fA-F]{{96}}$' | head -n 1 | tr 'A-F' 'a-f')\n\
         if [ \"$GOT\" != \"$WANT\" ]; then echo 'AZ-ERROR=checksum' >&2; exit 41; fi\n\
         mkdir -p {THERE_DIR}\n\
         if [ -f {THERE_BIN} ] && cmp -s \"$STAGE/azci\" {THERE_BIN}; then\n\
           if ( {unproven} ); then echo 'AZ-PREV=yes'; fi\n\
           echo 'AZ-STATE=unchanged'\n\
         else\n\
           cp \"$STAGE/azci\" {THERE_BIN}.new\n\
           {mode_like}\n\
           if [ -f {THERE_BIN} ]; then\n\
             if ! SAID=$({THERE_BIN}.new __store-check 2>&1); then\n\
               rm -f {THERE_BIN}.new\n\
               printf '%s\\n' \"$SAID\" >&2\n\
               echo 'AZ-ERROR=store-check' >&2\n\
               exit 42\n\
             fi\n\
           fi\n\
           ( {swap} )\n\
           if ( {unproven} ); then echo 'AZ-PREV=yes'; fi\n\
           echo 'AZ-STATE=changed'\n\
         fi\n",
        stage_q = sh_quote(stage),
        want_q = sh_quote(want_sha384),
        swap = update::swap_script(),
        unproven = update::unproven_script(),
    )
}

/// Puts the program back that was there before this install, and says in the failure whether that worked.
fn put_back(ssh: &dyn SshTransport, target: &Target, mut why: Failure) -> Failure {
    let restored = match ssh.run(target, &format!("{}\n", update::restore_script()), SCRIPT_TIMEOUT) {
        Ok(out) if out.code == 0 => Ok(()),
        Ok(out) => Err(format!("exit {}: {}", out.code, out.stderr.trim().chars().take(200).collect::<String>())),
        Err(words) => Err(describe_ssh(&words)),
    };
    why.message = match restored {
        Ok(()) => format!("{}; the old program is back", why.message),
        Err(e) => format!("{}; and the old program could not be put back: {e}", why.message),
    };
    why
}

/// The smoke job of an install: a job on the node prints the line that was sent.
fn run_smoke(ssh: &dyn SshTransport, target: &Target) -> Result<(), Failure> {
    let smoke = ssh.run(target, &crate::node::smoke_script(), SCRIPT_TIMEOUT).map_err(|w| failure_of_ssh(&w))?;
    if smoke.code != 0 {
        return Err(script_failure(&smoke, "the smoke job failed"));
    }
    if !smoke.stdout.contains("hello from AzCI") {
        return Err(Failure::failed("smoke", format!("the smoke job failed; its log:\n{}", smoke.stdout)));
    }
    Ok(())
}

fn pinned_wasmer_digest(target: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(crate::runtime::MANIFEST).ok()?;
    let wasmer = manifest.get("tools")?.as_array()?.iter().find(|tool| {
        tool.get("name").and_then(|v| v.as_str()) == Some("wasmer")
            && tool.get("version").and_then(|v| v.as_str()) == Some(crate::runtime::WASMER_VERSION)
    })?;
    let hex = wasmer.get("engines")?.get(target)?.get("sha384")?.as_str()?;
    (hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("sha384:{hex}"))
}

fn local_pinned_wasmer(store_root: &Path, os: &str, cpu: &str) -> Option<(PathBuf, String)> {
    let target = crate::runtime::target(os, cpu)?;
    let digest = pinned_wasmer_digest(target)?;
    let blob = store_root.join("tools").join("blobs").join(digest.replace(':', "-"));
    if blob.is_file() && replicate::sha384_of(&blob).ok().as_deref() == Some(digest.as_str()) {
        Some((blob, digest))
    } else {
        None
    }
}

fn ensure_wasmer(ssh: &dyn SshTransport, target: &Target, store_root: &Path, os: &str, cpu: &str) -> Result<(), Failure> {
    let has = ssh.run(target, &format!("{THERE_BIN} __has-wasmer\n"), SCRIPT_TIMEOUT).map_err(|w| failure_of_ssh(&w))?;
    if has.code == 0 && has.stdout.starts_with("yes") {
        return Ok(());
    }
    if let Some((blob, digest)) = local_pinned_wasmer(store_root, os, cpu) {
        let stage = stage_dir(ssh, target)?;
        let remote = format!("{stage}/wasmer");
        if let Err(words) = ssh.copy_file(target, &blob, &remote, COPY_TIMEOUT) {
            cleanup_stage(ssh, target, &stage);
            return Err(failure_of_ssh(&words));
        }
        let script = format!(
            "set -eu\nSTAGE={}\ntrap 'rm -rf \"$STAGE\"' EXIT\n{THERE_BIN} __take-wasmer {} < \"$STAGE/wasmer\"\n",
            sh_quote(&stage),
            sh_quote(&digest)
        );
        let out = ssh.run(target, &script, COPY_TIMEOUT).map_err(|w| {
            cleanup_stage(ssh, target, &stage);
            failure_of_ssh(&w)
        })?;
        if out.code != 0 {
            return Err(script_failure(&out, "sending Wasmer to the node"));
        }
        return Ok(());
    }
    let setup = ssh.run(target, &format!("{THERE_BIN} __setup\n"), COPY_TIMEOUT).map_err(|w| failure_of_ssh(&w))?;
    if setup.code != 0 {
        return Err(script_failure(&setup, "the start of Wasmer failed on the node"));
    }
    Ok(())
}

/// Copies the program to the machine and puts it in the place of the one that is there. Whether something changed, and whether an older
/// program was kept.
fn copy_program(ssh: &dyn SshTransport, target: &Target, binary: &Path, program: &update::Program) -> Result<(bool, bool), Failure> {
    let stage = stage_dir(ssh, target)?;
    let remote = format!("{stage}/azci");
    if let Err(words) = ssh.copy_file(target, binary, &remote, COPY_TIMEOUT) {
        cleanup_stage(ssh, target, &stage);
        return Err(failure_of_ssh(&words));
    }
    let installed = ssh.run(target, &install_binary_script(&stage, &program.sha384), SCRIPT_TIMEOUT).map_err(|w| {
        cleanup_stage(ssh, target, &stage);
        let mut why = failure_of_ssh(&w);
        why.message = format!("{}. The machine may run the new program already: install again, the old one goes back when the new one does not work", why.message);
        why
    })?;
    if installed.code != 0 {
        return Err(script_failure(&installed, "installing the program"));
    }
    // a program that was there before is kept as azci.prev, and goes back when the new one does not work on this node
    Ok((parse_state(&installed.stdout) == StepState::Changed, installed.stdout.lines().any(|line| line.trim() == "AZ-PREV=yes")))
}

/// Installs or updates `azci` on a remote host over `ssh` in this process.
///
/// Steps:
/// 1. Verify and pin host key (before emitting step 1), ask `uname -sm`, locate and verify the signed binary.
/// 2. Stage to `/tmp/azlin-stage.azci-<hex>` via `ssh.copy_file`, verify sha384 on the host, replace `~/.local/bin/azci`.
/// 3. Ensure Wasmer (`__has-wasmer`, local cached `__take-wasmer`, or `__setup`).
/// 4. Run a smoke job via remote `tar`, query `__facts`, save `<store_root>/nodes/<name>` and `update/seen.tsv`. Then the machine joins the
///    network of `home`.
pub fn run_in_process(
    ssh: &dyn SshTransport,
    store_root: &Path,
    home: &MeshHome,
    args: &InstallArgs,
    beside: Option<&Path>,
    ask: &mut dyn FnMut(&HostKey) -> bool,
    on: &mut dyn FnMut(&Event),
) -> Result<Installed, Failure> {
    let (login, ssh_port) = node::parse_target(&args.ssh).map_err(Failure::usage)?;
    let (user, host) = split_login(&login)?;
    let name = args.name.clone().unwrap_or_else(|| host.to_string());
    node::new_name(&name).map_err(Failure::usage)?;
    let key = validate_key(&args.key)?;
    let known_hosts = store_root.join("known_hosts");
    let target = Target {
        host: host.to_string(),
        port: ssh_port,
        user: user.to_string(),
        key_path: key.clone(),
        known_hosts,
    };
    ssh::validate(&target, &SshLimits::default()).map_err(|words| failure_of_ssh(&words))?;

    // Host key verification and pinning happen strictly before step 1 begins.
    let fingerprint = trust_host(ssh, store_root, host, ssh_port, args.host_key.as_deref(), ask)?;
    on(&Event::step(1, format!("connected to {login}:{ssh_port}, host key {fingerprint}")));

    let uname = ssh.run(&target, "uname -sm\n", SCRIPT_TIMEOUT).map_err(|w| failure_of_ssh(&w))?;
    if let Some(why) = classical(args.allow_classical_kex, &login, &uname) {
        return Err(Failure::refused("ssh-kex", why));
    }
    if uname.code != 0 {
        return Err(script_failure(&uname, "asking the node what it is"));
    }
    let (os, cpu) = node::machine_of(&uname.stdout).map_err(|why| Failure::refused("unsupported-machine", why))?;
    let source = Source::new(store_root, args.release_key.as_deref(), &|name| std::env::var(name).ok());
    let binary = match &args.binary {
        Some(file) if file.is_file() => file.clone(),
        Some(file) => return Err(Failure::refused("no-binary", format!("there is no program file {}", file.display()))),
        None => program_source::found(&source, beside, os, cpu).map_err(|why| Failure::refused("no-binary", why))?,
    };
    let program = update::Program::read(&binary, &replicate::sha384_of).map_err(|why| Failure::refused("bad-binary", why))?;
    if program.os != os || program.arch != cpu {
        return Err(Failure::refused("wrong-cpu", format!("{} is for {} {}, the node is {os} {cpu}", binary.display(), program.os, program.arch)));
    }
    update_record::check_with(&program, source.release.clone())
        .map_err(|why| Failure::refused("release-record", why))?;

    // a machine that is added again, or by a second owner, keeps an azci that is newer than the release
    let there = program_source::release_of_program(&program.file)
        .and_then(|_| ssh.run(&target, &format!("{THERE_BIN} __facts\n"), SCRIPT_TIMEOUT).ok())
        .filter(|out| out.code == 0)
        .map(|out| update::parse_reported(&out.stdout).azci)
        .unwrap_or_default();
    let (changed, had_one) = if let Some(why) = program_source::stays(&there, &program.file) {
        on(&Event::step(2, format!("the program stays: {why}")));
        (false, false)
    } else {
        on(&Event::step(2, format!("copying {} to ~/.local/bin/azci ({os} {cpu})", binary.display())));
        copy_program(ssh, &target, &binary, &program)?
    };
    let undo = |why: Failure| if had_one { put_back(ssh, &target, why) } else { why };

    on(&Event::step(3, "Wasmer on the node".to_string()));
    ensure_wasmer(ssh, &target, store_root, os, cpu).map_err(&undo)?;

    on(&Event::step(4, "a smoke job".to_string()));
    run_smoke(ssh, &target).map_err(&undo)?;
    let facts = ssh
        .run(&target, &format!("{}\n{THERE_BIN} __facts\n", update::proven_script()), SCRIPT_TIMEOUT)
        .ok()
        .filter(|out| out.code == 0)
        .map(|out| out.stdout);
    let kvm_line = node::kvm_line(&name, facts.as_deref());
    on(&Event::Note(kvm_line.clone()));

    let store = Store { root: store_root.to_path_buf() };
    let nodes_dir = store_root.join("nodes");
    private::make_folder(&nodes_dir).map_err(|e| Failure::failed("write-node", fsio::io_error(&nodes_dir, &e)))?;
    let node = Node {
        name: name.clone(),
        login: login.clone(),
        port: ssh_port,
        key,
        control: None,
        pins: None,
        kex: crate::ssh_kex::Kex { allow_classical: args.allow_classical_kex, known: None },
    };
    let node_file = nodes_dir.join(&name);
    fsio::write_whole(&node_file, node.to_text()).map_err(|why| Failure::failed("write-node", why))?;
    if let Some(text) = &facts {
        update::record(&store, &[(name.clone(), text.clone())], clock::now_ms());
    }
    let reported = facts.as_deref().map(update::parse_reported).unwrap_or_default();
    let version = if reported.azci.is_empty() { "azci".to_string() } else { format!("azci {}", reported.azci) };
    let next = format!("azci run --node {name} -- 'ls'");
    // the same transport and the same target as every step before: a machine with another host key than the confirmed one gets nothing
    let joined = over_ssh::bring(home, &name, over_ssh::address_of(host, ssh_port), &mut |words, text| azci_there(ssh, &target, words, text));
    if let Err(why) = &joined {
        on(&Event::Note(format!("{name} did not join the network: {why}")));
    }
    Ok(Installed { name, login, ssh_port, version, changed, sha384: program.sha384, kvm_line, joined, next })
}

/// Runs azci on the machine with these words and one line of text on its standard input.
fn azci_there(ssh: &dyn SshTransport, target: &Target, words: &[&str], text: &str) -> Result<String, NoReach> {
    let script = format!("{THERE_BIN} {} <<'AZCI-TEXT'\n{text}\nAZCI-TEXT\n", words.join(" "));
    let out = ssh.run(target, &script, SCRIPT_TIMEOUT).map_err(|words| NoReach::Lost(describe_ssh(&words)))?;
    if out.code == 0 { Ok(out.stdout) } else { Err(NoReach::Ended(over_ssh::first_line(&out.stderr))) }
}

/// Hands the newest members and settings to the machine `name` over ssh: an approval that was given here counts there from now on.
pub fn hand_over(ssh: &dyn SshTransport, target: &Target, home: &MeshHome, name: &str) -> Result<Brought, NotJoined> {
    over_ssh::hand(home, name, over_ssh::address_of(&target.host, target.port), &mut |words, text| azci_there(ssh, target, words, text))
}

/// Why a connection that used a classical key exchange is refused. `None` when the node may use one, and when the transport names no exchange.
fn classical(allowed: bool, login: &str, out: &Output) -> Option<String> {
    let kex = out.kex.as_deref().filter(|kex| !allowed && !crate::ssh_kex::is_post_quantum(kex))?;
    let flag = crate::ssh_kex::FLAG;
    Some(format!("{login} offers no post-quantum key exchange (this connection used {kex}); update its OpenSSH (9.0 or later), or add it with {flag}"))
}

/// [`update::Fleet`] implemented over [`SshTransport`] and the store's `known_hosts` (no local `ssh` or `tar`).
pub struct TransportFleet<'a> {
    pub ssh: &'a dyn SshTransport,
    pub store: &'a Store,
    pub known_hosts: PathBuf,
}

fn node_file(store: &Store, name: &str) -> Result<Node, String> {
    if !node::valid_name(name) {
        return Err(format!("there is no node {name:?}, see `azci list`"));
    }
    let text = fs::read_to_string(store.root.join("nodes").join(name)).map_err(|_| format!("there is no node {name:?}, see `azci list`"))?;
    Node::parse(name, &text).ok_or_else(|| format!("the file of node {name:?} is damaged"))
}

/// The machine `name` as it was added, and how ssh reaches it.
pub(crate) fn node_and_target(store: &Store, name: &str, known_hosts: &Path) -> Result<(Node, Target), String> {
    let node = node_file(store, name)?;
    let (user, host) = split_login(&node.login).map_err(|f| f.message)?;
    let target = Target { host: host.to_string(), port: node.port, user: user.to_string(), key_path: node.key.clone(), known_hosts: known_hosts.to_path_buf() };
    ssh::validate(&target, &SshLimits::default()).map_err(|words| describe_ssh(&words))?;
    Ok((node, target))
}

impl<'a> TransportFleet<'a> {
    pub fn new(ssh: &'a dyn SshTransport, store: &'a Store, known_hosts: PathBuf) -> TransportFleet<'a> {
        TransportFleet { ssh, store, known_hosts }
    }

    fn node(&self, name: &str) -> Result<Node, String> {
        node_file(self.store, name)
    }

    fn target_for(&self, name: &str) -> Result<Target, String> {
        node_and_target(self.store, name, &self.known_hosts).map(|(_, target)| target)
    }

    fn run_ok(&self, name: &str, script: &str, what: &str) -> Result<Output, String> {
        let target = self.target_for(name)?;
        let out = self.ssh.run(&target, script, SCRIPT_TIMEOUT).map_err(|words| describe_ssh(&words))?;
        if out.code == 0 {
            return Ok(out);
        }
        let said: String = out.stderr.trim().chars().take(200).collect();
        if said.is_empty() {
            Err(format!("{what} failed (exit {})", out.code))
        } else {
            Err(format!("{what} failed (exit {}): {said}", out.code))
        }
    }
}

impl TransportFleet<'_> {
    /// What the script printed there, whatever its exit code was; none without a connection.
    fn said(&self, name: &str, script: &str, time: Duration) -> Option<String> {
        let target = self.target_for(name).ok()?;
        self.ssh.run(&target, &format!("{script}\n"), time).ok().filter(|out| out.code != update::NO_CONNECTION).map(|out| out.stdout)
    }
}

impl update::Fleet for TransportFleet<'_> {
    fn facts(&self, name: &str) -> Result<String, String> {
        let node = self.node(name)?;
        let target = self.target_for(name)?;
        let out = self.ssh.run(&target, &format!("{THERE_BIN} __facts\n"), SCRIPT_TIMEOUT).map_err(|words| describe_ssh(&words))?;
        // the first connection of an update: a refusal here comes before anything is sent
        if let Some(why) = classical(node.kex.allow_classical, &node.login, &out) {
            return Err(why);
        }
        if out.code != 0 {
            return Err(update::SILENT.to_string());
        }
        update::record(self.store, &[(name.to_string(), out.stdout.clone())], clock::now_ms());
        Ok(out.stdout)
    }

    fn running(&self, name: &str) -> Option<usize> {
        let target = self.target_for(name).ok()?;
        let asked = self
            .ssh
            .run(&target, &format!("{THERE_BIN} __running\n"), SCRIPT_TIMEOUT)
            .ok()
            .filter(|out| out.code == 0)
            .and_then(|out| out.stdout.trim().parse::<usize>().ok());
        asked.or_else(|| {
            self.ssh
                .run(&target, &format!("{THERE_BIN} status\n"), SCRIPT_TIMEOUT)
                .ok()
                .filter(|out| out.code == 0)
                .map(|out| update::running_in(&out.stdout))
        })
    }

    fn digest(&self, name: &str) -> Option<String> {
        let target = self.target_for(name).ok()?;
        let out = self.ssh.run(&target, &update::digest_script(THERE_BIN), SCRIPT_TIMEOUT).ok()?;
        if out.code != 0 {
            return None;
        }
        update::hex_of(&out.stdout)
    }

    fn send(&self, name: &str, file: &Path) -> Result<String, String> {
        let bytes = fs::metadata(file).map_err(|e| fsio::io_error(file, &e))?.len();
        if bytes > update::MOST_PROGRAM_BYTES {
            return Err(format!("{} is over {} MiB: that is no AzCI", file.display(), update::MOST_PROGRAM_BYTES >> 20));
        }
        let target = self.target_for(name)?;
        let stage = stage_dir(self.ssh, &target).map_err(|f| f.message)?;
        let remote = format!("{stage}/azci");
        if let Err(words) = self.ssh.copy_file(&target, file, &remote, COPY_TIMEOUT) {
            cleanup_stage(self.ssh, &target, &stage);
            return Err(describe_ssh(&words));
        }
        let script = format!(
            "set -eu\nSTAGE={}\ntrap 'rm -rf \"$STAGE\"' EXIT\nmkdir -p {THERE_DIR}\ncp \"$STAGE/azci\" {THERE_BIN}.new\n{}\n{}\n",
            sh_quote(&stage),
            update::mode_like_script(THERE_BIN, &format!("{THERE_BIN}.new")),
            update::digest_script(&format!("{THERE_BIN}.new")),
        );
        let out = self.ssh.run(&target, &script, SCRIPT_TIMEOUT).map_err(|words| {
            cleanup_stage(self.ssh, &target, &stage);
            describe_ssh(&words)
        })?;
        if out.code != 0 {
            let said: String = out.stderr.trim().chars().take(200).collect();
            return Err(format!("copying the program failed (exit {}): {said}", out.code));
        }
        update::hex_of(&out.stdout).ok_or_else(|| "the node answered no sha384".to_string())
    }

    fn bring(&self, name: &str, run: &str, sha384: &str) -> Option<String> {
        self.said(name, &node_bring::begin_script(THERE_DIR, run, sha384), BRING_TIMEOUT)
    }

    fn answer(&self, name: &str) -> Option<String> {
        self.said(name, &node_bring::answer_script(THERE_DIR), SCRIPT_TIMEOUT)
    }

    fn back(&self, name: &str) -> Result<(), String> {
        self.run_ok(name, &format!("{}\n", node_bring::back_script(THERE_DIR)), "going back").map(|_| ())
    }

    fn unproven(&self, name: &str) -> bool {
        self.run_ok(name, &format!("{}\n", update::unproven_script()), "looking for an unfinished install").is_ok()
    }

    fn proven(&self, name: &str) {
        let _ = self.run_ok(name, &format!("{}\n", update::proven_script()), "ending the install");
    }

    fn restore(&self, name: &str) -> Result<(), String> {
        self.run_ok(name, &format!("{}\n", update::restore_script()), "putting the old program back").map(|_| ())
    }

    fn discard(&self, name: &str) {
        let _ = self.run_ok(name, &format!("rm -f {THERE_BIN}.new\n"), "deleting azci.new");
    }

    fn sent(&self, name: &str, sha384: &str) {
        let Ok(mut cache) = update::load_seen(self.store) else { return };
        if let Some(seen) = cache.get_mut(name) {
            seen.sent = update::digest_word(sha384);
            let _ = update::save_seen(self.store, &cache);
        }
    }

    fn smoke(&self, name: &str) -> Result<(), String> {
        let out = self.run_ok(name, &crate::node::smoke_script(), "the smoke job failed")?;
        if !out.stdout.contains("hello from AzCI") {
            return Err(format!("the smoke job failed; its log:\n{}", out.stdout));
        }
        Ok(())
    }

    fn store_check(&self, name: &str) -> Result<(), String> {
        let target = self.target_for(name)?;
        let out = self.ssh.run(&target, &format!("{THERE_BIN}.new __store-check\n"), SCRIPT_TIMEOUT).map_err(|words| describe_ssh(&words))?;
        if out.code == 0 {
            return Ok(());
        }
        let said = out.stdout.trim().to_string();
        if said.is_empty() {
            Err(out.stderr.trim().chars().take(400).collect())
        } else {
            Err(said)
        }
    }
}

fn os_arch_of_target(target: &str) -> (&'static str, &'static str) {
    let os = if target.contains("linux") {
        "linux"
    } else if target.contains("apple-darwin") {
        "macos"
    } else if target.contains("windows") {
        "windows"
    } else {
        ""
    };
    let arch = if target.starts_with("x86_64-") {
        "x86_64"
    } else if target.starts_with("aarch64-") {
        "aarch64"
    } else {
        ""
    };
    (os, arch)
}

/// The mesh folder of this machine and the keyring of its keys; in a build without the mesh a folder only.
#[cfg(feature = "mesh")]
pub type MeshHome = crate::mesh::net::util::Home;
#[cfg(not(feature = "mesh"))]
pub type MeshHome = Path;

/// Whether a person said to leave this machine alone (`azci node ignore-version`): for the build it has, until a release comes out that is
/// newer than the azci the person said it with.
fn ignored(entry: Option<&update::Ignore>, have: &str, release: &str, now: u64) -> bool {
    let told = entry.map(|e| e.reference_seen.as_str()).filter(|told| !update::newer(release, told)).unwrap_or(release);
    update::is_ignored(entry, have, told, now)
}

/// Lists SSH nodes (with `seen.tsv`/`ignored.tsv`) and, when feature `mesh` is enabled, mesh members via `cli::view_at`.
/// Never creates folders, keys, or endpoints when empty.
///
/// `home` has the keyring of the caller. A keyring that is not open yet leaves the other members offline with the reason. Whether an update
/// is there is said against the program that an update would send ([`program_source::state_of`]); `beside` and `release_key` are the ones
/// of the update.
pub fn list_machines(store_root: &Path, beside: Option<&Path>, release_key: Option<&str>, home: &MeshHome) -> MachineList {
    let store = Store { root: store_root.to_path_buf() };
    let seen = update::load_seen(&store).unwrap_or_default();
    let ignores = update::load_ignores(&store).unwrap_or_default();
    let now = clock::now_ms();
    let release = program_source::release_of(release_key).ok();
    let newest = release.as_ref().and_then(|keys| program_source::kept(store_root, keys, now / 1000));
    let mut machines = Vec::new();
    for entry in verbs::list_ssh(&store) {
        match entry.node {
            Some(node) => {
                let login = if node.port == 22 { node.login.clone() } else { format!("{}:{}", node.login, node.port) };
                let (os, arch, version, update_state) = match seen.get(&entry.name) {
                    Some(record) => {
                        let (os, arch) = os_arch_of_target(&record.reported.target);
                        let version = (!record.reported.azci.is_empty()).then(|| record.reported.azci.clone());
                        let update_state = match program_source::state_of(record, os, arch, store_root, beside, release.as_ref(), newest.as_ref()) {
                            MachineUpdate::Available(version) if ignored(ignores.get(&entry.name), &record.reported.azci, &version, now) => MachineUpdate::Current,
                            other => other,
                        };
                        (os.to_string(), arch.to_string(), version, update_state)
                    }
                    None => (String::new(), String::new(), None, MachineUpdate::Unknown),
                };
                machines.push(MachineEntry {
                    kind: MachineKind::Ssh,
                    id: entry.name.clone(),
                    name: entry.name,
                    login,
                    os,
                    arch,
                    version,
                    update: update_state,
                    online: None,
                    jobs: None,
                    why: entry.why,
                    this_machine: false,
                });
            }
            None => machines.push(MachineEntry {
                kind: MachineKind::Ssh,
                id: entry.name.clone(),
                name: entry.name,
                login: String::new(),
                os: String::new(),
                arch: String::new(),
                version: None,
                update: MachineUpdate::Unknown,
                online: Some(false),
                jobs: None,
                why: entry.why,
                this_machine: false,
            }),
        }
    }
    #[cfg(feature = "mesh")]
    let mesh_error = {
        match crate::mesh::net::cli::view_at(&store, home) {
            Ok(Some(view)) => {
                let states = crate::mesh::net::release::states(&view.machines);
                for (m, st) in view.machines.iter().zip(states.iter()) {
                    let word = |v: &serde_json::Value, key: &str| v.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
                    let this_machine = m.get("this_machine").and_then(serde_json::Value::as_bool) == Some(true);
                    let online = m.get("online").and_then(serde_json::Value::as_bool).unwrap_or(false);
                    let jobs = if online {
                        m.get("jobs").and_then(serde_json::Value::as_u64).and_then(|n| u32::try_from(n).ok())
                    } else {
                        None
                    };
                    let update_state = match st.get("state").and_then(serde_json::Value::as_str) {
                        Some("current") => MachineUpdate::Current,
                        Some("behind") => MachineUpdate::Available(word(st, "latest")),
                        _ => MachineUpdate::Unknown,
                    };
                    machines.push(MachineEntry {
                        kind: MachineKind::Mesh,
                        id: word(m, "id"),
                        name: word(m, "name"),
                        login: if this_machine { "this machine".to_string() } else { "mesh".to_string() },
                        os: word(m, "os"),
                        arch: word(m, "arch"),
                        version: m.get("azci").and_then(serde_json::Value::as_str).map(str::to_string),
                        update: update_state,
                        online: Some(online),
                        jobs,
                        why: m.get("why").and_then(serde_json::Value::as_str).map(str::to_string),
                        this_machine,
                    });
                }
                None
            }
            Ok(None) => None,
            Err(why) => Some(why),
        }
    };
    #[cfg(not(feature = "mesh"))]
    let mesh_error = {
        let _ = home;
        None
    };
    MachineList { machines, mesh_error }
}

/// Removes an SSH node or a mesh member by name; a member also by its id ([`MachineEntry::id`]).
///
/// - SSH-only: deletes `<store_root>/nodes/<name>` and `<store_root>/node-status/<name>`.
/// - Mesh-only: removes through `mesh::net::network::remove_member`.
/// - Both SSH and mesh: removes the one of `kind`; without a kind returns [`RemoveError::Ambiguous`].
/// - Founder / missing owner key: returns [`RemoveError::Refused`].
/// - Missing or invalid name: returns [`RemoveError::NotFound`].
pub fn remove_machine(store_root: &Path, home: &MeshHome, name: &str, kind: Option<MachineKind>) -> Result<RemoveOutcome, RemoveError> {
    if !node::valid_name(name) {
        return Err(RemoveError::NotFound(format!("there is no machine {name:?} here, see `azci list`")));
    }
    let store = Store { root: store_root.to_path_buf() };
    let is_ssh = node::names(&store).iter().any(|n| n == name);
    #[cfg(feature = "mesh")]
    let is_mesh = crate::mesh::net::cli::is_member_at(home, name);
    #[cfg(not(feature = "mesh"))]
    let is_mesh = {
        let _ = home;
        false
    };
    match (is_ssh && kind != Some(MachineKind::Mesh), is_mesh && kind != Some(MachineKind::Ssh)) {
        (true, true) => Err(RemoveError::Ambiguous(format!(
            "{name:?} is a machine installed over ssh and a member of the mesh: say --ssh or --mesh"
        ))),
        (false, false) => Err(RemoveError::NotFound(format!("there is no machine {name:?} here, see `azci list`"))),
        (true, false) => verbs::forget_ssh_quiet(&store, name)
            .map(|()| RemoveOutcome::Ssh { name: name.to_string() })
            .map_err(RemoveError::Failed),
        (false, true) => {
            #[cfg(feature = "mesh")]
            {
                match crate::mesh::net::network::remove_member(&store, home, name) {
                    Ok(removed) => match removed.in_file.trouble() {
                        Some(why) => Err(RemoveError::Failed(format!("{} is taken out, and the new list is not safe on the disk: {why}", removed.name))),
                        None => Ok(RemoveOutcome::Mesh { not_yet_at: removed.handed_to.not_yet_at(), name: removed.name, epoch: removed.epoch }),
                    },
                    Err(why) if why.contains("owner key") => Err(RemoveError::Refused(why)),
                    Err(why) if why.starts_with("no member ") => Err(RemoveError::NotFound(why)),
                    Err(why) => Err(RemoveError::Failed(why)),
                }
            }
            #[cfg(not(feature = "mesh"))]
            Err(RemoveError::NotFound(format!("there is no machine {name:?} here, see `azci list`")))
        }
    }
}

#[cfg(test)]
#[path = "install_test.rs"]
mod tests;
