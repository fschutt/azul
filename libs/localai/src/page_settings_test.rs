use crate::page::{done_bytes, Settings, KEY_IDLE_MINUTES, KEY_ONLY_CHARGING, MAX_IDLE_MINUTES};

fn from(pairs: &'static [(&'static str, &'static str)], phone: bool) -> (Settings, Option<&'static str>) {
    let (s, note) = Settings::read(&|k| pairs.iter().find(|(name, _)| *name == k).map(|(_, v)| (*v).to_string()), phone);
    (s, note.map(|n| n.key))
}

#[test]
fn a_file_without_the_values_gives_the_defaults_of_the_device_class() {
    assert_eq!(from(&[], false), (Settings::DESKTOP, None));
    assert_eq!(from(&[], true), (Settings::PHONE, None));
}

#[test]
fn the_values_of_the_file_are_read() {
    let (s, note) = from(&[(KEY_IDLE_MINUTES, " 30 "), (KEY_ONLY_CHARGING, "true")], false);
    assert_eq!(s, Settings { idle_minutes: 30, only_charging: true });
    assert_eq!(note, None);
    let (s, _) = from(&[(KEY_ONLY_CHARGING, "false")], true);
    assert!(!s.only_charging);
}

#[test]
fn a_value_that_is_no_number_or_no_bool_is_the_default_and_a_wild_one_is_capped_with_a_note() {
    assert_eq!(from(&[(KEY_IDLE_MINUTES, "ten"), (KEY_ONLY_CHARGING, "maybe")], true), (Settings::PHONE, None));
    assert_eq!(from(&[(KEY_IDLE_MINUTES, "-3")], false), (Settings::DESKTOP, None));
    let (s, note) = from(&[(KEY_IDLE_MINUTES, "0")], false);
    assert_eq!((s.idle_minutes, note), (1, Some("ai-limit-idle")));
    let (s, note) = from(&[(KEY_IDLE_MINUTES, "999999")], false);
    assert_eq!((s.idle_minutes, note), (MAX_IDLE_MINUTES, Some("ai-limit-idle")));
}

#[test]
fn a_model_waits_only_on_a_battery_and_only_when_the_person_said_so() {
    let set = Settings { only_charging: true, ..Settings::DESKTOP };
    assert!(set.waits(true, false));
    assert!(!set.waits(true, true), "on the charger");
    assert!(!set.waits(false, false), "a computer without a battery");
    assert!(!Settings::DESKTOP.waits(true, false));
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
