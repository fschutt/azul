//! The machines of this network that run AzCI, found with multicast DNS (the Bonjour of macOS and the Avahi of
//! Linux speak it too). `azci node announce` tells the network what this machine is. `azci node discover` lists
//! the machines that did. `azci run` reads what was heard and says so when a machine of the network would
//! finish the job sooner. A machine is never joined by itself: `azci node add` stays an act of the owner.
//!
//! What a machine says about itself is its name, system, processor, cores, memory, the port of its ssh and the
//! version of AzCI. Never a key, a secret, a user, a path, a tool, a job or an address of a store. What is heard
//! is not trusted: every value is checked and capped, and a machine that is added by the name it announced must
//! show the key of its sshd (`--host-key`) before ssh connects to it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};

use serde_json::{json, Value};
use swarm_discovery::{Discoverer, DropGuard, IpClass, Peer};

use crate::{
    follow::Estimate,
    job::{now_ms, Job, Store},
    node::{self, Node},
    plan,
    workflow::{Arch, Os},
};

/// The service of AzCI: `_azci._udp.local.`. The other apps of ours that use multicast DNS announce another one,
/// so none of them sees the other.
const SERVICE: &str = "azci";
/// The version of the text a machine announces.
const FORMAT: &str = "1";
/// Machines kept from one listen, and in the file of what was heard.
const MOST_DEVICES: usize = 64;
/// Addresses of one machine that are looked at.
const MOST_ADDRESSES: usize = 4;
/// Pairs of one announcement that are looked at.
const MOST_PAIRS: usize = 16;
/// Bytes of one key or value that are looked at: a longer one drops the machine.
const MOST_VALUE_BYTES: usize = 64;
/// A listen of `node discover`, in seconds, and the most `--wait` may ask for.
const LISTEN_S: u64 = 3;
const MOST_LISTEN_S: u64 = 30;
/// How often `node announce` writes what it heard.
const ANNOUNCE_ROUND_S: u64 = 5;
/// The file of what was heard may not be larger than this.
const CACHE_MOST_BYTES: u64 = 64 * 1024;
/// A machine heard longer ago than this is not suggested any more.
const FRESH_MS: u64 = 15 * 60 * 1000;
/// The ports `node announce` looks for an sshd on, this machine's own, when `--ssh-port` does not say.
const SSH_PORT: u16 = 22;

/// What a machine announces about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub name: String,
    pub os: Os,
    pub arch: Arch,
    pub cores: u32,
    pub memory_mb: u64,
    /// The port its sshd answers on, 0 when none did.
    pub ssh: u16,
    pub azci: String,
}

/// One machine as the network showed it: the pairs of its text, and where it was seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sighting {
    pub name: String,
    pub addrs: Vec<IpAddr>,
    pub pairs: Vec<(String, String)>,
}

/// A machine that announced, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub announced: Announcement,
    pub address: IpAddr,
    pub seen_ms: u64,
}

/// Where the sightings come from: the network, or a made-up list in a test.
pub trait Source {
    /// The machines in sight after listening `wait` more.
    fn listen(&mut self, wait: Duration) -> Result<Vec<Sighting>, String>;
}

/// `a-z`, `0-9` and `-`, as one label of a DNS name.
fn valid_label(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The name of a machine as one label: `Felix-MBP.local` is `felix-mbp`.
pub fn label_of(hostname: &str) -> Option<String> {
    let first = hostname.trim().split('.').next().unwrap_or("");
    let label: String = first
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .take(63)
        .collect();
    let label = label.trim_matches('-').to_string();
    valid_label(&label).then_some(label)
}

fn plain_text(value: &str) -> bool {
    !value.is_empty() && value.len() <= MOST_VALUE_BYTES && value.chars().all(|c| c.is_ascii_graphic())
}

impl Announcement {
    /// This machine. The tool cache is not read: an announcement says what the machine is, not what it holds.
    pub fn of_this_machine(name: String, ssh: u16) -> Announcement {
        Announcement {
            name,
            os: plan::this_os(),
            arch: plan::this_arch(),
            cores: thread::available_parallelism().map_or(1, usize::from) as u32,
            memory_mb: plan::memory_mb(),
            ssh,
            azci: crate::update::build(),
        }
    }

    /// The text that goes on the network.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let pair = |key: &str, value: String| (key.to_string(), value);
        vec![
            pair("v", FORMAT.to_string()),
            pair("os", plan::os_name(self.os).to_string()),
            pair("arch", plan::arch_name(self.arch).to_string()),
            pair("cores", self.cores.to_string()),
            pair("mem", self.memory_mb.to_string()),
            pair("ssh", self.ssh.to_string()),
            pair("azci", self.azci.clone()),
        ]
    }

    /// What a machine of that name announced. A text that is not ours, or whose values are not plain, is an error that
    /// says why; a key that is not known is left out.
    pub fn parse(name: &str, pairs: &[(String, String)]) -> Result<Announcement, String> {
        if !valid_label(name) {
            return Err("its name is not a plain label (a-z, 0-9, -)".to_string());
        }
        let mut found: BTreeMap<&str, &str> = BTreeMap::new();
        for (key, value) in pairs.iter().take(MOST_PAIRS) {
            if key.len() > MOST_VALUE_BYTES || !plain_text(value) {
                return Err(format!("the value of {:?} is not plain text of at most {MOST_VALUE_BYTES} bytes", key.chars().take(16).collect::<String>()));
            }
            found.entry(key.as_str()).or_insert(value.as_str());
        }
        let get = |key: &str| found.get(key).copied().ok_or_else(|| format!("the announcement has no {key}"));
        if get("v")? != FORMAT {
            return Err(format!("the announcement is of format {:?}, this AzCI reads {FORMAT:?}", get("v")?));
        }
        let number = |key: &str, most: u64| -> Result<u64, String> {
            let value = get(key)?;
            value.parse::<u64>().ok().filter(|n| *n <= most).ok_or_else(|| format!("{key}={value:?} is not a number up to {most}"))
        };
        let os = plan::os_of(get("os")?).ok_or_else(|| format!("os={:?} is not a system it knows", get("os").unwrap_or("")))?;
        let arch = plan::arch_of(get("arch")?).ok_or_else(|| format!("arch={:?} is not a processor it knows", get("arch").unwrap_or("")))?;
        let azci = get("azci")?;
        if !azci.chars().all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c)) {
            return Err(format!("azci={azci:?} is not a version"));
        }
        Ok(Announcement {
            name: name.to_string(),
            os,
            arch,
            cores: u32::try_from(number("cores", 4096)?).unwrap_or(0).max(1),
            memory_mb: number("mem", 16 * 1024 * 1024)?,
            ssh: u16::try_from(number("ssh", 65_535)?).unwrap_or(0),
            azci: azci.to_string(),
        })
    }

    /// Can `azci node add` make a node of it? Linux on x64 or arm64, with an sshd.
    pub fn is_node(&self) -> bool {
        self.os == Os::Linux && matches!(self.arch, Arch::X64 | Arch::Arm64) && self.ssh != 0
    }
}

fn usable(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(a) => !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || a.is_broadcast()),
        IpAddr::V6(_) => false,
    }
}

impl Device {
    pub fn name(&self) -> &str {
        &self.announced.name
    }

    /// A machine in sight, checked: the first address that can be used, the text parsed.
    pub fn from_sighting(sighting: &Sighting, now_ms: u64) -> Result<Device, String> {
        let address = sighting
            .addrs
            .iter()
            .take(MOST_ADDRESSES)
            .copied()
            .find(|a| usable(*a))
            .ok_or("it gave no address that can be used")?;
        let announced = Announcement::parse(&sighting.name, &sighting.pairs)?;
        Ok(Device { announced, address, seen_ms: now_ms })
    }

    fn to_json(&self) -> Value {
        let txt: BTreeMap<String, String> = self.announced.pairs().into_iter().collect();
        json!({ "name": self.name(), "address": self.address.to_string(), "seen_ms": self.seen_ms, "txt": txt })
    }

    fn from_json(entry: &Value) -> Result<Device, String> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).ok_or_else(|| format!("no {key}"));
        let pairs: Vec<(String, String)> = entry
            .get("txt")
            .and_then(Value::as_object)
            .ok_or("no txt")?
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect();
        let address: IpAddr = text("address")?.parse().map_err(|_| "no address".to_string())?;
        let announced = Announcement::parse(text("name")?, &pairs)?;
        let seen_ms = entry.get("seen_ms").and_then(Value::as_u64).ok_or("no seen_ms")?;
        Ok(Device { announced, address, seen_ms })
    }
}

/// The machines of some sightings, sorted by name, and what was wrong with the others, one line each. At most
/// `MOST_DEVICES` are kept.
pub fn devices_of(sightings: &[Sighting], now_ms: u64) -> (Vec<Device>, Vec<String>) {
    let mut devices: BTreeMap<String, Device> = BTreeMap::new();
    let mut told = Vec::new();
    for sighting in sightings {
        match Device::from_sighting(sighting, now_ms) {
            Ok(device) => {
                devices.entry(device.name().to_string()).or_insert(device);
            }
            Err(why) => told.push(format!("{}: {why}", sighting.name.chars().take(63).collect::<String>())),
        }
    }
    if devices.len() > MOST_DEVICES {
        told.push(format!("{} machines answered, the first {MOST_DEVICES} are kept", devices.len()));
        let keep: BTreeSet<String> = devices.keys().take(MOST_DEVICES).cloned().collect();
        devices.retain(|name, _| keep.contains(name));
    }
    (devices.into_values().collect(), told)
}

// ---------------------------------------------------------------------------------------------------------------
// the file of what was heard

fn cache_file(store: &Store) -> PathBuf {
    store.root.join("lan").join("seen.json")
}

/// The machines heard in the last 15 minutes. No file is no machines. A file that is too large or damaged is an
/// error that says so, and the machines of the file are not used.
pub fn load(store: &Store, now_ms: u64) -> Result<Vec<Device>, String> {
    let path = cache_file(store);
    let Ok(meta) = fs::metadata(&path) else { return Ok(Vec::new()) };
    if meta.len() > CACHE_MOST_BYTES {
        return Err(format!("{} is over {} KiB: it is not read", path.display(), CACHE_MOST_BYTES / 1024));
    }
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let entries = value.get("devices").and_then(Value::as_array).ok_or_else(|| format!("{}: no list of devices", path.display()))?;
    Ok(entries
        .iter()
        .filter_map(|entry| Device::from_json(entry).ok())
        .filter(|d| now_ms.saturating_sub(d.seen_ms) <= FRESH_MS)
        .take(MOST_DEVICES)
        .collect())
}

/// What was heard now over what was heard before: a machine heard again is the new one, a machine not heard again
/// stays until it is 15 minutes old.
pub fn merge(before: Vec<Device>, now: Vec<Device>, now_ms: u64) -> Vec<Device> {
    let mut by_name: BTreeMap<String, Device> = before
        .into_iter()
        .filter(|d| now_ms.saturating_sub(d.seen_ms) <= FRESH_MS)
        .map(|d| (d.name().to_string(), d))
        .collect();
    for device in now {
        by_name.insert(device.name().to_string(), device);
    }
    let mut all: Vec<Device> = by_name.into_values().collect();
    all.sort_by_key(|d| std::cmp::Reverse(d.seen_ms));
    all.truncate(MOST_DEVICES);
    all.sort_by(|a, b| a.name().cmp(b.name()));
    all
}

/// Written beside and renamed: a reader never sees half a file.
pub fn save(store: &Store, devices: &[Device]) -> Result<(), String> {
    let path = cache_file(store);
    let folder = path.parent().ok_or("no folder")?;
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let entries: Vec<Value> = devices.iter().take(MOST_DEVICES).map(Device::to_json).collect();
    let text = serde_json::to_string(&json!({ "v": 1, "devices": entries })).map_err(|e| e.to_string())?;
    let part = folder.join("seen.json.part");
    fs::write(&part, text).map_err(|e| format!("{}: {e}", part.display()))?;
    fs::rename(&part, &path).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------------------------------------------
// off

/// Is the LAN on? `AZCI_LAN=off` (or `0`, `false`) says no, `on` says yes; else `[lan] off = true` in `ci.toml` of
/// the AzCI folder. Off: no announcement, no hint, no discovery.
pub fn enabled(store: &Store, variable: Option<&str>) -> bool {
    match variable {
        Some("off" | "0" | "false") => return false,
        Some("on" | "1" | "true") => return true,
        _ => {}
    }
    let Ok(text) = fs::read_to_string(store.root.join("ci.toml")) else { return true };
    let Ok(table) = text.parse::<toml::Table>() else { return true };
    let off = table.get("lan").and_then(toml::Value::as_table).and_then(|t| t.get("off")).and_then(toml::Value::as_bool);
    off != Some(true)
}

fn off_message() -> String {
    "the LAN is off here (AZCI_LAN=off, or [lan] off = true in ci.toml): nothing is announced, heard or suggested".to_string()
}

// ---------------------------------------------------------------------------------------------------------------
// the hint of `azci run`

/// Seconds the job takes when it runs, and seconds until it is done here, with the jobs that stand in front of it. A job
/// of a command that never passed has no number.
pub fn here_seconds(estimate: &Estimate) -> Option<(u64, u64)> {
    let run_s = (estimate.eta_min? * 60.0).round() as u64;
    let slots = (estimate.slots as usize).max(1);
    let rounds = if estimate.position >= slots { (estimate.position + 1 - slots).div_ceil(slots) } else { 0 };
    Some((run_s, run_s * (rounds as u64 + 1)))
}

/// Is a machine already a node? By its name, or by the host of its login.
fn joined(device: &Device, nodes: &[Node]) -> Option<String> {
    let address = device.address.to_string();
    nodes
        .iter()
        .find(|n| {
            let host = n.login.split_once('@').map_or("", |(_, host)| host);
            n.name == device.name() || host == device.name() || host == address
        })
        .map(|n| n.name.clone())
}

pub struct Suggestion {
    pub device: Device,
    pub here_s: u64,
    pub there_s: u64,
}

/// The machine of the network that would finish a job sooner, by the rule of the cloud overflow of the planner: where
/// the job waits longer than 60 seconds and more than twice as long as it would there. The machine is assumed idle and
/// as fast as this one. Most cores first. A machine that `node add` cannot use, or is a node already, is not suggested.
pub fn suggest(devices: &[Device], nodes: &[Node], run_s: u64, here_s: u64) -> Option<Suggestion> {
    if !plan::spills(here_s, run_s) {
        return None;
    }
    devices
        .iter()
        .filter(|d| d.announced.is_node() && joined(d, nodes).is_none())
        .max_by(|a, b| a.announced.cores.cmp(&b.announced.cores).then_with(|| b.name().cmp(a.name())))
        .map(|device| Suggestion { device: device.clone(), here_s, there_s: run_s })
}

/// `45 s`, `12 min`
fn duration_text(seconds: u64) -> String {
    if seconds < 90 {
        format!("{seconds} s")
    } else {
        format!("{} min", (seconds + 30) / 60)
    }
}

/// The text of the hint, after a job was started. Every number is model output and says so.
pub fn hint_text(suggestion: &Suggestion, estimate: &Estimate) -> String {
    let device = &suggestion.device;
    let ahead = match estimate.position {
        0 => String::new(),
        n => format!("{n} jobs run ahead of this one: "),
    };
    let memory = (device.announced.memory_mb + 512) >> 10;
    format!(
        "AzCI: {ahead}about {} here, about {} on {} ({}, {} cores, {memory} GB), which runs AzCI on this network.\n\
         AzCI: model output: {}; {} is assumed idle and as fast as this machine; nothing was sent there.\n\
         AzCI: to use it, once: azci node add <user>@{} --lan --host-key SHA256:... --key <file>   (the key of its sshd: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub, run there). All of them: azci node discover",
        duration_text(suggestion.here_s),
        duration_text(suggestion.there_s),
        device.name(),
        device.address,
        device.announced.cores,
        estimate.basis,
        device.name(),
        device.name(),
    )
}

/// The hint for a job that was just started, or nothing. It only reads the file of what was heard: no packet goes out.
pub fn hint(store: &Store, job: &Job, variable: Option<&str>) -> Option<String> {
    let cores = thread::available_parallelism().map_or(1, usize::from) as u32;
    hint_with(store, job, variable, (cores / plan::JOB_CORES).max(1), now_ms())
}

/// The same for a machine that runs `slots` jobs at once.
pub fn hint_with(store: &Store, job: &Job, variable: Option<&str>, slots: u32, now_ms: u64) -> Option<String> {
    if !enabled(store, variable) {
        return None;
    }
    let devices = match load(store, now_ms) {
        Ok(devices) => devices,
        Err(why) => {
            eprintln!("AzCI: lan: {why}");
            return None;
        }
    };
    if !devices.iter().any(|d| d.announced.is_node()) {
        return None;
    }
    let estimate = crate::follow::estimate(store, job, "here", slots);
    let (run_s, here_s) = here_seconds(&estimate)?;
    let suggestion = suggest(&devices, &nodes_of(store), run_s, here_s)?;
    Some(hint_text(&suggestion, &estimate))
}

/// The lines `azci help` shows when this feature is built: the hint under `run`, the commands under `node`.
pub fn help(base: &str) -> String {
    const AFTER_RUN: &str = "                                     before the job starts, so that it is not compiled here\n";
    const RUN_LINES: &str = "                                     When this machine would make you wait, and a machine of this network\n\
                             \x20                                    that runs AzCI would not, a line says so (what `node announce` told\n\
                             \x20                                    this one; model output); nothing is joined by itself\n";
    const AFTER_NODE: &str = "  azci node ls                       the nodes, the azci each one runs, and why one was last lost\n";
    const NODE_LINES: &str = "  azci node add <user@name> --lan --host-key SHA256:... --key <file>\n\
                              \x20                                    the machine is found by the name it announced; the key of its sshd must\n\
                              \x20                                    be the one given, because what a machine announces is not trusted\n\
                              \x20 azci node discover [--wait S] [--json]\n\
                              \x20                                    the machines of this network that announce AzCI, and whether `node add`\n\
                              \x20                                    can reach them (3 s of listening, at most 30)\n\
                              \x20 azci node announce [--name N] [--ssh-port P]\n\
                              \x20                                    tell this network what this machine is, until stopped: name, system,\n\
                              \x20                                    cores, memory, port of its ssh. No key, no secret, no job\n";
    const BEFORE_HOME: &str = "AZCI_HOME: where the jobs are kept.";
    const HOME_LINE: &str = "AZCI_LAN=off (or [lan] off = true in ci.toml of AZCI_HOME): no announcement, no hint, no discovery.\n";
    base.replacen(AFTER_RUN, &format!("{AFTER_RUN}{RUN_LINES}"), 1)
        .replacen(AFTER_NODE, &format!("{AFTER_NODE}{NODE_LINES}"), 1)
        .replacen(BEFORE_HOME, &format!("{HOME_LINE}{BEFORE_HOME}"), 1)
}

// ---------------------------------------------------------------------------------------------------------------
// `node discover`

/// Why `node add` can or cannot use a machine, and whether it can. `answers`: its ssh port answered from here just now.
pub fn verdict(device: &Device, answers: bool, nodes: &[Node]) -> (bool, String) {
    if let Some(name) = joined(device, nodes) {
        return (false, format!("already a node: {name}"));
    }
    let a = &device.announced;
    if !(a.os == Os::Linux && matches!(a.arch, Arch::X64 | Arch::Arm64)) {
        return (false, "no: a node is Linux on x64 or arm64".to_string());
    }
    if a.ssh == 0 {
        return (false, "no: its sshd did not answer when it announced".to_string());
    }
    if !answers {
        return (false, format!("no: port {} does not answer from here", a.ssh));
    }
    (true, "yes".to_string())
}

/// On a Mac the system asks once for the permission "Local Network" for the terminal that starts the program. Without it nothing is
/// sent to the multicast address and nothing is heard.
fn local_network_note(mac: bool) -> &'static str {
    if mac {
        ". On a Mac (macOS 15) the terminal that runs azci needs the permission Local Network once (System Settings, Privacy & Security): without it nothing is sent to 224.0.0.251:5353 and nothing is heard"
    } else {
        ""
    }
}

/// The table, or the JSON, of `node discover`.
pub fn discover_text(devices: &[Device], answers: &dyn Fn(&Device) -> bool, nodes: &[Node], json: bool, waited_s: u64) -> String {
    if json {
        let list: Vec<Value> = devices
            .iter()
            .map(|d| {
                let (can, why) = verdict(d, answers(d), nodes);
                let a = &d.announced;
                json!({
                    "name": d.name(), "os": plan::os_name(a.os), "arch": plan::arch_name(a.arch), "cores": a.cores,
                    "memory_mb": a.memory_mb, "address": d.address.to_string(), "ssh": a.ssh, "azci": a.azci,
                    "node_add": can, "why": why,
                })
            })
            .collect();
        return serde_json::to_string(&list).unwrap_or_default();
    }
    if devices.is_empty() {
        return format!(
            "no machine answered in {waited_s} s. On each one: azci node announce. Some networks block multicast (guest Wi-Fi, a VPN, \
             a switch with client isolation){}; `azci node add <user>@<address> --key <file>` works there all the same",
            local_network_note(cfg!(target_os = "macos"))
        );
    }
    let mut text = String::from("name             os       arch   cores  memory   address          ssh   azci    node add");
    for d in devices {
        let (_, why) = verdict(d, answers(d), nodes);
        let a = &d.announced;
        let ssh = if a.ssh == 0 { "-".to_string() } else { a.ssh.to_string() };
        text.push_str(&format!(
            "\n{:<16} {:<8} {:<6} {:>5}  {:>4} GB  {:<15}  {:<4}  {:<6}  {why}",
            d.name(),
            plan::os_name(a.os),
            plan::arch_name(a.arch),
            a.cores,
            (a.memory_mb + 512) >> 10,
            d.address.to_string(),
            ssh,
            a.azci,
        ));
    }
    text
}

/// Does the ssh port of the machine answer? One connection, one second.
fn ssh_answers(device: &Device) -> bool {
    let port = device.announced.ssh;
    port != 0 && TcpStream::connect_timeout(&SocketAddr::new(device.address, port), Duration::from_secs(1)).is_ok()
}

fn nodes_of(store: &Store) -> Vec<Node> {
    node::names(store).iter().filter_map(|name| Node::load(store, name).ok()).collect()
}

/// A listen: what the source shows, the file of what was heard brought up to date, the lines to say.
pub fn listen_once(store: &Store, source: &mut dyn Source, wait: Duration, now_ms: u64) -> Result<(Vec<Device>, Vec<String>), String> {
    let sightings = source.listen(wait)?;
    let (devices, told) = devices_of(&sightings, now_ms);
    let before = match load(store, now_ms) {
        Ok(before) => before,
        Err(why) => {
            eprintln!("AzCI: lan: {why}");
            Vec::new()
        }
    };
    save(store, &merge(before, devices.clone(), now_ms))?;
    Ok((devices, told))
}

/// `azci node discover [--wait S] [--json]`
pub fn discover(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci node discover [--wait SECONDS (1 to 30)] [--json]";
    let (mut wait_s, mut json) = (LISTEN_S, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--wait" => {
                let value = args.next().ok_or(USAGE)?;
                let asked: u64 = value.parse().map_err(|_| USAGE.to_string())?;
                wait_s = asked.clamp(1, MOST_LISTEN_S);
                if wait_s != asked {
                    eprintln!("AzCI: lan: --wait {asked} is out of range, listening {wait_s} s");
                }
            }
            _ => return Err(USAGE.to_string()),
        }
    }
    if !enabled(store, std::env::var("AZCI_LAN").ok().as_deref()) {
        return Err(off_message());
    }
    let mut source = Mdns::start(None)?;
    let (devices, told) = listen_once(store, &mut source, Duration::from_secs(wait_s), now_ms())?;
    for line in told {
        eprintln!("AzCI: lan: {line}");
    }
    // one thread for each machine: a machine that does not answer costs one second, not one for each
    let answers: BTreeMap<String, bool> = thread::scope(|scope| {
        let asked: Vec<_> = devices.iter().map(|d| (d.name().to_string(), scope.spawn(|| ssh_answers(d)))).collect();
        asked.into_iter().map(|(name, handle)| (name, handle.join().unwrap_or(false))).collect()
    });
    let text = discover_text(&devices, &|d| answers.get(d.name()).copied().unwrap_or(false), &nodes_of(store), json, wait_s);
    crate::say(&text);
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// `node announce`

/// One round of `node announce`: listen, write what was heard, say what is new. `known` holds the names said before.
pub fn announce_round(
    store: &Store,
    source: &mut dyn Source,
    wait: Duration,
    now_ms: u64,
    known: &mut BTreeSet<String>,
    told_before: &mut BTreeSet<String>,
) -> Result<Vec<String>, String> {
    let (devices, told) = listen_once(store, source, wait, now_ms)?;
    let mut lines = Vec::new();
    for line in told {
        if told_before.insert(line.clone()) {
            lines.push(format!("AzCI: lan: {line}"));
        }
    }
    for device in devices {
        if known.insert(device.name().to_string()) {
            let a = &device.announced;
            lines.push(format!(
                "heard {}: {} {}, {} cores, {} GB, {}{}",
                device.name(),
                plan::os_name(a.os),
                plan::arch_name(a.arch),
                a.cores,
                (a.memory_mb + 512) >> 10,
                device.address,
                if a.is_node() { ", can be a node" } else { "" },
            ));
        }
    }
    Ok(lines)
}

/// The address of this machine on the network its traffic to the LAN leaves by. A UDP socket that is connected
/// sends nothing; it only asks the routing table.
fn own_address() -> Option<Ipv4Addr> {
    for probe in ["224.0.0.251:5353", "192.0.2.1:9"] {
        let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else { continue };
        if socket.connect(probe).is_err() {
            continue;
        }
        if let Ok(SocketAddr::V4(address)) = socket.local_addr() {
            if usable(IpAddr::V4(*address.ip())) {
                return Some(*address.ip());
            }
        }
    }
    None
}

fn hostname() -> Option<String> {
    let out = Command::new("hostname").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `azci node announce [--name N] [--ssh-port P]`: until it is stopped.
pub fn announce(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci node announce [--name N] [--ssh-port P]";
    let (mut name, mut ssh_port) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--name" => name = Some(args.next().ok_or(USAGE)?.clone()),
            "--ssh-port" => ssh_port = Some(args.next().ok_or(USAGE)?.parse::<u16>().map_err(|_| USAGE.to_string())?),
            _ => return Err(USAGE.to_string()),
        }
    }
    if !enabled(store, std::env::var("AZCI_LAN").ok().as_deref()) {
        return Err(off_message());
    }
    let name = match name {
        Some(name) if valid_label(&name) => name,
        Some(name) => return Err(format!("{name:?} cannot be a name on the network: use a-z, 0-9, - (at most 63)")),
        None => hostname().as_deref().and_then(label_of).ok_or("the name of this machine is not a plain label: say one with --name")?,
    };
    // the sshd of this machine answers on its own port or it does not
    let ssh = match ssh_port {
        Some(port) => port,
        None if TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], SSH_PORT)), Duration::from_millis(300)).is_ok() => SSH_PORT,
        None => 0,
    };
    let address = own_address().ok_or("this machine has no network address to announce")?;
    let announcement = Announcement::of_this_machine(name, ssh);
    let mut source = Mdns::start(Some((&announcement, address)))?;
    crate::say(&format!(
        "announcing {} on this network: {} {}, {} cores, {} GB, ssh {}, at {address}. Stop it with Ctrl-C",
        announcement.name,
        plan::os_name(announcement.os),
        plan::arch_name(announcement.arch),
        announcement.cores,
        (announcement.memory_mb + 512) >> 10,
        if ssh == 0 { "not answering".to_string() } else { ssh.to_string() },
    ));
    let (mut known, mut told) = (BTreeSet::new(), BTreeSet::new());
    loop {
        for line in announce_round(store, &mut source, Duration::from_secs(ANNOUNCE_ROUND_S), now_ms(), &mut known, &mut told)? {
            crate::say(&line);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the network

/// What `swarm-discovery` heard. One thread with its own runtime; nothing happens between two calls of `listen`.
pub struct Mdns {
    // the discovery stops before its runtime goes
    _guard: DropGuard,
    runtime: tokio::runtime::Runtime,
    heard: Arc<Mutex<Heard>>,
}

#[derive(Default)]
struct Heard {
    by_name: BTreeMap<String, Sighting>,
    refused: usize,
}

fn sighting_of(name: &str, peer: &Peer) -> Sighting {
    let mut addrs: Vec<IpAddr> = Vec::new();
    for (address, _) in peer.addrs() {
        if !addrs.contains(address) && addrs.len() < MOST_ADDRESSES {
            addrs.push(*address);
        }
    }
    let pairs = peer
        .txt_attributes()
        .filter_map(|(key, value)| Some((key.to_string(), value?.to_string())))
        .take(MOST_PAIRS)
        .collect();
    Sighting { name: name.to_string(), addrs, pairs }
}

impl Mdns {
    /// Starts listening, and announcing when `own` is given. A machine that only listens asks often (every 0.7 s) so that
    /// a short listen is enough; one that announces asks every 10 s.
    pub fn start(own: Option<(&Announcement, Ipv4Addr)>) -> Result<Mdns, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("multicast DNS: {e}"))?;
        let heard = Arc::new(Mutex::new(Heard::default()));
        let peer_id = own.map_or_else(|| format!("azci-{}", std::process::id()), |(a, _)| a.name.clone());
        let base = if own.is_some() {
            Discoverer::new(SERVICE.to_string(), peer_id.clone())
        } else {
            Discoverer::new_interactive(SERVICE.to_string(), peer_id.clone())
        };
        let into = Arc::clone(&heard);
        let mut discoverer = base.with_ip_class(IpClass::V4Only).with_callback(move |name, peer| {
            if name == peer_id {
                return;
            }
            let mut heard = into.lock().unwrap_or_else(PoisonError::into_inner);
            if peer.is_expiry() {
                heard.by_name.remove(name);
            } else if heard.by_name.len() < MOST_DEVICES || heard.by_name.contains_key(name) {
                heard.by_name.insert(name.to_string(), sighting_of(name, peer));
            } else {
                heard.refused += 1;
            }
        });
        if let Some((announcement, address)) = own {
            let port = if announcement.ssh == 0 { SSH_PORT } else { announcement.ssh };
            discoverer = discoverer
                .with_addrs(port, [IpAddr::V4(address)])
                .with_txt_attributes(announcement.pairs().into_iter().map(|(k, v)| (k, Some(v))))
                .map_err(|e| format!("the announcement: {e}"))?;
        }
        let guard = discoverer
            .spawn(runtime.handle())
            .map_err(|e| format!("multicast DNS is not available here: {e}. `azci node add <user>@<address> --key <file>` does not need it"))?;
        Ok(Mdns { _guard: guard, runtime, heard })
    }
}

impl Source for Mdns {
    fn listen(&mut self, wait: Duration) -> Result<Vec<Sighting>, String> {
        // the timer is made inside the runtime: outside it there is no reactor to make it with
        self.runtime.block_on(async { tokio::time::sleep(wait).await });
        let heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        if heard.refused > 0 {
            eprintln!("AzCI: lan: more than {MOST_DEVICES} machines answered, {} were left out", heard.refused);
        }
        Ok(heard.by_name.values().cloned().collect())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// `node add --lan`

/// The machine of this name, listened for now: a name from an old file is never taken.
pub fn resolve(source: &mut dyn Source, name: &str, wait: Duration, now_ms: u64) -> Result<Device, String> {
    let sightings = source.listen(wait)?;
    let (devices, _) = devices_of(&sightings, now_ms);
    let device = devices
        .into_iter()
        .find(|d| d.name() == name)
        .ok_or_else(|| format!("no machine called {name:?} answered in {} s: is `azci node announce` running there? `azci node discover` lists who does", wait.as_secs()))?;
    if !device.announced.is_node() {
        return Err(format!(
            "{name} announced, and a node must be Linux on x64 or arm64 with an sshd (it is {} {}, ssh {})",
            plan::os_name(device.announced.os),
            plan::arch_name(device.announced.arch),
            device.announced.ssh,
        ));
    }
    Ok(device)
}

/// `SHA256:` and the 43 characters of an unpadded base64, as `ssh-keygen -l` prints a key.
pub fn valid_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:")
        .is_some_and(|rest| rest.len() == 43 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'))
}

/// The fingerprint in the answer of `ssh-keygen -lf -`: `256 SHA256:… host (ED25519)`.
pub fn fingerprint_in(answer: &str) -> Option<&str> {
    answer.split_whitespace().find(|w| valid_fingerprint(w))
}

/// The line of `ssh-keyscan`'s answer whose key has this fingerprint.
pub fn matching_line<'a>(scan: &'a str, fingerprint_of: &dyn Fn(&str) -> Option<String>, wanted: &str) -> Option<&'a str> {
    scan.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .find(|line| fingerprint_of(line).is_some_and(|f| f == wanted))
}

/// Writes the key with the fingerprint `wanted` into `known_hosts` before ssh connects, so that ssh checks the machine
/// against it and the name or address that was heard on the network is not trusted for it.
pub fn seed_known_hosts(
    known_hosts: &Path,
    scan: &dyn Fn() -> Result<String, String>,
    fingerprint_of: &dyn Fn(&str) -> Option<String>,
    wanted: &str,
) -> Result<(), String> {
    if !valid_fingerprint(wanted) {
        return Err(format!("--host-key {wanted:?} is not SHA256: and 43 characters, as ssh-keygen -lf prints it"));
    }
    let answer = scan()?;
    let line = matching_line(&answer, fingerprint_of, wanted)
        .ok_or("the machine shows no key with that fingerprint: it is not the machine you meant, or the fingerprint is of another key")?;
    let before = fs::read_to_string(known_hosts).unwrap_or_default();
    if before.lines().any(|l| l == line) {
        return Ok(());
    }
    if let Some(folder) = known_hosts.parent() {
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let mut file = fs::OpenOptions::new().create(true).append(true).open(known_hosts).map_err(|e| format!("{}: {e}", known_hosts.display()))?;
    let newline = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
    write!(file, "{newline}{line}\n").map_err(|e| format!("{}: {e}", known_hosts.display()))
}

fn keyscan(host: &str, port: u16) -> Result<String, String> {
    let out = Command::new("ssh-keyscan")
        .args(["-T", "5", "-p", &port.to_string(), host])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("ssh-keyscan: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(format!("ssh-keyscan got no key from {host}:{port}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn keygen_fingerprint(line: &str) -> Option<String> {
    let mut child = Command::new("ssh-keygen").args(["-lf", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(format!("{line}\n").as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    fingerprint_in(&String::from_utf8_lossy(&out.stdout)).map(str::to_string)
}

/// `--host-key`: the key with that fingerprint is put into `~/.ssh/known_hosts` for the host.
pub fn trust_host_key(host: &str, port: u16, fingerprint: &str) -> Result<(), String> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    #[cfg(windows)]
    let home = home.or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()));
    let home = home.ok_or("HOME is not set: ssh keeps known_hosts there")?;
    let known_hosts = PathBuf::from(home).join(".ssh").join("known_hosts");
    seed_known_hosts(&known_hosts, &|| keyscan(host, port), &keygen_fingerprint, fingerprint)
}

/// The target of `node add` with `--lan` and `--host-key`: the login with the address of the machine that announced
/// that name, its port, the name the node gets by default, and its key written into `known_hosts`.
pub fn target(login: &str, port: u16, by_name: bool, host_key: Option<&str>, store: &Store) -> Result<(String, u16, Option<String>), String> {
    if !by_name {
        if let Some(fingerprint) = host_key {
            let host = login.split_once('@').map_or(login, |(_, h)| h);
            trust_host_key(host, port, fingerprint)?;
        }
        return Ok((login.to_string(), port, None));
    }
    let fingerprint = host_key.ok_or("--lan needs --host-key SHA256:...: what a machine announces is not trusted, its key is (on that machine: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub)")?;
    if !valid_fingerprint(fingerprint) {
        return Err(format!("--host-key {fingerprint:?} is not SHA256: and 43 characters, as ssh-keygen -lf prints it"));
    }
    if !enabled(store, std::env::var("AZCI_LAN").ok().as_deref()) {
        return Err(off_message());
    }
    let (user, name) = login.split_once('@').ok_or("user@name")?;
    let mut source = Mdns::start(None)?;
    let device = resolve(&mut source, name, Duration::from_secs(LISTEN_S), now_ms())?;
    // a port in the target wins; else the one the machine announced
    let port = if port == SSH_PORT { device.announced.ssh } else { port };
    let host = device.address.to_string();
    trust_host_key(&host, port, fingerprint)?;
    Ok((format!("{user}@{host}"), port, Some(device.name().to_string())))
}

#[cfg(test)]
#[path = "lan_test.rs"]
mod tests;
