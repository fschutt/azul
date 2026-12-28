//! The list of cases: complete, with acts for every system, and no job of others while one case is open, untried or broken.

use super::*;
use std::collections::BTreeSet;

static SYSTEMS: [System; 3] = [System::Linux, System::Windows, System::Mac];

#[test]
fn every_case_is_listed_once_with_words_and_acts_of_its_own() {
    assert_eq!(CASES.iter().collect::<BTreeSet<_>>().len(), CASES.len());
    // the last one of the enum has the number of all before it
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
    let held = |lane: Lane| CASES.iter().copied().find(|case| matches!(lane.held(*case), Held::Lock { .. }));
    for lane in LANES {
        for case in CASES {
            if let Held::Open { why } = lane.held(case) {
                assert_eq!(stands(lane, case, &|_| Some(Tried::Refused)), Stands::Open(why), "a lane without a lock is not proved by an act that failed");
            }
        }
        let Some(case) = held(lane) else { continue };
        let last = *case.acts(lane.system()).last().unwrap();
        assert_eq!(stands(lane, case, &|_| Some(Tried::Refused)), Stands::Proved);
        assert_eq!(stands(lane, case, &|act| (act != last).then_some(Tried::Refused)), Stands::Untried(last));
        assert_eq!(stands(lane, case, &|act| Some(if act == last { Tried::NotTried } else { Tried::Refused })), Stands::Untried(last));
        assert_eq!(stands(lane, case, &|act| Some(if act == last { Tried::GotOut } else { Tried::Refused })), Stands::Broken(last));
    }
}

#[test]
fn jobs_of_others_wait_while_one_case_is_open() {
    for lane in LANES {
        let open = CASES.iter().filter(|case| matches!(lane.held(**case), Held::Open { .. })).count();
        assert_eq!(in_the_way(lane, &|_| Some(Tried::Refused)).len(), open, "{lane:?}");
        assert_eq!(in_the_way(lane, &|_| None).len(), CASES.len(), "{lane:?}: nothing was tried");
    }
}
