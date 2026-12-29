use std::{
    net::{TcpListener, TcpStream, UdpSocket},
    process::Command,
};

use super::*;
use crate::{
    node_linux::tests::{child, End},
    reach::{reads, writes, Connects, Sends, Tcp, Udp, WITH_SIGNALS, WITH_UDP},
};

/// Folders of this test: one to read, one to write, and one that is on no list.
struct Folders {
    root: PathBuf,
    reads: PathBuf,
    writes: PathBuf,
    outside: PathBuf,
}

impl Drop for Folders {
    fn drop(&mut self) {
        // drop: they lie in the folder for temporary files, which the system empties
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn folders(name: &str) -> Folders {
    let root = std::env::temp_dir().join(format!("azlin-reach-{}-{name}", std::process::id()));
    let folder = |name: &str| {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("file"), "x").unwrap();
        folder
    };
    let [reads, writes, outside] = ["reads", "writes", "outside"].map(folder);
    Folders { root, reads, writes, outside }
}

fn reach(folders: &Folders, listens: u16, connects: u16) -> Reach {
    Reach {
        places: vec![reads("/proc/self"), reads(&folders.reads), writes(&folders.writes)],
        tcp: Tcp { listens: vec![listens], connects: Connects::To(vec![connects]) },
        udp: Udp { listens: vec![listens], sends: Sends::To(vec![connects]) },
    }
}

fn denied<T>(done: io::Result<T>) -> bool {
    done.is_err_and(|why| why.raw_os_error() == Some(libc::EACCES))
}

/// Two free ports of this machine, and nobody else asks for them now.
fn two_ports() -> (u16, u16) {
    let one = TcpListener::bind("127.0.0.1:0").unwrap();
    let two = TcpListener::bind("127.0.0.1:0").unwrap();
    (one.local_addr().unwrap().port(), two.local_addr().unwrap().port())
}

#[test]
fn a_folder_that_is_not_named_is_closed() {
    let all = folders("files");
    // the same without the lock: everything works, so the refusals below come from it
    assert!(std::fs::read(all.outside.join("file")).is_ok() && std::fs::write(all.reads.join("file"), "x").is_ok());
    let (end, said) = child(|| {
        close(&reach(&all, 1, 1), WITH_SIGNALS).unwrap();
        assert_eq!(std::fs::read(all.reads.join("file")).unwrap(), b"x");
        assert!(denied(std::fs::write(all.reads.join("file"), "y")));
        assert!(denied(std::fs::write(all.reads.join("new"), "y")));
        std::fs::write(all.writes.join("new"), "y").unwrap();
        std::fs::rename(all.writes.join("new"), all.writes.join("newer")).unwrap();
        std::fs::remove_file(all.writes.join("newer")).unwrap();
        assert!(denied(std::fs::read(all.outside.join("file"))));
        // over a link that stands in a folder of the program
        std::os::unix::fs::symlink(all.outside.join("file"), all.writes.join("link")).unwrap();
        assert!(denied(std::fs::read(all.writes.join("link"))));
        std::fs::remove_file(all.writes.join("link")).unwrap();
        assert!(denied(std::fs::read("/etc/passwd")));
        // a file of /proc is open for as long as the program runs: its place in the kernel is held (see `made`)
        assert!(std::fs::read("/proc/self/status").is_ok());
        // anybody may read it, and it says much of another process
        assert!(denied(std::fs::read("/proc/1/status")));
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

#[test]
fn a_program_in_a_folder_that_may_be_written_does_not_start() {
    let all = folders("programs");
    let program = all.writes.join("true");
    std::fs::copy("/bin/true", &program).unwrap();
    assert!(Command::new(&program).status().unwrap().success(), "without the lock it starts");
    let (end, said) = child(|| {
        close(&reach(&all, 1, 1), WITH_SIGNALS).unwrap();
        assert!(denied(Command::new(&program).status()));
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

#[test]
fn a_port_that_is_not_named_is_closed() {
    let all = folders("ports");
    let (mine, other) = two_ports();
    let service = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = service.local_addr().unwrap().port();
    let stranger = TcpListener::bind("127.0.0.1:0").unwrap();
    let to_the_stranger = stranger.local_addr().unwrap();
    assert!(TcpStream::connect(to_the_stranger).is_ok(), "without the lock it connects");
    let (end, said) = child(|| {
        let version = close(&reach(&all, mine, to), WITH_SIGNALS).unwrap();
        TcpListener::bind(("127.0.0.1", mine)).unwrap();
        assert!(denied(TcpListener::bind(("127.0.0.1", other))));
        TcpStream::connect(("127.0.0.1", to)).unwrap();
        assert!(denied(TcpStream::connect(to_the_stranger)));
        if version >= WITH_UDP {
            let socket = UdpSocket::bind(("127.0.0.1", mine)).unwrap();
            assert!(denied(UdpSocket::bind(("127.0.0.1", other))));
            socket.send_to(b"x", ("127.0.0.1", to)).unwrap();
            assert!(denied(socket.send_to(b"x", to_the_stranger)));
        } else {
            eprintln!("this kernel has version {version} of Landlock, which does not look at UDP: that half was not tried");
        }
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

#[test]
fn a_signal_to_a_process_outside_is_refused() {
    let all = folders("signals");
    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    let number = libc::pid_t::try_from(other.id()).unwrap();
    // SAFETY: plain numbers. Signal 0 only asks whether a signal could be sent.
    let ask = || unsafe { libc::kill(number, 0) };
    assert_eq!(ask(), 0, "without the lock it could");
    let (end, said) = child(|| {
        close(&reach(&all, 1, 1), WITH_SIGNALS).unwrap();
        assert_eq!(ask(), -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
    });
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(end, End::Exit(0), "{said}");
}

/// Both locks of a program, in the order of its `main`.
#[test]
fn the_filter_closes_after_the_folders() {
    let all = folders("both");
    let (end, said) = child(|| {
        close(&reach(&all, 1, 1), WITH_SIGNALS).unwrap();
        crate::node::shut(crate::node::Node::Logs).unwrap();
        assert_eq!(std::fs::read(all.reads.join("file")).unwrap(), b"x");
        assert!(denied(std::fs::read(all.outside.join("file"))));
    });
    assert_eq!(end, End::Exit(0), "{said}");
}

#[test]
fn a_lock_that_cannot_be_closed_says_why() {
    let all = folders("faults");
    let (end, said) = child(|| {
        assert!(matches!(close(&reach(&all, 1, 1), 1000), Err(NotClosed::TooOld { wanted: 1000, .. })));
        let mut missing = reach(&all, 1, 1);
        missing.places.push(reads("/not/there"));
        let why = close(&missing, WITH_SIGNALS).unwrap_err();
        assert!(why.to_string().contains("/not/there"), "{why}");
        // neither of them closed anything
        assert!(std::fs::read(all.outside.join("file")).is_ok());
        missing.places.pop();
        missing.places.push(crate::reach::reads_if_there("/not/there"));
        close(&missing, WITH_SIGNALS).unwrap();
    });
    assert_eq!(end, End::Exit(0), "{said}");
    let two = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_secs(1)));
    assert!(matches!(close(&reach(&all, 1, 1), WITH_SIGNALS), Err(NotClosed::Threads(2..))));
    two.join().unwrap();
}
