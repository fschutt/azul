use super::*;

/// The kernel's part: runs the filter over one call.
pub(crate) fn run(filter: &[Step], way: u32, number: u32, arguments: [u64; 6]) -> u32 {
    let word = |at: u32| match at {
        0 => number,
        4 => way,
        _ => {
            let argument = arguments[(at as usize - 16) / 8];
            if at % 8 == 0 { argument as u32 } else { (argument >> 32) as u32 }
        }
    };
    let (mut at, mut held) = (0usize, 0u32);
    loop {
        let step = filter[at];
        at += 1;
        let jump = |yes: bool| usize::from(if yes { step.yes } else { step.no });
        match step.code {
            LOAD => held = word(step.k),
            EQUAL => at += jump(held == step.k),
            ABOVE => at += jump(held >= step.k),
            ANY_BIT => at += jump(held & step.k != 0),
            AND => held &= step.k,
            JUMP => at += step.k as usize,
            ANSWER => return step.k,
            other => panic!("{other}"),
        }
    }
}

fn number(machine: Machine, name: &str) -> u32 {
    number_of(name, machine).unwrap_or_else(|| panic!("{name} is not in the list"))
}

fn job(machine: Machine, bound: bool) -> Vec<Step> {
    compiled(machine, Who::Job { bound }, Told::Nobody)
}

/// One step more than a comparison can jump over, and a few sizes around it.
#[test]
fn a_long_rule_is_jumped_over_whole() {
    let machine = Machine::X86_64;
    for length in [1, 254, 255, 256, 257, 1000] {
        // steps that change nothing, and the answer
        let mut then = vec![Step { code: AND, yes: 0, no: 0, k: u32::MAX }; length - 1];
        then.push(answer(OPEN));
        let filter = [begun(machine), when(7, &then), when(8, &[answer(REFUSED)]), vec![answer(NOT_THERE)]].concat();
        assert_eq!([7, 8, 9].map(|number| run(&filter, machine.way(), number, [0; 6])), [OPEN, REFUSED, NOT_THERE], "{length} steps");
    }
}

#[test]
fn what_the_list_names_is_open_and_everything_else_is_not_there() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = job(machine, false);
        assert!(filter.len() < 4096, "{}", filter.len());
        let open: Vec<u32> = calls("open", machine).iter().map(|(_, number)| *number).collect();
        let pretended: Vec<u32> = calls("pretend", machine).iter().map(|(_, number)| *number).collect();
        let lends: Vec<u32> = calls("lends", machine).iter().map(|(_, number)| *number).collect();
        let asked: Vec<u32> = calls("asked", machine).iter().map(|(_, number)| *number).collect();
        assert!(open.len() > 200, "{}", open.len());
        for number in (0..700).filter(|number| !asked.contains(number)) {
            let right = if open.contains(&number) { OPEN } else if pretended.contains(&number) { PRETEND } else if lends.contains(&number) { NOT_THESE } else { NOT_THERE };
            assert_eq!(run(&filter, machine.way(), number, [0; 6]), right, "{machine:?} {number}");
            assert_eq!(run(&filter, machine.way(), number, [u64::MAX; 6]), right, "{machine:?} {number}");
        }
    }
}

#[test]
fn programs_of_32_bit_end_and_x32_finds_nothing() {
    let filter = job(Machine::X86_64, false);
    // AUDIT_ARCH_I386, AUDIT_ARCH_ARM and the other machine
    for way in [0x4000_0003, 0x4000_0028, Machine::Arm64.way(), 0] {
        assert_eq!(run(&filter, way, 0, [0; 6]), END, "{way:x}");
    }
    assert_eq!(run(&filter, Machine::X86_64.way(), X32, [0; 6]), NOT_THERE);
    assert_eq!(run(&filter, Machine::X86_64.way(), X32 + 59, [0; 6]), NOT_THERE);
    assert_eq!(run(&filter, Machine::X86_64.way(), u32::MAX, [0; 6]), NOT_THERE);
}

#[test]
fn a_process_a_socket_and_a_terminal_are_looked_at() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = job(machine, false);
        let ask = |name: &str, arguments: [u64; 3]| run(&filter, machine.way(), number(machine, name), [arguments[0], arguments[1], arguments[2], 7, 7, 7]);
        // a fork and a thread; then each namespace, alone and among the flags of a thread
        for plain in [17, 0x3D_0F00, 0x0120_0011] {
            assert_eq!(ask("clone", [plain, 0, 0]), OPEN);
        }
        for bit in [17, 25, 26, 27, 28, 29, 30] {
            assert_eq!(ask("clone", [1 << bit, 0, 0]), REFUSED, "{bit}");
            assert_eq!(ask("clone", [0x3D_0F00 | 1 << bit | 1 << 40, 0, 0]), REFUSED, "{bit}");
        }
        for family in 0..60 {
            let open = [1, 2, 10].contains(&family);
            assert_eq!(ask("socket", [family, 1, 0]) == OPEN, open || family == 16, "{family}");
            assert_eq!(ask("socket", [family, 1, 6]), if open { OPEN } else { NO_SUCH_SOCKET }, "{family}");
            // the kernel reads 32 bit of the family: what stands above them changes nothing
            assert_eq!(ask("socket", [family | 1 << 32, 1, 6]) == OPEN, open, "{family}");
        }
        // the kernel makes pairs of two families, and only those of this machine are open
        assert_eq!((ask("socketpair", [1, 1, 0]), ask("socketpair", [30, 1, 0]), ask("socketpair", [1 << 32 | 30, 1, 0])), (OPEN, NO_SUCH_SOCKET, NO_SUCH_SOCKET));
        assert_eq!(ask("fallocate", [3, 0, 0]), NOT_ON_THIS_DISK);
        assert_eq!([15, 22, 35, 82].map(|setting| ask("prctl", [setting, 0, 0])), [OPEN, OPEN, NO_SUCH_SETTING, NO_SUCH_SETTING]);
        assert_eq!(ask("ioctl", [0, 0x5423, 0]), REFUSED);
        // a file that is reserved whole, by the older names of the call
        assert_eq!([0x4030_5828, 0x4030_582A, 0x4030_5839].map(|kind| ask("ioctl", [0, kind, 0])), [NOT_ON_THIS_DISK; 3]);
        assert_eq!((ask("personality", [0, 0, 0]), ask("personality", [0x40000, 0, 0])), (OPEN, REFUSED));
        assert_eq!((ask("ioctl", [0, 0x5401, 0]), ask("ioctl", [0, 0x5412, 0]), ask("ioctl", [0, 0x541C | 1 << 32, 0])), (OPEN, REFUSED, REFUSED));
    }
}

#[test]
fn what_docker_and_podman_close_is_closed_here_too() {
    // the numbers of x86-64
    let closed = [
        ("unshare", 272), ("setns", 308), ("mount", 165), ("umount2", 166), ("pivot_root", 155), ("chroot", 161), ("fsopen", 430), ("fsconfig", 431), ("fsmount", 432), ("fspick", 433), ("open_tree", 428), ("move_mount", 429),
        ("mount_setattr", 442), ("clone3", 435), ("keyctl", 250), ("add_key", 248), ("request_key", 249), ("bpf", 321), ("perf_event_open", 298), ("userfaultfd", 323), ("open_by_handle_at", 304), ("name_to_handle_at", 303),
        ("io_uring_setup", 425), ("io_uring_enter", 426), ("io_uring_register", 427), ("init_module", 175), ("finit_module", 313), ("delete_module", 176), ("kexec_load", 246), ("kexec_file_load", 320), ("reboot", 169), ("swapon", 167),
        ("swapoff", 168), ("settimeofday", 164), ("clock_settime", 227), ("acct", 163), ("syslog", 103), ("pidfd_getfd", 438), ("kcmp", 312), ("process_madvise", 440), ("mbind", 237), ("set_mempolicy", 238), ("get_mempolicy", 239),
        ("fanotify_init", 300), ("quotactl", 179), ("quotactl_fd", 443), ("iopl", 172), ("ioperm", 173), ("nfsservctl", 180), ("lookup_dcookie", 212), ("uselib", 134), ("ustat", 136), ("sysfs", 139), ("vhangup", 153),
        ("move_pages", 279), ("migrate_pages", 256), ("process_vm_writev_of_a_newer_kernel", 600),
    ];
    let filter = job(Machine::X86_64, false);
    for (name, number) in closed {
        assert_ne!(run(&filter, Machine::X86_64.way(), number, [0; 6]), OPEN, "{name}");
    }
}

#[test]
fn a_box_that_is_held_to_its_processors_chooses_no_others() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let affinity = number(machine, "sched_setaffinity");
        assert_eq!(run(&job(machine, true), machine.way(), affinity, [0; 6]), NOT_THERE);
        assert_eq!(run(&job(machine, false), machine.way(), affinity, [0; 6]), OPEN);
    }
}

#[test]
fn each_call_stands_once_in_the_list() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let mut all: Vec<u32> = PARTS.iter().flat_map(|part| calls(part, machine)).map(|(_, number)| number).collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
        // what every program starts with
        for name in ["execve", "openat", "read", "write", "mmap", "exit_group", "futex", "wait4", "statx"] {
            assert!(calls("open", machine).iter().any(|(there, _)| *there == name), "{name}");
        }
    }
}

/// What an engine meets for one call: with a watch, and without.
fn engine(machine: Machine, who: Who, name: &str, arguments: [u64; 3]) -> (u32, u32) {
    let ask = |told| run(&compiled(machine, who, told), machine.way(), number(machine, name), [arguments[0], arguments[1], arguments[2], 7, 7, 7]);
    (ask(Told::ToTheWatch), ask(Told::Nobody))
}

#[test]
fn the_list_of_the_engine_is_a_part_of_the_other_one_and_every_name_of_it_is_known() {
    for part in ["open", "asked", "quiet", "pretend", "host", "last", "ci"] {
        for name in named(part) {
            assert!(PARTS.iter().any(|part| part_of(CALLS, part).any(|line| line.split(' ').next() == Some(name))), "{name}");
        }
    }
    for machine in [Machine::X86_64, Machine::Arm64] {
        let open = list("open", Who::Engine, machine);
        let wide: Vec<_> = calls("open", machine).into_iter().chain(calls("asked", machine)).collect();
        assert!(open.len() > 60 && open.len() * 3 < wide.len() * 2, "{} of {}", open.len(), wide.len());
        assert!(open.iter().all(|one| wide.contains(one)));
        for who in [Who::Engine, Who::Host] {
            assert!(compiled(machine, who, Told::ToTheWatch).len() < 4096);
        }
    }
}

#[test]
fn an_engine_is_refused_what_its_list_does_not_name_and_the_watch_hears_of_it() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for who in [Who::Engine, Who::Host] {
            for name in ["ptrace", "process_vm_readv", "process_vm_writev", "unshare", "setns", "mount", "chroot", "keyctl", "add_key", "bpf", "userfaultfd", "perf_event_open", "vmsplice", "tee", "memfd_create", "execveat", "pidfd_getfd", "shmget", "msgget", "mq_open", "inotify_init1", "io_setup", "truncate"] {
                assert_eq!(engine(machine, who, name, [0; 3]), (TELL, NOT_THERE), "{name}");
            }
            for family in (0..60).filter(|family| ![1, 2, 10].contains(family)) {
                assert_eq!(engine(machine, who, "socket", [family, 1, 9]), (TELL, NO_SUCH_SOCKET), "{family}");
            }
            // PostgreSQL shares memory between its processes, and the engine makes it with this one flag (MFD_CLOEXEC). The others are for seals, huge pages and the right to execute
            assert_eq!([1, 0, 2, 3, 4, 5, 8, 9, 16, 17, 1 | 21 << 26].map(|flags| engine(machine, who, "memfd_create", [0, flags, 0]) == (OPEN, OPEN)), [true, false, false, false, false, false, false, false, false, false, false]);
            // The one that a look-up of a name asks for is refused as well, and an engine that does it raises no alarm.
            let told = if who == Who::Engine { NO_SUCH_SOCKET } else { TELL };
            assert_eq!(engine(machine, who, "socket", [16, 3, 0]), (told, NO_SUCH_SOCKET));
            assert_eq!(engine(machine, who, "clone", [1 << 28, 0, 0]), (TELL, REFUSED));
            assert_eq!(engine(machine, who, "prlimit64", [77, 0, 0]), (TELL, REFUSED));
            assert_eq!(engine(machine, who, "ioctl", [0, 0x5412, 0]), (TELL, NO_SUCH_REQUEST));
            for (name, arguments) in [("clone", [0x3D_0F00, 0, 0]), ("prlimit64", [0; 3]), ("ioctl", [0, 0x5421, 0]), ("mmap", [0; 3]), ("futex", [0; 3]), ("socketpair", [1, 1, 0])] {
                assert_eq!(engine(machine, who, name, arguments), (OPEN, OPEN), "{name}");
            }
            // a socket of a pair of datagrams can send to every socket of this machine by its path, so an engine gets no such pair
            let closed = (TELL, NO_SUCH_SOCKET);
            assert_eq!([2, 5, 2 | 0o2000000, 15, 1 | 1 << 20].map(|kind| engine(machine, who, "socketpair", [1, kind, 0])), [closed; 5]);
            assert_eq!((engine(machine, who, "socketpair", [1, 1, 6]), engine(machine, who, "socketpair", [1, 0o2004001, 0]).0), (closed, OPEN));
            // each flag of clone that nobody has named: a handle of the process (CLONE_PIDFD), a tracer, a child of the parent, and what comes later
            for bit in (8..32).filter(|bit| PLAIN_CLONE & 1 << bit == 0) {
                assert_eq!(engine(machine, who, "clone", [0x3D_0F00 | 1 << bit, 0, 0]), (TELL, REFUSED), "{bit}");
            }
            // a process of the C library, and one of Rust
            assert_eq!([0x0120_0011, 0x4111, 0x7D_0F00].map(|flags| engine(machine, who, "clone", [flags, 0, 0]).0), [OPEN; 3]);
            // with a listener or without: nobody but the watch knows which sockets have a port of the engine
            let watched = if who == Who::Engine { TELL } else { OPEN };
            assert_eq!(["connect", "bind", "listen"].map(|name| engine(machine, who, name, [3, 1, 16])), [(watched, watched); 3]);
            assert_eq!(engine(machine, who, "prctl", [1, 0, 0]).0, watched);
            assert_eq!([15, 4, 22, 35, 82].map(|setting| engine(machine, who, "prctl", [setting, 0, 0]).0), [OPEN, TELL, TELL, TELL, TELL]);
            // TCP_ULP and SO_ATTACH_FILTER; SO_REUSEPORT and TCP_NODELAY are what the engine sets
            assert_eq!((engine(machine, who, "setsockopt", [3, 6, 31]), engine(machine, who, "setsockopt", [3, 1, 26])), ((TELL, NO_SUCH_OPTION), (TELL, NO_SUCH_OPTION)));
            assert_eq!((engine(machine, who, "setsockopt", [3, 1, 15]), engine(machine, who, "setsockopt", [3, 6, 1])), ((OPEN, OPEN), (OPEN, OPEN)));
            assert_eq!(engine(machine, who, "clone3", [0; 3]), (NOT_THERE, NOT_THERE), "asked for by every C library, and not counted");
        }
        // Each of the two has the sockets that it needs, and not those of the other.
        let socket = |who, family| engine(machine, who, "socket", [family, 1, 0]).0;
        assert_eq!([1, 2, 10].map(|family| socket(Who::Engine, family)), [NO_SUCH_SOCKET, OPEN, OPEN]);
        assert_eq!([1, 2, 10].map(|family| socket(Who::Host, family)), [OPEN, TELL, TELL]);
        for (who, families, open) in [(Who::Engine, [2, 10].as_slice(), [(1, 0), (1, 6)].as_slice()), (Who::Host, &[1], &[(1, 0)])] {
            // compiled once: that reads both lists
            let filter = compiled(machine, who, Told::ToTheWatch);
            let ask = |family: u64, kind: u64, protocol: u64| run(&filter, machine.way(), number(machine, "socket"), [family, kind, protocol, 7, 7, 7]);
            for family in families {
                for (kind, protocol) in (0..32).flat_map(|kind| (0..300).map(move |protocol| (kind, protocol))) {
                    let right = match (who, kind, protocol) {
                        _ if open.contains(&(kind, protocol)) => OPEN,
                        // asked for by each look-up of a name, and not counted
                        (Who::Engine, 2, 0 | 17) => NO_SUCH_SOCKET,
                        _ => TELL,
                    };
                    assert_eq!(ask(*family, kind, protocol), right, "{family} {kind} {protocol}");
                }
                assert_eq!([0o2000001, 0o4001, 0o2004001, 1 << 16 | 1].map(|kind| ask(*family, kind, 0)), [OPEN, OPEN, OPEN, TELL]);
            }
        }
        assert_eq!((engine(machine, Who::Engine, "landlock_restrict_self", [0; 3]).0, engine(machine, Who::Host, "landlock_restrict_self", [0; 3]).0), (TELL, OPEN));
    }
}

/// One socket of a pair of datagrams can send to any socket of this machine by its path, for example to the one of the runner.
#[test]
fn the_host_of_the_sandboxes_gets_no_pair_of_datagrams() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        assert_eq!(engine(machine, Who::Host, "socketpair", [1, 2, 0]), (TELL, NO_SUCH_SOCKET), "{machine:?}");
        assert_eq!(engine(machine, Who::Host, "socketpair", [1, 1, 0]), (OPEN, OPEN), "{machine:?}: a pair of streams");
    }
}

/// `sendto` with `MSG_FASTOPEN` connects and sends in one call, and the rules for `connect` do not see it.
#[test]
fn an_engine_opens_no_connection_by_a_send() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = compiled(machine, Who::Engine, Told::ToTheWatch);
        let ask = |name: &str, arguments: [u64; 6]| run(&filter, machine.way(), number(machine, name), arguments);
        let connects = 0x2000_0000;
        assert_eq!([ask("sendto", [3, 0, 1, connects, 0, 16]), ask("sendmsg", [3, 0, connects, 0, 0, 0]), ask("sendmmsg", [3, 0, 1, connects, 0, 0])], [TELL; 3], "{machine:?}");
        assert_eq!([ask("sendto", [3, 0, 1, 0x4000, 0, 0]), ask("sendmsg", [3, 0, 0x4000, 0, 0, 0]), ask("sendmmsg", [3, 0, 1, 0x4000, 0, 0])], [OPEN; 3], "{machine:?}: MSG_NOSIGNAL");
    }
}

/// `CLONE_PIDFD` stands for every flag without a name in `PLAIN_CLONE`: it gives a handle on a process.
#[test]
fn an_engine_makes_a_thread_with_the_flags_that_have_a_name() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        assert_eq!(engine(machine, Who::Engine, "clone", [0x3D_0F00 | 0x1000, 0, 0]), (TELL, REFUSED), "{machine:?}");
        assert_eq!(engine(machine, Who::Engine, "clone", [0x3D_0F00, 0, 0]), (OPEN, OPEN), "{machine:?}: a thread of the C library");
    }
}

#[test]
fn an_engine_has_the_commands_for_files_that_have_a_name() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for who in [Who::Engine, Who::Host] {
            let filter = compiled(machine, who, Told::ToTheWatch);
            let ask = |command: u32| run(&filter, machine.way(), number(machine, "fcntl"), [3, u64::from(command), 0, 0, 0, 0]);
            assert!(COMMANDS.iter().all(|command| ask(*command) == OPEN), "{who:?}");
            let open: Vec<u32> = (0..3000).filter(|command| ask(*command) != TELL).collect();
            assert_eq!(open, COMMANDS, "{who:?}");
        }
        // F_SETOWN, F_SETOWN_EX, F_SETLEASE and F_SETDELEG, which came with Linux 6.19
        assert_eq!([8, 15, 1024, 1040].map(|command| engine(machine, Who::Engine, "fcntl", [3, command, 0])), [(TELL, NO_SUCH_SETTING); 4]);
    }
}

/// Landlock looks at no mode: an app could make the files of another site unreadable, or the engine's own for all sites.
#[test]
fn the_mode_of_a_file_stays_when_an_app_names_it_by_its_path() {
    let step = Who::CiEngine(Sockets { local: Local::Open, internet: Internet::Tcp });
    for machine in [Machine::X86_64, Machine::Arm64] {
        for who in [Who::Engine, Who::Host] {
            assert_eq!(engine(machine, who, "fchmodat", [3, 0, 0]), (PRETEND, PRETEND), "{who:?}");
        }
        // the watch looks at the open file of an app; a sandbox of the server functions changes no file
        assert_eq!((engine(machine, Who::Engine, "fchmod", [3, 0o644, 0]), engine(machine, Who::Host, "fchmod", [3, 0o644, 0])), ((TELL, TELL), (PRETEND, PRETEND)));
        // the files of a job belong to the job alone, and a program that it builds has to be made executable
        assert_eq!((engine(machine, step, "fchmodat", [3, 0, 0]), engine(machine, step, "fchmod", [3, 0, 0])), ((OPEN, OPEN), (OPEN, OPEN)));
    }
    assert_eq!((engine(Machine::X86_64, Who::Engine, "chmod", [0; 3]).0, engine(Machine::X86_64, step, "chmod", [0; 3]).0), (PRETEND, OPEN));
}

/// A handle that does neither needs no right of Landlock.
#[test]
fn an_engine_opens_a_file_to_read_or_to_write_it() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for who in [Who::Engine, Who::Host] {
            // O_RDONLY, O_WRONLY and O_RDWR with O_CREAT, O_TRUNC and O_CLOEXEC
            let at = |flags: u64| engine(machine, who, "openat", [3, 0, flags]);
            assert_eq!([0, 1, 2, 0o2001101, 3, 0o2000003].map(at), [(OPEN, OPEN), (OPEN, OPEN), (OPEN, OPEN), (OPEN, OPEN), (TELL, NOT_ALLOWED), (TELL, NOT_ALLOWED)]);
            // O_TRUNC with a handle that only reads, alone and with O_CREAT and O_CLOEXEC: Linux before 6.2 empties the file for a program that may only read it
            assert_eq!([0o1000, 0o1100, 0o2001000, 0o1003].map(at), [(TELL, NOT_ALLOWED); 4]);
            assert_eq!([0o1001, 0o1002, 0o1102].map(at), [(OPEN, OPEN); 3]);
            assert_eq!(engine(machine, who, "openat2", [3, 0, 0]), (NOT_THERE, NOT_THERE), "its flags stand behind a pointer");
        }
    }
    let old = |flags: u64| engine(Machine::X86_64, Who::Engine, "open", [0, flags, 0]).0;
    assert_eq!([0, 2, 3, 0o1000].map(old), [OPEN, OPEN, TELL, TELL]);
}

/// Before Linux 6.12 Landlock lets a signal go to every process of the same user, such as azrun and the apps of other sites.
#[test]
fn a_signal_reaches_the_process_itself_and_no_other_one() {
    assert_eq!([0, 1, 5, 6, 8].map(Signals::of_landlock), [Signals::ByFilter, Signals::ByFilter, Signals::ByFilter, Signals::ByLandlock, Signals::ByLandlock]);
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = ToItself::new(machine).unwrap().of(4711);
        let ask = |name: &str, arguments: [u64; 3]| run(&filter, machine.way(), number(machine, name), [arguments[0], arguments[1], arguments[2], 0, 0, 0]);
        assert_eq!(ask("tgkill", [4711, 4712, 6]), OPEN, "a thread of its own");
        assert_eq!([0, 1, 4710, 4712, u64::MAX].map(|other| ask("tgkill", [other, 4711, 9])), [REFUSED; 5]);
        assert_eq!(ask("read", [1, 0, 0]), OPEN, "the first filter looks at everything else");
        // the other ways to send one
        for name in ["kill", "tkill", "rt_sigqueueinfo", "rt_tgsigqueueinfo", "pidfd_send_signal"] {
            assert_eq!(engine(machine, Who::Engine, name, [4711, 9, 0]).0, TELL, "{name}");
        }
    }
}

#[test]
fn a_program_that_works_alone_starts_threads_and_no_process() {
    // as musl starts a thread; `fork` of glibc, which asks for the signal of its end; a namespace beside a thread is the business of the other filter
    let (thread, fork) = (0x007D_0F00, 0x0120_0011);
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = alone(machine);
        let says = |name: &str, first: u64| run(&filter, machine.way(), number(machine, name), [first, 0, 0, 0, 0, 0]);
        assert_eq!((says("clone", thread), says("clone", fork)), (OPEN, REFUSED));
        assert_eq!(says("fchmodat", 0), NOT_THERE);
        for name in NOT_ALONE {
            match number_of(name, machine) {
                Some(there) => assert_eq!(run(&filter, machine.way(), there, [0; 6]), NOT_THERE, "{name}"),
                // ARM64 came later and has only the newer ones
                None => assert_eq!(machine, Machine::Arm64, "{name}"),
            }
        }
        // the program starts after this, and it has a disk to write
        for name in ["execve", "openat", "pwrite64", "ioctl", "fsync", "exit_group"] {
            assert_eq!(says(name, 0), OPEN, "{name}");
        }
        assert_eq!(run(&filter, 0, 0, [0; 6]), END);
    }
}

/// The list of a job can get a newer call, for example `fchmodat2`. It has to be closed here then too.
#[test]
fn no_call_that_changes_what_is_written_about_a_file_is_left_open() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for (name, _) in list("open", Who::Job { bound: false }, machine) {
            if ["chmod", "chown", "setxattr", "removexattr", "utime", "fork"].iter().any(|part| name.contains(part)) {
                assert!(NOT_ALONE.contains(&name), "{name}");
            }
        }
    }
}

#[test]
fn a_sandbox_loses_what_only_its_host_needed() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = last(machine);
        for name in ["execve", "landlock_create_ruleset", "seccomp", "kill"] {
            assert_eq!(run(&filter, machine.way(), number(machine, name), [0; 6]), NOT_THERE, "{name}");
        }
        // With the flag that is open to the host. A function that asks for shared memory gets an error and goes on; a file in memory would end its sandbox.
        assert_eq!(run(&filter, machine.way(), number(machine, "memfd_create"), [0, 1, 0, 0, 0, 0]), NOT_THERE);
        // `setpriority(PRIO_USER, 0, 19)` slows every process of the user down, azrun and the apps of all sites. The limits of `setrlimit` are its own.
        for (name, number) in list("host", Who::Host, machine) {
            let right = if name == "setrlimit" { OPEN } else { NOT_THERE };
            assert_eq!(run(&filter, machine.way(), number, [0; 6]), right, "{name}");
        }
        assert_eq!(run(&filter, machine.way(), number(machine, "read"), [0; 6]), OPEN);
        assert_eq!(run(&filter, machine.way(), number(machine, "socket"), [1, 1, 0, 0, 0, 0]), NO_SUCH_SOCKET);
        assert_eq!(run(&filter, 0, 0, [0; 6]), END);
    }
}

#[test]
fn a_refused_call_is_read_as_what_it_was() {
    let of = |name: &str, arguments: [u64; 3]| Refused::of(number(Machine::Arm64, name), &[arguments[0], arguments[1], arguments[2], 0, 0, 0], Machine::Arm64);
    assert_eq!(of("socket", [38, 5, 0]), Refused::Socket(38));
    assert_eq!(of("clone", [1 << 28, 0, 0]), Refused::Namespace);
    assert_eq!(of("ptrace", [0; 3]), Refused::Call(117));
    assert_eq!((of("ioctl", [0, 0x5412, 0]), of("prlimit64", [9, 0, 0])), (Refused::Request(0x5412), Refused::LimitsOfAnother));
    // the same errors with and without the watch
    for (refused, word) in [(Refused::Call(1), NOT_THERE), (Refused::Socket(38), NO_SUCH_SOCKET), (Refused::Namespace, REFUSED), (Refused::Request(1), NO_SUCH_REQUEST), (Refused::Setting(35), NO_SUCH_SETTING), (Refused::Option(31), NO_SUCH_OPTION)] {
        assert_eq!(refused.error(), (word & 0xFFFF) as i32);
    }
}

#[test]
fn the_engine_of_a_step_makes_no_process_and_asks_before_it_connects() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let of = |local, internet| Who::CiEngine(Sockets { local, internet });
        let closed = of(Local::Closed, Internet::Tcp);
        let ask = |who, name: &str, arguments: [u64; 4]| run(&compiled(machine, who, Told::Nobody), machine.way(), number(machine, name), [arguments[0], arguments[1], arguments[2], arguments[3], 0, 0]);
        // a thread, and a process
        assert_eq!((ask(closed, "clone", [0x3D_0F00, 0, 0, 0]), ask(closed, "clone", [17, 0, 0, 0]), ask(closed, "clone", [0x3D_0F00 | 1 << 28, 0, 0, 0])), (OPEN, REFUSED, REFUSED));
        // with a listener or without: nobody but the watch answers these
        assert_eq!((ask(closed, "connect", [3, 0, 16, 0]), ask(closed, "bind", [3, 0, 16, 0]), ask(closed, "listen", [3, 1, 0, 0])), (TELL, TELL, TELL));
        // the flags of a type do not change it
        let stream = 1 | 0o4000 | 0o2000000;
        assert_eq!((ask(closed, "socket", [2, stream, 0, 0]), ask(closed, "socket", [2, 2, 0, 0]), ask(closed, "socket", [2, 3, 0, 0]), ask(closed, "socket", [1, stream, 0, 0])), (OPEN, NO_SUCH_SOCKET, NO_SUCH_SOCKET, NO_SUCH_SOCKET));
        let open = of(Local::Open, Internet::TcpAndUdp);
        assert_eq!((ask(open, "socket", [10, 2, 0, 0]), ask(open, "socket", [1, stream, 0, 0]), ask(open, "socket", [1, 2, 0, 0]), ask(open, "socket", [38, 5, 0, 0])), (OPEN, OPEN, NO_SUCH_SOCKET, NO_SUCH_SOCKET));
        // out of band, and a send that connects
        assert_eq!((ask(open, "sendto", [3, 0, 1, 0x4000]), ask(open, "sendto", [3, 0, 1, 1]), ask(open, "sendto", [3, 0, 1, 0x2000_0000]), ask(open, "sendmsg", [3, 0, 1, 0])), (OPEN, REFUSED, REFUSED, REFUSED));
        for name in ["kill", "unshare", "ptrace", "bpf", "keyctl", "pidfd_getfd", "splice", "vmsplice", "memfd_create"] {
            assert_ne!(ask(closed, name, [0; 4]), OPEN, "{name}");
        }
    }
}

#[test]
fn a_native_job_has_tcp_udp_and_ping_and_no_page_of_a_file_goes_into_a_socket() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        let filter = job(machine, false);
        let ask = |name: &str, arguments: [u64; 4]| run(&filter, machine.way(), number(machine, name), [arguments[0], arguments[1], arguments[2], arguments[3], 0, 0]);
        for name in ["splice", "tee", "sendfile"] {
            assert_eq!(ask(name, [0; 4]), NOT_THESE, "{name}");
        }
        assert_eq!(ask("vmsplice", [0; 4]), NOT_THERE);
        assert_eq!(ask("copy_file_range", [0; 4]), OPEN);
        // the flags of a type do not change it
        for flags in [0, 0o4000 | 0o2000000] {
            for family in [2, 10] {
                for protocol in 0..300 {
                    assert_eq!(ask("socket", [family, 1 | flags, protocol, 0]) == OPEN, [0, 6].contains(&protocol), "stream {protocol}");
                    assert_eq!(ask("socket", [family, 2 | flags, protocol, 0]) == OPEN, [0, 17, 1, 58].contains(&protocol), "datagram {protocol}");
                }
                assert_eq!(ask("socket", [family, 3 | flags, 1, 0]), REFUSED);
                // SOCK_SEQPACKET (SCTP), SOCK_DCCP, SOCK_RDM
                assert_eq!([5, 6, 4].map(|kind| ask("socket", [family, kind | flags, 0, 0])), [NO_SUCH_SOCKET; 3]);
            }
            assert_eq!([1, 2, 5].map(|kind| ask("socket", [1, kind | flags, 0, 0])), [OPEN; 3]);
        }
        // TCP_ULP, and the programs for a socket; beside them TCP_NODELAY, SO_REUSEADDR and SO_REUSEPORT
        assert_eq!(ask("setsockopt", [3, 6, 31, 0]), NO_SUCH_OPTION);
        assert_eq!([26, 50, 51, 52].map(|name| ask("setsockopt", [3, 1, name, 0])), [NO_SUCH_OPTION; 4]);
        assert_eq!((ask("setsockopt", [3, 6, 1, 0]), ask("setsockopt", [3, 1, 2, 0]), ask("setsockopt", [3, 1, 15, 0]), ask("setsockopt", [3, 41, 26, 0])), (OPEN, OPEN, OPEN, OPEN));
        // MSG_OOB; MSG_FASTOPEN and MSG_NOSIGNAL stay
        assert_eq!((ask("sendto", [3, 0, 1, 1]), ask("sendmsg", [3, 0, 0x4001, 0]), ask("sendmmsg", [3, 0, 1, 1])), (NOT_ON_THIS_DISK, NOT_ON_THIS_DISK, NOT_ON_THIS_DISK));
        assert_eq!((ask("sendto", [3, 0, 1, 0x2000_4000]), ask("sendmsg", [3, 0, 0x4000, 1])), (OPEN, OPEN));
    }
}

#[test]
fn the_engine_of_an_app_has_tcp_alone_and_no_send_connects() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        // compiled once: that reads both lists, and there are 2400 sockets
        let filters = [Told::ToTheWatch, Told::Nobody].map(|told| compiled(machine, Who::Engine, told));
        let socket = number(machine, "socket");
        let ask = |arguments: [u64; 3]| filters.each_ref().map(|filter| run(filter, machine.way(), socket, [arguments[0], arguments[1], arguments[2], 0, 0, 0]));
        for flags in [0, 0o4000 | 0o2000000] {
            for family in [2, 10] {
                for protocol in 0..300 {
                    let right = if [0, 6].contains(&protocol) { [OPEN, OPEN] } else { [TELL, NO_SUCH_SOCKET] };
                    assert_eq!(ask([family, 1 | flags, protocol]), right, "stream {protocol}");
                    // the C libraries ask for these two when they sort the addresses of a name, and go on without: no alarm
                    let told = if [0, 17].contains(&protocol) { NO_SUCH_SOCKET } else { TELL };
                    assert_eq!(ask([family, 2 | flags, protocol]), [told, NO_SUCH_SOCKET], "datagram {protocol}");
                }
                assert_eq!([3, 4, 5, 6].map(|kind| ask([family, kind | flags, 0])), [[TELL, NO_SUCH_SOCKET]; 4]);
            }
        }
        for who in [Who::Engine, Who::Host] {
            let send = |name: &str, flags: u64| {
                let arguments = if name == "sendmsg" { [3, 0, flags, 0, 0, 0] } else { [3, 0, 1, flags, 0, 0] };
                run(&compiled(machine, who, Told::Nobody), machine.way(), number(machine, name), arguments)
            };
            for name in ["sendto", "sendmsg", "sendmmsg"] {
                // MSG_NOSIGNAL with MSG_DONTWAIT; MSG_FASTOPEN alone and among them; MSG_OOB
                assert_eq!([0x4040, 0x2000_0000, 0x2000_4040, 1].map(|flags| send(name, flags)), [OPEN, REFUSED, REFUSED, REFUSED], "{who:?} {name}");
            }
        }
    }
}

#[test]
fn the_engine_of_a_step_has_no_other_protocol_over_the_internet() {
    for machine in [Machine::X86_64, Machine::Arm64] {
        for (internet, tcp, udp) in [(Internet::Closed, false, false), (Internet::Tcp, true, false), (Internet::TcpAndUdp, true, true)] {
            let filter = compiled(machine, Who::CiEngine(Sockets { local: Local::Open, internet }), Told::Nobody);
            let socket = number(machine, "socket");
            let ask = |arguments: [u64; 3]| run(&filter, machine.way(), socket, [arguments[0], arguments[1], arguments[2], 0, 0, 0]);
            for family in [2, 10] {
                for protocol in 0..300 {
                    assert_eq!(ask([family, 1, protocol]) == OPEN, tcp && [0, 6].contains(&protocol), "{internet:?} stream {protocol}");
                    assert_eq!(ask([family, 2, protocol]) == OPEN, udp && [0, 17].contains(&protocol), "{internet:?} datagram {protocol}");
                }
            }
            assert_eq!(ask([1, 1, 0]), OPEN, "the network inside of the job");
        }
    }
}

/// The first answer of a filter counts, and `open` comes first: a name in both parts would be open without a look.
#[test]
fn what_is_looked_at_does_not_stand_among_the_open_ones() {
    for asked in named("asked") {
        assert!(!["open", "host", "ci"].iter().any(|open| named(open).any(|name| name == asked)), "{asked}");
    }
    for name in ["connect", "listen", "bind", "socketpair", "setsockopt", "socket", "sendto", "sendmsg", "sendmmsg", "clone", "ioctl", "prctl", "fcntl", "open", "openat"] {
        assert!(named("asked").any(|asked| asked == name), "{name}");
    }
}

#[test]
fn a_call_that_is_open_with_every_kind_is_counted() {
    let open = without_kinds();
    // It may only fall. A call with a new star is a decision: write down what it opens.
    assert_eq!(open.len(), 31, "{open:?}");
    assert!(!["socket", "socketpair", "prctl", "ioctl", "clone", "prlimit64", "fcntl"].iter().any(|name| open.contains(name)));
}
