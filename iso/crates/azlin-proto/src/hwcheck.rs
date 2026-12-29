//! The configuration check of one server: does it have what the storage design assumes?
//!
//! Each check is a row, green, amber or red, with a plain explanation and the fix. `azctl
//! server confirm` and AzCtl's Add-server wizard show them for a freshly reported server, the
//! server page shows them later, and `azctl check` runs the same rows for every server. The
//! design assumes an SSD for the indexes and the metadata log, raw disks behind an HBA, enterprise
//! CMR disks, a 10 Gbit/s link, enough (ECC) memory, a synced clock, a firewall, room under the
//! map's rule and for local healing, and a current release.

use serde::{Deserialize, Serialize};

use crate::inventory::{DiskRole, Inventory, Verdict};
use crate::placement::balance::{
    local_heal, ONE_SERVER_HEAL_ONE_PERMILLE, ONE_SERVER_HEAL_TWO_PERMILLE,
};
use crate::placement::map::{ClusterMap, ServerId};
use crate::placement::place::{PlaceError, Placer};
use crate::placement::SHARDS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Green,
    Amber,
    Red,
}

/// One check's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// Stable name (`ssd`, `hba`, `disks`, `link`, `ram`, `clock`, `firewall`, `rule`,
    /// `headroom`, `release`, `pci`, `profile`): what the GUI and scripts key on.
    pub id: String,
    pub level: Level,
    /// One line: what was found.
    pub title: String,
    /// What it means, in a sentence or two.
    pub detail: String,
    /// What to do; empty when green.
    pub fix: String,
}

/// One row; the fix is dropped when the row is green. `pghealth::assess` builds its rows with it too.
pub(crate) fn row(id: &str, level: Level, title: String, detail: &str, fix: &str) -> Row {
    Row {
        id: id.to_string(),
        level,
        title,
        detail: detail.to_string(),
        fix: if level == Level::Green {
            String::new()
        } else {
            fix.to_string()
        },
    }
}

/// What the check looks at besides the inventory.
#[derive(Debug, Clone, Default)]
pub struct Context<'a> {
    /// The map the server would be part of (the draft with its disks), to check the rule.
    pub map: Option<&'a ClusterMap>,
    pub server: Option<ServerId>,
    /// The server's fill in permille; `None` for a new server.
    pub fill_permille: Option<u32>,
    /// The release the fleet should run.
    pub current_release: Option<&'a str>,
    /// The canonical device lines of the server's hardware profile (`hw_profiles.devices`):
    /// the server must report the same, or it is not the machine the profile describes.
    pub profile_devices: Option<&'a str>,
}

/// RAM the design wants: 8 GB for the system plus 2 GB per data disk at least (red below), 4 GB
/// per data disk to be comfortable (amber below). 12 disks: 32 GB minimum, 48 GB good.
pub const RAM_BASE_GB: u64 = 8;
pub const RAM_MIN_PER_DISK_GB: u64 = 2;
pub const RAM_GOOD_PER_DISK_GB: u64 = 4;
/// The link the design requires, Mbit/s.
pub const LINK_REQUIRED_MBPS: u32 = 10_000;

const GB: u64 = 1_000_000_000;

pub fn check(inv: &Inventory, cx: &Context<'_>) -> Vec<Row> {
    let mut out = Vec::new();
    devices_rows(inv, cx, &mut out);
    let data: Vec<_> = inv.data_disks().collect();

    // the SSD for the indexes and the Raft log
    match inv.disks.iter().find(|d| d.role == DiskRole::Ssd) {
        Some(s) => out.push(row(
            "ssd",
            Level::Green,
            format!("SSD {} ({}, {} GB) holds the disk indexes and the metadata log", s.dev, s.model, s.size_bytes / GB),
            "Index lookups and log commits do not wait for a spinning disk.",
            "",
        )),
        None => out.push(row(
            "ssd",
            if inv.process_mode { Level::Green } else { Level::Amber },
            "No SSD found".to_string(),
            "The disk indexes stay on the HDDs, cached in RAM, and the metadata log commits on an HDD: slower commits, slower restarts.",
            "Add a small enterprise SSD with power-loss protection (240 GB is plenty).",
        )),
    }

    // raw disks behind an HBA, SMART readable
    if inv.disks_are_hardware() {
        let virtual_disks: Vec<&str> = data
            .iter()
            .filter(|d| d.raid_virtual)
            .map(|d| d.dev.as_str())
            .collect();
        let no_smart: Vec<&str> = data
            .iter()
            .filter(|d| !d.smart.as_ref().is_some_and(|s| s.readable))
            .map(|d| d.dev.as_str())
            .collect();
        if !virtual_disks.is_empty() {
            out.push(row(
                "hba",
                Level::Red,
                format!("RAID volumes instead of disks: {}", virtual_disks.join(", ")),
                "The controller hides the disks behind its own volumes: no SMART, no per-disk failure handling, and its cache may lie about fsync.",
                "Switch the controller to HBA (IT) mode so each disk is a plain /dev/sdX.",
            ));
        } else if !no_smart.is_empty() {
            out.push(row(
                "hba",
                Level::Red,
                format!("SMART is not readable on {}", no_smart.join(", ")),
                "Without SMART the node cannot see a disk failing before it dies.",
                "Use HBA mode or a controller that passes ATA commands through.",
            ));
        } else {
            out.push(row(
                "hba",
                Level::Green,
                format!("{} raw disks, SMART readable on all", data.len()),
                "Every disk is seen directly.",
                "",
            ));
        }
    }

    // enterprise CMR disks, with model and age
    let mut refused = Vec::new();
    let mut models: Vec<String> = Vec::new();
    for d in &data {
        if let Verdict::Refuse { why } = inv.admit_disk(d) {
            refused.push(why);
        }
        let years = d
            .smart
            .as_ref()
            .and_then(|s| s.power_on_hours)
            .map(|h| format!(", {:.1} years", h as f64 / 8766.0))
            .unwrap_or_default();
        let m = format!("{}{years}", d.model);
        if !models.contains(&m) {
            models.push(m);
        }
    }
    if refused.is_empty() {
        out.push(row(
            "disks",
            Level::Green,
            format!("{} data disks admitted: {}", data.len(), models.join("; ")),
            "Enterprise CMR models with clean SMART counters; older disks get a lower weight.",
            "",
        ));
    } else {
        out.push(row(
            "disks",
            Level::Red,
            format!("{} of {} data disks refused", refused.len(), data.len()),
            &refused.join("; "),
            "Replace the refused disks with enterprise CMR models (Ultrastar, Exos, Toshiba MG) with clean SMART.",
        ));
    }

    // the link
    match inv.link_mbps() {
        Some(m) if m >= LINK_REQUIRED_MBPS => out.push(row(
            "link",
            Level::Green,
            format!("{} Gbit/s negotiated", m / 1000),
            "Uploads and rebuilds get the bandwidth the design counts on.",
            "",
        )),
        Some(m) => out.push(row(
            "link",
            if inv.process_mode { Level::Amber } else { Level::Red },
            format!("the NIC negotiated {m} Mbit/s"),
            "The design requires 10 Gbit/s: at 1 Gbit/s rebuilding a disk from other servers takes days.",
            "Check the port, the cable or optic, and that the contract includes the 10 Gbit/s uplink.",
        )),
        None => out.push(row(
            "link",
            Level::Amber,
            "the NIC does not report its speed".to_string(),
            "The link speed could not be read.",
            "Check the uplink in the provider's panel.",
        )),
    }

    // RAM and ECC
    let n = data.len() as u64;
    let gb = inv.ram_bytes / GB;
    let min = RAM_BASE_GB + RAM_MIN_PER_DISK_GB * n;
    let good = RAM_BASE_GB + RAM_GOOD_PER_DISK_GB * n;
    // the rule sizes memory for real data disks; a process-mode node's directories and a local
    // VM's few-GB virtual disks hold no such indexes
    let ram_level = if !inv.disks_are_hardware() {
        Level::Green
    } else if gb < min {
        Level::Red
    } else if gb < good || inv.ecc != Some(true) {
        if inv.ecc == Some(false) {
            Level::Red
        } else {
            Level::Amber
        }
    } else {
        Level::Green
    };
    let ecc = match inv.ecc {
        Some(true) => "ECC",
        Some(false) => "no ECC",
        None => "ECC unknown",
    };
    out.push(row(
        "ram",
        ram_level,
        format!("{gb} GB RAM, {ecc}, for {n} data disks"),
        &format!("The design wants at least {min} GB ({good} GB to be comfortable) for {n} disks, and ECC: a flipped bit in RAM is written to every shard."),
        "Add memory, or use a server with ECC memory.",
    ));

    // the clock
    out.push(match inv.clock_synced {
        Some(true) => row(
            "clock",
            Level::Green,
            "clock synced".to_string(),
            "Credentials and signatures are checked against the right time.",
            "",
        ),
        Some(false) => row(
            "clock",
            Level::Red,
            "clock not synced".to_string(),
            "A wrong clock refuses valid credentials and accepts expired ones.",
            "Let the node reach an NTP server (node.toml `ntp`).",
        ),
        None => row(
            "clock",
            Level::Amber,
            "clock state unknown".to_string(),
            "The node did not say whether its clock is set.",
            "Check what the node reports with `azctl status`.",
        ),
    });

    // the firewall
    out.push(match inv.firewall {
        Some(true) => row("firewall", Level::Green, "node firewall on".to_string(), "Only the S3, iroh and cluster ports are open.", ""),
        _ => row(
            "firewall",
            Level::Amber,
            "node firewall off".to_string(),
            "The node serves behind mutual TLS and its admin token, but every port is reachable unless the provider's firewall closes them.",
            "The node firewall is always on: see why its rules did not apply with `azctl firewall status`, or configure the provider's firewall.",
        ),
    });

    // the map's rule with this server
    if let Some(map) = cx.map {
        let placer = Placer::new(map);
        out.push(match placer.relax() {
            Ok(0) => row("rule", Level::Green, format!("the rule {} holds with {} disks taking shards", map.rule().name(), placer.live_disks()), "Every placement group finds its disks under the rule as written.", ""),
            Ok(r) => row(
                "rule",
                Level::Amber,
                format!("the rule {} needs {r} loosening steps", map.rule().name()),
                "Some placement groups put more shards on one server or datacenter than the rule allows.",
                "Add servers or datacenters, or sign a rule that fits the hardware.",
            ),
            Err(PlaceError::NotEnoughDisks(n)) => row(
                "rule",
                Level::Red,
                format!("only {n} disks can take shards"),
                &format!("A placement needs {SHARDS} different disks; burned-in disks become In with the next epoch."),
                "Finish the burn-in of the new disks, or add disks.",
            ),
            Err(e) => row("rule", Level::Red, e.to_string(), "The map cannot place data.", "Check the map with `azctl map plan`."),
        });
        if let Some(sid) = cx.server {
            let in_map = map.disks_of(sid).count();
            if in_map == 0 {
                out.push(row(
                    "rule",
                    Level::Amber,
                    "the server has no disks in the map yet".to_string(),
                    "It takes shards once its disks pass burn-in and a new epoch is signed.",
                    &format!("`azctl server confirm {sid}` puts its disks into the draft."),
                ));
            }
        }
    }

    // room to heal a dead disk locally
    match cx.fill_permille {
        None => out.push(row(
            "headroom",
            Level::Green,
            "new server: empty".to_string(),
            "There is room to heal dead disks locally.",
            "",
        )),
        Some(p) => {
            let heal = local_heal(p);
            let level = match heal {
                2 => Level::Green,
                1 => Level::Amber,
                _ => Level::Red,
            };
            out.push(row(
                "headroom",
                level,
                format!("{}.{} % full: room to heal {heal} dead disks locally", p / 10, p % 10),
                &format!(
                    "Past {} % two dead disks no longer fit into the others' free space, past {} % one does not.",
                    ONE_SERVER_HEAL_TWO_PERMILLE / 10,
                    ONE_SERVER_HEAL_ONE_PERMILLE / 10
                ),
                "Order disks or a server now (the free bays first).",
            ));
        }
    }

    // the release and the boot slot
    let slot = inv
        .boot_slot
        .as_deref()
        .map(|s| format!(", slot {s}"))
        .unwrap_or_default();
    out.push(match cx.current_release {
        Some(want) if want != inv.release => row(
            "release",
            Level::Amber,
            format!("runs {}{slot}; the current release is {want}", inv.release),
            "An older release lacks fixes the rest of the fleet has.",
            "Roll it forward with `azctl rollout start <version>`.",
        ),
        _ => row(
            "release",
            Level::Green,
            format!("runs {}{slot}", inv.release),
            "The node runs the current release.",
            "",
        ),
    });
    out
}

/// The worst level of a check.
/// The node's PCI functions: every storage and network controller has a driver bound, and the
/// device lines are those of the server's profile. A node that reports none (process mode, or a
/// release from before) gets no rows.
fn devices_rows(inv: &Inventory, cx: &Context<'_>, out: &mut Vec<Row>) {
    if inv.devices.is_empty() {
        return;
    }
    let unbound: Vec<&str> = inv
        .devices
        .iter()
        .filter(|l| l.ends_with(" -") && !l.split(' ').nth(2).is_some_and(|c| c == "0c07"))
        .map(String::as_str)
        .collect();
    if unbound.is_empty() {
        out.push(row(
            "pci",
            Level::Green,
            format!(
                "{} storage and network controller(s), each with its driver",
                inv.devices.len()
            ),
            "The kernel drives every disk controller and NIC of the machine.",
            "",
        ));
    } else {
        out.push(row(
            "pci",
            Level::Red,
            format!("no driver bound to: {}", unbound.join("; ")),
            "A disk controller or NIC the kernel does not drive: its disks or its link are missing.",
            "Add the driver to the profile and to drivers.toml, build and roll out the image.",
        ));
    }
    if let Some(want) = cx.profile_devices {
        let mut have: Vec<&str> = inv.devices.iter().map(String::as_str).collect();
        have.sort();
        let want: Vec<&str> = want.lines().filter(|l| !l.trim().is_empty()).collect();
        let missing: Vec<&str> = want.iter().filter(|w| !have.contains(w)).copied().collect();
        let extra: Vec<&str> = have.iter().filter(|h| !want.contains(h)).copied().collect();
        if missing.is_empty() && extra.is_empty() {
            out.push(row(
                "profile",
                Level::Green,
                "the devices are the profile's".to_string(),
                "The image built for this profile drives this machine.",
                "",
            ));
        } else {
            out.push(row(
                "profile",
                Level::Red,
                format!(
                    "not the profile's devices: missing {}; not in the profile {}",
                    if missing.is_empty() { "-".to_string() } else { missing.join("; ") },
                    if extra.is_empty() { "-".to_string() } else { extra.join("; ") }
                ),
                "The machine is not the one its profile describes: the image may not drive it.",
                "Capture it (iso/kernel/probes/capture.sh) and give it a new profile, or fix the server's profile.",
            ));
        }
    }
}

/// Whether the configuration check holds a server's disks back: a red row about its hardware
/// identity (an unbound controller, devices other than its profile's).
pub fn blocks_confirm(rows: &[Row]) -> Option<&Row> {
    rows.iter()
        .find(|r| r.level == Level::Red && (r.id == "pci" || r.id == "profile"))
}

pub fn worst(rows: &[Row]) -> Level {
    rows.iter().map(|r| r.level).max().unwrap_or(Level::Green)
}
