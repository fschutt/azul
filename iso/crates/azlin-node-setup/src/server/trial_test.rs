use super::*;
use crate::server::bed::Bed;

#[test]
fn a_trial_build_starts_on_the_machine_of_a_trial_only() {
    let bed = Bed::new("trial-machine");
    let top = bed.at("");
    assert_eq!(made_for_a_trial(&top), Err(NoTrial::MachineNotKnown));
    // the last two are what rented servers say, and these are virtual machines, too
    for name in [
        "",
        "Azlin trial machine 2",
        "azlin trial machine",
        "Standard PC (Q35 + ICH9, 2009)",
        "vServer",
    ] {
        bed.write(PRODUCT, name);
        assert_eq!(
            made_for_a_trial(&top),
            Err(NoTrial::OtherMachine),
            "{name:?}"
        );
    }
    bed.write(PRODUCT, "Azlin trial machine");
    assert_eq!(made_for_a_trial(&top), Ok(()));
}

/// The scripts that make a release look for the beginning of the marker, so it has to be spelt like that of every other build for tests.
#[test]
fn the_marker_is_one_that_the_scripts_know() {
    assert!(MARKER.starts_with("AZLIN-BUILD-MARKER:trial:"), "{MARKER}");
}
