//! The files of `/proc` as a Linux 6.8 kernel writes them, and a sampler over text that changes between two looks.

use std::{cell::RefCell, collections::BTreeMap};

use super::*;

static CPU: &str = "some avg10=12.50 avg60=8.00 avg300=2.10 total=123456789\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
static CPU_OLD_KERNEL: &str = "some avg10=1.00 avg60=0.50 avg300=0.10 total=42\n";
static MEMORY: &str = "some avg10=3.00 avg60=1.00 avg300=0.20 total=900\nfull avg10=1.50 avg60=0.40 avg300=0.05 total=300\n";
static MEMINFO: &str = "MemTotal:       16351232 kB\nMemFree:         1000000 kB\nMemAvailable:    6000000 kB\nSwapTotal:       4194300 kB\nSwapFree:        4000000 kB\n";

#[test]
fn a_pressure_file_is_read_with_both_lines() {
    let psi = parse_psi(CPU).unwrap();
    assert_eq!(psi.some_avg10, 12.5);
    assert_eq!(psi.some_avg60, 8.0);
    assert_eq!(psi.some_total_us, 123_456_789);
    assert_eq!(psi.full_avg10, Some(0.0));
    assert_eq!(parse_psi(MEMORY).unwrap().full_avg10, Some(1.5));
}

#[test]
fn an_older_kernel_writes_no_full_line_for_the_cpu() {
    assert_eq!(parse_psi(CPU_OLD_KERNEL).unwrap().full_avg10, None);
}

#[test]
fn text_that_is_no_pressure_file_is_none() {
    assert_eq!(parse_psi(""), None);
    assert_eq!(parse_psi("some avg10=x avg60=1 total=1\n"), None);
    assert_eq!(parse_psi("full avg10=1.00 avg60=1.00 avg300=0 total=1\n"), None);
}

#[test]
fn the_cpu_line_counts_steal_and_leaves_out_guest_time() {
    let stat = "cpu  100 0 50 800 20 0 5 25 999 999\ncpu0 1 2 3 4\nintr 1\n";
    let times = parse_cpu(stat).unwrap();
    assert_eq!(times, CpuTimes { total: 1000, idle: 820, steal: 25 });
    assert_eq!(parse_cpu("cpu0 1 2 3 4\n"), None);
    assert_eq!(parse_cpu("cpu  1 2\n"), None);
}

#[test]
fn steal_is_the_share_between_two_looks() {
    let before = CpuTimes { total: 1000, idle: 500, steal: 10 };
    let now = CpuTimes { total: 2000, idle: 900, steal: 60 };
    assert_eq!(steal_percent(before, now), Some(5.0));
    assert_eq!(steal_percent(now, now), None);
    // counters that went back (a new boot) give nothing
    assert_eq!(steal_percent(now, before), None);
}

#[test]
fn meminfo_gives_the_memory_in_use() {
    let mem = parse_meminfo(MEMINFO).unwrap();
    assert_eq!(mem.total_kb, 16_351_232);
    assert_eq!(mem.used_kb(), 10_351_232);
    assert_eq!(mem.swap_free_kb, 4_000_000);
    assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
}

/// Files of a made-up `/proc`, changed by the test between two looks.
struct Files(RefCell<BTreeMap<String, String>>);

impl Source for &Files {
    fn read(&self, path: &str) -> Option<String> {
        self.0.borrow().get(path).cloned()
    }
}

#[test]
fn the_sampler_gives_the_steal_from_the_second_look_on() {
    let files = Files(RefCell::new(BTreeMap::new()));
    files.0.borrow_mut().insert("/proc/pressure/cpu".into(), CPU.into());
    files.0.borrow_mut().insert("/proc/pressure/memory".into(), MEMORY.into());
    files.0.borrow_mut().insert("/proc/meminfo".into(), MEMINFO.into());
    files.0.borrow_mut().insert("/proc/stat".into(), "cpu  100 0 0 900 0 0 0 0 0 0\n".into());
    let mut sampler = HostSampler::new(&files);
    let first = sampler.sample();
    assert!(first.usable());
    assert_eq!(first.steal_percent, None);
    assert_eq!(first.io, None);
    files.0.borrow_mut().insert("/proc/stat".into(), "cpu  200 0 0 1700 0 0 0 100 0 0\n".into());
    let second = sampler.sample();
    assert_eq!(second.steal_percent, Some(10.0));
    assert_eq!(second.memory.unwrap().full_avg10, Some(1.5));
}

#[test]
fn a_host_without_pressure_files_is_not_usable() {
    let files = Files(RefCell::new(BTreeMap::new()));
    files.0.borrow_mut().insert("/proc/meminfo".into(), MEMINFO.into());
    let mut sampler = HostSampler::new(&files);
    assert!(!sampler.sample().usable());
}
