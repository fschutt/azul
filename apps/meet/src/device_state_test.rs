use super::*;

#[test]
fn a_microphone_that_gives_nothing_is_told_after_a_moment_and_one_that_comes_back_too() {
    let mut mic = DeviceClock::default();
    assert_eq!(mic.at(true, 1_000), DeviceState::Starting);
    assert_eq!(mic.at(true, 1_000 + QUIET_MS - 1), DeviceState::Starting, "a headset wakes up");
    assert_eq!(mic.at(true, 1_000 + QUIET_MS), DeviceState::Nothing);
    mic.heard(6_000);
    assert_eq!(mic.at(true, 6_100), DeviceState::Runs);
    assert_eq!(mic.at(true, 6_000 + QUIET_MS), DeviceState::Nothing, "pulled out");
    assert_eq!(mic.at(false, 20_000), DeviceState::Off);
    assert_eq!(mic.at(true, 60_000), DeviceState::Starting, "what was heard before it was off counts for nothing");
}

#[test]
fn only_what_the_person_can_mend_is_trouble_and_a_refusal_comes_before_everything() {
    use DeviceState::{NoDevice, Nothing, NotAllowed, Off, Runs, Starting};
    assert_eq!([Off, NotAllowed, NoDevice, Starting, Runs, Nothing].map(DeviceState::is_trouble), [false, true, true, false, false, true]);
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    assert_eq!((microphone(&s), camera(&s)), (Off, Off));
    s.devices_listed = true;
    s.mics.clear();
    assert_eq!(microphone(&s), NoDevice);
    (s.tone_mic, s.mic_on) = (true, true);
    assert_eq!(microphone(&s), Runs, "the synthetic one needs no device");
    s.mic_denied = true;
    assert_eq!(microphone(&s), NotAllowed);
    s.camera_denied = true;
    assert_eq!(camera(&s), NotAllowed);
}

#[test]
fn a_camera_that_gives_no_picture_is_told_and_the_test_pattern_needs_none() {
    use DeviceState::{Nothing, Off, Runs, Starting};
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.cam_on = true;
    assert!(s.cam_clock.look(true, 1_000));
    assert_eq!(camera(&s), Starting);
    assert!(s.cam_clock.look(true, 1_000 + QUIET_MS));
    assert_eq!(camera(&s), Nothing);
    s.pattern_video = true;
    assert_eq!(camera(&s), Runs);
    s.cam_on = false;
    assert_eq!(camera(&s), Off);
}
