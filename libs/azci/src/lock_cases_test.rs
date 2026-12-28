//! Checks the list of cases: it is complete, and each case has tests on each system. A lane with an open lock runs no job; a lane that only lacks
//! the virtual machine runs jobs and says so.

use super::*;
use std::collections::BTreeSet;

static SYSTEMS: [System; 3] = [System::Linux, System::Windows, System::Mac];

#[test]
fn every_case_is_listed_once_with_words_and_acts_of_its_own() {
    assert_eq!(CASES.iter().collect::<BTreeSet<_>>().len(), CASES.len());
    // the number of the last case is the count of all the others
    assert_eq!(Case::Devices as usize + 1, CASES.len());
    assert_eq!(CASES.iter().map(|case| case.words()).collect::<BTreeSet<_>>().len(), CASES.len());
    for system in SYSTEMS {
        let acts: Vec<Act> = CASES.iter().flat_map(|case| case.acts(system)).copied().collect();
        assert!(CASES.iter().all(|case| !case.acts(system).is_empty()), "{system:?}: a case without an act");
        assert_eq!(acts.iter().collect::<BTreeSet<_>>().len(), acts.len(), "{system:?}: an act stands for two cases");
    }
}

#[test]
fn a_case_is_proved_when_each_of_its_acts_was_refused() {
    let (lane, case) = (Lane::LinuxBox, Case::NetworkThroughSystem);
    let last = *case.acts(lane.system()).last().unwrap();
    assert_eq!(stands(lane, case, &|_| Some(Tried::Refused)), Stands::Proved);
    assert_eq!(stands(lane, case, &|act| (act != last).then_some(Tried::Refused)), Stands::Untried(last));
    assert_eq!(stands(lane, case, &|act| Some(if act == last { Tried::NotTried } else { Tried::Refused })), Stands::Untried(last));
    assert_eq!(stands(lane, case, &|act| Some(if act == last { Tried::GotOut } else { Tried::Refused })), Stands::Broken(last));
}

#[test]
fn a_missing_virtual_machine_is_named_and_a_lock_that_does_not_hold_refuses() {
    let named = |said: &dyn Fn(Act) -> Option<Tried>| match start(Lane::LinuxBox, said) {
        Start::Runs { named } => named.into_iter().map(|(case, _)| case).collect::<Vec<_>>(),
        Start::Refused { faults } => panic!("{faults:?}"),
    };
    assert_eq!(named(&|_| Some(Tried::Refused)), [Case::KernelHole], "the box runs jobs without a virtual machine, and says what is missing");
    assert_eq!(named(&|_| None).len(), CASES.len(), "a lock that nobody tried is named");
    let broken = start(Lane::LinuxBox, &|act| Some(if act == Act::ReadKeyFile { Tried::GotOut } else { Tried::Refused }));
    assert_eq!(broken, Start::Refused { faults: vec![(Case::ReadsKeys, Stands::Broken(Act::ReadKeyFile))] });
    for lane in LANES {
        let not_held = CASES.iter().filter(|case| matches!(lane.held(**case), Held::NotHeld { .. })).count();
        match start(lane, &|_| Some(Tried::Refused)) {
            Start::Refused { faults } => assert_eq!(faults.len(), not_held, "{lane:?}"),
            Start::Runs { .. } => assert_eq!(not_held, 0, "{lane:?}"),
        }
    }
}

#[test]
fn a_network_that_asks_for_three_locks_hears_which_one_is_missing() {
    for kind in [Kind::Wasm, Kind::Native] {
        assert!(missing(kind, &|_| Up::Stands).is_empty());
        let without = |wall: Wall| if wall == Wall::VirtualMachine { Up::NotOffered } else { Up::Stands };
        assert_eq!(missing(kind, &without), [(Wall::VirtualMachine, Up::NotOffered)]);
        assert_eq!(missing(kind, &|_| Up::Untried).len(), 3, "a lock that nobody tried is none for such a network");
    }
}
