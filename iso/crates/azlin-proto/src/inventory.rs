//! A server's hardware as its node reports it, and what the operator keeps about it.
//!
//! - **Inventory** ([`Inventory`]): disks, NICs, RAM, clock, firewall, release. A freshly booted
//!   node writes it to `node_inventory`, signed with its node key, so `azctl server confirm` can
//!   show "12 disks found" and check the server ([`crate::hwcheck`]).
//! - **Disk tags** ([`disk_tag`]): the map names a disk by a keyed hash of its serial that only
//!   the node can compute, so serials never appear in the map or in plain Turso rows. The serials
//!   go to Turso sealed to the operator's inventory key.
//! - **Admission** ([`admit`]): refuses SMR disks, non-enterprise models and bad SMART counters,
//!   and turns a disk's age into a lower weight.
//! - **Burn-in records** ([`BurnInRecord`]): the node's signed statement that it wrote and read a
//!   disk end to end. A disk becomes `In` only with a passed record of our own node for that
//!   exact serial ([`crate::placement::gate`]).
//! - **Operator inventory and assets** ([`ServerInfo`], [`DiskInfo`], [`Asset`]): providers, IPMI
//!   addresses, notes, prices and write-off terms. Only the operator reads them: they are sealed
//!   to the operator's inventory key. IPMI credentials are never here (they live in the secrets
//!   repo).

use serde::{Deserialize, Serialize};

use crate::keys::Seed;
use crate::nodesig::{NodeReport, NodeSigned, Refused};
use crate::rowsig::Msg;

/// A node's inventory JSON may be at most this long; a reader refuses longer ones unparsed.
pub const MAX_INVENTORY_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(64 * 1024);
/// At most this many disks and NICs in one report (a 24-bay chassis with spares fits easily).
pub const MAX_INV_DISKS: usize = 64;
pub const MAX_INV_NICS: usize = 16;

/// What one disk is used for on its server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiskRole {
    /// Holds shards (an HDD, or a directory in process mode).
    Data,
    /// The SSD for the per-disk indexes and the metadata Raft log.
    Ssd,
    /// The boot device (the USB stick or the small boot disk).
    Boot,
    /// A whole disk without a file system or partition table (init found its head all zero): a
    /// new disk the operator may have formatted and burned in.
    Blank,
    /// A role of a newer release that this reader does not know. It reads as this, so one new
    /// role does not make the whole report unreadable; such a disk is no data disk here and
    /// admission leaves it alone. Never written by this release.
    #[serde(other)]
    Unknown,
}

/// The SMART counters admission and monitoring look at. `None` where the disk did not say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartSummary {
    /// SMART could be read at all (false behind a RAID volume or a bridge without pass-through).
    pub readable: bool,
    /// The overall health verdict (RETURN STATUS).
    #[serde(default)]
    pub passed: Option<bool>,
    /// Attribute 5.
    #[serde(default)]
    pub reallocated: Option<u64>,
    /// Attribute 197.
    #[serde(default)]
    pub pending: Option<u64>,
    /// Attribute 187.
    #[serde(default)]
    pub uncorrectable: Option<u64>,
    /// Attribute 198.
    #[serde(default)]
    pub offline_uncorrectable: Option<u64>,
    /// Attribute 188.
    #[serde(default)]
    pub command_timeouts: Option<u64>,
    /// Attribute 199.
    #[serde(default)]
    pub crc_errors: Option<u64>,
    #[serde(default)]
    pub temp_c: Option<i64>,
    /// Attribute 9.
    #[serde(default)]
    pub power_on_hours: Option<u64>,
}

/// One disk as the node sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvDisk {
    /// [`disk_tag`] of its serial: how the map and the operator name it.
    pub tag: String,
    /// The kernel's name (`sda`), or the directory in process mode.
    pub dev: String,
    /// Vendor and model as the disk names itself: what the SMR and enterprise lists match.
    pub model: String,
    /// The firmware revision (shown; a known-bad firmware is a later check).
    #[serde(default)]
    pub firmware: String,
    /// The whole device's size: the map's capacity comes from it.
    pub size_bytes: u64,
    /// A spinning disk (`queue/rotational`).
    pub rotational: bool,
    /// `/sys/block/<d>/queue/zoned`: `none`, `host-aware` or `host-managed`.
    #[serde(default)]
    pub zoned: String,
    /// `sata`, `sas`, `nvme`, `virtio`, `dir` (process mode; `sata` for a directory a test made
    /// stand in for a disk).
    #[serde(default)]
    pub transport: String,
    /// The device is a RAID controller's virtual disk, not the disk itself.
    #[serde(default)]
    pub raid_virtual: bool,
    /// ATA IDENTIFY says TRIM (word 169): on a spinning disk, almost always drive-managed SMR.
    #[serde(default)]
    pub trim: Option<bool>,
    /// SMART as read through the controller; `None` when it could not be read.
    #[serde(default)]
    pub smart: Option<SmartSummary>,
    /// What the node uses it for.
    pub role: DiskRole,
}

/// One network interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nic {
    /// The kernel's name (`eno1`).
    pub name: String,
    /// The negotiated speed (`/sys/class/net/<n>/speed`); `None` when the driver does not say.
    #[serde(default)]
    pub speed_mbps: Option<u32>,
    /// The link is up (`operstate`); only up links count for the speed check.
    pub up: bool,
}

/// What a node reports about its hardware.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    /// The reporting node (`nodes.id`); a row naming another node is refused.
    pub node_id: u64,
    /// When the node looked, unix seconds.
    pub reported_at: i64,
    /// The release it runs.
    pub release: String,
    /// The A/B slot it booted from; `None` on a direct kernel boot or in process mode.
    #[serde(default)]
    pub boot_slot: Option<String>,
    /// A process-mode node: its "disks" are directories, nothing is real hardware.
    #[serde(default)]
    pub process_mode: bool,
    /// A local VM's node: its disks are virtual (QEMU's), so what they report about rotation,
    /// TRIM and SMART says nothing about real media ([`Inventory::disks_are_hardware`]).
    #[serde(default)]
    pub virtual_disks: bool,
    /// Every whole disk the node sees (at most [`MAX_INV_DISKS`]).
    pub disks: Vec<InvDisk>,
    /// Every network interface but loopback (at most [`MAX_INV_NICS`]).
    pub nics: Vec<Nic>,
    /// MemTotal.
    pub ram_bytes: u64,
    /// ECC memory, when the platform says (EDAC); `None` when it cannot be told.
    #[serde(default)]
    pub ecc: Option<bool>,
    /// CPU threads.
    #[serde(default)]
    pub cpus: u32,
    /// The clock was set from NTP (or the time check passed).
    #[serde(default)]
    pub clock_synced: Option<bool>,
    /// The node's own firewall is on and applied; `None` when it is not configured.
    #[serde(default)]
    pub firewall: Option<bool>,
    /// The arch the node runs (`x86`, `arm64`); `None` from a node before hardware profiles.
    #[serde(default)]
    pub arch: Option<String>,
    /// Its CPU level from `/proc/cpuinfo` (`v4`): the highest an image for it may require.
    #[serde(default)]
    pub cpu_level: Option<String>,
    /// Its storage, network and IPMI functions as a profile's device lines (`pci subsys class
    /// driver`, `-` for an unbound driver), sorted: what the check compares with the server's
    /// profile. Empty in process mode.
    #[serde(default)]
    pub devices: Vec<String>,
}

impl Inventory {
    /// Whether the disks are real hardware, whose model, rotation, TRIM and SMART admission
    /// judges: not a process-mode node's directories, not a local VM's virtual disks.
    pub fn disks_are_hardware(&self) -> bool {
        !self.process_mode && !self.virtual_disks
    }

    /// Admission of one of this node's data disks, as `server confirm` and the configuration
    /// check judge it: a local VM's virtual disks are admitted, a process-mode directory too
    /// unless a test made it stand in for a disk (then it reports that disk and is judged so).
    pub fn admit_disk(&self, d: &InvDisk) -> Verdict {
        admit(d, self.virtual_disks)
    }

    /// The capacity a disk of this report gets in the map, in whole GB.
    /// A stand-in (a directory, or any disk of a node whose disks are virtual) counts as
    /// [`STAND_IN_DISK_GB`]; a disk of hardware as its size, rounded down.
    pub fn map_capacity_gb(&self, d: &InvDisk) -> u32 {
        if self.virtual_disks || d.transport == "dir" {
            return STAND_IN_DISK_GB;
        }
        u32::try_from(d.size_bytes / 1_000_000_000).unwrap_or(u32::MAX)
    }

    pub fn data_disks(&self) -> impl Iterator<Item = &InvDisk> {
        self.disks.iter().filter(|d| d.role == DiskRole::Data)
    }

    /// The fastest link any up NIC negotiated, Mbit/s.
    pub fn link_mbps(&self) -> Option<u32> {
        self.nics
            .iter()
            .filter(|n| n.up)
            .filter_map(|n| n.speed_mbps)
            .max()
    }

    /// The report's bounds: what a reader checks before it uses one.
    pub fn bounded(&self) -> Result<(), String> {
        if self.disks.len() > MAX_INV_DISKS || self.nics.len() > MAX_INV_NICS {
            return Err(format!(
                "at most {MAX_INV_DISKS} disks and {MAX_INV_NICS} NICs in a report"
            ));
        }
        Ok(())
    }
}

/// The tag of a disk: the first 16 hex characters of BLAKE3, keyed with a key derived from the
/// node's seed, over the serial. Stable for the disk's life on this node; nobody without the
/// seed can tell which serial it stands for.
pub fn disk_tag(seed: &Seed, serial: &str) -> String {
    let key = blake3::derive_key("azlin disk tag v1", &seed.0);
    let h = blake3::keyed_hash(&key, serial.trim().as_bytes());
    let hex = crate::hex(h.as_bytes());
    hex.get(..16).unwrap_or(&hex).to_string()
}

/// One `node_inventory` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryRow {
    /// The node and the time, outside the body so azctl can query by them; signed with it.
    pub node_id: u64,
    pub reported_at: i64,
    /// The [`Inventory`] as JSON.
    pub body: String,
    /// The serials by tag (`{"<tag>": "<serial>"}`), sealed to the operator's inventory key;
    /// `None` while the node knows no such key.
    pub serials_sealed: Option<String>,
    /// The node key's Ed25519 signature over [`inventory_msg`], base64.
    pub sig: String,
}

/// What a `node_inventory` row's signature covers.
pub fn inventory_msg(
    node_id: u64,
    reported_at: i64,
    body: &str,
    serials_sealed: Option<&str>,
) -> Vec<u8> {
    Msg::new("node_inventory")
        .int(i64::try_from(node_id).unwrap_or(-1))
        .int(reported_at)
        .text(body)
        .opt_text(serials_sealed)
        .bytes()
}

/// What a `node_inventory` row's signature covers, as a [`NodeReport`] (the message is
/// [`inventory_msg`], byte for byte).
struct InventoryReport<'a> {
    node_id: u64,
    reported_at: i64,
    body: &'a str,
    serials_sealed: Option<&'a str>,
}

impl NodeReport for InventoryReport<'_> {
    const TABLE: &'static str = "node_inventory";

    fn node_id(&self) -> u64 {
        self.node_id
    }

    fn message(&self) -> Vec<u8> {
        inventory_msg(
            self.node_id,
            self.reported_at,
            self.body,
            self.serials_sealed,
        )
    }
}

impl InventoryRow {
    /// The node's signed row of `inv`.
    pub fn sign(
        seed: &Seed,
        inv: &Inventory,
        serials_sealed: Option<String>,
    ) -> Result<InventoryRow, String> {
        let body = serde_json::to_string(inv).map_err(|e| e.to_string())?;
        let sig = NodeSigned::sign(
            InventoryReport {
                node_id: inv.node_id,
                reported_at: inv.reported_at,
                body: &body,
                serials_sealed: serials_sealed.as_deref(),
            },
            seed,
        )
        .sig()
        .to_string();
        Ok(InventoryRow {
            node_id: inv.node_id,
            reported_at: inv.reported_at,
            sig,
            body,
            serials_sealed,
        })
    }

    /// The inventory, after the signature check against the node's key (`nodes.sign_pubkey`)
    /// and the size bounds.
    pub fn verify(&self, sign_pubkey: &str) -> Result<Inventory, String> {
        if self.body.len() > MAX_INVENTORY_BYTES.to_usize() {
            return Err(format!(
                "the report is longer than {MAX_INVENTORY_BYTES} bytes",
                MAX_INVENTORY_BYTES = MAX_INVENTORY_BYTES.get()
            ));
        }
        NodeSigned::new(
            InventoryReport {
                node_id: self.node_id,
                reported_at: self.reported_at,
                body: &self.body,
                serials_sealed: self.serials_sealed.as_deref(),
            },
            self.sig.as_str(),
        )
        .verify(self.node_id, sign_pubkey)
        .map_err(|why| match why {
            Refused::BadSignature => {
                "the report's signature does not verify under the node's key".to_string()
            }
            Refused::NamesAnotherNode => "the report names another node".to_string(),
        })?;
        let inv: Inventory =
            serde_json::from_str(&self.body).map_err(|e| format!("the report: {e}"))?;
        if inv.node_id != self.node_id {
            return Err("the report names another node".to_string());
        }
        inv.bounded()?;
        Ok(inv)
    }
}

/// Model prefixes of drive-managed or host-managed SMR disks seen in the field (WD Red EFAX,
/// Seagate desktop DM00x and the 2.5" LM lines, Toshiba P300 / MQ04, WD and HGST host-managed).
pub const SMR_MODELS: &[&str] = &[
    "WDC WD20EFAX",
    "WDC WD30EFAX",
    "WDC WD40EFAX",
    "WDC WD60EFAX",
    "WD20EFAX",
    "WD30EFAX",
    "WD40EFAX",
    "WD60EFAX",
    "ST2000DM008",
    "ST3000DM007",
    "ST4000DM004",
    "ST6000DM003",
    "ST8000DM004",
    "ST5000LM000",
    "ST4000LM024",
    "ST2000LM015",
    "TOSHIBA DT02ABA",
    "DT02ABA",
    "TOSHIBA MQ04",
    "MQ04",
    "HSH721414",
    "HSH721415",
    "HSH721416",
    "HSMR",
];

/// Model prefixes of enterprise CMR families (allow-list): WD / HGST Ultrastar, WD Gold, Seagate
/// Exos and enterprise NM lines, Toshiba MG.
pub const ENTERPRISE_CMR_MODELS: &[&str] = &[
    "WDC WUH72",
    "WUH72",
    "WDC WUS72",
    "WUS72",
    "HGST HUH72",
    "HUH72",
    "HGST HUS72",
    "HUS72",
    "WDC WD161KRYZ",
    "WD161KRYZ",
    "WD141KRYZ",
    "WD121KRYZ",
    "WD102KRYZ",
    "WD8004FRYZ",
    "ST8000NM",
    "ST10000NM",
    "ST12000NM",
    "ST14000NM",
    "ST16000NM",
    "ST18000NM",
    "ST20000NM",
    "ST22000NM",
    "ST24000NM",
    "TOSHIBA MG0",
    "TOSHIBA MG1",
    "MG06",
    "MG07",
    "MG08",
    "MG09",
    "MG10",
];

fn model_on(list: &[&str], model: &str) -> bool {
    let m = model.trim().to_ascii_uppercase();
    list.iter().any(|p| m.starts_with(&p.to_ascii_uppercase()))
}

pub fn smr_model(model: &str) -> bool {
    model_on(SMR_MODELS, model)
}

pub fn enterprise_cmr_model(model: &str) -> bool {
    model_on(ENTERPRISE_CMR_MODELS, model)
}

/// A disk's weight by age: 1000 new, falling linearly to 500 at 70,000 power-on hours and
/// staying there. An old disk holds less, so its loss costs less to repair; age is never a
/// refusal.
pub fn age_weight_milli(power_on_hours: u64) -> u32 {
    let h = power_on_hours.min(70_000);
    1000 - u32::try_from(h * 500 / 70_000).unwrap_or(500)
}

/// Whether a disk may enter burn-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "verdict")]
pub enum Verdict {
    /// It may, with this weight.
    Admit {
        weight_milli: u32,
    },
    Refuse {
        why: String,
    },
}

/// The capacity in the map of a disk that stands in for one (a directory in process mode, a
/// VM's virtual disk): the 16 TB disks of the first server, whatever the stand-in's own size, so
/// placement weighs every disk of a dev stack alike and the price ladder's capacity gate sells
/// in dev what it would sell on that server.
pub const STAND_IN_DISK_GB: u32 = 16_000;

/// Admission of one data disk. A local VM's virtual disks (`virtual_disks`: what QEMU reports
/// says nothing about media) and process mode's directories (transport `dir`) are admitted at
/// full weight.
pub fn admit(d: &InvDisk, virtual_disks: bool) -> Verdict {
    let refuse = |why: String| Verdict::Refuse { why };
    if virtual_disks || d.transport == "dir" {
        return Verdict::Admit { weight_milli: 1000 };
    }
    if let Verdict::Refuse { why } = admit_model(d) {
        return refuse(why);
    }
    let Some(s) = d.smart.as_ref().filter(|s| s.readable) else {
        return refuse(format!(
            "SMART is not readable on {}: put the controller in HBA mode",
            d.dev
        ));
    };
    if s.passed == Some(false) {
        return refuse(format!("{}: SMART overall health failed", d.dev));
    }
    // K5: a summary that says nothing about the disk's health (a SAS disk that answers only its
    // temperature page) is no evidence of a clean disk: neither an overall status nor a single
    // defect counter, so it is not admitted on a guess
    let no_counter = [
        s.reallocated,
        s.pending,
        s.uncorrectable,
        s.offline_uncorrectable,
    ]
    .iter()
    .all(Option::is_none);
    if s.passed.is_none() && no_counter {
        return refuse(format!(
            "{}: SMART reports neither its overall health nor a defect counter: nothing says the disk is sound",
            d.dev
        ));
    }
    let over = |v: Option<u64>, limit: u64| v.is_some_and(|v| v > limit);
    if over(s.reallocated, 10) {
        return refuse(format!(
            "{}: {} reallocated sectors",
            d.dev,
            s.reallocated.unwrap_or(0)
        ));
    }
    for (name, v) in [
        ("pending sectors", s.pending),
        ("reported uncorrectable errors", s.uncorrectable),
        ("offline uncorrectable sectors", s.offline_uncorrectable),
    ] {
        if over(v, 0) {
            return refuse(format!("{}: {} {name}", d.dev, v.unwrap_or(0)));
        }
    }
    Verdict::Admit {
        weight_milli: age_weight_milli(s.power_on_hours.unwrap_or(0)),
    }
}

/// Admission's rules about what a disk is, without its SMART counters: a RAID volume, a zoned or
/// known SMR model, a spinning disk with TRIM, a model off the enterprise CMR list are refused.
/// A blank disk is judged by them before it is formatted; its SMART comes with its burn-in.
pub fn admit_model(d: &InvDisk) -> Verdict {
    let refuse = |why: String| Verdict::Refuse { why };
    if d.raid_virtual {
        return refuse(format!(
            "{} is a RAID controller's virtual disk, not the disk itself",
            d.dev
        ));
    }
    let zoned = d.zoned.trim();
    if !zoned.is_empty() && zoned != "none" {
        return refuse(format!("{} is a zoned ({zoned}) SMR disk", d.dev));
    }
    if smr_model(&d.model) {
        return refuse(format!("{} ({}) is a known SMR model", d.dev, d.model));
    }
    if d.rotational && d.trim == Some(true) {
        return refuse(format!(
            "{} ({}) spins and supports TRIM: almost always drive-managed SMR",
            d.dev, d.model
        ));
    }
    if !enterprise_cmr_model(&d.model) {
        return refuse(format!(
            "{} ({}) is not on the enterprise CMR list (NAS and desktop models are refused)",
            d.dev, d.model
        ));
    }
    Verdict::Admit { weight_milli: 1000 }
}

/// How a burn-in run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BurnInResult {
    Passed,
    Failed,
    Aborted,
}

/// A node's signed statement about one burn-in run of one disk. The node that ran it signs it
/// with its node key; `azctl map plan` lets a disk become `In` only with a passed record of the
/// disk's own server for that exact serial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnInRecord {
    /// The disk's serial: the gate matches it against the operator's inventory.
    pub serial: String,
    /// [`disk_tag`] of the serial on this node.
    pub tag: String,
    /// The model and size the burn-in saw (a disk that is not what it claims fails).
    pub model: String,
    pub capacity_bytes: u64,
    /// The node that ran it: only the disk's own server's record counts.
    pub node_id: u64,
    /// Unique per run (`br_<random>`).
    pub run_id: String,
    /// When the run started and ended; the newest record of a disk decides.
    pub started_at: i64,
    pub finished_at: i64,
    pub result: BurnInResult,
    /// SMART before and after: a counter that grew fails the run.
    pub smart_before: SmartSummary,
    pub smart_after: SmartSummary,
    /// What failed, in a sentence; empty when it passed.
    #[serde(default)]
    pub reason: String,
}

fn opt_u(v: Option<u64>) -> Option<i64> {
    v.map(|v| i64::try_from(v).unwrap_or(i64::MAX))
}

fn smart_fields(m: Msg, s: &SmartSummary) -> Msg {
    m.int(i64::from(s.readable))
        .opt_int(s.passed.map(i64::from))
        .opt_int(opt_u(s.reallocated))
        .opt_int(opt_u(s.pending))
        .opt_int(opt_u(s.uncorrectable))
        .opt_int(opt_u(s.offline_uncorrectable))
        .opt_int(opt_u(s.command_timeouts))
        .opt_int(opt_u(s.crc_errors))
        .opt_int(s.temp_c)
        .opt_int(opt_u(s.power_on_hours))
}

impl BurnInRecord {
    /// What the signature covers: every field, typed and in a fixed order.
    pub fn msg(&self) -> Vec<u8> {
        let result = match self.result {
            BurnInResult::Passed => "passed",
            BurnInResult::Failed => "failed",
            BurnInResult::Aborted => "aborted",
        };
        let m = Msg::new("burnin_records")
            .text(&self.serial)
            .text(&self.tag)
            .text(&self.model)
            .int(i64::try_from(self.capacity_bytes).unwrap_or(i64::MAX))
            .int(i64::try_from(self.node_id).unwrap_or(-1))
            .text(&self.run_id)
            .int(self.started_at)
            .int(self.finished_at)
            .text(result);
        let m = smart_fields(m, &self.smart_before);
        smart_fields(m, &self.smart_after)
            .text(&self.reason)
            .bytes()
    }

    /// The node's signature (base64).
    pub fn sign(&self, seed: &Seed) -> String {
        NodeSigned::sign(self, seed).sig().to_string()
    }

    pub fn verifies(&self, sign_pubkey: &str, sig: &str) -> bool {
        NodeSigned::new(self, sig)
            .verify(self.node_id, sign_pubkey)
            .is_ok()
    }
}

impl NodeReport for BurnInRecord {
    const TABLE: &'static str = "burnin_records";

    fn node_id(&self) -> u64 {
        self.node_id
    }

    fn message(&self) -> Vec<u8> {
        self.msg()
    }
}

/// One `burnin_records` row: the searchable columns in the clear, the record (with its serial)
/// sealed to the operator's inventory key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnInRow {
    /// The record's run, node, disk tag, result and times, in the clear for queries.
    pub run_id: String,
    pub node_id: u64,
    pub disk_tag: String,
    pub result: BurnInResult,
    pub started_at: i64,
    pub finished_at: i64,
    /// The [`BurnInRecord`] as JSON, sealed to the operator's inventory key.
    pub body_sealed: String,
    /// The node's signature over [`BurnInRecord::msg`].
    pub sig: String,
}

/// What the operator keeps about a server: never in the map, sealed in `operator_inventory`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// The provider's name in the environment (`azctl providers list`); empty: not recorded.
    pub provider: String,
    /// The provider's order or contract number.
    #[serde(default)]
    pub provider_ref: String,
    /// The building or site, as the provider names it.
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub public_addrs: Vec<String>,
    #[serde(default)]
    pub private_addrs: Vec<String>,
    /// The IPMI / iDRAC address (its credentials live in the secrets repo).
    #[serde(default)]
    pub ipmi_addr: String,
    /// The uplink the contract promises, Gbit/s.
    #[serde(default)]
    pub link_gbit: u32,
    /// The operator's notes.
    #[serde(default)]
    pub notes: String,
}

/// What the operator keeps about a disk: its serial and model, by the disk's tag.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskInfo {
    /// The serial printed on the disk: what `disk replace <serial>` and the technician use.
    pub serial: String,
    /// The model, for the ledger.
    #[serde(default)]
    pub model: String,
    /// The operator's notes (where it came from, a batch).
    #[serde(default)]
    pub notes: String,
}

/// The money side of a server or disk, for the books and the write-off: one sealed row in
/// `assets`, linked to the server id or the disk's tag (its serial is inside).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// `server` or `disk`.
    pub kind: String,
    /// The server (for a server) or the disk's serial (for a disk) it belongs to.
    #[serde(default)]
    pub server_id: Option<u64>,
    #[serde(default)]
    pub disk_serial: Option<String>,
    /// What was paid once, in cents, and in which currency (`EUR`).
    #[serde(default)]
    pub purchase_price_cents: Option<i64>,
    #[serde(default)]
    pub currency: String,
    /// `YYYY-MM-DD`.
    #[serde(default)]
    pub purchase_date: Option<String>,
    /// The invoice's number and who issued it, for the books.
    #[serde(default)]
    pub invoice_ref: String,
    #[serde(default)]
    pub supplier: String,
    /// For a rented server: the monthly rent in cents, and the terms (notice period, minimum).
    #[serde(default)]
    pub monthly_rent_cents: Option<i64>,
    #[serde(default)]
    pub contract_terms: String,
    /// `straight-line`, `one-year` (computer hardware, BMF 2022), `immediate` (a low-value
    /// asset), `pool` (the Sammelposten), `expense` (a replacement part) or `none` (rented); the
    /// books read it through `azlin_tax::assets::Method::parse`.
    #[serde(default)]
    pub depreciation_method: String,
    /// Months over which a straight-line write-off spreads the price.
    #[serde(default)]
    pub useful_life_months: Option<u32>,
    /// `reverse-charge` (a supplier in another EU country), `domestic-19`, `domestic-7`, `none`.
    #[serde(default)]
    pub vat_treatment: String,
    /// The operator's notes.
    #[serde(default)]
    pub notes: String,
    /// `YYYY-MM-DD` it left the company (sold, scrapped); the books write it off through that
    /// month and take its remaining book value out.
    #[serde(default)]
    pub disposed_on: Option<String>,
    /// What a buyer paid for it, net, in cents (0 when scrapped).
    #[serde(default)]
    pub disposal_proceeds_cents: Option<i64>,
    /// Why it left, for the books (never a buyer's name).
    #[serde(default)]
    pub disposal_reason: String,
}
