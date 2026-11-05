//! Blank disks and their formatting. A disk hot-swapped into a free bay arrives without a file
//! system. init lists the blank ones for s3d ([`publish_blank`]): whole disks whose head is all
//! zero ([`parse::is_blank`]), so nothing with a partition table, a file system or leftover data
//! ever counts. s3d's burn-in asks init to format one after the operator confirmed it by name
//! (`format-<disk>` in the request directory, holding the data label it is to get): init checks
//! the disk is still blank, runs the image's `mkfs.xfs` on it as a child the main loop reaps, and
//! mounts it like any data disk. The outcome is a file s3d waits for
//! ([`format_answer_path`](crate::s3d::health::format_answer_path)).
//!
//! mkfs runs in the background, so the main loop goes on reaping and answering; one that runs
//! past [`FORMAT_LIMIT`] is killed and reported failed.

use std::path::Path;
use std::time::{Duration, Instant};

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

/// Whether the whole disk `dev` reads blank now: its head read within [`HEAD_LIMIT`], all zero.
fn reads_blank(dev: &str) -> bool {
    let d = dev.to_string();
    let head = super::sys::run_bounded(
        &super::disks::device_key(dev),
        "blank",
        HEAD_LIMIT,
        move || {
            use std::io::Read;
            let mut f = std::fs::File::open(format!("/dev/{d}")).ok()?;
            let mut buf = vec![0u8; parse::BLANK_HEAD];
            f.read_exact(&mut buf).ok()?;
            Some(buf)
        },
    );
    matches!(head, super::sys::Bounded::Done(Some(h)) if parse::is_blank(&h))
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
            .args(["-q", "-K", "-L", label, "-m", "crc=1,finobt=1"])
            .arg(format!("/dev/{disk}"))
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
struct Running {
    /// The child's pid: the main loop's reaper reports its exit by it.
    pid: i32,
    disk: String,
    label: String,
    started: Instant,
}

/// The formats init runs.
#[derive(Default)]
pub struct Formats {
    running: Vec<Running>,
}

impl Formats {
    /// Acts on s3d's request file `name` holding `content`; false when it is no format request.
    /// A request init refuses gets its answer at once.
    pub fn request(&mut self, name: &str, content: &str) -> bool {
        self.request_on(&System, name, content)
    }

    /// [`Formats::request`] on `host`.
    fn request_on(&mut self, host: &dyn Host, name: &str, content: &str) -> bool {
        if !name.starts_with("format-") {
            return false;
        }
        let Some((disk, label)) = parse::format_request(name, content) else {
            initwarn!("refused s3d's request {name:?}: not a whole disk and a data label");
            return true;
        };
        let refuse = |why: String| {
            initwarn!("format of /dev/{disk} as {label} refused: {why}");
            host.answer(&disk, &label, Some(why));
        };
        if self.running.iter().any(|r| r.disk == disk) {
            refuse("a format of this disk runs already".into());
            return true;
        }
        // s3d picks the next label from the disks it has open: two quick formats both got the
        // same one, and the second ran while the first's label was not on a disk yet
        // (TESTREVIEW27 format.rs:104)
        if self.running.iter().any(|r| r.label == label) {
            refuse(format!("another disk is being formatted as {label}"));
            return true;
        }
        if self.running.len() >= MAX_RUNNING {
            refuse(format!("{MAX_RUNNING} formats run already"));
            return true;
        }
        if host.data_labels().contains(&label) {
            refuse(format!("another disk is labelled {label}"));
            return true;
        }
        // blank right now, not only when the list was made: nothing written since is formatted
        if !host.blank_disks().contains(&disk) {
            refuse(
                "it is not blank (a partition table, a file system or data at its start)".into(),
            );
            return true;
        }
        match host.mkfs(&disk, &label) {
            Ok(pid) => {
                initlog!("formatting /dev/{disk} as {label} (mkfs.xfs pid {pid})");
                self.running.push(Running {
                    pid,
                    disk,
                    label,
                    started: Instant::now(),
                });
            }
            Err(e) => refuse(format!("{MKFS}: {e}")),
        }
        true
    }

    /// A child exited: when it was one of the formats, mounts the disk (`uid` owns the mount) and
    /// answers. Returns the new mount points.
    pub fn on_child_exit(&mut self, pid: i32, success: bool, uid: u32) -> Vec<String> {
        let Some(i) = self.running.iter().position(|r| r.pid == pid) else {
            return Vec::new();
        };
        let r = self.running.remove(i);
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
    pub fn tick(&mut self) {
        for r in &self.running {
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

    /// TESTREVIEW27 (format.rs:104): the only code that runs mkfs refuses, each with its answer
    /// and without starting mkfs: a disk that is not blank now, a label another disk carries, a
    /// disk that is formatting already, more than MAX_RUNNING at once - and a label a running
    /// format is giving another disk (two quick formats both got azlin-data1 from s3d), which it
    /// did not refuse before.
    #[test]
    fn each_format_refusal_answers_and_starts_no_mkfs() {
        let host = blank(&["sdb", "sdc", "sdd", "sde", "sdf", "sdg"]);
        let mut f = Formats::default();
        // not a format request, or not a whole disk and a data label: no answer either way
        assert!(!f.request_on(&host, "rescan", ""));
        assert!(f.request_on(&host, "format-sdb1", "azlin-data1"));
        assert!(host.answers.borrow().is_empty() && host.started.borrow().is_empty());
        // a disk that is not blank now
        assert!(f.request_on(&host, "format-sda", "azlin-data1"));
        assert!(host.refused().unwrap_or_default().contains("not blank"));
        // a label another disk carries
        assert!(f.request_on(&host, "format-sdb", "azlin-data0"));
        assert!(host
            .refused()
            .unwrap_or_default()
            .contains("labelled azlin-data0"));
        assert!(host.started.borrow().is_empty(), "mkfs ran on a refusal");
        // the first format starts and answers nothing yet
        let answered = host.answers.borrow().len();
        assert!(f.request_on(&host, "format-sdb", "azlin-data1"));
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
        assert!(f.request_on(&host, "format-sdb", "azlin-data2"));
        assert!(host.refused().unwrap_or_default().contains("runs already"));
        // another disk under the label being given: refused (the bug)
        assert!(f.request_on(&host, "format-sdc", "azlin-data1"));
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
            assert!(f.request_on(&host, &format!("format-{disk}"), label));
        }
        assert_eq!(host.started.borrow().len(), MAX_RUNNING);
        assert!(f.request_on(&host, "format-sdf", "azlin-data5"));
        assert!(host
            .refused()
            .unwrap_or_default()
            .contains("formats run already"));
        assert_eq!(host.started.borrow().len(), MAX_RUNNING);
        // one ends (it failed): its label and its slot are free again
        let pid = f.running[0].pid;
        f.running.retain(|r| r.pid != pid);
        assert!(f.request_on(&host, "format-sdf", "azlin-data1"));
        assert_eq!(host.started.borrow().len(), MAX_RUNNING + 1);
    }
}
