//! The firewall rule of the listener: UDP port N, from the local network only, tagged `azci-listener`.
//!
//! `azci network create`, `azci join` and `azci set port N` open the port of the listener in the firewall of this
//! machine when one is on, and `azci uninstall` closes it again. The rule is one of these, by the firewall of the machine:
//!
//! - Linux, ufw: `allow from <subnet> to any port N proto udp comment azci-listener`, one rule for each private network the
//!   machine has an address in. ufw is the firewall when it is on.
//! - Linux, firewalld: a service named `azci-listener` that holds the port, and a rich rule for each private network that lets
//!   that service in. firewalld is the firewall when it runs and ufw is off.
//! - macOS: the application firewall lets the program azci take incoming connections (`socketfilterfw`). It lists programs and
//!   has no port or network rule; no packet filter is touched.
//! - Windows: a rule of Windows Defender Firewall named `azci-listener` for the program azci, UDP, the port, remote address
//!   `LocalSubnet`.
//!
//! The rule is never any-to-any and never leaves the local network; no router is asked to forward a port. azci removes only the
//! rule it made: the one with its tag, the service with its name, the entry of its own program.
//!
//! azci never raises its own rights without being told. A firewall that is on and does not have the rule gets one of three
//! answers: the exact command is shown and the person is asked once (a terminal; `sudo` asks for the password, Windows asks to
//! allow the change); the command is only printed (no terminal, or `--firewall no`); or it runs without a question
//! (`--firewall yes`, for scripts). `azci status` says what the firewall does with the port, and `Next:` lines name what is
//! blocked and the line to run.
//!
//! What azci applied is written to the file `firewall` of the mesh folder, so that `azci status` can answer where the firewall
//! cannot be read without rights (ufw lists its rules to root only), and so that a change of port finds the rule to replace.

use crate::fsio::write_private;
use std::{
    ffi::OsString,
    io::{BufRead, IsTerminal, Write},
    path::Path,
    process::{Command, Stdio},
};

use serde_json::{json, Value};

use crate::fsio::read_capped;

use super::net::util::Home;

/// The tag of the rule, the name of the firewalld service and of the rule of Windows Defender.
pub const TAG: &str = "azci-listener";
/// Most private networks a rule is made for.
const MOST_SUBNETS: usize = 4;
const MOST_RECORD_BYTES: usize = 4096;
const MOST_OUTPUT_BYTES: usize = 1 << 20;
const MAC_FIREWALL: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";
const UFW_CONF: &str = "/etc/ufw/ufw.conf";

/// The system the commands are for; a parameter, so that every branch can be tested on one machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Mac,
    Windows,
}

impl Os {
    pub fn here() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// `--firewall ask|yes|no`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Show the command and ask once when a person is at a terminal; with no terminal only print it.
    Ask,
    /// Run it without a question (a script); `sudo` is asked not to wait for a password when there is no terminal.
    Yes,
    /// Only print it.
    No,
}

impl Mode {
    pub fn parse(text: &str) -> Result<Mode, String> {
        match text {
            "ask" => Ok(Mode::Ask),
            "yes" => Ok(Mode::Yes),
            "no" => Ok(Mode::No),
            other => Err(format!("--firewall takes ask, yes or no, not {other:?}")),
        }
    }
}

/// Takes `--firewall VALUE` out of the arguments; `ask` when it is not there.
pub fn take_mode(args: &mut Vec<String>) -> Result<Mode, String> {
    let Some(at) = args.iter().position(|a| a == "--firewall") else { return Ok(Mode::Ask) };
    if at + 1 >= args.len() {
        return Err("--firewall needs a value: ask, yes or no".to_string());
    }
    let value = args.remove(at + 1);
    args.remove(at);
    Mode::parse(&value)
}

/// The firewall that holds the rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Ufw,
    Firewalld,
    AppFirewall,
    Defender,
}

impl Backend {
    pub fn id(self) -> &'static str {
        match self {
            Backend::Ufw => "ufw",
            Backend::Firewalld => "firewalld",
            Backend::AppFirewall => "macos",
            Backend::Defender => "windows",
        }
    }

    fn from_id(id: &str) -> Option<Backend> {
        [Backend::Ufw, Backend::Firewalld, Backend::AppFirewall, Backend::Defender].into_iter().find(|b| b.id() == id)
    }

    fn word(self) -> &'static str {
        match self {
            Backend::Ufw => "ufw",
            Backend::Firewalld => "firewalld",
            Backend::AppFirewall => "the macOS application firewall",
            Backend::Defender => "Windows Defender Firewall",
        }
    }
}

/// What is open: the port, and the private networks it is open to (none for the firewalls that have no network in their rule).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub port: u16,
    pub subnets: Vec<String>,
}

impl Rule {
    fn to_text(&self) -> String {
        format!("{} {}", self.port, self.subnets.join(","))
    }

    fn parse(text: &str) -> Option<Rule> {
        let mut words = text.split_whitespace();
        let port = words.next()?.parse().ok()?;
        let subnets: Vec<String> = words.next().map(|w| w.split(',').filter(|s| !s.is_empty()).take(MOST_SUBNETS).map(str::to_string).collect()).unwrap_or_default();
        Some(Rule { port, subnets })
    }
}

/// What the firewall does with the port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Open,
    Blocked,
    /// No firewall that azci manages is on.
    Off,
    /// The system did not say whether one is on.
    NotKnown,
    Removed,
}

impl Level {
    fn word(self) -> &'static str {
        match self {
            Level::Open => "open",
            Level::Blocked => "blocked",
            Level::Off => "off",
            Level::NotKnown => "not-known",
            Level::Removed => "removed",
        }
    }
}

/// What a call found or did: the lines to print (the first one says the state; `Next:` goes in front of each one the caller prints).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub level: Level,
    pub backend: Option<Backend>,
    pub rule: Option<Rule>,
    pub lines: Vec<String>,
}

impl Report {
    pub fn json(&self) -> Value {
        json!({
            "state": self.level.word(), "backend": self.backend.map(Backend::id), "port": self.rule.as_ref().map(|r| r.port),
            "scope": self.rule.as_ref().map(|r| r.subnets.clone()), "line": self.lines.first(), "lines": self.lines,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what was applied

/// What azci applied last, in the file `firewall` of the mesh folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub backend: Backend,
    pub level: Level,
    /// What azci put into the firewall (and the firewall holds, as far as azci knows).
    pub applied: Option<Rule>,
    /// What azci wanted when it could not apply it.
    pub wanted: Option<Rule>,
}

impl Record {
    fn to_text(&self) -> String {
        let mut text = format!("backend={}\nstate={}\n", self.backend.id(), self.level.word());
        if let Some(rule) = &self.applied {
            text.push_str(&format!("applied={}\n", rule.to_text()));
        }
        if let Some(rule) = &self.wanted {
            text.push_str(&format!("wanted={}\n", rule.to_text()));
        }
        text
    }

    fn parse(text: &str) -> Option<Record> {
        let (mut backend, mut level, mut applied, mut wanted) = (None, Level::Off, None, None);
        for line in text.lines() {
            match line.split_once('=') {
                Some(("backend", value)) => backend = Backend::from_id(value),
                Some(("state", value)) => level = [Level::Open, Level::Blocked, Level::Off].into_iter().find(|l| l.word() == value).unwrap_or(Level::Off),
                Some(("applied", value)) => applied = Rule::parse(value),
                Some(("wanted", value)) => wanted = Rule::parse(value),
                _ => {}
            }
        }
        Some(Record { backend: backend?, level, applied, wanted })
    }

    pub fn read(home: &Home) -> Option<Record> {
        let bytes = read_capped(&home.firewall_file(), MOST_RECORD_BYTES).ok()?;
        Record::parse(&String::from_utf8_lossy(&bytes))
    }

    fn write(&self, home: &Home) {
        let _ = write_private(&home.firewall_file(), self.to_text().as_bytes());
    }
}

fn forget(home: &Home) {
    let _ = std::fs::remove_file(home.firewall_file());
}

// ---------------------------------------------------------------------------------------------------------------
// the machine

/// Where the commands run, and who is there to answer.
pub struct Sys<'a> {
    pub os: Os,
    /// The PATH the commands are looked up in; `None` is the one this process has.
    pub path: Option<OsString>,
    /// More variables for each command (a test bed names the files its stand-in tools use).
    pub vars: Vec<(String, String)>,
    /// This process has the rights to change the firewall (root; an administrator on Windows).
    pub root: bool,
    /// A person is at a terminal and can answer.
    pub terminal: bool,
    /// The azci program: the entry of the macOS firewall and the program of the Windows rule.
    pub exe: &'a Path,
    pub ufw_conf: &'a Path,
    pub socketfilterfw: &'a Path,
    pub home: &'a Home,
}

impl<'a> Sys<'a> {
    /// This machine.
    pub fn here(home: &'a Home, exe: &'a Path) -> Sys<'a> {
        let mut sys = Sys {
            os: Os::here(),
            path: None,
            vars: Vec::new(),
            root: false,
            terminal: std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
            exe,
            ufw_conf: Path::new(UFW_CONF),
            socketfilterfw: Path::new(MAC_FIREWALL),
            home,
        };
        sys.root = match sys.os {
            Os::Windows => sys.ask(&["net", "session"]).is_ok(),
            _ => crate::service::user_id() == 0,
        };
        sys
    }

    fn command(&self, words: &[String]) -> Command {
        let (program, args) = words.split_first().map_or(("", &[][..]), |(p, a)| (p.as_str(), a));
        let mut command = Command::new(program);
        for arg in args {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                if arg.contains('"') {
                    command.raw_arg(arg);
                    continue;
                }
            }
            command.arg(arg);
        }
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        // the answers are read, and `ufw` gives them in the language of the person
        command.env("LC_ALL", "C");
        for (name, value) in &self.vars {
            command.env(name, value);
        }
        command
    }

    /// What a command printed; a failure says its first line. A program that is not on the PATH is also looked for in the folders
    /// the system programs are in (`ip` and `ufw` are there, and a user's PATH does not always name them).
    fn ask(&self, words: &[&str]) -> Result<String, String> {
        self.said(words).map_err(|failed| match failed {
            Failed::Missing => format!("{}: not found", words[0]),
            Failed::With(why) => why,
        })
    }

    fn said(&self, words: &[&str]) -> Result<String, Failed> {
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        let mut command = self.command(&words);
        command.stdin(Stdio::null());
        match capture(&mut command, &words) {
            Err(Failed::Missing) if self.path.is_none() && !words[0].contains(['/', '\\']) => {
                for folder in ["/usr/sbin", "/sbin"] {
                    let mut with_folder = words.clone();
                    with_folder[0] = format!("{folder}/{}", words[0]);
                    let mut command = self.command(&with_folder);
                    command.stdin(Stdio::null());
                    match capture(&mut command, &with_folder) {
                        Err(Failed::Missing) => {}
                        said => return said,
                    }
                }
                Err(Failed::Missing)
            }
            said => said,
        }
    }

    /// The command with the rights to change the firewall: as it is when this process has them, behind `sudo` (`sudo -n` when no
    /// person is there to type a password), or behind a Windows prompt that asks to allow it.
    fn privileged(&self, words: &[String]) -> Vec<String> {
        if self.root {
            return words.to_vec();
        }
        match self.os {
            Os::Windows => BEHIND_THE_PROMPT.iter().map(ToString::to_string).collect(),
            _ => {
                let mut wrapped = vec!["sudo".to_string()];
                if !self.terminal {
                    wrapped.push("-n".to_string());
                }
                wrapped.extend(words.iter().cloned());
                wrapped
            }
        }
    }

    /// Runs a command with the rights to change the firewall and returns what it printed. A person at the terminal can answer a
    /// password question: the command has the terminal for its input.
    fn run_privileged(&self, words: &[String]) -> Result<String, String> {
        let wrapped = self.privileged(words);
        let mut command = self.command(&wrapped);
        if self.os == Os::Windows && !self.root {
            command.envs(for_the_prompt(words));
        }
        command.stdin(if self.terminal { Stdio::inherit() } else { Stdio::null() });
        match capture(&mut command, &wrapped) {
            Ok(said) => Ok(said),
            Err(Failed::Missing) => Err(format!("{}: not found", wrapped[0])),
            Err(Failed::With(why)) => Err(why),
        }
    }

    /// The private networks of this machine's interfaces.
    fn subnets(&self) -> Vec<String> {
        match self.os {
            Os::Linux => self.ask(&["ip", "-o", "-4", "addr", "show"]).map(|text| subnets_of_ip(&text)).unwrap_or_default(),
            Os::Mac => self.ask(&["ifconfig"]).map(|text| subnets_of_ifconfig(&text)).unwrap_or_default(),
            Os::Windows => Vec::new(),
        }
    }

    fn mac(&self, args: &[&str]) -> Result<String, String> {
        let program = self.socketfilterfw.display().to_string();
        let mut words = vec![program.as_str()];
        words.extend_from_slice(args);
        self.ask(&words)
    }

    /// The script is a constant: no value can be written into it.
    fn powershell(&self, script: &'static str) -> Result<String, String> {
        self.ask(&["powershell", "-NoProfile", "-Command", script])
    }
}

enum Failed {
    Missing,
    With(String),
}

/// Runs a command and returns what it printed; the first line of what it said when it failed. A program that was just written is
/// started again while it is busy (`system::when_free`).
fn capture(command: &mut Command, words: &[String]) -> Result<String, Failed> {
    let out = match crate::system::when_free(|| command.output()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Failed::Missing),
        Err(e) => return Err(Failed::With(format!("{}: {e}", words[0]))),
        Ok(out) => out,
    };
    if out.status.success() {
        let end = out.stdout.len().min(MOST_OUTPUT_BYTES);
        Ok(String::from_utf8_lossy(&out.stdout[..end]).into_owned())
    } else {
        let said = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr });
        let said = said.trim().lines().next().unwrap_or("").to_string();
        Err(Failed::With(if said.is_empty() { format!("{}: exit {}", words[0], out.status.code().map_or("by a signal".to_string(), |c| c.to_string())) } else { said }))
    }
}

/// Starts a program behind the Windows prompt that asks to allow it, and ends with its exit code. The text is always the same. The program and its
/// words come in the variables of [`for_the_prompt`], so PowerShell reads nothing of them as code.
static BEHIND_THE_PROMPT: [&str; 4] =
    ["powershell", "-NoProfile", "-Command", "$p = Start-Process -FilePath $env:AZCI_PROGRAM -ArgumentList $env:AZCI_WORDS -Verb RunAs -Wait -PassThru; exit $p.ExitCode"];

/// The variables that [`BEHIND_THE_PROMPT`] reads. A word with a blank has its quotes already, because `netsh` wants them in the middle of a word.
fn for_the_prompt(words: &[String]) -> [(&'static str, String); 2] {
    let (program, args) = words.split_first().map_or(("", &[][..]), |(p, a)| (p.as_str(), a));
    [("AZCI_PROGRAM", program.to_string()), ("AZCI_WORDS", args.join(" "))]
}

/// What Windows knows about the rule with the name [`TAG`].
static READ_THE_RULE: &str = "Get-NetFirewallRule -DisplayName 'azci-listener' -ErrorAction SilentlyContinue | ForEach-Object { $p = $_ | Get-NetFirewallPortFilter; $a = $_ | Get-NetFirewallAddressFilter; $f = $_ | Get-NetFirewallApplicationFilter; '{0}|{1}|{2}|{3}|{4}|{5}|{6}' -f $_.Enabled, $_.Direction, $_.Action, $p.Protocol, $p.LocalPort, $a.RemoteAddress, $f.Program }";

// ---------------------------------------------------------------------------------------------------------------
// reading what the system says

fn private_net(addr: [u8; 4], prefix: u32) -> Option<String> {
    let least = match addr {
        [10, ..] => 8,
        [172, b, ..] if (16..=31).contains(&b) => 12,
        [192, 168, ..] => 16,
        _ => return None,
    };
    // a network wider than its private range is cut to the range
    let prefix = prefix.clamp(least, 32);
    let net = u32::from_be_bytes(addr) & (u32::MAX << (32 - prefix));
    let [a, b, c, d] = net.to_be_bytes();
    Some(format!("{a}.{b}.{c}.{d}/{prefix}"))
}

/// Interfaces that are not the local network: loopback, containers, virtual machines, tunnels.
fn skip_interface(name: &str) -> bool {
    let name = name.trim_end_matches(':');
    ["lo", "docker", "br-", "veth", "virbr", "cni", "flannel", "bridge", "utun", "awdl", "llw", "anpi", "vmenet", "vboxnet", "tailscale"].iter().any(|p| name.starts_with(p))
}

fn address_of(text: &str) -> Option<[u8; 4]> {
    let mut parts = text.split('.');
    let mut out = [0u8; 4];
    for byte in &mut out {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

fn push_subnet(found: &mut Vec<String>, net: Option<String>) {
    if let Some(net) = net {
        if !found.contains(&net) && found.len() < MOST_SUBNETS {
            found.push(net);
        }
    }
}

/// The private networks in the output of `ip -o -4 addr show`.
pub fn subnets_of_ip(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(name), Some(at)) = (words.get(1), words.iter().position(|w| *w == "inet")) else { continue };
        if skip_interface(name) {
            continue;
        }
        let Some((addr, prefix)) = words.get(at + 1).and_then(|w| w.split_once('/')) else { continue };
        if let (Some(addr), Ok(prefix)) = (address_of(addr), prefix.parse::<u32>()) {
            push_subnet(&mut found, private_net(addr, prefix));
        }
    }
    found
}

/// The private networks in the output of `ifconfig`.
pub fn subnets_of_ifconfig(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut skip = false;
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            skip = line.split(':').next().is_some_and(skip_interface);
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if skip || words.first() != Some(&"inet") {
            continue;
        }
        let addr = words.get(1).and_then(|w| address_of(w));
        let mask = words.iter().position(|w| *w == "netmask").and_then(|at| words.get(at + 1)).and_then(|w| match w.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => address_of(w).map(u32::from_be_bytes),
        });
        if let (Some(addr), Some(mask)) = (addr, mask) {
            push_subnet(&mut found, private_net(addr, mask.count_ones()));
        }
    }
    found
}

/// A rule of `ufw status`.
#[derive(Debug, PartialEq, Eq)]
pub struct UfwRule {
    pub port: u16,
    pub source: String,
    pub tagged: bool,
}

/// The IPv4 `ALLOW` rules for a UDP port in the output of `ufw status`, and whether each one carries the tag.
pub fn ufw_rules(text: &str) -> Vec<UfwRule> {
    let mut rules = Vec::new();
    for line in text.lines() {
        if line.contains("(v6)") {
            continue;
        }
        let (rule, comment) = match line.split_once('#') {
            Some((rule, comment)) => (rule, comment.trim()),
            None => (line, ""),
        };
        let words: Vec<&str> = rule.split_whitespace().collect();
        let (Some(first), Some(&"ALLOW"), Some(source)) = (words.first(), words.get(1), words.last()) else { continue };
        if words.len() < 3 {
            continue;
        }
        let Some((port, "udp")) = first.split_once('/') else { continue };
        if let Ok(port) = port.parse() {
            rules.push(UfwRule { port, source: source.to_string(), tagged: comment == TAG });
        }
    }
    rules
}

fn rich_rule(subnet: &str) -> String {
    format!("rule family=\"ipv4\" source address=\"{subnet}\" service name=\"{TAG}\" accept")
}

/// Whether the list of rich rules has the rule of the service for this network.
fn rich_has(list: &str, subnet: &str) -> bool {
    let (address, service) = (format!("address=\"{subnet}\""), format!("service name=\"{TAG}\""));
    list.lines().any(|line| line.contains(&address) && line.contains(&service) && line.contains("accept"))
}

/// Whether `ufw.conf` says ufw is on.
fn ufw_on(conf: &str) -> Option<bool> {
    conf.lines().filter_map(|l| l.trim().split_once('=')).find(|(key, _)| key.trim().eq_ignore_ascii_case("ENABLED")).map(|(_, v)| v.trim().eq_ignore_ascii_case("yes"))
}

/// The number after `State = ` in the output of `socketfilterfw --getglobalstate`.
fn mac_state(text: &str) -> Option<u8> {
    let rest = text.split("State = ").nth(1)?;
    rest.chars().next()?.to_digit(10).map(|d| d as u8)
}

/// How the firewall of macOS lists a program: `Some(true)` allowed, `Some(false)` blocked, `None` not listed.
pub fn mac_app_state(text: &str, exe: &Path) -> Option<bool> {
    let want = exe.display().to_string();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.split_once(':').is_some_and(|(_, path)| path.trim() == want) {
            return Some(lines.next().unwrap_or("").contains("Allow"));
        }
    }
    None
}

/// Whether a line of the PowerShell query is the rule of this port for this program: enabled, inbound, allow, UDP, the port, the
/// local subnet.
fn defender_has(text: &str, port: u16, exe: &Path) -> bool {
    let want_exe = exe.display().to_string().to_ascii_lowercase();
    text.lines().any(|line| {
        let f: Vec<&str> = line.trim().split('|').collect();
        f.len() >= 7
            && f[0].eq_ignore_ascii_case("True")
            && f[1].eq_ignore_ascii_case("Inbound")
            && f[2].eq_ignore_ascii_case("Allow")
            && f[3].eq_ignore_ascii_case("UDP")
            && f[4] == port.to_string()
            && f[5].eq_ignore_ascii_case("LocalSubnet")
            && f[6].to_ascii_lowercase() == want_exe
    })
}

// ---------------------------------------------------------------------------------------------------------------
// which firewall, and what it holds

/// Which firewall is on.
#[derive(Debug, PartialEq, Eq)]
enum Firewall {
    On(Backend),
    Off,
    /// The system did not say it, for this reason.
    NotKnown(String),
}

fn detect(sys: &Sys) -> Firewall {
    match sys.os {
        Os::Linux => match (ufw(sys), firewalld(sys)) {
            (Firewall::On(backend), _) | (_, Firewall::On(backend)) => Firewall::On(backend),
            (Firewall::NotKnown(why), _) | (Firewall::Off, Firewall::NotKnown(why)) => Firewall::NotKnown(why),
            (Firewall::Off, Firewall::Off) => Firewall::Off,
        },
        Os::Mac => match sys.mac(&["--getglobalstate"]) {
            Ok(said) => match mac_state(&said) {
                Some(0) => Firewall::Off,
                Some(_) => Firewall::On(Backend::AppFirewall),
                None => Firewall::NotKnown("the macOS application firewall did not say its state".to_string()),
            },
            Err(why) => Firewall::NotKnown(why),
        },
        Os::Windows => match sys.powershell("Get-NetFirewallProfile | ForEach-Object { '{0}|{1}' -f $_.Name, $_.Enabled }") {
            Ok(said) => {
                let has = |word: &str| said.lines().any(|line| line.trim().to_ascii_lowercase().ends_with(word));
                if has("|true") {
                    Firewall::On(Backend::Defender)
                } else if has("|false") {
                    Firewall::Off
                } else {
                    Firewall::NotKnown("Windows Defender Firewall did not say its state".to_string())
                }
            }
            Err(why) => Firewall::NotKnown(why),
        },
    }
}

fn ufw(sys: &Sys) -> Firewall {
    let of = |on| if on { Firewall::On(Backend::Ufw) } else { Firewall::Off };
    // everybody may read the file, and ufw itself answers root alone
    match read_capped(sys.ufw_conf, MOST_RECORD_BYTES).ok().and_then(|text| ufw_on(&String::from_utf8_lossy(&text))) {
        Some(on) => of(on),
        None => match sys.said(&["ufw", "status"]) {
            Ok(said) => of(said.contains("Status: active")),
            Err(Failed::Missing) => Firewall::Off,
            Err(Failed::With(why)) => Firewall::NotKnown(why),
        },
    }
}

fn firewalld(sys: &Sys) -> Firewall {
    match sys.said(&["firewall-cmd", "--state"]) {
        Ok(said) if said.trim() == "running" => Firewall::On(Backend::Firewalld),
        Ok(said) => Firewall::NotKnown(format!("firewall-cmd --state: {}", said.trim())),
        Err(Failed::Missing) => Firewall::Off,
        Err(Failed::With(why)) if why.trim() == "not running" => Firewall::Off,
        Err(Failed::With(why)) => Firewall::NotKnown(why),
    }
}

fn mac_blocks_all(sys: &Sys) -> bool {
    sys.mac(&["--getblockall"]).is_ok_and(|said| {
        let said = said.to_ascii_lowercase();
        said.contains("block all non-essential") || said.contains("block all enabled")
    })
}

/// Whether the firewall holds the rule: `None` when it cannot be read here (ufw lists to root only). `privileged` reads with the
/// rights azci was just given. `ours` counts only the rules azci made (ufw: the ones with the tag); a rule of the same port and
/// network that a person made is a rule that lets the port in, and is not azci's to remove.
fn present(sys: &Sys, backend: Backend, rule: &Rule, privileged: bool, ours: bool) -> Option<bool> {
    match backend {
        Backend::Ufw => {
            let said = if sys.root || !privileged { sys.ask(&["ufw", "status"]).ok()? } else { sys.run_privileged(&["ufw".to_string(), "status".to_string()]).ok()? };
            let rules = ufw_rules(&said);
            Some(rule.subnets.iter().all(|s| rules.iter().any(|r| r.port == rule.port && &r.source == s && (r.tagged || !ours))))
        }
        Backend::Firewalld => {
            let rich = sys.ask(&["firewall-cmd", "--list-rich-rules"]).ok()?;
            let service = sys.ask(&["firewall-cmd", &format!("--info-service={TAG}")]);
            let ports = service.is_ok_and(|said| said.lines().any(|l| l.trim().strip_prefix("ports:").is_some_and(|p| p.split_whitespace().any(|w| w == format!("{}/udp", rule.port)))));
            Some(ports && rule.subnets.iter().all(|s| rich_has(&rich, s)))
        }
        Backend::AppFirewall => {
            let said = sys.mac(&["--listapps"]).ok()?;
            Some(mac_app_state(&said, sys.exe) == Some(true))
        }
        Backend::Defender => {
            let said = sys.powershell(READ_THE_RULE).ok()?;
            Some(defender_has(&said, rule.port, sys.exe))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the commands

/// One command of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub words: Vec<String>,
    /// A failure of this command does not end the change (removing what may not be there).
    pub tolerate: bool,
    /// ufw only: the command removes the rule of this port and network, and runs only when ufw lists that rule with the tag.
    pub only_tagged: Option<(u16, String)>,
}

fn step(words: &[&str]) -> Step {
    Step { words: words.iter().map(ToString::to_string).collect(), tolerate: false, only_tagged: None }
}

fn tolerant(words: &[&str]) -> Step {
    Step { tolerate: true, ..step(words) }
}

/// The commands that bring the firewall from `old` (what azci applied) to `want` (`None`: no rule of azci's).
pub fn plan(sys: &Sys, backend: Backend, old: Option<&Rule>, want: Option<&Rule>) -> Vec<Step> {
    let mut steps = Vec::new();
    let exe = sys.exe.display().to_string();
    match backend {
        Backend::Ufw => {
            if let Some(old) = old {
                for subnet in &old.subnets {
                    if want.is_some_and(|w| w.port == old.port && w.subnets.contains(subnet)) {
                        continue;
                    }
                    let port = old.port.to_string();
                    let mut delete = tolerant(&["ufw", "delete", "allow", "from", subnet, "to", "any", "port", &port, "proto", "udp"]);
                    delete.only_tagged = Some((old.port, subnet.clone()));
                    steps.push(delete);
                }
            }
            if let Some(want) = want {
                for subnet in &want.subnets {
                    steps.push(step(&["ufw", "allow", "from", subnet, "to", "any", "port", &want.port.to_string(), "proto", "udp", "comment", TAG]));
                }
            }
        }
        Backend::Firewalld => {
            if let Some(old) = old {
                for subnet in &old.subnets {
                    steps.push(tolerant(&["firewall-cmd", "--permanent", &format!("--remove-rich-rule={}", rich_rule(subnet))]));
                }
            }
            steps.push(tolerant(&["firewall-cmd", "--permanent", &format!("--delete-service={TAG}")]));
            if let Some(want) = want {
                steps.push(step(&["firewall-cmd", "--permanent", &format!("--new-service={TAG}")]));
                steps.push(step(&["firewall-cmd", "--permanent", &format!("--service={TAG}"), &format!("--add-port={}/udp", want.port)]));
                for subnet in &want.subnets {
                    steps.push(step(&["firewall-cmd", "--permanent", &format!("--add-rich-rule={}", rich_rule(subnet))]));
                }
            }
            steps.push(step(&["firewall-cmd", "--reload"]));
        }
        Backend::AppFirewall => {
            let tool = sys.socketfilterfw.display().to_string();
            let tool = tool.as_str();
            if want.is_some() {
                steps.push(step(&[tool, "--add", &exe]));
                steps.push(step(&[tool, "--unblockapp", &exe]));
            } else {
                steps.push(tolerant(&[tool, "--remove", &exe]));
            }
        }
        Backend::Defender => {
            steps.push(tolerant(&["netsh", "advfirewall", "firewall", "delete", "rule", &format!("name={TAG}")]));
            if let Some(want) = want {
                steps.push(step(&[
                    "netsh",
                    "advfirewall",
                    "firewall",
                    "add",
                    "rule",
                    &format!("name={TAG}"),
                    "dir=in",
                    "action=allow",
                    "protocol=UDP",
                    &format!("localport={}", want.port),
                    "remoteip=LocalSubnet",
                    &format!("program=\"{exe}\""),
                ]));
            }
        }
    }
    steps
}

/// A word as a shell reads it.
fn shell_word(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c)) {
        word.to_string()
    } else {
        crate::shell::quote(word)
    }
}

/// The steps as the one line a person types: with `sudo` in front on a system that has it and a person who is not root.
pub fn line_of(sys: &Sys, steps: &[Step]) -> String {
    let mut line = String::new();
    for (at, step) in steps.iter().enumerate() {
        if at > 0 {
            line.push_str(if steps[at - 1].tolerate { "; " } else { " && " });
        }
        let words: Vec<String> = match sys.os {
            Os::Windows => step.words.clone(),
            _ => step.words.iter().map(|w| shell_word(w)).collect(),
        };
        if sys.os != Os::Windows && !sys.root {
            line.push_str("sudo ");
        }
        line.push_str(&words.join(" "));
    }
    line
}

/// Runs the steps with the rights to change the firewall. A step that fails ends the change with what it said.
fn execute(sys: &Sys, backend: Backend, steps: &[Step]) -> Result<(), String> {
    // ufw: the rules that carry the tag, read once; a rule without the tag is not azci's and stays
    let tagged = if backend == Backend::Ufw && steps.iter().any(|s| s.only_tagged.is_some()) {
        Some(ufw_rules(&sys.run_privileged(&["ufw".to_string(), "status".to_string()]).map_err(|why| format!("ufw status: {why}"))?))
    } else {
        None
    };
    for step in steps {
        if let Some((port, source)) = &step.only_tagged {
            let ours = tagged.as_ref().is_some_and(|rules| rules.iter().any(|r| r.tagged && r.port == *port && &r.source == source));
            if !ours {
                continue;
            }
        }
        match sys.run_privileged(&step.words) {
            Ok(_) => {}
            Err(_) if step.tolerate => {}
            Err(why) => return Err(format!("{}: {why}", step.words.join(" "))),
        }
    }
    Ok(())
}

/// The text of the one question.
fn question(sys: &Sys, head: &str, verb: &str, steps: &[Step]) -> String {
    let mut text = format!("{head}\nazci can {verb} with {}:\n", if steps.len() == 1 { "this command" } else { "these commands" });
    for step in steps {
        text.push_str(&format!("  {}\n", line_of(sys, std::slice::from_ref(step))));
    }
    text.push_str(match (sys.os, sys.root) {
        (_, true) => "Do it? [Y/n] ",
        (Os::Windows, false) => "Windows asks you to allow the change. Do it? [Y/n] ",
        _ => "sudo asks for your password. Do it? [Y/n] ",
    });
    text
}

/// The question to a person: yes when the answer is empty, `y` or `yes`.
pub type Confirm<'a> = &'a mut dyn FnMut(&str) -> bool;

/// Asks on the terminal of this process.
pub fn confirm_on_terminal(text: &str) -> bool {
    eprint!("{text}");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim().to_ascii_lowercase().as_str(), "" | "y" | "yes")
}

// ---------------------------------------------------------------------------------------------------------------
// the three calls

fn open_line(backend: Backend, rule: &Rule) -> String {
    match backend {
        Backend::Ufw => format!("firewall: open for {} on {}/udp (ufw rule {TAG})", rule.subnets.join(", "), rule.port),
        Backend::Firewalld => format!("firewall: open for {} on {}/udp (firewalld service {TAG})", rule.subnets.join(", "), rule.port),
        Backend::AppFirewall => "firewall: open for incoming connections to the program azci (the macOS application firewall lists programs; it has no port or network rule)".to_string(),
        Backend::Defender => format!("firewall: open for the local subnet on {}/udp (Windows Defender Firewall rule {TAG})", rule.port),
    }
}

fn off_line(os: Os, port: u16) -> String {
    match os {
        Os::Linux => format!("firewall: ufw and firewalld are off here, so azci opens no rule; with another firewall, allow UDP port {port} from your network"),
        Os::Mac => "firewall: the macOS application firewall is off, so azci opens no rule".to_string(),
        Os::Windows => "firewall: Windows Defender Firewall is off, so azci opens no rule".to_string(),
    }
}

fn not_known(port: u16, why: &str) -> Report {
    let line = format!("firewall: azci could not find out whether one is on ({why}); when other machines cannot connect, allow UDP port {port} from your network");
    report(Level::NotKnown, None, None, vec![line])
}

fn report(level: Level, backend: Option<Backend>, rule: Option<Rule>, lines: Vec<String>) -> Report {
    Report { level, backend, rule, lines }
}

fn blocked_with(sys: &Sys, backend: Backend, want: &Rule, steps: &[Step]) -> Report {
    report(Level::Blocked, Some(backend), Some(want.clone()), vec![format!("firewall: blocked, run: {}", line_of(sys, steps))])
}

/// The rule this machine wants for the port: for the firewalls that name networks, one rule for each private network it is on.
fn want_rule(sys: &Sys, backend: Backend, port: u16) -> Result<Rule, String> {
    match backend {
        Backend::Ufw | Backend::Firewalld => {
            let subnets = sys.subnets();
            if subnets.is_empty() {
                return Err(format!(
                    "firewall: {} is on and this machine has no address in a private network (10.x.x.x, 172.16.x.x to 172.31.x.x, 192.168.x.x); azci opens UDP port {port} for such a network only, so connect to one and run azci network create NAME or azci join NAME again",
                    backend.word()
                ));
            }
            Ok(Rule { port, subnets })
        }
        Backend::AppFirewall | Backend::Defender => Ok(Rule { port, subnets: Vec::new() }),
    }
}

/// Opens the port of the listener in the firewall, when one is on and does not have the rule. `mode` says whether to ask,
/// to run without asking or only to print the command.
pub fn open(sys: &Sys, port: u16, mode: Mode, confirm: Confirm) -> Report {
    let backend = match detect(sys) {
        Firewall::On(backend) => backend,
        Firewall::Off => {
            forget(sys.home);
            return report(Level::Off, None, None, vec![off_line(sys.os, port)]);
        }
        // a rule of azci's can still be there
        Firewall::NotKnown(why) => return not_known(port, &why),
    };
    let recorded = Record::read(sys.home).filter(|r| r.backend == backend);
    let old = recorded.as_ref().and_then(|r| r.applied.clone());
    let want = match want_rule(sys, backend, port) {
        Ok(rule) => rule,
        Err(why) => {
            Record { backend, level: Level::Blocked, applied: old, wanted: None }.write(sys.home);
            return report(Level::Blocked, Some(backend), None, vec![why]);
        }
    };
    if backend == Backend::AppFirewall && mac_blocks_all(sys) {
        Record { backend, level: Level::Blocked, applied: old, wanted: Some(want.clone()) }.write(sys.home);
        return report(Level::Blocked, Some(backend), Some(want), vec!["firewall: the macOS firewall blocks all incoming connections (System Settings, Network, Firewall, Options); azci does not change that setting".to_string()]);
    }
    let seen = present(sys, backend, &want, false, false);
    let trusted = seen.is_none() && old.as_ref() == Some(&want) && recorded.as_ref().is_some_and(|r| r.level == Level::Open);
    if seen == Some(true) || trusted {
        Record { backend, level: Level::Open, applied: Some(want.clone()), wanted: None }.write(sys.home);
        let mut line = open_line(backend, &want);
        if trusted {
            line.push_str("; as azci set it, the firewall cannot be read without rights");
        }
        return report(Level::Open, Some(backend), Some(want), vec![line]);
    }
    let steps = plan(sys, backend, old.as_ref(), Some(&want));
    let go = match mode {
        Mode::No => false,
        Mode::Yes => true,
        Mode::Ask => sys.terminal && confirm(&question(sys, &format!("{} is on and does not let the machines of your network reach UDP port {port}, where the listener serves.", backend.word()), "open it", &steps)),
    };
    if !go {
        Record { backend, level: Level::Blocked, applied: old, wanted: Some(want.clone()) }.write(sys.home);
        return blocked_with(sys, backend, &want, &steps);
    }
    if let Err(why) = execute(sys, backend, &steps) {
        Record { backend, level: Level::Blocked, applied: old, wanted: Some(want.clone()) }.write(sys.home);
        let mut done = blocked_with(sys, backend, &want, &steps);
        done.lines.push(format!("firewall: the change failed: {why}"));
        return done;
    }
    if present(sys, backend, &want, true, false) == Some(false) {
        Record { backend, level: Level::Blocked, applied: old, wanted: Some(want.clone()) }.write(sys.home);
        let mut done = blocked_with(sys, backend, &want, &steps);
        done.lines.push("firewall: the commands ran, and the firewall does not list the rule".to_string());
        return done;
    }
    Record { backend, level: Level::Open, applied: Some(want.clone()), wanted: None }.write(sys.home);
    report(Level::Open, Some(backend), Some(want.clone()), vec![open_line(backend, &want)])
}

/// Takes the rule azci made out of the firewall; the rule of azci's only, the one the file `firewall` says it applied.
pub fn close(sys: &Sys, mode: Mode, confirm: Confirm) -> Report {
    let Some(record) = Record::read(sys.home) else {
        return report(Level::Off, None, None, vec![format!("firewall: no {TAG} rule is recorded on this machine")]);
    };
    let (backend, Some(applied)) = (record.backend, record.applied.clone()) else {
        forget(sys.home);
        return report(Level::Off, Some(record.backend), None, vec![format!("firewall: no {TAG} rule is recorded on this machine")]);
    };
    let steps = plan(sys, backend, Some(&applied), None);
    let go = match mode {
        Mode::No => false,
        Mode::Yes => true,
        Mode::Ask => sys.terminal && confirm(&question(sys, &format!("{} has the rule {TAG} for UDP port {}, which azci made; the listener service is gone, so the rule is not needed.", backend.word(), applied.port), "remove it", &steps)),
    };
    let still = |why: Option<String>| {
        let mut lines = vec![format!("firewall: the rule {TAG} stays open on {}/udp; remove it with: {}", applied.port, line_of(sys, &steps))];
        lines.extend(why);
        report(Level::Blocked, Some(backend), Some(applied.clone()), lines)
    };
    if !go {
        return still(None);
    }
    if let Err(why) = execute(sys, backend, &steps) {
        return still(Some(format!("firewall: the change failed: {why}")));
    }
    if present(sys, backend, &applied, true, true) == Some(true) {
        return still(Some("firewall: the commands ran, and the firewall still lists the rule".to_string()));
    }
    forget(sys.home);
    report(Level::Removed, Some(backend), Some(applied), vec![format!("firewall: removed the rule {TAG} ({})", backend.word())])
}

/// What the firewall does with the port, without a change: for `azci status`.
pub fn check(sys: &Sys, port: u16) -> Report {
    let backend = match detect(sys) {
        Firewall::On(backend) => backend,
        Firewall::Off => return report(Level::Off, None, None, vec![off_line(sys.os, port)]),
        Firewall::NotKnown(why) => return not_known(port, &why),
    };
    let want = match want_rule(sys, backend, port) {
        Ok(rule) => rule,
        Err(why) => return report(Level::Blocked, Some(backend), None, vec![why]),
    };
    let recorded = Record::read(sys.home).filter(|r| r.backend == backend);
    let old = recorded.as_ref().and_then(|r| r.applied.clone());
    match present(sys, backend, &want, false, false) {
        Some(true) => report(Level::Open, Some(backend), Some(want.clone()), vec![open_line(backend, &want)]),
        None if old.as_ref() == Some(&want) && recorded.as_ref().is_some_and(|r| r.level == Level::Open) => {
            report(Level::Open, Some(backend), Some(want.clone()), vec![format!("{}; as azci set it, the firewall cannot be read without rights", open_line(backend, &want))])
        }
        _ => {
            let steps = plan(sys, backend, old.as_ref(), Some(&want));
            blocked_with(sys, backend, &want, &steps)
        }
    }
}

#[cfg(test)]
#[path = "firewall_test.rs"]
mod tests;
