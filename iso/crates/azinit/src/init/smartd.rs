//! init's disk health reader: a thread that reads every data disk's SMART (or SAS log pages)
//! every 10 minutes and when s3d asks, starts and aborts self-tests on s3d's request, and leaves
//! one reading per disk in `s3d::health::HEALTH_DIR` for s3d.
//!
//! init knows the disks and when to ask. It does not ask itself: the commands and the reading of
//! what a disk answers are the work of `azinit disk`, one small program for each question
//! (`disk_program`). The thread waits for its answer, because a dying disk can hold a command in
//! the kernel for minutes: the main loop (reaping, restarts, the watchdog) never waits for a disk.
//! A stuck read shows in s3d as a reading that grows old.
//!
//! s3d's requests are files in its request directory (`s3d::health::HealthRequest`); the
//! reader acts only on the labels of data disks init mounted itself, so a request cannot point
//! it at the boot disk or at a path.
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
use std::path::Path;
use std::time::{Duration, Instant};

use super::disk_program::ask;
use crate::s3d::health::{HealthRequest, HEALTH_DIR};
use crate::{initlog, initwarn};

/// Every data disk is read this often without a request.
const EVERY: Duration = Duration::from_secs(600);
/// The request directory is looked at this often.
const LOOK: Duration = Duration::from_secs(5);
/// At most this many requests are taken per look.
const MAX_REQUESTS: usize = 64;

/// The data disks mounted now as (label, whole disk), from `/proc/self/mounts`. `whole` turns a
/// partition's name into its disk's (`sda3` -> `sda`).
pub fn data_disks(mounts: &str, whole: impl Fn(&str) -> String) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for target in super::parse::data_mounts(mounts) {
        let Some(src) = super::parse::mount_source(mounts, &target) else {
            continue;
        };
        let (Some(label), Some(dev)) = (target.strip_prefix("/data/"), src.strip_prefix("/dev/"))
        else {
            continue;
        };
        if dev.is_empty() || dev.contains('/') {
            continue;
        }
        out.insert(label.to_string(), whole(dev));
    }
    out
}

/// Starts the reader.
pub fn start() {
    let spawned = std::thread::Builder::new().name("smartd".into()).spawn(run);
    if let Err(e) = spawned {
        initwarn!("the disk health reader did not start: {e}; SMART stays unread");
    }
}

fn run() {
    let mut last_all: Option<Instant> = None;
    // the last error per disk, so a disk that keeps failing is one log line, not one every 10 min
    let mut errors: BTreeMap<String, Option<String>> = BTreeMap::new();
    loop {
        let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        let disks = data_disks(&mounts, super::disks::parent_disk);
        let mut want: Vec<String> = Vec::new();
        if last_all.is_none_or(|t| t.elapsed() >= EVERY) {
            last_all = Some(Instant::now());
            want.extend(disks.keys().cloned());
        }
        for r in take_requests() {
            let label = r.label().to_string();
            let Some(dev) = disks.get(&label) else {
                initwarn!(
                    "refused s3d's request {:?}: not a data disk init mounted",
                    r.file_name()
                );
                continue;
            };
            if let HealthRequest::SelfTest { kind, .. } = &r {
                let what = kind
                    .map(|k| format!("{k:?}"))
                    .unwrap_or_else(|| "abort".into());
                match ask::self_test(dev, *kind) {
                    Ok(()) => initlog!("{label} ({dev}): self-test {what} sent"),
                    Err(e) => initwarn!("{label} ({dev}): self-test {what}: {e}"),
                }
            }
            // a fresh reading shows the request's effect (a test running, a new log entry)
            if !want.contains(&label) {
                want.push(label);
            }
        }
        for label in want {
            let Some(dev) = disks.get(&label) else {
                continue;
            };
            let now = azlin_proto::units::UnixSecs::new(crate::util::now());
            let h = ask::health_of(dev, &label, now);
            let last = errors.entry(label.clone()).or_default();
            if *last != h.error {
                match &h.error {
                    Some(e) => initwarn!("{label} ({dev}): {e}"),
                    None if last.is_some() => initlog!("{label} ({dev}): SMART reads again"),
                    None => {}
                }
                *last = h.error.clone();
            }
            write(&label, &h);
        }
        std::thread::sleep(LOOK);
    }
}

/// Takes s3d's health requests out of its request directory (init's mount loop leaves them).
fn take_requests() -> Vec<HealthRequest> {
    take_requests_in(Path::new(crate::s3d::disks::REQUEST_DIR))
}

/// [`take_requests`] of the request directory `dir`.
pub(crate) fn take_requests_in(dir: &Path) -> Vec<HealthRequest> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten().take(MAX_REQUESTS * 4) {
        if out.len() >= MAX_REQUESTS {
            break;
        }
        let name = e.file_name().to_string_lossy().to_string();
        // a request still being written (its `.new`, renamed once synced) is not one yet
        if crate::util::durable::is_staging(&name) {
            continue;
        }
        let Some(r) = HealthRequest::parse(&name) else {
            continue;
        };
        if !super::parse::valid_data_label(r.label()) {
            initwarn!("refused s3d's request {name:?}: not a data disk's label");
        }
        // the name is all a request says; the file goes before it is acted on, so a request
        // that fails is not repeated forever
        if let Err(err) = std::fs::remove_file(e.path()) {
            initwarn!("{}: {err}; not acted on", e.path().display());
            continue;
        }
        if super::parse::valid_data_label(r.label()) {
            out.push(r);
        }
    }
    out
}

/// Leaves the reading for s3d: written whole (a temporary file renamed), readable by all, in
/// root's directory.
fn write(label: &str, h: &azlin_proto::disklife::health::DiskHealth) {
    write_in(Path::new(HEALTH_DIR), label, h);
}

/// [`write`] into the readings directory `dir`.
pub(crate) fn write_in(dir: &Path, label: &str, h: &azlin_proto::disklife::health::DiskHealth) {
    let path = dir.join(format!("{label}.json"));
    let res = serde_json::to_vec(h)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b));
    if let Err(e) = res {
        initwarn!("{}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_disks_are_the_azlin_data_mounts_by_label_with_their_whole_disk() {
        let mounts = "proc /proc proc rw 0 0\n\
                      /dev/sda3 /data/azlin-data0 xfs rw,noatime 0 0\n\
                      /dev/sdb /data/azlin-data1 xfs rw,noatime 0 0\n\
                      /dev/sdc /data/azlin-data2 xfs rw,noatime 0 0\n\
                      /dev/sdd /mnt/other xfs rw 0 0\n\
                      /dev/sde /data/not-ours xfs rw 0 0\n";
        let whole = |d: &str| d.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        let got = data_disks(mounts, whole);
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            vec![
                ("azlin-data0".to_string(), "sda".to_string()),
                ("azlin-data1".to_string(), "sdb".to_string()),
                ("azlin-data2".to_string(), "sdc".to_string()),
            ]
        );
    }

    #[test]
    fn a_mount_from_something_that_is_not_a_device_is_left_out() {
        let mounts =
            "tmpfs /data/azlin-data0 tmpfs rw 0 0\n/dev/sdb /data/azlin-data1 xfs rw 0 0\n";
        let got = data_disks(mounts, |d: &str| d.to_string());
        assert_eq!(got.len(), 1);
        assert_eq!(got.get("azlin-data1").map(String::as_str), Some("sdb"));
    }

    /// TESTREVIEW27 (DURABLE27): a health request s3d is still writing (its staging file, renamed
    /// once synced) parses as a request for a label that does not exist, and was refused and
    /// removed, which failed s3d's rename. Driven through the reader's own loop: it stays, and the
    /// whole request beside it is taken.
    #[test]
    fn the_health_request_loop_leaves_a_staged_request_alone() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("health-azlin-data1.0123456789abcdef.0.new");
        std::fs::write(&staged, b"").unwrap();
        let whole = dir.path().join("health-azlin-data2");
        std::fs::write(&whole, b"").unwrap();
        let got = take_requests_in(dir.path());
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].label(), "azlin-data2");
        assert!(staged.exists(), "a request still being written was taken");
        assert!(!whole.exists());
    }
}
