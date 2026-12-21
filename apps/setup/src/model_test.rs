//! Leaving Setup, and the paths it shows.

use super::*;

/// The window's close button ended a running installation without the question Cancel asks.
#[test]
fn every_step_but_the_last_asks_before_setup_is_left() {
    for step in STEPS {
        assert_eq!(step.asks_to_leave(), step != Step::Finish, "{step:?}");
    }
}

#[test]
fn a_path_is_written_the_systems_way() {
    let shown = system_path("/azwriter/part-01.bin");
    assert_eq!(shown.split(std::path::MAIN_SEPARATOR).count(), 3, "{shown}");
}
