use super::*;
use crate::lock_cases::Case;

#[test]
fn a_machine_tries_every_case_that_its_box_holds_but_those_that_eat() {
    let acts = wanted(Lane::LinuxBox);
    let eats = [Case::UsesUpMemory, Case::UsesUpProcesses, Case::UsesUpProcessors, Case::UsesUpDisk, Case::UsesUpHandles, Case::RunsForever];
    for case in CASES {
        let of_case = case.acts(Lane::LinuxBox.system());
        let left_out = eats.contains(&case) || case == Case::KernelHole;
        assert_eq!(of_case.iter().all(|act| acts.contains(act)), !left_out, "{case:?}");
    }
    assert!(wanted(Lane::LinuxListed).is_empty(), "a lane that holds nothing has nothing to try");
}
