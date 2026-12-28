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
static TRIED: [(&str, [u64; 3], u32); 39] = [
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
    ("prctl", [1, 0, 0], crate::NO_SUCH_SETTING),
    ("socketpair", [1, 2, 0], NO_SUCH_SOCKET),
    ("socketpair", [1, 5, 0], NO_SUCH_SOCKET),
    ("socketpair", [30, 1, 0], NO_SUCH_SOCKET),
    ("socket", [38, 5, 0], NO_SUCH_SOCKET),
    ("socket", [16, 3, 9], NO_SUCH_SOCKET),
    ("socket", [40, 1, 0], NO_SUCH_SOCKET),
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
    std::net::TcpListener::bind("[::1]:0").unwrap();
    // a socket that nobody gave a port gets none by listening
    for family in [libc::AF_INET, libc::AF_INET6] {
        // SAFETY: plain numbers; the socket is closed by its new owner.
        let nameless = unsafe { OwnedFd::from_raw_fd(libc::socket(family, libc::SOCK_STREAM, 0)) };
        // SAFETY: plain numbers.
        assert_eq!((unsafe { libc::listen(nameless.as_raw_fd(), 1) }, io::Error::last_os_error().raw_os_error()), (-1, Some(libc::EACCES)));
    }
    std::thread::spawn(|| std::thread::sleep(Duration::from_millis(1))).join().unwrap();
    assert!(std::fs::read("/proc/self/maps").is_ok());
}

fn inside(rounds: u32) -> (std::process::Child, Ear) {
    let (ready, ear) = ready(Who::Engine).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["the_process_inside", "--nocapture", "--test-threads", "1"]).env(INSIDE, rounds.to_string());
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
    let watching = watch(ear.listener().unwrap().expect("a listener"), move |refused| tell.send(refused).unwrap()).unwrap();
    assert!(child.wait().unwrap().success());
    drop(watching);
    let heard: Vec<Refused> = heard.iter().collect();
    let machine = Machine::here().unwrap();
    for (name, arguments, _) in TRIED {
        let wanted = Refused::of(number_of(name, machine).unwrap(), &[arguments[0], arguments[1], arguments[2], 0, 0, 0], machine);
        assert!(heard.contains(&wanted), "{name}: {heard:?}");
    }
    assert!(heard.contains(&Refused::Socket(17)) && heard.contains(&Refused::Socket(1)), "{heard:?}");
    assert_eq!(heard.iter().filter(|refused| **refused == Refused::Address).count(), 2, "only the two sockets without a port: {heard:?}");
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
    let _watching = watch(ear.listener().unwrap().unwrap(), move |refused| tell.send(refused).unwrap()).unwrap();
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
