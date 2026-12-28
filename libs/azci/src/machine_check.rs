//! `azci check --machine`: what this machine can take for azci, and what is worth a look on it. A probe reads the machine and changes nothing
//! (`machine_check.sh`, `machine_check.ps1`: lines `AZ-NAME=VALUE`), [`read`] makes [`Facts`] of the lines, and [`judge`] makes findings of the facts.
//!
//! The parts are apart so that a window has the same check: it runs [`LINUX_PROBE`] over its own ssh connection, and [`read`] and [`judge`] do the rest.
//! A finding is data: what it is about, how it stands, what is wrong, what that means, and the one line to type. What the probe could not read
//! is [`Level::NotKnown`], never fine.

use std::{fmt, process::Command, time::Duration};

use serde_json::{json, Value};

use crate::{
    exe_ask::{Cpu, Kind, Os},
    lock_acts::Cost,
    lock_cases::Stands,
    lock_told::{self, Told},
    textfmt::one_line,
};

/// The probe for a Linux machine, for `sh`.
pub const LINUX_PROBE: &str = include_str!("machine_check.sh");
/// The probe for a Windows machine, for PowerShell 5.1 and later.
pub const WINDOWS_PROBE: &str = include_str!("machine_check.ps1");

const USAGE: &str = "usage: azci check --machine [--node NAME] [--needs git,rust,node,python,msvc,cc,docker] [--try] [--json]";
/// The line that tries the locks of this machine again.
const TRY_AGAIN: &str = "azci check --machine --try";
/// The most that is read of an answer: a probe says about two kilobytes.
const MOST_ANSWER: usize = 64 * 1024;
const MOST_VALUE: usize = 300;
/// A probe takes three seconds; a busy machine takes longer.
const PROBE_TIME: Duration = Duration::from_secs(120);

const GB: u64 = 1024 * 1024;

/// How a person or a stranger comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Console,
    Ssh,
    Rdp,
    WinRm,
}

/// Whom the firewall of the machine lets through to a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// The service does not run.
    Off,
    /// It runs, and the firewall lets nobody in.
    Closed,
    /// Named addresses only.
    Some,
    /// Everybody.
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rights {
    Administrator,
    User,
}

/// A thing that is there or on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
}

/// The file with the keys of the administrators, on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyFile {
    Good,
    /// Others may write it, and then the ssh server does not read it.
    Loose,
    Missing,
}

/// A program that some jobs need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Git,
    Rust,
    Node,
    Python,
    /// Visual Studio Build Tools with the C++ part.
    Msvc,
    /// A C compiler of a Linux machine.
    Cc,
    Docker,
}

impl Tool {
    const ALL: [Tool; 7] = [Tool::Git, Tool::Rust, Tool::Node, Tool::Python, Tool::Msvc, Tool::Cc, Tool::Docker];

    fn word(self) -> &'static str {
        match self {
            Tool::Git => "git",
            Tool::Rust => "rust",
            Tool::Node => "node",
            Tool::Python => "python",
            Tool::Msvc => "msvc",
            Tool::Cc => "cc",
            Tool::Docker => "docker",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Tool::Git => "git",
            Tool::Rust => "Rust",
            Tool::Node => "Node",
            Tool::Python => "Python",
            Tool::Msvc => "Visual Studio Build Tools",
            Tool::Cc => "a C compiler",
            Tool::Docker => "Docker",
        }
    }

    /// The words of the probe that show it.
    fn shown_by(self) -> &'static [&'static str] {
        match self {
            Tool::Git => &["git"],
            Tool::Rust => &["cargo"],
            Tool::Node => &["node"],
            Tool::Python => &["python", "python3"],
            Tool::Msvc => &["msvc"],
            Tool::Cc => &["cc", "clang"],
            Tool::Docker => &["docker"],
        }
    }

    /// Where a person gets it: the page of its maker.
    fn page(self) -> &'static str {
        match self {
            Tool::Git => "https://git-scm.com/downloads",
            Tool::Rust => "https://rustup.rs",
            Tool::Node => "https://nodejs.org/en/download",
            Tool::Python => "https://www.python.org/downloads",
            Tool::Msvc => "https://visualstudio.microsoft.com/visual-cpp-build-tools",
            Tool::Cc => "https://gcc.gnu.org",
            Tool::Docker => "https://docs.docker.com/engine/install",
        }
    }

    fn of(word: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.word() == word)
    }
}

/// What the probe read. `None`: it could not read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub os: Os,
    pub name: Option<String>,
    /// The build number of a Windows.
    pub build: Option<u32>,
    pub processor: Option<String>,
    pub cores: Option<u32>,
    pub memory_kb: Option<u64>,
    pub memory_free_kb: Option<u64>,
    pub disk_free_kb: Option<u64>,
    pub rights: Option<Rights>,
    pub came: Option<Way>,
    pub rdp: Option<Door>,
    pub rdp_in_use: Option<Switch>,
    pub winrm: Option<Door>,
    pub winrm_in_use: Option<Switch>,
    pub ssh: Option<Door>,
    /// The ways in that the ssh server offers: `publickey`, `password`, `keyboard-interactive`.
    pub ssh_ways: Option<Vec<String>>,
    pub ssh_key_file: Option<KeyFile>,
    /// The ports that others can ask, on a Linux machine.
    pub listens: Option<Vec<u16>>,
    pub defender: Option<Switch>,
    /// The protection of folders against programs that Windows does not know.
    pub defender_folders: Option<Switch>,
    /// The programs of azci that Defender stopped.
    pub defender_stopped: Option<u32>,
    /// The security modules of a Linux kernel.
    pub walls: Option<Vec<String>>,
    /// Whether the processor lets this machine hold virtual machines.
    pub machines: Option<Switch>,
    pub user_service: Option<Switch>,
    pub lingers: Option<Switch>,
    pub programs: Option<Vec<String>>,
}

/// Reads the answer of a probe.
///
/// # Errors
///
/// The answer names no system that azci knows, or it is cut.
pub fn read(answer: &str) -> Result<Facts, String> {
    if answer.len() > MOST_ANSWER {
        return Err("the answer of the machine is too long".to_string());
    }
    let get = |name: &str| -> Option<String> {
        let found = answer.lines().rev().find_map(|line| line.trim().strip_prefix("AZ-")?.strip_prefix(name)?.strip_prefix('='))?;
        Some(one_line(found.trim(), MOST_VALUE)).filter(|value| !value.is_empty())
    };
    // a list that is there and empty says "none", which is not "not known"
    let list = |name: &str| -> Option<Vec<String>> {
        let found = answer.lines().rev().find_map(|line| line.trim_end().strip_prefix("AZ-")?.strip_prefix(name)?.strip_prefix('='))?;
        Some(found.split([' ', ',']).filter(|word| !word.is_empty()).map(str::to_string).collect())
    };
    let number = |name: &str| get(name).and_then(|value| value.parse::<u64>().ok());
    let small = |name: &str| number(name).and_then(|value| u32::try_from(value).ok());
    let switch = |name: &str| match get(name)?.as_str() {
        "on" | "yes" => Some(Switch::On),
        "off" | "no" => Some(Switch::Off),
        _ => None,
    };
    let door = |name: &str| match get(name)?.as_str() {
        "off" | "missing" => Some(Door::Off),
        "closed" => Some(Door::Closed),
        "some" => Some(Door::Some),
        "open" => Some(Door::Open),
        _ => None,
    };
    let os = match get("system").as_deref() {
        Some("windows") => Os::Windows,
        Some("linux") => Os::Linux,
        _ => return Err("the machine did not say what it is".to_string()),
    };
    if get("end").is_none() {
        return Err("the answer of the machine is cut".to_string());
    }
    Ok(Facts {
        os,
        name: get("name"),
        build: small("build"),
        processor: get("processor"),
        cores: small("cores").filter(|cores| *cores > 0),
        memory_kb: number("memory-kb").filter(|kb| *kb > 0),
        memory_free_kb: number("memory-free-kb"),
        disk_free_kb: number("disk-free-kb"),
        rights: match get("rights").as_deref() {
            Some("administrator") => Some(Rights::Administrator),
            Some("user") => Some(Rights::User),
            _ => None,
        },
        came: match get("came").as_deref() {
            Some("console") => Some(Way::Console),
            Some("ssh") => Some(Way::Ssh),
            Some("rdp") => Some(Way::Rdp),
            Some("winrm") => Some(Way::WinRm),
            _ => None,
        },
        rdp: door("rdp"),
        rdp_in_use: switch("rdp-in-use"),
        winrm: door("winrm"),
        winrm_in_use: switch("winrm-in-use"),
        ssh: door("ssh"),
        ssh_ways: list("ssh-ways").filter(|ways| !ways.is_empty()),
        ssh_key_file: match get("ssh-key-file").as_deref() {
            Some("good") => Some(KeyFile::Good),
            Some("loose") => Some(KeyFile::Loose),
            Some("missing") => Some(KeyFile::Missing),
            _ => None,
        },
        listens: list("listens").map(|ports| ports.iter().filter_map(|port| port.parse().ok()).collect()),
        defender: switch("defender"),
        defender_folders: switch("defender-folders"),
        defender_stopped: small("defender-stopped"),
        walls: list("walls"),
        user_service: switch("user-service"),
        lingers: switch("lingers"),
        machines: switch("machines"),
        programs: list("programs"),
    })
}

/// What a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    Processor,
    Memory,
    Disk,
    Rights,
    Rdp,
    WinRm,
    SshPassword,
    SshKeyFile,
    SshReach,
    Ports,
    Defender,
    Walls,
    /// What a hostile native job could do here.
    Locks,
    Machines,
    Service,
    Program(Tool),
}

impl About {
    pub fn tag(self) -> &'static str {
        match self {
            About::Processor => "processor",
            About::Memory => "memory",
            About::Disk => "disk",
            About::Rights => "rights",
            About::Rdp => "rdp",
            About::WinRm => "winrm",
            About::SshPassword => "ssh-password",
            About::SshKeyFile => "ssh-key-file",
            About::SshReach => "ssh-reach",
            About::Ports => "ports",
            About::Defender => "defender",
            About::Walls => "walls",
            About::Locks => "locks",
            About::Machines => "machines",
            About::Service => "service",
            About::Program(tool) => tool.word(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Fine,
    /// Worth a look: the person decides.
    Look,
    /// The machine did not say.
    NotKnown,
}

impl Level {
    pub fn tag(self) -> &'static str {
        match self {
            Level::Fine => "fine",
            Level::Look => "look",
            Level::NotKnown => "not-known",
        }
    }
}

/// The one thing to do about a finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Press {
    Nothing,
    /// A line to type on that machine.
    Type(String),
    /// A page of the maker of a program.
    Page(&'static str),
    /// Nothing that a line does: a bigger machine, another way in.
    Do(String),
}

impl Press {
    fn to_json(&self) -> Value {
        match self {
            Press::Nothing => Value::Null,
            Press::Type(line) => json!({"type": line}),
            Press::Page(page) => json!({"page": page}),
            Press::Do(text) => json!({"do": text}),
        }
    }
}

/// One finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub about: About,
    pub level: Level,
    /// How it stands.
    pub what: String,
    /// What that means for the person; empty when it is fine.
    pub means: String,
    pub press: Press,
}

impl Finding {
    fn fine(about: About, what: impl Into<String>) -> Finding {
        Finding { about, level: Level::Fine, what: what.into(), means: String::new(), press: Press::Nothing }
    }

    fn look(about: About, what: impl Into<String>, means: impl Into<String>, press: Press) -> Finding {
        Finding { about, level: Level::Look, what: what.into(), means: means.into(), press }
    }

    fn unknown(about: About, what: impl Into<String>, press: Press) -> Finding {
        Finding { about, level: Level::NotKnown, what: what.into(), means: String::new(), press }
    }

    pub fn to_json(&self) -> Value {
        json!({"about": self.about.tag(), "level": self.level.tag(), "what": self.what, "means": self.means, "press": self.press.to_json()})
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mark = match self.level {
            Level::Fine => "ok  ",
            Level::Look => "look",
            Level::NotKnown => "?   ",
        };
        write!(f, "{mark}  {}", self.what)?;
        if !self.means.is_empty() {
            write!(f, "\n      {}", self.means)?;
        }
        match &self.press {
            Press::Nothing => Ok(()),
            Press::Type(line) => write!(f, "\n      type: {line}"),
            Press::Page(page) => write!(f, "\n      get it: {page}"),
            Press::Do(text) => write!(f, "\n      {text}"),
        }
    }
}

fn gb(kb: u64) -> String {
    // the kernel and the firmware take a part: 8 GB show as 7.99
    let tenths = (kb * 10 + GB / 2) / GB;
    if tenths % 10 == 0 { format!("{} GB", tenths / 10) } else { format!("{}.{} GB", tenths / 10, tenths % 10) }
}

/// What the machine can run, from its memory. The numbers are advice, not limits of azci.
fn memory(kb: u64) -> Finding {
    let size = gb(kb);
    // a machine with 4 GB shows a little less
    if kb < 3 * GB + GB / 2 {
        return Finding::look(About::Memory, format!("{size} of memory"), "enough for small programs; a compiler run ends for want of memory", Press::Do("for builds take a machine with 8 GB or more".to_string()));
    }
    if kb < 15 * GB {
        return Finding::fine(About::Memory, format!("{size} of memory: ready-made programs, and one build at a time"));
    }
    Finding::fine(About::Memory, format!("{size} of memory: ready-made programs and builds"))
}

fn disk(kb: u64) -> Finding {
    if kb < 20 * GB {
        return Finding::look(About::Disk, format!("{} free on the disk", gb(kb)), "a build of a larger project fills that", Press::Do("make room, or take a machine with a larger disk".to_string()));
    }
    Finding::fine(About::Disk, format!("{} free on the disk", gb(kb)))
}

/// A service for remote work that nobody needs for azci.
fn remote_way(about: About, way: Way, name: &str, word: &str, door: Option<Door>, came: Option<Way>, in_use: Option<Switch>) -> Finding {
    match door {
        None => Finding::unknown(about, format!("whether {name} is open: not known"), Press::Type("azci check --machine in a PowerShell that was started as administrator".to_string())),
        Some(Door::Off) => Finding::fine(about, format!("{name} is off")),
        Some(Door::Closed) => Finding::fine(about, format!("{name} runs, and the firewall lets nobody in")),
        Some(Door::Some) => Finding::fine(about, format!("{name} is open for named addresses only")),
        Some(Door::Open) => {
            let what = format!("{name} is open to everybody");
            let means = "strangers can try passwords there; azci does not need it";
            if came == Some(way) || in_use == Some(Switch::On) {
                return Finding::look(about, what, means, Press::Do(format!("somebody is signed in over {name} now: come in another way first, and check again")));
            }
            Finding::look(about, what, means, Press::Type(format!("azci native server --close {word}")))
        }
    }
}

fn ssh_password(facts: &Facts) -> Finding {
    let Some(ways) = &facts.ssh_ways else {
        if facts.ssh == Some(Door::Off) {
            return Finding::fine(About::SshPassword, "ssh is off; azci does not need it");
        }
        return Finding::unknown(About::SshPassword, "whether ssh takes a password: not known", Press::Nothing);
    };
    if ways.iter().any(|way| way == "none") {
        return Finding::fine(About::SshPassword, "ssh lets nobody in");
    }
    let open: Vec<&str> = ways.iter().map(String::as_str).filter(|way| matches!(*way, "password" | "keyboard-interactive")).collect();
    if open.is_empty() {
        return Finding::fine(About::SshPassword, "ssh takes a key only");
    }
    let what = format!("ssh takes a password ({})", open.join(" and "));
    let press = match facts.os {
        Os::Windows => Press::Do("set PasswordAuthentication no and KbdInteractiveAuthentication no at the top of %ProgramData%\\ssh\\sshd_config, once a key works".to_string()),
        Os::Linux | Os::MacOs => Press::Do("azci install --ssh USER@HOST --password on your own computer puts the key there and offers to turn this off".to_string()),
    };
    Finding::look(About::SshPassword, what, "strangers can try passwords there", press)
}

/// The services of a Linux machine that nobody leaves open to everybody on purpose.
const PRIVATE_PORTS: [(u16, &str); 9] = [
    (111, "rpcbind"),
    (2375, "Docker without a sign-in"),
    (3306, "MySQL"),
    (5432, "PostgreSQL"),
    (6379, "Redis"),
    (9200, "Elasticsearch"),
    (11211, "memcached"),
    (27017, "MongoDB"),
    (3389, "remote desktop"),
];

fn ports(listens: Option<&Vec<u16>>) -> Finding {
    let Some(listens) = listens else {
        return Finding::unknown(About::Ports, "which ports others can ask: not known", Press::Nothing);
    };
    let private: Vec<String> = PRIVATE_PORTS.iter().filter(|(port, _)| listens.contains(port)).map(|(port, name)| format!("{port} ({name})")).collect();
    if !private.is_empty() {
        return Finding::look(
            About::Ports,
            format!("on all addresses: {}", private.join(", ")),
            "a service for this machine alone listens for others too; a firewall in front may stop them, which this machine cannot see",
            Press::Do("let it listen on 127.0.0.1, or close the port in the firewall".to_string()),
        );
    }
    let shown: Vec<String> = listens.iter().take(12).map(u16::to_string).collect();
    let more = if listens.len() > shown.len() { format!(" and {} more", listens.len() - shown.len()) } else { String::new() };
    Finding::fine(About::Ports, if shown.is_empty() { "no port listens for others".to_string() } else { format!("ports that listen for others: {}{more}", shown.join(", ")) })
}

fn defender(facts: &Facts) -> Finding {
    let on = match facts.defender {
        None => return Finding::unknown(About::Defender, "whether Defender runs: not known", Press::Nothing),
        Some(Switch::Off) => return Finding::fine(About::Defender, "Defender does not look at programs here"),
        Some(Switch::On) => "Defender looks at each new program: its first start takes longer",
    };
    if let Some(stopped) = facts.defender_stopped.filter(|stopped| *stopped > 0) {
        return Finding::look(
            About::Defender,
            format!("Defender stopped {stopped} program{} in the folder of azci", if stopped == 1 { "" } else { "s" }),
            "a job that brought it ended with an error",
            Press::Do("look under Windows Security, Protection history, and decide there; azci changes nothing at Defender".to_string()),
        );
    }
    if facts.defender_folders == Some(Switch::On) {
        return Finding::look(
            About::Defender,
            "Defender guards folders against programs that Windows does not know",
            "a job that writes into Documents or Desktop is stopped; the folders of azci are outside of that",
            Press::Nothing,
        );
    }
    Finding::fine(About::Defender, on)
}

fn walls(facts: &Facts) -> Finding {
    match &facts.walls {
        None => Finding::unknown(About::Walls, "whether the kernel has Landlock: not known", Press::Nothing),
        Some(list) if list.iter().any(|word| word == "landlock") => Finding::fine(About::Walls, "the kernel has Landlock: programs of other machines can be locked in"),
        Some(_) => Finding::look(About::Walls, "the kernel runs without Landlock", "this machine takes no ready-made programs of other machines; WASM jobs run as always", Press::Nothing),
    }
}

/// What the last try of the box says: a line for each case that is open or could not be tried, and one for all the others.
#[must_use]
pub fn locks(told: &Told, now_ms: u64) -> Vec<Finding> {
    let again = || Press::Type(TRY_AGAIN.to_string());
    let shut = "no native job runs here until a try finds it refused";
    let (mut found, mut refused, mut tried, mut limits) = (Vec::new(), 0, 0, Vec::new());
    for (case, stands) in &told.cases {
        tried += match stands {
            Stands::Proved | Stands::Broken(_) => 1,
            Stands::Untried(act) if act.cost() == Cost::Nothing => 1,
            Stands::Untried(_) | Stands::NotHeld(_) | Stands::NeedsMachine(_) => 0,
        };
        match stands {
            Stands::Proved => refused += 1,
            Stands::Broken(_) => found.push(Finding::look(About::Locks, format!("in the last try of the box a job could {}", case.words()), shut, again())),
            Stands::NotHeld(why) => found.push(Finding::look(About::Locks, format!("a native job can {}: {why}", case.words()), shut, Press::Nothing)),
            Stands::Untried(act) => match act.cost() {
                Cost::Eats => limits.push(case.words()),
                Cost::Nothing if told.tried_ms.is_some() => found.push(Finding::unknown(About::Locks, format!("whether a native job can {}: the try could not tell", case.words()), Press::Nothing)),
                Cost::Nothing => {}
            },
            // the line about virtual machines says it
            Stands::NeedsMachine(_) => {}
        }
    }
    let rest = match told.tried_ms {
        None => Finding::unknown(About::Locks, "the box of native jobs was not tried since this machine started or azci changed; the first native job does it", again()),
        Some(ms) => Finding::fine(About::Locks, format!("a hostile job was tried {}: the box refused {refused} of {tried} things. Its limits end a job that would {}", crate::clock::ago(now_ms.saturating_sub(ms) / 1000), limits.join(", "))),
    };
    found.push(rest);
    found
}

/// Never a fault: jobs run without it, in the box of azci.
fn machines(facts: &Facts) -> Finding {
    match facts.machines {
        None => Finding::unknown(About::Machines, "whether this machine can hold virtual machines: not known", Press::Nothing),
        Some(Switch::On) => Finding::fine(About::Machines, "the processor can hold virtual machines"),
        Some(Switch::Off) => Finding::fine(
            About::Machines,
            "no virtual machine for each job: the processor does not offer it here, since this is a rented virtual machine itself or it is switched off in the firmware. Jobs share the kernel of this machine",
        ),
    }
}

/// Asks the processor itself: what Windows says of it is wrong inside a virtual machine.
#[cfg(target_arch = "x86_64")]
fn holds_machines() -> Switch {
    use std::arch::x86_64::__cpuid;
    // the features of Intel and those of AMD
    let has = |leaf: u32, base: u32, bit: u32| __cpuid(base).eax >= leaf && __cpuid(leaf).ecx >> bit & 1 == 1;
    let (plain, under) = (has(1, 0, 5) || has(0x8000_0001, 0x8000_0000, 2), __cpuid(1).ecx >> 31 & 1 == 1);
    // where Hyper-V runs already it keeps the feature for itself, and says that it makes machines from here: bit 0 of the third leaf of "Microsoft Hv"
    let hyper_v = || {
        let top = __cpuid(0x4000_0000);
        top.eax >= 0x4000_0003 && [top.ebx, top.ecx, top.edx].map(u32::to_le_bytes).concat() == b"Microsoft Hv" && __cpuid(0x4000_0003).ebx & 1 == 1
    };
    if plain || (under && hyper_v()) { Switch::On } else { Switch::Off }
}

fn service(facts: &Facts) -> Finding {
    match (facts.user_service, facts.lingers) {
        (Some(Switch::Off), _) => Finding::look(About::Service, "systemd keeps no services for this user", "azci has to be started by hand after a restart", Press::Do("sign in with ssh as this user, not with su, and check again".to_string())),
        (Some(Switch::On), Some(Switch::On)) => Finding::fine(About::Service, "services of this user start with the machine"),
        (Some(Switch::On), Some(Switch::Off)) => Finding::look(About::Service, "services of this user end when the last sign-in ends", "azci would stop then", Press::Type("loginctl enable-linger".to_string())),
        (None, _) | (Some(Switch::On), None) => Finding::unknown(About::Service, "whether services of this user start with the machine: not known", Press::Nothing),
    }
}

/// The findings, in the order in which a person reads them. `needs`: the programs that the jobs of the person want; no other program that
/// is missing is named.
#[must_use]
pub fn judge(facts: &Facts, needs: &[Tool]) -> Vec<Finding> {
    let mut found = Vec::new();
    let system = facts.name.clone().unwrap_or_else(|| facts.os.name().to_string());
    found.push(match facts.processor.as_deref().map(|word| (word, Cpu::named(word))) {
        None => Finding::unknown(About::Processor, format!("{system}, processor not known"), Press::Nothing),
        Some((word, None)) => Finding::look(About::Processor, format!("{system} on a processor {word}"), "azci has no program for it", Press::Do("take a machine with x86-64 or ARM64".to_string())),
        Some((_, Some(cpu))) => {
            let cores = facts.cores.map_or_else(|| "cores not known".to_string(), |cores| format!("{cores} core{}", if cores == 1 { "" } else { "s" }));
            Finding::fine(About::Processor, format!("{system}, {}, {cores}: takes programs for {}", cpu.name(), Kind { os: facts.os, cpu }))
        }
    });
    found.push(facts.memory_kb.map_or_else(|| Finding::unknown(About::Memory, "memory: not known", Press::Nothing), memory));
    found.push(facts.disk_free_kb.map_or_else(|| Finding::unknown(About::Disk, "free disk: not known", Press::Nothing), disk));
    match facts.os {
        Os::Windows => {
            found.push(match facts.rights {
                Some(Rights::Administrator) => Finding::fine(About::Rights, "this PowerShell runs as administrator"),
                Some(Rights::User) => Finding::look(
                    About::Rights,
                    "this PowerShell does not run as administrator",
                    "it reads less, and azci cannot be set up from it",
                    Press::Do("right click on PowerShell, Run as administrator, and check again".to_string()),
                ),
                None => Finding::unknown(About::Rights, "whether this PowerShell runs as administrator: not known", Press::Nothing),
            });
            found.push(remote_way(About::Rdp, Way::Rdp, "Remote Desktop", "rdp", facts.rdp, facts.came, facts.rdp_in_use));
            found.push(remote_way(About::WinRm, Way::WinRm, "WinRM", "winrm", facts.winrm, facts.came, facts.winrm_in_use));
            found.push(ssh_password(facts));
            // both matter only to a person who uses ssh there
            if !matches!(facts.ssh, None | Some(Door::Off)) {
                if facts.ssh_key_file == Some(KeyFile::Loose) {
                    found.push(Finding::look(
                        About::SshKeyFile,
                        "others may write the file with the keys of the administrators",
                        "ssh does not read it then, and a key does not work",
                        Press::Type("icacls $env:ProgramData\\ssh\\administrators_authorized_keys /inheritance:r /grant *S-1-5-32-544:F /grant *S-1-5-18:F".to_string()),
                    ));
                }
                if facts.ssh == Some(Door::Closed) {
                    found.push(Finding::look(About::SshReach, "ssh runs, and the firewall lets nobody in", "its rule is for another kind of network than the active one", Press::Type("Set-NetFirewallRule -Name OpenSSH-Server-In-TCP -Profile Any".to_string())));
                }
            }
            found.push(defender(facts));
            found.push(machines(facts));
        }
        Os::Linux | Os::MacOs => {
            found.push(ssh_password(facts));
            found.push(ports(facts.listens.as_ref()));
            found.push(walls(facts));
            found.push(machines(facts));
            found.push(service(facts));
        }
    }
    for tool in needs {
        found.push(match &facts.programs {
            None => Finding::unknown(About::Program(*tool), format!("whether {} is there: not known", tool.name()), Press::Nothing),
            Some(here) if tool.shown_by().iter().any(|word| here.iter().any(|have| have == word)) => Finding::fine(About::Program(*tool), format!("{} is there", tool.name())),
            Some(_) => Finding::look(About::Program(*tool), format!("{} is missing", tool.name()), "your jobs need it; azci installs nothing unasked", Press::Page(tool.page())),
        });
    }
    found
}

/// The whole check as one value: the machine, and its findings.
#[must_use]
pub fn to_json(facts: &Facts, told: Option<&Told>, findings: &[Finding]) -> Value {
    json!({
        "v": 1,
        "ok": true,
        "locks": told.map(|told| &told.locks),
        "machine": {
            "os": facts.os.name(), "name": facts.name, "build": facts.build, "processor": facts.processor, "cores": facts.cores,
            "memory_kb": facts.memory_kb, "memory_free_kb": facts.memory_free_kb, "disk_free_kb": facts.disk_free_kb, "programs": facts.programs,
        },
        "findings": findings.iter().map(Finding::to_json).collect::<Vec<Value>>(),
    })
}

/// 3 when something is worth a look, as with a file that azci checks; else 0.
#[must_use]
pub fn exit_code(findings: &[Finding]) -> u8 {
    if findings.iter().any(|finding| finding.level == Level::Look) { 3 } else { 0 }
}

/// Asks this machine.
///
/// # Errors
///
/// The probe did not start or did not end, or the system is one without a probe.
pub fn here() -> Result<Facts, String> {
    if cfg!(windows) {
        let facts = crate::windows_setup::powershell(WINDOWS_PROBE, &[], PROBE_TIME).and_then(|answer| read(&answer))?;
        #[cfg(target_arch = "x86_64")]
        let facts = Facts { machines: Some(holds_machines()), ..facts };
        return Ok(facts);
    }
    if !cfg!(target_os = "linux") {
        return Err("azci checks Linux and Windows machines; name one with --node NAME".to_string());
    }
    let mut sh = Command::new("sh");
    sh.args(["-c", LINUX_PROBE]);
    read(&answer_of(sh, "sh")?)
}

/// Asks a machine that takes jobs over ssh.
///
/// # Errors
///
/// It is not reached, or its answer is none.
pub fn over_ssh(node: &crate::node::Node) -> Result<Facts, String> {
    node.check_cli_key()?;
    read(&answer_of(node.ssh(&format!("sh -c {}", crate::shell::quote(LINUX_PROBE))), &node.name)?)
}

fn answer_of(mut command: Command, name: &str) -> Result<String, String> {
    let out = command.stdin(std::process::Stdio::null()).output().map_err(|e| format!("{name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name} gave no answer: {}", one_line(String::from_utf8_lossy(&out.stderr).trim(), MOST_VALUE)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    node: Option<String>,
    needs: Vec<Tool>,
    json: bool,
    locks: Look,
}

/// Where the lines about the locks come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// The last try.
    Last,
    /// A new one.
    Try,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options { node: None, needs: Vec::new(), json: false, locks: Look::Last };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--machine" => {}
            "--json" => options.json = true,
            "--try" => options.locks = Look::Try,
            "--node" => options.node = Some(args.next().filter(|name| !name.starts_with('-')).ok_or(USAGE)?.clone()),
            "--needs" => {
                for word in args.next().ok_or(USAGE)?.split(',') {
                    let tool = Tool::of(word).ok_or_else(|| format!("{word:?}: azci looks for {}", Tool::ALL.map(Tool::word).join(", ")))?;
                    if !options.needs.contains(&tool) {
                        options.needs.push(tool);
                    }
                }
            }
            _ => return Err(USAGE.to_string()),
        }
    }
    match (options.locks, &options.node) {
        (Look::Try, Some(name)) => Err(format!("a machine tries its own locks: type {TRY_AGAIN} on {name}")),
        (Look::Last | Look::Try, None) | (Look::Last, Some(_)) => Ok(options),
    }
}

/// The locks of this machine. A system whose lane has no answers in `lock_cases.rs` yet has none to tell.
fn locks_here(look: Look) -> Result<Option<Told>, String> {
    if !cfg!(target_os = "linux") {
        return match look {
            Look::Last => Ok(None),
            Look::Try => Err("azci tries the locks of a Linux machine".to_string()),
        };
    }
    let store = crate::job::Store::open_default()?;
    match look {
        Look::Last => {}
        Look::Try => {
            crate::lock_try::again(&store.root, &mut |text| eprintln!("AzCI: {text}"))?;
        }
    }
    Ok(Some(lock_told::told(&store.root)))
}

/// Whether these arguments are ones of `azci check --machine`; nothing is asked.
#[cfg(test)]
pub fn accepts(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

/// `azci check --machine`.
///
/// # Errors
///
/// The words are wrong, or the machine gave no answer.
pub fn command(args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    let facts = match &options.node {
        None => here()?,
        Some(name) => over_ssh(&crate::nodes::ssh_of(&crate::job::Store::open_default()?, name)?)?,
    };
    // those of another machine are known there
    let told = if options.node.is_none() { locks_here(options.locks)? } else { None };
    let findings: Vec<Finding> = told.iter().flat_map(|told| locks(told, crate::clock::now_ms())).chain(judge(&facts, &options.needs)).collect();
    if options.json {
        crate::say_json(&to_json(&facts, told.as_ref(), &findings));
    } else {
        if let Some(told) = &told {
            crate::say(&told.locks.line());
        }
        for finding in &findings {
            crate::say(&finding.to_string());
        }
    }
    Ok(exit_code(&findings))
}

#[cfg(test)]
#[path = "machine_check_test.rs"]
mod tests;
