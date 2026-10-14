//! init's disk health reader: a thread that reads every data disk's SMART (or SAS log pages)
//! every 10 minutes and when s3d asks, starts and aborts self-tests on s3d's request, and leaves
//! one reading per disk in `s3d::health::HEALTH_DIR` for s3d.
//!
//! It lives in init because only init may talk to a disk's firmware (`CAP_SYS_RAWIO` and the
//! device nodes), and in a thread of its own because a dying disk can hold a command in the
//! kernel for minutes: the main loop (reaping, restarts, the watchdog) never waits for a disk.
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
    let _ = (mounts, whole);
    BTreeMap::new()
}

/// Starts the reader.
pub fn start() {
    let spawned = std::thread::Builder::new().name("smartd".into()).spawn(run);
    if let Err(e) = spawned {
        initwarn!("the disk health reader did not start: {e}; SMART stays unread");
    }
}

fn run() {
    let _ = (EVERY, LOOK, MAX_REQUESTS, HEALTH_DIR);
    let _: Option<HealthRequest> = None;
    let _: Option<Instant> = None;
    let _ = Path::new("");
    initlog!("the disk health reader is not built");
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
}
