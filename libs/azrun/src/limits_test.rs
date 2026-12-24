use super::*;
use crate::unit::{FILES_OF_A_CONNECTION, UNIT_OPEN_FILES};

#[test]
fn a_setting_is_set_inside_its_range_and_refused_outside_it() {
    let mut limits = Limits::default();
    limits.set("instances", "8").unwrap();
    limits.set("idle-minutes", "30").unwrap();
    assert_eq!((limits.instances, limits.idle_minutes), (8, 30));
    for (name, value) in [("instances", "0"), ("instances", "999"), ("connections", "x"), ("head-bytes", "10"), ("nonsense", "1")] {
        let error = limits.set(name, value).unwrap_err();
        assert!(error.contains(name), "{error}");
    }
}

#[test]
fn the_first_port_stays_below_the_last() {
    let mut limits = Limits::default();
    limits.set("port-first", "30200").unwrap();
    let error = limits.check().unwrap_err();
    assert!(error.contains("port-first 30200 is above port-last"), "{error}");
    // The end of the range stands behind its beginning on the line.
    limits.set("port-last", "30219").unwrap();
    assert_eq!(limits.check(), Ok(()));
}

#[test]
fn the_restart_waits_double_up_to_a_minute_and_stay_there() {
    let limits = Limits::default();
    let waits: Vec<u64> = (1..=8).map(|failure| limits.restart_wait(failure)).collect();
    assert_eq!(waits, [1, 2, 4, 8, 16, 60, 60, 60]);
    assert_eq!(limits.restart_wait(0), 1);
}

/// Who waits for one site, of both kinds, and who is served by its processes: all of them have a place, and so has every other site.
#[test]
fn the_share_of_a_site_holds_its_queues_and_its_processes() {
    let limits = Limits::default();
    let queue = azlin_sdt::sitemeta_run::RunLimits::default().queue as usize;
    assert!(queue * (crate::forward::PERSONS + 1) + limits.workers <= limits.share_of_a_site(), "{}", limits.share_of_a_site());
    assert!(limits.share_of_a_site() * limits.instances + limits.start_waiting <= limits.connections);
    assert_eq!((limits.share_of_a_site(), Limits { connections: 2, instances: 4, ..limits }.share_of_a_site()), (200, 1));
}

/// Every connection that the settings allow has its files. With the 1024 of a system the default would run out of them.
#[test]
fn the_unit_lets_the_runner_open_the_files_of_all_its_connections() {
    let files = |limits: &Limits| (limits.connections + limits.function_connections) * FILES_OF_A_CONNECTION;
    let mut most = Limits::default();
    assert!(files(&most) > 1024);
    most.set("connections", "4096").unwrap();
    most.set("function-connections", "4096").unwrap();
    // The rest is for the doors to the databases, the logs and the files of the apps.
    assert!(files(&most) as u64 <= UNIT_OPEN_FILES / 4 * 3);
}
