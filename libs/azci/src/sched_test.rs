//! The switch and the numbers of `[sched]`.

use std::{cell::RefCell, collections::BTreeMap};

use super::*;
use crate::scratch::Scratch;

#[test]
fn the_switch_is_off_by_default() {
    let config = Config::default();
    assert!(!config.on);
    assert_eq!(config.cap_start_milli, 1000);
}

#[test]
fn a_file_without_the_table_changes_nothing() {
    let mut config = Config::default();
    config.apply("[metrics]\noff = true\n", "ci.toml");
    assert_eq!(config, Config::default());
}

#[test]
fn the_table_switches_it_on_and_sets_the_numbers() {
    let mut config = Config::default();
    config.apply("[sched]\non = true\ncap_max_milli = 1500\nmem_percent = 85\nmax_link_jobs = 2\n", "ci.toml");
    assert!(config.on);
    assert_eq!(config.cap_max_milli, 1500);
    assert_eq!(config.mem_percent, 85);
    assert_eq!(config.max_link_jobs, 2);
}

#[test]
fn a_number_out_of_range_is_brought_into_it() {
    let mut config = Config::default();
    config.apply("[sched]\nmem_percent = 120\nema_ms = -5\n", "ci.toml");
    assert_eq!(config.mem_percent, 95);
    assert_eq!(config.ema_ms, 50);
}

#[test]
fn the_floor_never_passes_the_ceiling_and_the_start_lies_between() {
    let mut config = Config::default();
    config.apply("[sched]\ncap_min_milli = 3000\ncap_max_milli = 1500\ncap_start_milli = 500\n", "ci.toml");
    assert_eq!((config.cap_min_milli, config.cap_max_milli, config.cap_start_milli), (1500, 1500, 1500));
}

#[test]
fn text_that_is_no_toml_is_left_alone() {
    let mut config = Config::default();
    config.apply("[sched\non = true", "ci.toml");
    assert_eq!(config, Config::default());
}

#[test]
fn the_link_jobs_follow_the_memory_when_not_named() {
    let config = Config::default();
    assert_eq!(config.link_jobs(8 * 1024 * 1024), 1);
    assert_eq!(config.link_jobs(16 * 1024 * 1024), 1);
    assert_eq!(config.link_jobs(32 * 1024 * 1024), 2);
    let named = Config { max_link_jobs: 3, ..Config::default() };
    assert_eq!(named.link_jobs(8 * 1024 * 1024), 3);
}

#[test]
fn only_the_file_of_the_machine_is_read() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-sched-load-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".azlin")).unwrap();
    let root = Scratch::new(root);
    // a repository's file next to it does not switch it on
    fs::write(root.join(".azlin/ci.toml"), "[sched]\non = true\n").unwrap();
    assert!(!Config::load(&root).on);
    fs::write(root.join("ci.toml"), "[sched]\non = true\n").unwrap();
    assert!(Config::load(&root).on);
}

#[test]
fn a_job_takes_the_pool_only_with_the_switch_on() {
    let off = Config::default();
    let on = Config { on: true, ..Config::default() };
    assert_eq!(jobserver_for_job(&off, Some("fifo:/var/azci/sched/jobserver.fifo")), None);
    assert_eq!(jobserver_for_job(&on, Some("fifo:/var/azci/sched/jobserver.fifo")).as_deref(), Some("fifo:/var/azci/sched/jobserver.fifo"));
    assert_eq!(jobserver_for_job(&on, None), None);
    assert_eq!(jobserver_for_job(&on, Some("3,4")), None);
    assert_eq!(jobserver_for_job(&on, Some("fifo:relative/path")), None);
}

/// A made-up `/proc` whose CPU pressure the test sets.
struct Host(RefCell<BTreeMap<String, String>>);

impl Host {
    fn new(cpu_some: f32) -> Host {
        let host = Host(RefCell::new(BTreeMap::new()));
        host.set_cpu(cpu_some);
        host.0.borrow_mut().insert("/proc/meminfo".into(), "MemTotal: 16000000 kB\nMemAvailable: 12000000 kB\n".into());
        host.0.borrow_mut().insert("/proc/stat".into(), "cpu  100 0 0 900 0 0 0 0 0 0\n".into());
        host
    }

    fn set_cpu(&self, some: f32) {
        self.0.borrow_mut().insert("/proc/pressure/cpu".into(), format!("some avg10={some:.2} avg60=0.00 avg300=0.00 total=1\n"));
    }
}

impl crate::sched_psi::Source for &Host {
    fn read(&self, path: &str) -> Option<String> {
        self.0.borrow().get(path).cloned()
    }
}

#[test]
fn a_host_without_pressure_keeps_the_fixed_slots() {
    let empty = Host(RefCell::new(BTreeMap::new()));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-sched-nopsi-{}", std::process::id()));
    assert!(HostSched::start(&dir, 8, &empty, &Config::default()).is_err());
    assert!(!dir.exists());
}

#[cfg(unix)]
#[test]
fn the_pool_follows_the_pressure_and_the_running_jobs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-sched-host-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let root = Scratch::new(root);
    let host = Host::new(5.0);
    let config = Config { on: true, cap_max_milli: 2000, ..Config::default() };
    let mut sched = HostSched::start(&root.join("sched"), 8, &host, &config).unwrap();
    assert_eq!(sched.in_pool(), 8);
    assert!(sched.auth().starts_with("fifo:/") && sched.auth().ends_with("/sched/jobserver.fifo"));
    // two jobs run, the CPU waits little: one token's worth more, less the two implicit tokens
    sched.tick(2, 1_000, &config);
    assert_eq!(sched.cap_milli(), 1125);
    assert_eq!(sched.in_pool(), 7);
    // within the sample period nothing is looked at
    sched.tick(2, 1_100, &config);
    assert_eq!(sched.cap_milli(), 1125);
    // the CPU stalls: a quarter less, kept at the floor
    host.set_cpu(90.0);
    sched.tick(2, 2_000, &config);
    assert_eq!(sched.cap_milli(), 1000);
    assert_eq!(sched.in_pool(), 6);
    // no job runs: the pool is filled anew to the cores times the cap
    sched.tick(0, 3_000, &config);
    assert_eq!(sched.in_pool(), 8);
}
