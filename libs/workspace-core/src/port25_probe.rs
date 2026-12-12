//! Can this server send mail? Many server companies keep outgoing port 25 closed on a new server.
//! The server can receive mail (that is port 25 coming in) and still cannot send any (that is
//! port 25 going out). This module is the probe and the state around it. It makes no screen and
//! knows no provider: the provider rows and the ticket text are `vm::unblock`, and the screens of
//! the Email section read this module.
//!
//! The probe runs on the server: it opens a TCP connection to port 25 of a few public mail hosts
//! and reads the greeting line. It sends no mail, no command and no name, so it cannot be mistaken
//! for a mail run. [`port25_script`] is the script, [`parse_port25`] reads its answer and
//! [`Port25::verdict`] says what it means.
//!
//! - A greeting (a `220`, but any three-digit code counts: the host spoke) means the way is open.
//! - A refused connection, a connection that is never answered, and one that is open but never
//!   greeted mean the way is shut. A mail server always greets, so a connection that stays silent is
//!   a box on the way that accepts and drops.
//! - A name that does not resolve is no answer about port 25. With fewer than two hosts that
//!   answered, the verdict is "unclear", never "shut".
//!
//! After the user has filed the ticket ("I filed it") the probe is run again every
//! [`REPROBE_SECONDS`], for [`GIVE_UP_SECONDS`] at most, and stops when the way is open
//! ([`Port25State::due`]). The state is a small file with a version, and a file of another version
//! or a damaged file is not trusted: the state starts again.
//!
//! Where it may differ from the real network: the four hosts are the mail exchangers of the big
//! mailbox providers as remembered (unverified on 2026-12-09, [`HOSTS`]). A host that changes its
//! name only costs one answer: the verdict needs two.

use serde::{Deserialize, Serialize};

use crate::{limits::Limits, stalwart_plan::values, words::Words};

/// The public mail hosts the probe calls. Remembered, not read on a page.
pub const HOSTS: [&str; 4] = ["gmail-smtp-in.l.google.com", "outlook-com.olc.protection.outlook.com", "mx01.mail.icloud.com", "mta5.am0.yahoodns.net"];
/// The port that is looked at.
pub const SMTP_PORT: u16 = 25;
/// Seconds one host may take in all: the connect and the greeting.
pub const HOST_SECONDS: u32 = 10;
/// Seconds the greeting may take once connected. A mail server greets at once; some wait a few seconds on purpose.
pub const GREETING_SECONDS: u32 = 6;
/// After "I filed it" the probe is run again this often (four hours).
pub const REPROBE_SECONDS: i64 = 4 * 3600;
/// After this long the probe stops by itself (30 days) and the page says so.
pub const GIVE_UP_SECONDS: i64 = 30 * 24 * 3600;
/// The version of the state file.
pub const STATE_VERSION: u32 = 1;
/// The most hosts a script asks.
pub const MAX_HOSTS: usize = 8;

/// What one host did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostResult {
    /// It greeted with a three-digit code.
    Greeted(u16),
    /// The connection was refused.
    Refused,
    /// No answer within the time.
    Timeout,
    /// The connection opened and nothing was said.
    Silent,
    /// The name does not resolve here.
    NoName,
    /// Anything else (the script failed).
    Error,
}

/// The answers of the hosts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Port25 {
    pub hosts: Vec<(String, HostResult)>,
}

/// What the answers mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Port25Verdict {
    /// Outgoing mail can leave: at least one host greeted.
    Open,
    /// Outgoing port 25 is shut: at least two hosts answered and none greeted.
    Shut,
    /// Not enough answers to say.
    Unclear,
}

/// The script. It prints `AZ-P25=<host>=<result>` for each host, and holds no secret and no
/// mail. `hosts` that are not host names (a space, a quote, a character the shell would read) are
/// left out; with none left there is no script.
#[must_use]
pub fn port25_script(hosts: &[&str], port: u16) -> Option<String> {
    port25_script_timed(hosts, port, HOST_SECONDS, GREETING_SECONDS)
}

/// The same with the times of the tests: `host_seconds` in all per host, `greeting_seconds` for the greeting.
#[must_use]
pub fn port25_script_timed(hosts: &[&str], port: u16, host_seconds: u32, greeting_seconds: u32) -> Option<String> {
    let hosts: Vec<&str> = hosts.iter().copied().filter(|h| fit(h)).take(MAX_HOSTS).collect();
    if hosts.is_empty() {
        return None;
    }
    let mut text = format!(
        "try() {{\n  host=$1\n  if ! getent hosts \"$host\" >/dev/null 2>&1; then echo \"AZ-P25=$host=noname\"; return; fi\n  out=$(timeout {host_seconds} bash -c 'exec 3<>/dev/tcp/\"$0\"/{port} || exit 3; IFS= read -r -t {greeting_seconds} line <&3 || exit 4; printf \"%s\" \"${{line:0:3}}\"' \"$host\" 2>/dev/null)\n  case $? in\n    0) echo \"AZ-P25=$host=greeted:$out\" ;;\n    124) echo \"AZ-P25=$host=timeout\" ;;\n    3) echo \"AZ-P25=$host=refused\" ;;\n    4) echo \"AZ-P25=$host=silent\" ;;\n    *) echo \"AZ-P25=$host=error\" ;;\n  esac\n}}\n"
    );
    for host in hosts {
        text.push_str(&format!("try '{host}'\n"));
    }
    Some(text)
}

/// A host name or an address the script may hold between quotes.
fn fit(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':')
}

/// Reads the answer of [`port25_script`]. Lines that are not understood are left out.
#[must_use]
pub fn parse_port25(stdout: &str, limits: &Limits) -> Port25 {
    let hosts = values(stdout, "AZ-P25", limits.host_chars + 40)
        .into_iter()
        .take(MAX_HOSTS)
        .filter_map(|line| {
            let (host, result) = line.split_once('=')?;
            let result = match result.trim() {
                "refused" => HostResult::Refused,
                "timeout" => HostResult::Timeout,
                "silent" => HostResult::Silent,
                "noname" => HostResult::NoName,
                other => match other.strip_prefix("greeted:") {
                    Some(code) => code.trim().parse::<u16>().ok().filter(|c| (100..=599).contains(c)).map_or(HostResult::Error, HostResult::Greeted),
                    None => HostResult::Error,
                },
            };
            fit(host).then(|| (host.to_string(), result))
        })
        .collect();
    Port25 { hosts }
}

impl Port25 {
    /// What the answers mean.
    #[must_use]
    pub fn verdict(&self) -> Port25Verdict {
        if self.hosts.iter().any(|(_, r)| matches!(r, HostResult::Greeted(_))) {
            return Port25Verdict::Open;
        }
        let shut = self.hosts.iter().filter(|(_, r)| matches!(r, HostResult::Refused | HostResult::Timeout | HostResult::Silent)).count();
        if shut >= 2 {
            Port25Verdict::Shut
        } else {
            Port25Verdict::Unclear
        }
    }

    /// The words of the verdict: calm, and the same whatever the provider.
    #[must_use]
    pub fn words(&self) -> Words {
        match self.verdict() {
            Port25Verdict::Open => Words::new("azworkspace-port25-open"),
            Port25Verdict::Shut => Words::new("azworkspace-port25-shut"),
            Port25Verdict::Unclear => Words::new("azworkspace-port25-unclear"),
        }
    }
}

/// What the app remembers between runs: the last verdict, and when the user filed the ticket.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Port25State {
    pub fmt_ver: u32,
    /// Seconds since 1970 of the last probe, and what it said.
    pub last: Option<(i64, Port25Verdict)>,
    /// Seconds since 1970 of the press on "I filed it".
    pub filed_at: Option<i64>,
}

impl Port25State {
    /// A state with nothing in it.
    #[must_use]
    pub fn new() -> Port25State {
        Port25State { fmt_ver: STATE_VERSION, last: None, filed_at: None }
    }

    /// The user says the ticket is filed, at `now`.
    pub fn filed(&mut self, now: i64) {
        self.filed_at = Some(now);
    }

    /// A probe ran at `now` and said `verdict`.
    pub fn recorded(&mut self, now: i64, verdict: Port25Verdict) {
        // a probe that could not tell does not replace one that could
        if verdict == Port25Verdict::Unclear && self.last.is_some_and(|(_, v)| v != Port25Verdict::Unclear) {
            return;
        }
        self.last = Some((now, verdict));
    }

    /// Whether the way was seen open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.last.is_some_and(|(_, v)| v == Port25Verdict::Open)
    }

    /// Whether the probe has given up: the ticket was filed [`GIVE_UP_SECONDS`] ago and nothing opened.
    #[must_use]
    pub fn gave_up(&self, now: i64) -> bool {
        !self.is_open() && self.filed_at.is_some_and(|at| now.saturating_sub(at) >= GIVE_UP_SECONDS)
    }

    /// Whether the probe is run now by itself: the ticket is filed, the way is not open, the last
    /// probe is older than [`REPROBE_SECONDS`] (or none was made after filing), and the probe has not given up.
    #[must_use]
    pub fn due(&self, now: i64) -> bool {
        let Some(filed) = self.filed_at else { return false };
        if self.is_open() || self.gave_up(now) {
            return false;
        }
        match self.last {
            Some((at, _)) if at >= filed => now.saturating_sub(at) >= REPROBE_SECONDS,
            _ => true,
        }
    }

    /// The state as text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The state in `text`; a state of another version or text that is not one gives a new one.
    #[must_use]
    pub fn from_json(text: &str) -> Port25State {
        match serde_json::from_str::<Port25State>(text) {
            Ok(state) if state.fmt_ver == STATE_VERSION => state,
            _ => Port25State::new(),
        }
    }
}

#[cfg(test)]
#[path = "port25_probe_test.rs"]
mod port25_probe_test;
