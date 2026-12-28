use super::*;
use crate::{calls, PARTS};

#[test]
fn our_numbers_are_the_ones_of_the_kernel() {
    let known: Vec<Vec<&str>> = part_of(KNOWN, "calls").map(|line| line.split(' ').collect()).collect();
    assert!(known.len() > 400, "{}", known.len());
    for (machine, column) in [(Machine::X86_64, 1), (Machine::Arm64, 2)] {
        for (name, number) in PARTS.iter().flat_map(|part| calls(part, machine)) {
            let row = known.iter().find(|row| row[0] == name).unwrap_or_else(|| panic!("{name} is no call of a kernel"));
            assert_eq!(row[column], number.to_string(), "{name}");
        }
    }
}

#[test]
fn a_call_that_nobody_looked_at_gets_a_name() {
    let symbols = "0000000000000000 T __x64_sys_read\n0000000000000000 t __x64_sys_landlock_add_rule.cold\n0000000000000000 T __x64_sys_newfstat\n0000000000000000 T __x64_sys_open_everything\n0000000000000000 T __arm64_sys_other\n0 T ksys_read\n";
    assert_eq!(unknown(symbols, Machine::X86_64), ["open_everything"]);
    assert_eq!(unknown(symbols, Machine::Arm64), ["other"]);
}

#[test]
#[cfg(target_os = "linux")]
fn the_kernel_that_runs_here_has_no_call_that_nobody_looked_at() {
    assert_eq!(unknown_here().unwrap(), Vec::<String>::new());
}

#[test]
fn every_operation_of_prctl_is_judged_and_a_new_one_is_closed() {
    for line in part_of(KNOWN, "prctl") {
        let whose = line.rsplit(' ').next().unwrap();
        assert!(["engine", "job", "host", "nobody", "value"].contains(&whose), "{line}: look at it, and say who may ask for it");
    }
    let (job, engine) = (settings(Who::Job { bound: false }), settings(Who::Engine));
    assert!(engine.iter().all(|one| job.contains(one)) && engine.len() < 25, "{engine:?}");
    // a name for a thread; the memory map of a process, and an operation that no kernel has yet
    assert!(engine.contains(&15) && ![35, 82].iter().any(|closed| job.contains(closed)), "{job:?}");
    // PR_SET_PDEATHSIG: an engine does not switch off that it ends with the one that started it
    assert!(!engine.contains(&1) && job.contains(&1));
    assert_eq!(settings(Who::Host).into_iter().filter(|one| *one != 1).collect::<Vec<_>>(), engine);
}
