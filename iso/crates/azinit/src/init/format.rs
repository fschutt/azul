//! Blank disks and their formatting. A disk hot-swapped into a free bay arrives without a file
//! system. init lists the blank ones for s3d ([`publish_blank`]): whole disks that read all zero
//! at both ends ([`parse::disk_is_blank`]), so nothing with a partition table, a file system or
//! leftover data ever counts. s3d's burn-in asks init to format one after the operator confirmed
//! it by name
//! (`format-<disk>` in the request directory, holding the data label it is to get): init checks
//! the disk is still blank, runs the image's `mkfs.xfs` on it as a child the main loop reaps, and
//! mounts it like any data disk. The outcome is a file s3d waits for
//! ([`format_answer_path`](crate::s3d::health::format_answer_path)).
//!
//! mkfs runs in the background, so the main loop goes on reaping and answering; one that runs
//! past [`FORMAT_LIMIT`] is killed and reported failed.

use std::path::Path;
use std::time::{Duration, Instant};

use azlin_proto::node_toml::labels::{DataLabel, DiskName};

use super::parse;
use crate::s3d::health::{format_answer_path, BlankList, FormatAnswer, BLANK_FILE, HEALTH_DIR};
use crate::{initlog, initwarn};

/// The image's mkfs.xfs (static, in the initramfs).
pub const MKFS: &str = "/sbin/mkfs.xfs";
/// The longest one mkfs may run: a 24 TB disk formats in seconds without the discard (`-K`).
const FORMAT_LIMIT: Duration = Duration::from_secs(600);
/// How long reading one disk's head may take before the disk counts as not blank.
const HEAD_LIMIT: Duration = Duration::from_secs(10);
/// Formats running at once: the disks of one hot-swap, at most.
const MAX_RUNNING: usize = 4;

/// The first and the last [`parse::BLANK_HEAD`] bytes of the whole disk `dev`: the tail is read
/// only when the head is zero (a disk with data at its start is not blank, and says so without
/// the second read). None when either end does not read, or the disk is too small to have two.
fn blank_ends(dev: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(format!("/dev/{dev}")).ok()?;
    let mut head = vec![0u8; parse::BLANK_HEAD];
    f.read_exact(&mut head).ok()?;
    if !parse::is_blank(&head) {
        return Some((head, Vec::new()));
    }
    let size = f.seek(SeekFrom::End(0)).ok()?;
    let end = i64::try_from(parse::BLANK_HEAD).ok()?;
    if size < u64::try_from(end).ok()?.saturating_mul(2) {
        return None;
    }
    f.seek(SeekFrom::End(-end)).ok()?;
    let mut tail = vec![0u8; parse::BLANK_HEAD];
    f.read_exact(&mut tail).ok()?;
    Some((head, tail))
}

/// Whether the whole disk `dev` reads blank now: both its ends read within [`HEAD_LIMIT`], all
/// zero ([`parse::disk_is_blank`]).
fn reads_blank(dev: &str) -> bool {
    let d = dev.to_string();
    let ends = super::sys::run_bounded(
        &super::disks::device_key(dev),
        "blank",
        HEAD_LIMIT,
        move || blank_ends(&d),
    );
    matches!(ends, super::sys::Bounded::Done(Some((h, t))) if parse::disk_is_blank(&h, &t))
}

/// The arguments of mkfs.xfs for `disk` as `label`: quiet, no discard (`-K`: a 24 TB disk formats in
/// seconds), the label, checksummed metadata and the free-inode btree, then the whole disk. There is
/// no `-f`, and that is the point: with libblkid linked (`image/mkxfs.sh`) mkfs.xfs itself refuses a
/// disk that already carries a signature, whatever init believed it read (REVIEW28 B7-TS2).
pub fn mkfs_args(disk: &str, label: &str) -> Vec<String> {
    ["-q", "-K", "-L", label, "-m", "crc=1,finobt=1"]
        .iter()
        .map(|a| a.to_string())
        .chain(std::iter::once(format!("/dev/{disk}")))
        .collect()
}

/// The whole disks that read blank. A disk in use (mounted, partitioned, a file system) has a
/// signature at its start, so its head is never all zero.
pub fn blank_disks() -> Vec<String> {
    super::disks::block_devices()
        .into_iter()
        .filter(|d| parse::whole_disk_name(d))
        .filter(|d| reads_blank(d))
        .collect()
}

/// Writes [`BLANK_FILE`] for s3d: what [`blank_disks`] finds now, answering the rescan request
/// `rescan` held (empty when no rescan asked for it).
pub fn publish_blank(rescan: &str) {
    let list = BlankList {
        at: crate::util::now(),
        disks: blank_disks(),
        rescan: rescan.to_string(),
    };
    let path = Path::new(HEALTH_DIR).join(BLANK_FILE);
    let res = std::fs::create_dir_all(HEALTH_DIR)
        .and_then(|_| serde_json::to_vec(&list).map_err(std::io::Error::other))
        .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b));
    if let Err(e) = res {
        initwarn!("{}: {e}", path.display());
    }
}

fn answer(disk: &str, label: &str, error: Option<String>) {
    let a = FormatAnswer {
        disk: disk.to_string(),
        label: label.to_string(),
        ok: error.is_none(),
        error,
        at: crate::util::now(),
    };
    let path = format_answer_path(disk);
    let res = serde_json::to_vec(&a)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b));
    if let Err(e) = res {
        initwarn!("{}: {e}", path.display());
    }
}

/// What a format request reads and starts: the system's ([`System`]), a fake in the tests.
trait Host {
    /// The data labels the disks carry now.
    fn data_labels(&self) -> Vec<String>;
    /// The whole disks that read blank now.
    fn blank_disks(&self) -> Vec<String>;
    /// Starts mkfs of `disk` as `label`: its pid.
    fn mkfs(&self, disk: &str, label: &str) -> std::io::Result<i32>;
    /// The answer s3d waits for (`error` none: formatted).
    fn answer(&self, disk: &str, label: &str, error: Option<String>);
}

/// This node: its disks, its mkfs, its answer files.
struct System;

impl Host for System {
    fn data_labels(&self) -> Vec<String> {
        super::disks::probe_data_labels()
    }

    fn blank_disks(&self) -> Vec<String> {
        blank_disks()
    }

    fn mkfs(&self, disk: &str, label: &str) -> std::io::Result<i32> {
        let c = std::process::Command::new(MKFS)
            .args(mkfs_args(disk, label))
            .stdin(std::process::Stdio::null())
            .spawn()?;
        // the main loop's reaper takes the exit; the handle is not waited on
        Ok(i32::try_from(c.id()).unwrap_or(-1))
    }

    fn answer(&self, disk: &str, label: &str, error: Option<String>) {
        answer(disk, label, error);
    }
}

/// One mkfs running.
pub struct Running {
    /// The child's pid: the main loop's reaper reports its exit by it.
    pid: i32,
    disk: String,
    label: String,
    started: Instant,
}

/// The formats init runs: a handle the main loop and the disk worker share (the running list is
/// locked for an instant at a time, never across a disk call).
#[derive(Clone, Default)]
pub struct Formats {
    running: std::sync::Arc<std::sync::Mutex<Vec<Running>>>,
}

impl Formats {
    fn running(&self) -> std::sync::MutexGuard<'_, Vec<Running>> {
        self.running.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Acts on s3d's request to format `disk` as `label` (an [`InitRequest::Format`], parsed by the
    /// request loop). A request init refuses gets its answer at once. Runs on the disk worker.
    pub fn request(&self, disk: &DiskName, label: &DataLabel) {
        self.request_on(&System, disk, label);
    }

    /// [`Formats::request`] on `host`.
    fn request_on(&self, host: &dyn Host, disk: &DiskName, label: &DataLabel) {
        let (disk, label) = (disk.as_str().to_string(), label.as_str().to_string());
        let refuse = |why: String| {
            initwarn!("format of /dev/{disk} as {label} refused: {why}");
            host.answer(&disk, &label, Some(why));
        };
        {
            let running = self.running();
            if running.iter().any(|r| r.disk == disk) {
                refuse("a format of this disk runs already".into());
                return;
            }
            // s3d picks the next label from the disks it has open: two quick formats both got the
            // same one, and the second ran while the first's label was not on a disk yet
            // (TESTREVIEW27 format.rs:104)
            if running.iter().any(|r| r.label == label) {
                refuse(format!("another disk is being formatted as {label}"));
                return;
            }
            if running.len() >= MAX_RUNNING {
                refuse(format!("{MAX_RUNNING} formats run already"));
                return;
            }
        }
        if host.data_labels().contains(&label) {
            refuse(format!("another disk is labelled {label}"));
            return;
        }
        // blank right now, not only when the list was made: nothing written since is formatted
        if !host.blank_disks().contains(&disk) {
            refuse(
                "it is not blank (a partition table, a file system or data at its start)".into(),
            );
            return;
        }
        match host.mkfs(&disk, &label) {
            Ok(pid) => {
                initlog!("formatting /dev/{disk} as {label} (mkfs.xfs pid {pid})");
                self.running().push(Running {
                    pid,
                    disk,
                    label,
                    started: Instant::now(),
                });
            }
            Err(e) => refuse(format!("{MKFS}: {e}")),
        }
    }

    /// A child exited: the format it was, if it was one (the main loop's reaper calls this; it only
    /// takes the format off the list). What follows is [`Formats::finish`], on the worker.
    pub fn exited(&self, pid: i32) -> Option<Running> {
        let mut running = self.running();
        let i = running.iter().position(|r| r.pid == pid)?;
        Some(running.remove(i))
    }

    /// The format `r` ended (`success`: mkfs exited 0): mounts the disk (`uid` owns the mount) and
    /// answers s3d. Returns the new mount points. Runs on the disk worker.
    pub fn finish(r: Running, success: bool, uid: u32) -> Vec<String> {
        if !success {
            initwarn!("mkfs.xfs of /dev/{} as {} failed", r.disk, r.label);
            answer(
                &r.disk,
                &r.label,
                Some("mkfs.xfs failed (the console has its output)".into()),
            );
            return Vec::new();
        }
        let mounts = super::disks::mount_data(uid);
        let target = format!("{}/{}", super::disks::DATA_ROOT, r.label);
        if mounts.contains(&target) {
            initlog!("/dev/{} formatted as {} and mounted", r.disk, r.label);
            answer(&r.disk, &r.label, None);
        } else {
            answer(
                &r.disk,
                &r.label,
                Some(format!("formatted, but {target} did not mount")),
            );
        }
        publish_blank("");
        mounts
    }

    /// Kills the formats that ran past [`FORMAT_LIMIT`]; their exit reports them failed.
    pub fn tick(&self) {
        for r in self.running().iter() {
            if r.started.elapsed() > FORMAT_LIMIT {
                initwarn!(
                    "mkfs.xfs of /dev/{} ran past {} s: killed",
                    r.disk,
                    FORMAT_LIMIT.as_secs()
                );
                if let Err(e) = super::sys::kill(r.pid, rustix::process::Signal::KILL) {
                    initwarn!("kill {}: {e}", r.pid);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A node of the test: its labels and blank disks, and what was started and answered.
    #[derive(Default)]
    struct Fake {
        labels: Vec<String>,
        blank: Vec<String>,
        started: RefCell<Vec<(String, String)>>,
        answers: RefCell<Vec<(String, String, Option<String>)>>,
    }

    impl Host for Fake {
        fn data_labels(&self) -> Vec<String> {
            self.labels.clone()
        }

        fn blank_disks(&self) -> Vec<String> {
            self.blank.clone()
        }

        fn mkfs(&self, disk: &str, label: &str) -> std::io::Result<i32> {
            let mut s = self.started.borrow_mut();
            s.push((disk.into(), label.into()));
            Ok(1000 + s.len() as i32)
        }

        fn answer(&self, disk: &str, label: &str, error: Option<String>) {
            self.answers
                .borrow_mut()
                .push((disk.into(), label.into(), error));
        }
    }

    impl Fake {
        /// The refusal the last answer gave, if the last answer was one.
        fn refused(&self) -> Option<String> {
            self.answers.borrow().last().and_then(|a| a.2.clone())
        }
    }

    fn blank(disks: &[&str]) -> Fake {
        Fake {
            blank: disks.iter().map(|d| d.to_string()).collect(),
            labels: vec!["azlin-data0".into()],
            ..Fake::default()
        }
    }

    /// Asks `f` to format `disk` as `label` on `host`, as the request loop does after it parsed
    /// the request file (`InitRequest::Format`).
    fn ask(f: &Formats, host: &Fake, disk: &str, label: &str) {
        let disk = DiskName::parse(disk).expect("a whole disk's name");
        let label = DataLabel::parse(label).expect("a data label");
        f.request_on(host, &disk, &label);
    }

    /// TESTREVIEW27 (format.rs:104): the only code that runs mkfs refuses, each with its answer
    /// and without starting mkfs: a disk that is not blank now, a label another disk carries, a
    /// disk that is formatting already, more than MAX_RUNNING at once - and a label a running
    /// format is giving another disk (two quick formats both got azlin-data1 from s3d), which it
    /// did not refuse before. (A name that is no whole disk's and a label that is no data label's
    /// never get here: `InitRequest::parse` refuses them, see the contract tests.)
    #[test]
    fn each_format_refusal_answers_and_starts_no_mkfs() {
        let host = blank(&["sdb", "sdc", "sdd", "sde", "sdf", "sdg"]);
        let f = Formats::default();
        // a disk that is not blank now
        ask(&f, &host, "sda", "azlin-data1");
        assert!(host.refused().unwrap_or_default().contains("not blank"));
        // a label another disk carries
        ask(&f, &host, "sdb", "azlin-data0");
        assert!(host
            .refused()
            .unwrap_or_default()
            .contains("labelled azlin-data0"));
        assert!(host.started.borrow().is_empty(), "mkfs ran on a refusal");
        // the first format starts and answers nothing yet
        let answered = host.answers.borrow().len();
        ask(&f, &host, "sdb", "azlin-data1");
        assert_eq!(
            *host.started.borrow(),
            vec![("sdb".to_string(), "azlin-data1".to_string())]
        );
        assert_eq!(
            host.answers.borrow().len(),
            answered,
            "no answer while it runs"
        );
        // the same disk again
        ask(&f, &host, "sdb", "azlin-data2");
        assert!(host.refused().unwrap_or_default().contains("runs already"));
        // another disk under the label being given: refused (the bug)
        ask(&f, &host, "sdc", "azlin-data1");
        let why = host.refused().unwrap_or_default();
        assert!(why.contains("being formatted as azlin-data1"), "{why}");
        assert_eq!(
            host.started.borrow().len(),
            1,
            "a second mkfs under one label"
        );
        // up to MAX_RUNNING at once
        for (disk, label) in [
            ("sdc", "azlin-data2"),
            ("sdd", "azlin-data3"),
            ("sde", "azlin-data4"),
        ] {
            ask(&f, &host, disk, label);
        }
        assert_eq!(host.started.borrow().len(), MAX_RUNNING);
        ask(&f, &host, "sdf", "azlin-data5");
        assert!(host
            .refused()
            .unwrap_or_default()
            .contains("formats run already"));
        assert_eq!(host.started.borrow().len(), MAX_RUNNING);
        // one ends (it failed): its label and its slot are free again
        let pid = f.running()[0].pid;
        f.running().retain(|r| r.pid != pid);
        ask(&f, &host, "sdf", "azlin-data1");
        assert_eq!(host.started.borrow().len(), MAX_RUNNING + 1);
    }
}
