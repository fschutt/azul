//! Why a machine does not take a job: one variant for each reason, from the machine that says it to the machine that asked and to the window.
//!
//! Between machines and programs a reason is a tagged value ([`Refusal::to_json`]); the sentence is made from it where a person reads it, and
//! nobody reads a sentence back. A tag that this azci does not know is [`Refusal::Unknown`]: a refusal all the same.

use std::fmt;

use serde_json::{json, Value};

use crate::{
    plan::{arch_name, arch_of},
    rights::{HEAVY_CORES, HEAVY_MEMORY_GB},
    textfmt::one_line,
    workflow::Arch,
};

/// The most characters of a command, a name or a detail in a reason.
const MOST_TEXT: usize = 200;

/// A kind of work that the settings of a machine allow or do not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Builds,
    Tests,
    Heavy,
    Compute,
}

impl Work {
    fn tag(self) -> &'static str {
        match self {
            Work::Builds => "builds",
            Work::Tests => "tests",
            Work::Heavy => "heavy",
            Work::Compute => "compute",
        }
    }

    fn of(tag: &str) -> Option<Work> {
        [Work::Builds, Work::Tests, Work::Heavy, Work::Compute].into_iter().find(|work| work.tag() == tag)
    }
}

impl fmt::Display for Work {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Work::Builds => "builds",
            Work::Tests => "tests",
            Work::Heavy => "heavy runs",
            Work::Compute => "confidential compute",
        })
    }
}

/// What a native job of another machine may not bring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brings {
    Secrets,
    Tools,
}

impl Brings {
    fn tag(self) -> &'static str {
        match self {
            Brings::Secrets => "secrets",
            Brings::Tools => "tools",
        }
    }

    fn of(tag: &str) -> Option<Brings> {
        [Brings::Secrets, Brings::Tools].into_iter().find(|what| what.tag() == tag)
    }
}

/// Why settings are not followed: offered ones were not taken, or the ones of this machine cannot be read any more.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Fault {
    /// The machine is in no network.
    NoNetwork,
    /// The machine has to have them from this number on, and they are not there.
    Gone { seen: u64 },
    /// They are older than the ones that this machine has seen.
    Older { version: u64, seen: u64 },
    /// They have the number of the ones that this machine holds and say something else.
    Twice { version: u64 },
    /// The owner of the network did not sign them.
    Signature(String),
    OtherNetwork,
    /// They say something that this azci does not know.
    Later(String),
    Damaged(String),
    /// The disk or the keyring gave an error.
    System(String),
    /// Another azci gave a reason that this one does not know.
    Unknown,
}

impl Fault {
    pub fn to_json(&self) -> Value {
        match self {
            Fault::NoNetwork => json!({"fault": "no-network"}),
            Fault::Gone { seen } => json!({"fault": "gone", "seen": seen}),
            Fault::Older { version, seen } => json!({"fault": "older", "version": version, "seen": seen}),
            Fault::Twice { version } => json!({"fault": "twice", "version": version}),
            Fault::Signature(why) => json!({"fault": "signature", "detail": why}),
            Fault::OtherNetwork => json!({"fault": "other-network"}),
            Fault::Later(what) => json!({"fault": "later", "detail": what}),
            Fault::Damaged(why) => json!({"fault": "damaged", "detail": why}),
            Fault::System(why) => json!({"fault": "system", "detail": why}),
            Fault::Unknown => json!({"fault": "unknown"}),
        }
    }

    pub fn from_json(value: &Value) -> Fault {
        let number = |key: &str| value[key].as_u64().unwrap_or(0);
        let detail = || one_line(value["detail"].as_str().unwrap_or(""), MOST_TEXT);
        match value["fault"].as_str() {
            Some("no-network") => Fault::NoNetwork,
            Some("gone") => Fault::Gone { seen: number("seen") },
            Some("older") => Fault::Older { version: number("version"), seen: number("seen") },
            Some("twice") => Fault::Twice { version: number("version") },
            Some("signature") => Fault::Signature(detail()),
            Some("other-network") => Fault::OtherNetwork,
            Some("later") => Fault::Later(detail()),
            Some("damaged") => Fault::Damaged(detail()),
            Some("system") => Fault::System(detail()),
            Some(_) | None => Fault::Unknown,
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::NoNetwork => write!(f, "the machine is in no network"),
            Fault::Gone { seen } => write!(f, "its settings (version {seen}) are gone"),
            Fault::Older { version, seen } => write!(f, "the settings are version {version}, and the machine has seen version {seen}"),
            Fault::Twice { version } => write!(f, "the settings say something else than the version {version} that the machine holds"),
            Fault::Signature(why) => write!(f, "the settings are not signed by the owner of the network: {why}"),
            Fault::OtherNetwork => write!(f, "the settings are for another network"),
            Fault::Later(what) => write!(f, "the settings have {what}, which this azci does not know (azci update)"),
            Fault::Damaged(why) => write!(f, "the settings are damaged: {why}"),
            Fault::System(why) => write!(f, "the settings cannot be read or written: {why}"),
            Fault::Unknown => write!(f, "a reason that this azci does not know (azci update)"),
        }
    }
}

/// Why a machine does not take a job. `settings` is the number of the settings that say so, 0 for the defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Refusal {
    /// The settings do not allow this kind of work; `command` is what makes the job one.
    Kind { work: Work, command: String, settings: u64 },
    /// The settings allow no heavy runs, and nobody can tell from this command whether it is one.
    Unclear { command: String, settings: u64 },
    /// The settings allow neither builds nor tests.
    Closed { settings: u64 },
    /// The settings name who may send jobs, and this sender is none of them.
    Sender { settings: u64 },
    /// The settings name who may send jobs, and one that comes over ssh has no key of the network.
    NoKey { settings: u64 },
    /// The machine is an agent of the network, which takes no job.
    Agent,
    /// The settings do not have this secret.
    Secret { name: String, settings: u64 },
    /// The machine is not in the network of the computer that has this secret.
    Stranger { name: String },
    /// The secret came with a job that does not name it.
    Unnamed { name: String },
    /// Nobody decided about heavy runs, and the machine is too small for the ones of others.
    TooHeavy { command: String },
    /// The machine has no hardware for confidential compute.
    NoHardware,
    /// This azci starts no confidential job.
    NoConfidential,
    /// The settings of the machine cannot be read: it takes no job until good ones come.
    Unreadable(Fault),
    /// The machine follows settings of this number and does not hand them over, so nobody knows which secrets it may have.
    Withheld { version: u64 },
    /// What the job is cannot be read.
    Unjudged(String),
    /// The owner did not switch on the native jobs of other machines there.
    NativeOff { settings: u64 },
    /// The person at the machine did not say yes to them.
    NativeNotHere,
    /// The line `native` of the repository is not approved on the machine; `why` is the sentence of its check.
    NativeLane { repository: String, why: String },
    /// A native job of another machine came with a secret, or with tools and packages of its own.
    NativeBrings { what: Brings },
    /// The job is for another kind of processor.
    Processor { wanted: Arch, here: Arch },
    /// The machine makes no closed box for a native job.
    NoBox(String),
    /// A native job of another machine has no room on the disk: so many bytes and files are missing. What the jobs of members left could go for it, the
    /// files of the person do not.
    NoRoom { bytes: u64, files: u64 },
    /// The sender is no member of the network any more.
    NoMember,
    /// The machine has the files of a network and is none of its members: it was taken out, or its key is another one.
    Outside,
    /// The machine gave a reason that this azci does not know, or none.
    Unknown,
}

impl Refusal {
    pub fn to_json(&self) -> Value {
        match self {
            Refusal::Kind { work, command, settings } => json!({"no": "kind", "work": work.tag(), "command": command, "settings": settings}),
            Refusal::Unclear { command, settings } => json!({"no": "unclear", "command": command, "settings": settings}),
            Refusal::Closed { settings } => json!({"no": "closed", "settings": settings}),
            Refusal::Sender { settings } => json!({"no": "sender", "settings": settings}),
            Refusal::NoKey { settings } => json!({"no": "no-key", "settings": settings}),
            Refusal::Agent => json!({"no": "agent"}),
            Refusal::Secret { name, settings } => json!({"no": "secret", "name": name, "settings": settings}),
            Refusal::Stranger { name } => json!({"no": "stranger", "name": name}),
            Refusal::Unnamed { name } => json!({"no": "unnamed", "name": name}),
            Refusal::TooHeavy { command } => json!({"no": "too-heavy", "command": command}),
            Refusal::NoHardware => json!({"no": "no-hardware"}),
            Refusal::NoConfidential => json!({"no": "no-confidential"}),
            Refusal::Unreadable(fault) => json!({"no": "unreadable", "settings": fault.to_json()}),
            Refusal::Withheld { version } => json!({"no": "withheld", "version": version}),
            Refusal::Unjudged(why) => json!({"no": "unjudged", "detail": why}),
            Refusal::NativeOff { settings } => json!({"no": "native-off", "settings": settings}),
            Refusal::NativeNotHere => json!({"no": "native-not-here"}),
            Refusal::NativeLane { repository, why } => json!({"no": "native-lane", "repository": repository, "detail": why}),
            Refusal::NativeBrings { what } => json!({"no": "native-brings", "what": what.tag()}),
            Refusal::Processor { wanted, here } => json!({"no": "processor", "wanted": arch_name(*wanted), "here": arch_name(*here)}),
            Refusal::NoBox(why) => json!({"no": "no-box", "detail": why}),
            Refusal::NoRoom { bytes, files } => json!({"no": "no-room", "bytes": bytes, "files": files}),
            Refusal::NoMember => json!({"no": "no-member"}),
            Refusal::Outside => json!({"no": "outside"}),
            Refusal::Unknown => json!({"no": "unknown"}),
        }
    }

    pub fn from_json(value: &Value) -> Refusal {
        let text = |key: &str| one_line(value[key].as_str().unwrap_or(""), MOST_TEXT);
        let settings = value["settings"].as_u64().unwrap_or(0);
        match value["no"].as_str() {
            Some("kind") => match Work::of(value["work"].as_str().unwrap_or("")) {
                Some(work) => Refusal::Kind { work, command: text("command"), settings },
                None => Refusal::Unknown,
            },
            Some("unclear") => Refusal::Unclear { command: text("command"), settings },
            Some("closed") => Refusal::Closed { settings },
            Some("sender") => Refusal::Sender { settings },
            Some("no-key") => Refusal::NoKey { settings },
            Some("agent") => Refusal::Agent,
            Some("secret") => Refusal::Secret { name: text("name"), settings },
            Some("stranger") => Refusal::Stranger { name: text("name") },
            Some("unnamed") => Refusal::Unnamed { name: text("name") },
            Some("too-heavy") => Refusal::TooHeavy { command: text("command") },
            Some("no-hardware") => Refusal::NoHardware,
            Some("no-confidential") => Refusal::NoConfidential,
            Some("unreadable") => Refusal::Unreadable(Fault::from_json(&value["settings"])),
            Some("withheld") => Refusal::Withheld { version: value["version"].as_u64().unwrap_or(0) },
            Some("unjudged") => Refusal::Unjudged(text("detail")),
            Some("native-off") => Refusal::NativeOff { settings },
            Some("native-not-here") => Refusal::NativeNotHere,
            Some("native-lane") => Refusal::NativeLane { repository: text("repository"), why: text("detail") },
            Some("native-brings") => Brings::of(value["what"].as_str().unwrap_or("")).map_or(Refusal::Unknown, |what| Refusal::NativeBrings { what }),
            Some("processor") => {
                let arch = |key: &str| arch_of(value[key].as_str().unwrap_or("")).unwrap_or(Arch::Unknown);
                Refusal::Processor { wanted: arch("wanted"), here: arch("here") }
            }
            Some("no-box") => Refusal::NoBox(text("detail")),
            Some("no-room") => Refusal::NoRoom { bytes: value["bytes"].as_u64().unwrap_or(0), files: value["files"].as_u64().unwrap_or(0) },
            Some("no-member") => Refusal::NoMember,
            Some("outside") => Refusal::Outside,
            Some(_) | None => Refusal::Unknown,
        }
    }
}

/// `the settings of the machine (version 7)`.
struct By(u64);

impl fmt::Display for By {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            0 => write!(f, "the settings of the network"),
            version => write!(f, "the settings of the machine (version {version})"),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Kind { work, command, settings } => write!(f, "{} allow no {work}: {command}", By(*settings)),
            Refusal::Unclear { command, settings } => write!(f, "{} allow no heavy runs, and nobody can tell whether this is one: {command}", By(*settings)),
            Refusal::Closed { settings } => write!(f, "{} allow neither builds nor tests", By(*settings)),
            Refusal::Sender { settings } => write!(f, "{} do not let this sender run anything", By(*settings)),
            Refusal::NoKey { settings } => write!(f, "{} name who may send runs, and a run over ssh has no key of the network", By(*settings)),
            Refusal::Agent => write!(f, "the machine is an agent of the network: it sends runs and takes none"),
            Refusal::Secret { name, settings } => write!(f, "the secret {name} is not one that {} allow", By(*settings)),
            Refusal::Stranger { name } => write!(f, "the machine is not in the network of this computer, so it does not get the secret {name}"),
            Refusal::Unnamed { name } => write!(f, "the secret {name} came with the job, which does not name it"),
            Refusal::TooHeavy { command } => write!(f, "a heavy run of another machine needs {HEAVY_CORES} processors and {HEAVY_MEMORY_GB} GB: {command}"),
            Refusal::NoHardware => write!(f, "the machine has no hardware for confidential compute (AMD SEV-SNP or Intel TDX)"),
            Refusal::NoConfidential => write!(f, "this azci starts no confidential job"),
            Refusal::Unreadable(fault) => write!(f, "the machine takes no job: {fault}. It goes on with good settings from the machine that holds the owner key"),
            Refusal::Withheld { version } => write!(f, "the machine follows version {version} of its settings and does not hand them over"),
            Refusal::Unjudged(why) => write!(f, "what the job is cannot be read: {why}"),
            Refusal::NativeOff { settings } => write!(f, "{} allow no native jobs of other machines", By(*settings)),
            Refusal::NativeNotHere => write!(f, "nobody said on the machine itself that it takes native jobs of other machines (there: azci set native-from-members on)"),
            Refusal::NativeLane { repository, why } => write!(f, "{repository} runs no native jobs there: {why}"),
            Refusal::NativeBrings { what: Brings::Secrets } => write!(f, "a native job of another machine gets no secrets"),
            Refusal::NativeBrings { what: Brings::Tools } => write!(f, "a native job of another machine brings no tools: it has the programs of its box"),
            Refusal::Processor { wanted, here } => write!(f, "the job is for {}, and the machine is {}", arch_name(*wanted), arch_name(*here)),
            Refusal::NoBox(why) => write!(f, "{why}"),
            Refusal::NoRoom { bytes, files } => {
                let missing = match (bytes, files) {
                    (bytes, 0) => crate::textfmt::size(*bytes),
                    (0, files) => format!("room for {files} more files"),
                    (bytes, files) => format!("{} and room for {files} more files", crate::textfmt::size(*bytes)),
                };
                write!(f, "the disk of the machine lacks {missing} for a job of another machine, and what the person has there does not go for one")
            }
            Refusal::NoMember => write!(f, "its sender was taken out of the network"),
            Refusal::Outside => write!(f, "the machine is no member of its network any more (azci leave takes it out here too)"),
            Refusal::Unknown => write!(f, "it does not say why in a way that this azci knows (azci update)"),
        }
    }
}

/// The sentence, for the callers that end in one.
impl From<Refusal> for String {
    fn from(refusal: Refusal) -> String {
        refusal.to_string()
    }
}

impl From<Fault> for String {
    fn from(fault: Fault) -> String {
        fault.to_string()
    }
}

impl From<Fault> for Refusal {
    fn from(fault: Fault) -> Refusal {
        Refusal::Unreadable(fault)
    }
}

#[cfg(test)]
#[path = "refusal_test.rs"]
mod tests;
