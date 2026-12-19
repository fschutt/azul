//! The prediction of the peak RSS, the admission, the controller of the pool and the picker, on made-up hosts.

use super::*;
use crate::sched_psi::{Mem, Psi};

const GIB: u64 = 1024 * 1024;

fn key(step_cmd: u64) -> Key {
    Key { repo_job: 1, step_cmd, cache_bucket: 2, toolchain: 7 }
}

fn psi(some_avg10: f32, full_avg10: Option<f32>) -> Option<Psi> {
    Some(Psi { some_avg10, some_avg60: some_avg10, some_total_us: 0, full_avg10 })
}

fn pressure(cpu: f32, io: f32, mem_full: f32, steal: f32) -> Pressure {
    Pressure {
        cpu: psi(cpu, None),
        io: psi(io, Some(0.0)),
        memory: psi(mem_full, Some(mem_full)),
        steal_percent: Some(steal),
        mem: Some(Mem { total_kb: 16 * GIB, available_kb: 10 * GIB, swap_total_kb: 0, swap_free_kb: 0 }),
    }
}

#[test]
fn the_ewma_of_one_value_is_that_value() {
    let mut e = Ewma::default();
    e.update(100.0);
    assert_eq!((e.mean, e.var, e.max, e.n), (100.0, 0.0, 100.0, 1));
    assert_eq!(e.p95(), 100.0);
}

#[test]
fn the_p95_lies_above_the_mean_of_values_that_vary() {
    let mut e = Ewma::default();
    for x in [100.0, 140.0, 90.0, 130.0, 110.0] {
        e.update(x);
    }
    assert!(e.p95() > e.mean);
    assert!(e.p95() >= 140.0);
    assert!(e.mean > 90.0 && e.mean < 140.0);
}

#[test]
fn a_key_never_seen_gets_the_default_of_its_phase() {
    let stats = Stats::default();
    assert_eq!(stats.predict_rss_kb(&key(1), Phase::LinkMemHeavy), 3 * GIB);
    assert_eq!(stats.predict_rss_kb(&key(1), Phase::IoWait), 256 * 1024);
}

#[test]
fn a_key_seen_once_is_not_trusted_under_the_default() {
    let mut stats = Stats::default();
    stats.record(key(1), 100 * 1024);
    assert_eq!(stats.predict_rss_kb(&key(1), Phase::ParallelCpu), default_rss_kb(Phase::ParallelCpu));
    stats.record(key(1), 4 * GIB);
    // a jump this large widens the spread: the p95 lies at or above the largest peak
    assert!(stats.predict_rss_kb(&key(1), Phase::ParallelCpu) >= 4 * GIB);
}

#[test]
fn a_trusted_key_is_used_even_below_the_default() {
    let mut stats = Stats::default();
    for _ in 0..3 {
        stats.record(key(1), 200 * 1024);
    }
    assert_eq!(stats.predict_rss_kb(&key(1), Phase::LinkMemHeavy), 200 * 1024);
}

#[test]
fn a_new_cache_state_falls_back_to_the_command() {
    let mut stats = Stats::default();
    for _ in 0..3 {
        stats.record(key(5), 900 * 1024);
    }
    let cold = Key { cache_bucket: 0, ..key(5) };
    assert_eq!(stats.predict_rss_kb(&cold, Phase::ParallelCpu), 900 * 1024);
}

#[test]
fn a_job_is_admitted_while_the_memory_stays_under_the_share() {
    let config = Config::default();
    let host = Host { mem_total_kb: 16 * GIB, mem_used_kb: 10 * GIB, links_running: 0, mem_full_avg10: 0.0 };
    // 80 percent of 16 GiB is 12.8 GiB: 2.8 GiB of room
    assert_eq!(admit(&host, 2 * GIB, Phase::ParallelCpu, &config), Admit::Yes);
    match admit(&host, 3 * GIB, Phase::ParallelCpu, &config) {
        Admit::NoMemory { need_kb, room_kb } => {
            assert_eq!(need_kb, 3 * GIB);
            assert!(room_kb < 3 * GIB && room_kb > 2 * GIB);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn only_one_link_at_a_time_on_sixteen_gib() {
    let config = Config::default();
    let host = Host { mem_total_kb: 16 * GIB, mem_used_kb: GIB, links_running: 1, mem_full_avg10: 0.0 };
    assert_eq!(admit(&host, GIB, Phase::LinkMemHeavy, &config), Admit::NoLinkSlot);
    assert_eq!(admit(&host, GIB, Phase::ParallelCpu, &config), Admit::Yes);
}

#[test]
fn nothing_starts_while_the_memory_stalls() {
    let config = Config::default();
    let host = Host { mem_total_kb: 16 * GIB, mem_used_kb: GIB, links_running: 0, mem_full_avg10: 2.0 };
    assert_eq!(admit(&host, 1024, Phase::IoWait, &config), Admit::MemoryStalls);
}

#[test]
fn the_host_is_read_from_the_pressure() {
    let host = Host::of(&pressure(0.0, 0.0, 1.5, 0.0), 2).unwrap();
    assert_eq!(host.mem_used_kb, 6 * GIB);
    assert_eq!(host.links_running, 2);
    assert_eq!(host.mem_full_avg10, 1.5);
    assert_eq!(Host::of(&Pressure::default(), 0), None);
}

#[test]
fn the_pool_grows_by_one_token_while_the_cpu_waits_little() {
    let config = Config { cap_max_milli: 3000, ..Config::default() };
    let mut aimd = Aimd::new(&config);
    assert_eq!(aimd.step(&pressure(5.0, 0.0, 0.0, 0.0), 8, &config), Move::Grow);
    assert_eq!(aimd.cap_milli, 1125);
}

#[test]
fn the_pool_shrinks_by_a_quarter_under_pressure_or_steal_and_keeps_its_floor() {
    let config = Config { cap_start_milli: 2000, ..Config::default() };
    let mut aimd = Aimd::new(&config);
    assert_eq!(aimd.step(&pressure(80.0, 0.0, 0.0, 0.0), 8, &config), Move::Shrink);
    assert_eq!(aimd.cap_milli, 1500);
    assert_eq!(aimd.step(&pressure(5.0, 0.0, 0.0, 20.0), 8, &config), Move::Shrink);
    assert_eq!(aimd.cap_milli, 1125);
    assert_eq!(aimd.step(&pressure(5.0, 50.0, 0.0, 0.0), 8, &config), Move::Shrink);
    assert_eq!(aimd.cap_milli, 1000);
}

#[test]
fn a_middling_pressure_holds_and_a_host_without_psi_holds() {
    let config = Config::default();
    let mut aimd = Aimd::new(&config);
    assert_eq!(aimd.step(&pressure(30.0, 0.0, 0.0, 0.0), 8, &config), Move::Hold);
    assert_eq!(aimd.step(&Pressure::default(), 8, &config), Move::Hold);
    assert_eq!(aimd.cap_milli, 1000);
}

#[test]
fn a_hard_memory_stall_suspends() {
    let config = Config { cap_start_milli: 2000, ..Config::default() };
    let mut aimd = Aimd::new(&config);
    assert_eq!(aimd.step(&pressure(5.0, 0.0, 6.0, 0.0), 8, &config), Move::Suspend);
    assert_eq!(aimd.cap_milli, 1500);
}

#[test]
fn the_fast_lane_goes_first() {
    let config = Config::default();
    let jobs = [
        Candidate { phase: Phase::ParallelCpu, wall_p50_s: 600, need_kb: GIB },
        Candidate { phase: Phase::LinkMemHeavy, wall_p50_s: 30, need_kb: GIB },
        Candidate { phase: Phase::IoWait, wall_p50_s: 45, need_kb: GIB },
    ];
    assert_eq!(pick(&jobs, 90.0, &config), Some(1));
}

#[test]
fn the_phase_fits_the_cpu() {
    let config = Config::default();
    let jobs = [
        Candidate { phase: Phase::ParallelCpu, wall_p50_s: 600, need_kb: GIB },
        Candidate { phase: Phase::IoWait, wall_p50_s: 900, need_kb: GIB },
        Candidate { phase: Phase::LinkMemHeavy, wall_p50_s: 100, need_kb: GIB },
    ];
    // the CPU waits: the I/O job
    assert_eq!(pick(&jobs, 70.0, &config), Some(1));
    // the CPU is free: the parallel job
    assert_eq!(pick(&jobs, 2.0, &config), Some(0));
    assert_eq!(pick(&[], 2.0, &config), None);
}
