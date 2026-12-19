//! What AzWorkspace's agent does with a sign request: sign at once, ask the person, or refuse.
//! It decides by the key's policy (kept in the workspace file: no secret), the destination the
//! agent could check (`session-bind`), and what the person allowed a short while ago. Every
//! decision goes into the signature log, a file of JSON lines beside the workspace, capped and
//! rotated once.
//!
//! The time is a value handed in (seconds since 1970): nothing here reads a clock.

use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::ssh_agent_proto::Destination;

/// When the person is asked before a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Confirm {
    /// Every signature.
    #[default]
    Always,
    /// Once, then for this many minutes for the same destination.
    ForMinutes(u32),
    /// Never for the listed hosts (the key's `hosts`); everything else is still asked.
    NeverForHosts,
}

/// The rules of one key in the agent. Not secret: kept in the workspace file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KeyPolicy {
    #[serde(default)]
    pub confirm: Confirm,
    /// The host keys (`SHA256:` fingerprints) this key may sign in to. Empty: any host, after a
    /// question. A sign-in to a checked host outside the list is refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Signatures for the listed hosts need nobody to press: a program may use the key alone.
    #[serde(default)]
    pub automation: bool,
    /// Signatures without a checked destination need nobody to press either. Off by default and
    /// shown in red: an old client or any program can then use the key for anything.
    #[serde(default)]
    pub automation_any_destination: bool,
    /// How long a question waits, in seconds. 0 is the default, [`ASK_SECONDS`]; see
    /// [`KeyPolicy::wait_seconds`] for the bounds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ask_seconds: u32,
    /// What a question nobody answers in time becomes. A no by default.
    #[serde(default)]
    pub unanswered: Unanswered,
    /// What the agent started at login does with this key.
    #[serde(default)]
    pub at_login: AtLogin,
}

/// The wait of a question when the policy names none.
pub const ASK_SECONDS: u32 = 60;
/// The shortest and the longest wait a policy may name.
pub const ASK_SECONDS_MIN: u32 = 10;
pub const ASK_SECONDS_MAX: u32 = 600;

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl KeyPolicy {
    /// The wait of a question in seconds: [`ASK_SECONDS`] for 0, else capped to
    /// [`ASK_SECONDS_MIN`]..=[`ASK_SECONDS_MAX`].
    #[must_use]
    pub fn wait_seconds(&self) -> u32 {
        if self.ask_seconds == 0 { ASK_SECONDS } else { self.ask_seconds.clamp(ASK_SECONDS_MIN, ASK_SECONDS_MAX) }
    }

    /// The answer of a question nobody answered.
    #[must_use]
    pub fn unanswered_answer(&self) -> Answer {
        match self.unanswered {
            Unanswered::Deny => Answer::Deny,
            Unanswered::AllowOnce => Answer::AllowOnce,
        }
    }

    /// Whether the agent started at login holds this key.
    #[must_use]
    pub fn held_at_login(&self) -> bool {
        match self.at_login {
            AtLogin::Automation => self.automation || self.automation_any_destination,
            AtLogin::Off => false,
            AtLogin::AskInWindow => true,
        }
    }
}

/// What a question nobody answers in time becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Unanswered {
    /// The request is refused.
    #[default]
    Deny,
    /// The request is signed once. Shown in red: a program then only has to wait.
    AllowOnce,
}

/// What the agent started at login (no window) does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AtLogin {
    /// Held only when a program may use it alone; what needs a question is refused.
    #[default]
    Automation,
    /// Not held: the key works only while the window's agent runs.
    Off,
    /// Held; a question is refused and AzWorkspace opens, so the person can start its agent and
    /// try again.
    AskInWindow,
}

/// What the agent does with one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Allow,
    Ask,
    Deny,
}

/// The person's answer to a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    AllowOnce,
    AllowForMinutes(u32),
    Deny,
}

/// The key of a destination for grants and the log: the host key's fingerprint, `file:<ns>`, or
/// `unknown`.
#[must_use]
pub fn destination_key(dest: &Destination) -> String {
    match dest {
        Destination::Host { host_key, .. } => crate::ssh_keys::fingerprint(host_key),
        Destination::File { namespace } => format!("file:{namespace}"),
        Destination::Unknown => "unknown".to_string(),
    }
}

/// What the person allowed for a while: a key and a destination until a time.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Grant {
    key: String,
    dest: String,
    until: u64,
}

/// Grants kept at most; the oldest goes first.
pub const MAX_GRANTS: usize = 256;
/// The longest time a grant may last, whatever was asked for: one day.
pub const MAX_GRANT_MINUTES: u32 = 24 * 60;

/// The grants of one running agent (in memory only: a restart asks again).
#[derive(Clone, Debug, Default)]
pub struct Grants {
    grants: Vec<Grant>,
}

impl Grants {
    /// Keeps a grant of `minutes` for `key` (a key fingerprint) and `dest` from `now`.
    pub fn grant(&mut self, key: &str, dest: &str, minutes: u32, now: u64) {
        self.grants.retain(|g| g.until > now && !(g.key == key && g.dest == dest));
        if self.grants.len() >= MAX_GRANTS {
            self.grants.remove(0);
        }
        let until = now.saturating_add(u64::from(minutes.min(MAX_GRANT_MINUTES)) * 60);
        self.grants.push(Grant { key: key.to_string(), dest: dest.to_string(), until });
    }

    /// Whether a grant for `key` and `dest` still holds at `now`.
    #[must_use]
    pub fn holds(&self, key: &str, dest: &str, now: u64) -> bool {
        self.grants.iter().any(|g| g.key == key && g.dest == dest && g.until > now)
    }

    /// Forgets every grant (the agent was locked).
    pub fn clear(&mut self) {
        self.grants.clear();
    }
}

/// Decides a sign request with `key` (its fingerprint) to `dest`.
///
/// - A checked host outside the key's `hosts` (when it has some) is refused.
/// - A forwarded session is always asked about.
/// - A listed host with `automation`, or `NeverForHosts`, is signed for at once.
/// - No checked destination is asked about, unless the key allows any destination.
/// - A grant still running signs at once; everything else is asked.
#[must_use]
pub fn decide(policy: &KeyPolicy, key: &str, dest: &Destination, grants: &Grants, now: u64) -> Verdict {
    let dest_key = destination_key(dest);
    let listed = policy.hosts.iter().any(|h| *h == dest_key);
    match dest {
        Destination::Host { forwarded, .. } => {
            if !policy.hosts.is_empty() && !listed {
                return Verdict::Deny;
            }
            if *forwarded {
                return Verdict::Ask;
            }
            if listed && (policy.automation || policy.confirm == Confirm::NeverForHosts) {
                return Verdict::Allow;
            }
        }
        Destination::Unknown => {
            if policy.automation_any_destination {
                return Verdict::Allow;
            }
            return Verdict::Ask;
        }
        Destination::File { .. } => {}
    }
    if grants.holds(key, &dest_key, now) {
        return Verdict::Allow;
    }
    Verdict::Ask
}

/// The program that asked, as far as the system tells.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Peer {
    pub pid: Option<u32>,
    /// The program file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub program: String,
    /// The names of the parent programs, the nearest first (`zsh`, `Terminal`), at most 8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
}

/// Parents kept at most.
pub const MAX_PARENTS: usize = 8;

/// One line of the signature log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    /// Seconds since 1970.
    pub time: u64,
    /// The key's fingerprint.
    pub key: String,
    /// The destination's key ([`destination_key`]).
    pub dest: String,
    /// The user of a sign-in, or the namespace of a file signature.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub peer: Peer,
    pub verdict: Verdict,
    /// Whether the person was asked (and so the verdict is the person's).
    #[serde(default)]
    pub asked: bool,
}

/// The signature log: its file and the size at which it rotates (to `<file>.1`, once).
#[derive(Clone, Debug)]
pub struct SignLog {
    pub path: PathBuf,
    pub cap: u64,
}

/// The default cap of the log: 5 MiB.
pub const LOG_CAP: u64 = 5 * 1024 * 1024;

impl SignLog {
    #[must_use]
    pub fn new(path: PathBuf) -> SignLog {
        SignLog { path, cap: LOG_CAP }
    }

    fn rotated(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".1");
        PathBuf::from(name)
    }

    /// Appends a line; when the file would pass the cap it becomes `<file>.1` first (an older
    /// `.1` is replaced).
    ///
    /// # Errors
    ///
    /// The error of the file system.
    pub fn append(&self, line: &LogLine) -> std::io::Result<()> {
        let mut text = serde_json::to_string(line).map_err(std::io::Error::other)?;
        text.push('\n');
        let size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if size > 0 && size + text.len() as u64 > self.cap {
            std::fs::rename(&self.path, self.rotated())?;
        }
        let mut file = open_append(&self.path)?;
        file.write_all(text.as_bytes())
    }

    /// The newest lines, at most `max`, newest first; lines that do not read are skipped. Reads
    /// the current file only.
    #[must_use]
    pub fn newest(&self, max: usize) -> Vec<LogLine> {
        let Ok(text) = read_capped(&self.path, self.cap) else { return Vec::new() };
        text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(max).collect()
    }
}

fn open_append(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn read_capped(path: &Path, cap: u64) -> std::io::Result<String> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(64 * 1024)).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
#[path = "ssh_agent_policy_test.rs"]
mod ssh_agent_policy_test;
