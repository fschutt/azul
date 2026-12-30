use super::*;
use crate::{last, tests::run, Internet, Local, Sockets};

const MACHINES: [Machine; 2] = [Machine::X86_64, Machine::Arm64];
const EVERYBODY: [Who; 4] = [Who::Job { bound: false }, Who::Engine, Who::Host, Who::CiEngine(Sockets { local: Local::Open, internet: Internet::TcpAndUdp })];
/// One of the three numbers is 0, as in a call that leaves the argument away.
const NUMBERS: [u32; 3] = [0x1234_5678, 0, 0xFFFF_FFFE];

fn number(machine: Machine, name: &str) -> u32 {
    number_of(name, machine).unwrap()
}

#[test]
fn a_program_starts_only_with_the_word_of_this_start() {
    let [one, two, three] = NUMBERS.map(u64::from);
    for machine in MACHINES {
        for who in EVERYBODY {
            for (told, refused) in [(Told::Nobody, NOT_THERE), (Told::ToTheWatch, TELL)] {
                let filter = compiled_once(machine, who, told, Word(NUMBERS));
                assert!(filter.len() < 4096);
                let ask = |name: &str, last: [u64; 3]| run(&filter, machine.way(), number(machine, name), [1, 2, 3, last[0], last[1], last[2]]);
                assert_eq!(ask("execve", [one, two, three]), OPEN, "{who:?}");
                // each number alone wrong, the order changed, and what an ordinary call leaves there
                for wrong in [[one ^ 1, two, three], [one, 1, three], [one, two, three ^ 1], [three, two, one], [two, one, three], [0; 3], [u64::MAX; 3]] {
                    assert_eq!(ask("execve", wrong), refused, "{who:?} {wrong:?}");
                }
                assert_eq!((ask("execveat", [one, two, three]), ask("execveat", [0; 3])), (refused, refused), "{who:?}");
            }
        }
    }
}

/// The word changes the start of programs and nothing else.
#[test]
fn every_other_call_meets_the_answer_of_the_list() {
    for machine in MACHINES {
        for who in EVERYBODY {
            let (once, always) = (compiled_once(machine, who, Told::ToTheWatch, Word(NUMBERS)), compiled(machine, who, Told::ToTheWatch));
            let starts = [number(machine, "execve"), number(machine, "execveat")];
            for call in (0..700).filter(|call| !starts.contains(call)) {
                for arguments in [[0; 6], [1; 6], [u64::MAX; 6]] {
                    assert_eq!(run(&once, machine.way(), call, arguments), run(&always, machine.way(), call, arguments), "{who:?} {call}");
                }
            }
            assert_eq!(run(&once, 0, starts[0], [0; 6]), crate::END, "another way into the kernel");
        }
    }
}

/// A sandbox of the server functions starts no program today. No arguments change that, with the word or without it.
#[test]
fn a_sandbox_that_starts_nothing_still_starts_nothing() {
    let [one, two, three] = NUMBERS.map(u64::from);
    for machine in MACHINES {
        let walls = last(machine);
        for name in ["execve", "execveat"] {
            // the kernel takes the harder of the two answers, and one of them is enough
            let host = compiled(machine, Who::Host, Told::Nobody);
            for arguments in [[0; 6], [u64::MAX; 6], [1, 2, 3, one, two, three]] {
                let answers = [&walls, &host].map(|filter| run(filter, machine.way(), number(machine, name), arguments));
                assert!(answers.contains(&NOT_THERE), "{name} {arguments:?}");
            }
        }
    }
}

#[test]
fn the_word_stands_in_no_text() {
    assert_eq!(format!("{:?}", Word(NUMBERS)), "Word");
}
