//! A Linux machine that answers the commands of the monitor's look, written from the public
//! manuals: `proc(5)` (`/proc/stat`, `/proc/loadavg`, `/proc/meminfo`, `/proc/uptime`,
//! `/proc/net/dev`), POSIX `df -P` (the `-k` and `-i` forms of GNU coreutils), `ss(8)` with `-H -ltn`,
//! `systemctl(1)` (`list-units --state=failed`, `is-active`) and `journalctl(1)`.
//!
//! The machine has a clock and a state that tests change (the share of the processor in use, a disk
//! that fills, a service that fails, a port that closes). [`Machine::advance`] lets time pass: the
//! counters of the processor and of the network grow the way they do on a real machine, and never
//! go back. [`Machine::run_look`] answers the SCRIPT the app and `azdrive monitor sample` run
//! (`azlin_metrics::host::script`): it reads the script line by line, finds the command of each part
//! and prints what that command prints. The script is not run by a shell, so a change to the script
//! that adds a command the machine does not know prints nothing for that part (and the tests of the
//! parsers say so).
//!
//! Simulated from the manuals, 2026-12-09. Not compared with a live machine. Where it differs from a
//! real one (the README repeats this list):
//!
//! - `/proc/stat` has the eight columns the monitor reads (user, nice, system, idle, iowait, irq,
//!   softirq, steal) and two zero columns for guests. The machine puts three quarters of the busy
//!   time in `user` and one quarter in `system`, and none in `nice`, `iowait`, `irq`, `softirq`.
//! - `/proc/net/dev` has the two header lines and one line per interface, and the sixteen columns;
//!   every column but the bytes of each direction grows by the packets those bytes make at 1500
//!   bytes, and the error columns stay 0.
//! - `df` prints the sizes in 1024-byte blocks, with the capacity rounded up, as POSIX asks. It
//!   lists only real file systems (the script excludes `tmpfs`, `devtmpfs`, `squashfs`, `overlay` and
//!   `efivarfs`).
//! - `systemctl is-active` knows `active`, `inactive`, `failed` and `activating`. A unit that is not
//!   installed is answered `unknown` by the script's own `LoadState` test, the way a real machine does.
//! - The machine has no `sleep`: the line `sleep 1` of the script lets one second pass.

use std::collections::BTreeMap;

/// One network interface.
#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    pub name: String,
    /// Bytes per second in each direction while time passes.
    pub rx_bps: u64,
    pub tx_bps: u64,
    /// The counters.
    pub rx: u64,
    pub tx: u64,
}

/// One mounted file system.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub device: String,
    pub mount: String,
    /// Sizes in kilobytes (1024 bytes).
    pub total_kb: u64,
    pub used_kb: u64,
    /// Inodes.
    pub inodes: u64,
    pub inodes_used: u64,
}

impl Disk {
    /// A disk of `total_gb` gigabytes with `used_percent` of it in use, and a million inodes per
    /// ten gigabytes with a tenth of them in use.
    #[must_use]
    pub fn new(device: &str, mount: &str, total_gb: u64, used_percent: u64) -> Disk {
        let total_kb = total_gb * 1024 * 1024;
        let inodes = total_gb * 100_000;
        Disk { device: device.to_string(), mount: mount.to_string(), total_kb, used_kb: total_kb * used_percent / 100, inodes, inodes_used: inodes / 10 }
    }

    fn available_kb(&self) -> u64 {
        self.total_kb.saturating_sub(self.used_kb)
    }

    /// The capacity column of `df -P`: used over used plus available, rounded up.
    fn capacity(&self) -> u64 {
        let base = self.used_kb + self.available_kb();
        if base == 0 {
            0
        } else {
            (self.used_kb * 100).div_ceil(base)
        }
    }
}

/// The state of a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Active,
    Inactive,
    Failed,
    Activating,
    /// The unit file is not there.
    NotInstalled,
}

impl Unit {
    /// What `systemctl is-active` prints.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Unit::Active => "active",
            Unit::Inactive | Unit::NotInstalled => "inactive",
            Unit::Failed => "failed",
            Unit::Activating => "activating",
        }
    }
}

/// The machine.
#[derive(Clone, Debug)]
pub struct Machine {
    /// Seconds since 1970 on the machine's clock.
    pub now: u64,
    /// When it started.
    pub boot: u64,
    pub cpus: u64,
    /// The share of the processor that is busy while time passes, 0 to 1.
    pub busy: f64,
    pub load: [f64; 3],
    pub mem_total_kb: u64,
    pub mem_available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub interfaces: Vec<Interface>,
    pub disks: Vec<Disk>,
    pub reboot_required: bool,
    pub units: BTreeMap<String, Unit>,
    /// The listening ports, with the address each is bound to (`0.0.0.0`, `[::]`, `127.0.0.1`).
    pub listening: BTreeMap<u16, String>,
    /// The error lines the journal gets in a minute.
    pub journal_errors: u32,
    /// user, nice, system, idle, iowait, irq, softirq, steal
    jiffies: [u64; 8],
}

impl Machine {
    /// A small server: two processors, 4 GiB, a 40 GB disk that is a third full, one interface, the
    /// mail services running and the mail ports open. It started a day before `now`.
    #[must_use]
    pub fn server(now: u64) -> Machine {
        let units = ["stalwart.service", "azlin-deliver.service", "azlin-sync.service"].iter().map(|u| ((*u).to_string(), Unit::Active)).collect();
        let listening = [(22, "0.0.0.0"), (25, "0.0.0.0"), (143, "0.0.0.0"), (465, "0.0.0.0"), (587, "0.0.0.0"), (993, "0.0.0.0"), (443, "0.0.0.0"), (8080, "127.0.0.1")]
            .iter()
            .map(|(p, a)| (*p, (*a).to_string()))
            .collect();
        Machine {
            now,
            boot: now - 86_400,
            cpus: 2,
            busy: 0.10,
            load: [0.20, 0.25, 0.30],
            mem_total_kb: 4 * 1024 * 1024,
            mem_available_kb: 3 * 1024 * 1024,
            swap_total_kb: 1024 * 1024,
            swap_free_kb: 1024 * 1024,
            interfaces: vec![
                Interface { name: "lo".to_string(), rx_bps: 100, tx_bps: 100, rx: 1_000_000, tx: 1_000_000 },
                Interface { name: "eth0".to_string(), rx_bps: 2_000, tx_bps: 1_000, rx: 50_000_000, tx: 20_000_000 },
            ],
            disks: vec![Disk::new("/dev/vda1", "/", 40, 33)],
            reboot_required: false,
            units,
            listening,
            journal_errors: 0,
            jiffies: [400_000, 0, 150_000, 8_000_000, 1_000, 0, 500, 0],
        }
    }

    /// Lets `seconds` pass: the clock, the processor counters and the network counters move on.
    pub fn advance(&mut self, seconds: u64) {
        self.now += seconds;
        let total = 100 * self.cpus * seconds;
        let busy = (total as f64 * self.busy.clamp(0.0, 1.0)).round() as u64;
        self.jiffies[0] += busy * 3 / 4;
        self.jiffies[2] += busy - busy * 3 / 4;
        self.jiffies[3] += total - busy;
        for interface in &mut self.interfaces {
            interface.rx += interface.rx_bps * seconds;
            interface.tx += interface.tx_bps * seconds;
        }
    }

    /// Starts the machine again: the clock goes on, the counters start at zero.
    pub fn reboot(&mut self) {
        self.boot = self.now;
        self.jiffies = [0; 8];
        self.reboot_required = false;
        for interface in &mut self.interfaces {
            interface.rx = 0;
            interface.tx = 0;
        }
    }

    // ---- the commands ----

    fn proc_stat(&self) -> String {
        let j = self.jiffies;
        format!("cpu  {} {} {} {} {} {} {} {} 0 0\n", j[0], j[1], j[2], j[3], j[4], j[5], j[6], j[7])
    }

    fn proc_loadavg(&self) -> String {
        format!("{:.2} {:.2} {:.2} 1/312 4242\n", self.load[0], self.load[1], self.load[2])
    }

    fn proc_meminfo(&self) -> String {
        let line = |name: &str, kb: u64| format!("{:<16}{:>9} kB\n", format!("{name}:"), kb);
        // the script's `grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):'` keeps these four, in this order
        [line("MemTotal", self.mem_total_kb), line("MemAvailable", self.mem_available_kb), line("SwapTotal", self.swap_total_kb), line("SwapFree", self.swap_free_kb)].concat()
    }

    fn proc_uptime(&self) -> String {
        let up = self.now.saturating_sub(self.boot);
        format!("{up}.00 {}.00\n", up * self.cpus * 9 / 10)
    }

    fn proc_net_dev(&self) -> String {
        let mut text = String::from("Inter-|   Receive                                                |  Transmit\n");
        text.push_str(" face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n");
        for i in &self.interfaces {
            text.push_str(&format!("{:>6}: {} {} 0 0 0 0 0 0 {} {} 0 0 0 0 0 0\n", i.name, i.rx, i.rx / 1500, i.tx, i.tx / 1500));
        }
        text
    }

    fn df_k(&self) -> String {
        let mut text = String::from("Filesystem     1024-blocks      Used Available Capacity Mounted on\n");
        for d in &self.disks {
            text.push_str(&format!("{:<14} {:>11} {:>9} {:>9} {:>7}% {}\n", d.device, d.total_kb, d.used_kb, d.available_kb(), d.capacity(), d.mount));
        }
        text
    }

    fn df_i(&self) -> String {
        let mut text = String::from("Filesystem       Inodes   IUsed   IFree IUse% Mounted on\n");
        for d in &self.disks {
            let free = d.inodes.saturating_sub(d.inodes_used);
            let percent = if d.inodes == 0 { 0 } else { (d.inodes_used * 100).div_ceil(d.inodes) };
            text.push_str(&format!("{:<14} {:>9} {:>7} {:>7} {:>4}% {}\n", d.device, d.inodes, d.inodes_used, free, percent, d.mount));
        }
        text
    }

    fn failed_units(&self) -> String {
        format!("{}\n", self.units.values().filter(|u| **u == Unit::Failed).count())
    }

    fn unit_states(&self, names: &str) -> String {
        names
            .split_whitespace()
            .map(|name| match self.units.get(name) {
                None | Some(Unit::NotInstalled) => format!("{name} unknown\n"),
                Some(state) => format!("{name} {}\n", state.word()),
            })
            .collect()
    }

    fn ss(&self) -> String {
        let mut text = String::new();
        for (port, address) in &self.listening {
            let local = format!("{address}:{port}");
            let peer = if address.starts_with('[') { "[::]:*" } else { "0.0.0.0:*" };
            text.push_str(&format!("LISTEN 0      4096 {local:>20} {peer:>14}\n"));
        }
        text
    }

    /// What the command `command` (the text of one part of the script) prints. A command the machine
    /// does not know prints nothing.
    #[must_use]
    pub fn command(&self, command: &str) -> String {
        if command.contains("/proc/stat") {
            self.proc_stat()
        } else if command.contains("/proc/loadavg") {
            self.proc_loadavg()
        } else if command.contains("/proc/meminfo") {
            self.proc_meminfo()
        } else if command.contains("/proc/uptime") {
            self.proc_uptime()
        } else if command.contains("/proc/net/dev") {
            self.proc_net_dev()
        } else if command.contains("df -P -k") {
            self.df_k()
        } else if command.contains("df -P -i") {
            self.df_i()
        } else if command.contains("/var/run/reboot-required") {
            format!("{}\n", u8::from(self.reboot_required))
        } else if command.contains("list-units --state=failed") {
            self.failed_units()
        } else if let Some(rest) = command.strip_prefix("for u in ") {
            let names = rest.split(';').next().unwrap_or("");
            self.unit_states(names)
        } else if command.contains("ss -H -ltn") {
            self.ss()
        } else if command.contains("journalctl") {
            format!("{}\n", self.journal_errors)
        } else {
            String::new()
        }
    }

    /// Runs the script of the look: every line `p NAME; COMMAND; q NAME` prints its part between the
    /// markers, a line `sleep N` lets N seconds pass, any other line is not a part and prints nothing.
    pub fn run_look(&mut self, script: &str) -> String {
        let mut out = String::new();
        for line in script.lines() {
            let line = line.trim();
            if let Some(seconds) = line.strip_prefix("sleep ").and_then(|s| s.trim().parse::<u64>().ok()) {
                self.advance(seconds);
                continue;
            }
            let Some(rest) = line.strip_prefix("p ") else { continue };
            let Some((name, after)) = rest.split_once("; ") else { continue };
            let tail = format!("; q {name}");
            let Some(command) = after.strip_suffix(&tail) else { continue };
            out.push_str(&format!("AZ-BEGIN {name}\n{}AZ-END {name}\n", self.command(command)));
        }
        out
    }
}
