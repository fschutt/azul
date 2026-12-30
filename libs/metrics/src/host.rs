//! What a Linux machine says about itself. [`look`] reads a few files of `/proc` and asks `df`, `systemctl`, `ss` and `journalctl`, and makes
//! samples of the answers.
//!
//! It runs in two places on the server: in `azdrive monitor sample`, once a minute, and in `azlin-root` when the desktop app looks at the server
//! itself. Both give it a [`Machine`], which says how a file is read and how a program is started, so the numbers of both are the same numbers.
//! A look changes nothing. It reads the counters of the processor twice, one second apart, so it needs no memory between two looks.
//!
//! The programs are started with fixed arguments and without a shell. The only word that comes from outside is the name of a unit ([`UnitName`]).
//!
//! Every parser is a pure function of text and is tested with the text of real machines. A part that is missing or that does not read gives no
//! sample for it; the others still count.

use crate::{
    limits::Limits,
    model::{Kind, Sample},
};

/// The mail ports the Workspace looks at.
pub static MAIL_PORTS: [u16; 4] = [25, 465, 993, 443];

/// The services of a mail server: the mail server itself, and the two that bring its mail into the drive.
pub static MAIL_UNITS: [&str; 3] = ["stalwart.service", "azlin-deliver.service", "azlin-sync.service"];

/// The most mount points and interfaces one look keeps.
pub const MOUNTS_MAX: usize = 8;

/// The most services that one look reads.
pub const UNITS_MAX: usize = 16;

/// The name of a systemd unit, for example `stalwart.service`: letters, digits, `@`, `.`, `_` and `-`, at most 64, and not a `-` at the start,
/// where `systemctl` would read an option.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitName(String);

/// A text that is no name of a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoUnitName;

impl UnitName {
    /// # Errors
    ///
    /// The text is empty, too long, or holds another character.
    pub fn new(text: &str) -> Result<UnitName, NoUnitName> {
        let plain = text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'_' | b'-'));
        if plain && !text.is_empty() && text.len() <= 64 && !text.starts_with('-') {
            Ok(UnitName(text.to_string()))
        } else {
            Err(NoUnitName)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A file of the system that a look reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Paper {
    Stat,
    LoadAverage,
    Memory,
    Uptime,
    Network,
    /// Debian and Ubuntu write it when an update needs a restart.
    RestartNeeded,
}

impl Paper {
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Paper::Stat => "/proc/stat",
            Paper::LoadAverage => "/proc/loadavg",
            Paper::Memory => "/proc/meminfo",
            Paper::Uptime => "/proc/uptime",
            Paper::Network => "/proc/net/dev",
            Paper::RestartNeeded => "/var/run/reboot-required",
        }
    }
}

/// A question that a program of the system answers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Question {
    Disks,
    Inodes,
    FailedUnits,
    Unit(UnitName),
    Listening,
    /// The errors that came into the journal in the last minute.
    JournalErrors,
}

/// The file systems that are no disk.
static NO_DISKS: [&str; 5] = ["tmpfs", "devtmpfs", "squashfs", "overlay", "efivarfs"];

impl Question {
    /// The program and its arguments. Its answer is read in English, so it is started with `LC_ALL=C`.
    #[must_use]
    pub fn command(&self) -> (&'static str, Vec<&str>) {
        let df = |what| {
            let mut args = vec!["-P", what];
            args.extend(NO_DISKS.iter().flat_map(|kind| ["-x", *kind]));
            ("df", args)
        };
        match self {
            Question::Disks => df("-k"),
            Question::Inodes => df("-i"),
            Question::FailedUnits => ("systemctl", vec!["list-units", "--state=failed", "--no-legend", "--plain"]),
            Question::Unit(name) => ("systemctl", vec!["show", "-p", "LoadState,ConditionResult,ActiveState", name.as_str()]),
            Question::Listening => ("ss", vec!["-H", "-ltn"]),
            Question::JournalErrors => ("journalctl", vec!["-p", "err", "--since", "-1 min", "-q", "--no-pager"]),
        }
    }
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Well,
    WithError,
}

/// What a machine answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Got {
    Text(String),
    /// There is no such file, or no such program.
    NotThere,
    /// It is there and could not be read.
    NotKnown,
}

impl Got {
    /// What a program printed. `df` ends with an error when it cannot read one of the disks, and still prints the others: that text counts.
    #[must_use]
    pub fn printed(text: String, ended: Ended) -> Got {
        match ended {
            Ended::Well => Got::Text(text),
            Ended::WithError if text.trim().is_empty() => Got::NotKnown,
            Ended::WithError => Got::Text(text),
        }
    }

    fn text(self) -> Option<String> {
        match self {
            Got::Text(text) => Some(text),
            Got::NotThere | Got::NotKnown => None,
        }
    }
}

/// The machine that is looked at.
pub trait Machine {
    fn read(&mut self, paper: Paper) -> Got;
    /// Starts the program of [`Question::command`].
    fn ask(&mut self, question: &Question) -> Got;
    /// Waits a second.
    fn wait(&mut self);
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The jiffies of the first line of /proc/stat: `(busy, total)`. Guest time is part of user time
/// already and is not added again.
#[must_use]
pub fn cpu_counters(line: &str) -> Option<(u64, u64)> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = parts.take(8).filter_map(|p| p.parse().ok()).collect();
    if values.len() < 4 {
        return None;
    }
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    let total: u64 = values.iter().sum();
    Some((total.saturating_sub(idle), total))
}

/// The share of the CPU that was busy between two looks at /proc/stat, in percent.
#[must_use]
pub fn cpu_percent(first: &str, second: &str) -> Option<f64> {
    let (b1, t1) = cpu_counters(first.lines().next()?)?;
    let (b2, t2) = cpu_counters(second.lines().next()?)?;
    let total = t2.checked_sub(t1)?;
    if total == 0 {
        return None;
    }
    let busy = b2.saturating_sub(b1);
    Some((busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// The three load averages of /proc/loadavg.
#[must_use]
pub fn load_average(text: &str) -> Option<(f64, f64, f64)> {
    let mut parts = text.split_whitespace();
    Some((number(parts.next()?)?, number(parts.next()?)?, number(parts.next()?)?))
}

/// What /proc/meminfo says, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

/// Reads the lines of /proc/meminfo (values are kilobytes).
#[must_use]
pub fn meminfo(text: &str) -> Option<Memory> {
    let mut m = Memory::default();
    let mut found = 0;
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else { continue };
        let kb: u64 = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let bytes = kb.saturating_mul(1024);
        match key.trim() {
            "MemTotal" => {
                m.total = bytes;
                found += 1;
            }
            "MemAvailable" => {
                m.available = bytes;
                found += 1;
            }
            "SwapTotal" => m.swap_total = bytes,
            "SwapFree" => m.swap_free = bytes,
            _ => {}
        }
    }
    (found == 2 && m.total > 0).then_some(m)
}

/// The seconds since boot of /proc/uptime.
#[must_use]
pub fn uptime(text: &str) -> Option<f64> {
    number(text.split_whitespace().next()?)
}

/// One network interface's counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Iface {
    pub name: String,
    pub rx: u64,
    pub tx: u64,
}

/// The interfaces of /proc/net/dev, without the loopback and the virtual ones of containers.
#[must_use]
pub fn net_dev(text: &str) -> Vec<Iface> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else { continue };
        let name = name.trim();
        if name.is_empty() || name == "lo" || name.starts_with("veth") || name.starts_with("docker") || name.starts_with("br-") {
            continue;
        }
        let fields: Vec<u64> = rest.split_whitespace().filter_map(|f| f.parse().ok()).collect();
        if fields.len() >= 9 {
            out.push(Iface { name: name.to_string(), rx: fields[0], tx: fields[8] });
        }
        if out.len() >= MOUNTS_MAX {
            break;
        }
    }
    out
}

/// One mounted disk of `df -P -k`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub mount: String,
    pub total: u64,
    pub used: u64,
    pub available: u64,
}

impl Disk {
    /// The share of the disk in use, in percent, counted the way `df` does (used over used plus
    /// available, so the space kept for root is not counted as free).
    #[must_use]
    pub fn used_percent(&self) -> Option<f64> {
        let base = self.used.checked_add(self.available)?;
        (base > 0).then(|| self.used as f64 / base as f64 * 100.0)
    }
}

/// The disks of `df -P -k` (sizes in kilobytes). The first line is the header.
#[must_use]
pub fn df(text: &str) -> Vec<Disk> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 {
            continue;
        }
        let (Ok(total), Ok(used), Ok(available)) = (fields[1].parse::<u64>(), fields[2].parse::<u64>(), fields[3].parse::<u64>()) else { continue };
        if total == 0 {
            continue;
        }
        out.push(Disk { mount: fields[5..].join(" "), total: total.saturating_mul(1024), used: used.saturating_mul(1024), available: available.saturating_mul(1024) });
        if out.len() >= MOUNTS_MAX {
            break;
        }
    }
    out
}

/// The share of inodes in use per mount of `df -P -i`. A file system that has no inode count
/// (it prints `-`) is left out.
#[must_use]
pub fn df_inodes(text: &str) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 {
            continue;
        }
        let (Ok(total), Ok(used)) = (fields[1].parse::<u64>(), fields[2].parse::<u64>()) else { continue };
        if total == 0 {
            continue;
        }
        out.push((fields[5..].join(" "), used as f64 / total as f64 * 100.0));
        if out.len() >= MOUNTS_MAX {
            break;
        }
    }
    out
}

/// How a service stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitState {
    Runs,
    /// On its way up or down: look at it, it is not broken yet.
    Changes,
    /// It should run and does not.
    Stopped,
    /// The server has no such service, or its condition is not met (the drive is not linked): it is not meant to run.
    NotMeant,
    /// The answer does not say it.
    NotKnown,
}

/// The state in the answer to [`Question::Unit`], three lines like `LoadState=loaded`.
#[must_use]
pub fn unit_state(text: &str) -> UnitState {
    let value = |key: &str| text.lines().find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='));
    match (value("LoadState"), value("ConditionResult"), value("ActiveState")) {
        (Some("loaded"), Some("no"), _) => UnitState::NotMeant,
        (Some("loaded"), _, Some("active")) => UnitState::Runs,
        (Some("loaded"), _, Some("activating" | "reloading")) => UnitState::Changes,
        (Some("loaded"), _, Some(_)) => UnitState::Stopped,
        (Some("loaded"), _, None) | (None, _, _) => UnitState::NotKnown,
        (Some(_), _, _) => UnitState::NotMeant,
    }
}

/// The ports `ss -H -ltn` lists as listening on an address from outside (not the loopback).
#[must_use]
pub fn listening_ports(text: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // State Recv-Q Send-Q Local:Port Peer:Port
        let Some(local) = fields.get(3) else { continue };
        let Some((address, port)) = local.rsplit_once(':') else { continue };
        if address.starts_with("127.") || address == "[::1]" || address == "::1" {
            continue;
        }
        if let Ok(port) = port.parse::<u16>() {
            ports.push(port);
        }
    }
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// What to look at on a machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// Its mail ports are looked at.
    Mail,
    #[default]
    Other,
}

fn put(out: &mut Vec<Sample>, limits: &Limits, name: &str, labels: &[(&str, &str)], kind: Kind, value: f64) {
    if let Ok(sample) = Sample::new(name, labels, kind, value, limits) {
        out.push(sample);
    }
}

/// Looks at the machine once. It takes a second and as long as the programs need. A part that gives no answer gives no sample. Of `units` the first
/// [`UNITS_MAX`] are read.
#[must_use]
pub fn look(machine: &mut dyn Machine, role: Role, units: &[UnitName], limits: &Limits) -> Vec<Sample> {
    let mut out = Vec::new();
    let first = machine.read(Paper::Stat).text();
    machine.wait();
    let second = machine.read(Paper::Stat).text();
    if let Some(cpu) = first.zip(second).and_then(|(first, second)| cpu_percent(&first, &second)) {
        put(&mut out, limits, "server.cpu.pct", &[], Kind::Gauge, cpu);
    }
    if let Some((one, five, fifteen)) = machine.read(Paper::LoadAverage).text().and_then(|text| load_average(&text)) {
        put(&mut out, limits, "server.load.1m", &[], Kind::Gauge, one);
        put(&mut out, limits, "server.load.5m", &[], Kind::Gauge, five);
        put(&mut out, limits, "server.load.15m", &[], Kind::Gauge, fifteen);
    }
    if let Some(m) = machine.read(Paper::Memory).text().and_then(|text| meminfo(&text)) {
        let used = m.total.saturating_sub(m.available);
        put(&mut out, limits, "server.mem.used.pct", &[], Kind::Gauge, used as f64 / m.total as f64 * 100.0);
        put(&mut out, limits, "server.mem.avail.bytes", &[], Kind::Gauge, m.available as f64);
        if m.swap_total > 0 {
            let swap_used = m.swap_total.saturating_sub(m.swap_free);
            put(&mut out, limits, "server.swap.used.pct", &[], Kind::Gauge, swap_used as f64 / m.swap_total as f64 * 100.0);
        }
    }
    if let Some(seconds) = machine.read(Paper::Uptime).text().and_then(|text| uptime(&text)) {
        put(&mut out, limits, "server.uptime.seconds", &[], Kind::Gauge, seconds);
    }
    if let Some(text) = machine.read(Paper::Network).text() {
        for iface in net_dev(&text) {
            put(&mut out, limits, "server.net.rx.bytes", &[("iface", &iface.name)], Kind::Counter, iface.rx as f64);
            put(&mut out, limits, "server.net.tx.bytes", &[("iface", &iface.name)], Kind::Counter, iface.tx as f64);
        }
    }
    if let Some(text) = machine.ask(&Question::Disks).text() {
        for disk in df(&text) {
            if let Some(pct) = disk.used_percent() {
                put(&mut out, limits, "server.disk.used.pct", &[("mount", &disk.mount)], Kind::Gauge, pct);
            }
        }
    }
    if let Some(text) = machine.ask(&Question::Inodes).text() {
        for (mount, pct) in df_inodes(&text) {
            put(&mut out, limits, "server.disk.inodes.pct", &[("mount", &mount)], Kind::Gauge, pct);
        }
    }
    match machine.read(Paper::RestartNeeded) {
        Got::Text(_) => put(&mut out, limits, "server.reboot.needed", &[], Kind::State, 1.0),
        Got::NotThere => put(&mut out, limits, "server.reboot.needed", &[], Kind::State, 0.0),
        Got::NotKnown => {}
    }
    if let Some(text) = machine.ask(&Question::FailedUnits).text() {
        put(&mut out, limits, "server.units.failed", &[], Kind::Gauge, text.lines().count() as f64);
    }
    for unit in units.iter().take(UNITS_MAX) {
        let problem = match machine.ask(&Question::Unit(unit.clone())).text().map_or(UnitState::NotKnown, |text| unit_state(&text)) {
            UnitState::Runs => 0.0,
            UnitState::Changes => 1.0,
            UnitState::Stopped => 2.0,
            UnitState::NotMeant | UnitState::NotKnown => continue,
        };
        put(&mut out, limits, "server.unit.failed", &[("unit", unit.as_str())], Kind::State, problem);
    }
    match role {
        Role::Mail => {
            if let Some(text) = machine.ask(&Question::Listening).text() {
                let listening = listening_ports(&text);
                for port in MAIL_PORTS {
                    let closed = if listening.contains(&port) { 0.0 } else { 1.0 };
                    put(&mut out, limits, "mail.port.closed", &[("port", &port.to_string()), ("from", "server")], Kind::State, closed);
                }
            }
        }
        Role::Other => {}
    }
    if let Some(text) = machine.ask(&Question::JournalErrors).text() {
        put(&mut out, limits, "server.journal.errors", &[], Kind::Gauge, text.lines().count() as f64);
    }
    out
}
