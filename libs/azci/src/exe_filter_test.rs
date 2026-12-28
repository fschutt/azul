use super::*;

/// Runs the filter as the kernel does.
fn judge(filter: &[Step], call: u32, arguments: [u64; 6]) -> u32 {
    let (mut held, mut at) = (0u32, 0usize);
    loop {
        let step = filter[at];
        at += 1;
        match step.code {
            LOAD => {
                held = match step.k {
                    0 => call,
                    k => {
                        let word = arguments[(k as usize - 16) / 8];
                        if (k - 16) % 8 == 4 { (word >> 32) as u32 } else { word as u32 }
                    }
                }
            }
            ONLY_BITS => held &= step.k,
            EQUAL => at += usize::from(if held == step.k { step.yes } else { step.no }),
            ANSWER => return step.k,
            code => panic!("{code:#x}"),
        }
    }
}

const FIRST: u32 = 4242;

fn says(machine: Machine, signals: bool, name: &str, arguments: [u64; 6]) -> u32 {
    let number = number(name, machine).unwrap_or_else(|| panic!("{name} is not open in the first filter"));
    judge(&compiled(machine, signals, FIRST), number, arguments)
}

#[test]
fn every_name_of_a_rule_is_a_call_of_one_of_the_machines() {
    for (name, _) in rules(false) {
        let known = [Machine::X86_64, Machine::Arm64].iter().any(|machine| number(name, *machine).is_some());
        // a call that the first filter does not name does not exist for the program
        let closed = !include_str!("own_box_calls.txt").lines().any(|line| line.split(' ').next() == Some(name));
        assert!(known || closed, "{name}");
    }
}

#[test]
fn a_program_reaches_no_process_but_its_own() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let to = |name: &str, pid: i64| says(machine, false, name, [pid as u64, 9, 9, 0, 0, 0]);
        for (pid, open) in [(0, true), (i64::from(FIRST), true), (1, false), (-1, false), (-i64::from(FIRST), false), (77, false)] {
            assert_eq!(to("kill", pid) == OPEN, open, "kill {pid}");
            assert_eq!(to("prlimit64", pid) == OPEN, open, "prlimit64 {pid}");
            assert_eq!(to("sched_setaffinity", pid) == OPEN, open, "sched_setaffinity {pid}");
        }
        assert_eq!(to("tgkill", i64::from(FIRST)), OPEN);
        assert_eq!(to("tgkill", 77), REFUSED);
        assert_eq!(to("tkill", i64::from(FIRST)), REFUSED);
        assert_eq!(to("pidfd_send_signal", 3), REFUSED);
        for signals in [false, true] {
            assert_eq!(says(machine, signals, "fcntl", [3, 8, 77, 0, 0, 0]), REFUSED);
            assert_eq!(says(machine, signals, "fcntl", [3, 1, 0, 0, 0, 0]), OPEN);
        }
        // a kernel that keeps signals inside
        assert_eq!(says(machine, true, "kill", [77, 9, 0, 0, 0, 0]), OPEN);
        assert_eq!(says(machine, true, "prlimit64", [77, 0, 0, 0, 0, 0]), REFUSED);
    }
}

#[test]
fn no_socket_and_no_change_by_path() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for family in [1, 2, 10, 16] {
            assert_eq!(says(machine, true, "socket", [family, 1, 0, 0, 0, 0]), NO_SUCH_SOCKET);
        }
        let pair = |kind: u64| says(machine, true, "socketpair", [1, kind, 0, 0, 0, 0]);
        // SOCK_STREAM with SOCK_CLOEXEC, then SOCK_DGRAM and SOCK_SEQPACKET
        assert_eq!((pair(1), pair(1 | 0x80000)), (OPEN, OPEN));
        assert_eq!((pair(2), pair(2 | 0x80000), pair(5)), (NO_SUCH_SOCKET, NO_SUCH_SOCKET, NO_SUCH_SOCKET));
        assert_eq!(says(machine, true, "fchmodat", [0; 6]), REFUSED);
        let times = |path: u64| says(machine, true, "utimensat", [3, path, 0, 0, 0, 0]);
        assert_eq!((times(0), times(0x7000), times(1 << 32)), (OPEN, REFUSED, REFUSED));
        assert_eq!(says(machine, true, "read", [0; 6]), OPEN);
    }
}
