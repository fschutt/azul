//! Finds and mounts the data disks. init looks at every block device, reads its superblock, and
//! mounts each XFS file system labelled `azlin-data*` at `/data/<label>` for s3d. It also tunes
//! those disks for the store's random shard reads (`mq-deadline`, 128 KiB read-ahead). The ESP is
//! found the same way, by its FAT label.
//!
//! Every read and mount has a time limit, so one dying disk cannot stop the boot.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use rustix::mount::MountFlags;

use azlin_proto::node_toml::labels;

use super::census::Census;
use super::sys::Bounded;
use super::{parse, sys};
use crate::contract::requests::{InitRequest, Refused, CONTENT_MAX};
use crate::{initlog, initwarn};

pub const DATA_ROOT: &str = "/data";

pub fn block_devices() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(CLASS_BLOCK)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| {
                    !n.starts_with("loop")
                        && !n.starts_with("ram")
                        && !n.starts_with("zram")
                        && !n.starts_with("sr")
                        && !n.starts_with("dm-")
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// `len` bytes of the device `dev` at `offset`; none when it does not open or does not read.
pub(super) fn read_at(dev: &str, offset: u64, len: usize) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(format!("/dev/{dev}")).ok()?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// The key of every bounded call that reads or writes the device `dev`: a device that hangs costs
/// one thread however many things ask it (a probe, a blank read), see [`sys::Pool`].
pub fn device_key(dev: &str) -> String {
    format!("dev:{dev}")
}

/// The key of a bounded call on the mount point `target` (a mount, an unmount, a listing).
fn mount_key(what: &str, target: &str) -> String {
    format!("{what}:{target}")
}

/// How long one superblock read may take.
const PROBE_LIMIT: std::time::Duration = super::census::PROBE_LIMIT;
/// How long one XFS mount (log recovery included) may take.
const MOUNT_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// The device mounted at `target`, from `/proc/self/mounts`.
pub fn mounted_source(target: &str) -> Option<String> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").ok()?;
    parse::mount_source(&mounts, target).map(String::from)
}

/// The whole disk of a partition (`sda1` -> `sda`, `vda` -> `vda`, `nvme0n1p1` -> `nvme0n1`).
pub(crate) fn parent_disk(dev: &str) -> String {
    parent_disk_in(Path::new(CLASS_BLOCK), dev)
}

/// The kernel's list of block devices: a link per device, partitions included.
pub(crate) const CLASS_BLOCK: &str = "/sys/class/block";

/// [`parent_disk`] over the block class `class` (a fake tree in the tests).
pub(crate) fn parent_disk_in(class: &Path, dev: &str) -> String {
    let p = class.join(dev);
    if let Ok(real) = std::fs::read_link(&p) {
        if let Some(parent) = real.parent().and_then(|p| p.file_name()) {
            let parent = parent.to_string_lossy().to_string();
            if parent != "block" {
                return parent;
            }
        }
    }
    dev.to_string()
}

/// The block queue settings of a data disk.
pub const DATA_QUEUE: [(&str, &str); 2] = [("scheduler", "mq-deadline"), ("read_ahead_kb", "128")];

fn tune(disk: &str) {
    for (knob, value) in DATA_QUEUE {
        if let Err(e) = sys::write_file(&format!("/sys/block/{disk}/queue/{knob}"), value) {
            initwarn!("{disk}: {knob} {value}: {e}");
        }
    }
}

/// Whether `target` is a mount point, according to `/proc/self/mounts`; none when that does not
/// read (said). A caller mounts on none (the same file system mounted again shows the same
/// files) and unmounts on none: unknown is never "not mounted, nothing to do".
pub fn is_mounted(target: &str) -> Option<bool> {
    mounted_as(target, None)
}

/// Like [`is_mounted`], but the file system type must also be `fstype`, if given.
pub fn mounted_as(target: &str, fstype: Option<&str>) -> Option<bool> {
    mounted_in(std::fs::read_to_string("/proc/self/mounts"), target, fstype)
}

/// [`mounted_as`] over the read of the mount table (K5: a failed read was "not mounted").
fn mounted_in(mounts: std::io::Result<String>, target: &str, fstype: Option<&str>) -> Option<bool> {
    match mounts {
        Ok(m) => Some(parse::mounts_lists(&m, target, fstype)),
        Err(e) => {
            initwarn!("/proc/self/mounts: {e}: whether {target} is mounted is not known");
            None
        }
    }
}

/// Mounts every `azlin-data*` file system that is not mounted yet, owned by `uid` (s3d), and
/// returns the new mount points sorted by label. At boot that is every data disk; on a rescan
/// request it is the disks added since.
pub fn mount_data(uid: u32) -> Vec<String> {
    mount_data_returning(uid, &[])
}

/// The mount options of a data disk: noatime (reads cause no metadata writes, so cached inodes
/// stay clean), logbsize=256k (larger XFS log buffers, for the many small metadata updates of an
/// object store). XFS's own defaults (inode64, 8 log buffers) already suit metadata caching; its
/// inode cache is kept by vm.vfs_cache_pressure (`s3d::memory::kernel`). A disk
/// whose dead mount was just let go of (`returning`) also gets `nouuid`: the shut-down file
/// system stays in the kernel while anything still holds a file on it, and XFS refuses a second
/// file system with its UUID until then. It cannot be the same disk mounted twice: init mounts
/// one device per label, and the dead one no longer has a mount point.
pub fn data_mount_options(returning: bool) -> &'static str {
    if returning {
        "logbsize=256k,nouuid"
    } else {
        "logbsize=256k"
    }
}

/// [`mount_data`], with the labels in `returning` mounted as disks that come back
/// ([`data_mount_options`]). It looks at the devices once ([`Census`]); a caller that has a census
/// of its own mounts from it ([`mount_data_from`]).
pub fn mount_data_returning(uid: u32, returning: &[String]) -> Vec<String> {
    mount_data_from(&Census::take(), uid, returning)
}

/// [`mount_data_returning`] from the devices `census` looked at.
pub fn mount_data_from(census: &Census, uid: u32, returning: &[String]) -> Vec<String> {
    let mut mounts = Vec::new();
    if let Err(e) = std::fs::create_dir_all(DATA_ROOT) {
        initwarn!("{DATA_ROOT}: {e}");
    }
    let found: Vec<(String, String)> = census
        .xfs_labels()
        .into_iter()
        .filter_map(|(d, label)| {
            if !label.starts_with(labels::DATA_PREFIX) {
                return None;
            }
            if !parse::valid_data_label(&label) {
                initwarn!("/dev/{d}: XFS label {label:?} is not a data disk's ({} and up to 2 of A-Z a-z 0-9 _ -); not mounted", labels::DATA_PREFIX);
                return None;
            }
            Some((label, d))
        })
        .collect();
    let (plan, doubled) = plan_data_mounts(found);
    for (label, devs) in doubled {
        initwarn!(
            "{} devices carry the label {label} ({}): init mounts none of them, which one holds the disk's data is not known",
            devs.len(),
            devs.join(", ")
        );
    }
    for (label, dev) in plan {
        let target = format!("{DATA_ROOT}/{label}");
        if is_mounted(&target) == Some(true) {
            // a mount whose call gave up ("it may still finish") and then finished was never given
            // to s3d nor tuned: the next pass found it mounted and went on
            if finish_late_mount(&target, uid, give_to, PROBE_LIMIT) == Some(true) {
                tune(&parent_disk(&dev));
                initwarn!("{target}: it finished mounting after the call that made it gave up; given to s3d and tuned now");
                mounts.push(target);
            }
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&target) {
            initwarn!("{target}: {e}");
            continue;
        }
        super::watchdog::alive();
        let (src, at) = (format!("/dev/{dev}"), target.clone());
        let opts = data_mount_options(returning.contains(&label));
        let mounted = sys::run_bounded(
            &mount_key("mount", &target),
            "mount",
            MOUNT_LIMIT,
            move || sys::mount(&src, &at, "xfs", MountFlags::NOATIME, opts),
        );
        match mounted {
            Bounded::Done(Ok(())) => {
                if let Err(e) = sys::chown(&target, uid, uid) {
                    initwarn!("{target}: chown to s3d: {e}");
                }
                tune(&parent_disk(&dev));
                initlog!("mounted /dev/{dev} ({label}) at {target}");
                mounts.push(target);
            }
            Bounded::Done(Err(e)) => initwarn!("mount /dev/{dev} ({label}): {e}"),
            other => {
                if let Some(said) =
                    other.unanswered(&format!("mount /dev/{dev} ({label})"), MOUNT_LIMIT)
                {
                    initwarn!("{said}; going on without it (it may still finish)");
                }
            }
        }
    }
    mounts
}

/// Gives the root of the mount at `target` to `uid` (s3d) unless it is its already: whether it did.
fn give_to(target: &str, uid: u32) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    if std::fs::metadata(target)?.uid() == uid {
        return Ok(false);
    }
    sys::chown(target, uid, uid)?;
    Ok(true)
}

/// A data disk found mounted at `target` whose mount nobody gave to s3d: the call that made the mount
/// gave up after [`MOUNT_LIMIT`] ("it may still finish") and the chown and the queue tuning that
/// follow a mount were never made, and the next pass found it mounted and went on - s3d could not
/// write to it (X-DELTA-NODE-INIT-24; B7-6). Its root's owner says. `give` gives it to `uid` unless
/// it is its already, bounded by `limit` (a disk that took that long to mount may hang on a stat):
/// `Some(true)` when it was given now and wants its tuning, `Some(false)` when it was s3d's,
/// `None` when that could not be told (said).
fn finish_late_mount(
    target: &str,
    uid: u32,
    give: fn(&str, u32) -> std::io::Result<bool>,
    limit: std::time::Duration,
) -> Option<bool> {
    let at = target.to_string();
    match sys::run_bounded(&mount_key("owner", target), "owner", limit, move || {
        give(&at, uid)
    }) {
        Bounded::Done(Ok(given)) => Some(given),
        Bounded::Done(Err(e)) => {
            initwarn!("{target}: its owner is not known and it is not given to s3d: {e}");
            None
        }
        other => {
            if let Some(said) = other.unanswered(target, limit) {
                initwarn!("{said}; not given to s3d now");
            }
            None
        }
    }
}

/// The data disks to mount, `(label, device)` in label order, from the probed `(label, device)`
/// pairs, and the labels several devices carry with their devices. Such a label mounts on none of
/// them: mounting the first by kernel name would be mounting by the order the disks appear (R01),
/// and the other copy may be the one with the disk's data.
pub fn plan_data_mounts(
    mut found: Vec<(String, String)>,
) -> (Vec<(String, String)>, Vec<(String, Vec<String>)>) {
    found.sort();
    let mut plan: Vec<(String, String)> = Vec::new();
    let mut doubled: Vec<(String, Vec<String>)> = Vec::new();
    for (label, dev) in found {
        if let Some((_, devs)) = doubled.iter_mut().find(|(l, _)| *l == label) {
            devs.push(dev);
            continue;
        }
        if let Some(i) = plan.iter().position(|(l, _)| *l == label) {
            let (_, first) = plan.remove(i);
            doubled.push((label, vec![first, dev]));
            continue;
        }
        plan.push((label, dev));
    }
    (plan, doubled)
}

/// The device to mount as the metadata SSD among the devices carrying [`META_LABEL`]: none when
/// there is none, and an error (said) when several carry it: which one holds the group is not
/// known, and mounting the first would be mounting by order (R01).
pub fn plan_meta_mount(found: &[String]) -> Result<Option<String>, String> {
    match found {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        many => Err(format!(
            "{} devices carry the label {META_LABEL} ({}): none is mounted",
            many.len(),
            many.join(", ")
        )),
    }
}

/// The metadata SSD's XFS label (REVIEW27 R01): `node provision --meta-disk` formats it, init
/// mounts it at `/data/azlin-meta` for s3d (node.toml `[meta] dir`: the Raft log, meta.db, its
/// snapshots and the data disks' indexes). Never a data disk: s3d gets no `--data-dir` for it.
pub const META_LABEL: &str = azlin_proto::node_toml::META_LABEL;

/// Mounts the metadata SSD (label [`META_LABEL`]) at `/data/azlin-meta`, owned by `uid`, when the
/// server has one and it is not mounted yet: by its label, never by the order the disks appear.
/// The mount point, or none (no SSD, or it did not mount: s3d then keeps the metadata on the
/// data disks, mirrored, and says so).
pub fn mount_meta(uid: u32) -> Option<String> {
    mount_meta_from(&Census::take(), uid)
}

/// [`mount_meta`] from the devices `census` looked at.
pub fn mount_meta_from(census: &Census, uid: u32) -> Option<String> {
    let target = azlin_proto::node_toml::META_MOUNT.to_string();
    if is_mounted(&target) == Some(true) {
        return Some(target);
    }
    let found = census.meta_devices();
    mount_meta_at(&target, &found, uid, |dev, at| {
        super::watchdog::alive();
        let key = mount_key("mount", at);
        let (src, at) = (format!("/dev/{dev}"), at.to_string());
        let opts = data_mount_options(false);
        sys::run_bounded(&key, "mount", MOUNT_LIMIT, move || {
            sys::mount(&src, &at, "xfs", MountFlags::NOATIME, opts)
        })
    })
}

/// [`mount_meta`] at `target` among the devices `found` carrying the label, mounting with
/// `mount(device, target)` (which says how it ended: [`Bounded`]).
fn mount_meta_at<E: std::fmt::Display>(
    target: &str,
    found: &[String],
    uid: u32,
    mount: impl FnOnce(&str, &str) -> Bounded<Result<(), E>>,
) -> Option<String> {
    // no directory is made before a device is chosen: an SSD that is not there leaves none on the
    // RAM root for s3d to take for its metadata
    let dev = match plan_meta_mount(found) {
        Ok(dev) => dev?,
        Err(why) => {
            initwarn!("{why}; the metadata stays on the data disks");
            return None;
        }
    };
    if let Err(e) = std::fs::create_dir_all(target) {
        initwarn!("{target}: {e}");
        return None;
    }
    let target = target.to_string();
    match mount(&dev, &target) {
        Bounded::Done(Ok(())) => {
            if let Err(e) = sys::chown(&target, uid, uid) {
                initwarn!("{target}: chown to s3d: {e}");
            }
            initlog!("mounted /dev/{dev} ({META_LABEL}) at {target}: the metadata SSD");
            Some(target)
        }
        Bounded::Done(Err(e)) => {
            initwarn!("mount /dev/{dev} ({META_LABEL}): {e}; the metadata stays on the data disks");
            None
        }
        other => {
            if let Some(said) =
                other.unanswered(&format!("mount /dev/{dev} ({META_LABEL})"), MOUNT_LIMIT)
            {
                initwarn!("{said}; the metadata stays on the data disks");
            }
            None
        }
    }
}

/// The data disks mounted now at `/data/<label>`, from the kernel's mount table, in label order;
/// none when the table does not read: a caller never takes that for "nothing is mounted".
pub fn mounted_data_dirs() -> Option<Vec<String>> {
    mounts_table().map(|table| parse::data_mounts(&table))
}

/// The kernel's table of mounts; none when it does not read: a caller never takes that for "nothing
/// is mounted".
fn mounts_table() -> Option<String> {
    // policy: none says the table did not read
    std::fs::read_to_string("/proc/self/mounts").ok()
}

/// Tells s3d which data labels the node carries ([`crate::s3d::health::LABELS_FILE`]): every label
/// `census` found, mounted or not, so a new disk is never given the label of one that is there and
/// does not mount (a format that was cut off, REVIEW28 B7-15). A disk that carries a label and does
/// not mount is said. Mounted is judged from the kernel's table after the mounts.
pub fn publish_labels(census: &Census) {
    let Some(table) = mounts_table() else {
        initwarn!("/proc/self/mounts does not read: the labels of the node are not listed");
        return;
    };
    publish_labels_into(
        Path::new(crate::s3d::health::HEALTH_DIR),
        census,
        &parse::data_mounts(&table),
        &parse::data_mount_devices(&table),
        azlin_proto::units::UnixSecs::new(crate::util::now()),
    );
}

/// [`publish_labels`] into the readings directory `dir`, with `mounted` the data disks mounted,
/// `mounted_devs` the devices they are mounted from and `at` the time init looked.
pub(crate) fn publish_labels_into(
    dir: &Path,
    census: &Census,
    mounted: &[String],
    mounted_devs: &[String],
    at: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) {
    let answer = census.labels_answer(mounted, mounted_devs, at);
    for d in &answer.disks {
        match d.state {
            crate::s3d::health::LabelState::Mounted => {}
            crate::s3d::health::LabelState::Unmounted => initwarn!(
                "/dev/{} carries {} and is not mounted: no file system to mount (a format that was cut off?); the label is not given to another disk",
                d.dev,
                d.label
            ),
            crate::s3d::health::LabelState::Doubled => initwarn!(
                "/dev/{} carries {}, as does another device, and is not the one mounted",
                d.dev,
                d.label
            ),
        }
    }
    let path = dir.join(crate::s3d::health::LABELS_FILE);
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| serde_json::to_vec(&answer).map_err(std::io::Error::other))
        .and_then(|body| crate::util::durable::DurableFile::new(&path).replace(&body));
    if let Err(e) = written {
        initwarn!("{}: {e}", path.display());
    }
}

/// Whether s3d left a request init acts on in the request directory (tmpfs: the main loop may
/// look): any regular file but the health reader's and a staged one. [`handle_requests`] acts on
/// them. An entry that is no regular file (a directory, a link) is no request: it woke the loop's
/// job for it at every pass, for ever, since a directory cannot be taken away like a file, and that
/// job went first in the loop's order - the rollback, the end of a format and the reconcilers never
/// ran (X-DELTA-NODE-INIT-11). [`handle_requests_in`] sweeps such entries away.
pub fn requests_waiting() -> bool {
    requests_waiting_in(Path::new(crate::s3d::disks::REQUEST_DIR))
}

fn requests_waiting_in(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                // (`file_type` does not follow a link: a link is no regular file)
                // X-ARCH30-3A-17 (C, no lint names `is_ok_and`): an entry whose type cannot be read does not wake the job
                // (waking it for an entry that cannot be settled is X-DELTA-NODE-INIT-11 again: it would run at every
                // pass); the request folder is on tmpfs, where this does not fail, and the loop looks again
                e.file_type().is_ok_and(|t| t.is_file())
                    && !crate::s3d::health::is_health_request(&name)
                    && !crate::util::durable::is_staging(&name)
            })
        })
        // policy: a request directory that does not read has no request in it; the loop looks again
        .unwrap_or(false)
}

/// Handles s3d's disk requests. s3d runs unprivileged and cannot mount, so it leaves a file in
/// `/run/azlin/disks` named and filled as an [`InitRequest`] says (REVIEW28 X-AR4-2). `rescan`
/// mounts disks that appeared since boot. `umount-<label>` unmounts a disk whose data s3d has moved
/// away, so it can be pulled. `format-<disk>` starts a format. A file init has no request for, or
/// one it cannot act on, is refused loudly (said, and in the boot status), never dropped silently.
/// Returns the new mount points.
pub fn handle_requests(uid: u32, formats: &super::format::Formats) -> Vec<String> {
    // the kernel's table says what is mounted; one that does not read is no reason to act
    let Some(mut mounts) = mounted_data_dirs() else {
        initwarn!("/proc/self/mounts does not read: s3d's disk requests wait");
        return Vec::new();
    };
    let dir = std::path::Path::new(crate::s3d::disks::REQUEST_DIR);
    handle_requests_in(dir, uid, &mut mounts, formats)
}

/// The most request files one pass takes: s3d writes only a few at a time, and the bound keeps
/// one pass short anyway.
const MAX_REQUESTS: usize = 64;

/// One request file of s3d's, read.
pub(crate) struct Pending {
    path: std::path::PathBuf,
    pub(crate) name: String,
    /// What the file held when it was read; none when it did not read. [`Pending::settle`] takes the
    /// file away only while it still holds this.
    held: Option<Vec<u8>>,
    /// What init makes of it.
    pub(crate) request: Result<InitRequest, Refused>,
}

impl Pending {
    /// Takes the request file away, once it was acted on or refused (REVIEW28 X-AR4-2: it was taken
    /// away first, so a crash or a hang in the action lost the request). s3d replaces a request
    /// of the same name by a rename (a second `rescan` carries another token), so a file that holds
    /// something else now is a newer request, and the next pass takes it.
    fn settle(&self) {
        let now = crate::util::safe_fs::read_regular(&self.path, CONTENT_MAX);
        let unchanged = match (&self.held, &now) {
            (_, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return,
            (Some(was), Ok(is)) => was == is,
            (None, Err(_)) => true,
            (Some(_), Err(_)) | (None, Ok(_)) => false,
        };
        if !unchanged {
            return;
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => initwarn!("{}: {e}; it will be acted on again", self.path.display()),
        }
    }
}

/// The request files waiting in `dir`, read and parsed ([`InitRequest::parse_read`]). The health
/// reader's requests (`smartd`'s) and a request still being written (its staging file, renamed
/// once synced) are not init's.
pub(crate) fn pending_in(dir: &std::path::Path) -> Vec<Pending> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if crate::s3d::health::is_health_request(&name)
                || crate::util::durable::is_staging(&name)
            {
                return None;
            }
            let path = e.path();
            let read = crate::util::safe_fs::read_regular(&path, CONTENT_MAX);
            let request = InitRequest::parse_read(&name, &read);
            Some(Pending {
                path,
                name,
                held: read.ok(),
                request,
            })
        })
        .take(MAX_REQUESTS)
        .collect()
}

/// [`handle_requests`] of the request directory `dir`.
fn handle_requests_in(
    dir: &std::path::Path,
    uid: u32,
    mounts: &mut Vec<String>,
    formats: &super::format::Formats,
) -> Vec<String> {
    // s3d owns the directory: what is no regular file (a directory, a link, a FIFO) is removed
    // through a handle on it, as the node.toml requests' directory is (X-AR4-29), and is no request
    super::config::sweep_non_regular(dir);
    let mut added = Vec::new();
    for pending in pending_in(dir) {
        match &pending.request {
            Err(refused) => {
                let msg = format!("refused s3d's request {:?}: {refused}", pending.name);
                initwarn!("{msg}");
                super::status::note_error(&msg);
            }
            Ok(InitRequest::Rescan { token }) => {
                // a disk plugged back finds its label's mount point free again
                let released = release_dead(mounts, mount_answers, sys::umount, PROBE_LIMIT);
                let returning: Vec<String> = released
                    .iter()
                    .filter_map(|t| t.strip_prefix(&format!("{DATA_ROOT}/")))
                    .map(String::from)
                    .collect();
                // the same steps as the boot's: the data disks, the metadata SSD that enumerated
                // late (REVIEW28 B7-6), the labels, the blank disks answering `token`
                let new = super::disk_reconcile::rescan(
                    &mut super::disk_reconcile::System,
                    uid,
                    &returning,
                    token,
                );
                mounts.extend(new.iter().cloned());
                added.extend(new);
            }
            Ok(InitRequest::Format { disk, label }) => formats.request(disk, label),
            Ok(InitRequest::Umount { label }) => {
                let target = format!("{DATA_ROOT}/{label}");
                if mounts.contains(&target) {
                    // The log ring may keep a segment open on this disk, and the unmount would
                    // fail with EBUSY. Move the ring away first.
                    super::ring::detach(&target);
                    unmount_evacuated(&target, mounts, sys::umount, UMOUNT_LIMIT);
                } else {
                    initwarn!(
                        "refused s3d's request {:?}: not a data disk init mounted",
                        pending.name
                    );
                }
            }
        }
        pending.settle();
    }
    added
}

/// Whether the file system mounted at `target` still answers: a listing of its root. An XFS
/// that shut down under a pulled or dead disk answers every access with EIO, and its mount stays
/// until someone unmounts it.
fn mount_answers(target: &str) -> bool {
    let listed = std::fs::read_dir(target)
        .and_then(|mut entries| entries.next().transpose())
        .map(|_| ());
    listing_answers(listed)
}

/// Whether a listing's outcome says the file system answers (K5-8, [`IoClass`]): a listing that
/// worked does; a media error (a shut-down XFS answers EIO) or anything that says the file system
/// is gone does not. A shortage of PID 1's own (EMFILE, ENFILE, ENOMEM) says nothing about the
/// disk: it answers, and the live disk stays mounted (read as "no longer answers", it was lazily
/// unmounted under s3d).
///
/// [`IoClass`]: crate::util::ioclass::IoClass
fn listing_answers(listed: std::io::Result<()>) -> bool {
    match listed {
        Ok(()) => true,
        Err(e) => crate::util::ioclass::IoClass::of(&e).is_shortage(),
    }
}

/// Lets go of the data mounts of `mounts` whose file system answers with an error: the disk
/// under it was pulled or died. Such a mount pins its label, so the disk plugged back (the same
/// label) could not be mounted there again. The unmount is lazy: s3d may still hold files on the
/// dead file system until it lets go of the failed disk. The empty mount point goes too, so
/// nothing written by path lands on the root file system; the next mount creates it again.
/// A mount whose probe does not finish within `limit` stays: a pulled disk's file system
/// answers at once (EIO), a hang is a disk still there and dying, and `run_bounded` also gives
/// up at once while too many earlier calls hang, which must never let go of a live disk.
/// Returns the mount points let go of.
fn release_dead(
    mounts: &mut Vec<String>,
    answers: fn(&str) -> bool,
    umount: fn(&str) -> std::io::Result<()>,
    limit: std::time::Duration,
) -> Vec<String> {
    let mut gone = Vec::new();
    for target in mounts.clone() {
        super::watchdog::alive();
        let t = target.clone();
        match sys::run_bounded(&mount_key("fs", &target), "probe", limit, move || {
            answers(&t)
        }) {
            Bounded::Done(false) => {}
            Bounded::Done(true) => continue,
            other => {
                if let Some(said) = other.unanswered(&target, limit) {
                    initwarn!("{said}; left mounted (a disk still there and dying)");
                }
                continue;
            }
        }
        // the log ring may keep a segment open there: it moves to another disk first
        super::ring::detach(&target);
        let t = target.clone();
        match sys::run_bounded(&mount_key("umount", &target), "umount", limit, move || {
            umount(&t)
        }) {
            Bounded::Done(Ok(())) => {
                initwarn!("{target}: its file system no longer answers (the disk was pulled or died); let go of it, so the disk can be mounted again when it is back");
                mounts.retain(|m| *m != target);
                let _ = std::fs::remove_dir(&target);
                // a disk that comes back there is a new one: the log ring may go on it
                super::ring::unmounted(&target);
                gone.push(target);
            }
            Bounded::Done(Err(e)) => {
                initwarn!("{target}: its file system no longer answers; umount: {e}")
            }
            other => {
                if let Some(said) = other.unanswered(&format!("{target}: its umount"), limit) {
                    initwarn!("{target}: its file system no longer answers and {said}");
                }
            }
        }
    }
    gone
}

/// How long PID 1 waits for one unmount. A disk that died can hang the call in the kernel, and
/// init's loop (or the shutdown) must go on without it.
const UMOUNT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Unmounts `target`, a data disk s3d has moved its data away from, through `umount`, waiting
/// at most `limit`. The mount point leaves `mounts` only when the unmount finished, so a disk
/// whose unmount hung is tried again by a later request or at shutdown.
fn unmount_evacuated(
    target: &str,
    mounts: &mut Vec<String>,
    umount: fn(&str) -> std::io::Result<()>,
    limit: std::time::Duration,
) {
    let t = target.to_string();
    match sys::run_bounded(&mount_key("umount", target), "umount", limit, move || {
        umount(&t)
    }) {
        Bounded::Done(Ok(())) => {
            initlog!("unmounted {target} (evacuated; the disk can be pulled)");
            super::ring::unmounted(target);
            mounts.retain(|m| m != target);
            // An empty mount point left behind is harmless: the next rescan reuses it.
            let _ = std::fs::remove_dir(target);
        }
        Bounded::Done(Err(e)) => initwarn!("umount {target}: {e}"),
        other => {
            if let Some(said) = other.unanswered(&format!("umount {target}"), limit) {
                initwarn!("{said}; going on without it (it may still finish)");
            }
        }
    }
}

pub fn unmount_all(mounts: &[String]) {
    for m in mounts.iter().rev() {
        let t = m.clone();
        match sys::run_bounded(&mount_key("umount", m), "umount", UMOUNT_LIMIT, move || {
            sys::umount(&t)
        }) {
            Bounded::Done(Ok(())) => initlog!("unmounted {m}"),
            Bounded::Done(Err(e)) => initwarn!("umount {m}: {e}"),
            other => {
                if let Some(said) = other.unanswered(&format!("umount {m}"), UMOUNT_LIMIT) {
                    initwarn!("{said}; going on");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// X-DELTA-NODE-INIT-24 (B7-6): a mount whose call gave up after `MOUNT_LIMIT` ("it may still
    /// finish") and then finished was never given to s3d nor tuned - the chown and the tuning follow
    /// the mount in the caller - and the next pass found it mounted and went on, so s3d could not
    /// write to the disk. A pass that finds a data disk mounted looks at the owner of its root and
    /// gives it to s3d when it is not its (bounded: a disk that took that long may hang on a stat).
    /// RED by reasoning: `finish_late_mount` and `give_to` do not exist on the old code, which
    /// `continue`d at a mounted target.
    #[test]
    fn x_delta_node_init_24_a_mount_that_finished_after_its_call_gave_up_is_given_to_s3d() {
        fn another_owner(_: &str, _: u32) -> std::io::Result<bool> {
            Ok(true)
        }
        fn s3ds_already(_: &str, _: u32) -> std::io::Result<bool> {
            Ok(false)
        }
        fn unreadable(_: &str, _: u32) -> std::io::Result<bool> {
            Err(std::io::Error::from_raw_os_error(5))
        }
        fn hangs(_: &str, _: u32) -> std::io::Result<bool> {
            std::thread::sleep(Duration::from_millis(300));
            Ok(true)
        }
        let limit = Duration::from_millis(100);
        let target = "/data/azlin-data71";
        assert_eq!(
            finish_late_mount(target, 1000, another_owner, limit),
            Some(true),
            "given now: tune it"
        );
        assert_eq!(
            finish_late_mount(target, 1000, s3ds_already, limit),
            Some(false),
            "s3d's already: nothing to do"
        );
        assert_eq!(
            finish_late_mount(target, 1000, unreadable, limit),
            None,
            "an owner that cannot be told is no owner that is s3d's"
        );
        assert_eq!(
            finish_late_mount("/data/azlin-data72", 1000, hangs, limit),
            None,
            "a stat that hangs costs the limit, once"
        );
        // the real step: a directory its owner already owns is left alone, one that is not there is
        // an error (said), not a disk given away
        let dir = tempfile::tempdir().unwrap();
        let uid = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(dir.path()).unwrap());
        assert!(!give_to(&dir.path().to_string_lossy(), uid).unwrap());
        assert!(give_to(&dir.path().join("none").to_string_lossy(), uid).is_err());
    }

    /// R01: a disk is mounted by its label, never by the order the disks appear. Two devices
    /// with one label (a data label or the metadata SSD's) mount neither, and say so; before,
    /// the first by kernel name was mounted (the meta SSD with a warning, a data disk silently).
    #[test]
    fn two_devices_with_one_label_mount_neither_and_say_so() {
        let found = vec![
            ("azlin-data1".to_string(), "sdc".to_string()),
            ("azlin-data0".to_string(), "sdb".to_string()),
            ("azlin-data1".to_string(), "sda".to_string()),
        ];
        let (plan, doubled) = plan_data_mounts(found);
        assert_eq!(plan, vec![("azlin-data0".to_string(), "sdb".to_string())]);
        assert_eq!(
            doubled,
            vec![(
                "azlin-data1".to_string(),
                vec!["sda".to_string(), "sdc".to_string()]
            )]
        );
        // three of one label are all named
        let (plan, doubled) = plan_data_mounts(vec![
            ("azlin-data2".into(), "sdd".into()),
            ("azlin-data2".into(), "sde".into()),
            ("azlin-data2".into(), "sdf".into()),
        ]);
        assert!(plan.is_empty());
        assert_eq!(doubled[0].1.len(), 3);
        let why = plan_meta_mount(&["nvme0n1".into(), "nvme1n1".into()]).unwrap_err();
        assert!(why.contains("nvme0n1") && why.contains("nvme1n1"), "{why}");
        assert_eq!(
            plan_meta_mount(&["nvme0n1".into()]),
            Ok(Some("nvme0n1".to_string()))
        );
    }

    /// A server without a metadata SSD gets no mount and no directory for one, and neither does
    /// one with two devices under the label (TESTREVIEW27: this was a check of the text's order).
    /// Through mount_meta's own decision: the directory is made and the mount tried only for one
    /// device, and a mount that fails or does not finish is no metadata SSD.
    /// The meta mount is the data root and the label, as init mounts the data disks.
    #[test]
    fn the_meta_mount_is_the_data_root_and_its_label() {
        assert_eq!(
            azlin_proto::node_toml::META_MOUNT,
            format!("{DATA_ROOT}/{META_LABEL}")
        );
    }

    #[test]
    fn no_meta_ssd_creates_no_directory() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("azlin-meta");
        let at = target.to_str().unwrap();
        let never =
            |_: &str, _: &str| -> Bounded<Result<(), String>> { panic!("a mount was tried") };
        assert_eq!(mount_meta_at(at, &[], 0, never), None);
        assert!(!target.exists(), "a directory without an SSD");
        let two = ["nvme0n1".to_string(), "nvme1n1".to_string()];
        assert_eq!(mount_meta_at(at, &two, 0, never), None);
        assert!(
            !target.exists(),
            "a directory for two devices under one label"
        );
        let failed = mount_meta_at(at, &two[..1], 0, |dev, to| {
            assert_eq!((dev, to), ("nvme0n1", at));
            Bounded::Done(Err("EIO".to_string()))
        });
        assert_eq!(failed, None);
        let hung = mount_meta_at(at, &two[..1], 0, |_, _| {
            Bounded::<Result<(), String>>::TimedOut
        });
        assert_eq!(hung, None);
    }

    /// K5-8: a rescan lets go of a data mount only when its file system says it is gone. PID 1
    /// out of file descriptors or memory (EMFILE, ENFILE, ENOMEM) is no answer about the disk:
    /// before the fix any listing error read as "no longer answers" and the live disk was lazily
    /// unmounted under s3d.
    #[test]
    fn k5_8_a_shortage_of_pid_1_is_no_dead_file_system() {
        let os = std::io::Error::from_raw_os_error;
        assert!(listing_answers(Ok(())), "setup: a listing that works");
        for (errno, what) in [(24, "EMFILE"), (23, "ENFILE"), (12, "ENOMEM")] {
            assert!(
                listing_answers(Err(os(errno))),
                "K5-8: {what} lets go of a live disk"
            );
        }
        assert!(!listing_answers(Err(os(5))), "EIO: a shut-down XFS, let go");
        assert!(
            !listing_answers(Err(std::io::Error::from(std::io::ErrorKind::NotFound))),
            "gone: let go"
        );
        // a real listing of a directory that is there answers
        let d = tempfile::tempdir().unwrap();
        assert!(mount_answers(&d.path().display().to_string()));
        assert!(!mount_answers("/nonexistent-azlin-k5-8"));
    }

    /// Shard reads are random: a read takes one needle, and the needles around it belong to other
    /// placement groups. Read-ahead past a few pages only reads what nobody asked for.
    #[test]
    fn data_disks_read_ahead_128_kib_and_sort_requests_with_mq_deadline() {
        let get = |knob: &str| DATA_QUEUE.iter().find(|(k, _)| *k == knob).map(|(_, v)| *v);
        assert_eq!(get("read_ahead_kb"), Some("128"));
        assert_eq!(get("scheduler"), Some("mq-deadline"));
    }

    /// A disk that died after s3d asked for its unmount can hang the call in the kernel. PID 1's
    /// loop must go on: the wait ends after its limit and the disk stays in the list of mounts.
    /// While that call still hangs, a second request for the same mount point is refused at once
    /// (one hung mount costs one thread however often it is asked), and once the call is back a
    /// later request or the shutdown tries again.
    #[test]
    fn an_unmount_that_hangs_is_given_up_and_the_disk_stays_listed() {
        static RELEASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn hangs(_: &str) -> std::io::Result<()> {
            while !RELEASE.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        }
        fn works(_: &str) -> std::io::Result<()> {
            Ok(())
        }
        let target = "/data/azlin-data3-test".to_string();
        let mut mounts = vec![target.clone()];
        let start = Instant::now();
        unmount_evacuated(&target, &mut mounts, hangs, Duration::from_millis(300));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "waited {:?} for an unmount that never returns",
            start.elapsed()
        );
        assert_eq!(mounts, vec![target.clone()], "not unmounted: still listed");
        // asked again while the first still hangs: refused at once, not another thread
        let again = Instant::now();
        unmount_evacuated(&target, &mut mounts, works, Duration::from_secs(30));
        assert!(again.elapsed() < Duration::from_secs(2), "a refusal waits");
        assert_eq!(mounts, vec![target.clone()], "a stuck mount is not retried");
        // the hung call returns (the dead disk is gone): the next request unmounts
        RELEASE.store(true, std::sync::atomic::Ordering::SeqCst);
        let until = Instant::now() + Duration::from_secs(5);
        while sys::pool().stuck_key(&mount_key("umount", &target)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        unmount_evacuated(&target, &mut mounts, works, Duration::from_millis(300));
        assert!(mounts.is_empty(), "unmounted: off the list");
    }

    /// A pulled disk leaves its XFS shut down and still mounted, and every access to it fails.
    /// That dead mount pins the label, so the disk plugged back (same label) was never mounted
    /// again ("rescan: 0 new disks"). A rescan lets go of a mount whose file system answers
    /// with an error, so the returning disk is mounted in its place. Live mounts stay, and so
    /// does one that hangs: that disk is still there, dying.
    #[test]
    fn a_rescan_lets_go_of_a_dead_mount_so_the_returning_disk_can_be_mounted() {
        fn answers(target: &str) -> bool {
            if target.ends_with("azlin-data7") {
                std::thread::sleep(Duration::from_secs(30));
            }
            !target.ends_with("azlin-data5")
        }
        fn works(_: &str) -> std::io::Result<()> {
            Ok(())
        }
        let live = "/data/azlin-data1".to_string();
        let dead = "/data/azlin-data5".to_string();
        let hung = "/data/azlin-data7".to_string();
        let mut mounts = vec![live.clone(), dead.clone(), hung.clone()];
        let start = Instant::now();
        let gone = release_dead(&mut mounts, answers, works, Duration::from_millis(300));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(gone, vec![dead]);
        assert_eq!(mounts, vec![live, hung]);
    }

    /// A disk that comes back is mounted with `nouuid`: its old, shut-down file system can stay
    /// in the kernel while something still holds a file on it, and XFS refuses a second one with
    /// its UUID meanwhile. A disk mounted the usual way keeps the UUID check.
    #[test]
    fn a_returning_disk_is_mounted_past_the_uuid_its_dead_mount_still_holds() {
        assert!(data_mount_options(true).split(',').any(|o| o == "nouuid"));
        assert!(!data_mount_options(false).contains("nouuid"));
        assert!(data_mount_options(false).contains("logbsize=256k"));
    }

    /// TESTREVIEW27 (DURABLE27): s3d writes its requests through a staging file renamed once
    /// synced; init's request loop must leave one being written alone (taking it away fails the
    /// writer's rename, acting on it acts on half a request). Driven through the loop itself: a
    /// staged request stays, a whole one (an unmount of a disk init did not mount: refused) goes.
    #[test]
    fn the_disk_request_loop_leaves_a_staged_request_alone() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("umount-azlin-data3.0123456789abcdef.0.new");
        std::fs::write(&staged, b"").unwrap();
        let whole = dir.path().join("umount-azlin-data9");
        std::fs::write(&whole, b"").unwrap();
        let health = dir.path().join("health-azlin-data1");
        std::fs::write(&health, b"").unwrap();
        let mut mounts = vec![format!("{DATA_ROOT}/azlin-data3")];
        let formats = super::super::format::Formats::default();
        let added = handle_requests_in(dir.path(), 0, &mut mounts, &formats);
        assert!(added.is_empty());
        assert!(staged.exists(), "a request still being written was taken");
        assert!(!whole.exists(), "a whole request was not taken");
        assert!(health.exists(), "the health reader's request was taken");
        assert_eq!(
            mounts,
            vec![format!("{DATA_ROOT}/azlin-data3")],
            "acted on a staged unmount"
        );
    }

    /// X-DELTA-NODE-INIT-11: s3d (uid 1000, or a compromise of it) leaves a directory in the request
    /// directory. `requests_waiting` said yes for any entry but a health or staging file, the job went
    /// first in the loop's order at every pass, `settle` could not remove a directory ("it will be acted
    /// on again"), and the rollback, the end of a format and the reconcilers never ran - a release that
    /// did this to itself had its rollback blocked. A directory and a link are no request now; the loop
    /// sweeps them away, and the real requests next to them are acted on as before.
    #[test]
    fn x_delta_node_init_11_a_directory_in_the_request_directory_is_no_request_and_is_swept() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("precious"), b"keep").unwrap();
        std::fs::create_dir(dir.path().join("rescan")).unwrap();
        std::fs::create_dir(dir.path().join("format-sdb")).unwrap();
        std::fs::write(dir.path().join("format-sdb/inner"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("umount-azlin-data1")).unwrap();
        assert!(
            !requests_waiting_in(dir.path()),
            "entries that are no regular file are no request: the loop's job is not woken for them"
        );
        // a real request beside them wakes it, and the loop acts on it and sweeps the rest
        let whole = dir.path().join("umount-azlin-data9");
        std::fs::write(&whole, b"").unwrap();
        assert!(requests_waiting_in(dir.path()));
        let mut mounts = Vec::new();
        let formats = super::super::format::Formats::default();
        handle_requests_in(dir.path(), 0, &mut mounts, &formats);
        assert!(!whole.exists(), "the whole request was acted on and taken");
        assert!(
            !dir.path().join("rescan").exists() && !dir.path().join("format-sdb").exists(),
            "the directories are gone"
        );
        assert!(
            std::fs::symlink_metadata(dir.path().join("umount-azlin-data1")).is_err(),
            "the link is gone"
        );
        assert_eq!(
            std::fs::read(outside.path().join("precious")).unwrap(),
            b"keep",
            "and nothing it pointed at was touched"
        );
        assert!(!requests_waiting_in(dir.path()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// K5 (init/disks.rs is_mounted): a mount table that does not read was "not mounted", so
    /// the shutdown left the metadata SSD mounted under a power-off. It is unknown now, which
    /// the callers mount and unmount on.
    #[test]
    fn k5_a_mount_table_that_does_not_read_is_unknown_not_unmounted() {
        let table = "/dev/sdb1 /data/azlin-meta xfs rw,noatime 0 0\n".to_string();
        assert_eq!(
            mounted_in(Ok(table.clone()), "/data/azlin-meta", None),
            Some(true)
        );
        assert_eq!(
            mounted_in(Ok(table), "/data/azlin-data1", None),
            Some(false)
        );
        let failed = std::io::Error::other("injected: /proc is gone");
        assert_eq!(
            mounted_in(Err(failed), "/data/azlin-meta", None),
            None,
            "K5: an unread mount table read as not mounted"
        );
    }
}
