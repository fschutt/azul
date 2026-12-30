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

use super::census::Census;
use super::parse;
use crate::s3d::health::{format_answer_path_in, BlankList, FormatAnswer, BLANK_FILE, HEALTH_DIR};
use crate::{initlog, initwarn};

/// The image's mkfs.xfs (static, in the initramfs).
pub const MKFS: &str = "/sbin/mkfs.xfs";
/// The longest one mkfs may run: a 24 TB disk formats in seconds without the discard (`-K`).
const FORMAT_LIMIT: Duration = Duration::from_secs(600);
/// Formats running at once: the disks of one hot-swap, at most.
const MAX_RUNNING: usize = 4;

/// The first and the last [`parse::BLANK_HEAD`] bytes of the whole disk `dev`: the tail is read
/// only when the head is zero (a disk with data at its start is not blank, and says so without
/// the second read). None when either end does not read, or the disk is too small to have two.
fn blank_ends(dev: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    blank_ends_in(Path::new(&format!("/dev/{dev}")))
}

/// [`blank_ends`] of the device or file at `path`.
fn blank_ends_in(path: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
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

/// Whether both ends of the whole disk `dev` read all zero ([`parse::disk_is_blank`]); none when an
/// end does not read. The census calls it for a disk whose first sector is zero already.
pub(super) fn ends_are_blank(dev: &str) -> Option<bool> {
    let (head, tail) = blank_ends(dev)?;
    Some(parse::disk_is_blank(&head, &tail))
}

/// [`ends_are_blank`] of the device or file at `path` (the pair test of `mkfs`, which formats a file).
#[cfg(test)]
pub(crate) fn ends_are_blank_in(path: &Path) -> Option<bool> {
    let (head, tail) = blank_ends_in(path)?;
    Some(parse::disk_is_blank(&head, &tail))
}

/// The arguments of mkfs.xfs for `disk` as `label`: quiet, no discard (`-K`: a 24 TB disk formats in
/// seconds), the label, checksummed metadata and the free-inode btree, then the whole disk. There is
/// no `-f`, and that is the point: with libblkid linked (`image/mkxfs.sh`) mkfs.xfs itself refuses a
/// disk that already carries a signature, whatever init believed it read (REVIEW28 B7-TS2).
pub fn mkfs_args(disk: &str, label: &str) -> Vec<String> {
    mkfs_args_in(Path::new("/dev"), disk, label)
}

/// [`mkfs_args`] for a disk in the directory `dev` (`/dev`; a test's own).
pub fn mkfs_args_in(dev: &Path, disk: &str, label: &str) -> Vec<String> {
    ["-q", "-K", "-L", label, "-m", "crc=1,finobt=1"]
        .iter()
        .map(|a| a.to_string())
        .chain(std::iter::once(dev.join(disk).display().to_string()))
        .collect()
}

/// Writes [`BLANK_FILE`] for s3d: the whole disks `census` found blank, answering the rescan
/// request `rescan` held (empty when no rescan asked for it). A write that fails is said.
pub fn publish_blank_from(census: &Census, rescan: &str) {
    if let Err(e) = try_publish_blank_from(census, rescan) {
        initwarn!("{e}");
    }
}

/// [`publish_blank_from`] that says how it ended: the reconciler that keeps the list tries again
/// when it failed.
pub fn try_publish_blank_from(census: &Census, rescan: &str) -> Result<(), String> {
    publish_blank_into(Path::new(HEALTH_DIR), census, rescan)
}

/// [`publish_blank_from`] into the readings directory `dir`.
pub(crate) fn publish_blank_into(dir: &Path, census: &Census, rescan: &str) -> Result<(), String> {
    let list = BlankList {
        at: crate::util::now(),
        disks: census.blank_disks(),
        rescan: rescan.to_string(),
    };
    let path = dir.join(BLANK_FILE);
    std::fs::create_dir_all(dir)
        .and_then(|_| serde_json::to_vec(&list).map_err(std::io::Error::other))
        .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// [`publish_blank_from`] a look at the devices now.
pub fn publish_blank(rescan: &str) {
    publish_blank_from(&Census::take(), rescan);
}

fn answer(disk: &str, label: &str, error: Option<String>) {
    answer_in(Path::new(HEALTH_DIR), disk, label, error);
}

/// [`answer`] into the readings directory `dir`.
pub(crate) fn answer_in(dir: &Path, disk: &str, label: &str, error: Option<String>) {
    let a = FormatAnswer {
        disk: disk.to_string(),
        label: label.to_string(),
        ok: error.is_none(),
        error,
        at: crate::util::now(),
    };
    let path = format_answer_path_in(dir, disk);
    let res = serde_json::to_vec(&a)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b));
    if let Err(e) = res {
        initwarn!("{}: {e}", path.display());
    }
}

/// What a format request reads and starts: the system's ([`System`]), a fake in the tests.
pub(crate) trait Host {
    /// One look at the node's devices: the data labels the disks carry (mounted or not) and the
    /// whole disks that read blank now.
    fn look(&self) -> (Vec<String>, Vec<String>);
    /// Starts mkfs of `disk` as `label`: its pid.
    fn mkfs(&self, disk: &str, label: &str) -> std::io::Result<i32>;
    /// The answer s3d waits for (`error` none: formatted).
    fn answer(&self, disk: &str, label: &str, error: Option<String>);
}

/// What the end of a format touches: the system's ([`System`]), a fake in the tests.
pub(crate) trait Ending {
    /// One look at the node's devices, after mkfs ended.
    fn census(&self) -> Census;
    /// Mounts the data disks `census` found that are not mounted yet (`uid` owns the mounts): the
    /// new mount points.
    fn mount(&self, census: &Census, uid: u32) -> Vec<String>;
    /// Tells s3d what `census` found: the labels the node holds and the blank disks.
    fn publish(&self, census: &Census);
    /// The answer s3d waits for (`error` none: formatted).
    fn answer(&self, disk: &str, label: &str, error: Option<String>);
}

/// This node: its disks, its mkfs, its answer files.
pub(crate) struct System {
    /// The program that makes the file system: [`MKFS`], or a program of the test's own that records
    /// its arguments.
    mkfs: std::path::PathBuf,
    /// The directory the disks are in: `/dev`.
    dev: std::path::PathBuf,
}

impl System {
    fn real() -> System {
        System::at(
            std::path::PathBuf::from(MKFS),
            std::path::PathBuf::from("/dev"),
        )
    }

    /// The system with `mkfs` as its program and the disks in the directory `dev`.
    pub(crate) fn at(mkfs: std::path::PathBuf, dev: std::path::PathBuf) -> System {
        System { mkfs, dev }
    }
}

/// What a format request checks, from one look at the devices: the data labels the node holds - those
/// read now and those of the disks that did not answer, which hold theirs still (X-DELTA-NODE-INIT-13)
/// - and the whole disks that read blank.
fn look_of(census: &Census) -> (Vec<String>, Vec<String>) {
    (census.held_labels(), census.blank_disks())
}

impl Host for System {
    fn look(&self) -> (Vec<String>, Vec<String>) {
        look_of(&Census::take())
    }

    fn mkfs(&self, disk: &str, label: &str) -> std::io::Result<i32> {
        let c = std::process::Command::new(&self.mkfs)
            .args(mkfs_args_in(&self.dev, disk, label))
            .stdin(std::process::Stdio::null())
            .spawn()?;
        // the main loop's reaper takes the exit; the handle is not waited on
        Ok(i32::try_from(c.id()).unwrap_or(-1))
    }

    fn answer(&self, disk: &str, label: &str, error: Option<String>) {
        answer(disk, label, error);
    }
}

impl Ending for System {
    fn census(&self) -> Census {
        Census::take()
    }

    fn mount(&self, census: &Census, uid: u32) -> Vec<String> {
        super::disks::mount_data_from(census, uid, &[])
    }

    fn publish(&self, census: &Census) {
        super::disks::publish_labels(census);
        publish_blank_from(census, "");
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
    /// It ran past [`FORMAT_LIMIT`] and was sent SIGKILL: once, not at every pass (a pid is only
    /// signalled while its exit has not been reported, and never again after it).
    killed: bool,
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
        self.request_on(&System::real(), disk, label);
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
        // one look at the devices, now: nothing written since the list was made is formatted
        let (labelled, blank) = host.look();
        if labelled.contains(&label) {
            refuse(format!("another disk is labelled {label}"));
            return;
        }
        if !blank.contains(&disk) {
            refuse(
                "it is not blank (a partition table, a file system or data at its start)".into(),
            );
            return;
        }
        // The child is registered under the SAME hold of the list that spawns it. The main loop's
        // reaper looks the pid up here ([`Formats::exited`]); a child that exited between the spawn
        // and a later push was reaped and found on no list, its exit was dropped, and the entry was
        // pushed afterwards and never left: that disk answered "a format of this disk runs already"
        // for the rest of the boot, s3d waited its 900 s for an answer, and after 600 s the tick
        // killed the pid at every pass - a pid the kernel reuses (X-DELTA-NODE-INIT-12). The reaper
        // waits for the lock for as long as a spawn takes. (Requests come one at a time from the disk
        // worker, so the limits checked above still hold.)
        let mut running = self.running();
        match host.mkfs(&disk, &label) {
            Ok(pid) => {
                running.push(Running {
                    pid,
                    disk: disk.clone(),
                    label: label.clone(),
                    started: Instant::now(),
                    killed: false,
                });
                drop(running);
                initlog!("formatting /dev/{disk} as {label} (mkfs.xfs pid {pid})");
            }
            Err(e) => {
                drop(running);
                refuse(format!("{MKFS}: {e}"));
            }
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
        Formats::finish_on(&System::real(), r, success, uid)
    }

    /// [`Formats::finish`] on `host`. One look at the devices serves the mount, the labels and the
    /// blank list, and it is taken whichever way mkfs ended: a mkfs that failed or was killed after it
    /// wrote the label leaves a disk with a superblock and no file system, and s3d - which gets no
    /// rescan on a failed answer - kept proposing the same label for a disk that was no longer blank,
    /// and init kept refusing it, until `azctl disk rescan` (X-DELTA-NODE-INIT-13). What the look
    /// found is published BEFORE a failure is answered, so s3d reads the labels with the answer.
    fn finish_on(host: &dyn Ending, r: Running, success: bool, uid: u32) -> Vec<String> {
        let census = host.census();
        if !success {
            initwarn!("mkfs.xfs of /dev/{} as {} failed", r.disk, r.label);
            host.publish(&census);
            host.answer(
                &r.disk,
                &r.label,
                Some("mkfs.xfs failed (the console has its output)".into()),
            );
            return Vec::new();
        }
        let mounts = host.mount(&census, uid);
        let target = format!("{}/{}", super::disks::DATA_ROOT, r.label);
        if mounts.contains(&target) {
            initlog!("/dev/{} formatted as {} and mounted", r.disk, r.label);
            host.answer(&r.disk, &r.label, None);
        } else {
            host.answer(
                &r.disk,
                &r.label,
                Some(format!("formatted, but {target} did not mount")),
            );
        }
        host.publish(&census);
        mounts
    }

    /// Kills the formats that ran past [`FORMAT_LIMIT`]; their exit reports them failed. Each is
    /// killed once, and only a pid that is on the list: one this module spawned and whose exit has
    /// not been reported (a pid it did not register is never signalled).
    pub fn tick(&self) {
        self.tick_as_of(Instant::now());
    }

    /// [`Formats::tick`] as of the moment `now`: how many pids it signalled (a count, not a time;
    /// the name says no unit, as the wider units gate reads names).
    fn tick_as_of(&self, now: Instant) -> usize {
        let mut signalled = 0;
        for r in self.running().iter_mut() {
            if now.saturating_duration_since(r.started) > FORMAT_LIMIT && !r.killed {
                r.killed = true;
                signalled += 1;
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
        signalled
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
        fn look(&self) -> (Vec<String>, Vec<String>) {
            (self.labels.clone(), self.blank.clone())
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

    /// REVIEW28 B7-TS2: the format tests ran a `Fake` host, so the arguments of the real mkfs.xfs
    /// were proven by nothing - and what keeps a disk with a signature from being formatted is
    /// that there is NO `-f`: with libblkid linked (`image/mkxfs.sh`) mkfs.xfs itself refuses it.
    /// Through the host init really uses (`System::mkfs`, with a program of the test's own in
    /// place of `/sbin/mkfs.xfs`, run for real), the arguments are those of `mkfs_args` exactly,
    /// the disk last as `/dev/<name>`, the label after `-L`, and none of them a force flag.
    #[test]
    fn b7_ts2_the_mkfs_init_runs_gets_the_arguments_of_mkfs_args_and_no_force_flag() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let program = dir.path().join("mkfs.xfs");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host = System::at(program, "/dev".into());
        let pid = host.mkfs("sdm", "azlin-data5").unwrap();
        // the child is ours: wait for it here, as the main loop's reaper does
        let status = rustix::process::waitpid(
            rustix::process::Pid::from_raw(pid),
            rustix::process::WaitOptions::empty(),
        )
        .unwrap()
        .expect("the program ended")
        .1;
        assert_eq!(status.exit_status(), Some(0));
        let got: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(got, mkfs_args("sdm", "azlin-data5"));
        assert_eq!(
            got,
            [
                "-q",
                "-K",
                "-L",
                "azlin-data5",
                "-m",
                "crc=1,finobt=1",
                "/dev/sdm"
            ]
        );
        assert!(
            !got.iter().any(|a| a == "-f" || a == "--force"),
            "a force flag formats a disk that carries a signature: {got:?}"
        );
        // the label and the disk are the request's, nothing else is spliced in
        assert_eq!(got.iter().filter(|a| a.starts_with("/dev/")).count(), 1);
    }

    /// A node whose mkfs is reaped at once: the main loop's reaper reports the pid the moment the
    /// child is spawned, from another thread, while `request_on` has not registered it yet.
    struct Racing {
        formats: Formats,
        reaper: RefCell<Option<std::thread::JoinHandle<Option<Running>>>>,
        answers: RefCell<Vec<Option<String>>>,
    }

    impl Host for Racing {
        fn look(&self) -> (Vec<String>, Vec<String>) {
            (vec!["azlin-data0".into()], vec!["sdb".into()])
        }

        fn mkfs(&self, _disk: &str, _label: &str) -> std::io::Result<i32> {
            let formats = self.formats.clone();
            // the reaper: the child exited and `sys::reap()` returned its pid
            *self.reaper.borrow_mut() = Some(std::thread::spawn(move || formats.exited(4242)));
            // long enough for the reaper to ask before this returns
            std::thread::sleep(Duration::from_millis(100));
            Ok(4242)
        }

        fn answer(&self, _disk: &str, _label: &str, error: Option<String>) {
            self.answers.borrow_mut().push(error);
        }
    }

    /// X-DELTA-NODE-INIT-12: since 3525cf8b the request runs on the disk worker, and the spawn, the
    /// log line and the push to the running list were three steps with the main loop's reaper able to
    /// run between them. mkfs that exits within milliseconds (a refusal at open: the device busy, a
    /// signature found without `-f`) was reaped, found on no list and forgotten; the entry pushed
    /// afterwards stayed for the boot, blocked its disk, and was killed at every pass after 600 s - a
    /// pid the kernel reuses. The reaper's lookup now waits for the push: it finds the format.
    #[test]
    fn x_delta_node_init_12_a_format_reaped_before_it_is_registered_is_still_found() {
        let formats = Formats::default();
        let host = Racing {
            formats: formats.clone(),
            reaper: RefCell::new(None),
            answers: RefCell::new(Vec::new()),
        };
        let disk = DiskName::parse("sdb").expect("a whole disk's name");
        let label = DataLabel::parse("azlin-data1").expect("a data label");
        formats.request_on(&host, &disk, &label);
        let reaper = host.reaper.borrow_mut().take().expect("mkfs ran");
        let found = reaper.join().expect("the reaper ended");
        let found = found.expect("the reaper found the format it reaped");
        assert_eq!((found.disk.as_str(), found.pid), ("sdb", 4242));
        assert!(
            formats.running().is_empty(),
            "nothing stale is left to block the disk or to be killed"
        );
        assert!(host.answers.borrow().is_empty(), "no refusal");
        // the disk can be formatted again at once
        let again = Racing {
            formats: formats.clone(),
            reaper: RefCell::new(None),
            answers: RefCell::new(Vec::new()),
        };
        formats.request_on(&again, &disk, &label);
        assert!(again.answers.borrow().is_empty(), "{:?}", again.answers);
        let second = again.reaper.borrow_mut().take();
        if let Some(h) = second {
            let _ = h.join();
        }
    }

    /// X-DELTA-NODE-INIT-12: the kill of a format that ran past its limit is one signal to a pid on
    /// the list, not one at every pass.
    #[test]
    fn x_delta_node_init_12_a_format_past_its_limit_is_killed_once() {
        let formats = Formats::default();
        let started = Instant::now();
        formats.running().push(Running {
            // not a pid of this test: -1 is refused by `sys::kill` (EINVAL), which is all that is asked
            pid: -1,
            disk: "sdb".into(),
            label: "azlin-data1".into(),
            started,
            killed: false,
        });
        // within its limit it is not touched
        assert_eq!(formats.tick_as_of(started + FORMAT_LIMIT), 0);
        assert!(!formats.running()[0].killed);
        // past it: one signal at the first pass, none at the next (the kernel reuses pids)
        let past = started + FORMAT_LIMIT + Duration::from_secs(1);
        assert_eq!(formats.tick_as_of(past), 1);
        assert!(formats.running()[0].killed);
        assert_eq!(formats.tick_as_of(past + Duration::from_secs(1)), 0);
        assert_eq!(formats.tick_as_of(past + Duration::from_secs(60)), 0);
    }

    /// The end of a format on a node of the test: the look it takes, and what is mounted, published
    /// and answered, in order.
    struct Ended {
        look: Census,
        mounts: Vec<String>,
        events: RefCell<Vec<String>>,
    }

    impl Ending for Ended {
        fn census(&self) -> Census {
            self.events.borrow_mut().push("census".into());
            self.look.clone()
        }

        fn mount(&self, census: &Census, uid: u32) -> Vec<String> {
            self.events.borrow_mut().push(format!(
                "mount uid {uid} of {} devices",
                census.devices.len()
            ));
            self.mounts.clone()
        }

        fn publish(&self, census: &Census) {
            self.events.borrow_mut().push(format!(
                "publish labels {:?} blank {:?}",
                census.data_labels(),
                census.blank_disks()
            ));
        }

        fn answer(&self, disk: &str, label: &str, error: Option<String>) {
            self.events.borrow_mut().push(format!(
                "answer {disk} {label} {}",
                if error.is_none() { "ok" } else { "failed" }
            ));
        }
    }

    fn running(disk: &str, label: &str) -> Running {
        Running {
            pid: 4242,
            disk: disk.into(),
            label: label.into(),
            started: Instant::now(),
            killed: false,
        }
    }

    /// A disk the cut-off mkfs left with its label and no file system, beside a mounted data disk.
    fn cut_off() -> Census {
        let whole = |name: &str, xfs: Option<&str>, blank| super::super::census::Probed {
            name: name.into(),
            whole: true,
            seen: super::super::census::Seen::Read {
                xfs: xfs.map(super::super::census::Xfs::labelled),
                fat: None,
                blank: Some(blank),
            },
        };
        Census {
            devices: vec![
                whole("sda", Some("azlin-data0"), false),
                whole("sdm", Some("azlin-data5"), false),
                whole("sdn", None, true),
            ],
            silent: Vec::new(),
        }
    }

    /// X-DELTA-NODE-INIT-13: `finish` took the census and published the labels and the blank list on
    /// success only. A mkfs that failed or was killed late - after it wrote the label - left a disk
    /// with a superblock and no file system that `labels.json` did not list and `blank.json` still
    /// did, and s3d, which rescans on a success only, kept proposing the same label for it while init
    /// kept refusing, until `azctl disk rescan`. Both ends look and publish; a failure publishes BEFORE
    /// it answers (s3d reads the labels when it reads the answer), and mounts nothing.
    #[test]
    fn x_delta_node_init_13_a_format_that_failed_publishes_what_it_left_before_it_answers() {
        let failed = Ended {
            look: cut_off(),
            mounts: Vec::new(),
            events: RefCell::new(Vec::new()),
        };
        let mounts = Formats::finish_on(&failed, running("sdm", "azlin-data5"), false, 1000);
        assert!(mounts.is_empty());
        assert_eq!(
            *failed.events.borrow(),
            [
                "census",
                "publish labels [\"azlin-data0\", \"azlin-data5\"] blank [\"sdn\"]",
                "answer sdm azlin-data5 failed"
            ],
            "one look, published before the answer, nothing mounted"
        );
        // success: the look serves the mount, then the answer, then the publication, as before
        let ok = Ended {
            look: cut_off(),
            mounts: vec![format!("{}/azlin-data5", super::super::disks::DATA_ROOT)],
            events: RefCell::new(Vec::new()),
        };
        let mounts = Formats::finish_on(&ok, running("sdm", "azlin-data5"), true, 1000);
        assert_eq!(mounts.len(), 1);
        assert_eq!(
            *ok.events.borrow(),
            [
                "census",
                "mount uid 1000 of 3 devices",
                "answer sdm azlin-data5 ok",
                "publish labels [\"azlin-data0\", \"azlin-data5\"] blank [\"sdn\"]"
            ]
        );
        // a format that did not mount is answered failed, and still published
        let unmounted = Ended {
            look: cut_off(),
            mounts: Vec::new(),
            events: RefCell::new(Vec::new()),
        };
        Formats::finish_on(&unmounted, running("sdm", "azlin-data5"), true, 1000);
        let events = unmounted.events.borrow();
        assert_eq!(
            events.get(2).map(String::as_str),
            Some("answer sdm azlin-data5 failed")
        );
        assert!(events.last().is_some_and(|e| e.starts_with("publish")));
    }

    /// X-DELTA-NODE-INIT-13: the label check of a format request read the labels of the disks that
    /// answered. A labelled disk whose read hung was in no list: its label was handed to a new
    /// disk, and when the old disk answered again the label was on two devices. The look a request
    /// checks holds the label of a disk that does not answer too.
    #[test]
    fn x_delta_node_init_13_the_label_of_a_disk_that_does_not_answer_is_not_given_to_another() {
        struct Looks(Census, RefCell<Vec<Option<String>>>);
        impl Host for Looks {
            fn look(&self) -> (Vec<String>, Vec<String>) {
                look_of(&self.0)
            }
            fn mkfs(&self, _: &str, _: &str) -> std::io::Result<i32> {
                Ok(1)
            }
            fn answer(&self, _: &str, _: &str, error: Option<String>) {
                self.1.borrow_mut().push(error);
            }
        }
        let mut census = cut_off();
        census.silent = vec![("sdq".to_string(), "azlin-data3".to_string())];
        let host = Looks(census, RefCell::new(Vec::new()));
        let formats = Formats::default();
        let disk = DiskName::parse("sdn").expect("a whole disk's name");
        formats.request_on(
            &host,
            &disk,
            &DataLabel::parse("azlin-data3").expect("a label"),
        );
        let answers = host.1.borrow();
        assert_eq!(answers.len(), 1, "{answers:?}");
        assert!(
            answers[0]
                .as_deref()
                .is_some_and(|e| e.contains("another disk is labelled azlin-data3")),
            "{answers:?}"
        );
        assert!(formats.running().is_empty(), "nothing was started");
        // the disk that answers with its own label is as refused as before, a free label is not
        drop(answers);
        formats.request_on(
            &host,
            &disk,
            &DataLabel::parse("azlin-data5").expect("a label"),
        );
        assert_eq!(host.1.borrow().len(), 2);
        formats.request_on(
            &host,
            &disk,
            &DataLabel::parse("azlin-data6").expect("a label"),
        );
        assert_eq!(
            formats.running().len(),
            1,
            "a label nobody holds is formatted"
        );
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
