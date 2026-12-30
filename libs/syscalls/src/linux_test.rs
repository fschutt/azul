use std::{
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::{fs::PermissionsExt as _, process::CommandExt as _},
    process::Command,
    sync::mpsc::channel,
    time::{Duration, Instant},
};

use azul_testroom::Room;

use super::*;
use crate::{
    node_linux::tests::{child, End},
    number_of,
    ways::{serve, Internet, Ways, MOST, PAUSE},
    NOT_THERE, NO_SUCH_SOCKET, REFUSED,
};

/// Tells the test program that it is the process behind the filter.
static INSIDE: &str = "AZLIN_SYSCALLS_INSIDE";

/// The port that this process may listen on, and connect to on 127.0.0.1.
static PORT: &str = "AZLIN_SYSCALLS_PORT";

fn own_port() -> u16 {
    std::env::var(PORT).unwrap().parse().unwrap()
}

/// What nobody but a guest that got out would ask: name, first arguments, the error.
static TRIED: [(&str, [u64; 3], u32); 51] = [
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
    // F_SETOWN, F_SETLEASE and F_SETDELEG
    ("fcntl", [0, 8, 1], crate::NO_SUCH_SETTING),
    ("fcntl", [0, 1024, 1], crate::NO_SUCH_SETTING),
    ("fcntl", [0, 1040, 1], crate::NO_SUCH_SETTING),
    ("openat", [0, 0, 3], crate::NOT_ALLOWED),
    // O_RDONLY with O_TRUNC
    ("openat", [0, 0, 0o1000], crate::NOT_ALLOWED),
    // Landlock before Linux 6.2 says nothing of a file that is cut by its path; `ftruncate` needs a handle that writes
    ("truncate", [0; 3], NOT_THERE),
    ("socketpair", [1, 2, 0], NO_SUCH_SOCKET),
    ("socketpair", [1, 5, 0], NO_SUCH_SOCKET),
    ("clone", [0x3D_0F00 | 0x1000, 0, 0], REFUSED),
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
    let listener = TcpListener::bind(("127.0.0.1", own_port())).unwrap();
    let to_itself = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let from_itself = listener.accept().unwrap().0;
    // the other way to write the same place
    TcpStream::connect(SocketAddr::from(([0, 0, 0, 0, 0, 0xFFFF, 0x7F00, 1], own_port()))).unwrap();
    let refused = |done: io::Result<()>, what: &str| assert_eq!(done.unwrap_err().raw_os_error(), Some(libc::EACCES), "{what}");
    let (own, other) = (own_port(), own_port() ^ 1);
    // `0.0.0.0` leads to this machine too
    for to in [format!("127.0.0.1:{other}"), format!("127.0.0.2:{own}"), format!("0.0.0.0:{own}"), format!("[::1]:{own}")] {
        refused(TcpStream::connect(&to).map(drop), &to);
    }
    // the port 0 is one of the system's choice
    for on in ["127.0.0.1:0".to_string(), format!("127.0.0.1:{other}"), format!("192.0.2.7:{own}")] {
        refused(TcpListener::bind(&on).map(drop), &on);
    }
    // Both show a port of the engine. A `connect` with the family 0 would take it from them, and a `listen` would open one of the system's choice then.
    for (socket, name) in [(&from_itself, "accepted"), (&to_itself, "connected")] {
        let nowhere = libc::sockaddr { sa_family: 0, sa_data: [0; 14] };
        // SAFETY: the address lives until the call returns, and its length is right.
        assert_eq!((unsafe { libc::connect(socket.as_raw_fd(), &raw const nowhere, 16) }, io::Error::last_os_error().raw_os_error()), (-1, Some(libc::EACCES)), "{name}");
        // SAFETY: plain numbers.
        assert_eq!((unsafe { libc::listen(socket.as_raw_fd(), 1) }, io::Error::last_os_error().raw_os_error()), (-1, Some(libc::EACCES)), "{name}");
    }
    // a socket that nobody gave a port gets none by listening
    for family in [libc::AF_INET, libc::AF_INET6] {
        // SAFETY: plain numbers; the socket is closed by its new owner.
        let nameless = unsafe { OwnedFd::from_raw_fd(libc::socket(family, libc::SOCK_STREAM, 0)) };
        // SAFETY: plain numbers.
        assert_eq!((unsafe { libc::listen(nameless.as_raw_fd(), 1) }, io::Error::last_os_error().raw_os_error()), (-1, Some(libc::EACCES)));
    }
    // the mode of a file by its path, and of one that is open to read: the answer is "done", and the file keeps the one that it had
    let file = std::env::temp_dir().join(format!("azlin-syscalls-{}", std::process::id()));
    std::fs::write(&file, "x").unwrap();
    let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    let before = mode();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0)).unwrap();
    std::fs::File::open(&file).unwrap().set_permissions(std::fs::Permissions::from_mode(0)).unwrap();
    assert!(before != 0 && mode() == before, "{before:o} {:o}", mode());
    // a file that is open to write gets it, without the bit that gives a program the rights of its owner
    std::fs::File::options().write(true).open(&file).unwrap().set_permissions(std::fs::Permissions::from_mode(0o4640)).unwrap();
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o7777, 0o640);
    std::fs::remove_file(&file).unwrap();
    // memory for several processes, as PostgreSQL asks for: the engine makes it this way
    // SAFETY: the name is a C string; the new file belongs to nobody else.
    let shared = unsafe { libc::memfd_create(c"shared".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(shared >= 0, "{}", io::Error::last_os_error());
    // SAFETY: as above.
    let shared = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(shared) });
    shared.set_len(1 << 16).unwrap();
    // SAFETY: a new mapping at an address that the kernel chooses; the test never touches it.
    let mapped = unsafe { libc::mmap(std::ptr::null_mut(), 1 << 16, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, shared.as_raw_fd(), 0) };
    assert_ne!(mapped, libc::MAP_FAILED, "{}", io::Error::last_os_error());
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
    let listener = TcpListener::bind(("127.0.0.1", own_port())).unwrap();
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
    assert!(std::net::ToSocketAddrs::to_socket_addrs(&("localhost", port)).unwrap().filter(SocketAddr::is_ipv4).any(|to| TcpStream::connect(to).is_ok()));
}

#[test]
fn a_send_connects_nowhere_and_a_look_up_of_this_machine_raises_no_alarm() {
    let Started { mut child, ear, port } = started("the_process_that_sends", SENDS, 1);
    let (tell, heard) = channel();
    let watching = watch(ear, &child, port, move |refused| tell.send(refused).unwrap());
    assert!(child.wait().unwrap().success());
    drop(watching);
    assert_eq!(heard.iter().collect::<Vec<Refused>>(), [Refused::Sending; 3]);
}

/// A process behind the filter of an engine, and the port that it may listen on.
struct Started {
    child: std::process::Child,
    ear: Ear,
    port: u16,
}

fn inside(rounds: u32) -> Started {
    started("the_process_inside", INSIDE, rounds)
}

fn started(test: &str, variable: &str, rounds: u32) -> Started {
    started_with(test, variable, rounds, Signals::ByFilter)
}

fn started_with(test: &str, variable: &str, rounds: u32, signals: Signals) -> Started {
    let (ready, ear) = ready(Who::Engine, signals).unwrap();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([test, "--nocapture", "--test-threads", "1"]).env(variable, rounds.to_string()).env(PORT, port.to_string());
    behind(&mut command, ready);
    Started { child: command.spawn().unwrap(), ear, port }
}

/// Puts the filter over the process that `command` starts.
fn behind(command: &mut Command, ready: Ready) {
    // SAFETY: both make calls of the system and nothing else.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            ready.enter()
        });
    }
}

/// The watch over an app that listens on `port`, and may connect to it on 127.0.0.1.
fn watch(ear: Ear, child: &std::process::Child, port: u16, heard: impl FnMut(Refused) + Send + 'static) -> Watching {
    let ways = Ways { internet: Internet::Only(vec![SocketAddr::from(([127, 0, 0, 1], port))]), listen: vec![port], local: None, sockets: Vec::new() };
    serve(ear.listener().unwrap().expect("a listener"), child.id(), ways, heard).unwrap()
}

#[test]
fn every_call_outside_the_list_is_refused_and_counted() {
    let Started { mut child, ear, port } = inside(1);
    let (tell, heard) = channel();
    let watching = watch(ear, &child, port, move |refused| tell.send(refused).unwrap());
    assert!(child.wait().unwrap().success());
    drop(watching);
    let heard: Vec<Refused> = heard.iter().collect();
    let machine = Machine::here().unwrap();
    for (name, arguments, _) in TRIED {
        let wanted = Refused::of(number_of(name, machine).unwrap(), &[arguments[0], arguments[1], arguments[2], 0, 0, 0], machine);
        assert!(heard.contains(&wanted), "{name}: {heard:?}");
    }
    assert_eq!(heard.iter().filter(|refused| **refused == Refused::Address).count(), 13, "4 places to connect to, 3 to listen on, 2 sockets that let go of theirs, 4 that listen without one: {heard:?}");
    assert!(heard.contains(&Refused::Socket(17)) && heard.contains(&Refused::Socket(1)), "{heard:?}");
    // The program and its C library ask for nothing else: a list that lacks a call would show here.
    let known: Vec<u32> = TRIED.iter().filter_map(|(name, ..)| number_of(name, machine)).collect();
    let more: Vec<String> = heard.iter().filter(|refused| matches!(refused, Refused::Call(number) if !known.contains(number))).map(Refused::to_string).collect();
    assert!(more.is_empty(), "{more:?}");
}

#[test]
fn a_process_without_a_watch_is_refused_the_same() {
    let Started { mut child, ear, .. } = inside(1);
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
fn a_flood_is_slowed_down_and_the_watch_goes_on() {
    let Started { mut child, ear, port } = inside(12);
    let (tell, heard) = channel();
    let watching = watch(ear, &child, port, move |_| tell.send(Instant::now()).unwrap());
    // it listens and connects after its last round
    assert!(child.wait().unwrap().success());
    drop(watching);
    let heard: Vec<Instant> = heard.iter().collect();
    // The time between the refusals that wait. The start of the program does not count: it alone took as long as all the pauses.
    let later = &heard[MOST as usize..];
    let took = later[later.len() - 1] - later[0];
    let pauses = u32::try_from(later.len()).unwrap() - 1;
    assert!(pauses > 100 && took >= PAUSE * pauses, "{pauses} pauses took {took:?}");
}

/// Tells the test program that it is the process that listens.
static LISTENS: &str = "AZLIN_SYSCALLS_LISTENS";

/// The process behind the filter of an engine: many programs name every address of the machine when they mean "here".
#[test]
fn the_process_that_listens() {
    if std::env::var_os(LISTENS).is_none() {
        return;
    }
    let port = own_port();
    for (named, got) in [("0.0.0.0", "127.0.0.1"), ("127.0.0.1", "127.0.0.1"), ("[::]", "[::ffff:127.0.0.1]"), ("[::ffff:0.0.0.0]", "[::ffff:127.0.0.1]"), ("[::1]", "[::1]")] {
        let listener = TcpListener::bind(format!("{named}:{port}")).unwrap_or_else(|why| panic!("{named}: {why}"));
        assert_eq!(listener.local_addr().unwrap().to_string(), format!("{got}:{port}"), "{named}");
        if got != "[::1]" {
            TcpStream::connect(("127.0.0.1", port)).unwrap_or_else(|why| panic!("{named}: {why}"));
        }
    }
    // Python opens two sockets for "every address"
    let four = TcpListener::bind(("0.0.0.0", port)).unwrap();
    // SAFETY: plain numbers; the socket is closed by its new owner.
    let six = unsafe { OwnedFd::from_raw_fd(libc::socket(libc::AF_INET6, libc::SOCK_STREAM, 0)) };
    let one: libc::c_int = 1;
    let every = libc::sockaddr_in6 { sin6_family: libc::AF_INET6 as u16, sin6_port: port.to_be(), sin6_flowinfo: 0, sin6_addr: libc::in6_addr { s6_addr: [0; 16] }, sin6_scope_id: 0 };
    // SAFETY: the number and the address live until the calls return, and the lengths are theirs.
    let done = unsafe { [libc::setsockopt(six.as_raw_fd(), libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, (&raw const one).cast(), 4), libc::bind(six.as_raw_fd(), (&raw const every).cast(), 28), libc::listen(six.as_raw_fd(), 1)] };
    assert_eq!(done, [0; 3], "{}", io::Error::last_os_error());
    assert_eq!((four.local_addr().unwrap().to_string(), TcpListener::from(six).local_addr().unwrap().to_string()), (format!("127.0.0.1:{port}"), format!("[::1]:{port}")));
}

/// `0.0.0.0` with the port of an app would open it to the internet, beside the proxy.
#[test]
fn an_app_listens_on_this_machine_alone_whatever_address_it_names() {
    let Started { mut child, ear, port } = started("the_process_that_listens", LISTENS, 1);
    let _watching = watch(ear, &child, port, |refused| panic!("{refused}"));
    assert!(child.wait().unwrap().success());
}

/// Tells the test program that it is the process that connects, and how often.
static CONNECTS: &str = "AZLIN_SYSCALLS_CONNECTS";

#[test]
fn the_process_that_connects() {
    let Ok(times) = std::env::var(CONNECTS) else { return };
    let (times, to) = (times.parse::<u32>().unwrap(), SocketAddr::from(([127, 0, 0, 1], std::env::var("AZLIN_SYSCALLS_TO").unwrap().parse().unwrap())));
    let began = Instant::now();
    for _ in 0..times {
        TcpStream::connect(to).unwrap();
    }
    println!("COST {} ns for each connection", began.elapsed().as_nanos() / u128::from(times));
}

/// `cargo test -p azlin-syscalls -- --ignored --nocapture what_a_connection_costs`
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it measures: run it by its name on a quiet machine")]
fn what_a_connection_costs() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || listener.incoming().for_each(drop));
    for round in 0..5 {
        for watched in [false, true] {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.args(["the_process_that_connects", "--nocapture"]).env(CONNECTS, "4000").env("AZLIN_SYSCALLS_TO", port.to_string());
            println!("round {round}, by the watch: {watched}");
            if watched {
                let (ready, ear) = ready(Who::Engine, Signals::ByLandlock).unwrap();
                behind(&mut command, ready);
                let mut child = command.spawn().unwrap();
                let _watching = watch(ear, &child, port, |refused| panic!("{refused}"));
                assert!(child.wait().unwrap().success());
            } else {
                assert!(command.status().unwrap().success());
            }
        }
    }
}

/// Tells the test program that it is the process that sends a signal, and what it has to get for the one to its parent: 0 or 1.
static SIGNALS: &str = "AZLIN_SYSCALLS_SIGNALS";

/// `tgkill` with the signal 0, which asks whether a signal may be sent and sends none. The error, or 0.
fn asks(process: u32, thread: u32) -> i32 {
    call(number_of("tgkill", Machine::here().unwrap()).unwrap(), [process.into(), thread.into(), 0])
}

#[test]
fn the_process_with_a_signal() {
    let Ok(wanted) = std::env::var(SIGNALS) else { return };
    let (own, parent) = (std::process::id(), std::os::unix::process::parent_id());
    assert_eq!(asks(own, own), 0, "itself");
    assert_eq!(asks(parent, parent).to_string(), wanted, "its parent");
}

/// These tests put no rules of Landlock on the process, so the kernel lets a signal through as Linux 6.1 does.
#[test]
fn an_older_kernel_gets_a_filter_for_signals() {
    // without the filter the signal arrives: the test sees a filter that is missing
    for (signals, wanted) in [(Signals::ByLandlock, 0), (Signals::ByFilter, libc::EPERM)] {
        let Started { mut child, ear, port } = started_with("the_process_with_a_signal", SIGNALS, u32::try_from(wanted).unwrap(), signals);
        let _watching = watch(ear, &child, port, |refused| panic!("{refused}"));
        assert!(child.wait().unwrap().success(), "{signals:?}");
    }
}

/// A filter belongs to the thread that puts it on, so the test program goes on without.
#[test]
fn a_sandbox_on_an_older_kernel_gets_it_too() {
    let (own, parent) = (std::process::id(), std::os::unix::process::parent_id());
    for (signals, wanted) in [(Signals::ByLandlock, 0), (Signals::ByFilter, libc::EPERM)] {
        let asked = std::thread::spawn(move || {
            // SAFETY: a plain call of the system that sets one flag of this thread.
            assert_eq!(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) }, 0);
            install_last(signals).unwrap();
            (asks(own, own), asks(parent, parent))
        });
        assert_eq!(asked.join().unwrap(), (0, wanted), "{signals:?}");
    }
}

/// The end of an app waits for the end of its watch, and that one may close a socket which still sends.
#[test]
fn a_watch_that_does_not_end_holds_nobody_up() {
    let (wake, wait) = channel::<()>();
    let watching = Watching::begin("held", move |_| {
        let _ = wait.recv();
    })
    .unwrap();
    let began = Instant::now();
    drop(watching);
    assert!((LAST_ANSWER..LAST_ANSWER * 5).contains(&began.elapsed()), "{:?}", began.elapsed());
    drop(wake);
    let began = Instant::now();
    drop(Watching::begin("quick", |_| {}).unwrap());
    assert!(began.elapsed() < LAST_ANSWER, "{:?}", began.elapsed());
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

/// `mkfs.xfs` starts this way. What such a program may not do fails, in it and in the one that it becomes, and the rest goes on.
#[test]
fn a_program_that_works_alone_makes_no_process_and_leaves_the_mode_of_a_file() {
    let room = Room::new("alone");
    let file = room.path().join("file");
    std::fs::write(&file, "one").unwrap();
    let mode = || std::fs::metadata(&file).unwrap().permissions().mode();
    let before = mode();
    let (end, said) = child(|| {
        no_new_rights().unwrap();
        install(Who::Job { bound: false }).unwrap();
        install_alone().unwrap();
        assert!(std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0)).is_err());
        // SAFETY: were a process made, both of them would go on in this child, and the comparison ends the new one.
        assert_eq!(unsafe { libc::fork() }, -1);
        assert_eq!(std::thread::spawn(|| 7).join().unwrap(), 7);
        // the brackets ask for a process of their own
        let why = Command::new("/bin/sh").args(["-c", "echo started >&2; (echo forked >&2)"]).exec();
        panic!("it did not start: {why}");
    });
    assert!(said.contains("started") && !said.contains("forked"), "{end:?} {said}");
    assert_ne!(end, End::Exit(0));
    assert_eq!(mode(), before);
}

/// Tells the test program that it is the process with a second thread.
static THREADS: &str = "AZLIN_SYSCALLS_THREADS";

/// The process closes the filter on itself while another thread runs. It says what that thread is answered.
#[test]
fn the_process_with_two_threads() {
    if std::env::var_os(THREADS).is_none() {
        return;
    }
    let (closed, wait) = channel::<()>();
    let machine = Machine::here().unwrap();
    // it exists before the filter
    let other = std::thread::spawn(move || {
        wait.recv().unwrap();
        // without a filter the kernel says that 0 is no namespace, or that the right for it is missing
        call(number_of("setns", machine).unwrap(), [0; 3])
    });
    // SAFETY: plain numbers.
    assert_eq!(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) }, 0);
    install(Who::Engine).unwrap();
    closed.send(()).unwrap();
    println!("GOT {}", other.join().unwrap());
}

#[test]
fn a_thread_that_runs_already_gets_the_filter_too() {
    let out = Command::new(std::env::current_exe().unwrap()).args(["the_process_with_two_threads", "--nocapture", "--test-threads", "1"]).env(THREADS, "x").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains(&format!("GOT {}\n", libc::ENOSYS)), "{text}\n{}", String::from_utf8_lossy(&out.stderr));
}
