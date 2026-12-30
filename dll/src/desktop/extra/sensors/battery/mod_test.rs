use std::time::{Duration, Instant};

use super::{reading_of_file, BatteryState, Monitor, ThermalState};

const LAPTOP: BatteryState = BatteryState {
    present: true,
    charging: false,
    level_percent: 23,
    low_power_mode: false,
    thermal: ThermalState::Nominal,
};

#[test]
fn a_battery_runs_low_only_off_its_charger_under_the_level() {
    assert!(LAPTOP.runs_low(30));
    assert!(!LAPTOP.runs_low(23), "23 is not under 23");
    assert!(
        !BatteryState {
            charging: true,
            ..LAPTOP
        }
        .runs_low(30),
        "on its charger"
    );
    assert!(
        !BatteryState {
            level_percent: BatteryState::LEVEL_UNKNOWN,
            ..LAPTOP
        }
        .runs_low(100),
        "a level it does not know"
    );
    assert!(!BatteryState::HEADLESS.runs_low(100), "no battery");
    assert!(!BatteryState::UNKNOWN.runs_low(100));
}

#[test]
fn a_headless_runs_battery_is_written_in_words() {
    assert_eq!(BatteryState::from_words(""), BatteryState::HEADLESS);
    assert_eq!(BatteryState::from_words("battery 23 discharging"), LAPTOP);
    assert_eq!(
        BatteryState::from_words("Battery, 23%,\nDISCHARGING low-power\n"),
        BatteryState {
            low_power_mode: true,
            ..LAPTOP
        }
    );
    assert_eq!(
        BatteryState::from_words("charging 80 serious"),
        BatteryState {
            charging: true,
            level_percent: 80,
            thermal: ThermalState::Serious,
            ..LAPTOP
        }
    );
    assert_eq!(
        BatteryState::from_words("battery"),
        BatteryState {
            level_percent: BatteryState::LEVEL_UNKNOWN,
            ..LAPTOP
        },
        "a battery of an unknown level"
    );
    assert_eq!(
        BatteryState::from_words("critical"),
        BatteryState {
            thermal: ThermalState::Critical,
            ..BatteryState::HEADLESS
        },
        "a hot desktop"
    );
    assert_eq!(
        BatteryState::from_words("23 no-battery"),
        BatteryState::HEADLESS,
        "no battery has no level"
    );
    assert_eq!(
        BatteryState::from_words("battery 140 fair"),
        BatteryState {
            level_percent: BatteryState::LEVEL_UNKNOWN,
            thermal: ThermalState::Fair,
            ..LAPTOP
        },
        "a level over 100 is left out"
    );
    assert_eq!(
        BatteryState::from_words("solar"),
        BatteryState::HEADLESS,
        "a word it does not know is left out"
    );
}

#[test]
fn a_test_switches_a_headless_runs_battery_through_its_file() {
    let path =
        std::env::temp_dir().join(format!("azul-battery-test-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&path);
    assert_eq!(reading_of_file(None), BatteryState::HEADLESS);
    assert_eq!(
        reading_of_file(Some(&path)),
        BatteryState::HEADLESS,
        "no file yet"
    );
    std::fs::write(&path, "battery 23 discharging\n").unwrap();
    assert_eq!(reading_of_file(Some(&path)), LAPTOP);
    std::fs::write(&path, "charging 90").unwrap();
    let charging = reading_of_file(Some(&path));
    assert!(
        charging.charging && charging.level_percent == 90,
        "read again at every query: {charging:?}"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn the_reading_keeps_its_ffi_layout() {
    assert_eq!(core::mem::size_of::<ThermalState>(), 4);
    assert_eq!(core::mem::size_of::<BatteryState>(), 8);
    assert_eq!(core::mem::align_of::<BatteryState>(), 4);
    assert_eq!(core::mem::offset_of!(BatteryState, level_percent), 2);
    assert_eq!(core::mem::offset_of!(BatteryState, thermal), 4);
}

#[test]
fn the_first_query_waits_for_the_first_reading() {
    let monitor = Monitor::new();
    monitor.expect_first_reading_within(Duration::from_secs(120));
    let answer = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            monitor.seen(LAPTOP);
        });
        let asked = Instant::now();
        let answer = monitor.latest();
        assert!(
            asked.elapsed() < Duration::from_secs(60),
            "it answers when the reading comes, not when the wait is over: {:?}",
            asked.elapsed()
        );
        answer
    });
    assert_eq!(answer, LAPTOP, "the first query of a process saw a battery that was there");
}

#[test]
fn a_query_that_finds_a_reading_does_not_wait() {
    let monitor = Monitor::new();
    monitor.expect_first_reading_within(Duration::from_secs(120));
    monitor.seen(LAPTOP);
    let asked = Instant::now();
    assert_eq!(monitor.latest(), LAPTOP);
    assert!(asked.elapsed() < Duration::from_secs(60), "{:?}", asked.elapsed());
    monitor.seen(BatteryState { level_percent: 22, ..LAPTOP });
    assert_eq!(monitor.latest().level_percent, 22, "the next reading is what the next query answers");
}

#[test]
fn a_device_that_never_answers_is_waited_for_once() {
    let monitor = Monitor::new();
    let wait = Duration::from_millis(250);
    let started = Instant::now();
    monitor.expect_first_reading_within(wait);
    assert_eq!(monitor.latest(), BatteryState::UNKNOWN, "no reading came");
    assert!(
        started.elapsed() >= wait && started.elapsed() < Duration::from_secs(60),
        "the wait is bounded: {:?}",
        started.elapsed()
    );
    let again = Instant::now();
    // a minute and a half, if each of them waited
    for _ in 0..360 {
        assert_eq!(monitor.latest(), BatteryState::UNKNOWN);
    }
    assert!(
        again.elapsed() < Duration::from_secs(60),
        "the deadline is spent: a later query does not wait again ({:?})",
        again.elapsed()
    );
}

#[test]
fn without_a_monitor_no_query_waits() {
    let monitor = Monitor::new();
    let asked = Instant::now();
    assert_eq!(monitor.latest(), BatteryState::UNKNOWN);
    monitor.expect_first_reading_within(Duration::from_secs(120));
    monitor.expect_no_reading();
    assert_eq!(monitor.latest(), BatteryState::UNKNOWN);
    assert!(asked.elapsed() < Duration::from_secs(60), "{:?}", asked.elapsed());
}
