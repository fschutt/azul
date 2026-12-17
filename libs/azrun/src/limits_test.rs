use super::*;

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
    let error = limits.set("port-first", "30000").unwrap_err();
    assert!(error.contains("port-last"), "{error}");
}

#[test]
fn the_restart_waits_double_up_to_a_minute_and_stay_there() {
    let limits = Limits::default();
    let waits: Vec<u64> = (1..=8).map(|failure| limits.restart_wait(failure)).collect();
    assert_eq!(waits, [1, 2, 4, 8, 16, 60, 60, 60]);
    assert_eq!(limits.restart_wait(0), 1);
}
