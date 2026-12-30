//! The nodes on the disks of a server that was started from the ISO, and how one of them starts.
//!
//! An ISO can stay in the drive for months, and many servers start from the drive first. So the ISO never runs a node itself: it would be the release of
//! the day on which the ISO was made. It starts what is on the disk, and there the release that the boot loader of the disk would start. That one can only
//! have become older than it may be when somebody changed the disk. Then it does not start.
//!
//! What this file does with a disk runs on the disk worker, like all of init's work on disks.

use std::{
    ffi::CString,
    io,
    os::fd::AsFd as _,
    path::{Path, PathBuf},
};

use azlin_proto::{
    iso_start::STILL_THERE,
    node_toml::labels::ESP,
    release::{is_downgrade, version_key},
};

use crate::{
    init::{census::Census, config, disks, sys, upgrade},
    initwarn,
    util::{durable::DurableFile, present, safe_fs, sys_raw},
};

/// Where a boot partition is mounted while it is looked at.
const HERE: &str = "/run/azlin/iso/disk";
/// The file on the boot partition that says from which ISO it was written (`iso_start::mark_of`).
const MARK: &str = "azlin/from-iso";
const MENU: &str = "boot/limine/limine.conf";
/// More than one line of a small file, and more than the boot menu.
const LINE_MOST: u64 = 256;
const MENU_MOST: u64 = 64 << 10;

/// A boot partition of a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnDisk {
    /// For example `/dev/nvme0n1p2`.
    pub device: String,
    /// From which ISO the disk was written. `None` for one that was set up in the rescue system of a provider, and for one whose set-up has not ended.
    pub mark: Option<String>,
    /// What the disk starts.
    pub starts: Result<Release, NoStart>,
}

/// The release that starts, and with which words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    slot: &'static str,
    /// The command line that the boot menu has for it, and that the ISO is in the drive.
    line: String,
}

/// Why a node on a disk is not started from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoStart {
    /// Its boot partition cannot be read.
    Unreadable(String),
    /// The boot menu names no release, or none that is there.
    NoRelease,
    /// The node may not run a release that is older than `floor`, and this one is, or does not say what it is.
    Older {
        floor: String,
        found: Option<String>,
    },
}

impl std::fmt::Display for NoStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoStart::Unreadable(why) => write!(f, "its boot partition cannot be read: {why}"),
            NoStart::NoRelease => f.write_str("its boot menu names no release that is there"),
            NoStart::Older {
                floor,
                found: Some(found),
            } => write!(
                f,
                "its disk would start release {found}, and {floor} is the oldest one that it may run"
            ),
            NoStart::Older { floor, found: None } => write!(
                f,
                "nobody knows which release its disk would start, and {floor} is the oldest one that it may run"
            ),
        }
    }
}

/// The nodes on the disks of this server. A volume that has only settings, for example on a stick, is none.
#[must_use]
pub fn nodes() -> Vec<OnDisk> {
    let volumes = Census::take().fat_volumes(ESP);
    volumes
        .into_iter()
        .filter_map(|device| {
            mounted(&device, read).unwrap_or_else(|why| {
                Some(OnDisk {
                    device: device.clone(),
                    mark: None,
                    starts: Err(NoStart::Unreadable(why)),
                })
            })
        })
        .collect()
}

/// Mounts `device` for as long as `what` takes. Afterwards the disk is free again, and an order can have it for itself.
fn mounted<T>(
    device: &str,
    what: impl FnOnce(&str, &Path) -> Result<T, String>,
) -> Result<T, String> {
    // a run of init that broke off can have left something there
    let _ = sys::umount(HERE);
    crate::init::make_dir(HERE, 0, 0o700).map_err(|error| format!("{HERE}: {error}"))?;
    config::mount_read_only(device, HERE)?;
    let done = what(device, Path::new(HERE));
    if let Err(error) = sys::umount(HERE) {
        initwarn!("iso: {device} stays mounted: {error}");
    }
    done
}

/// A small file, or that there is none.
fn small(path: &Path) -> Result<Option<String>, String> {
    match safe_fs::read_regular_string(path, LINE_MOST) {
        Ok(text) => Ok(Some(text.trim().to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn slot_file(root: &Path, slot: &str, name: &str) -> PathBuf {
    root.join(format!("azlin/slot-{slot}")).join(name)
}

/// The boot partition `device`, which is mounted at `root`. `None`: it has no boot menu, so nothing starts from it.
fn read(device: &str, root: &Path) -> Result<Option<OnDisk>, String> {
    if !present::file(&root.join(MENU)).map_err(|error| format!("{MENU}: {error}"))? {
        return Ok(None);
    }
    Ok(Some(OnDisk {
        device: device.to_string(),
        mark: small(&root.join(MARK))?,
        starts: release(root)?,
    }))
}

/// What the boot loader of this disk would start.
fn release(root: &Path) -> Result<Result<Release, NoStart>, String> {
    let menu = safe_fs::read_regular_string(&root.join(MENU), MENU_MOST)
        .map_err(|error| format!("{MENU}: {error}"))?;
    let Some((slot, line)) =
        upgrade::default_slot(&menu).and_then(|slot| Some((slot, command_line(&menu, slot)?)))
    else {
        return Ok(Err(NoStart::NoRelease));
    };
    let kernel = slot_file(root, slot, upgrade::SLOT_KERNEL);
    if !present::file(&kernel).map_err(|error| format!("{}: {error}", kernel.display()))? {
        return Ok(Err(NoStart::NoRelease));
    }
    let found = small(&slot_file(root, slot, upgrade::SLOT_VERSION))?;
    let floor = upgrade::esp_evidence(Some(&root.join("azlin")))?.signed_floor;
    Ok(match floor {
        Some(floor) if !may_run(found.as_deref(), &floor) => Err(NoStart::Older { floor, found }),
        Some(_) | None => Ok(Release { slot, line }),
    })
}

/// Whether this release is not older than the oldest one that the node may run.
fn may_run(found: Option<&str>, floor: &str) -> bool {
    found.is_some_and(|found| version_key(found).is_some() && !is_downgrade(found, floor))
}

/// The command line that the menu has for the release in `slot`, with the note that the ISO is still in the drive.
fn command_line(menu: &str, slot: &str) -> Option<String> {
    let its_slot = format!("azlin.slot={slot}");
    menu.lines()
        .filter_map(|line| line.trim_start().strip_prefix("cmdline:"))
        .find(|line| line.split_whitespace().any(|word| word == its_slot))
        .map(|line| format!("{} {STILL_THERE}", line.trim()))
}

/// Hands the kernel of this node to the running one, which starts it in place of itself when init says so.
///
/// # Errors
///
/// The disk is not as it was looked at, or the kernel refused it.
pub fn load(device: &str) -> Result<(), String> {
    mounted(device, |_, root| {
        // read once more: this is the disk that starts, and not the one that was there a moment ago
        let Release { slot, line } = release(root)?.map_err(|why| why.to_string())?;
        let kernel = slot_file(root, slot, upgrade::SLOT_KERNEL);
        let line = CString::new(line).map_err(|error| error.to_string())?;
        let file = safe_fs::open_regular(&kernel)
            .map_err(|error| format!("{}: {error}", kernel.display()))?;
        sys_raw::kexec_file_load(file.as_fd(), &line)
            .map_err(|error| format!("the kernel of slot {slot} was not taken: {error}"))
    })
}

/// What becomes of a disk that was set up from this ISO: it gets the mark of the ISO, and its kernel is loaded.
///
/// `had` are the disks that an order had for itself, the newest last. The last one with a boot partition is the new node: an old system on another disk
/// can have been cleared away after it, and then that disk has none.
///
/// # Errors
///
/// No disk has a node, or it cannot be started from here.
pub fn start_the_new_one(had: &[String], mark: &str) -> Result<(), String> {
    let volumes = Census::take().fat_volumes(ESP);
    let device = written(had, &volumes, disks::parent_disk)
        .ok_or("no disk with a node was found after the set-up")?;
    if let Err(why) = put_mark(&device, mark) {
        // when the ISO stays in the drive, the next start waits for orders for a while before it starts the disk
        initwarn!("iso: {device} does not say that it was set up: {why}");
    }
    load(&device)
}

/// The boot partition on the newest of these disks that has one. `disk_of` says on which disk a partition is.
fn written(had: &[String], volumes: &[String], disk_of: impl Fn(&str) -> String) -> Option<String> {
    let name = |path: &str| path.trim_start_matches("/dev/").to_string();
    had.iter().rev().find_map(|disk| {
        volumes
            .iter()
            .find(|volume| disk_of(&name(volume)) == name(disk))
            .cloned()
    })
}

fn put_mark(device: &str, mark: &str) -> Result<(), String> {
    mounted(device, |_, root| {
        sys::remount(HERE, config::ESP_FLAGS, "")
            .and_then(|()| {
                DurableFile::new(root.join(MARK)).replace(format!("{mark}\n").as_bytes())
            })
            .and_then(|()| sys::syncfs(HERE))
            .map_err(|error| error.to_string())
    })
}

#[cfg(test)]
#[path = "disk_test.rs"]
mod tests;
