//! The switch and the numbers of `[sched]`.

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
