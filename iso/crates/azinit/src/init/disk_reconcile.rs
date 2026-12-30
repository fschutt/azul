//! The disk reconcilers (REVIEW28 B7-6, B7-14; ARCH28 RF33 stage 4). The boot mounted the data
//! disks once, the metadata SSD once and attached the log ring once, and a disk that enumerated late
//! or a ring that fell back to tmpfs stayed that way until the next reboot: "the node runs with
//! meta.db on the HDDs until the next reboot, however many times s3d restarts", and "a later
//! fallback to tmpfs is final for that boot".
//!
//! Four reconcilers, ticked by [`DiskReconcilers::pass`], a job of the disk worker (the first pass
//! IS the old boot, except that the SSD is mounted first - X-DELTA-NODE-INIT-24: the data disks are
//! mounted one after another, a mount may take 120 s, and an SSD behind twelve of them was behind
//! the ten minutes after which s3d starts without it and keeps its metadata on the HDDs until its
//! next restart; the SSD has no data disk to wait for):
//!
//! - [`MetaMount`]: mounts the metadata SSD when it is there. With node.toml's `[meta] dir` set it
//!   keeps waiting for it.
//! - [`DataMounts`]: mounts the data disks the devices show. Only in the boot window (120 s) does a
//!   disk that enumerates late get mounted by its appearance; after it a disk is added by the
//!   operator's rescan. s3d learns of a disk mounted after its start from the labels this publishes
//!   (its look every 30 s, `s3d::disks::adopt_loop`).
//! - [`BlankDisks`]: writes the list of blank disks s3d offers to format; again, if the write failed.
//! - [`LogRing`]: puts the log ring on the first data disk that is mounted and is not being
//!   evacuated, whenever it is on tmpfs; a disk it failed on gets it back after a wait that doubles.
//!
//! A pass costs almost nothing when nothing changed: a listing of sysfs and of the kernel's table of
//! mounts. The devices are read again ([`Census`]) when their set changed, and every
//! [`STALE`] while something waits for one.

use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use super::census::Census;
use super::reconcile::{Progress, Reconcile, Runner, PACE};
use crate::{initlog, initwarn};

/// How long a look at the devices is good for while the set of devices stays the same.
const STALE: Duration = Duration::from_secs(30);
/// The wait after a ring that was asked onto a disk did not take; it doubles up to [`RING_RETRY_MAX`].
const RING_RETRY: Duration = Duration::from_secs(60);
const RING_RETRY_MAX: Duration = Duration::from_secs(3600);
/// The wait after the metadata SSD did not mount, before it is tried again.
const META_RETRY: Duration = Duration::from_secs(60);

/// What the disk reconcilers do to the machine: [`System`], a fake in the tests.
pub trait Ports: Send + 'static {
    /// The kernel names of the block devices (a listing of sysfs).
    fn devices(&mut self) -> Vec<String>;
    /// One look at the devices.
    fn census(&mut self) -> Census;
    /// The data disks mounted now, by the kernel's table; none when it does not read.
    fn mounted(&mut self) -> Option<Vec<String>>;
    /// Mounts the data disks `census` found that are not mounted yet, the labels in `returning`
    /// as disks that come back: the new mount points.
    fn mount_data(&mut self, census: &Census, uid: u32, returning: &[String]) -> Vec<String>;
    /// Whether the metadata SSD is mounted; none when the table does not read.
    fn meta_mounted(&mut self) -> Option<bool>;
    /// Mounts the metadata SSD `census` found: its mount point, none when it did not mount.
    fn mount_meta(&mut self, census: &Census, uid: u32) -> Option<String>;
    /// Writes the labels of the node for s3d.
    fn publish_labels(&mut self, census: &Census);
    /// Writes the blank disks for s3d, answering the rescan `token` (empty: no rescan asked).
    fn publish_blank(&mut self, census: &Census, token: &str) -> Result<(), String>;
    /// The data disk the log ring is on; none: tmpfs.
    fn ring_attached(&mut self) -> Option<String>;
    /// The mount points the ring is not put on now; those not in `mounted` are forgotten.
    fn ring_left(&mut self, mounted: &[String]) -> Vec<String>;
    /// Asks the ring's writer to move onto `mount`.
    fn ring_attach(&mut self, mount: &str);
    /// Reads the panics of earlier boots out of the ring `mount` holds.
    fn ring_report_panics(&mut self, mount: &str);
}

/// This machine.
pub struct System;

impl Ports for System {
    fn devices(&mut self) -> Vec<String> {
        super::disks::block_devices()
    }
    fn census(&mut self) -> Census {
        Census::take()
    }
    fn mounted(&mut self) -> Option<Vec<String>> {
        super::disks::mounted_data_dirs()
    }
    fn mount_data(&mut self, census: &Census, uid: u32, returning: &[String]) -> Vec<String> {
        super::disks::mount_data_from(census, uid, returning)
    }
    fn meta_mounted(&mut self) -> Option<bool> {
        super::disks::is_mounted(azlin_proto::node_toml::META_MOUNT)
    }
    fn mount_meta(&mut self, census: &Census, uid: u32) -> Option<String> {
        super::disks::mount_meta_from(census, uid)
    }
    fn publish_labels(&mut self, census: &Census) {
        super::disks::publish_labels(census);
    }
    fn publish_blank(&mut self, census: &Census, token: &str) -> Result<(), String> {
        super::format::try_publish_blank_from(census, token)
    }
    fn ring_attached(&mut self) -> Option<String> {
        super::ring::attached().map(|p| p.to_string_lossy().to_string())
    }
    fn ring_left(&mut self, mounted: &[String]) -> Vec<String> {
        super::ring::forget_gone(mounted);
        super::ring::left_at(Instant::now())
    }
    fn ring_attach(&mut self, mount: &str) {
        super::ring::attach(mount);
    }
    fn ring_report_panics(&mut self, mount: &str) {
        super::ring::report_panics(&std::path::Path::new(mount).join(super::ring::DISK_DIR));
    }
}

/// The last look at the devices.
struct Look {
    census: Census,
    devices: Vec<String>,
    at: Instant,
}

/// What a tick of a disk reconciler can see and do.
pub struct DiskCx<P> {
    ports: P,
    /// s3d's user: the mounts are given to it.
    uid: u32,
    /// When the boot window began.
    began: Instant,
    /// The time of this pass.
    now: Instant,
    /// The first pass: the old boot.
    first: bool,
    look: Option<Look>,
}

impl<P: Ports> DiskCx<P> {
    /// Whether the boot window (120 s from the start) is still open.
    fn in_window(&self) -> bool {
        self.now.saturating_duration_since(self.began) < PACE.window
    }

    /// The census of this pass: the last look while the set of devices is the same and the look is
    /// younger than [`STALE`], a new one otherwise.
    fn census(&mut self) -> Census {
        let devices = self.ports.devices();
        if let Some(l) = &self.look {
            if l.devices == devices && self.now.saturating_duration_since(l.at) < STALE {
                return l.census.clone();
            }
        }
        let census = self.ports.census();
        self.look = Some(Look {
            census: census.clone(),
            devices,
            at: self.now,
        });
        census
    }

    /// Whether the last look had devices that did not answer.
    fn unanswered(&self) -> bool {
        self.look
            .as_ref()
            .is_some_and(|l| !l.census.unknown().is_empty())
    }
}

/// Mounts the data disks (see the module doc for when).
pub struct DataMounts {
    /// The devices at the last run.
    seen: Option<Vec<String>>,
    last: Progress,
}

impl DataMounts {
    fn new() -> DataMounts {
        DataMounts {
            seen: None,
            last: Progress::Waiting("the first look at the disks"),
        }
    }
}

impl<P: Ports> Reconcile<DiskCx<P>> for DataMounts {
    fn name(&self) -> &'static str {
        "data disks"
    }

    fn tick(&mut self, cx: &mut DiskCx<P>) -> Progress {
        if !cx.first && !cx.in_window() {
            return self.last.clone();
        }
        let devices = cx.ports.devices();
        if !cx.first && self.seen.as_ref() == Some(&devices) && !cx.unanswered() {
            return self.last.clone();
        }
        let census = cx.census();
        let new = cx.ports.mount_data(&census, cx.uid, &[]);
        self.seen = Some(devices);
        if !cx.first && !new.is_empty() {
            initlog!(
                "data disks: {} mounted after the boot's first look: {}",
                new.len(),
                new.join(", ")
            );
        }
        cx.ports.publish_labels(&census);
        let Some(mounted) = cx.ports.mounted() else {
            self.last = Progress::Failed(
                "/proc/self/mounts does not read: which data disks are mounted is not known"
                    .to_string(),
            );
            return self.last.clone();
        };
        if cx.first && mounted.is_empty() {
            initwarn!("no azlin-data* filesystem found; s3d will run without disks");
        }
        let missing: Vec<String> = census
            .data_labels()
            .into_iter()
            .filter(|l| !mounted.contains(&format!("{}/{l}", super::disks::DATA_ROOT)))
            .collect();
        self.last = if !missing.is_empty() {
            Progress::Failed(format!(
                "{} disk(s) carry a data label and are not mounted: {}",
                missing.len(),
                missing.join(", ")
            ))
        } else if !census.unknown().is_empty() && cx.in_window() {
            Progress::Waiting("the devices that did not answer")
        } else {
            Progress::Settled
        };
        self.last.clone()
    }
}

/// Mounts the metadata SSD.
pub struct MetaMount {
    /// node.toml's `[meta] dir` is set: the node is configured for an SSD, and waits for it.
    expected: bool,
    /// When the mount may be tried again after it failed.
    not_before: Option<Instant>,
}

impl<P: Ports> Reconcile<DiskCx<P>> for MetaMount {
    fn name(&self) -> &'static str {
        "metadata SSD"
    }

    fn tick(&mut self, cx: &mut DiskCx<P>) -> Progress {
        if cx.ports.meta_mounted() == Some(true) {
            return Progress::Settled;
        }
        let census = cx.census();
        if census.meta_devices().is_empty() {
            return if self.expected {
                Progress::Waiting("the metadata SSD")
            } else {
                Progress::Settled
            };
        }
        if self.not_before.is_some_and(|t| cx.now < t) {
            return Progress::Waiting("the next try at the metadata SSD");
        }
        match cx.ports.mount_meta(&census, cx.uid) {
            Some(_) => {
                self.not_before = None;
                Progress::Settled
            }
            None => {
                self.not_before = Some(cx.now + META_RETRY);
                Progress::Failed(
                    "the metadata SSD does not mount; the metadata stays on the data disks"
                        .to_string(),
                )
            }
        }
    }
}

/// Writes the list of blank disks.
pub struct BlankDisks {
    published: bool,
}

impl<P: Ports> Reconcile<DiskCx<P>> for BlankDisks {
    fn name(&self) -> &'static str {
        "blank disks"
    }

    fn tick(&mut self, cx: &mut DiskCx<P>) -> Progress {
        if self.published {
            return Progress::Settled;
        }
        let census = cx.census();
        match cx.ports.publish_blank(&census, "") {
            Ok(()) => {
                self.published = true;
                Progress::Settled
            }
            Err(e) => Progress::Failed(e),
        }
    }
}

/// Keeps the log ring on a data disk.
pub struct LogRing {
    /// When the ring may be asked onto a disk again after an ask that did not take.
    not_before: Option<Instant>,
    /// The wait after the next ask that does not take.
    backoff: Duration,
    /// The panics of earlier boots were read out of the first disk the ring went on.
    reported: bool,
}

impl LogRing {
    fn new() -> LogRing {
        LogRing {
            not_before: None,
            backoff: RING_RETRY,
            reported: false,
        }
    }
}

impl<P: Ports> Reconcile<DiskCx<P>> for LogRing {
    fn name(&self) -> &'static str {
        "log ring"
    }

    fn tick(&mut self, cx: &mut DiskCx<P>) -> Progress {
        let Some(mounted) = cx.ports.mounted() else {
            return Progress::Failed(
                "/proc/self/mounts does not read: the data disks are not known".to_string(),
            );
        };
        if cx.ports.ring_attached().is_some() {
            self.not_before = None;
            self.backoff = RING_RETRY;
            return Progress::Settled;
        }
        let left = cx.ports.ring_left(&mounted);
        let Some(dir) = mounted.iter().find(|d| !left.contains(d)) else {
            return Progress::Waiting("a data disk to keep the log ring on");
        };
        if self.not_before.is_some_and(|t| cx.now < t) {
            return Progress::Waiting("the data disk to take the log ring");
        }
        cx.ports.ring_attach(dir);
        if !self.reported {
            // an earlier boot's init that panicked three times left its record in the disk ring
            cx.ports.ring_report_panics(dir);
            self.reported = true;
        }
        self.not_before = Some(cx.now + self.backoff);
        self.backoff = (self.backoff * 2).min(RING_RETRY_MAX);
        Progress::Waiting("the ring's writer to move onto the disk")
    }
}

/// The operator's rescan (s3d's `rescan` request, after it let go of the dead mounts): look at the
/// devices anew, mount the data disks - the labels in `returning` as disks that come back - and the
/// metadata SSD if it enumerated since the boot (REVIEW28 B7-6: only the boot mounted it), and tell
/// s3d: the labels, and the blank disks answering `token`. The new data mount points. The boot's
/// first pass and the reconcilers do the same steps; this is the same code asked for by hand.
pub fn rescan<P: Ports>(ports: &mut P, uid: u32, returning: &[String], token: &str) -> Vec<String> {
    let census = ports.census();
    let new = ports.mount_data(&census, uid, returning);
    initlog!("rescan: {} new disk(s)", new.len());
    if ports.meta_mounted() != Some(true) {
        ports.mount_meta(&census, uid);
    }
    // after the mounts: the answer tells s3d the new data disks are there to pick up
    ports.publish_labels(&census);
    if let Err(e) = ports.publish_blank(&census, token) {
        initwarn!("{e}");
    }
    new
}

struct Inner<P: Ports> {
    runner: Runner<DiskCx<P>>,
    cx: DiskCx<P>,
}

/// The disk reconcilers of the node, shared between the main loop (which asks when a pass is due)
/// and the disk worker (which makes the pass).
pub struct DiskReconcilers<P: Ports = System> {
    inner: Arc<Mutex<Inner<P>>>,
}

impl<P: Ports> Clone for DiskReconcilers<P> {
    fn clone(&self) -> Self {
        DiskReconcilers {
            inner: self.inner.clone(),
        }
    }
}

impl DiskReconcilers<System> {
    /// The reconcilers of this machine for s3d's user `uid`; `expects_meta`: node.toml has a
    /// `[meta] dir`, so the metadata SSD is waited for.
    pub fn new(uid: u32, expects_meta: bool) -> DiskReconcilers<System> {
        DiskReconcilers::with(System, uid, expects_meta, Instant::now())
    }
}

impl<P: Ports> DiskReconcilers<P> {
    /// Reconcilers over `ports`, their boot window beginning at `began`.
    pub fn with(ports: P, uid: u32, expects_meta: bool, began: Instant) -> DiskReconcilers<P> {
        let runner = Runner::new(PACE, began)
            .with(MetaMount {
                expected: expects_meta,
                not_before: None,
            })
            .with(DataMounts::new())
            .with(BlankDisks { published: false })
            .with(LogRing::new());
        DiskReconcilers {
            inner: Arc::new(Mutex::new(Inner {
                runner,
                cx: DiskCx {
                    ports,
                    uid,
                    began,
                    now: began,
                    first: true,
                    look: None,
                },
            })),
        }
    }

    /// The lock, if no pass runs now. A pass that panicked left its state as it was.
    fn try_inner(&self) -> Option<MutexGuard<'_, Inner<P>>> {
        match self.inner.try_lock() {
            Ok(g) => Some(g),
            Err(TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// Whether a pass is due at `now`. False while one runs.
    pub fn due(&self, now: Instant) -> bool {
        self.try_inner().is_some_and(|g| g.runner.due(now))
    }

    /// When the next pass is due, if none runs now.
    pub fn next_due(&self) -> Option<Instant> {
        self.try_inner().and_then(|g| g.runner.next_due())
    }

    /// One pass at `now`: every reconciler that is due, in the order of the module doc. The first
    /// pass is the boot's. It touches the disks, so it is a job of the disk worker.
    pub fn pass(&self, now: Instant) -> Vec<(&'static str, Progress)> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let inner = &mut *g;
        inner.cx.now = now;
        let done = inner.runner.tick(&mut inner.cx, now);
        inner.cx.first = false;
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::init::census::{Probed, Seen, Xfs};

    /// What the fake machine is and what was done to it.
    #[derive(Default)]
    struct State {
        /// Kernel names of the devices, and the XFS label each carries.
        devices: Vec<(String, Option<String>)>,
        mounted: Vec<String>,
        meta_mounted: bool,
        /// Whether a metadata SSD found does not mount.
        meta_refuses: bool,
        ring: Option<String>,
        left: Vec<String>,
        /// Whether `ring_attach` takes (the writer moves onto the disk).
        ring_takes: bool,
        blank_fails: u32,
        /// What was asked of the machine, in order.
        calls: Vec<String>,
        censuses: u32,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<State>>);

    impl Fake {
        fn st(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }
        fn calls(&self, prefix: &str) -> usize {
            self.st()
                .calls
                .iter()
                .filter(|c| c.starts_with(prefix))
                .count()
        }
        fn add(&self, dev: &str, label: Option<&str>) {
            self.st()
                .devices
                .push((dev.to_string(), label.map(String::from)));
        }
    }

    impl Ports for Fake {
        fn devices(&mut self) -> Vec<String> {
            self.st().devices.iter().map(|(d, _)| d.clone()).collect()
        }
        fn census(&mut self) -> Census {
            let mut s = self.st();
            s.censuses += 1;
            s.calls.push("census".into());
            Census {
                devices: s
                    .devices
                    .iter()
                    .map(|(d, label)| Probed {
                        name: d.clone(),
                        whole: true,
                        seen: Seen::Read {
                            xfs: label.as_deref().map(Xfs::labelled),
                            fat: None,
                            blank: Some(false),
                        },
                    })
                    .collect(),
                silent: Vec::new(),
            }
        }
        fn mounted(&mut self) -> Option<Vec<String>> {
            Some(self.st().mounted.clone())
        }
        fn mount_data(&mut self, census: &Census, _uid: u32, returning: &[String]) -> Vec<String> {
            let mut s = self.st();
            let mut new = Vec::new();
            if !returning.is_empty() {
                s.calls.push(format!("returning:{}", returning.join(",")));
            }
            for (_, label) in census.xfs_labels() {
                let at = format!("/data/{label}");
                if label.starts_with("azlin-data") && !s.mounted.contains(&at) {
                    s.mounted.push(at.clone());
                    new.push(at);
                }
            }
            s.calls.push(format!("mount_data:{}", new.len()));
            new
        }
        fn meta_mounted(&mut self) -> Option<bool> {
            Some(self.st().meta_mounted)
        }
        fn mount_meta(&mut self, census: &Census, _uid: u32) -> Option<String> {
            let mut s = self.st();
            let dev = census.meta_devices().first().cloned()?;
            s.calls.push(format!("mount_meta:{dev}"));
            if s.meta_refuses {
                return None;
            }
            s.meta_mounted = true;
            Some("/data/azlin-meta".into())
        }
        fn publish_labels(&mut self, _census: &Census) {
            self.st().calls.push("publish_labels".into());
        }
        fn publish_blank(&mut self, _census: &Census, token: &str) -> Result<(), String> {
            let mut s = self.st();
            s.calls.push(format!("publish_blank:{token}"));
            if s.blank_fails > 0 {
                s.blank_fails -= 1;
                return Err("/run/azlin/health/blank.json: read-only".into());
            }
            Ok(())
        }
        fn ring_attached(&mut self) -> Option<String> {
            self.st().ring.clone()
        }
        fn ring_left(&mut self, _mounted: &[String]) -> Vec<String> {
            self.st().left.clone()
        }
        fn ring_attach(&mut self, mount: &str) {
            let mut s = self.st();
            s.calls.push(format!("attach:{mount}"));
            if s.ring_takes {
                s.ring = Some(mount.to_string());
            }
        }
        fn ring_report_panics(&mut self, mount: &str) {
            self.st().calls.push(format!("panics:{mount}"));
        }
    }

    fn secs(t0: Instant, s: u64) -> Instant {
        t0 + Duration::from_secs(s)
    }

    fn progress(done: &[(&'static str, Progress)], name: &str) -> Option<Progress> {
        done.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, p)| p.clone())
    }

    fn node(expects_meta: bool) -> (Fake, DiskReconcilers<Fake>, Instant) {
        let fake = Fake::default();
        fake.st().ring_takes = true;
        fake.add("sda", Some("azlin-data0"));
        fake.add("sdb", Some("azlin-data1"));
        let t0 = Instant::now();
        let recs = DiskReconcilers::with(fake.clone(), 1000, expects_meta, t0);
        (fake, recs, t0)
    }

    /// REVIEW28 B7-6 (RF33 acceptance `the_metadata_ssd_mounts_after_boot`), through the pass the
    /// disk worker makes: the node boots without its SSD (the first pass mounts the data disks and
    /// waits for the SSD), the SSD enumerates 20 s later, and the next pass mounts it - once. On
    /// the old code the one `mount_meta` of the boot was the only try.
    #[test]
    fn the_metadata_ssd_mounts_after_boot() {
        let (fake, recs, t0) = node(true);
        let first = recs.pass(t0);
        assert_eq!(
            progress(&first, "metadata SSD"),
            Some(Progress::Waiting("the metadata SSD"))
        );
        assert_eq!(fake.calls("mount_meta"), 0);
        assert_eq!(
            fake.st().mounted,
            ["/data/azlin-data0", "/data/azlin-data1"],
            "the data disks are mounted at the boot"
        );
        // nothing changed: the second pass does not look at the devices again
        recs.pass(secs(t0, 1));
        assert_eq!(
            fake.st().censuses,
            1,
            "one look, then none while nothing changes"
        );
        // the SSD enumerates: the set of devices changes and the next pass sees it
        fake.add("nvme0n1", Some("azlin-meta"));
        assert!(recs.due(secs(t0, 20)));
        let late = recs.pass(secs(t0, 20));
        assert_eq!(fake.calls("mount_meta:nvme0n1"), 1);
        assert_eq!(progress(&late, "metadata SSD"), Some(Progress::Settled));
        assert!(fake.st().meta_mounted);
        // settled: later passes do not mount it again
        recs.pass(secs(t0, 40));
        recs.pass(secs(t0, 100));
        assert_eq!(fake.calls("mount_meta"), 1);
    }

    /// REVIEW28 B7-6, the second site: s3d's rescan request - the operator's `azctl disk rescan` -
    /// mounts the metadata SSD that enumerated after the boot, the returning disks with their old
    /// label past the dead mount's UUID, and answers with its token. Through `rescan`, the function
    /// the request handler calls. On the old code the rescan knew `azlin-data*` labels only.
    #[test]
    fn b7_6_a_rescan_mounts_the_metadata_ssd_that_enumerated_late() {
        let (fake, recs, t0) = node(true);
        recs.pass(t0);
        fake.add("nvme0n1", Some("azlin-meta"));
        fake.add("sdc", Some("azlin-data2"));
        let mut ports = fake.clone();
        let new = rescan(
            &mut ports,
            1000,
            &["azlin-data1".to_string()],
            "1790000000-3",
        );
        assert_eq!(new, ["/data/azlin-data2"], "the new data disk");
        assert_eq!(fake.calls("mount_meta:nvme0n1"), 1, "and the SSD");
        assert_eq!(
            fake.calls("returning:azlin-data1"),
            1,
            "the returning label is handed on"
        );
        assert_eq!(
            fake.calls("publish_blank:1790000000-3"),
            1,
            "the answer carries the token"
        );
        // an SSD that is mounted already is not mounted again
        let again = rescan(&mut ports, 1000, &[], "1790000000-4");
        assert!(again.is_empty());
        assert_eq!(fake.calls("mount_meta"), 1);
    }

    /// X-DELTA-NODE-INIT-24: the metadata SSD is mounted before the data disks. The data disks are
    /// mounted one after another (a mount may take 120 s), the SSD came after the last of them, and
    /// on a pass that outlasted the ten minutes s3d waits for it started without the SSD and kept its
    /// metadata on the HDDs until its next restart. RED by reasoning: on the old code the call log of
    /// the first pass has `mount_data` before `mount_meta`.
    #[test]
    fn x_delta_node_init_24_the_first_pass_mounts_the_metadata_ssd_before_the_data_disks() {
        let (fake, recs, t0) = node(true);
        fake.add("nvme0n1", Some("azlin-meta"));
        recs.pass(t0);
        let calls = fake.st().calls.clone();
        let at = |prefix: &str| calls.iter().position(|c| c.starts_with(prefix));
        let (meta, data) = (at("mount_meta:"), at("mount_data:"));
        assert!(meta.is_some() && data.is_some(), "{calls:?}");
        assert!(meta < data, "the SSD first: {calls:?}");
        assert!(fake.st().meta_mounted);
        assert_eq!(
            fake.st().mounted,
            ["/data/azlin-data0", "/data/azlin-data1"],
            "and the data disks all the same"
        );
    }

    /// A node.toml without `[meta] dir` does not wait for an SSD that is not there, but an SSD that
    /// is there is mounted all the same (the old boot did).
    #[test]
    fn a_node_without_a_meta_dir_waits_for_no_ssd_and_mounts_one_that_comes() {
        let (fake, recs, t0) = node(false);
        let first = recs.pass(t0);
        assert_eq!(progress(&first, "metadata SSD"), Some(Progress::Settled));
        fake.add("nvme0n1", Some("azlin-meta"));
        // the set of devices changed; settled reconcilers are looked at again 5 s later
        recs.pass(secs(t0, 5));
        assert_eq!(fake.calls("mount_meta:nvme0n1"), 1);
    }

    /// A metadata SSD that does not mount is said (Failed) and tried again after a minute, not at
    /// every tick.
    #[test]
    fn a_metadata_ssd_that_does_not_mount_is_tried_again_after_a_minute() {
        let (fake, recs, t0) = node(true);
        fake.add("nvme0n1", Some("azlin-meta"));
        fake.st().meta_refuses = true;
        let first = recs.pass(t0);
        assert!(matches!(
            progress(&first, "metadata SSD"),
            Some(Progress::Failed(_))
        ));
        recs.pass(secs(t0, 1));
        recs.pass(secs(t0, 30));
        assert_eq!(fake.calls("mount_meta"), 1, "not at every tick");
        recs.pass(secs(t0, 61));
        assert_eq!(fake.calls("mount_meta"), 2, "again after a minute");
        // it mounts at last
        fake.st().meta_refuses = false;
        recs.pass(secs(t0, 125));
        let done = recs.pass(secs(t0, 130));
        assert_eq!(fake.calls("mount_meta"), 3);
        assert!(fake.st().meta_mounted);
        assert!(done
            .iter()
            .all(|(n, p)| *n != "metadata SSD" || p.is_settled()));
    }

    /// REVIEW28 B7-14 (RF33 acceptance `the_ring_follows_a_detached_disk`): the ring goes on the
    /// first data disk at the boot, and when that disk is evacuated (the ring is detached and the
    /// mount point is left) the next pass puts it on the next disk - not back on the one being
    /// evacuated - and does not read the earlier boots' panics a second time.
    #[test]
    fn the_ring_follows_a_detached_disk() {
        let (fake, recs, t0) = node(false);
        recs.pass(t0);
        assert_eq!(fake.calls("attach:/data/azlin-data0"), 1);
        assert_eq!(
            fake.calls("panics:/data/azlin-data0"),
            1,
            "the earlier boots' panics are read"
        );
        assert_eq!(fake.st().ring.as_deref(), Some("/data/azlin-data0"));
        // on a disk: nothing to do
        recs.pass(secs(t0, 5));
        assert_eq!(fake.calls("attach"), 1);
        // azlin-data0 is evacuated: `ring::detach` moved the ring off it and left the mount point
        {
            let mut s = fake.st();
            s.ring = None;
            s.left = vec!["/data/azlin-data0".to_string()];
        }
        assert!(recs.due(secs(t0, 10)));
        let done = recs.pass(secs(t0, 10));
        assert_eq!(
            fake.calls("attach:/data/azlin-data1"),
            1,
            "the next disk, not the one being evacuated"
        );
        assert_eq!(fake.calls("attach:/data/azlin-data0"), 1);
        assert_eq!(fake.calls("panics"), 1, "read once");
        assert_eq!(fake.st().ring.as_deref(), Some("/data/azlin-data1"));
        assert_eq!(
            progress(&done, "log ring"),
            Some(Progress::Waiting("the ring's writer to move onto the disk"))
        );
        recs.pass(secs(t0, 15));
        // the evacuated disk is unmounted; the one the ring is on stays
        {
            let mut s = fake.st();
            s.mounted.retain(|m| m != "/data/azlin-data0");
            s.left.clear();
        }
        let later = recs.pass(secs(t0, 20));
        assert_eq!(progress(&later, "log ring"), Some(Progress::Settled));
        assert_eq!(fake.calls("attach"), 2);
    }

    /// A ring that is asked onto a disk and does not take (the disk does not open) is asked again
    /// only after a minute, then after two, and so on: not at every tick.
    #[test]
    fn a_ring_that_does_not_take_is_asked_again_after_a_wait_that_doubles() {
        let (fake, recs, t0) = node(false);
        fake.st().ring_takes = false;
        recs.pass(t0);
        assert_eq!(fake.calls("attach"), 1);
        for s in [1, 5, 30, 59] {
            let done = recs.pass(secs(t0, s));
            assert_eq!(
                progress(&done, "log ring"),
                Some(Progress::Waiting("the data disk to take the log ring")),
                "{s} s"
            );
        }
        assert_eq!(fake.calls("attach"), 1);
        recs.pass(secs(t0, 61));
        assert_eq!(fake.calls("attach"), 2, "after a minute");
        recs.pass(secs(t0, 61 + 100));
        assert_eq!(fake.calls("attach"), 2, "two minutes the second time");
        recs.pass(secs(t0, 61 + 121));
        assert_eq!(fake.calls("attach"), 3);
    }

    /// With no data disk mounted the ring waits for one; with the mount table unreadable it says so.
    #[test]
    fn the_ring_waits_for_a_data_disk() {
        let fake = Fake::default();
        let t0 = Instant::now();
        let recs = DiskReconcilers::with(fake.clone(), 1000, false, t0);
        let done = recs.pass(t0);
        assert_eq!(
            progress(&done, "log ring"),
            Some(Progress::Waiting("a data disk to keep the log ring on"))
        );
        assert_eq!(fake.calls("attach"), 0);
    }

    /// A data disk that enumerates late in the boot window is mounted when it shows; one that shows
    /// after the window is not (the operator's rescan adds it), and nothing is looked at again
    /// while the devices stay the same.
    #[test]
    fn a_data_disk_is_mounted_by_its_appearance_only_in_the_boot_window() {
        let (fake, recs, t0) = node(false);
        recs.pass(t0);
        assert_eq!(fake.st().mounted.len(), 2);
        fake.add("sdc", Some("azlin-data2"));
        recs.pass(secs(t0, 30));
        assert_eq!(fake.st().mounted.len(), 3, "mounted at +30 s");
        assert_eq!(
            fake.calls("publish_labels"),
            2,
            "the labels follow the mounts"
        );
        fake.add("sdd", Some("azlin-data3"));
        recs.pass(secs(t0, 200));
        assert_eq!(
            fake.st().mounted.len(),
            3,
            "after the window: the operator's rescan"
        );
        assert_eq!(fake.calls("publish_labels"), 2);
    }

    /// The blank list is written until it is: a write that fails is said (Failed) and tried again,
    /// and once written it is not written again.
    #[test]
    fn the_blank_list_is_written_until_it_is() {
        let (fake, recs, t0) = node(false);
        fake.st().blank_fails = 2;
        let first = recs.pass(t0);
        assert!(matches!(
            progress(&first, "blank disks"),
            Some(Progress::Failed(_))
        ));
        let second = recs.pass(secs(t0, 1));
        assert!(matches!(
            progress(&second, "blank disks"),
            Some(Progress::Failed(_))
        ));
        let third = recs.pass(secs(t0, 2));
        assert_eq!(progress(&third, "blank disks"), Some(Progress::Settled));
        recs.pass(secs(t0, 30));
        assert_eq!(fake.calls("publish_blank"), 3);
    }

    /// The first pass runs the four reconcilers in the order of the old boot, except that the SSD
    /// comes first (X-DELTA-NODE-INIT-24: metadata SSD, data disks, blank disks, log ring), and the
    /// main loop asks `due` and `next_due` without waiting for a pass that runs.
    #[test]
    fn the_first_pass_is_the_old_boot_in_its_order_and_the_loop_can_ask_when_the_next_is_due() {
        let (fake, recs, t0) = node(true);
        assert!(recs.due(t0));
        let done = recs.pass(t0);
        let names: Vec<&str> = done.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            ["metadata SSD", "data disks", "blank disks", "log ring"]
        );
        let calls = fake.st().calls.clone();
        let at = |what: &str| calls.iter().position(|c| c.starts_with(what));
        assert!(at("mount_data") < at("publish_blank"));
        assert!(at("publish_blank") < at("attach"));
        // the metadata SSD waits: the next pass is due in a second
        assert!(!recs.due(t0 + Duration::from_millis(500)));
        assert!(recs.due(secs(t0, 1)));
        assert_eq!(recs.next_due(), Some(secs(t0, 1)));
        // while a pass runs, the loop is told "not due"
        let guard = recs.inner.lock().unwrap();
        assert!(!recs.due(secs(t0, 100)));
        assert_eq!(recs.next_due(), None);
        drop(guard);
    }
}
