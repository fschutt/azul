//! Finds `node.toml`, the node's configuration. init tries three places in order: QEMU's fw_cfg
//! (the local dev VMs), the volumes (ESPs) labelled `AZLINESP`, and, once DHCP has given the
//! node an address, a cloud's link-local metadata service (the server's user data at the
//! EC2-style `/latest/user-data`). Provisioning writes node.toml to the ESP, so the metadata
//! service is the fallback of a server created with its node.toml as user data. One look at the
//! sources is a tick of `config_source`'s reconciler, made again and again until node.toml is found.
//!
//! s3d may ask to change node.toml while the node runs. It cannot write the ESP itself, so it
//! leaves requests in a directory and init applies them ([`answer_node_toml_changes`]).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use rustix::mount::MountFlags;

use azlin_proto::units::ByteSize;

use super::beneath::{Beneath, Kind};
use super::census::Census;
use super::disks;
use super::own_settings;
use super::parse::BootedPartition;
use super::sys::Bounded;
use super::upgrade::current_slot;
use crate::contract::files::NODE_TOML_MAX;
use crate::s3d::admin::Files;

pub const FW_CFG: &str = "/sys/firmware/qemu_fw_cfg/by_name/opt/azlin/node.toml/raw";
pub const ESP_MOUNT: &str = "/boot/esp";
pub const METADATA_URL: &str = "169.254.169.254:80";
pub const METADATA_PATH: &str = "/latest/user-data";
/// How long one mount of an ESP may take.
const ESP_MOUNT_LIMIT: Duration = Duration::from_secs(30);

/// Where node.toml came from. [`answer_node_toml_changes`] uses it to decide whether a change can
/// be stored at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// QEMU's fw_cfg, set on the host. The node cannot change it.
    FwCfg,
    /// The node.toml of the running release on the ESP ([`own_settings`]). The only source init can write
    /// changes back to.
    Esp,
    /// A cloud's metadata service. The node cannot change it.
    Metadata,
}

/// What a look for node.toml on the disks came to ([`local`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Looked {
    /// node.toml, and where it came from.
    Found(Source, String),
    /// None on any disk init could read. What the look saw on the way (a volume that did not mount,
    /// several volumes) is said by the caller, once.
    Nothing(Vec<String>),
    /// The look could not be made now: the disk worker is busy, or the look has not finished.
    Unavailable(String),
}

/// What reading the node.toml of one volume came to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OnVolume {
    /// The file.
    Has(String),
    /// The volume reads, and has no node.toml (or an empty one).
    Without,
    /// The volume did not mount or the file did not read: why.
    Unreadable(String),
}

/// The ESP volumes as the look reads them: the real ones ([`System`]), a fake in the tests.
trait Volumes {
    /// The volume init mounts at [`ESP_MOUNT`] - read-only, and left mounted: the upgrades use it.
    fn read_main(&mut self, dev: &str, notes: &mut Vec<String>) -> OnVolume;
    /// Another volume: mounted read-only on the side for the read, and let go of.
    fn read_side(&mut self, dev: &str, notes: &mut Vec<String>) -> OnVolume;
}

/// Which of the `AZLINESP` volumes the firmware booted from (WO-11, REVIEW-INIT I16).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Booted {
    /// Not known: this is no UEFI boot, or the boot entry names no partition (a CD, the network),
    /// or it could not be read for good. The first volume is the main one, and every volume is
    /// looked at.
    Unknown,
    /// Exactly one volume is the partition the boot entry names (index into the volumes): the
    /// node's own ESP, and the only one looked at.
    One(usize),
    /// Several volumes are the partition the entry names - disks written from one image have one
    /// layout - so the firmware's entry cannot tell them apart (indices, in device order). The
    /// first of them is the main one, and every volume is looked at.
    Ambiguous(Vec<usize>),
    /// The entry names a partition that none of the volumes is.
    Absent,
}

impl Booted {
    /// The volume init mounts at [`ESP_MOUNT`].
    fn main(&self) -> usize {
        match self {
            Booted::One(i) => *i,
            Booted::Ambiguous(v) => v.first().copied().unwrap_or(0),
            Booted::Unknown | Booted::Absent => 0,
        }
    }

    /// Whether only the main volume is the node's own and the others are not looked at.
    fn only_main(&self) -> bool {
        matches!(self, Booted::One(_))
    }
}

/// A volume's place on its disk, in bytes: sysfs counts 512-byte sectors, the firmware counts the
/// disk's logical blocks, so both are brought to bytes before they are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Geometry {
    /// The partition number (`/sys/class/block/<part>/partition`).
    number: u64,
    /// Where the partition starts on the disk.
    start: ByteSize,
    /// How long the partition is.
    len: ByteSize,
    /// The disk's logical block size: the firmware's unit.
    block: ByteSize,
}

impl Geometry {
    /// Whether this volume is the partition the boot entry `b` names.
    fn is(&self, b: &BootedPartition) -> bool {
        self.number == u64::from(b.number)
            && self.block.checked_mul(b.first_block) == Some(self.start)
            && self.block.checked_mul(b.blocks) == Some(self.len)
    }
}

/// Which of the volumes (`geometries`, one per volume in device order, none where a volume's place
/// is not known: a whole-disk FAT image has no partition) the boot entry `b` names.
fn pick_booted(b: &BootedPartition, geometries: &[Option<Geometry>]) -> Booted {
    let hits: Vec<usize> = geometries
        .iter()
        .enumerate()
        .filter(|(_, g)| g.is_some_and(|g| g.is(b)))
        .map(|(i, _)| i)
        .collect();
    match hits.as_slice() {
        [] => Booted::Absent,
        [one] => Booted::One(*one),
        _ => Booted::Ambiguous(hits),
    }
}

/// The folder the kernel makes when the firmware booted this node through UEFI.
const EFI_DIR: &str = "/sys/firmware/efi";
/// efivarfs's mount point.
const EFIVARS: &str = "/sys/firmware/efi/efivars";
/// How long the read of the firmware's boot entry may take; a firmware service that hangs costs
/// one stuck call, never the worker.
const EFIVARS_LIMIT: Duration = Duration::from_secs(10);
/// The most a boot entry is read for (entries are a few hundred bytes).
const BOOT_ENTRY_CAP: u64 = 8192;
/// How often the boot entry may fail to read before the volumes are chosen without it.
const ENTRY_TRIES: u32 = 3;

/// The partition the firmware booted from, once read: it does not change in this boot.
static BOOTED: OnceLock<BootedPartition> = OnceLock::new();
/// The reads of the boot entry that failed.
static ENTRY_FAILS: AtomicU32 = AtomicU32::new(0);

/// What reading the firmware's boot entry came to.
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    /// The partition it names.
    Partition(BootedPartition),
    /// It names none: this is no UEFI boot, or the entry is a CD, the network or another shape.
    Nothing,
}

/// The most a sysfs number is read for: a dozen digits and the newline.
const SYSFS_LINE_MAX: ByteSize = ByteSize::new(64);

/// The number as the first line of a sysfs file. The size of the file is not asked: sysfs says
/// every text attribute is a page (4096 bytes) long, so a reader that refused a file over its cap
/// refused all of them and the booted volume was never found (X-DELTA-NODE-INIT-1). A file that is
/// missing stays `NotFound`.
fn sysfs_number(path: &std::path::Path) -> std::io::Result<u64> {
    let line = crate::util::safe_fs::read_attr_line(path, SYSFS_LINE_MAX)?;
    line.trim().parse().map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{}: {line:?} is no number ({e})", path.display()),
        )
    })
}

/// The place of the volume `dev` (`/dev/sda2`) on its disk, from the sysfs block class `class`
/// (`/sys/class/block`). `Ok(None)`: the device is no partition (a whole-disk image has no
/// `partition` file), so the firmware's entry cannot name it. `Err`: a file that does not read,
/// with its name.
fn geometry_in(class: &std::path::Path, dev: &str) -> Result<Option<Geometry>, String> {
    let name = dev
        .strip_prefix("/dev/")
        .ok_or_else(|| format!("{dev} is no device path"))?;
    let part = class.join(name);
    let number = match sysfs_number(&part.join("partition")) {
        Ok(n) => n,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let sectors = |file: &str| -> Result<ByteSize, String> {
        let path = part.join(file);
        let n = sysfs_number(&path).map_err(|e| e.to_string())?;
        ByteSize::new(n)
            .checked_mul(512)
            .ok_or_else(|| format!("{}: {n} sectors is more than a disk holds", path.display()))
    };
    let disk = disks::parent_disk_in(class, name);
    let block_file = class.join(disk).join("queue/logical_block_size");
    Ok(Some(Geometry {
        number,
        start: sectors("start")?,
        len: sectors("size")?,
        block: ByteSize::new(sysfs_number(&block_file).map_err(|e| e.to_string())?),
    }))
}

/// Reads `BootCurrent` and the entry it names from efivarfs, mounting it read-only first.
fn read_boot_entry() -> Result<Entry, String> {
    let dir = std::path::Path::new(EFIVARS);
    if disks::mounted_as(EFIVARS, Some("efivarfs")) != Some(true) {
        super::sys::mount(
            "efivarfs",
            EFIVARS,
            "efivarfs",
            MountFlags::RDONLY | MountFlags::NOSUID | MountFlags::NODEV | MountFlags::NOEXEC,
            "",
        )
        .map_err(|e| format!("mount efivarfs at {EFIVARS}: {e}"))?;
    }
    let read = |name: String| {
        let path = dir.join(name);
        match crate::util::safe_fs::read_regular(&path, BOOT_ENTRY_CAP) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    };
    let Some(current) = read(super::parse::efi_boot_current_file())? else {
        return Ok(Entry::Nothing);
    };
    let Some(number) = super::parse::efi_boot_current(&current) else {
        return Err("BootCurrent is not a boot entry number".to_string());
    };
    let Some(entry) = read(super::parse::efi_boot_entry_file(number))? else {
        // a transient entry the firmware made for a device (no variable behind it)
        return Ok(Entry::Nothing);
    };
    Ok(super::parse::efi_boot_partition(&entry).map_or(Entry::Nothing, Entry::Partition))
}

/// Whether the firmware booted through UEFI: `dir` (`/sys/firmware/efi`) is there. `Err` when it cannot be looked at.
fn efi_booted(dir: &std::path::Path) -> Result<bool, String> {
    crate::util::present::dir(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The partition the firmware booted from: `Ok(None)` when there is none to name, `Err` when the
/// entry could not be read (said by the caller).
fn booted_partition() -> Result<Option<BootedPartition>, String> {
    if let Some(b) = BOOTED.get() {
        return Ok(Some(*b));
    }
    // a BIOS boot or a direct kernel boot has no variables; a stat that FAILS is no such answer (X-ARCH30-3A-17: it was read
    // as one, "the volume that booted is not known", and the first volume became the main one): `booted_among` looks again
    if !efi_booted(std::path::Path::new(EFI_DIR))? {
        return Ok(None);
    }
    match super::sys::run_bounded("efivars", "efivars", EFIVARS_LIMIT, read_boot_entry) {
        Bounded::Done(Ok(Entry::Partition(b))) => Ok(Some(*BOOTED.get_or_init(|| b))),
        Bounded::Done(Ok(Entry::Nothing)) => Ok(None),
        Bounded::Done(Err(why)) => Err(why),
        other => Err(other
            .unanswered("the read of the firmware's boot entry", EFIVARS_LIMIT)
            .unwrap_or_else(|| "the read of the firmware's boot entry did not finish".to_string())),
    }
}

/// Which of the volumes `esps` the firmware booted from. `Err`: the boot entry could not be read
/// (said, and the look is made again) for the first [`ENTRY_TRIES`] failures; after that the
/// volumes are chosen without it, and `notes` says why.
fn booted_among(esps: &[String], notes: &mut Vec<String>) -> Result<Booted, String> {
    let entry = match booted_partition() {
        Ok(entry) => entry,
        Err(why) => {
            let fails = ENTRY_FAILS
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1);
            if fails < ENTRY_TRIES {
                return Err(format!(
                    "the firmware's boot entry could not be read ({why}); looked at again before a volume is chosen"
                ));
            }
            notes.push(format!(
                "the firmware's boot entry could not be read ({why}): the volume that booted is not known"
            ));
            return Ok(Booted::Unknown);
        }
    };
    let Some(b) = entry else {
        return Ok(Booted::Unknown);
    };
    Ok(choose_booted(
        &b,
        esps,
        std::path::Path::new(disks::CLASS_BLOCK),
        notes,
    ))
}

/// Which of the volumes `esps` the firmware's boot entry `b` names, by the places sysfs (the block
/// class `class`) gives them. A volume whose place does not read is said, and then the entry
/// cannot be matched for certain: a match among the others might be the old disk of the same
/// layout while the booted one is the volume that did not read, so the choice is [`Booted::Unknown`]
/// (the first volume is the main one, every volume is looked at).
fn choose_booted(
    b: &BootedPartition,
    esps: &[String],
    class: &std::path::Path,
    notes: &mut Vec<String>,
) -> Booted {
    let mut unread = false;
    let geometries: Vec<Option<Geometry>> = esps
        .iter()
        .map(|dev| match geometry_in(class, dev) {
            Ok(place) => place,
            Err(why) => {
                unread = true;
                notes.push(format!(
                    "the place of {dev} on its disk could not be read ({why}): the volume that booted is not known"
                ));
                None
            }
        })
        .collect();
    if unread {
        return Booted::Unknown;
    }
    let booted = pick_booted(b, &geometries);
    match &booted {
        Booted::Absent => notes.push(format!(
            "the firmware booted partition {} at block {}, which is none of the AZLINESP volumes ({})",
            b.number,
            b.first_block,
            esps.join(", ")
        )),
        Booted::Ambiguous(v) => notes.push(format!(
            "{} AZLINESP volumes ({}) are the partition the firmware booted (number {}, block {}): disks written from one image have one layout, so the boot entry cannot tell them apart",
            v.len(),
            v.iter()
                .filter_map(|i| esps.get(*i))
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            b.number,
            b.first_block
        )),
        Booted::One(_) | Booted::Unknown => {}
    }
    booted
}

/// node.toml from fw_cfg or, failing that, a volume labelled `AZLINESP`. Neither needs the network.
/// The main ESP is mounted read-only at [`ESP_MOUNT`] if it is not mounted yet. It touches the
/// disks, so it runs on the disk worker, and it is made again and again until node.toml is found
/// (`config_source`).
pub fn local() -> Looked {
    if let Ok(s) = crate::util::safe_fs::read_regular_string(std::path::Path::new(FW_CFG), 1 << 20)
    {
        if !s.trim().is_empty() {
            return Looked::Found(Source::FwCfg, s);
        }
    }
    let esps = Census::take().fat_volumes(azlin_proto::node_toml::labels::ESP);
    let mut notes = Vec::new();
    // with one volume there is nothing to choose, and the firmware is not asked
    let booted = if esps.len() > 1 {
        match booted_among(&esps, &mut notes) {
            Ok(b) => b,
            Err(why) => return Looked::Unavailable(why),
        }
    } else {
        Booted::Unknown
    };
    node_toml_from(&esps, &booted, notes, &mut System)
}

/// node.toml from the volumes `esps` (device paths, in device order). The main volume - the one the
/// firmware booted if that is known, else the first - is read first, and is the one the upgrades
/// use. With the booted volume known, only it is read: it is the node's own, and a node.toml of
/// another disk (an old boot disk moved with `node move --keep-data`) is another node's identity.
/// Unknown, every volume is tried in turn: the first may hold none while a medium that enumerated
/// beside it does (REVIEW28 B7-5). `notes` are what the look saw before, and goes on to see.
fn node_toml_from(
    esps: &[String],
    booted: &Booted,
    mut notes: Vec<String>,
    vols: &mut impl Volumes,
) -> Looked {
    let main = booted.main();
    let Some(main_dev) = esps.get(main) else {
        return Looked::Nothing(notes);
    };
    if esps.len() > 1 && matches!(booted, Booted::Unknown | Booted::Absent) {
        notes.push(format!(
            "several AZLINESP volumes ({}): the firmware's boot entry does not say which one booted; node.toml is looked for on {main_dev} first, then on the others, and upgrades use {main_dev}",
            esps.join(", ")
        ));
    }
    match vols.read_main(main_dev, &mut notes) {
        OnVolume::Has(text) => return Looked::Found(Source::Esp, text),
        OnVolume::Without => {}
        OnVolume::Unreadable(why) => notes.push(why),
    }
    if booted.only_main() {
        return Looked::Nothing(notes);
    }
    for (i, dev) in esps.iter().enumerate() {
        if i == main {
            continue;
        }
        match vols.read_side(dev, &mut notes) {
            OnVolume::Has(text) => {
                crate::initlog!(
                    "node.toml is on {dev}, not on {main_dev}, the volume the upgrades use"
                );
                return Looked::Found(Source::Esp, text);
            }
            OnVolume::Without => {}
            OnVolume::Unreadable(why) => notes.push(why),
        }
    }
    Looked::Nothing(notes)
}

/// The node.toml for the release in `slot` under the mounted volume `root`.
fn read_node_toml(root: &std::path::Path, slot: &str) -> OnVolume {
    if let Some(said) = own_settings::passed_over(root, slot) {
        crate::initwarn!("{said}");
    }
    match own_settings::look(root, slot) {
        (_, Ok(text)) => OnVolume::Has(text),
        (_, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => OnVolume::Without,
        (file, Err(e)) => OnVolume::Unreadable(format!("{}: {e}", file.display())),
    }
}

/// How the ESP is mounted, whether to be read only or not: it holds no program that the running system
/// starts, no device, and nothing that gives rights.
pub const ESP_FLAGS: MountFlags = MountFlags::NOATIME
    .union(MountFlags::NOSUID)
    .union(MountFlags::NODEV)
    .union(MountFlags::NOEXEC);
/// Its files are for root alone (FAT knows no owner): node.toml holds the seed of the node. The kernel
/// keeps this over a remount.
const ESP_OPTIONS: &str = "umask=0077";

/// Mounts the FAT volume `dev` read-only at `at`, within [`ESP_MOUNT_LIMIT`].
pub(super) fn mount_read_only(dev: &str, at: &str) -> Result<(), String> {
    let (src, to) = (dev.to_string(), at.to_string());
    let mounted = super::sys::run_bounded(
        &format!("mount:{at}"),
        "mount-esp",
        ESP_MOUNT_LIMIT,
        move || {
            super::sys::mount(
                &src,
                &to,
                "vfat",
                ESP_FLAGS | MountFlags::RDONLY,
                ESP_OPTIONS,
            )
        },
    );
    match mounted {
        Bounded::Done(Ok(())) => Ok(()),
        Bounded::Done(Err(e)) => Err(format!("mount {dev} at {at}: {e}")),
        Bounded::TimedOut => Err(format!(
            "mount {dev} at {at} did not answer within {} s (a dying disk?)",
            ESP_MOUNT_LIMIT.as_secs()
        )),
        Bounded::Refused(why) => Err(format!("mount {dev} at {at} was not tried: {why}")),
    }
}

/// This node's volumes.
struct System;

/// What is mounted at [`ESP_MOUNT`], and what is done to it: the real mount ([`RealEsp`]), a fake in
/// the tests.
trait EspMount {
    /// The device mounted at [`ESP_MOUNT`] now; none: nothing is, or the mount table does not read.
    fn mounted(&mut self) -> Option<String>;
    /// Lets go of what is mounted there.
    fn umount(&mut self) -> Result<(), String>;
    /// Mounts `dev` there, read-only.
    fn mount(&mut self, dev: &str) -> Result<(), String>;
}

/// The volume `dev` mounted at [`ESP_MOUNT`]. Something else may be there already: after a panic
/// init runs again in the same boot and the earlier run mounted the volume it chose, and a look
/// that saw fewer volumes than a later one mounted the one it knew (a medium that enumerates late;
/// the later look chooses the booted one, or the first by device order). Reading what is mounted in
/// the name of the chosen volume read another volume's file as its own and never looked at the
/// chosen one (X-DELTA-NODE-INIT-6). What is there is let go of first - it is read-only, and
/// nothing uses it before node.toml is found - and `dev` mounted in its place; a volume that cannot
/// be let go of is an error, and the others are read as before.
fn mount_main(m: &mut impl EspMount, dev: &str, notes: &mut Vec<String>) -> Result<(), String> {
    match m.mounted() {
        Some(held) if held == dev => return Ok(()),
        Some(held) => {
            m.umount()
                .map_err(|e| format!("umount {ESP_MOUNT} ({held}) to read {dev}: {e}"))?;
            notes.push(format!(
                "{ESP_MOUNT} held {held}, which an earlier look chose; {dev} is the main volume now"
            ));
        }
        None => {}
    }
    m.mount(dev)
}

/// This machine's mount at [`ESP_MOUNT`].
struct RealEsp;

impl EspMount for RealEsp {
    fn mounted(&mut self) -> Option<String> {
        disks::mounted_source(ESP_MOUNT)
    }

    fn umount(&mut self) -> Result<(), String> {
        super::sys::umount(ESP_MOUNT).map_err(|e| e.to_string())
    }

    fn mount(&mut self, dev: &str) -> Result<(), String> {
        std::fs::create_dir_all(ESP_MOUNT).map_err(|e| format!("{ESP_MOUNT}: {e}"))?;
        mount_read_only(dev, ESP_MOUNT)
    }
}

impl Volumes for System {
    fn read_main(&mut self, dev: &str, notes: &mut Vec<String>) -> OnVolume {
        if let Err(why) = mount_main(&mut RealEsp, dev, notes) {
            return OnVolume::Unreadable(why);
        }
        read_node_toml(std::path::Path::new(ESP_MOUNT), &current_slot())
    }

    fn read_side(&mut self, dev: &str, notes: &mut Vec<String>) -> OnVolume {
        let at = format!("{}/esp-cfg", super::RUN_DIR);
        if let Err(e) = std::fs::create_dir_all(&at) {
            return OnVolume::Unreadable(format!("{at}: {e}"));
        }
        // a volume an earlier look could not let go of is not this one
        if disks::mounted_as(&at, Some("vfat")) == Some(true) {
            if let Err(e) = super::sys::umount(&at) {
                return OnVolume::Unreadable(format!("umount {at}: {e}"));
            }
        }
        if let Err(why) = mount_read_only(dev, &at) {
            return OnVolume::Unreadable(why);
        }
        let read = read_node_toml(std::path::Path::new(&at), &current_slot());
        if let Err(e) = super::sys::umount(&at) {
            notes.push(format!("umount {at}: {e}"));
        }
        read
    }
}

/// Whether s3d asked for a node.toml change: a `.json` request in `/run/azlin/config` (tmpfs, so
/// the main loop may look). The change itself is [`answer_node_toml_changes`], a job of the disk
/// worker.
pub fn changes_pending() -> bool {
    changes_pending_in(std::path::Path::new(crate::s3d::admin::CONFIG_DIR))
}

/// [`changes_pending`] of the request directory `dir`.
pub(crate) fn changes_pending_in(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
        // policy: a request directory that does not read has no request in it; the loop looks again
        .unwrap_or(false)
}

/// Applies the node.toml changes s3d asked for. s3d leaves each request as a JSON file in
/// `/run/azlin/config/`. init writes the change into the node.toml of the volumes that hold THIS
/// node's - the booted one and any copy on another disk of the node - and into `/run/azlin/node.toml`,
/// init's own copy. A node.toml of another node (an old boot disk moved
/// with `node move --keep-data`, a stick someone lent, the disk of a node that was replaced) is
/// never written: the change carries this node's control token, admin hash and master keys. When
/// node.toml did not come from an ESP there is nowhere to keep a change, so every request is
/// refused, as it is when no volume holds this node's file.
///
/// The booted ESP is read-write only while this runs. The other volumes are mounted read-only on the
/// side to be told whose they are, go read-write only when they are this node's, and are unmounted
/// again. It runs on the disk worker, never on init's main thread: the remount, the writes and the
/// flush of the ESP can wait for a dying disk (REVIEW28 B7-16, X-AR4-26).
pub fn answer_node_toml_changes(source: Option<Source>) {
    let dir = std::path::Path::new(crate::s3d::admin::CONFIG_DIR);
    answer_in(dir, source, &mut Machine::default());
}

/// What answering the requests in a directory needs of the machine it runs on: the files to write
/// (and the disks' state that takes), the rights of init's own copy, and letting go. The
/// machine's ([`Machine`]), and the pair tests' own: `answer_in` is the whole of init's answering
/// bar these three, so a test that calls it exercises the sweep, the refusal, the answer and the
/// order of the rest as init runs them (X-DELTA-NODE-INIT-18: `config_dir_pair` re-implemented
/// them, and removing any of them from the code that runs passed).
pub(crate) trait ChangeSite {
    /// The files this node's change is written to; or why there are none (the refusal s3d passes on to
    /// the operator). Whatever it took to get them is held until [`ChangeSite::release`].
    fn targets(&mut self) -> Result<Files, String>;
    /// `/run/azlin/node.toml` was written anew: it becomes init's own again, to be read only.
    fn keep_copy(&mut self);
    /// Everything is written, or nothing is: flush what was written, let go of what was mounted. Also
    /// after a [`ChangeSite::targets`] that failed.
    fn release(&mut self);
}

/// [`answer_node_toml_changes`] for the requests in `dir` on `site`: returns how many requests it
/// answered. The steps and their order: nothing to do without a request; what s3d planted that is
/// no regular file is swept away; a node.toml that did not come from the ESP is refused whole, in
/// words; the files are made ready ([`ChangeSite::targets`]), and refused whole when there are
/// none; the requests are answered on them; init's copy gets its rights; then the site lets go.
pub(crate) fn answer_in(
    dir: &std::path::Path,
    source: Option<Source>,
    site: &mut dyn ChangeSite,
) -> usize {
    if !changes_pending_in(dir) {
        return 0;
    }
    sweep_non_regular(dir);
    if let Some(why) = refusal(source) {
        return crate::s3d::admin::answer_requests(dir, &Files::default(), Some(why));
    }
    let targets = match site.targets() {
        Ok(targets) => targets,
        Err(why) => {
            let n = crate::s3d::admin::answer_requests(dir, &Files::default(), Some(&why));
            site.release();
            return n;
        }
    };
    let n = crate::s3d::admin::answer_requests(dir, &targets, None);
    site.keep_copy();
    site.release();
    crate::initlog!(
        "node.toml: {n} change(s) from s3d, {} file(s)",
        targets.len()
    );
    n
}

/// This machine: the booted ESP held read-write, the other volumes mounted on the side. Whoever
/// writes node.toml starts with `Machine::default()` and uses it through [`ChangeSite`]: `targets`
/// makes the files ready, `keep_copy` gives init's own copy its rights, `release` lets go of what
/// was mounted and is called however the writing ended.
#[derive(Default)]
pub(crate) struct Machine {
    hold: Option<super::upgrade::EspHold<'static>>,
    side: Vec<Side>,
}

impl ChangeSite for Machine {
    fn targets(&mut self) -> Result<Files, String> {
        // whose files may be written: the node that runs on the node.toml in /run
        let me = own_owner()?;
        self.hold = Some(
            super::upgrade::ESP
                .hold()
                .map_err(|e| format!("the ESP could not be remounted read-write: {e}"))?,
        );
        let main = disks::mounted_source(ESP_MOUNT);
        self.side = mount_sides(main.as_deref());
        let mut volumes = vec![(
            main.unwrap_or_else(|| ESP_MOUNT.to_string()),
            std::path::PathBuf::from(ESP_MOUNT),
        )];
        volumes.extend(
            self.side
                .iter()
                .map(|s| (s.dev.clone(), s.at.clone().into())),
        );
        let (mut files, notes) = files_on(&me, &volumes, &current_slot());
        for note in &notes {
            crate::initwarn!("node.toml change: {note}");
        }
        // a side volume that is this node's goes read-write; the others stay as they were mounted
        for s in &mut self.side {
            let on_it = |file: &std::path::PathBuf| file.starts_with(&s.at);
            if !files.of_this_release.iter().any(on_it) {
                continue;
            }
            match remount_rw(&s.at) {
                Ok(()) => s.writable = true,
                Err(why) => {
                    crate::initwarn!("{why}; its node.toml is not changed");
                    files.of_this_release.retain(|file| !on_it(file));
                    files.of_others.retain(|file| !on_it(file));
                }
            }
        }
        if files.of_this_release.is_empty() {
            return Err(nowhere_to_keep(&me, &notes));
        }
        files.of_this_release.push(super::NODE_TOML.into());
        Ok(files)
    }

    fn keep_copy(&mut self) {
        if let Err(e) = super::keep_for_init(super::NODE_TOML, super::ROOT) {
            crate::initwarn!("{}: its rights: {e}", super::NODE_TOML);
        }
    }

    fn release(&mut self) {
        // each side volume that was written is flushed alone before it goes (the booted one is, when
        // the hold is dropped): the files are fsynced already, and a flush of every disk waits for
        // the dead one
        for s in std::mem::take(&mut self.side) {
            if s.writable {
                if let Err(e) = super::sys::syncfs_bounded(&s.at, ESP_MOUNT_LIMIT) {
                    crate::initwarn!("{}: flush: {e}", s.at);
                }
            }
            if let Err(e) = super::sys::umount(&s.at) {
                crate::initwarn!("umount {}: {e}", s.at);
            }
        }
        drop(self.hold.take());
    }
}

/// A volume other than the booted one, mounted on the side for a node.toml change.
struct Side {
    /// The device.
    dev: String,
    /// Where it is mounted.
    at: String,
    /// It was remounted read-write: the change is written to it, and it is flushed.
    writable: bool,
}

/// The volumes labelled `AZLINESP` other than `main` (the device mounted at [`ESP_MOUNT`]), each
/// mounted READ-ONLY at `/run/azlin/esp<i>`: whose they are is read first, and only this node's
/// are remounted ([`remount_rw`]). A volume that does not mount is said and left out.
fn mount_sides(main: Option<&str>) -> Vec<Side> {
    let mut side = Vec::new();
    for (i, dev) in Census::take()
        .fat_volumes(azlin_proto::node_toml::labels::ESP)
        .iter()
        .enumerate()
    {
        if main == Some(dev.as_str()) {
            continue;
        }
        let at = format!("{}/esp{i}", super::RUN_DIR);
        if let Err(e) = std::fs::create_dir_all(&at) {
            crate::initwarn!("{at}: {e}");
            continue;
        }
        match mount_read_only(dev, &at) {
            Ok(()) => side.push(Side {
                dev: dev.clone(),
                at,
                writable: false,
            }),
            Err(why) => crate::initwarn!("{why}; its node.toml is not changed"),
        }
    }
    side
}

/// The volume mounted at `at` read-write, within [`ESP_MOUNT_LIMIT`].
fn remount_rw(at: &str) -> Result<(), String> {
    let target = at.to_string();
    let done = super::sys::run_bounded(
        &format!("remount:{at}"),
        "mount-esp",
        ESP_MOUNT_LIMIT,
        move || super::sys::remount(&target, ESP_FLAGS, ""),
    );
    match done {
        Bounded::Done(Ok(())) => Ok(()),
        Bounded::Done(Err(e)) => Err(format!("remount {at} read-write: {e}")),
        other => Err(other
            .unanswered(&format!("remount {at} read-write"), ESP_MOUNT_LIMIT)
            .unwrap_or_else(|| format!("remount {at} read-write did not finish"))),
    }
}

/// Whose node.toml it is: the node's number and the public halves of its seed's keys. The seed is a
/// secret and has no equality; the keys it makes are its fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Owner {
    node_id: u64,
    keys: (String, String),
}

impl Owner {
    /// The owner the node.toml text `text` names, of whichever release it is; why not when it does not
    /// parse (never a line of the text).
    fn of(text: &str) -> Result<Owner, String> {
        let named = azlin_proto::node_toml::Named::parse(text).map_err(|e| e.to_string())?;
        Ok(Owner {
            node_id: named.node_id,
            keys: named.seed.public_keys(),
        })
    }
}

/// This node: whose node.toml the node runs on (init's copy in /run). Why not, as the words of the
/// refusal s3d passes on, when the copy does not read or parse.
fn own_owner() -> Result<Owner, String> {
    own_owner_at(std::path::Path::new(super::NODE_TOML))
}

/// [`own_owner`] of the copy at `path`.
fn own_owner_at(path: &std::path::Path) -> Result<Owner, String> {
    let text = crate::util::safe_fs::read_regular_string(path, NODE_TOML_MAX).map_err(|e| {
        format!(
            "this node's own node.toml ({}) does not read: {e}",
            path.display()
        )
    })?;
    Owner::of(&text).map_err(|why| format!("this node's own node.toml does not parse: {why}"))
}

/// The files of the node `me` on `volumes` (a name to say each by, and where it is mounted), for a change
/// that the release in `slot` makes; and what is to be said about files of others. A volume whose own
/// node.toml is another node's gives none.
fn files_on(
    me: &Owner,
    volumes: &[(String, std::path::PathBuf)],
    slot: &str,
) -> (Files, Vec<String>) {
    let mut files = Files::default();
    let mut notes = Vec::new();
    for (name, root) in volumes {
        let (own, _) = own_settings::look(root, slot);
        let (this, mut said) = files_of_this_node(me, &[(name.clone(), own)]);
        notes.append(&mut said);
        if this.is_empty() {
            continue;
        }
        files.of_this_release.extend(this);
        let others = own_settings::others(root, slot);
        let others: Vec<_> = others
            .into_iter()
            .map(|file| (name.clone(), file))
            .collect();
        let (others, mut said) = files_of_this_node(me, &others);
        notes.append(&mut said);
        files.of_others.extend(others);
    }
    (files, notes)
}

/// The files of `candidates` (a name to say the volume by, and where its node.toml is) that belong
/// to the node `me`, and what is to be said about the others. A volume without the file is nothing
/// to say. A file of another node, or one that does not parse, is never written: the change carries
/// this node's control token, admin hash and master keys, and one written into another node's disk
/// is refused there or hands this node's secrets to whoever holds the stick (X-DELTA-NODE-INIT-8).
fn files_of_this_node(
    me: &Owner,
    candidates: &[(String, std::path::PathBuf)],
) -> (Vec<std::path::PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut notes = Vec::new();
    for (name, path) in candidates {
        match crate::util::safe_fs::read_regular_string(path, NODE_TOML_MAX) {
            Ok(text) => match Owner::of(&text) {
                Ok(owner) if owner == *me => files.push(path.clone()),
                Ok(owner) if owner.node_id == me.node_id => notes.push(format!(
                    "{name}: its node.toml has this node's number ({}) and another seed: not changed",
                    owner.node_id
                )),
                Ok(owner) => notes.push(format!(
                    "{name}: its node.toml is node {}'s, not this node's: not changed",
                    owner.node_id
                )),
                Err(why) => notes.push(format!(
                    "{name}: its node.toml does not parse ({why}): not changed"
                )),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => notes.push(format!("{name}: {}: {e}: not changed", path.display())),
        }
    }
    (files, notes)
}

/// Why a change is refused when no volume holds this node's node.toml: the words go to the operator.
fn nowhere_to_keep(me: &Owner, notes: &[String]) -> String {
    let mut why = format!(
        "no AZLINESP volume holds node.toml of node {} (this node's): there is nowhere to keep the change",
        me.node_id
    );
    for note in notes {
        why.push_str("; ");
        why.push_str(note);
    }
    why
}

/// Why every change s3d asks for is refused when node.toml came from `source` (none: this node has
/// no node.toml); None when it came from the ESP, the one place init can write a change back to.
/// The words go back to s3d as the `.failed` answer and from there to the operator.
pub(crate) fn refusal(source: Option<Source>) -> Option<&'static str> {
    match source {
        Some(Source::Esp) => None,
        Some(Source::FwCfg) => Some("node.toml comes from QEMU's fw_cfg: change it on the host"),
        Some(Source::Metadata) => Some("node.toml comes from the cloud's metadata service"),
        None => Some("this node has no node.toml"),
    }
}

/// Removes every entry in `dir` that is not a regular file (a symlink, a FIFO, a device, a
/// directory). s3d owns `dir`, and init runs as root: a symlink planted there could make init read
/// or write some other file. Every step goes through a handle on `dir` ([`Beneath`]): an entry is
/// told by `lstat` and removed by a call that never follows a link and cannot leave the directory,
/// so an entry swapped for a link between the two is removed as the link (REVIEW28 X-AR4-29).
/// s3d could still swap an entry after this sweep, so `answer_requests` also reads and writes only
/// through `util::safe_fs`.
pub(crate) fn sweep_non_regular(dir: &std::path::Path) {
    let Ok(tree) = Beneath::open(dir) else {
        return;
    };
    let Ok(entries) = tree.entries() else {
        return;
    };
    for e in entries {
        if e.kind == Kind::File {
            continue;
        }
        let at = dir.join(&e.name);
        match tree.remove_all(std::path::Path::new(&e.name)) {
            Ok(()) => crate::initwarn!("{}: not a regular file; removed", at.display()),
            Err(err) => crate::initwarn!("{}: not a regular file: {err}", at.display()),
        }
    }
}

/// node.toml from a cloud's metadata service: the server's user data, over plain HTTP on
/// the link-local address. Needs the network.
pub fn metadata() -> Option<(Source, String)> {
    let addr: std::net::SocketAddr = METADATA_URL.parse().ok()?;
    fetch_metadata(addr, Duration::from_secs(20)).map(|body| (Source::Metadata, body))
}

/// The largest user_data init takes (a node.toml is a few KiB).
const METADATA_CAP: usize = 1 << 20;

/// Fetches [`METADATA_PATH`] from `addr` and returns the body of a 200 answer, if it is not blank.
/// The whole read must finish within `total` and stay under [`METADATA_CAP`], so a slow or flooding
/// server cannot hold up the boot.
pub fn fetch_metadata(addr: std::net::SocketAddr, total: Duration) -> Option<String> {
    let deadline = std::time::Instant::now() + total;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5).min(total)).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(
        format!(
            "GET {METADATA_PATH} HTTP/1.0\r\nHost: 169.254.169.254\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return None;
        }
        s.set_read_timeout(Some(left)).ok()?;
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(chunk.get(..n)?);
                if buf.len() > METADATA_CAP {
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    let body = String::from_utf8_lossy(super::parse::http_ok_body(&buf)?).to_string();
    (!body.trim().is_empty()).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::node_toml::NodeToml;
    use std::time::Instant;

    /// A metadata service on 127.0.0.1 that answers with `serve`.
    fn server(serve: fn(TcpStream)) -> std::net::SocketAddr {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((s, _)) = l.accept() {
                serve(s);
            }
        });
        addr
    }

    fn within(secs: u64, addr: std::net::SocketAddr) -> Option<Option<String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_metadata(addr, Duration::from_secs(2)));
        });
        rx.recv_timeout(Duration::from_secs(secs)).ok()
    }

    const NODE_TOML: &str = r#"node_id = 7
seed = "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="
control_token = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicncifQ.c2ln"
admin_token_sha256 = "9f2c"
master_keys = ["g0:AAAA"]
dns = ["185.12.64.1", "9.9.9.9"]
ntp = ["ntp.example"]

[[net]]
iface = "eth0"
addr = ["203.0.113.10/32", "2a01:4f8::2/64"]
gateway4 = "203.0.113.1"
gateway6 = "fe80::1"

[ports]
s3 = 443
cluster = 7000
admin = 9100
"#;

    /// Mangles node.toml the way a half-written file, a hand edit or a hostile metadata service
    /// might. Neither the strict parser (used by s3d) nor logship's lenient reader may panic, and
    /// where the strict one succeeds, the lenient one must agree with it.
    #[test]
    fn node_toml_and_its_lenient_reading_never_panic_on_mangled_files() {
        assert!(NodeToml::parse(NODE_TOML).is_ok(), "the base file parses");
        let mut x: u64 = 0x5DEE_CE66_D1CE_4E5B;
        let mut next = move || {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        let pool: Vec<char> = "=[]{}\"'#\n\t ,.0123456789abcxyz_-:\u{0}\u{FEFF}é😀"
            .chars()
            .collect();
        for _ in 0..5_000 {
            let mut text: Vec<char> = NODE_TOML.chars().collect();
            for _ in 0..(1 + next() % 4) {
                let at = (next() % (text.len() as u64 + 1)) as usize;
                match next() % 4 {
                    0 => {
                        let end = (at + (next() % 40) as usize).min(text.len());
                        let _cut: Vec<char> = text.drain(at..end).collect();
                    }
                    1 => {
                        let c = pool[(next() % pool.len() as u64) as usize];
                        text.insert(at.min(text.len()), c);
                    }
                    2 => text.truncate(at),
                    _ => {
                        let from = (next() % (text.len() as u64 + 1)) as usize;
                        let piece: Vec<char> = text[from..(from + 30).min(text.len())].to_vec();
                        let at = at.min(text.len());
                        let _none: Vec<char> = text.splice(at..at, piece).collect();
                    }
                }
            }
            let text: String = text.into_iter().collect();
            let strict = NodeToml::parse(&text);
            let lenient = super::super::logship::settings_of(&text);
            if let Ok(n) = strict {
                let token = n.logs.as_ref().map_or(&n.control_token, |logs| &logs.token);
                if !token.expose().trim().is_empty() {
                    let l = lenient.expect("the lenient reading of a file the strict one took");
                    assert_eq!(
                        (l.node_id, l.database.token().expose().as_str()),
                        (n.node_id, token.expose().trim())
                    );
                }
            }
        }
    }

    /// REVIEW28 X-AR4-29, through `sweep_non_regular`, the function the node.toml change calls: in
    /// the request directory s3d owns, what is not a regular file goes - a link to a directory, a
    /// link to a file, a directory with a link inside it - and what the links point at survives (the
    /// sweep went through a handle that follows none); the requests stay.
    #[test]
    fn x_ar4_29_the_sweep_removes_what_is_not_a_regular_file_and_follows_no_link() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("precious"), b"keep").unwrap();
        std::fs::write(dir.path().join("req-1.json"), b"{}").unwrap();
        std::fs::write(dir.path().join("req-5.json"), b"{}").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("req-2.json")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("precious"),
            dir.path().join("req-3.json"),
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("req-4.json/inner")).unwrap();
        std::fs::write(dir.path().join("req-4.json/inner/x"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("req-4.json/inner/out"))
            .unwrap();
        sweep_non_regular(dir.path());
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(left, ["req-1.json", "req-5.json"]);
        assert_eq!(
            std::fs::read(outside.path().join("precious")).unwrap(),
            b"keep",
            "the sweep followed a link"
        );
        // a directory that is not there is nothing to sweep
        sweep_non_regular(&dir.path().join("missing"));
    }

    /// Volumes from a table: what each device reads as, and the reads made, in order.
    struct Table {
        volumes: Vec<(&'static str, OnVolume)>,
        calls: Vec<String>,
    }

    impl Table {
        fn new(volumes: Vec<(&'static str, OnVolume)>) -> Table {
            Table {
                volumes,
                calls: Vec::new(),
            }
        }

        fn read(&mut self, role: &str, dev: &str) -> OnVolume {
            self.calls.push(format!("{role}:{dev}"));
            self.volumes
                .iter()
                .find(|(d, _)| *d == dev)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| OnVolume::Unreadable(format!("{dev}: no such volume")))
        }
    }

    impl Volumes for Table {
        fn read_main(&mut self, dev: &str, _: &mut Vec<String>) -> OnVolume {
            self.read("main", dev)
        }
        fn read_side(&mut self, dev: &str, _: &mut Vec<String>) -> OnVolume {
            self.read("side", dev)
        }
    }

    fn esps(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    /// B7-5: two `AZLINESP` volumes, the first by kernel name holds no node.toml (the old code
    /// stopped at `esps.first()`), the second does: it is found, and the first is still the main
    /// volume the upgrades use.
    #[test]
    fn b7_5_the_first_volume_holds_no_node_toml_and_the_second_does() {
        let mut vols = Table::new(vec![
            ("/dev/sda2", OnVolume::Without),
            ("/dev/sdb1", OnVolume::Has("node_id = 7\n".into())),
        ]);
        let looked = node_toml_from(
            &esps(&["/dev/sda2", "/dev/sdb1"]),
            &Booted::Unknown,
            Vec::new(),
            &mut vols,
        );
        assert_eq!(looked, Looked::Found(Source::Esp, "node_id = 7\n".into()));
        assert_eq!(vols.calls, ["main:/dev/sda2", "side:/dev/sdb1"]);
    }

    /// B7-5: a volume that did not mount (a mount that timed out once) is said with its reason and
    /// the others are still read; none holding the file is "nothing yet", never a verdict.
    #[test]
    fn b7_5_a_volume_that_did_not_mount_is_said_and_the_others_are_still_read() {
        let mut vols = Table::new(vec![
            (
                "/dev/sda2",
                OnVolume::Unreadable("mount /dev/sda2 at /boot/esp: EIO".into()),
            ),
            ("/dev/sdb1", OnVolume::Without),
        ]);
        let Looked::Nothing(notes) = node_toml_from(
            &esps(&["/dev/sda2", "/dev/sdb1"]),
            &Booted::Unknown,
            Vec::new(),
            &mut vols,
        ) else {
            panic!("no node.toml on either volume");
        };
        assert_eq!(vols.calls, ["main:/dev/sda2", "side:/dev/sdb1"]);
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(
            notes[0].starts_with("several AZLINESP volumes"),
            "{notes:?}"
        );
        assert!(notes[0].contains("upgrades use /dev/sda2"), "{notes:?}");
        assert_eq!(notes[1], "mount /dev/sda2 at /boot/esp: EIO");
    }

    /// One volume without the file - a server created with its node.toml as user data - and no
    /// volume at all are the quiet cases: nothing to say.
    #[test]
    fn b7_5_a_volume_without_the_file_and_no_volume_say_nothing() {
        let mut vols = Table::new(vec![("/dev/vda2", OnVolume::Without)]);
        assert_eq!(
            node_toml_from(
                &esps(&["/dev/vda2"]),
                &Booted::Unknown,
                Vec::new(),
                &mut vols
            ),
            Looked::Nothing(Vec::new())
        );
        assert_eq!(vols.calls, ["main:/dev/vda2"]);
        let mut none = Table::new(Vec::new());
        assert_eq!(
            node_toml_from(&[], &Booted::Unknown, Vec::new(), &mut none),
            Looked::Nothing(Vec::new())
        );
        assert!(none.calls.is_empty());
    }

    /// What is mounted at the ESP's mount point, and the calls made to change it.
    struct FakeEsp {
        held: Option<String>,
        calls: Vec<String>,
        umount_fails: bool,
    }

    impl FakeEsp {
        fn holding(dev: Option<&str>) -> FakeEsp {
            FakeEsp {
                held: dev.map(String::from),
                calls: Vec::new(),
                umount_fails: false,
            }
        }
    }

    impl EspMount for FakeEsp {
        fn mounted(&mut self) -> Option<String> {
            self.held.clone()
        }
        fn umount(&mut self) -> Result<(), String> {
            self.calls.push("umount".into());
            if self.umount_fails {
                return Err("EBUSY".into());
            }
            self.held = None;
            Ok(())
        }
        fn mount(&mut self, dev: &str) -> Result<(), String> {
            self.calls.push(format!("mount {dev}"));
            self.held = Some(dev.into());
            Ok(())
        }
    }

    /// X-DELTA-NODE-INIT-6: `read_main` took "something vfat is mounted at /boot/esp" for "the chosen
    /// volume is", so a look that chose B after an earlier look mounted A read A's node.toml in B's
    /// name and never looked at B (the loop skips the main volume). The chosen volume is the one
    /// mounted when it is read: what is there is let go of first, the same volume is left alone, and
    /// a volume that cannot be let go of is an error that says so, with nothing mounted over it.
    #[test]
    fn x_delta_node_init_6_the_volume_the_look_chose_is_mounted_not_the_one_an_earlier_look_left() {
        let mut notes = Vec::new();
        // the earlier look saw one volume and mounted it; this one chose the booted nvme
        let mut esp = FakeEsp::holding(Some("/dev/sda2"));
        assert_eq!(mount_main(&mut esp, "/dev/nvme0n1p1", &mut notes), Ok(()));
        assert_eq!(esp.calls, ["umount", "mount /dev/nvme0n1p1"]);
        assert_eq!(esp.held.as_deref(), Some("/dev/nvme0n1p1"));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("/dev/sda2") && notes[0].contains("/dev/nvme0n1p1"),
            "{notes:?}"
        );
        // the chosen volume is mounted already: nothing is done, nothing said
        let mut notes = Vec::new();
        let mut esp = FakeEsp::holding(Some("/dev/sda2"));
        assert_eq!(mount_main(&mut esp, "/dev/sda2", &mut notes), Ok(()));
        assert!(esp.calls.is_empty() && notes.is_empty(), "{:?}", esp.calls);
        // nothing is mounted (or the mount table does not read): it is mounted
        let mut esp = FakeEsp::holding(None);
        assert_eq!(mount_main(&mut esp, "/dev/sda2", &mut Vec::new()), Ok(()));
        assert_eq!(esp.calls, ["mount /dev/sda2"]);
        // the wrong volume stays when it cannot be let go of: an error, and no mount over it
        let mut stuck = FakeEsp::holding(Some("/dev/sda2"));
        stuck.umount_fails = true;
        let why = mount_main(&mut stuck, "/dev/nvme0n1p1", &mut Vec::new()).unwrap_err();
        assert!(
            why.contains("/dev/sda2") && why.contains("/dev/nvme0n1p1") && why.contains("EBUSY"),
            "{why}"
        );
        assert_eq!(stuck.calls, ["umount"]);
    }

    fn geometry(number: u64, start_sectors: u64, sectors: u64, block: u64) -> Geometry {
        Geometry {
            number,
            start: ByteSize::new(start_sectors * 512),
            len: ByteSize::new(sectors * 512),
            block: ByteSize::new(block),
        }
    }

    /// WO-11 (REVIEW-INIT I16): the boot entry names a partition by number, first block and blocks
    /// in the DISK's logical blocks; sysfs counts 512-byte sectors. A 4096-byte-block disk and a
    /// 512-byte one are the same partition when the byte places agree, and not when the numbers
    /// are read in the wrong unit.
    #[test]
    fn i16_a_volume_is_the_booted_partition_when_number_and_place_agree_in_bytes() {
        // partition 2 at sector 4096 (2 MiB) of 1 GiB, on a 512-byte disk
        let b512 = BootedPartition {
            number: 2,
            first_block: 4096,
            blocks: 2_097_152,
        };
        assert!(geometry(2, 4096, 2_097_152, 512).is(&b512));
        // the same bytes on a 4096-byte disk: the entry counts 8 times fewer blocks
        let b4k = BootedPartition {
            number: 2,
            first_block: 512,
            blocks: 262_144,
        };
        assert!(geometry(2, 4096, 2_097_152, 4096).is(&b4k));
        assert!(
            !geometry(2, 4096, 2_097_152, 512).is(&b4k),
            "the wrong unit"
        );
        // another number, another start, another length
        assert!(!geometry(1, 4096, 2_097_152, 512).is(&b512));
        assert!(!geometry(2, 2048, 2_097_152, 512).is(&b512));
        assert!(!geometry(2, 4096, 2_097_151, 512).is(&b512));
        // a corrupt entry that overflows the byte count matches nothing, and does not panic
        let huge = BootedPartition {
            number: 2,
            first_block: u64::MAX,
            blocks: u64::MAX,
        };
        assert!(!geometry(2, 4096, 2_097_152, 4096).is(&huge));
    }

    /// WO-11 `i16_without_a_match_the_first_esp_is_kept_and_said`: no volume is the partition the
    /// entry names - the first server's AZLINESP USB disk is a whole-disk image with no partition,
    /// the booted disk's ESP is not labelled - so the first volume stays the main one and every
    /// volume is looked at, with the note that says why.
    #[test]
    fn i16_without_a_match_the_first_esp_is_kept_and_said() {
        let entry = BootedPartition {
            number: 2,
            first_block: 4096,
            blocks: 2_097_152,
        };
        let usb = None; // a whole-disk FAT image: no partition, no geometry
        let other = Some(geometry(1, 2048, 8, 512));
        assert_eq!(pick_booted(&entry, &[usb, other]), Booted::Absent);
        assert_eq!(pick_booted(&entry, &[]), Booted::Absent);
        let mut vols = Table::new(vec![
            ("/dev/sdb", OnVolume::Has("node_id = 3\n".into())),
            ("/dev/sda1", OnVolume::Without),
        ]);
        let Looked::Found(Source::Esp, text) = node_toml_from(
            &esps(&["/dev/sda1", "/dev/sdb"]),
            &Booted::Absent,
            Vec::new(),
            &mut vols,
        ) else {
            panic!("node.toml is on the USB disk");
        };
        assert_eq!(text, "node_id = 3\n");
        assert_eq!(
            vols.calls,
            ["main:/dev/sda1", "side:/dev/sdb"],
            "the first is the main one, the other is looked at too"
        );
    }

    /// WO-11: one volume is the booted partition: it is the main one even when it is not the first
    /// by name, and it is the ONLY one read - a node.toml of another disk is another node's.
    #[test]
    fn i16_the_booted_volume_is_the_nodes_own_and_no_other_is_read() {
        let entry = BootedPartition {
            number: 2,
            first_block: 4096,
            blocks: 2_097_152,
        };
        let old = Some(geometry(2, 8192, 2_097_152, 512)); // the old boot disk's ESP: another place
        let mine = Some(geometry(2, 4096, 2_097_152, 512));
        let booted = pick_booted(&entry, &[old, mine]);
        assert_eq!(booted, Booted::One(1));
        let mut vols = Table::new(vec![
            (
                "/dev/sda2",
                OnVolume::Has("node_id = 99 # the old node\n".into()),
            ),
            ("/dev/sdb2", OnVolume::Without),
        ]);
        let looked = node_toml_from(
            &esps(&["/dev/sda2", "/dev/sdb2"]),
            &booted,
            Vec::new(),
            &mut vols,
        );
        assert_eq!(
            looked,
            Looked::Nothing(Vec::new()),
            "the old node's file is not taken"
        );
        assert_eq!(
            vols.calls,
            ["main:/dev/sdb2"],
            "only the booted volume is read"
        );
        // its own file is found, and mounted as the main volume
        let mut vols = Table::new(vec![
            ("/dev/sda2", OnVolume::Has("node_id = 99\n".into())),
            ("/dev/sdb2", OnVolume::Has("node_id = 7\n".into())),
        ]);
        assert_eq!(
            node_toml_from(
                &esps(&["/dev/sda2", "/dev/sdb2"]),
                &booted,
                Vec::new(),
                &mut vols
            ),
            Looked::Found(Source::Esp, "node_id = 7\n".into())
        );
        assert_eq!(vols.calls, ["main:/dev/sdb2"]);
    }

    /// WO-11: disks written from one image have one layout, so two volumes match the entry; the
    /// firmware cannot tell them apart. The first match is the main one, every volume is looked at,
    /// and nothing pretends to know.
    #[test]
    fn i16_identical_layouts_are_ambiguous_and_the_first_match_is_the_main_one() {
        let entry = BootedPartition {
            number: 2,
            first_block: 4096,
            blocks: 2_097_152,
        };
        let same = Some(geometry(2, 4096, 2_097_152, 512));
        let usb = None;
        let booted = pick_booted(&entry, &[usb, same, same]);
        assert_eq!(booted, Booted::Ambiguous(vec![1, 2]));
        assert_eq!(booted.main(), 1);
        assert!(!booted.only_main());
        let mut vols = Table::new(vec![
            ("/dev/sdb", OnVolume::Without),
            ("/dev/sda2", OnVolume::Without),
            ("/dev/sdc2", OnVolume::Has("node_id = 5\n".into())),
        ]);
        let looked = node_toml_from(
            &esps(&["/dev/sdb", "/dev/sda2", "/dev/sdc2"]),
            &booted,
            Vec::new(),
            &mut vols,
        );
        assert_eq!(looked, Looked::Found(Source::Esp, "node_id = 5\n".into()));
        assert_eq!(
            vols.calls[0], "main:/dev/sda2",
            "the first match is the main volume"
        );
        assert_eq!(
            vols.calls.len(),
            3,
            "and the others are read after it: {:?}",
            vols.calls
        );
    }

    /// `azlin/node.toml` of a mounted volume as the look reads it: the file, no file, an empty file
    /// (provisioning in progress: look again), and something that is not a file.
    #[test]
    fn b7_5_a_volume_reads_as_has_without_or_unreadable() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            read_node_toml(root.path(), "a"),
            OnVolume::Without,
            "no azlin/ at all"
        );
        std::fs::create_dir_all(root.path().join("azlin")).unwrap();
        assert_eq!(
            read_node_toml(root.path(), "a"),
            OnVolume::Without,
            "no file"
        );
        let file = root.path().join("azlin/node.toml");
        std::fs::write(&file, "  \n").unwrap();
        assert_eq!(
            read_node_toml(root.path(), "a"),
            OnVolume::Without,
            "an empty file"
        );
        std::fs::write(&file, "node_id = 7\n").unwrap();
        assert_eq!(
            read_node_toml(root.path(), "a"),
            OnVolume::Has("node_id = 7\n".into())
        );
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(
            matches!(read_node_toml(root.path(), "a"), OnVolume::Unreadable(_)),
            "a directory is no node.toml"
        );
    }

    /// A sysfs block class in a temporary directory, laid out as the kernel does: `class/<dev>` is
    /// a link into `devices/pci0/block/<disk>[/<dev>]`, and every text attribute is a file that
    /// `stat`s as one page (4096 bytes) whatever it holds.
    struct FakeSysfs {
        root: tempfile::TempDir,
    }

    impl FakeSysfs {
        fn new() -> FakeSysfs {
            let root = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(root.path().join("class")).unwrap();
            std::fs::create_dir_all(root.path().join("devices/pci0/block")).unwrap();
            FakeSysfs { root }
        }

        fn class(&self) -> std::path::PathBuf {
            self.root.path().join("class")
        }

        /// The attribute file `path` holding `text`, a page long to `stat`.
        fn attr(path: &std::path::Path, text: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_len(4096)
                .unwrap();
        }

        /// The disk `name`, whose logical blocks are `block` bytes.
        fn disk(&self, name: &str, block: u64) {
            let dir = self.root.path().join("devices/pci0/block").join(name);
            Self::attr(&dir.join("queue/logical_block_size"), &format!("{block}\n"));
            std::os::unix::fs::symlink(
                format!("../devices/pci0/block/{name}"),
                self.class().join(name),
            )
            .unwrap();
        }

        /// The partition `part` of `disk`.
        fn partition(&self, disk: &str, part: &str, number: u64, start: u64, sectors: u64) {
            let dir = self
                .root
                .path()
                .join("devices/pci0/block")
                .join(disk)
                .join(part);
            Self::attr(&dir.join("partition"), &format!("{number}\n"));
            Self::attr(&dir.join("start"), &format!("{start}\n"));
            Self::attr(&dir.join("size"), &format!("{sectors}\n"));
            std::os::unix::fs::symlink(
                format!("../devices/pci0/block/{disk}/{part}"),
                self.class().join(part),
            )
            .unwrap();
        }
    }

    const ENTRY: BootedPartition = BootedPartition {
        number: 2,
        first_block: 4096,
        blocks: 2_097_152,
    };

    /// X-DELTA-NODE-INIT-1 (WO-11): the old boot disk's ESP and this node's own are two volumes
    /// labelled AZLINESP, and the firmware's entry names the second one. The places come from
    /// sysfs files that `stat` as 4096 bytes and hold a dozen: the reader that refused a file over
    /// 64 bytes found none of them, every place was unknown, the answer was always `Absent`, and
    /// the old disk's node.toml (another node's identity) was read. Through `choose_booted`, the
    /// function `booted_among` calls with the real `/sys/class/block`; a disk of 4096-byte blocks
    /// is a match when the firmware counts in those blocks.
    #[test]
    fn x_delta_node_init_1_the_booted_volume_is_found_through_sysfs_files_that_stat_4096() {
        let sys = FakeSysfs::new();
        sys.disk("sda", 512);
        sys.partition("sda", "sda2", 2, 8192, 2_097_152); // the old boot disk: another place
        sys.disk("sdb", 512);
        sys.partition("sdb", "sdb2", 2, 4096, 2_097_152); // this node's own
        let esps = esps(&["/dev/sda2", "/dev/sdb2"]);
        let mut notes = Vec::new();
        assert_eq!(
            choose_booted(&ENTRY, &esps, &sys.class(), &mut notes),
            Booted::One(1),
            "{notes:?}"
        );
        assert!(notes.is_empty(), "{notes:?}");
        // the place itself, in bytes
        assert_eq!(
            geometry_in(&sys.class(), "/dev/sdb2"),
            Ok(Some(geometry(2, 4096, 2_097_152, 512)))
        );
        // a disk of 4096-byte blocks: the same bytes, the entry counts eight times fewer blocks
        let big = FakeSysfs::new();
        big.disk("nvme0n1", 4096);
        big.partition("nvme0n1", "nvme0n1p2", 2, 4096, 2_097_152);
        let entry4k = BootedPartition {
            number: 2,
            first_block: 512,
            blocks: 262_144,
        };
        assert_eq!(
            choose_booted(
                &entry4k,
                &["/dev/nvme0n1p2".to_string()],
                &big.class(),
                &mut notes
            ),
            Booted::One(0)
        );
    }

    /// X-DELTA-NODE-INIT-1: a whole-disk FAT image has no `partition` file and so no place the
    /// firmware's entry could name: that is no failure and says nothing; the other volume is still
    /// matched.
    #[test]
    fn x_delta_node_init_1_a_whole_disk_image_has_no_place_and_is_no_failure() {
        let sys = FakeSysfs::new();
        sys.disk("sda", 512); // a stick formatted whole: a disk with no partition
        sys.disk("sdb", 512);
        sys.partition("sdb", "sdb2", 2, 4096, 2_097_152);
        assert_eq!(geometry_in(&sys.class(), "/dev/sda"), Ok(None));
        let mut notes = Vec::new();
        assert_eq!(
            choose_booted(
                &ENTRY,
                &esps(&["/dev/sda", "/dev/sdb2"]),
                &sys.class(),
                &mut notes
            ),
            Booted::One(1)
        );
        assert!(notes.is_empty(), "{notes:?}");
    }

    /// X-DELTA-NODE-INIT-1: a place that does not read (a file that holds no number) is said with
    /// the file's name, and the choice is then not made on the others alone: the volume that did
    /// not read might be the booted one, and a match among the rest might be an old disk of the
    /// same layout.
    #[test]
    fn x_delta_node_init_1_a_place_that_does_not_read_is_said_and_nothing_is_chosen() {
        let sys = FakeSysfs::new();
        sys.disk("sda", 512);
        sys.partition("sda", "sda2", 2, 4096, 2_097_152);
        sys.disk("sdb", 512);
        sys.partition("sdb", "sdb2", 2, 4096, 2_097_152);
        FakeSysfs::attr(
            &sys.root.path().join("devices/pci0/block/sdb/sdb2/start"),
            "abc\n",
        );
        let mut notes = Vec::new();
        let booted = choose_booted(
            &ENTRY,
            &esps(&["/dev/sda2", "/dev/sdb2"]),
            &sys.class(),
            &mut notes,
        );
        assert_eq!(booted, Booted::Unknown, "{notes:?}");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("/dev/sdb2") && notes[0].contains("start"),
            "{notes:?}"
        );
        // a name that is no device path is an error, not a panic
        assert!(geometry_in(&sys.class(), "sdb2").is_err());
    }

    #[test]
    fn the_metadata_answer_is_its_body() {
        let addr = server(|mut s| {
            let mut req = [0u8; 512];
            let _ = s.read(&mut req);
            let _ =
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nnode_id = 3\n");
        });
        assert_eq!(within(10, addr), Some(Some("node_id = 3\n".to_string())));
    }

    #[test]
    fn a_metadata_service_that_trickles_or_floods_does_not_hold_the_boot() {
        let start = Instant::now();
        let trickle = server(|mut s| {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            for _ in 0..60 {
                std::thread::sleep(Duration::from_millis(500));
                if s.write_all(b"x").is_err() {
                    return;
                }
            }
        });
        assert_eq!(
            within(10, trickle),
            Some(None),
            "a trickle past the total deadline"
        );
        assert!(start.elapsed() < Duration::from_secs(8));
        let flood = server(|mut s| {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            let chunk = vec![b'y'; 64 * 1024];
            for _ in 0..64 {
                if s.write_all(&chunk).is_err() {
                    return;
                }
            }
        });
        assert_eq!(
            within(10, flood),
            Some(None),
            "4 MiB is more than node.toml can be"
        );
    }

    /// A node.toml of node `id`, whose seed is `seed` repeated, with `token` as its control token.
    fn toml_of(id: u64, seed: u8, token: &str) -> String {
        format!(
            "node_id = {id}\nseed = \"{}\"\ncontrol_token = \"{token}\"\n",
            azlin_proto::keys::Seed([seed; 32]).to_b64()
        )
    }

    /// A volume `name` mounted below `dir`, holding `text` as its node.toml (none: no file): the name
    /// to say it by and the file's place.
    fn volume(
        dir: &std::path::Path,
        name: &str,
        text: Option<&str>,
    ) -> (String, std::path::PathBuf) {
        let root = dir.join(name);
        std::fs::create_dir_all(root.join("azlin")).unwrap();
        let file = root.join("azlin/node.toml");
        if let Some(text) = text {
            std::fs::write(&file, text).unwrap();
        }
        (format!("/dev/{name}"), file)
    }

    /// X-DELTA-NODE-INIT-8, scenario A: a node.toml change was written to EVERY other AZLINESP volume
    /// that had a file - another node's old boot disk, a lent stick - with this node's control token,
    /// admin hash and master keys in it. The files that belong to this node (the booted volume and a
    /// copy on a second disk of it) are the targets; another node's, one with this node's number and
    /// another seed, and one that does not parse are not, and are said. The change is then answered on
    /// the targets through the function init calls: the others are what they were, to the byte.
    #[test]
    fn x_delta_node_init_8_another_nodes_disk_gets_none_of_this_nodes_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let mine = toml_of(7, 1, "old-token");
        let me = Owner::of(&mine).unwrap();
        let booted = volume(dir.path(), "sda2", Some(&mine));
        let copy = volume(dir.path(), "sdb1", Some(&toml_of(7, 1, "older-token")));
        let foreign = toml_of(9, 2, "their-token");
        let other = volume(dir.path(), "sdc1", Some(&foreign));
        let reseeded_text = toml_of(7, 3, "reseeded-token");
        let reseeded = volume(dir.path(), "sdd1", Some(&reseeded_text));
        let broken = volume(dir.path(), "sde1", Some("node_id = [\n"));
        let blank = volume(dir.path(), "sdf1", None);
        let (targets, notes) = files_of_this_node(
            &me,
            &[
                booted.clone(),
                copy.clone(),
                other.clone(),
                reseeded.clone(),
                broken.clone(),
                blank,
            ],
        );
        assert_eq!(targets, [booted.1.clone(), copy.1.clone()]);
        assert_eq!(
            notes.len(),
            3,
            "a volume without the file says nothing: {notes:?}"
        );
        assert!(
            notes[0].starts_with("/dev/sdc1") && notes[0].contains("node 9"),
            "{notes:?}"
        );
        assert!(
            notes[1].starts_with("/dev/sdd1") && notes[1].contains("another seed"),
            "{notes:?}"
        );
        assert!(
            notes[2].starts_with("/dev/sde1") && notes[2].contains("does not parse"),
            "{notes:?}"
        );
        for note in &notes {
            assert!(
                !note.contains("token") && !note.contains("base64"),
                "a note names no secret: {note}"
            );
        }
        // the change, answered as init answers it: on the targets and the copy s3d reads
        let run = dir.path().join("run-node.toml");
        std::fs::write(&run, &mine).unwrap();
        let mut targets = Files {
            of_this_release: targets,
            of_others: vec![],
        };
        targets.of_this_release.push(run.clone());
        let requests = dir.path().join("config");
        std::fs::create_dir_all(&requests).unwrap();
        let request = crate::s3d::admin::ConfigRequest {
            id: "r1".into(),
            control_token: Some("new-token".into()),
            admin_token_sha256: Some("ab".repeat(32)),
            ..crate::s3d::admin::ConfigRequest::default()
        };
        std::fs::write(
            requests.join("r1.json"),
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        assert_eq!(
            crate::s3d::admin::answer_requests(&requests, &targets, None),
            1
        );
        assert_eq!(
            std::fs::read_to_string(requests.join("r1.done")).unwrap(),
            "3 file(s)"
        );
        for file in [&booted.1, &copy.1, &run] {
            let n = NodeToml::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
            assert_eq!(n.control_token.expose(), "new-token", "{}", file.display());
            assert_eq!(n.admin_token_sha256, Some("ab".repeat(32)));
            assert_eq!(n.node_id, 7);
        }
        assert_eq!(std::fs::read_to_string(&other.1).unwrap(), foreign);
        assert_eq!(std::fs::read_to_string(&reseeded.1).unwrap(), reseeded_text);
        assert_eq!(std::fs::read_to_string(&broken.1).unwrap(), "node_id = [\n");
    }

    /// X-DELTA-NODE-INIT-8, scenario B: node.toml was found on a side volume and the booted ESP held
    /// none - the targets began with the main volume's file whether it was there or not, `apply_all`
    /// failed on the missing file, every request was answered 409 and s3d's `persist_pending` asked
    /// again at every look for ever. The file that exists and is this node's is the target.
    #[test]
    fn x_delta_node_init_8_a_node_toml_on_a_side_volume_is_changed_there_when_the_main_holds_none()
    {
        let dir = tempfile::tempdir().unwrap();
        let mine = toml_of(7, 1, "old-token");
        let me = Owner::of(&mine).unwrap();
        let main = volume(dir.path(), "sda2", None);
        let side = volume(dir.path(), "sdb1", Some(&mine));
        let (targets, notes) = files_of_this_node(&me, &[main, side.clone()]);
        assert_eq!(targets, [side.1]);
        assert!(
            notes.is_empty(),
            "a volume without the file says nothing: {notes:?}"
        );
    }

    /// A volume of this node holds a node.toml for each release. The one the running release starts with
    /// takes a change whole, the others what they know. On a volume whose own file is another node's,
    /// also a file in a slot that names this node is left alone.
    #[test]
    fn a_volume_gives_the_file_of_the_running_release_and_those_of_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let mine = toml_of(7, 1, "t");
        let me = Owner::of(&mine).unwrap();
        let slot = |name: &str, slot: &str, text: &str| {
            let file = dir
                .path()
                .join(name)
                .join(format!("azlin/slot-{slot}/node.toml"));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
            file
        };
        let (name, installed) = volume(dir.path(), "sda2", Some(&mine));
        // the release in slot b has a name that this one does not know
        let of_b = slot("sda2", "b", &format!("{mine}a_new_name = 1\n"));
        let own = [(name, dir.path().join("sda2"))];
        let (files, notes) = files_on(&me, &own, "a");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(files.of_this_release, [installed.clone()]);
        assert_eq!(files.of_others, [of_b.clone()]);
        let (files, _) = files_on(&me, &own, "b");
        assert_eq!(files.of_this_release, [of_b]);
        assert_eq!(files.of_others, [installed]);

        let (name, _) = volume(dir.path(), "sdb1", Some(&toml_of(9, 2, "their-token")));
        slot("sdb1", "b", &mine);
        let (files, notes) = files_on(&me, &[(name, dir.path().join("sdb1"))], "a");
        assert!(files.is_empty(), "{files:?}");
        assert!(notes[0].contains("node 9"), "{notes:?}");
    }

    /// X-DELTA-NODE-INIT-8: with no file of this node on any volume the change is refused, in words
    /// that name the node and what was found, and no secret.
    #[test]
    fn x_delta_node_init_8_with_no_file_of_this_node_the_change_is_refused_in_words() {
        let dir = tempfile::tempdir().unwrap();
        let mine = toml_of(7, 1, "secret-token");
        let me = Owner::of(&mine).unwrap();
        let foreign = volume(dir.path(), "sdb1", Some(&toml_of(9, 2, "their-token")));
        let (targets, notes) = files_of_this_node(&me, &[foreign]);
        assert!(targets.is_empty());
        let why = nowhere_to_keep(&me, &notes);
        assert!(
            why.contains("node 7") && why.contains("node 9") && why.contains("nowhere to keep"),
            "{why}"
        );
        let seed = azlin_proto::keys::Seed([1; 32]).to_b64();
        for secret in [
            "secret-token",
            "their-token",
            seed.trim_start_matches("base64:"),
        ] {
            assert!(!why.contains(secret), "the refusal names a secret: {why}");
        }
        assert!(
            !format!("{me:?}").contains(seed.trim_start_matches("base64:")),
            "an owner does not print the seed"
        );
    }

    /// X-DELTA-NODE-INIT-8: whose node this is comes from the copy it runs on; a copy that does not
    /// read or parse refuses the change, in words, instead of guessing.
    #[test]
    fn x_delta_node_init_8_the_owner_is_read_from_the_copy_the_node_runs_on() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("node.toml");
        let why = own_owner_at(&copy).unwrap_err();
        assert!(why.contains("does not read"), "{why}");
        std::fs::write(&copy, "node_id = [\n").unwrap();
        let why = own_owner_at(&copy).unwrap_err();
        assert!(why.contains("does not parse"), "{why}");
        std::fs::write(&copy, toml_of(7, 1, "t")).unwrap();
        let me = own_owner_at(&copy).unwrap();
        assert_eq!(me.node_id, 7);
        assert_eq!(me, Owner::of(&toml_of(7, 1, "another-token")).unwrap());
        assert_ne!(me, Owner::of(&toml_of(7, 2, "t")).unwrap(), "another seed");
        assert_ne!(
            me,
            Owner::of(&toml_of(8, 1, "t")).unwrap(),
            "another number"
        );
    }

    /// A site of the test: the files it offers (or why none), and what it was asked to do.
    struct Offered {
        files: Result<Files, String>,
        events: Vec<&'static str>,
    }

    impl ChangeSite for Offered {
        fn targets(&mut self) -> Result<Files, String> {
            self.events.push("targets");
            self.files.clone()
        }
        fn keep_copy(&mut self) {
            self.events.push("keep copy");
        }
        fn release(&mut self) {
            self.events.push("release");
        }
    }

    /// X-DELTA-NODE-INIT-18: the answering was inline in a function that mounts disks, and the pair
    /// test built its own copy of the sweep, the refusal and the answer. `answer_in` is the whole
    /// of it bar the disks: the site is asked for its files, the requests are answered on them, init's
    /// copy gets its rights and the site is let go of - in that order; a site with no files gets the
    /// requests refused whole, in its words, and is let go of with its copy as it was; a node.toml that
    /// did not come from the ESP is refused before the site is touched; and with no request there
    /// is nothing to do. What s3d planted is swept first.
    #[test]
    fn x_delta_node_init_18_answer_in_runs_the_sweep_the_answer_the_copy_and_the_release() {
        use crate::s3d::admin::ConfigRequest;
        let setup = || {
            let dir = tempfile::tempdir().unwrap();
            let requests = dir.path().join("config");
            std::fs::create_dir(&requests).unwrap();
            let file = dir.path().join("node.toml");
            std::fs::write(&file, node_toml_for_answer()).unwrap();
            let to = requests.clone();
            let ask = move |id: &str| {
                let req = ConfigRequest {
                    id: id.into(),
                    admin_token_set_at: Some(9),
                    ..ConfigRequest::default()
                };
                std::fs::write(
                    to.join(format!("{id}.json")),
                    serde_json::to_vec(&req).unwrap(),
                )
                .unwrap();
            };
            (dir, requests, file, ask)
        };
        // files: answered on them, the copy kept, released; the planted link is swept, not answered
        let (dir, requests, file, ask) = setup();
        ask("r1");
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), requests.join("planted.json"))
            .unwrap();
        let mut site = Offered {
            files: Ok(Files::only(&file)),
            events: Vec::new(),
        };
        assert_eq!(answer_in(&requests, Some(Source::Esp), &mut site), 1);
        assert_eq!(site.events, ["targets", "keep copy", "release"]);
        assert!(requests.join("r1.done").exists());
        assert!(!requests.join("planted.json").exists() && !requests.join("planted.done").exists());
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("admin_token_set_at = 9"));
        // no files: refused in the site's words, released, the copy as it was
        let (_dir, requests, file, ask) = setup();
        ask("r2");
        let mut site = Offered {
            files: Err("no volume holds this node's node.toml".into()),
            events: Vec::new(),
        };
        assert_eq!(answer_in(&requests, Some(Source::Esp), &mut site), 1);
        assert_eq!(site.events, ["targets", "release"]);
        assert_eq!(
            std::fs::read_to_string(requests.join("r2.failed")).unwrap(),
            "no volume holds this node's node.toml"
        );
        assert!(!std::fs::read_to_string(&file)
            .unwrap()
            .contains("admin_token_set_at"));
        // a node.toml from the metadata service: refused before the site is touched
        let (_dir, requests, _file, ask) = setup();
        ask("r3");
        let mut site = Offered {
            files: Ok(Files::default()),
            events: Vec::new(),
        };
        assert_eq!(answer_in(&requests, Some(Source::Metadata), &mut site), 1);
        assert!(site.events.is_empty(), "{:?}", site.events);
        assert_eq!(
            std::fs::read_to_string(requests.join("r3.failed")).unwrap(),
            refusal(Some(Source::Metadata)).unwrap()
        );
        // no request: nothing is done, not even the site's targets
        let (_dir, requests, _file, _ask) = setup();
        let mut site = Offered {
            files: Ok(Files::default()),
            events: Vec::new(),
        };
        assert_eq!(answer_in(&requests, Some(Source::Esp), &mut site), 0);
        assert!(site.events.is_empty());
    }

    /// A minimal node.toml of node 7.
    fn node_toml_for_answer() -> String {
        toml_of(7, 1, "t")
    }

    /// X-ARCH30-3A-17 (config.rs `booted_partition`; Linux-only like `init/`): `/sys/firmware/efi` was looked at with
    /// `Path::is_dir`, which reads a stat that FAILS as "no UEFI boot". The firmware's boot entry was then not asked,
    /// "the volume that booted is not known" was the answer, and with it every volume's node.toml was tried: with the
    /// booted volume known only it is read, because a node.toml of another disk (an old boot disk moved with
    /// `node move --keep-data`) is another node's identity (`node_toml_from`). Now the look is three-way: the folder is
    /// there (UEFI), not there (a BIOS or direct kernel boot: no variables, as before), or cannot be looked at - the
    /// entry's own failure, which `booted_among` answers with "looked at again before a volume is chosen". RED by
    /// reasoning: the old look was `Path::is_dir`, which a planted EIO never reaches (`booted_among` answered
    /// `Ok(Booted::Unknown)`).
    #[test]
    fn x_arch30_3a_17_a_failed_look_at_the_efi_folder_is_no_bios_boot_and_the_look_is_made_again() {
        let d = tempfile::tempdir().unwrap();
        let efi = d.path().join("efi");
        assert_eq!(efi_booted(&efi), Ok(false), "no folder: no UEFI boot");
        std::fs::create_dir(&efi).unwrap();
        assert_eq!(efi_booted(&efi), Ok(true));
        let file = d.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(efi_booted(&file), Ok(false), "a file is no efi folder");
        // below a regular file the stat fails (ENOTDIR, as root too): an error that names the path, no "not UEFI"
        let below = file.join("efi");
        let e = efi_booted(&below).expect_err("a stat that fails was read as 'no UEFI boot'");
        assert!(e.contains(&below.display().to_string()), "{e}");
        // through the function the config reconciler calls, on the real path with a planted EIO
        ENTRY_FAILS.store(0, Ordering::Relaxed);
        let planted = crate::util::present::fault::plant(std::path::Path::new(EFI_DIR));
        let mut notes = Vec::new();
        let two = ["/dev/sda2".to_string(), "/dev/sdb2".to_string()];
        let e = booted_among(&two, &mut notes)
            .expect_err("a failed look at the efi folder is no 'volume not known'");
        assert!(e.contains("looked at again"), "{e}");
        assert!(e.contains(EFI_DIR), "{e}");
        assert_eq!(
            planted.fired(),
            1,
            "the look did not go through util::present"
        );
        drop(planted);
        ENTRY_FAILS.store(0, Ordering::Relaxed);
    }
}
