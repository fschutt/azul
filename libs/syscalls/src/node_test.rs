use super::*;
use crate::{
    calls,
    details::{Detail, Heard, Row},
    tests::run,
    PARTS,
};

const MACHINES: [Machine; 2] = [Machine::X86_64, Machine::Arm64];

/// A filter, and how it answers.
struct Bed {
    node: Node,
    machine: Machine,
    filter: Vec<Step>,
}

impl Bed {
    fn all() -> Vec<Bed> {
        MACHINES.into_iter().flat_map(|machine| Node::ALL.map(|node| Bed { node, machine, filter: compiled(machine, node) })).collect()
    }

    /// `None` for a call that this machine does not have.
    fn ask(&self, name: &str, arguments: &[u64]) -> Option<u32> {
        let mut all = [0; 6];
        all[..arguments.len()].copy_from_slice(arguments);
        Some(run(&self.filter, self.machine.way(), number_of(name, self.machine)?, all))
    }

    #[track_caller]
    fn is_open(&self, name: &str, arguments: &[u64]) {
        if let Some(answer) = self.ask(name, arguments) {
            assert_eq!(answer, OPEN, "{name} {arguments:x?} for {:?} on {:?}", self.node, self.machine);
        }
    }

    #[track_caller]
    fn is_closed(&self, name: &str, arguments: &[u64]) {
        if let Some(answer) = self.ask(name, arguments) {
            assert_ne!(answer, OPEN, "{name} {arguments:x?} for {:?} on {:?}", self.node, self.machine);
        }
    }
}

/// Values that fit to every line: the first of a row, and no flag that is not asked for.
fn right(lines: &[Line]) -> [u64; 6] {
    let mut out = [0; 6];
    for line in lines {
        let at = line.argument as usize;
        match &line.detail {
            Detail::Among(rows) | Detail::Field(_, rows) => out[at] |= u64::from(rows[0].0),
            Detail::With(mask) => out[at] |= u64::from(*mask),
            Detail::Pairs(pairs) => (out[at], out[at + 1]) = (u64::from(pairs[0].0), u64::from(pairs[0].1[0].0)),
            Detail::Kinds(kinds) => (out[at], out[at + 1], out[at + 2]) = (u64::from(kinds[0].family), u64::from(kinds[0].of), u64::from(kinds[0].protocols[0].0)),
            Detail::Bits(_) | Detail::BehindAPointer => {}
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
        Detail::With(mask) => value & mask == *mask,
        Detail::Field(mask, rows) => holds(rows, value & mask),
        Detail::Pairs(_) | Detail::Kinds(_) | Detail::BehindAPointer => true,
    })
}

/// Numbers to try: the small ones, each bit alone and with a small number, and the neighbours of every number that the lines have.
fn tries(lines: &[Line]) -> Vec<u32> {
    let mut out: Vec<u32> = (0..2100).chain((0..32).flat_map(|bit| (0..4).map(move |low| 1 << bit | low))).collect();
    for line in lines {
        match &line.detail {
            Detail::Among(rows) | Detail::Field(_, rows) => out.extend(rows.iter().flat_map(|(first, last)| [first.wrapping_sub(1), *first, *last, last.wrapping_add(1)])),
            Detail::Bits(mask) | Detail::With(mask) => out.extend([*mask, mask & (mask - 1), !*mask]),
            Detail::Pairs(_) | Detail::Kinds(_) | Detail::BehindAPointer => {}
        }
    }
    out
}

/// `all`, or words of programs, each once and in the order of [`Node::ALL`]. A word that no program has would close the call without a sound.
fn is_whose(whose: &str) -> bool {
    let named: Vec<&str> = Node::ALL.iter().map(|node| node.word()).filter(|word| whose.split(',').any(|there| there == *word)).collect();
    whose == "all" || named.join(",") == whose
}

#[test]
fn every_line_can_be_read_and_names_a_call() {
    for line in part_of(LIST, "open") {
        let words: Vec<&str> = line.split(' ').collect();
        assert!(is_whose(words[1]), "{line}");
        assert!(words.len() == 2 || read(&words[2..]).is_some(), "{line}");
        assert!(MACHINES.iter().any(|machine| number_of(words[0], *machine).is_some()), "{line}");
    }
    for line in part_of(LIST, "quiet") {
        let (name, whose) = line.split_once(' ').unwrap_or((line, "all"));
        assert!(is_whose(whose) && MACHINES.iter().any(|machine| number_of(name, *machine).is_some()), "{line}");
        assert!(Node::ALL.iter().filter(|node| node.is_in(whose)).all(|node| !open(*node).contains_key(name)), "{line} is open too");
    }
    assert!(["both", "logs,store", "store,store", "shop", ""].iter().all(|whose| !is_whose(whose)));
    for bad in ["1", "among 3", "1 among 3-1", "1 among", "1 bits", "1 pairs", "1 pairs 1", "5 pairs 1:2", "0 kinds 2:1", "4 kinds 2:1:0", "0 kinds 2:17:0", "6 bits 1", "1 pointer", "1 all"] {
        assert_eq!(read(&bad.split(' ').collect::<Vec<_>>()), None, "{bad}");
    }
}

/// The question comes from the source of the kernel and not from our list: an open call with a parameter named `flags`, `cmd` or `op` says how it stands.
#[test]
fn every_choice_of_an_open_call_has_a_line() {
    let mut missing = Vec::new();
    for node in Node::ALL {
        for (name, lines) in open(node) {
            let Some(choices) = kernel::choices(name) else {
                missing.push(format!("{name}: nobody has read it in the source of the kernel (kernel.txt, `details`)"));
                continue;
            };
            let lines = lines.unwrap();
            for (at, pointer) in choices {
                let said = lines.iter().any(|line| {
                    let more = match line.detail {
                        Detail::Pairs(_) => 1,
                        Detail::Kinds(_) => 2,
                        _ => 0,
                    };
                    (line.argument..=line.argument + more).contains(&at) && (line.detail == Detail::BehindAPointer) == pointer
                });
                if !said {
                    missing.push(format!("{name}: the argument {at} for {node:?}"));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

/// A choice in the memory of the program is open whatever it says. Each has a reason in the list, and a new one is a decision.
#[test]
fn a_choice_behind_a_pointer_is_counted() {
    let of = |node| -> Vec<&str> { open(node).into_iter().filter(|(_, lines)| lines.iter().flatten().any(|line| line.detail == Detail::BehindAPointer)).map(|(name, _)| name).collect() };
    for node in Node::ALL {
        let wanted: &[&str] = match node {
            Node::Store | Node::Door => &["recvmmsg", "recvmsg", "sendmsg"],
            Node::Logs | Node::Keys | Node::Rows | Node::Copy | Node::Installer | Node::Disks | Node::Orders | Node::Packets => &["recvmsg", "sendmsg"],
        };
        assert_eq!(of(node), wanted, "{node:?}");
    }
}

/// Each argument with a line, asked with what stands there and with what does not. A number that no kernel has yet is refused.
#[test]
fn a_value_that_the_list_does_not_have_is_refused() {
    for bed in Bed::all() {
        for (name, lines) in open(bed.node) {
            let lines = lines.unwrap();
            let good = right(&lines);
            bed.is_open(name, &good);
            for line in &lines {
                let at = line.argument as usize;
                match &line.detail {
                    Detail::Among(_) | Detail::Bits(_) | Detail::With(_) | Detail::Field(..) => {
                        for value in tries(&lines) {
                            let mut arguments = good;
                            arguments[at] = u64::from(value);
                            let Some(answer) = bed.ask(name, &arguments) else { continue };
                            assert_eq!(answer == OPEN, fits(&lines, line.argument, value), "{name} {at} {value:#x} for {:?}: {answer:#x}", bed.node);
                            // what stands above the 32 bits that the kernel reads changes nothing, and is refused where it reads all 64
                            arguments[at] |= 1 << 40;
                            let wide = kernel::wide(name).contains(&line.argument);
                            assert_eq!(bed.ask(name, &arguments).unwrap() == OPEN, answer == OPEN && !wide, "{name} {at} {value:#x} with a bit above");
                        }
                    }
                    Detail::Pairs(pairs) => {
                        for (level, option) in (0..300).flat_map(|level| (0..200).map(move |option| (level, option))) {
                            let mut arguments = good;
                            (arguments[at], arguments[at + 1]) = (u64::from(level), u64::from(option));
                            let right = pairs.iter().any(|(there, options)| *there == level && holds(options, option));
                            assert_eq!(bed.ask(name, &arguments).unwrap() == OPEN, right, "{name} {level} {option} for {:?}", bed.node);
                        }
                    }
                    Detail::Kinds(kinds) => {
                        for (family, of, protocol) in (0..50).flat_map(|family| (0..11).flat_map(move |of| (0..270).map(move |protocol| (family, of, protocol)))) {
                            let right = kinds.iter().any(|kind| kind.family == family && kind.of == of && holds(&kind.protocols, protocol));
                            // SOCK_CLOEXEC and SOCK_NONBLOCK change nothing, and a flag that does not exist closes it
                            for (flags, fine) in [(0, true), (0x8_0800, true), (0x10, false), (0x100_0000, false)] {
                                let answer = bed.ask(name, &[u64::from(family), u64::from(of | flags), u64::from(protocol)]).unwrap();
                                assert_eq!(answer == OPEN, right && fine, "{name} {family} {of} {flags:#x} {protocol} for {:?}", bed.node);
                            }
                        }
                    }
                    Detail::BehindAPointer => {}
                }
            }
        }
    }
}

/// By their names, so that a wrong number in the list does not go through because the other tests read the same list.
#[test]
fn what_a_program_that_was_taken_over_would_want_is_closed() {
    let closed: [(&str, &[u64]); 60] = [
        ("execve", &[]),
        ("execveat", &[]),
        ("fork", &[]),
        ("vfork", &[]),
        ("clone", &[0x11]),              // a process: SIGCHLD and no flag
        ("clone", &[0x4111]),            // CLONE_VM and CLONE_VFORK, as posix_spawn makes one
        ("clone", &[0x7E02_0000]),       // namespaces
        ("clone", &[0x1000_0000 | 0x3D_0F00]), // a thread with a user namespace
        ("clone3", &[]),
        ("ptrace", &[]),
        ("process_vm_readv", &[]),
        ("process_vm_writev", &[]),
        ("kill", &[]),
        ("pidfd_open", &[]),
        ("pidfd_send_signal", &[]),
        ("mmap", &[0, 4096, 7, 0x22]),   // memory that can be written and run
        ("mmap", &[0, 4096, 5, 0x02]),   // a library
        ("mprotect", &[0, 4096, 5]),     // what was written is to be run
        ("mprotect", &[0, 4096, 4]),
        ("memfd_create", &[]),
        ("seccomp", &[1, 0]),
        ("prctl", &[22, 2]),             // PR_SET_SECCOMP
        ("prctl", &[1, 0]),              // PR_SET_PDEATHSIG
        ("prctl", &[4, 1]),              // PR_SET_DUMPABLE
        ("prctl", &[47, 2]),             // PR_CAP_AMBIENT
        ("landlock_create_ruleset", &[]),
        ("landlock_restrict_self", &[]),
        ("io_uring_setup", &[]),
        ("openat2", &[]),                // its flags lie behind a pointer
        ("openat", &[0, 0, 3]),          // neither to read nor to write
        ("openat", &[0, 0, 0x41_0002]),  // O_TMPFILE
        ("fcntl", &[3, 8]),              // F_SETOWN: a signal to another process
        ("fcntl", &[3, 1024]),           // F_SETLEASE
        ("fcntl", &[3, 1033]),           // F_ADD_SEALS
        ("ioctl", &[0, 0x5412]),         // TIOCSTI
        ("ioctl", &[3, 0x2285]),         // SG_IO: a command straight to a disk
        ("ioctl", &[3, 0x4004_9409]),    // FICLONE
        ("prlimit64", &[1, 7]),          // the limits of init
        ("socket", &[1, 1, 0]),          // a socket of this machine
        ("socket", &[1, 2, 0]),
        ("socketpair", &[1, 2, 0]),      // a pair of datagrams sends to any socket of this machine by its path
        ("socket", &[17, 3, 0]),         // AF_PACKET: every packet of the machine
        ("socket", &[2, 3, 1]),          // SOCK_RAW
        ("socket", &[2, 1, 132]),        // SCTP
        ("socket", &[2, 1, 262]),        // MPTCP: past the rules of Landlock for ports
        ("socket", &[2, 2, 136]),        // UDP-Lite
        ("socket", &[16, 3, 12]),        // NETLINK_NETFILTER: the firewall
        ("socket", &[16, 3, 9]),         // NETLINK_AUDIT
        ("socket", &[40, 1, 0]),         // AF_VSOCK
        ("setsockopt", &[3, 1, 26]),     // SO_ATTACH_FILTER
        ("setsockopt", &[3, 1, 36]),     // SO_MARK: the mark that the firewall looks at
        ("setsockopt", &[3, 6, 31]),     // TCP_ULP
        ("recvmsg", &[3, 0, 1]),         // MSG_OOB
        ("sendto", &[3, 0, 1, 0x2000_0000]), // MSG_FASTOPEN
        ("sendto", &[3, 0, 1, 0x800_0000]),  // MSG_SPLICE_PAGES
        ("chmod", &[0, 0o4755]),           // a file that runs as its owner
        ("fchmod", &[3, 0o4755]),
        ("fchmodat", &[0, 0, 0o2755]),
        ("flock", &[3, 1]),                // to wait for a lock without an end
        ("flock", &[3, 2]),
    ];
    for bed in Bed::all() {
        for (name, arguments) in closed {
            bed.is_closed(name, arguments);
        }
        // what `calls.txt` has for native jobs, and nobody wrote down here
        let open = open(bed.node);
        for (name, _) in PARTS.iter().flat_map(|part| calls(part, bed.machine)) {
            if !open.contains_key(name) {
                bed.is_closed(name, &[]);
            }
        }
        // a number that no kernel has yet
        assert_eq!(run(&bed.filter, bed.machine.way(), 600, [0; 6]), TRAP | 38);
    }
}

#[test]
fn what_a_program_does_every_day_is_open() {
    let open: [(&str, &[u64]); 13] = [
        ("mmap", &[0, 4096, 3, 0x22]),
        ("mmap", &[0, 4096, 0, 0x2_4022]), // room for a stack: MAP_NORESERVE, MAP_STACK
        ("mprotect", &[0, 4096, 3]),
        ("clone", &[0x7D_0F00]), // a thread of musl
        ("clone", &[0x3D_0F00]), // a thread of glibc
        ("futex", &[0, 0x189]),  // FUTEX_WAIT_BITSET with both flags
        ("futex", &[0, 0x81]),
        ("recvfrom", &[3, 0, 1, 2]),
        ("sendto", &[3, 0, 1, 0x4000]),
        ("recvmsg", &[3, 0, 0x4000_0000]), // sockets that init hands over
        ("fcntl", &[3, 1030]),             // F_DUPFD_CLOEXEC
        ("prlimit64", &[0, 7]),
        ("prctl", &[15]),
    ];
    // for a program that does many things at once. These three do one thing and end
    let of_a_runtime: [(&str, &[u64]); 2] = [("socketpair", &[1, 0x8_0801, 0]), ("ioctl", &[3, 0x5421])];
    for bed in Bed::all() {
        for (name, arguments) in open {
            bed.is_open(name, arguments);
        }
        for (name, arguments) in of_a_runtime {
            if matches!(bed.node, Node::Disks | Node::Orders | Node::Packets) { bed.is_closed(name, arguments) } else { bed.is_open(name, arguments) }
        }
    }
}

/// What a program does with files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Files {
    None,
    Reads,
    Writes,
}

/// Whether a program makes connections itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Network {
    Closed,
    Open,
}

fn opens(node: Node) -> (Files, Network) {
    match node {
        Node::Store | Node::Logs => (Files::Writes, Network::Open),
        // they get no folder where they could write either (`locks.rs` of azinit). `openat` itself does not tell the two apart
        Node::Rows | Node::Copy => (Files::Reads, Network::Open),
        Node::Keys | Node::Orders => (Files::Writes, Network::Closed),
        Node::Door | Node::Installer | Node::Disks | Node::Packets => (Files::None, Network::Closed),
    }
}

/// The programs that read files and make connections themselves, and those that have what init handed to them. A stranger speaks to the second kind: whoever takes
/// one over finds no way to a file or to another computer. The keys of the server lie in files, so the program that has them has no connection.
#[test]
fn a_program_that_opens_nothing_opens_nothing() {
    let reads: [(&str, &[u64]); 2] = [
        ("openat", &[0, 0, 0o2_600_000]), // a folder that is no link
        ("statx", &[0xFFFF_FF9C, 0, 0x100]),
    ];
    let connects: [(&str, &[u64]); 5] = [
        ("socket", &[2, 0x8_0801, 0]),
        ("socket", &[10, 0x8_0801, 6]),
        ("socket", &[2, 0x8_0802, 17]),
        ("connect", &[3, 0, 16]),
        ("setsockopt", &[3, 6, 1]), // TCP_NODELAY
    ];
    let writes: [(&str, &[u64]); 4] = [
        ("openat", &[0, 0, 0o2_100_301]), // O_WRONLY, O_CREAT, O_EXCL, O_LARGEFILE of x86-64, O_CLOEXEC
        ("mkdirat", &[3]),
        ("renameat", &[3]),
        ("unlinkat", &[3, 0, 0x200]),
    ];
    for bed in Bed::all() {
        let (files, network) = opens(bed.node);
        for (name, arguments) in reads {
            if files == Files::None { bed.is_closed(name, arguments) } else { bed.is_open(name, arguments) }
        }
        for (name, arguments) in connects {
            if network == Network::Open { bed.is_open(name, arguments) } else { bed.is_closed(name, arguments) }
        }
        for (name, arguments) in writes {
            match (files, name) {
                (Files::Writes, "mkdirat") if bed.node == Node::Keys => bed.is_closed(name, arguments),
                (Files::Writes, _) => bed.is_open(name, arguments),
                (Files::Reads, "openat") => {}
                (Files::Reads | Files::None, _) => bed.is_closed(name, arguments),
            }
        }
        let calls = open(bed.node);
        if files == Files::None {
            for name in ["open", "openat", "stat", "statx", "newfstatat", "access", "faccessat", "faccessat2", "readlink", "readlinkat", "getdents64", "pread64", "pwrite64"] {
                assert!(!calls.contains_key(name), "{name} for {:?}", bed.node);
            }
        }
        if network == Network::Closed {
            for name in ["bind", "listen", "accept", "accept4", "connect", "socket"] {
                assert!(!calls.contains_key(name), "{name} for {:?}", bed.node);
            }
        }
    }
}

/// The mode of a file is changed by the two that keep the orders of the operator, and nobody makes a file that runs as its owner.
#[test]
fn a_mode_is_changed_by_two_programs() {
    for bed in Bed::all() {
        let may = matches!(bed.node, Node::Store | Node::Orders);
        for (name, arguments) in [("chmod", [0, 0o600, 0]), ("fchmod", [3, 0o600, 0]), ("fchmodat", [0, 0, 0o600]), ("flock", [3, 6, 0])] {
            if may { bed.is_open(name, &arguments) } else { bed.is_closed(name, &arguments) }
        }
    }
}

/// The door makes the pairs over which the store answers it. No other program makes one that keeps its messages apart.
#[test]
fn a_program_asks_only_its_own_things_of_a_socket() {
    for bed in Bed::all() {
        let door = bed.node == Node::Door;
        assert_eq!(bed.ask("socketpair", &[1, 0x8_0805, 0]) == Some(OPEN), door, "{:?}", bed.node);
        // SO_RCVTIMEO: the link of the installer, and a question of the store to `keys`
        assert_eq!(bed.ask("setsockopt", &[3, 1, 20]) == Some(OPEN), matches!(bed.node, Node::Store | Node::Installer), "{:?}", bed.node);
        // UDP_GRO, for QUIC
        assert_eq!(bed.ask("setsockopt", &[3, 17, 104]) == Some(OPEN), door || bed.node == Node::Store, "{:?}", bed.node);
        assert_eq!(open(bed.node).contains_key("setsockopt"), !matches!(bed.node, Node::Keys | Node::Disks | Node::Orders | Node::Packets), "{:?} has no socket to set", bed.node);
    }
}

/// init keeps the ends of the lines of the door and gives them to the next door. One that was taken over could end them for good with one call.
#[test]
fn the_door_cannot_shut_a_line_for_the_next_one() {
    for bed in Bed::all() {
        let may = !matches!(bed.node, Node::Door | Node::Keys | Node::Disks | Node::Orders | Node::Packets);
        for how in 0..3 {
            assert_eq!(bed.ask("shutdown", &[3, how]) == Some(OPEN), may, "{:?}", bed.node);
        }
    }
}

/// SG_IO can overwrite a disk and its firmware. The one program that has it does nothing else with a device: it is asked neither for the size of the disk nor to empty it.
#[test]
fn one_program_speaks_to_the_disk_itself() {
    for bed in Bed::all() {
        assert_eq!(bed.ask("ioctl", &[0, 0x2285]) == Some(OPEN), bed.node == Node::Disks, "{:?}", bed.node);
        // BLKRRPART, BLKFLSBUF, BLKDISCARD, SG_SCSI_RESET, and the terminal
        if bed.node == Node::Disks {
            for other in [0x125F, 0x1261, 0x1277, 0x2284, 0x5401] {
                bed.is_closed("ioctl", &[0, other]);
            }
        }
    }
}

/// s3d alone opens a port and takes room for a large file.
#[test]
fn every_program_but_the_store_has_less() {
    for bed in Bed::all() {
        for (name, arguments) in [
            ("listen", [3, 128, 0]),
            ("accept4", [3, 0, 0]),
            ("fallocate", [3, 0, 0]),
            ("ioprio_set", [1, 0, 0x4007]),
            ("socket", [16, 3, 0]),
        ] {
            match bed.node {
                Node::Store => bed.is_open(name, &arguments),
                Node::Logs | Node::Door | Node::Keys | Node::Rows | Node::Copy | Node::Installer | Node::Disks | Node::Orders | Node::Packets => {
                    bed.is_closed(name, &arguments);
                }
            }
        }
        // room is taken for a file; nothing is cut out of it, and nothing is moved
        assert!((1..256).all(|mode| bed.ask("fallocate", &[3, mode]) != Some(OPEN)));
    }
}

/// What a refused call answers, and whether the log has it.
#[test]
fn a_refusal_names_its_error_and_is_said_unless_it_is_a_habit() {
    for bed in Bed::all() {
        for (name, arguments, word) in [
            ("ptrace", vec![], TRAP | 38),
            ("mprotect", vec![0, 4096, 7], TRAP | 13),
            ("socket", vec![17, 3, 0], TRAP | 97),
            // TIOCSTI: it types into a terminal
            ("ioctl", vec![3, 0x5412], TRAP | 25),
            ("setsockopt", vec![3, 1, 26], TRAP | 92),
            ("fcntl", vec![3, 1024], TRAP | 22),
            ("sendto", vec![3, 0, 1, 1], TRAP | 1),
            // glibc tries it for each thread, and goes on with `clone`
            ("clone3", vec![], NOT_THERE),
            // a program is started with all signals blocked, so no signal can answer
            ("clone", vec![0x4111], REFUSED),
            ("pipe2", vec![], NOT_THERE),
            // a library for cryptography asks whether the kernel looks at the number
            ("madvise", vec![0, 0, 0xFFFF_FFFF], NO_SUCH_SETTING),
        ] {
            // a call that a program does not have at all answers as one that no kernel has
            let is_there = quiet(bed.node).any(|there| there == name) || open(bed.node).contains_key(name);
            assert_eq!(bed.ask(name, &arguments), Some(if is_there { word } else { TRAP | 38 }), "{name} for {:?}", bed.node);
        }
        // the standard library looks into /proc and /sys for the number of processors, and a program that opens nothing goes on without
        if bed.node == Node::Door {
            assert_eq!(bed.ask("openat", &[0, 0, 0]), Some(NOT_THERE));
        }
    }
    let quiet: Vec<&str> = open(Node::Store).into_iter().filter(|(_, lines)| lines.iter().flatten().any(|line| line.heard == Heard::Quiet)).map(|(name, _)| name).collect();
    assert_eq!(quiet, ["clone", "madvise", "prctl"]);
}

#[test]
fn a_program_of_another_kind_ends_and_the_kernel_takes_the_filter() {
    for bed in Bed::all() {
        assert_eq!(run(&bed.filter, 0x4000_0003, 1, [0; 6]), crate::END);
        assert_ne!(run(&bed.filter, bed.machine.way(), 0x4000_0000, [0; 6]), OPEN);
        // BPF_MAXINSNS
        assert!(bed.filter.len() < 4096, "{}", bed.filter.len());
    }
}
