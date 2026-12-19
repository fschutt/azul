use super::*;

fn prices() -> Prices {
    Prices {
        classes: vec![
            ClassPrice { class: "linux-x86-64".into(), nanos_per_cpu_s: 10_000 },
            ClassPrice { class: "linux-arm64".into(), nanos_per_cpu_s: 6_000 },
        ],
        egress_micros_per_gib: 20_000,
        storage_micros_per_gib_month: 30_000,
        min_hold_cpu_s: 60,
    }
}

#[test]
fn a_run_costs_cpu_seconds_times_price_plus_egress() {
    let p = prices();
    // 600 CPU-s x 10 micro = 6000 micro; 1 GiB egress = 20000 micro.
    assert_eq!(p.run_cost("linux-x86-64", 600, 1 << 30), Some(Micros(26_000)));
    assert_eq!(p.run_cost("linux-x86-64", 1, 0), Some(Micros(10)));
    assert_eq!(p.run_cost("macos", 1, 0), None);
}

#[test]
fn a_fraction_of_a_micro_rounds_up() {
    let p = Prices { classes: vec![ClassPrice { class: "c".into(), nanos_per_cpu_s: 1 }], ..prices() };
    assert_eq!(p.run_cost("c", 1, 0), Some(Micros(1)));
    assert_eq!(p.run_cost("c", 0, 1), Some(Micros(1)));
    assert_eq!(p.run_cost("c", 0, 0), Some(Micros(0)));
}

#[test]
fn the_smallest_hold_is_a_minute_on_the_cheapest_class() {
    assert_eq!(prices().min_hold(), Micros(360));
}

#[test]
fn a_cap_converts_to_the_cpu_seconds_it_buys() {
    let p = prices();
    assert_eq!(p.cpu_s_for("linux-x86-64", Micros(6_000)), Some(600));
    assert_eq!(p.cpu_s_for("linux-arm64", Micros(6_000)), Some(1000));
    assert_eq!(p.cpu_s_for("nope", Micros(1)), None);
}

#[test]
fn a_day_of_storage_is_a_share_of_the_month() {
    let p = prices();
    // 10 GiB x 0.03 a GiB-month = 0.30 a month; a 30-day month: 0.01 a day.
    assert_eq!(p.storage_day(10 << 30, 30), Micros(10_000));
    // One byte still costs one micro-unit.
    assert_eq!(p.storage_day(1, 31), Micros(1));
    assert_eq!(p.storage_day(0, 31), Micros(0));
}

#[test]
fn huge_inputs_saturate_instead_of_wrapping() {
    let p = Prices { classes: vec![ClassPrice { class: "c".into(), nanos_per_cpu_s: u64::MAX }], ..prices() };
    assert_eq!(p.run_cost("c", u64::MAX, 0), None);
    assert!(p.storage_day(u64::MAX, 1).0 > 0);
}
