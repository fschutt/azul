//! The machines of the azci mesh, the requests to join it, and when a request is worth a desktop notification.
//!
//! The mesh is the network of the runners ([`crate::networks::NetworkKind::Runners`]). What the window shows of it is read from the
//! program, not saved: [`MeshBackend`] lists the machines with their update state, lists the requests of machines that want to
//! join (each with a code and a fingerprint that the person compares with what the other machine shows), accepts, refuses or passes on one,
//! looks for machines on the local network, and updates or removes a machine. [`crate::mesh_fake`] is the stand-in of the tests
//! and the sample run. Putting the program on a server over ssh is [`crate::installs`], the same as for azproxy.
//!
//! Everything a machine that asks to join tells about itself is **untrusted text**: its name, its address, its code. The window shows
//! it only through [`clean_text`], which takes out control characters and the characters that turn text around, and cuts it.
//!
//! A request is worth a notification once: [`notify_due`] says which requests have none yet, never one that ended or was
//! answered, never the same request twice, and none when the person turned notifications off. The window only posts. The text of a
//! notification holds the name of the machine and nothing else: the person opens the request and compares the code and the
//! fingerprint there; no notification can accept or refuse.

use std::{collections::BTreeSet, fmt};

use crate::{
    cli_line::Line,
    limits::Limits,
    runner_rules::{Rules, RunnerList},
    words::Words,
};

/// The longest name of a machine the window shows, in characters: the length azci gives names (`azlin_mesh_requests::MACHINE_NAME_MAX`).
/// A machine that got a longer one before is shown cut; it is still reached, because every call names its [`Machine::id`].
pub const NAME_CHARS: usize = 48;

/// The longest code or fingerprint the window shows, in characters.
pub const CODE_CHARS: usize = 32;

/// How a machine does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineState {
    /// Answers and has no job.
    Idle,
    /// Answers and runs this many jobs.
    Running(u32),
    /// Did not answer for this many minutes.
    Silent(u32),
    /// A machine added over SSH that nobody asked lately ([`MeshBackend::ask_machines`]), so nothing is known.
    Unasked,
    /// Nobody confirmed its host key here yet, so it cannot be asked ([`MeshBackend::trust`]).
    Unconfirmed,
    /// It was asked and gave no answer that counts: why.
    Refused(Words),
}

/// How this computer reaches a machine. One machine can be in the list both ways, under one name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachineKind {
    /// Added over SSH.
    Ssh,
    /// A member of the mesh.
    Member,
}

/// Whether a machine runs the newest program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Current,
    /// A newer version is there (its text).
    Available(String),
    /// Another build than the newest release (its version), which is not known to be newer.
    Other(String),
    Updating,
    Failed,
    Unknown,
}

/// One machine of the mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub kind: MachineKind,
    /// What an update and a removal name. Never shown; two machines whose names look the same have two of them.
    pub id: String,
    /// The name, to be read.
    pub name: String,
    /// Where it is: `user@host`, or what the program says (`this network`).
    pub login: String,
    pub os: String,
    pub arch: String,
    /// The version the program said.
    pub version: Option<String>,
    pub update: UpdateState,
    pub state: MachineState,
}

impl Machine {
    /// The whole name: the one shown is cut when it is very long, and two machines may look the same then.
    #[must_use]
    pub fn whole_name(&self) -> &str {
        match self.kind {
            MachineKind::Ssh => &self.id,
            MachineKind::Member => &self.name,
        }
    }
}

/// What a look at the machines found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Machines {
    pub list: Vec<Machine>,
    /// Which machines are not in the list, and why. The others are shown all the same.
    pub missing: Option<Words>,
    /// Why the relay that this computer names is not used; `None` when it names none or reaches it.
    pub relay: Option<Words>,
}

/// Which machines know that a machine was taken out.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removed {
    /// Every machine that has to.
    Everywhere,
    /// It is out, and these still have the old list: they take the new one when they answer again.
    NotYetAt(Vec<String>),
}

/// A machine that wants to join, as the program says it. Untrusted: see [`clean_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequest {
    /// What accept and refuse name.
    pub id: String,
    pub name: String,
    /// The code the other machine shows, to be compared.
    pub code: String,
    /// The fingerprint of its key, to be compared.
    pub fingerprint: String,
    /// Where it asked from.
    pub from: String,
    /// Its system and its processor, as it says them.
    pub os: String,
    pub arch: String,
    /// This computer may accept it: it is the founder's. When not, the request can be passed on to the founder
    /// (`azci node ask`) and refused here, nothing more.
    pub can_accept: bool,
    /// The request was passed on to the founder, who answers it.
    pub asked: bool,
    /// When it asked (seconds since 1970; 0: an azci that does not say it), and when the request ends.
    pub asked_at: u64,
    pub expires_at: u64,
}

impl JoinRequest {
    /// This request with the text of the machine made safe to show.
    #[must_use]
    pub fn cleaned(&self) -> JoinRequest {
        JoinRequest {
            id: self.id.clone(),
            name: clean_text(&self.name, NAME_CHARS),
            code: clean_code(&self.code),
            fingerprint: clean_code(&self.fingerprint),
            from: clean_text(&self.from, NAME_CHARS),
            os: clean_text(&self.os, NAME_CHARS),
            arch: clean_text(&self.arch, NAME_CHARS),
            can_accept: self.can_accept,
            asked: self.asked,
            asked_at: self.asked_at,
            expires_at: self.expires_at,
        }
    }

    /// Whether the request still counts at `now`.
    #[must_use]
    pub fn open_at(&self, now: u64) -> bool {
        self.expires_at > now
    }

    /// `azci accept NAME`: what a terminal types to accept it, after both screens were compared. `NAME` is the handle of the request
    /// that `azci requests` lists.
    #[must_use]
    pub fn accept_command(&self) -> String {
        Line::new("azci").word("accept").arg(&self.id).finish()
    }

    /// `azci refuse NAME`.
    #[must_use]
    pub fn refuse_command(&self) -> String {
        Line::new("azci").word("refuse").arg(&self.id).finish()
    }

    /// `azci node ask NAME`: passes the request on to the founder (the one verb of the four that has no top-level word yet).
    #[must_use]
    pub fn ask_command(&self) -> String {
        Line::new("azci").word("node").word("ask").arg(&self.id).finish()
    }
}

/// `azci requests`: what a terminal types to list the requests to join.
#[must_use]
pub fn requests_command() -> String {
    Line::new("azci").word("requests").finish()
}

/// A machine of the local network that says it can be added over SSH. What it says is untrusted: see [`clean_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub address: String,
    /// The program that answered, with its version.
    pub program: String,
    /// The port of its ssh.
    pub ssh_port: u16,
}

/// Why a call to the mesh did not work. The words say what happened; a text the program gave is kept for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshError {
    /// The program did not answer.
    Unreachable,
    /// The request is gone: it ended, or somebody answered it.
    Gone,
    /// The code is not the one of the request.
    CodeDiffers,
    /// Nobody confirmed the host key of the machine yet. The person compares the fingerprint; nothing was sent.
    HostKey { host: String, fingerprint: String },
    /// The program refused, for a reason that has its own words.
    Refused(Words),
    /// The update did not hold, and the old version runs again.
    WentBack(Words),
    /// The update ended, and a person has to look at the machine.
    NeedsLook(Words),
    /// This build has no real mesh for the call (the stand-in says so for what is not built).
    NotBuilt(&'static str),
    /// Anything else; the text is for the log.
    Failed(String),
}

impl MeshError {
    /// The words for the person.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            MeshError::Unreachable => Words::new("azworkspace-mesh-unreachable"),
            MeshError::Gone => Words::new("azworkspace-mesh-gone"),
            MeshError::CodeDiffers => Words::new("azworkspace-mesh-code-differs"),
            MeshError::HostKey { host, .. } => Words::new("azworkspace-mesh-host-key-new").arg("host", clean_text(host, NAME_CHARS)),
            MeshError::Refused(words) | MeshError::WentBack(words) | MeshError::NeedsLook(words) => words.clone(),
            MeshError::NotBuilt(what) => Words::new("azworkspace-mesh-not-built").arg("what", what),
            MeshError::Failed(_) => Words::new("azworkspace-mesh-failed"),
        }
    }
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MeshError::Failed(text) => write!(f, "mesh failed: {text}"),
            other => write!(f, "{}", other.words()),
        }
    }
}

/// What the window asks of the mesh. One handle is made at the start and shared.
pub trait MeshBackend: Send + Sync {
    /// Whether this is the stand-in: nothing here reaches a machine, and the window says so.
    fn is_sample(&self) -> bool;

    /// The machines of the mesh.
    ///
    /// # Errors
    ///
    /// [`MeshError::Unreachable`] when the program does not answer.
    fn machines(&self) -> Result<Machines, MeshError>;

    /// The same after each machine that was added over SSH was asked whether it answers and what it runs. A person asked for it.
    ///
    /// # Errors
    ///
    /// As [`MeshBackend::machines`].
    fn ask_machines(&self) -> Result<Machines, MeshError> {
        self.machines()
    }

    /// The requests to join that are open at `now` (seconds since 1970).
    ///
    /// # Errors
    ///
    /// [`MeshError::Unreachable`] when the program does not answer.
    fn requests(&self, now: u64) -> Result<Vec<JoinRequest>, MeshError>;

    /// Accepts a request. `code` is the code the person compared: a request whose code is another is not accepted.
    ///
    /// # Errors
    ///
    /// [`MeshError::Gone`] when the request ended or was answered; [`MeshError::CodeDiffers`].
    fn accept(&self, id: &str, code: &str) -> Result<(), MeshError>;

    /// Refuses a request. `code` is the one that was on the screen when the person decided.
    ///
    /// # Errors
    ///
    /// [`MeshError::Gone`] when the request ended or was answered; [`MeshError::CodeDiffers`] when another machine asks under the same name now.
    fn refuse(&self, id: &str, code: &str) -> Result<(), MeshError>;

    /// Passes a request on to the founder of the mesh, who accepts or refuses it. For a request this computer may not accept.
    /// `code` is the one that was on the screen when the person decided.
    ///
    /// # Errors
    ///
    /// [`MeshError::Gone`] when the request ended or was answered; [`MeshError::CodeDiffers`] when another machine asks under the same name now.
    fn ask(&self, id: &str, code: &str) -> Result<(), MeshError>;

    /// What each machine of the network may do and what it follows, asked now. `None`: this computer is in no network.
    ///
    /// # Errors
    ///
    /// [`MeshError::Refused`] when the settings on this computer cannot be read.
    fn rules(&self) -> Result<Option<RunnerList>, MeshError>;

    /// Signs the rules of the machine with this id and hands them out. `was`: the rules that the change was made from. What each machine
    /// follows afterwards.
    ///
    /// # Errors
    ///
    /// [`MeshError::Refused`] with words when this computer does not hold the key of the owner, there is no such machine, or its rules
    /// are not `was` any more.
    fn save_rules(&self, id: &str, was: &Rules, rules: &Rules) -> Result<RunnerList, MeshError>;

    /// Makes a member an agent, or an agent a member again. An agent sends runs and takes none.
    ///
    /// # Errors
    ///
    /// As [`MeshBackend::save_rules`].
    fn set_agent(&self, id: &str, on: bool) -> Result<RunnerList, MeshError>;

    /// Looks for machines on the local network for this many seconds.
    ///
    /// # Errors
    ///
    /// [`MeshError::NotBuilt`] when the program cannot.
    fn discover(&self, wait_seconds: u32) -> Result<Vec<Found>, MeshError>;

    /// Confirms the host key of the machine with this id. Without `host_key` the question comes back, with the fingerprint to compare.
    ///
    /// # Errors
    ///
    /// [`MeshError::HostKey`] when nobody confirmed it yet; [`MeshError::NotBuilt`] when the program has no such machines.
    fn trust(&self, _id: &str, _host_key: Option<&str>) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt("azci"))
    }

    /// Brings the machine with this id to the newest program. `host_key` is the fingerprint that the person confirmed for it, when there was a question.
    ///
    /// # Errors
    ///
    /// [`MeshError::HostKey`] when the host key was never confirmed; [`MeshError::Refused`] with words when the machine cannot.
    fn update(&self, id: &str, host_key: Option<&str>) -> Result<(), MeshError>;

    /// Takes the machine with this id out: the one of this kind, when two have it.
    ///
    /// # Errors
    ///
    /// [`MeshError::Refused`] with words when there is no such machine.
    fn remove(&self, id: &str, kind: MachineKind) -> Result<Removed, MeshError>;
}

/// `text` of an unknown machine made safe to show: control characters, new lines and the characters that turn text around are
/// taken out, runs of white space become one space, and the rest is cut to `max` characters (with `…` when it was cut).
#[must_use]
pub fn clean_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if c.is_control() || is_bidi(c) {
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if out.chars().count() > max {
        let kept: String = out.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", kept.trim_end())
    } else {
        out
    }
}

/// The characters that turn text around or hide it: the marks of direction, the isolates, the zero-width ones.
pub(crate) fn is_bidi(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}')
}

/// A code or a fingerprint to show: letters, digits, spaces and dashes only, cut to [`CODE_CHARS`].
#[must_use]
pub fn clean_code(text: &str) -> String {
    let kept: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ' || *c == '-').take(CODE_CHARS).collect();
    kept.trim().to_string()
}

/// The digits and letters of a code, without the spaces: what a person compares and what `azci accept` takes.
#[must_use]
pub fn code_digits(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// Whether two codes are the same code: spaces and dashes do not count, letters do not differ by case.
#[must_use]
pub fn same_code(a: &str, b: &str) -> bool {
    let (a, b) = (code_digits(a).to_ascii_lowercase(), code_digits(b).to_ascii_lowercase());
    !a.is_empty() && a == b
}

/// A list cut to `max`, with the words that say so when it was cut.
#[must_use]
pub fn capped<T>(mut list: Vec<T>, max: usize) -> (Vec<T>, Option<Words>) {
    if list.len() > max {
        list.truncate(max);
        (list, Some(Words::new("azworkspace-mesh-limit").arg("max", max)))
    } else {
        (list, None)
    }
}

/// The machines of the mesh as the screen lists them, at most [`Limits::machines`].
#[must_use]
pub fn machine_list(machines: Vec<Machine>, limits: &Limits) -> (Vec<Machine>, Option<Words>) {
    let (list, note) = capped(machines, limits.machines);
    (list.into_iter().map(|m| Machine { name: clean_text(&m.name, NAME_CHARS), login: clean_text(&m.login, NAME_CHARS), ..m }).collect(), note)
}

/// The requests the screen lists: only the ones open at `now`, the text made safe, at most [`Limits::join_requests`].
#[must_use]
pub fn request_list(requests: &[JoinRequest], now: u64, limits: &Limits) -> (Vec<JoinRequest>, Option<Words>) {
    capped(requests.iter().filter(|r| r.open_at(now)).map(JoinRequest::cleaned).collect(), limits.join_requests)
}

/// A request that is worth a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The id of the request: the id of the notification, so that a second post replaces the first.
    pub id: String,
    /// The name of the machine, made safe.
    pub name: String,
}

impl Notice {
    /// The title of the notification.
    #[must_use]
    pub fn title(&self) -> Words {
        Words::new("azworkspace-mesh-notify-title")
    }

    /// The text: the name of the machine, nothing else.
    #[must_use]
    pub fn body(&self) -> Words {
        Words::new("azworkspace-mesh-notify-body").arg("name", &self.name)
    }
}

/// Which requests are worth a notification now: the ones that are open at `now` and have none yet, in the order they came, at
/// most [`Limits::join_requests`]. None when `enabled` is off (the setting of the app). `notified` holds the ids that have one.
#[must_use]
pub fn notify_due(requests: &[JoinRequest], notified: &BTreeSet<String>, now: u64, enabled: bool, limits: &Limits) -> Vec<Notice> {
    if !enabled {
        return Vec::new();
    }
    let mut due: Vec<Notice> = Vec::new();
    for request in requests.iter().filter(|r| r.open_at(now) && !notified.contains(&r.id)) {
        if due.len() >= limits.join_requests {
            break;
        }
        if !due.iter().any(|n| n.id == request.id) {
            due.push(Notice { id: request.id.clone(), name: clean_text(&request.name, NAME_CHARS) });
        }
    }
    due
}

/// Forgets the ids of requests that are not in the list any more, so that the set does not grow.
pub fn prune_notified(notified: &mut BTreeSet<String>, requests: &[JoinRequest]) {
    notified.retain(|id| requests.iter().any(|r| r.id == *id));
}

#[cfg(test)]
#[path = "mesh_test.rs"]
mod mesh_test;
