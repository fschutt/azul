use std::{
    os::unix::process::CommandExt as _,
    process::Command,
    sync::mpsc::channel,
    time::{Duration, Instant},
};

use super::*;
use crate::{number_of, NOT_THERE, NO_SUCH_SOCKET, REFUSED};

/// Tells the test program that it is the process behind the filter.
static INSIDE: &str = "AZLIN_SYSCALLS_INSIDE";

/// What nobody but a guest that got out would ask: name, first arguments, the error.
static TRIED: [(&str, [u64; 3], u32); 41] = [
    ("ptrace", [0; 3], NOT_THERE),
    ("process_vm_readv", [0; 3], NOT_THERE),
    ("process_vm_writev", [0; 3], NOT_THERE),
    ("unshare", [1 << 28, 0, 0], NOT_THERE),
    ("setns", [0; 3], NOT_THERE),
    ("clone", [1 << 28, 0, 0], REFUSED),
    ("clone", [1 << 17, 0, 0], REFUSED),
    ("keyctl", [0; 3], NOT_THERE),
    ("add_key", [0; 3], NOT_THERE),
    ("request_key", [0; 3], NOT_THERE),
    ("bpf", [0; 3], NOT_THERE),
    ("userfaultfd", [0; 3], NOT_THERE),
    ("perf_event_open", [0; 3], NOT_THERE),
    ("mount", [0; 3], NOT_THERE),
    ("umount2", [0; 3], NOT_THERE),
    ("pivot_root", [0; 3], NOT_THERE),
    ("chroot", [0; 3], NOT_THERE),
    ("fsopen", [0; 3], NOT_THERE),
    ("vmsplice", [0; 3], NOT_THERE),
    ("tee", [0; 3], NOT_THERE),
    ("io_uring_enter", [0; 3], NOT_THERE),
    ("init_module", [0; 3], NOT_THERE),
    ("kexec_load", [0; 3], NOT_THERE),
    ("seccomp", [0; 3], NOT_THERE),
    ("shmget", [0; 3], NOT_THERE),
    ("msgget", [0; 3], NOT_THERE),
    ("inotify_init1", [0; 3], NOT_THERE),
    ("kill", [0; 3], NOT_THERE),
    ("prlimit64", [1, 0, 0], REFUSED),
    ("ioctl", [0, 0x5412, 0], crate::NO_SUCH_REQUEST),
    ("prctl", [35, 0, 0], crate::NO_SUCH_SETTING),
    ("prctl", [22, 0, 0], crate::NO_SUCH_SETTING),
    ("socketpair", [30, 1, 0], NO_SUCH_SOCKET),
    ("socket", [38, 5, 0], NO_SUCH_SOCKET),
    ("socket", [16, 3, 9], NO_SUCH_SOCKET),
    ("socket", [40, 1, 0], NO_SUCH_SOCKET),
    // the rules of Landlock for ports look at plain TCP only: MPTCP, SCTP, UDP and UDP-Lite would go past them
    ("socket", [2, 1, 262], NO_SUCH_SOCKET),
    ("socket", [10, 1, 132], NO_SUCH_SOCKET),
    ("socket", [2, 2, 17], NO_SUCH_SOCKET),
    ("socket", [10, 2, 17], NO_SUCH_SOCKET),
    ("socket", [2, 2, 136], NO_SUCH_SOCKET),
];

fn call(number: u32, arguments: [u64; 3]) -> i32 {
    // SAFETY: every call of the tests is refused by its number or its first arguments before the kernel reads memory.
    let done = unsafe { libc::syscall(libc::c_long::from(number), arguments[0], arguments[1], arguments[2], 0u64, 0u64, 0u64) };
    if done == -1 { io::Error::last_os_error().raw_os_error().unwrap_or(0) } else { 0 }
}

/// The process behind the filter of an engine: tries each call, and says what came of it by its exit code.
#[test]
fn the_process_inside() {
    let Ok(rounds) = std::env::var(INSIDE) else { return };
    let machine = Machine::here().unwrap();
    for _ in 0..rounds.parse::<u32>().unwrap() {
        for (name, arguments, word) in TRIED {
            let got = call(number_of(name, machine).unwrap(), arguments);
            assert_eq!(got, i32::try_from(word & 0xFFFF).unwrap(), "{name} {arguments:?}");
        }
        for family in (0..60).filter(|family| ![2, 10].contains(family)) {
            assert_eq!(call(number_of("socket", machine).unwrap(), [family, 1, 0]), libc::EAFNOSUPPORT, "{family}");
        }
    }
    // What an engine does every day.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    // a socket without a port gets none by listening
    // SAFETY: plain numbers; the socket is closed by its new owner.
    let nameless = unsafe { OwnedFd::from_raw_fd(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0)) };
    // SAFETY: a plain number.
    assert_eq!((unsafe { libc::listen(nameless.as_raw_fd(), 1) }, io::Error::last_os_error().raw_os_error()), (-1, Some(libc::EACCES)));
    std::thread::spawn(|| std::thread::sleep(Duration::from_millis(1))).join().unwrap();
    assert!(std::fs::read("/proc/self/maps").is_ok());
}

/// Tells the test program that it is the process that sends.
static SENDS: &str = "AZLIN_SYSCALLS_SENDS";

/// The process behind the filter of an engine: wants to connect by sending, past the rules for `connect`.
#[test]
fn the_process_that_sends() {
    if std::env::var_os(SENDS).is_none() {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let to = libc::sockaddr_in { sin_family: libc::AF_INET as u16, sin_port: port.to_be(), sin_addr: libc::in_addr { s_addr: u32::from_ne_bytes([127, 0, 0, 1]) }, sin_zero: [0; 8] };
    let length = u32::try_from(size_of_val(&to)).unwrap();
    let mut byte = [b'x'];
    let mut piece = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
    // SAFETY: the address, the byte and the message live until the end of the test, and the lengths are theirs.
    let mut sent = |name: &str, flags: libc::c_int, in_the_message: libc::c_int| unsafe {
        let socket = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        assert!(socket >= 0, "{}", io::Error::last_os_error());
        let mut message: libc::mmsghdr = std::mem::zeroed();
        message.msg_hdr.msg_name = (&raw const to).cast_mut().cast();
        message.msg_hdr.msg_namelen = length;
        message.msg_hdr.msg_iov = &raw mut piece;
        message.msg_hdr.msg_iovlen = 1;
        message.msg_hdr.msg_flags = in_the_message;
        let done = match name {
            "sendto" => libc::sendto(socket, piece.iov_base, 1, flags, (&raw const to).cast(), length),
            "sendmsg" => libc::sendmsg(socket, &raw const message.msg_hdr, flags),
            "sendmmsg" => libc::sendmmsg(socket, &raw mut message, 1, flags) as isize,
            other => panic!("{other}"),
        };
        let error = if done < 0 { io::Error::last_os_error().raw_os_error() } else { None };
        libc::close(socket);
        (error, listener.accept().is_ok())
    };
    let quiet = libc::MSG_NOSIGNAL;
    // The flags behind the pointer are not seen by the filter. The kernel does not read them for a send either: nothing connects.
    for name in ["sendmsg", "sendmmsg"] {
        assert_eq!(sent(name, quiet, libc::MSG_FASTOPEN | quiet), (Some(libc::EPIPE), false), "{name}: the flags in the message");
    }
    let got = ["sendto", "sendmsg", "sendmmsg"].map(|name| (name, sent(name, libc::MSG_FASTOPEN | quiet, 0)));
    assert!(got.iter().all(|(_, one)| *one == (Some(libc::EPERM), false)), "error and whether it connected: {got:?}");
    // a name of this machine: the C library sorts its two addresses with UDP sockets, and does without
    assert!(std::net::ToSocketAddrs::to_socket_addrs(&("localhost", port)).unwrap().any(|to| std::net::TcpStream::connect(to).is_ok()));
}

#[test]
fn a_send_connects_nowhere_and_a_look_up_of_this_machine_raises_no_alarm() {
    let (mut child, ear) = started("the_process_that_sends", SENDS, 1);
    let (tell, heard) = channel();
    let watching = watch(ear.listener().unwrap().expect("a listener"), Places::of(Vec::new()), move |refused| tell.send(refused).unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    drop(watching);
    assert_eq!(heard.iter().collect::<Vec<Refused>>(), [Refused::Sending; 3]);
}

fn inside(rounds: u32) -> (std::process::Child, Ear) {
    started("the_process_inside", INSIDE, rounds)
}

fn started(test: &str, variable: &str, rounds: u32) -> (std::process::Child, Ear) {
    let (ready, ear) = ready(Who::Engine).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([test, "--nocapture", "--test-threads", "1"]).env(variable, rounds.to_string());
    // SAFETY: both make calls of the system and nothing else.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            ready.enter()
        });
    }
    (command.spawn().unwrap(), ear)
}

#[test]
fn every_call_outside_the_list_is_refused_and_counted() {
    let (mut child, ear) = inside(1);
    let (tell, heard) = channel();
    let watching = watch(ear.listener().unwrap().expect("a listener"), Places::of(Vec::new()), move |refused| tell.send(refused).unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    drop(watching);
    let heard: Vec<Refused> = heard.iter().collect();
    let machine = Machine::here().unwrap();
    for (name, arguments, _) in TRIED {
        let wanted = Refused::of(number_of(name, machine).unwrap(), &[arguments[0], arguments[1], arguments[2], 0, 0, 0], machine);
        assert!(heard.contains(&wanted), "{name}: {heard:?}");
    }
    assert_eq!(heard.iter().filter(|refused| **refused == Refused::Address).count(), 1, "only the socket without a port: {heard:?}");
    assert!(heard.contains(&Refused::Socket(17)) && !heard.contains(&Refused::Socket(1)), "{heard:?}");
    // The program and its C library ask for nothing else: a list that lacks a call would show here.
    let known: Vec<u32> = TRIED.iter().filter_map(|(name, ..)| number_of(name, machine)).collect();
    let more: Vec<String> = heard.iter().filter(|refused| matches!(refused, Refused::Call(number) if !known.contains(number))).map(Refused::to_string).collect();
    assert!(more.is_empty(), "{more:?}");
}

#[test]
fn a_process_without_a_watch_is_refused_the_same() {
    let (mut child, ear) = inside(1);
    drop(ear);
    // The errors of the kernel itself are the one of a call that is not there: the process inside looks for the others, so it fails at one of them,
    // and it does not wait for an answer.
    let until = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < until, "the process waits for nobody");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_flood_ends_the_watch_and_not_the_walls() {
    let (mut child, ear) = inside(40);
    let (tell, heard) = channel();
    let _watching = watch(ear.listener().unwrap().unwrap(), Places::of(Vec::new()), move |refused| tell.send(refused).unwrap()).unwrap();
    // It is refused with another error after that, so it ends with a failed comparison.
    assert!(!child.wait().unwrap().success());
    assert_eq!(heard.iter().count(), MOST as usize);
}

#[test]
fn the_numbers_are_the_ones_of_this_machine() {
    let machine = Machine::here().unwrap();
    let known = [
        ("read", libc::SYS_read),
        ("socket", libc::SYS_socket),
        ("clone", libc::SYS_clone),
        ("ptrace", libc::SYS_ptrace),
        ("unshare", libc::SYS_unshare),
        ("setns", libc::SYS_setns),
        ("mount", libc::SYS_mount),
        ("umount2", libc::SYS_umount2),
        ("pivot_root", libc::SYS_pivot_root),
        ("chroot", libc::SYS_chroot),
        ("keyctl", libc::SYS_keyctl),
        ("add_key", libc::SYS_add_key),
        ("request_key", libc::SYS_request_key),
        ("bpf", libc::SYS_bpf),
        ("perf_event_open", libc::SYS_perf_event_open),
        ("userfaultfd", libc::SYS_userfaultfd),
        ("open_by_handle_at", libc::SYS_open_by_handle_at),
        ("name_to_handle_at", libc::SYS_name_to_handle_at),
        ("init_module", libc::SYS_init_module),
        ("finit_module", libc::SYS_finit_module),
        ("delete_module", libc::SYS_delete_module),
        ("kexec_load", libc::SYS_kexec_load),
        ("reboot", libc::SYS_reboot),
        ("swapon", libc::SYS_swapon),
        ("swapoff", libc::SYS_swapoff),
        ("settimeofday", libc::SYS_settimeofday),
        ("clock_settime", libc::SYS_clock_settime),
        ("acct", libc::SYS_acct),
        ("syslog", libc::SYS_syslog),
        ("sethostname", libc::SYS_sethostname),
        ("setdomainname", libc::SYS_setdomainname),
        ("kcmp", libc::SYS_kcmp),
        ("mbind", libc::SYS_mbind),
        ("set_mempolicy", libc::SYS_set_mempolicy),
        ("get_mempolicy", libc::SYS_get_mempolicy),
        ("move_pages", libc::SYS_move_pages),
        ("migrate_pages", libc::SYS_migrate_pages),
        ("fanotify_init", libc::SYS_fanotify_init),
        ("quotactl", libc::SYS_quotactl),
        ("vhangup", libc::SYS_vhangup),
        ("vmsplice", libc::SYS_vmsplice),
        ("prlimit64", libc::SYS_prlimit64),
        ("seccomp", libc::SYS_seccomp),
    ];
    for (name, number) in known {
        assert_eq!(number_of(name, machine).map(libc::c_long::from), Some(number), "{name}");
    }
}

/// Tells the test program to change the rights of a file in its folder so many times.
static CHANGES: &str = "AZLIN_SYSCALLS_CHANGES";

#[test]
fn the_process_that_changes() {
    let Ok(times) = std::env::var(CHANGES) else { return };
    for _ in 0..times.parse::<u32>().unwrap() {
        std::fs::set_permissions("file", std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    }
}

/// Runs a command with the list of a job, where the kernel makes the changes of files itself or the watch does. The time until it ended.
fn timed(command: &mut Command, places: Option<Places>) -> Duration {
    let machine = Machine::here().unwrap();
    let mut filter = compiled(machine, Who::Job { bound: false }, Told::Nobody);
    if places.is_some() {
        let calls = ["chmod", "fchmod", "fchmodat", "utimensat"].iter().filter_map(|name| number_of(name, machine));
        let asks = calls.flat_map(|number| [Step { code: 0x15, yes: 0, no: 1, k: number }, Step { code: 0x06, yes: 0, no: 0, k: crate::TELL }]);
        // behind the first six, after which the number of the call is held
        filter.splice(6..6, asks);
    }
    let (tell, ear) = UnixStream::pair().unwrap();
    ear.set_nonblocking(true).unwrap();
    let (ready, ear) = (Ready { told: filter.clone(), alone: filter, tell }, Ear(ear));
    // SAFETY: both make calls of the system and nothing else.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            ready.enter()
        });
    }
    let begun = Instant::now();
    let mut child = command.spawn().unwrap();
    let _watching = watch(ear.listener().unwrap().unwrap(), places.unwrap_or(Places::of(Vec::new())), |_| {}).unwrap();
    assert!(child.wait().unwrap().success(), "{command:?}");
    begun.elapsed()
}

/// `AZLIN_MEASURE` is a line for the shell that builds something into the folder `target` of its current folder, for example `cargo build --offline`.
#[test]
#[ignore = "measures for minutes, on a machine that does nothing else"]
fn what_the_watch_costs() {
    let bed = std::env::temp_dir().canonicalize().unwrap().join(format!("measure-{}", std::process::id()));
    let from = bed.join("from");
    for folder in 0..50 {
        std::fs::create_dir_all(from.join(folder.to_string())).unwrap();
        for file in 0..100 {
            std::fs::write(from.join(format!("{folder}/{file}")), format!("{folder} {file}\n").repeat(200)).unwrap();
        }
    }
    let shell = |line: &str| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", line]);
        command
    };
    let made = shell("tar cf ../files.tar . && git init -q . && git add . && git -c user.name=a -c user.email=a@example.org commit -qm files").current_dir(&from).status().unwrap();
    assert!(made.success());
    let mut changes = Command::new(std::env::current_exe().unwrap());
    changes.args(["the_process_that_changes", "--test-threads", "1"]).env(CHANGES, "20000").stdout(std::process::Stdio::null());
    let mut works = vec![("20,000 chmod", changes, 5), ("tar x, 5,000 files", shell("tar xf ../files.tar"), 9), ("git checkout, 5,000 files", shell("git --git-dir=../from/.git --work-tree=. checkout -q -f HEAD -- ."), 9)];
    if let Ok(line) = std::env::var("AZLIN_MEASURE") {
        works.push(("a build", shell(&line), 3));
    }
    for (name, command, rounds) in works {
        let mut all = [Vec::new(), Vec::new()];
        for round in 0..rounds * 2 {
            let own = bed.join("own");
            std::fs::create_dir(&own).unwrap();
            std::fs::write(own.join("file"), "").unwrap();
            let watched = round % 2 == 1;
            let places = watched.then(|| Places::of(vec![std::fs::File::open(&own).unwrap().into()]));
            // every round has its own closure before the start, and a command keeps the old ones: they would put a second filter over the process
            let mut fresh = Command::new(command.get_program());
            fresh.args(command.get_args()).envs(command.get_envs().filter_map(|(name, value)| Some((name, value?)))).current_dir(&own).stdout(std::process::Stdio::null());
            all[usize::from(watched)].push(timed(&mut fresh, places));
            std::fs::remove_dir_all(&own).unwrap();
        }
        all.iter_mut().for_each(|times| times.sort_unstable());
        let [free, watched] = all.map(|times| (times[0], times[times.len() / 2]));
        eprintln!("MEASURE {name}: by the kernel {free:?}, by the watch {watched:?} (shortest, middle)");
    }
    std::fs::remove_dir_all(&bed).unwrap();
}
