//! The burn-in of a data disk, run by the node before the disk may take customer data.
//!
//! A run is a thread of its own per disk, at the lowest best-effort I/O priority. It writes the
//! free space of the disk's file system with the self-describing pattern of
//! `azlin_proto::disklife::burnin`, reads every byte back and compares it, has init run the
//! disk's short and long self-tests and read SMART before and after, and lets `judge` decide.
//! The node signs the record (Turso's `burnin_records`, which the map's gate checks) and, when the
//! run passed, writes the marker without which the shard store refuses to write to the disk.
//!
//! Everything a run needs to go on is kept on the disk itself (`burnin/state.json`, written after
//! every pattern file), so a restart of s3d in the middle of a three-day run resumes it instead of
//! starting over. The signed record waits there too (`burnin/record-<run>.json`) until Turso took
//! it, so a Turso outage loses no verdict.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::disklife::burnin::{
    compare, fill, judge, median, seed_of, Facts, Marker, Phase, Progress, MARKER_FILE,
    MARKER_MAX_BYTES, SLOW_READ_MS,
};
use azlin_proto::disklife::health::{DiskHealth, TestKind, TestOutcome};
use azlin_proto::inventory::{BurnInRecord, BurnInResult};
use azlin_proto::keys::{HasStoreKeys, StoreKeys};
use azlin_proto::outcome::Read;
use serde::{Deserialize, Serialize};

use super::health::{HealthFiles, HealthRequest};
use super::store::faults::{read_exact_at, write_all_at, Faults};
use crate::util::{now, safe_fs};

/// The directory of a run on its disk: the pattern files, the run's state, the records that wait
/// for Turso.
pub const BURNIN_DIR: &str = "burnin";
/// The run's state in [`BURNIN_DIR`].
const STATE_FILE: &str = "state.json";
/// A record waiting for Turso: `record-<run id>.json` in [`BURNIN_DIR`].
const RECORD_PREFIX: &str = "record-";
/// The state and record files are small; anything longer is not read.
const FILE_MAX_BYTES: u64 = 64 * 1024;
/// At most this many runs are remembered (one per disk; a 24-bay chassis with spares fits).
const MAX_RUNS: usize = 64;
/// At most this many waiting records are read from one disk at once.
const MAX_PENDING: usize = 64;
/// O_DIRECT wants buffers, offsets and lengths on 4 KiB boundaries.
const ALIGN: usize = 4096;

/// The disk a run is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurnInDisk {
    /// The data directory's label (`azlin-data3`): the run's name on this node.
    pub label: String,
    /// The data directory: the disk's file system.
    pub dir: PathBuf,
    /// The disk's serial: in the signed record (sealed in Turso), never in the clear.
    pub serial: String,
    /// The disk's tag, how the map and Turso name it.
    pub tag: String,
    pub model: String,
    /// The device's size: the write pass's coverage is measured against it.
    pub capacity_bytes: u64,
}

/// How a run works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Bytes per pattern file.
    pub file_bytes: u64,
    /// Bytes per write and per read.
    pub io_bytes: usize,
    /// Free space the pass leaves to the node's own files: at least `reserve_min`, and
    /// `reserve_permille` of the file system.
    pub reserve_min: u64,
    pub reserve_permille: u64,
    /// At most this many bytes are written (a process-mode directory on a shared disk).
    pub max_bytes: Option<u64>,
    /// Write and read past the page cache (`O_DIRECT`, Linux).
    pub direct: bool,
    /// How often a self-test's state is looked at.
    pub poll: Duration,
    /// How long a fresh SMART reading may take to arrive.
    pub reading_wait: Duration,
    /// How long each self-test may take before it counts as not run.
    pub short_max: Duration,
    pub long_max: Duration,
    /// Tests only: the run stops after this phase as if s3d had died, leaving its state.
    pub halt_after: Option<Phase>,
}

/// The burn-in configuration for this node: process mode's small pass (directories, and a local
/// VM's virtual disks), else the image's.
pub fn config_for(process_mode: bool) -> Config {
    if process_mode {
        Config::process()
    } else {
        Config::image()
    }
}

impl Config {
    /// A disk of the image: 1 GiB files written and read 4 MiB at a time past the page cache;
    /// half a percent of the file system stays free; a long self-test may take three days.
    pub fn image() -> Config {
        Config {
            file_bytes: 1 << 30,
            io_bytes: 4 << 20,
            reserve_min: 1 << 30,
            reserve_permille: 5,
            max_bytes: None,
            direct: true,
            poll: Duration::from_secs(30),
            reading_wait: Duration::from_secs(120),
            short_max: Duration::from_secs(30 * 60),
            long_max: Duration::from_secs(72 * 3600),
            halt_after: None,
        }
    }

    /// A process-mode directory: 64 MiB, so a dev stack burns its "disks" in in seconds.
    pub fn process() -> Config {
        Config {
            file_bytes: 16 << 20,
            io_bytes: 1 << 20,
            reserve_min: 0,
            reserve_permille: 0,
            max_bytes: Some(64 << 20),
            direct: false,
            poll: Duration::from_millis(200),
            reading_wait: Duration::from_secs(5),
            short_max: Duration::from_secs(5),
            long_max: Duration::from_secs(5),
            halt_after: None,
        }
    }

    /// The size of one I/O, a whole number of 4 KiB pages.
    fn io(&self) -> usize {
        (self.io_bytes / ALIGN).max(1) * ALIGN
    }

    /// The size of one pattern file, a whole number of I/Os.
    fn file(&self) -> u64 {
        let io = self.io() as u64;
        (self.file_bytes / io).max(1) * io
    }
}

/// A finished run's record and its signature, as it waits on the disk for Turso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub record: BurnInRecord,
    pub sig: String,
}

/// What a run keeps on its disk to resume after a restart.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RunFile {
    /// The file's format version (1).
    v: u32,
    progress: Progress,
    /// The disk it ran on: a resume on another disk in the same bay is refused.
    serial: String,
    model: String,
    capacity_bytes: u64,
}

/// One run as the node holds it.
struct Run {
    model: String,
    /// Copied from the job after every I/O; what `/admin/status` and the disk rows show.
    progress: Mutex<Progress>,
    /// The operator asked to stop.
    abort: AtomicBool,
    /// The job's thread is gone: finished, failed, aborted or cut off.
    ended: AtomicBool,
}

impl Run {
    fn snapshot(&self) -> Progress {
        self.progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// The node's burn-ins: at most one run per disk.
pub struct BurnIns {
    node_id: u64,
    /// Signs the records and markers with the node key.
    keys: StoreKeys,
    health: HealthFiles,
    /// The chaos hooks: a disk's injected read and write errors, bit flips and slowness reach the
    /// passes too.
    faults: Arc<Faults>,
    cfg: Config,
    /// The runs by label, running and ended, of this process (and finished ones found on disks).
    runs: Mutex<BTreeMap<String, Arc<Run>>>,
    /// Notified when a run ends: the disk monitor sends its record to Turso at once, so a
    /// `map apply` right after a passed burn-in finds it (instead of at the next look, up to
    /// 10 minutes later).
    pub ended: tokio::sync::Notify,
}

impl BurnIns {
    pub fn new(
        node_id: u64,
        keys: impl HasStoreKeys,
        health: HealthFiles,
        faults: Arc<Faults>,
        cfg: Config,
    ) -> Arc<BurnIns> {
        Arc::new(BurnIns {
            node_id,
            keys: keys.store_keys(),
            health,
            faults,
            cfg,
            runs: Mutex::new(BTreeMap::new()),
            ended: tokio::sync::Notify::new(),
        })
    }

    /// Starts a run on `disk` and returns its id. The caller checked that it may start
    /// (`disklife::burnin::may_start`); a disk with a run going on is refused here.
    pub fn start(self: &Arc<Self>, disk: BurnInDisk) -> Result<String, String> {
        let run_id = azlin_proto::random_id("br_");
        let p = Progress::start(&run_id, &disk.tag, &disk.label, disk.capacity_bytes, now());
        self.launch(disk, p, false)
    }

    /// Resumes the run whose state on `disk` says it did not finish (s3d stopped during it);
    /// returns its id. A finished run found there is remembered for the status and the siblings'
    /// rates.
    pub fn resume(self: &Arc<Self>, disk: BurnInDisk) -> Option<String> {
        if self.running(&disk.label) {
            return None;
        }
        let file = match read_state(&disk.dir) {
            Ok(Some(f)) => f,
            Ok(None) => return None,
            Err(e) => {
                crate::event!(log::Level::Warn, "burnin", "{}: {e}", disk.label);
                return None;
            }
        };
        if file.serial.trim() != disk.serial.trim() {
            crate::event!(
                log::Level::Warn,
                "burnin",
                "{}: the burn-in state on it belongs to another disk; not resumed",
                disk.label
            );
            return None;
        }
        if file.progress.result.is_some() {
            self.remember(&disk.label, &file.model, file.progress);
            return None;
        }
        let id = file.progress.run_id.clone();
        match self.launch(disk.clone(), file.progress, true) {
            Ok(_) => Some(id),
            Err(e) => {
                crate::event!(log::Level::Error, "burnin", "{}: {e}", disk.label);
                None
            }
        }
    }

    /// Keeps an ended run's state for the status and the siblings' rates.
    fn remember(&self, label: &str, model: &str, p: Progress) {
        let mut runs = self.runs.lock().unwrap_or_else(|p| p.into_inner());
        if runs.len() >= MAX_RUNS && !runs.contains_key(label) {
            return;
        }
        runs.insert(
            label.to_string(),
            Arc::new(Run {
                model: model.to_string(),
                progress: Mutex::new(p),
                abort: AtomicBool::new(false),
                ended: AtomicBool::new(true),
            }),
        );
    }

    fn launch(
        self: &Arc<Self>,
        disk: BurnInDisk,
        p: Progress,
        resumed: bool,
    ) -> Result<String, String> {
        let run = Arc::new(Run {
            model: disk.model.clone(),
            progress: Mutex::new(p.clone()),
            abort: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        });
        {
            let mut runs = self.runs.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(r) = runs.get(&disk.label) {
                if !r.ended.load(Ordering::Acquire) {
                    return Err(format!("a burn-in runs on {} already", disk.label));
                }
            }
            if runs.len() >= MAX_RUNS && !runs.contains_key(&disk.label) {
                runs.retain(|_, r| !r.ended.load(Ordering::Acquire));
                if runs.len() >= MAX_RUNS {
                    return Err(format!("{MAX_RUNS} burn-ins run already"));
                }
            }
            runs.insert(disk.label.clone(), run.clone());
        }
        let job = Job {
            owner: self.clone(),
            run: run.clone(),
            disk: disk.clone(),
            p,
        };
        let spawned = std::thread::Builder::new()
            .name(format!("burnin-{}", disk.label))
            .spawn(move || job.run(resumed));
        match spawned {
            Ok(_) => Ok(run.snapshot().run_id),
            Err(e) => {
                run.ended.store(true, Ordering::Release);
                Err(format!("the burn-in thread did not start: {e}"))
            }
        }
    }

    fn run(&self, label: &str) -> Option<Arc<Run>> {
        self.runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(label)
            .cloned()
    }

    /// The disks are directories (process mode): no self-tests, a bounded pass.
    pub fn process_mode(&self) -> bool {
        self.health.process_mode()
    }

    /// Asks the run on `label` to stop; false when none runs.
    pub fn abort(&self, label: &str) -> bool {
        match self.run(label) {
            Some(r) if !r.ended.load(Ordering::Acquire) => {
                r.abort.store(true, Ordering::Release);
                true
            }
            _ => false,
        }
    }

    pub fn running(&self, label: &str) -> bool {
        self.run(label)
            .is_some_and(|r| !r.ended.load(Ordering::Acquire))
    }

    /// The running or the last run of `label`.
    pub fn progress(&self, label: &str) -> Option<Progress> {
        self.run(label).map(|r| r.snapshot())
    }

    /// Every run known, by label.
    pub fn all(&self) -> Vec<Progress> {
        let runs: Vec<Arc<Run>> = self
            .runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        runs.iter().map(|r| r.snapshot()).collect()
    }

    /// Waits at most `timeout` for the run on `label` to end (finished, aborted or cut off);
    /// its state then.
    pub fn wait(&self, label: &str, timeout: Duration) -> Option<Progress> {
        let run = self.run(label)?;
        let until = Instant::now() + timeout;
        while !run.ended.load(Ordering::Acquire) {
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Some(run.snapshot())
    }

    /// The median write and read rates of this node's runs of `model` whose passes finished,
    /// except on `except`; None with fewer than two.
    pub fn sibling_rates(&self, model: &str, except: &str) -> (Option<u32>, Option<u32>) {
        let runs: Vec<(String, Arc<Run>)> = self
            .runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(l, r)| (l.clone(), r.clone()))
            .collect();
        let mut writes = Vec::new();
        let mut reads = Vec::new();
        for (label, r) in runs {
            if label == except || r.model.trim() != model.trim() {
                continue;
            }
            let p = r.snapshot();
            writes.extend(p.write_mbps);
            reads.extend(p.read_mbps);
        }
        (median(&writes), median(&reads))
    }
}

/// How a phase ended early.
enum End {
    /// The operator asked to stop.
    Abort,
    /// The run cannot go on; the reason goes into the record.
    Fail(String),
}

/// One run's work, on its own thread.
struct Job {
    owner: Arc<BurnIns>,
    run: Arc<Run>,
    disk: BurnInDisk,
    /// The job's own copy, published to `run.progress` as it changes.
    p: Progress,
}

impl Job {
    fn run(mut self, resumed: bool) {
        #[cfg(target_os = "linux")]
        {
            if let Err(e) = crate::util::sys_raw::lowest_io_priority() {
                log::warn!(target: "azlin::burnin", "{}: the I/O priority stays as it was ({e})", self.disk.label);
            }
        }
        let label = self.disk.label.clone();
        if resumed {
            super::status::status_event(
                azlin_proto::events::EventKind::Burnin,
                format!(
                    "{label} (disk {}): burn-in {} resumed in {}",
                    self.disk.tag,
                    self.p.run_id,
                    self.p.phase.as_str()
                ),
            );
        } else {
            super::status::status_event(
                azlin_proto::events::EventKind::Burnin,
                format!(
                    "{label} (disk {}): burn-in {} started",
                    self.disk.tag, self.p.run_id
                ),
            );
        }
        loop {
            let phase = self.p.phase;
            if phase == Phase::Done {
                break;
            }
            let done = match phase {
                Phase::Prepare => self.prepare(),
                Phase::ShortTest => self.self_test(TestKind::Short),
                Phase::Write => self.write_pass(),
                Phase::Read => self.read_pass(),
                Phase::LongTest => self.self_test(TestKind::Long),
                Phase::Compare => self.compare(),
                Phase::Done => Ok(()),
            };
            match done {
                Ok(()) if phase == Phase::Compare => break,
                Ok(()) => {
                    self.p.phase = phase.next();
                    self.p.phase_permille = 0;
                    self.publish();
                    self.persist();
                    if self.owner.cfg.halt_after == Some(phase) {
                        self.run.ended.store(true, Ordering::Release);
                        return;
                    }
                    super::status::status_event(
                        azlin_proto::events::EventKind::Burnin,
                        format!(
                            "{label}: burn-in {} at {} ({} permille)",
                            self.p.run_id,
                            self.p.phase.as_str(),
                            self.p.total_permille()
                        ),
                    );
                }
                Err(End::Abort) => {
                    if matches!(phase, Phase::ShortTest | Phase::LongTest) {
                        self.request(HealthRequest::SelfTest {
                            label: label.clone(),
                            kind: None,
                        });
                    }
                    self.finish(BurnInResult::Aborted, "aborted by the operator".to_string());
                    break;
                }
                Err(End::Fail(why)) => {
                    self.finish(BurnInResult::Failed, why);
                    break;
                }
            }
        }
        self.run.ended.store(true, Ordering::Release);
        self.owner.ended.notify_one();
    }

    fn aborted(&self) -> bool {
        self.run.abort.load(Ordering::Acquire)
    }

    fn publish(&mut self) {
        self.p.updated_at = now();
        *self.run.progress.lock().unwrap_or_else(|p| p.into_inner()) = self.p.clone();
    }

    fn dir(&self) -> PathBuf {
        self.disk.dir.join(BURNIN_DIR)
    }

    /// Keeps the run's state on its disk. A failure is logged; the run goes on (it only loses
    /// the chance to resume where it is).
    fn persist(&self) {
        let file = RunFile {
            v: 1,
            progress: self.p.clone(),
            serial: self.disk.serial.clone(),
            model: self.disk.model.clone(),
            capacity_bytes: self.disk.capacity_bytes,
        };
        let res = serde_json::to_vec_pretty(&file)
            .map_err(io::Error::other)
            .and_then(|b| {
                crate::util::durable::DurableFile::new(self.dir().join(STATE_FILE)).replace(&b)
            });
        if let Err(e) = res {
            log::warn!(target: "azlin::burnin", "{}: the burn-in state was not kept ({e})", self.disk.label);
        }
    }

    fn request(&self, r: HealthRequest) {
        if self.owner.health.process_mode() {
            return;
        }
        if let Err(e) = self.owner.health.request(&r) {
            log::warn!(target: "azlin::burnin", "{}: {e}", self.disk.label);
        }
    }

    /// A reading taken after now: asks init and waits for it. In process mode, the fake.
    fn fresh_reading(&self) -> Option<DiskHealth> {
        let health = &self.owner.health;
        if health.process_mode() {
            return match health.read(&self.disk.dir) {
                Read::Found(h) => Some(h),
                Read::Absent => None,
                // no reading: the run fails or goes without, as for a reading that never came
                Read::Failed(e) => {
                    log::warn!(target: "azlin::burnin", "{}: {e}", self.disk.label);
                    None
                }
            };
        }
        let asked = now();
        self.request(HealthRequest::ReadNow {
            label: self.disk.label.clone(),
        });
        let until = Instant::now() + self.owner.cfg.reading_wait;
        let step = self.owner.cfg.poll.min(Duration::from_millis(500));
        loop {
            match health.read(&self.disk.dir) {
                Read::Found(h) if h.at >= asked => return Some(h),
                Read::Found(_) | Read::Absent => {}
                Read::Failed(e) => {
                    log::warn!(target: "azlin::burnin", "{}: {e}", self.disk.label);
                }
            }
            if Instant::now() >= until || self.aborted() {
                return None;
            }
            std::thread::sleep(step);
        }
    }

    /// The old marker goes first: until this run passes, the disk takes no shards. Then the SMART
    /// reading before.
    fn prepare(&mut self) -> Result<(), End> {
        match std::fs::remove_file(self.disk.dir.join(MARKER_FILE)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(End::Fail(format!(
                    "the old burn-in marker could not be removed ({e})"
                )))
            }
        }
        std::fs::create_dir_all(self.dir())
            .map_err(|e| End::Fail(format!("{}: {e}", self.dir().display())))?;
        remove_pattern_files(&self.dir());
        if self.owner.health.process_mode() {
            self.p.tests_skipped = true;
            self.p.smart_before = self.fresh_reading().map(|h| h.smart);
            return Ok(());
        }
        let Some(h) = self.fresh_reading() else {
            if self.aborted() {
                return Err(End::Abort);
            }
            return Err(End::Fail(format!(
                "SMART could not be read before the run: init gave no reading within {} s",
                self.owner.cfg.reading_wait.as_secs()
            )));
        };
        if !h.smart.readable {
            return Err(End::Fail(format!(
                "SMART could not be read before the run ({})",
                h.error.unwrap_or_else(|| "the disk said nothing".into())
            )));
        }
        self.p.smart_before = Some(h.smart);
        Ok(())
    }

    /// Has init start the self-test and waits for its entry in the disk's log. A test that does
    /// not start or end in time leaves no outcome, which fails the run.
    fn self_test(&mut self, kind: TestKind) -> Result<(), End> {
        if self.owner.health.process_mode() {
            self.p.tests_skipped = true;
            return Ok(());
        }
        let max = match kind {
            TestKind::Short => self.owner.cfg.short_max,
            TestKind::Long => self.owner.cfg.long_max,
        };
        let before = self.fresh_reading();
        let newest_before = before.as_ref().and_then(|h| h.tests.log.first().cloned());
        let hours_now = before
            .as_ref()
            .and_then(|h| h.smart.power_on_hours)
            .and_then(|h| u32::try_from(h).ok())
            .unwrap_or(0);
        let mut seen_running = false;
        // a run resumed in this phase: its test may have ended meanwhile, or still run
        let resumed = match (self.p.test_started_hours, before.as_ref()) {
            (Some(h), Some(b)) if !b.tests.running => b
                .tests
                .finished_since(kind, h)
                .map(|e| (h, Some(e.outcome))),
            (Some(h), Some(b)) if b.tests.running => {
                seen_running = true;
                Some((h, None))
            }
            _ => None,
        };
        let started_hours = match resumed {
            Some((_, Some(outcome))) => {
                self.test_ended(kind, Some(outcome));
                return Ok(());
            }
            Some((h, None)) => h,
            None => {
                self.p.test_started_hours = Some(hours_now);
                self.persist();
                self.request(HealthRequest::SelfTest {
                    label: self.disk.label.clone(),
                    kind: Some(kind),
                });
                hours_now
            }
        };
        let started = Instant::now();
        let outcome = loop {
            if self.aborted() {
                return Err(End::Abort);
            }
            std::thread::sleep(self.owner.cfg.poll);
            if let Some(h) = self.fresh_reading() {
                if h.tests.running {
                    seen_running = true;
                    if let Some(left) = h.tests.remaining_pct {
                        self.p.phase_permille = u32::from(100u8.saturating_sub(left)) * 10;
                        self.publish();
                    }
                }
                let changed = seen_running || h.tests.log.first() != newest_before.as_ref();
                if !h.tests.running && changed {
                    if let Some(e) = h.tests.finished_since(kind, started_hours) {
                        break Some(e.outcome);
                    }
                }
            }
            if started.elapsed() >= max {
                crate::event!(
                    log::Level::Warn,
                    "burnin",
                    "{}: the {kind:?} self-test did not end within {} min",
                    self.disk.label,
                    max.as_secs() / 60
                );
                break None;
            }
        };
        self.test_ended(kind, outcome);
        Ok(())
    }

    fn test_ended(&mut self, kind: TestKind, outcome: Option<TestOutcome>) {
        match kind {
            TestKind::Short => self.p.short_test = outcome,
            TestKind::Long => self.p.long_test = outcome,
        }
        self.p.test_started_hours = None;
    }

    /// Fills the free space, less the reserve, with pattern files, each synced when written.
    fn write_pass(&mut self) -> Result<(), End> {
        let cfg = self.owner.cfg.clone();
        let dir = self.dir();
        std::fs::create_dir_all(&dir).map_err(|e| End::Fail(format!("{}: {e}", dir.display())))?;
        if self.p.target == 0 {
            let (avail, total) = fs_space(&self.disk.dir)
                .map_err(|e| End::Fail(format!("the free space is unknown ({e})")))?;
            let Some(target) = write_target(&cfg, avail, total) else {
                return Err(End::Fail("the disk has no free space to write".into()));
            };
            self.p.target = target;
            self.persist();
        }
        let io = cfg.io();
        let file = cfg.file();
        let target = self.p.target;
        let files = target.div_ceil(file);
        // a file cut off by a restart is written again whole
        let first = self.p.written / file;
        self.p.written = first.saturating_mul(file).min(target);
        let mut buf = Aligned::new(io);
        let seed = seed_of(&self.p.run_id);
        let label = self.disk.label.clone();
        let started = Instant::now();
        let mut session = 0u64;
        'files: for n in first..files {
            let base = n.saturating_mul(file);
            let len = file.min(target.saturating_sub(base));
            let path = dir.join(pattern_name(n));
            let f = match open_pattern(&path, true, cfg.direct) {
                Ok(f) => f,
                Err(e) => {
                    self.p.write_errors += 1;
                    return Err(End::Fail(format!("{}: {e}", path.display())));
                }
            };
            let mut off = 0u64;
            while off < len {
                if self.aborted() {
                    return Err(End::Abort);
                }
                if let Some(wait) = self.owner.faults.io_delay(&label) {
                    std::thread::sleep(wait);
                }
                let chunk = usize::try_from(len - off).unwrap_or(io).min(io);
                let b = buf.slice(chunk);
                fill(seed, base + off, b);
                let res = match self.owner.faults.write_error(&label) {
                    Some(e) => Err(e),
                    None => write_all_at(&f, off, b),
                };
                match res {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::StorageFull => {
                        // the file system filled up sooner than it said: the pass ends here,
                        // and the coverage check judges what it reached
                        crate::event!(
                            log::Level::Warn,
                            "burnin",
                            "{label}: the file system was full after {} of {} bytes",
                            self.p.written,
                            target
                        );
                        break 'files;
                    }
                    Err(e) => {
                        self.p.write_errors += 1;
                        return Err(End::Fail(format!(
                            "a write at byte {} of the pass failed ({e})",
                            base + off
                        )));
                    }
                }
                let step = chunk as u64;
                off += step;
                session += step;
                self.p.written += step;
                self.p.phase_permille = permille(self.p.written, target);
                self.publish();
            }
            if let Err(e) = f.sync_data() {
                self.p.write_errors += 1;
                return Err(End::Fail(format!(
                    "syncing {} failed ({e})",
                    path.display()
                )));
            }
            self.persist();
        }
        self.p.write_mbps = rate(session, started.elapsed());
        Ok(())
    }

    /// Reads back what the write pass wrote, compares every 4 KiB sector and times every read,
    /// then removes the pattern files.
    fn read_pass(&mut self) -> Result<(), End> {
        let cfg = self.owner.cfg.clone();
        let dir = self.dir();
        let io = cfg.io();
        let file = cfg.file();
        let written = self.p.written;
        let files = written.div_ceil(file);
        let first = self.p.verified / file;
        self.p.verified = first.saturating_mul(file).min(written);
        let mut buf = Aligned::new(io);
        let seed = seed_of(&self.p.run_id);
        let label = self.disk.label.clone();
        let started = Instant::now();
        let mut session = 0u64;
        for n in first..files {
            let base = n.saturating_mul(file);
            let len = file.min(written.saturating_sub(base));
            let path = dir.join(pattern_name(n));
            let f = match open_pattern(&path, false, cfg.direct) {
                Ok(f) => Some(f),
                Err(e) => {
                    log::warn!(target: "azlin::burnin", "{label}: {}: {e}", path.display());
                    None
                }
            };
            let mut off = 0u64;
            while off < len {
                if self.aborted() {
                    return Err(End::Abort);
                }
                if let Some(wait) = self.owner.faults.io_delay(&label) {
                    std::thread::sleep(wait);
                }
                let chunk = usize::try_from(len - off).unwrap_or(io).min(io);
                let step = chunk as u64;
                let b = buf.slice(chunk);
                let t = Instant::now();
                let res = match (&f, self.owner.faults.read_error(&label)) {
                    (_, Some(e)) => Err(e),
                    (None, None) => Err(io::Error::new(io::ErrorKind::NotFound, "no file")),
                    (Some(f), None) => read_exact_at(f, off, b),
                };
                let ms = u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX);
                off += step;
                if let Err(e) = res {
                    self.p.read_errors += 1;
                    if self.p.read_errors <= 3 {
                        log::warn!(target: "azlin::burnin", "{label}: a read at byte {} of the pass failed ({e})", base + off - step);
                    }
                    continue;
                }
                if self.owner.faults.take_bitflip(&label) {
                    if let Some(x) = b.get_mut(chunk / 2) {
                        *x ^= 0x01;
                    }
                }
                if ms > SLOW_READ_MS.get() {
                    self.p.slow_reads += 1;
                }
                self.p.max_read_ms = self.p.max_read_ms.max(ms);
                self.p.mismatches += compare(seed, base + off - step, b).bad_sectors;
                self.p.verified += step;
                session += step;
                self.p.phase_permille = permille(self.p.verified, written);
                self.publish();
            }
            self.persist();
        }
        self.p.read_mbps = rate(session, started.elapsed());
        remove_pattern_files(&dir);
        Ok(())
    }

    /// The SMART reading after and the verdict.
    fn compare(&mut self) -> Result<(), End> {
        let process_mode = self.owner.health.process_mode();
        self.p.smart_after = self.fresh_reading().map(|h| h.smart);
        let siblings = self.owner.sibling_rates(&self.disk.model, &self.disk.label);
        let facts = Facts::of(&self.p, siblings, process_mode);
        match judge(&facts) {
            Ok(()) => self.finish(BurnInResult::Passed, String::new()),
            Err(why) => self.finish(BurnInResult::Failed, why),
        }
        Ok(())
    }

    /// Ends the run: the signed record waits on the disk for Turso, a passed run leaves the
    /// marker, the state says done.
    fn finish(&mut self, result: BurnInResult, reason: String) {
        let label = self.disk.label.clone();
        if result != BurnInResult::Passed {
            remove_pattern_files(&self.dir());
        }
        self.p.result = Some(result);
        self.p.reason = reason.clone();
        self.p.phase = Phase::Done;
        self.p.phase_permille = 1000;
        self.publish();
        let record = BurnInRecord {
            serial: self.disk.serial.clone(),
            tag: self.disk.tag.clone(),
            model: self.disk.model.clone(),
            capacity_bytes: self.disk.capacity_bytes,
            node_id: self.owner.node_id,
            run_id: self.p.run_id.clone(),
            started_at: self.p.started_at,
            finished_at: now(),
            result,
            smart_before: self.p.smart_before.clone().unwrap_or_default(),
            smart_after: self.p.smart_after.clone().unwrap_or_default(),
            reason: reason.clone(),
        };
        let marker = Marker::new(record, &self.owner.keys);
        let waiting = RunRecord {
            record: marker.record.clone(),
            sig: marker.sig.clone(),
        };
        let path = self
            .dir()
            .join(format!("{RECORD_PREFIX}{}.json", self.p.run_id));
        let kept = serde_json::to_vec_pretty(&waiting)
            .map_err(io::Error::other)
            .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b));
        if let Err(e) = kept {
            crate::event!(
                log::Level::Error,
                "burnin",
                "{label}: the record of burn-in {} could not be kept ({e}); it is not reported",
                self.p.run_id
            );
        }
        if result == BurnInResult::Passed {
            let written = serde_json::to_vec_pretty(&marker)
                .map_err(io::Error::other)
                .and_then(|b| {
                    crate::util::durable::DurableFile::new(self.disk.dir.join(MARKER_FILE))
                        .replace(&b)
                });
            if let Err(e) = written {
                crate::event!(
                    log::Level::Error,
                    "burnin",
                    "{label}: burn-in {} passed, but its marker could not be written ({e}); the node takes no shards on it",
                    self.p.run_id
                );
            }
        }
        self.persist();
        match result {
            BurnInResult::Passed => super::status::status_event(
                azlin_proto::events::EventKind::Burnin,
                format!(
                    "{label} (disk {}): burn-in {} passed (writes {} MB/s, reads {} MB/s)",
                    self.disk.tag,
                    self.p.run_id,
                    self.p.write_mbps.unwrap_or(0),
                    self.p.read_mbps.unwrap_or(0)
                ),
            ),
            BurnInResult::Failed => crate::event!(
                log::Level::Error,
                "burnin",
                "{label} (disk {}): burn-in {} failed: {reason}",
                self.disk.tag,
                self.p.run_id
            ),
            BurnInResult::Aborted => crate::event!(
                log::Level::Warn,
                "burnin",
                "{label} (disk {}): burn-in {} aborted",
                self.disk.tag,
                self.p.run_id
            ),
        }
    }
}

/// A buffer whose usable part starts on a 4 KiB boundary, as O_DIRECT needs (without unsafe:
/// a little more is allocated and the slice starts inside it).
struct Aligned {
    buf: Vec<u8>,
    skew: usize,
    len: usize,
}

impl Aligned {
    fn new(len: usize) -> Aligned {
        let buf = vec![0u8; len + ALIGN - 1];
        let skew = (ALIGN - (buf.as_ptr() as usize % ALIGN)) % ALIGN;
        Aligned { buf, skew, len }
    }

    /// The first `n` bytes of the aligned part (at most its length).
    fn slice(&mut self, n: usize) -> &mut [u8] {
        let end = self.skew + n.min(self.len);
        self.buf.get_mut(self.skew..end).unwrap_or(&mut [])
    }
}

fn pattern_name(n: u64) -> String {
    format!("p{n:06}.dat")
}

/// Removes the pattern files of a run (`p*.dat`), keeping the state and the records.
fn remove_pattern_files(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('p') && name.ends_with(".dat") {
            if let Err(err) = std::fs::remove_file(e.path()) {
                log::warn!(target: "azlin::burnin", "{}: {err}", e.path().display());
            }
        }
    }
}

/// What the write pass fills on a file system with `avail` of `total` bytes free: the free space
/// less the reserve the node's own files keep (at least `reserve_min`, and `reserve_permille` of
/// the file system: on the disk that holds the metadata group, meta.db and raft.db grow into it),
/// at most `max_bytes`, aligned. None when nothing is left to write.
pub fn write_target(cfg: &Config, avail: u64, total: u64) -> Option<u64> {
    let reserve = cfg
        .reserve_min
        .max(total / 1000 * cfg.reserve_permille.min(1000));
    let mut target = avail.saturating_sub(reserve);
    if let Some(m) = cfg.max_bytes {
        target = target.min(m);
    }
    target = target / ALIGN as u64 * ALIGN as u64;
    (target > 0).then_some(target)
}

/// Opens a pattern file to write (created, emptied) or to read, past the page cache when
/// `direct` and the file system allows it.
fn open_pattern(path: &Path, write: bool, direct: bool) -> io::Result<File> {
    let mut o = OpenOptions::new();
    if write {
        o.write(true).create(true).truncate(true);
    } else {
        o.read(true);
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        let flags = if direct {
            OFlags::NOFOLLOW | OFlags::DIRECT
        } else {
            OFlags::NOFOLLOW
        };
        o.custom_flags(safe_fs::open_flags(flags));
        match o.open(path) {
            Ok(f) => return Ok(f),
            Err(e)
                if direct && e.raw_os_error() == Some(rustix::io::Errno::INVAL.raw_os_error()) =>
            {
                log::warn!(target: "azlin::burnin", "{}: O_DIRECT refused; going through the page cache", path.display());
                o.custom_flags(safe_fs::open_flags(OFlags::NOFOLLOW));
            }
            Err(e) => return Err(e),
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = direct;
    o.open(path)
}

/// The bytes available to s3d and the size of the file system at `dir`.
#[cfg(unix)]
fn fs_space(dir: &Path) -> io::Result<(u64, u64)> {
    let st = rustix::fs::statvfs(dir).map_err(io::Error::from)?;
    let unit = st.f_frsize;
    Ok((
        st.f_bavail.saturating_mul(unit),
        st.f_blocks.saturating_mul(unit),
    ))
}

/// Without statvfs, a disk is only ever a process-mode directory, and its size is the one the
/// dev stack gives it (as `store::fs_usage` counts it).
#[cfg(not(unix))]
fn fs_space(dir: &Path) -> io::Result<(u64, u64)> {
    let total = super::store::disk_total(dir).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "this system has no statvfs, and node.toml [dev] disk_total_bytes is not set",
        )
    })?;
    let used = super::store::dir_size(dir);
    Ok((total.saturating_sub(used), total))
}

fn permille(part: u64, whole: u64) -> u32 {
    if whole == 0 {
        return 0;
    }
    u32::try_from(u128::from(part) * 1000 / u128::from(whole))
        .unwrap_or(1000)
        .min(1000)
}

/// MB/s (10^6 bytes) of `bytes` over `took`; None for nothing.
fn rate(bytes: u64, took: Duration) -> Option<u32> {
    let us = took.as_micros();
    if bytes == 0 || us == 0 {
        return None;
    }
    u32::try_from(u128::from(bytes) / us).ok()
}

/// The run's state on the disk at `dir`.
fn read_state(dir: &Path) -> Result<Option<RunFile>, String> {
    let path = dir.join(BURNIN_DIR).join(STATE_FILE);
    match safe_fs::read_regular(&path, FILE_MAX_BYTES) {
        Ok(b) => serde_json::from_slice::<RunFile>(&b)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The last run on the disk at `dir`, as its state says.
pub fn last_run(dir: &Path) -> Option<Progress> {
    read_state(dir).ok().flatten().map(|f| f.progress)
}

/// The marker on the disk mounted at `dir`; None when there is none.
pub fn read_marker(dir: &Path) -> Result<Option<Marker>, String> {
    let path = dir.join(MARKER_FILE);
    let cap = u64::try_from(MARKER_MAX_BYTES.to_usize()).unwrap_or(u64::MAX);
    match safe_fs::read_regular(&path, cap) {
        Ok(b) => Marker::parse(&b).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Why the disk mounted at `dir` may take no shards on this node (`node_id`, its key
/// `sign_pubkey`): no marker, an unreadable one, or one that is not this node's passed run for
/// the disk's `tag`. None when the marker counts.
pub fn marker_refusal(dir: &Path, node_id: u64, tag: &str, sign_pubkey: &str) -> Option<String> {
    match read_marker(dir) {
        Ok(Some(m)) => m
            .check(node_id, tag, sign_pubkey)
            .err()
            .map(|e| format!("its burn-in marker does not count: {e}")),
        Ok(None) => Some(
            "this node has not burned it in (no burn-in marker): run `azctl disk burnin`".into(),
        ),
        Err(e) => Some(format!("its burn-in marker cannot be read: {e}")),
    }
}

/// The records on the disk at `dir` that wait for Turso, with their files.
pub fn pending_records(dir: &Path) -> Vec<(PathBuf, RunRecord)> {
    let Ok(rd) = std::fs::read_dir(dir.join(BURNIN_DIR)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        if out.len() >= MAX_PENDING {
            break;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with(RECORD_PREFIX) || !name.ends_with(".json") {
            continue;
        }
        let path = e.path();
        match safe_fs::read_regular(&path, FILE_MAX_BYTES)
            .map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice::<RunRecord>(&b).map_err(|e| e.to_string()))
        {
            Ok(r) => out.push((path, r)),
            Err(err) => {
                log::warn!(target: "azlin::burnin", "{}: {err}", path.display());
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "burnin_tests.rs"]
mod tests;
