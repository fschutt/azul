use super::*;
use crate::{
    calls, compiled, number_of,
    tests::{engine_kinds, run},
    Machine, Told, OPEN, PARTS,
};

/// Every list that a program gets.
fn lists() -> Vec<Who> {
    [Who::Job { bound: false }].into_iter().chain(engine_kinds()).collect()
}

/// A filter, and the arguments of a call that has only values of its list.
struct Bed {
    who: Who,
    machine: Machine,
    table: Table,
    filter: Vec<Step>,
}

impl Bed {
    fn all() -> Vec<Bed> {
        let of = |machine: Machine| lists().into_iter().map(move |who| Bed { who, machine, table: Table::of(who), filter: compiled(machine, who, Told::Nobody) });
        [Machine::X86_64, Machine::Arm64].into_iter().flat_map(of).collect()
    }

    /// The calls with lines that this list has open for some values, with one set of arguments that is open.
    fn open(&self) -> Vec<(&'static str, u32, [u64; 6])> {
        let named = PARTS.iter().flat_map(|part| calls(part, self.machine));
        named.filter_map(|(name, number)| {
            let lines = self.table.lines(name).filter(|lines| !lines.is_empty())?;
            let arguments = right(lines);
            (self.ask(number, arguments) == OPEN).then_some((name, number, arguments))
        }).collect()
    }

    fn ask(&self, number: u32, arguments: [u64; 6]) -> u32 {
        run(&self.filter, self.machine.way(), number, arguments)
    }
}

/// Values that fit to every line: the first of a row, and no flag.
fn right(lines: &[Line]) -> [u64; 6] {
    let mut out = [0; 6];
    for line in lines {
        let at = line.argument as usize;
        match &line.detail {
            Detail::Among(rows) | Detail::Field(_, rows) => out[at] |= u64::from(rows[0].0),
            Detail::Pairs(pairs) => (out[at], out[at + 1]) = (u64::from(pairs[0].0), u64::from(pairs[0].1[0].0)),
            Detail::Bits(_) | Detail::InCode | Detail::BehindAPointer => {}
        }
    }
    out
}

fn holds(rows: &[Row], value: u32) -> bool {
    rows.iter().any(|(first, last)| (*first..=*last).contains(&value))
}

/// What the lines say of one value of one argument.
fn fits(lines: &[Line], at: u32, value: u32) -> bool {
    lines.iter().filter(|line| line.argument == at).all(|line| match &line.detail {
        Detail::Among(rows) => holds(rows, value),
        Detail::Bits(mask) => value & !mask == 0,
        Detail::Field(mask, rows) => holds(rows, value & mask),
        Detail::Pairs(_) | Detail::InCode | Detail::BehindAPointer => true,
    })
}

/// Numbers to try: the small ones, each bit alone and with a small number, and the neighbours of every number that the lines have.
fn tries(lines: &[Line]) -> Vec<u32> {
    let mut out: Vec<u32> = (0..2100).chain((0..32).flat_map(|bit| (0..4).map(move |low| 1 << bit | low))).collect();
    for line in lines {
        match &line.detail {
            Detail::Among(rows) | Detail::Field(_, rows) => out.extend(rows.iter().flat_map(|(first, last)| [first.wrapping_sub(1), *first, *last, last.wrapping_add(1)])),
            Detail::Bits(mask) => out.push(*mask),
            Detail::Pairs(_) | Detail::InCode | Detail::BehindAPointer => {}
        }
    }
    out
}

#[test]
fn every_line_can_be_read_and_is_about_a_call_of_the_list() {
    for part in ["all", "job", "engine"] {
        for line in part_of(DETAILS, part) {
            assert!(read(line).is_some(), "{line}");
            let name = line.split(' ').next().unwrap();
            assert!(number_of(name, Machine::X86_64).is_some(), "{name}");
        }
    }
    for bad in ["x 1", "x among 1", "x 1 among 3-1", "x 1 among", "x 1 bits", "x 1 pairs 1:2", "x 1+3 pairs 1:2", "x 1+2 among 3", "x 6 bits 1", "x 1 pointer", "x 1 field 7", "x 1 bits 1 2", "x 1 bit 1"] {
        assert_eq!(read(bad), None, "{bad}");
    }
}

/// The question comes from the source of the kernel and not from our list: an open call with a parameter named `flags`, `cmd` or `op` says how it stands.
#[test]
fn every_choice_of_an_open_call_has_a_line() {
    let mut missing = Vec::new();
    for bed in Bed::all() {
        for part in ["asked", "open", "host", "ci"] {
            for (name, _) in crate::list(part, bed.who, bed.machine) {
                if part == "host" && bed.who != Who::Host {
                    continue;
                }
                let Some(choices) = choices(name) else {
                    missing.push(format!("{name}: kernel.py --details has not read it"));
                    continue;
                };
                let lines = bed.table.lines(name).unwrap();
                for (at, pointer) in choices {
                    let said = lines.iter().any(|line| {
                        let second = matches!(line.detail, Detail::Pairs(_)) && line.argument + 1 == at;
                        (line.argument == at || second) && (line.detail == Detail::BehindAPointer) == pointer
                    });
                    if !said {
                        missing.push(format!("{name}: the argument {at} for {:?}", bed.who));
                    }
                }
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "{missing:#?}");
}

/// A choice in the memory of the program is open whatever it says. Each has a reason in the list, and a new one is a decision.
#[test]
fn a_choice_behind_a_pointer_is_counted() {
    let of = |who| {
        let table = Table::of(who);
        let mut names: Vec<_> = table.lines.iter().filter(|(_, lines)| lines.as_ref().unwrap().iter().any(|line| line.detail == Detail::BehindAPointer)).map(|(name, _)| *name).collect();
        names.retain(|name| crate::list("open", who, Machine::X86_64).into_iter().chain(crate::list("asked", who, Machine::X86_64)).any(|(open, _)| open == *name));
        names
    };
    let job = ["io_cancel", "io_submit", "landlock_add_rule", "landlock_create_ruleset", "openat2", "recvmmsg", "recvmsg", "sched_getattr", "sched_setattr", "seccomp", "sendmmsg", "sendmsg"];
    assert_eq!(of(Who::Job { bound: false }), job);
    assert_eq!(of(Who::Engine), ["recvmsg", "sendmmsg", "sendmsg"]);
}

/// Each argument with a line, asked with what stands there and with what does not: a number that no kernel has yet is refused.
#[test]
fn a_value_that_the_list_does_not_have_is_refused() {
    for bed in Bed::all() {
        let open = bed.open();
        assert!(open.len() > 25, "{:?}: {}", bed.who, open.len());
        for (name, number, good) in open {
            let lines = bed.table.lines(name).unwrap();
            for line in lines {
                let at = line.argument;
                match &line.detail {
                    Detail::Among(_) | Detail::Bits(_) | Detail::Field(..) => {
                        for value in tries(lines) {
                            let mut arguments = good;
                            arguments[at as usize] = u64::from(value);
                            let answer = bed.ask(number, arguments);
                            // `ioctl` and `open` refuse some more of them in lib.rs
                            let right = fits(lines, at, value);
                            let more = match bed.who {
                                Who::Job { .. } => name == "ioctl",
                                Who::Engine | Who::Host | Who::CiEngine(_) => ["open", "openat"].contains(&name),
                            };
                            assert!((answer == OPEN) == right || (right && more), "{name} {at} {value:#x} for {:?}: {answer:#x}", bed.who);
                            // what stands above the 32 bits that the kernel reads changes nothing, and is refused where it reads all 64
                            arguments[at as usize] |= 1 << 40;
                            let wide = bed.table.wide.contains(&(name, at));
                            assert_eq!(bed.ask(number, arguments) == OPEN, answer == OPEN && !wide, "{name} {at} {value:#x} with a bit above");
                        }
                    }
                    Detail::Pairs(pairs) => {
                        for (level, option) in (0..300).flat_map(|level| (0..200).map(move |option| (level, option))) {
                            let mut arguments = good;
                            (arguments[at as usize], arguments[at as usize + 1]) = (u64::from(level), u64::from(option));
                            let right = pairs.iter().any(|(there, options)| *there == level && holds(options, option));
                            assert_eq!(bed.ask(number, arguments) == OPEN, right, "{name} {level} {option} for {:?}", bed.who);
                        }
                    }
                    Detail::InCode | Detail::BehindAPointer => {}
                }
            }
        }
    }
}

/// The names come from the headers of the kernel (`kernel.py --details`), so this list does not repeat ours. MSG_OOB and F_SETDELEG are in it.
#[test]
fn what_the_kernel_names_and_nobody_opened_is_refused() {
    let named: Vec<Vec<&str>> = part_of(KNOWN, "numbers").map(|line| line.split(' ').collect()).collect();
    assert!(named.iter().any(|row| row[2] == "F_SETDELEG") && named.iter().any(|row| row[2] == "MSG_OOB"));
    for bed in Bed::all() {
        for row in &named {
            let (at, value) = (row[1].parse::<usize>().unwrap(), number(row[3]).unwrap());
            let mut arguments = right(bed.table.lines(row[0]).unwrap());
            arguments[at] = u64::from(value);
            assert_ne!(bed.ask(number_of(row[0], bed.machine).unwrap(), arguments), OPEN, "{} for {:?}", row[2], bed.who);
        }
    }
}

/// Some values by their names, so that a wrong number in the list does not go through because the test reads the same list.
#[test]
fn some_values_of_newer_kernels_and_some_that_programs_need() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for who in lists() {
            let filter = compiled(machine, who, Told::Nobody);
            let ask = |name: &str, arguments: [u64; 4]| run(&filter, machine.way(), number_of(name, machine).unwrap(), [arguments[0], arguments[1], arguments[2], arguments[3], 0, 0]) == OPEN;
            let closed = [
                ("fcntl", [3, 1040, 0, 0]),             // F_SETDELEG, Linux 6.19
                ("fcntl", [3, 1041, 0, 0]),             // what comes next
                ("lseek", [3, 0, 5, 0]),                // SEEK_HOLE is 4
                ("mmap", [0, 4096, 3, 0x24]),           // a type of mapping that no kernel has
                ("mmap", [0, 4096, 0x8000_0003, 0x22]), // a protection that no kernel has
                ("mmap", [0, 4096, 1 << 32 | 3, 0x22]), // the same, above 32 bits
                ("madvise", [0, 4096, 104, 0]),
                ("futex", [0, 14, 1, 0]),
                ("openat", [0, 0, 0x80_0000, 0]), // the bit above O_TMPFILE
                ("pipe2", [0, 0o200, 0, 0]),      // O_NOTIFICATION_PIPE
                ("recvmsg", [3, 0, 1, 0]),        // MSG_OOB
                ("recvfrom", [3, 0, 1, 1]),
                ("sendto", [3, 0, 1, 1]),
                ("sendto", [3, 0, 1, 0x800_0000]), // MSG_SPLICE_PAGES, which the kernel keeps for itself
                ("ioctl", [0, 0x5412, 0, 0]),      // TIOCSTI
                ("ioctl", [0, 0x4B3A, 0, 0]),      // KDSETMODE of a console
                ("getsockopt", [3, 0, 64, 0]),     // the rules of iptables
                ("setsockopt", [3, 1, 85, 0]),
                ("setsockopt", [3, 263, 1, 0]), // SOL_PACKET
                ("wait4", [0, 0, 0x10, 0]),
            ];
            for (name, arguments) in closed {
                assert!(!ask(name, arguments), "{name} {arguments:x?} for {who:?}");
            }
            let open = [
                ("fcntl", [3, 1030, 0, 0]), // F_DUPFD_CLOEXEC
                ("lseek", [3, 0, 2, 0]),
                ("mmap", [0, 4096, 3, 0x22]),        // a private piece of memory
                ("mmap", [0, 4096, 3, 0x2_4022]),    // a stack: MAP_NORESERVE, MAP_STACK
                ("mmap", [0, 4096, 5, 0x812]),       // a library: MAP_FIXED, MAP_DENYWRITE
                ("mprotect", [0, 4096, 0, 0]),
                ("madvise", [0, 4096, 4, 0]),
                ("futex", [0, 0x189, 1, 0]), // FUTEX_WAIT_BITSET with both flags
                ("futex", [0, 0x81, 1, 0]),
                ("openat", [0, 0, 0o2_100_101, 0]), // O_WRONLY, O_CREAT, O_LARGEFILE of x86-64, O_CLOEXEC
                ("openat", [0, 0, 0o2_200_000, 0]), // a folder
                ("pipe2", [0, 0o2_004_000, 0, 0]),
                ("accept4", [3, 0, 0, 0o2_004_000]),
                ("recvmsg", [3, 0, 0x4000_0040, 0]),
                ("sendto", [3, 0, 1, 0x4040]),
                ("setsockopt", [3, 6, 1, 0]), // TCP_NODELAY
                ("setsockopt", [3, 1, 2, 0]), // SO_REUSEADDR
                ("getsockopt", [3, 1, 4, 0]), // SO_ERROR
                ("wait4", [0, 0, 1, 0]),
                ("clock_gettime", [1, 0, 0, 0]),
                ("clock_gettime", [0xFFFF_FFFA, 0, 0, 0]), // the clock of a process
                ("statx", [0xFFFF_FF9C, 0, 0x900, 0xFFF]),
                ("newfstatat", [3, 0, 0, 0x1000]),
                ("unlinkat", [3, 0, 0x200, 0]),
                ("ioctl", [0, 0x5401, 0, 0]),
            ];
            for (name, arguments) in open {
                assert!(ask(name, arguments), "{name} {arguments:x?} for {who:?}");
            }
        }
        // what builds and tests ask for besides
        let filter = compiled(machine, Who::Job { bound: false }, Told::Nobody);
        let ask = |name: &str, arguments: [u64; 4]| run(&filter, machine.way(), number_of(name, machine).unwrap(), [arguments[0], arguments[1], arguments[2], arguments[3], 0, 0]) == OPEN;
        for (name, arguments) in [
            ("ioctl", [0, 0x802C_542A, 0, 0]), // TCGETS2, which the newer glibc asks for
            ("ioctl", [0, 0x5413, 0, 0]),
            ("ioctl", [0, 0x4004_5431, 0, 0]), // TIOCSPTLCK, for a pair of terminals
            ("ioctl", [0, 0x4004_9409, 0, 0]), // FICLONE
            ("ioctl", [0, 0x8008_6601, 0, 0]), // the flags of a file (`lsattr`, `tar`)
            ("ioctl", [0, 0x8912, 0, 0]),      // the interfaces
            ("ptrace", [0x4206, 0, 0, 0]),     // PTRACE_SEIZE
            ("shmget", [0, 4096, 0o1600, 0]),
            ("semctl", [0, 0, 16, 0]),
            ("copy_file_range", [3, 0, 4, 0]),
            ("memfd_create", [0, 3, 0, 0]),
            ("sched_setscheduler", [0, 0x4000_0003, 0, 0]),
            ("renameat2", [0, 0, 0, 0]),
        ] {
            assert!(ask(name, arguments), "{name} {arguments:x?}");
        }
    }
}
