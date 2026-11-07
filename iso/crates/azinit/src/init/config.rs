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
use super::parse::BootedPartition;
use super::sys::Bounded;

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
    /// `azlin/node.toml` on the ESP. The only source init can write changes back to.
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

/// What reading `azlin/node.toml` of one volume came to.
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

/// The partition the firmware booted from: `Ok(None)` when there is none to name, `Err` when the
/// entry could not be read (said by the caller).
fn booted_partition() -> Result<Option<BootedPartition>, String> {
    if let Some(b) = BOOTED.get() {
        return Ok(Some(*b));
    }
    // a BIOS boot or a direct kernel boot has no variables
    if !std::path::Path::new("/sys/firmware/efi").is_dir() {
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

/// `azlin/node.toml` under the mounted volume `root`.
fn read_node_toml(root: &std::path::Path) -> OnVolume {
    let path = root.join("azlin/node.toml");
    match crate::util::safe_fs::read_regular_string(&path, 1 << 20) {
        Ok(s) if s.trim().is_empty() => OnVolume::Without,
        Ok(s) => OnVolume::Has(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OnVolume::Without,
        Err(e) => OnVolume::Unreadable(format!("{}: {e}", path.display())),
    }
}

/// Mounts the FAT volume `dev` read-only at `at`, within [`ESP_MOUNT_LIMIT`].
fn mount_read_only(dev: &str, at: &str) -> Result<(), String> {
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
                MountFlags::RDONLY | MountFlags::NOATIME,
                "",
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
        read_node_toml(std::path::Path::new(ESP_MOUNT))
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
        let read = read_node_toml(std::path::Path::new(&at));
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
/// `/run/azlin/config/`. init writes the change into `azlin/node.toml` on every ESP, so all disks
/// boot with the same file, and into `/run/azlin/node.toml`, which s3d reads. When node.toml did
/// not come from an ESP there is nowhere to keep a change, so every request is refused.
///
/// The booted ESP is read-write only while this runs. The ESPs of the other disks are mounted on
/// the side and unmounted again. It runs on the disk worker, never on init's main thread: the
/// remount, the writes and the flush of the ESP can wait for a dying disk (REVIEW28 B7-16,
/// X-AR4-26).
pub fn answer_node_toml_changes(source: Option<Source>) {
    let dir = std::path::Path::new(crate::s3d::admin::CONFIG_DIR);
    if !changes_pending_in(dir) {
        return;
    }
    sweep_non_regular(dir);
    if let Some(why) = refusal(source) {
        crate::s3d::admin::answer_requests(dir, &[], Some(why));
        return;
    }
    let hold = match super::upgrade::ESP.hold() {
        Ok(h) => h,
        Err(e) => {
            let why = format!("the ESP could not be remounted read-write: {e}");
            crate::s3d::admin::answer_requests(dir, &[], Some(&why));
            return;
        }
    };
    let mut targets = vec![std::path::Path::new(ESP_MOUNT).join("azlin/node.toml")];
    let main = disks::mounted_source(ESP_MOUNT);
    let mut side = Vec::new();
    for (i, dev) in Census::take()
        .fat_volumes(azlin_proto::node_toml::labels::ESP)
        .iter()
        .enumerate()
    {
        if main.as_deref() == Some(dev.as_str()) {
            continue;
        }
        let at = format!("{}/esp{i}", super::RUN_DIR);
        if let Err(e) = std::fs::create_dir_all(&at) {
            crate::initwarn!("{at}: {e}");
            continue;
        }
        let (src, to) = (dev.clone(), at.clone());
        let mounted = super::sys::run_bounded(
            &format!("mount:{at}"),
            "mount-esp",
            ESP_MOUNT_LIMIT,
            move || super::sys::mount(&src, &to, "vfat", MountFlags::NOATIME, ""),
        );
        if !matches!(mounted, Bounded::Done(Ok(()))) {
            crate::initwarn!("mount {dev} at {at}: {mounted:?}; its node.toml is not changed");
        }
        if matches!(mounted, Bounded::Done(Ok(()))) {
            let p = std::path::Path::new(&at).join("azlin/node.toml");
            if p.exists() {
                targets.push(p);
            }
            side.push(at);
        }
    }
    targets.push(std::path::PathBuf::from(super::NODE_TOML));
    let n = crate::s3d::admin::answer_requests(dir, &targets, None);
    // answer_requests wrote a new root-owned /run/azlin/node.toml. s3d must be able to read it,
    // but not change it.
    if let Err(e) = super::hand_to_s3d(super::NODE_TOML, super::S3D_OWNER) {
        crate::initwarn!(
            "{}: {e}: s3d may not read the changed node.toml",
            super::NODE_TOML
        );
    }
    // each side ESP is flushed alone before it goes (the booted one is, when the hold is dropped):
    // the files are fsynced already, and a flush of every disk waits for the dead one
    for at in side {
        if let Err(e) = super::sys::syncfs_bounded(&at, ESP_MOUNT_LIMIT) {
            crate::initwarn!("{at}: flush: {e}");
        }
        if let Err(e) = super::sys::umount(&at) {
            crate::initwarn!("umount {at}: {e}");
        }
    }
    drop(hold);
    crate::initlog!(
        "node.toml: {n} change(s) from s3d, {} file(s)",
        targets.len()
    );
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
            let lenient = super::super::logship::ship_config(&text);
            if let Ok(n) = strict {
                if !n.control_token.expose().trim().is_empty() {
                    let l = lenient.expect("the lenient reading of a file the strict one took");
                    assert_eq!(
                        (l.node_id, l.token.expose().as_str()),
                        (n.node_id, n.control_token.expose().trim())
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
            read_node_toml(root.path()),
            OnVolume::Without,
            "no azlin/ at all"
        );
        std::fs::create_dir_all(root.path().join("azlin")).unwrap();
        assert_eq!(read_node_toml(root.path()), OnVolume::Without, "no file");
        let file = root.path().join("azlin/node.toml");
        std::fs::write(&file, "  \n").unwrap();
        assert_eq!(
            read_node_toml(root.path()),
            OnVolume::Without,
            "an empty file"
        );
        std::fs::write(&file, "node_id = 7\n").unwrap();
        assert_eq!(
            read_node_toml(root.path()),
            OnVolume::Has("node_id = 7\n".into())
        );
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(
            matches!(read_node_toml(root.path()), OnVolume::Unreadable(_)),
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
}
