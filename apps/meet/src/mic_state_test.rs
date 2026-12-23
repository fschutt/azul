use super::*;

#[test]
fn a_microphone_that_gives_nothing_is_told_after_a_moment_and_one_that_comes_back_too() {
    let mut mic = MicClock::default();
    assert_eq!(mic.at(true, 1_000), MicState::Starting);
    assert_eq!(mic.at(true, 1_000 + QUIET_MS - 1), MicState::Starting, "a headset wakes up");
    assert_eq!(mic.at(true, 1_000 + QUIET_MS), MicState::NoSound);
    mic.heard(6_000);
    assert_eq!(mic.at(true, 6_100), MicState::Runs);
    assert_eq!(mic.at(true, 6_000 + QUIET_MS), MicState::NoSound, "pulled out");
    assert_eq!(mic.at(false, 20_000), MicState::Off);
    assert_eq!(mic.at(true, 60_000), MicState::Starting, "what was heard before it was off counts for nothing");
}

#[test]
fn only_what_the_person_can_mend_is_trouble_and_a_refusal_comes_before_everything() {
    use MicState::{NoDevice, NoSound, NotAllowed, Off, Runs, Starting};
    assert_eq!([Off, NotAllowed, NoDevice, Starting, Runs, NoSound].map(MicState::is_trouble), [false, true, true, false, false, true]);
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    assert_eq!(state(&s), Off);
    s.devices_listed = true;
    s.mics.clear();
    assert_eq!(state(&s), NoDevice);
    (s.tone_mic, s.mic_on) = (true, true);
    assert_eq!(state(&s), Runs, "the synthetic one needs no device");
    s.mic_denied = true;
    assert_eq!(state(&s), NotAllowed);
}
