use std::{
    fs::File,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream, UdpSocket},
    os::fd::{AsRawFd as _, FromRawFd as _},
    panic::{catch_unwind, AssertUnwindSafe},
};

use azul_testroom::Room;

use super::*;

/// How a child ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum End {
    Exit(i32),
    Signal(i32),
}

/// Runs `work` in a child of one thread, as `main` begins: the filter wants to be there before the threads, and the test program has some. Answers how the child
/// ended, and what it wrote to its standard error.
pub(crate) fn child(work: impl FnOnce()) -> (End, String) {
    let mut ends = [0; 2];
    // SAFETY: the call writes two numbers.
    assert_eq!(unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    // SAFETY: both are new, and each gets one owner.
    let (mut from, to) = unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) };
    // SAFETY: the child has the thread that calls this and no other. It runs `work` and ends with `_exit`, so nothing of the test program runs in it twice.
    let child = unsafe { libc::fork() };
    assert!(child >= 0);
    if child == 0 {
        // SAFETY: plain numbers.
        unsafe { libc::dup2(to.as_raw_fd(), 2) };
        let done = catch_unwind(AssertUnwindSafe(work));
        let code = match done {
            Ok(()) => 0,
            Err(why) => {
                // the hook of the test program keeps the words of a panic for itself
                let words = why.downcast_ref::<String>().cloned().or_else(|| why.downcast_ref::<&str>().map(ToString::to_string)).unwrap_or_default();
                // drop: the exit code says it too
                let _ = (&to).write_all(words.as_bytes());
                101
            }
        };
        // SAFETY: ends the child.
        unsafe { libc::_exit(code) }
    }
    drop(to);
    let mut said = String::new();
    from.read_to_string(&mut said).unwrap();
    let mut status = 0;
    // SAFETY: the call writes one number.
    assert_eq!(unsafe { libc::waitpid(child, &raw mut status, 0) }, child);
    (if libc::WIFEXITED(status) { End::Exit(libc::WEXITSTATUS(status)) } else { End::Signal(libc::WTERMSIG(status)) }, said)
}

fn ask(number: libc::c_long, arguments: [u64; 3]) -> Option<i32> {
    // SAFETY: only calls that are refused by their number or their first arguments, or that read no memory of ours.
    let done = unsafe { libc::syscall(number, arguments[0], arguments[1], arguments[2], 0u64, 0u64, 0u64) };
    (done == -1).then(|| io::Error::last_os_error().raw_os_error().unwrap())
}

#[test]
fn a_call_off_the_list_is_refused_and_stands_in_the_log_once() {
    for node in Node::ALL {
        let (end, said) = child(|| {
            shut(node).unwrap();
            for _ in 0..3 {
                assert_eq!(ask(libc::SYS_ptrace, [0; 3]), Some(libc::ENOSYS));
                assert_eq!(ask(libc::SYS_socket, [17, 3, 0]), Some(libc::EAFNOSUPPORT));
            }
            // SAFETY: the memory is new, and the call only changes what may be done with it.
            unsafe {
                let room = libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
                assert_ne!(room, libc::MAP_FAILED);
                assert_eq!(libc::mprotect(room, 4096, libc::PROT_READ | libc::PROT_EXEC), -1);
                assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EACCES));
            }
        });
        assert_eq!(end, End::Exit(0), "{node:?}: {said}");
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 3, "{said}");
        assert!(lines[0].starts_with("refused-call: ptrace (") && lines[0].ends_with("answered with error 38"), "{said}");
        assert!(lines[1].starts_with("refused-call: socket (") && lines[1].contains("with 0x11, 0x3, 0x0 "), "{said}");
        assert!(lines[2].starts_with("refused-call: mprotect ("), "{said}");
    }
}

/// The same calls without the filter: the kernel makes them, so the test above does not pass by itself.
#[test]
fn without_the_filter_the_same_calls_are_made() {
    let (end, said) = child(|| {
        // PTRACE_TRACEME
        assert_eq!(ask(libc::SYS_ptrace, [0; 3]), None);
        // SAFETY: as above.
        unsafe {
            let room = libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
            assert_eq!(libc::mprotect(room, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
        }
        // starting a program without a name: the kernel looks for the name
        assert_eq!(ask(libc::SYS_execve, [0; 3]), Some(libc::EFAULT));
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

/// A program inherits the blocked signals of the one that starts it. Without the step in `listen` this child ends with SIGSYS.
#[test]
fn a_call_is_refused_also_when_all_signals_were_blocked_at_the_start() {
    let (end, said) = child(|| {
        // SAFETY: the set is new, and the calls write into it alone.
        unsafe {
            let mut all: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&raw mut all);
            assert_eq!(libc::sigprocmask(libc::SIG_BLOCK, &raw const all, std::ptr::null_mut()), 0);
        }
        shut(Node::Logs).unwrap();
        assert_eq!(ask(libc::SYS_ptrace, [0; 3]), Some(libc::ENOSYS));
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

/// A program cannot be started, a thread can, and the thread has the same filter. The C library blocks all signals while it starts a program, so the refusal is an
/// error and no signal, which would end this child.
#[test]
fn a_thread_that_starts_later_has_the_filter_too() {
    let (end, said) = child(|| {
        shut(Node::Store).unwrap();
        assert!(std::process::Command::new("/bin/true").status().is_err());
        let inside = std::thread::spawn(|| ask(libc::SYS_bpf, [0; 3])).join().unwrap();
        assert_eq!(inside, Some(libc::ENOSYS));
        // and nobody takes it off or puts another one on
        assert_eq!(ask(libc::SYS_seccomp, [0, 0, 0]), Some(libc::ENOSYS));
    });
    assert_eq!(end, End::Exit(0), "{said}");
    assert!(said.contains("refused-call: bpf ("), "{said}");
}

/// What the two programs with a disk do all day still works: files, threads, TCP, UDP, waiting.
#[test]
fn what_the_list_names_goes_on() {
    let room = Room::new("node");
    for (node, refused_there) in [(Node::Store, &[][..]), (Node::Logs, &["listen"][..])] {
        let place = room.path().to_path_buf();
        let (end, said) = child(move || {
            // logship opens no port, so this one is there before
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            shut(node).unwrap();
            let file = place.join(node.word());
            std::fs::write(&file, "one").unwrap();
            File::open(&file).unwrap().sync_all().unwrap();
            std::fs::rename(&file, place.join("other")).unwrap();
            assert_eq!(std::fs::read_to_string(place.join("other")).unwrap(), "one");
            assert_eq!(std::fs::read_dir(&place).unwrap().count(), 1);
            std::fs::remove_file(place.join("other")).unwrap();
            let mut to = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            to.set_nodelay(true).unwrap();
            to.write_all(b"x").unwrap();
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket.send_to(b"x", socket.local_addr().unwrap()).unwrap();
            assert_eq!(socket.recv(&mut [0; 4]).unwrap(), 1);
            let many: Vec<_> = (0..8).map(|number| std::thread::spawn(move || vec![number; 1 << 20].len())).collect();
            assert!(many.into_iter().all(|thread| thread.join().unwrap() == 1 << 20));
            std::thread::sleep(std::time::Duration::from_millis(2));
            // a port is opened by the store alone
            assert_eq!(TcpListener::bind("127.0.0.1:0").is_ok(), node == Node::Store);
        });
        assert_eq!(end, End::Exit(0), "{node:?}: {said}");
        let refused: Vec<&str> = said.lines().map(|line| line.split(' ').nth(1).unwrap_or(line)).collect();
        assert_eq!(refused, refused_there, "{said}");
    }
}

/// The two that ask a service read files and connect. They keep nothing on a disk.
#[test]
fn what_only_asks_reads_and_connects() {
    let room = Room::new("asks");
    for node in [Node::Rows, Node::Copy] {
        let file = room.path().join(node.word());
        std::fs::write(&file, "one").unwrap();
        let (end, said) = child(move || {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            shut(node).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
            TcpStream::connect(listener.local_addr().unwrap()).unwrap().write_all(b"x").unwrap();
            assert!(std::fs::remove_file(&file).is_err());
            assert!(std::fs::rename(&file, file.with_extension("new")).is_err());
            assert!(TcpListener::bind("127.0.0.1:0").is_err());
        });
        assert_eq!(end, End::Exit(0), "{node:?}: {said}");
        assert_eq!(said.lines().count(), 3, "{said}");
    }
}

/// The two with a folder of their own write files there, and no address of theirs can be reached or asked: the one has the keys of the server.
#[test]
fn what_keeps_files_alone_has_no_network() {
    let room = Room::new("files");
    for node in [Node::Keys, Node::Orders] {
        let place = room.path().join(node.word());
        std::fs::create_dir(&place).unwrap();
        let (end, said) = child(move || {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let (mut here, mut there) = std::os::unix::net::UnixStream::pair().unwrap();
            shut(node).unwrap();
            std::fs::write(place.join("one.new"), "one").unwrap();
            File::open(place.join("one.new")).unwrap().sync_all().unwrap();
            std::fs::rename(place.join("one.new"), place.join("one")).unwrap();
            assert_eq!(std::fs::read_to_string(place.join("one")).unwrap(), "one");
            std::fs::remove_file(place.join("one")).unwrap();
            here.write_all(b"y").unwrap();
            assert_eq!(there.read(&mut [0; 4]).unwrap(), 1);
            assert!(UdpSocket::bind("127.0.0.1:0").is_err());
            assert!(TcpStream::connect(listener.local_addr().unwrap()).is_err());
        });
        assert_eq!(end, End::Exit(0), "{node:?}: {said}");
        let refused: Vec<&str> = said.lines().map(|line| line.split(' ').nth(1).unwrap_or(line)).collect();
        assert_eq!(refused, ["socket", "socket"], "{node:?}: {said}");
    }
}

/// What the desk of the orders does with its files: a folder with a mode, a file with a mode, and a lock that another run may have.
#[test]
fn the_desk_of_the_orders_keeps_its_files() {
    use std::os::unix::fs::PermissionsExt as _;
    let room = Room::new("desk");
    for node in [Node::Store, Node::Orders] {
        let place = room.path().join(node.word());
        let (end, said) = child(move || {
            shut(node).unwrap();
            std::fs::create_dir(&place).unwrap();
            std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o711)).unwrap();
            let lock = File::create(place.join("lock")).unwrap();
            lock.set_permissions(std::fs::Permissions::from_mode(0o640)).unwrap();
            lock.try_lock().unwrap();
            let other = File::open(place.join("lock")).unwrap();
            assert!(matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
            lock.unlock().unwrap();
            other.try_lock().unwrap();
            assert!(std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o4711)).is_err());
        });
        assert_eq!(end, End::Exit(0), "{node:?}: {said}");
        assert_eq!(said.lines().count(), 1, "{node:?}: {said}");
    }
}

/// Those that open nothing: they work with what they had before, and get no file, no socket and no connection of their own.
#[test]
fn what_opens_nothing_works_with_what_it_has() {
    for node in [Node::Door, Node::Installer, Node::Disks, Node::Packets] {
        let (end, said) = child(move || {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            let (mut here, mut there) = std::os::unix::net::UnixStream::pair().unwrap();
            shut(node).unwrap();
            socket.send_to(b"x", socket.local_addr().unwrap()).unwrap();
            assert_eq!(socket.recv(&mut [0; 4]).unwrap(), 1);
            here.write_all(b"y").unwrap();
            assert_eq!(there.read(&mut [0; 4]).unwrap(), 1);
            assert_eq!(std::thread::spawn(|| vec![1u8; 1 << 20].len()).join().unwrap(), 1 << 20);
            assert!(File::open("/proc/self/status").is_err());
            assert!(UdpSocket::bind("127.0.0.1:0").is_err());
            let address = socket.local_addr().unwrap();
            assert!(TcpStream::connect(address).is_err());
        });
        assert_eq!(end, End::Exit(0), "{node:?}: {said}");
        let refused: Vec<&str> = said.lines().map(|line| line.split(' ').nth(1).unwrap_or(line)).collect();
        // a file is refused without a line: the standard library asks the kernel's own files too, and goes on without them
        assert_eq!(refused, ["socket", "socket"], "{node:?}: {said}");
    }
}

/// A second thread would stay outside of the filter.
#[test]
fn a_program_that_has_threads_already_is_told_no() {
    let (end, said) = child(|| {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || stopped.recv());
        assert!(matches!(shut(Node::Logs), Err(NotShut::Threads(2))));
        // and it can still do what it could before
        assert_ne!(ask(libc::SYS_execve, [0; 3]), Some(libc::ENOSYS));
        drop(stop);
        // drop: it ends with an error because the other side has gone
        let _ = other.join().unwrap();
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

/// The signal of the filter, sent by a program and not by the filter, changes nothing.
#[test]
fn a_signal_that_somebody_sent_is_passed_over() {
    let (end, said) = child(|| {
        shut(Node::Store).unwrap();
        // SAFETY: plain numbers.
        assert_eq!(unsafe { libc::raise(libc::SIGSYS) }, 0);
        assert_eq!(ask(libc::SYS_getpid, [0; 3]), None);
    });
    assert_eq!((end, said.as_str()), (End::Exit(0), ""));
}

#[test]
fn a_line_that_is_too_long_is_cut_and_a_call_without_a_name_has_its_number() {
    let line = Line::of(600, [u64::MAX; 3], 38);
    assert!(line.bytes[..line.length].starts_with(b"refused-call: without a name here (600) with 0xffffffffffffffff, "));
    assert!(line.length <= line.bytes.len());
    let mut full = Line { bytes: [b'x'; 200], length: 199 };
    std::fmt::Write::write_str(&mut full, "ab").unwrap();
    assert_eq!((full.length, full.bytes[199]), (200, b'a'));
}
