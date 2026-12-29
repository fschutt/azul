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
    // without a box azci still opens the files of a job through no link. The time limit of a step holds there too, and its act eats
    assert_eq!(wanted(Lane::LinuxListed), Case::FileThroughLink.acts(Lane::LinuxListed.system()), "azci opens files without a box too");
}

#[test]
fn the_box_is_tried_again_after_an_update_a_restart_and_a_change_of_its_limits() {
    let root = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-lock-due-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    let now = Key { azci: "azci".into(), boot: "boot".into(), system: "Ubuntu, kernel 7".into(), settings: "limits".into(), machine: None };
    assert!(due(&root, &now), "a new machine");
    // the result itself does not matter here: a bad one is kept too, and the test does not run again by itself
    lock_tries::write(&root, Wall::Box, &Trial::new(now.clone(), 1, [(Act::ReadKeyFile, Tried::GotOut)].into())).unwrap();
    assert!(!due(&root, &now));
    let other = || "other".to_string();
    for later in [Key { azci: other(), ..now.clone() }, Key { boot: other(), ..now.clone() }, Key { system: other(), ..now.clone() }, Key { settings: other(), ..now.clone() }] {
        assert!(due(&root, &later), "{later:?}");
    }
    std::fs::write(root.join("lock-tries/box.json"), "{").unwrap();
    assert!(due(&root, &now));
}
