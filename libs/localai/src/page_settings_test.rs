use crate::page::{done_bytes, Settings, KEY_ONLY_CHARGING};

fn from(value: Option<&'static str>, phone: bool) -> Settings {
    Settings::read(&|k| value.filter(|_| k == KEY_ONLY_CHARGING).map(str::to_string), phone)
}

#[test]
fn the_value_of_the_file_is_read_and_without_one_the_device_class_decides() {
    assert_eq!((from(None, false), from(None, true)), (Settings::DESKTOP, Settings::PHONE));
    assert_eq!((from(Some("maybe"), false), from(Some("maybe"), true)), (Settings::DESKTOP, Settings::PHONE));
    assert!(from(Some(" true "), false).only_charging);
    assert!(!from(Some("false"), true).only_charging);
}

#[test]
fn a_model_waits_only_on_a_battery_and_only_when_the_person_said_so() {
    let set = Settings { only_charging: true };
    assert!(set.waits(true, false));
    assert!(!set.waits(true, true), "on the charger");
    assert!(!set.waits(false, false), "a computer without a battery");
    assert!(!Settings { only_charging: false }.waits(true, false));
}

#[test]
fn a_fraction_of_a_download_is_a_number_of_bytes() {
    assert_eq!(done_bytes(0.0, 1_000), 0);
    assert_eq!(done_bytes(0.5, 1_000), 500);
    assert_eq!(done_bytes(1.0, 1_107_409_472), 1_107_409_472);
    assert_eq!(done_bytes(1.7, 1_000), 1_000, "above one is one");
    assert_eq!(done_bytes(-0.2, 1_000), 0);
    assert_eq!(done_bytes(f32::NAN, 1_000), 0);
}
