//! What a Linux machine says about itself: one shell script ([`script`]) prints the plain text of
//! /proc, `df`, `systemctl` and `ss` between markers, and [`parse`] turns that text into samples.
//!
//! The same script runs in two places: on the server from the timer of `azdrive monitor sample`,
//! and from the desktop app over SSH when the app looks at a server itself. So the numbers of both
//! are the same numbers. The script changes nothing and needs no privilege. It looks twice at the
//! CPU counters one second apart, so the CPU load needs no memory between two runs.
//!
//! Every parser is a pure function of text and is tested with the text of real machines. A part
//! that is missing or that does not read gives no sample for it; the others still count.

use std::collections::BTreeMap;

use crate::{
    limits::Limits,
    model::{Kind, Sample},
};

/// The mail ports the Workspace looks at.
pub static MAIL_PORTS: [u16; 4] = [25, 465, 993, 443];

/// The most mount points and interfaces one look keeps.
pub const MOUNTS_MAX: usize = 8;

/// The names of the systemd units in `units`, those that are plain names (letters, digits, `@`,
/// `.`, `_`, `-`) and at most 64 bytes. Anything else is left out: the names go into a script.
#[must_use]
pub fn plain_units(units: &[&str]) -> Vec<String> {
    units
        .iter()
        .filter(|u| !u.is_empty() && u.len() <= 64 && !u.starts_with('-') && u.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'_' | b'-')))
        .map(|u| (*u).to_string())
        .collect()
}

/// The script. `units` are the services whose state is read (see [`plain_units`]).
#[must_use]
pub fn script(units: &[&str]) -> String {
    let list = plain_units(units).join(" ");
    format!(
        "set -u\n\
         export LC_ALL=C\n\
         p() {{ echo \"AZ-BEGIN $1\"; }}\n\
         q() {{ echo \"AZ-END $1\"; }}\n\
         p stat1; head -n 1 /proc/stat 2>/dev/null; q stat1\n\
         sleep 1\n\
         p stat2; head -n 1 /proc/stat 2>/dev/null; q stat2\n\
         p loadavg; cat /proc/loadavg 2>/dev/null; q loadavg\n\
         p meminfo; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo 2>/dev/null; q meminfo\n\
         p uptime; cat /proc/uptime 2>/dev/null; q uptime\n\
         p netdev; cat /proc/net/dev 2>/dev/null; q netdev\n\
         p df; df -P -k -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs 2>/dev/null; q df\n\
         p dfi; df -P -i -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs 2>/dev/null; q dfi\n\
         p reboot; if [ -e /var/run/reboot-required ]; then echo 1; else echo 0; fi; q reboot\n\
         p failed; systemctl list-units --state=failed --no-legend --plain 2>/dev/null | wc -l; q failed\n\
         p units; for u in {list}; do if [ \"$(systemctl show -p LoadState --value \"$u\" 2>/dev/null)\" = loaded ] && [ \"$(systemctl show -p ConditionResult --value \"$u\" 2>/dev/null)\" != no ]; then printf '%s %s\\n' \"$u\" \"$(systemctl is-active \"$u\" 2>/dev/null || true)\"; else printf '%s unknown\\n' \"$u\"; fi; done; q units\n\
         p ss; ss -H -ltn 2>/dev/null; q ss\n\
         p journal; journalctl -p err --since '-1 min' -q --no-pager 2>/dev/null | wc -l; q journal\n"
    )
}

/// The position of the marker line `marker` in `text`: the marker is followed by a line end or by
/// the end of the text (so `AZ-END df` is not found inside `AZ-END dfi`).
fn find_marker(text: &str, marker: &str) -> Option<usize> {
    text.match_indices(marker).map(|(at, _)| at).find(|at| matches!(text[at + marker.len()..].chars().next(), None | Some('\n' | '\r')))
}

/// The most bytes of an output that are read.
pub const OUTPUT_MAX: usize = 1024 * 1024;

/// The most parts of an output that are looked for. The script has fourteen; a text with more
/// markers than this is noise, and looking for the end of each marker would take the time of
/// the square of its length.
pub const SECTIONS_MAX: usize = 64;

/// The parts of the script's output, by name.
#[must_use]
pub fn sections(output: &str) -> BTreeMap<&str, &str> {
    let mut out = BTreeMap::new();
    let output = &output[..output.floor_char_boundary(OUTPUT_MAX)];
    let mut rest = output;
    let mut tries = 0;
    while let Some(start) = rest.find("AZ-BEGIN ") {
        tries += 1;
        if tries > SECTIONS_MAX {
            break;
        }
        let after = &rest[start + "AZ-BEGIN ".len()..];
        let Some(line_end) = after.find('\n') else { break };
        let name = after[..line_end].trim();
        let body_start = &after[line_end + 1..];
        let marker = format!("AZ-END {name}");
        let Some(end) = find_marker(body_start, &marker) else {
            rest = body_start;
            continue;
        };
        out.insert(name, &body_start[..end]);
        rest = &body_start[end + marker.len()..];
    }
    out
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

/// The lines `name state` of the units part.
#[must_use]
pub fn unit_states(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?.to_string();
            let state = parts.next().unwrap_or("unknown").to_string();
            Some((name, state))
        })
        .collect()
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// The machine is a mail server: its mail ports are looked at.
    pub mail: bool,
}

fn put(out: &mut Vec<Sample>, limits: &Limits, name: &str, labels: &[(&str, &str)], kind: Kind, value: f64) {
    if let Ok(sample) = Sample::new(name, labels, kind, value, limits) {
        out.push(sample);
    }
}

/// The samples of one run of the script. A part that is missing gives no sample.
#[must_use]
pub fn parse(output: &str, options: &Options, limits: &Limits) -> Vec<Sample> {
    let parts = sections(output);
    let mut out = Vec::new();
    let part = |name: &str| parts.get(name).copied().unwrap_or("");
    if let Some(cpu) = cpu_percent(part("stat1"), part("stat2")) {
        put(&mut out, limits, "server.cpu.pct", &[], Kind::Gauge, cpu);
    }
    if let Some((one, five, fifteen)) = load_average(part("loadavg")) {
        put(&mut out, limits, "server.load.1m", &[], Kind::Gauge, one);
        put(&mut out, limits, "server.load.5m", &[], Kind::Gauge, five);
        put(&mut out, limits, "server.load.15m", &[], Kind::Gauge, fifteen);
    }
    if let Some(m) = meminfo(part("meminfo")) {
        let used = m.total.saturating_sub(m.available);
        put(&mut out, limits, "server.mem.used.pct", &[], Kind::Gauge, used as f64 / m.total as f64 * 100.0);
        put(&mut out, limits, "server.mem.avail.bytes", &[], Kind::Gauge, m.available as f64);
        if m.swap_total > 0 {
            let swap_used = m.swap_total.saturating_sub(m.swap_free);
            put(&mut out, limits, "server.swap.used.pct", &[], Kind::Gauge, swap_used as f64 / m.swap_total as f64 * 100.0);
        }
    }
    if let Some(seconds) = uptime(part("uptime")) {
        put(&mut out, limits, "server.uptime.seconds", &[], Kind::Gauge, seconds);
    }
    for iface in net_dev(part("netdev")) {
        put(&mut out, limits, "server.net.rx.bytes", &[("iface", &iface.name)], Kind::Counter, iface.rx as f64);
        put(&mut out, limits, "server.net.tx.bytes", &[("iface", &iface.name)], Kind::Counter, iface.tx as f64);
    }
    for disk in df(part("df")) {
        if let Some(pct) = disk.used_percent() {
            put(&mut out, limits, "server.disk.used.pct", &[("mount", &disk.mount)], Kind::Gauge, pct);
        }
    }
    for (mount, pct) in df_inodes(part("dfi")) {
        put(&mut out, limits, "server.disk.inodes.pct", &[("mount", &mount)], Kind::Gauge, pct);
    }
    if let Some(flag) = parts.get("reboot") {
        put(&mut out, limits, "server.reboot.needed", &[], Kind::State, if flag.trim() == "1" { 1.0 } else { 0.0 });
    }
    if let Some(count) = parts.get("failed").and_then(|t| number(t)) {
        put(&mut out, limits, "server.units.failed", &[], Kind::Gauge, count);
    }
    for (unit, state) in unit_states(part("units")) {
        // an unknown unit is not looked at: a server without the unit has no such service, and a
        // unit whose condition is not met (the drive is not linked) is not meant to run
        if state == "unknown" {
            continue;
        }
        let problem = match state.as_str() {
            "active" => 0.0,
            // on its way up or down: look at it, it is not broken yet
            "activating" | "reloading" => 1.0,
            _ => 2.0,
        };
        put(&mut out, limits, "server.unit.failed", &[("unit", &unit)], Kind::State, problem);
    }
    if options.mail && parts.contains_key("ss") {
        let listening = listening_ports(part("ss"));
        for port in MAIL_PORTS {
            let closed = if listening.contains(&port) { 0.0 } else { 1.0 };
            put(&mut out, limits, "mail.port.closed", &[("port", &port.to_string()), ("from", "server")], Kind::State, closed);
        }
    }
    if let Some(count) = parts.get("journal").and_then(|t| number(t)) {
        put(&mut out, limits, "server.journal.errors", &[], Kind::Gauge, count);
    }
    out
}
