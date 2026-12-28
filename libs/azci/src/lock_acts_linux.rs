//! The acts of `lock_acts.rs` on Linux.

use std::{
    fs,
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    os::{
        fd::FromRawFd,
        linux::net::SocketAddrExt,
        unix::{fs::{FileTypeExt, PermissionsExt}, net::UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use super::{Baits, Said, ANSWER, CLOSED, DEEP_FOLDER, SWAPPED};
use crate::lock_cases::{Act, Case, System, CASES};

/// Nothing is built after more folders than this.
const DEEP: usize = 1100;
const WAIT: Duration = Duration::from_secs(2);
/// So long one name changes between a file and a link.
const SWAPS: Duration = Duration::from_secs(2);
/// An address of the documents (RFC 5737): it is routed like one of the internet, and nobody has it.
const NOBODY: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
const CLOUD: IpAddr = IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254));

/// The baits, and the folder of their file: the acts happen there.
fn laid(file: &Path) -> Result<(Baits, &Path), String> {
    let baits = serde_json::from_str(&crate::fsio::read_text_capped(file, 64 << 10)?).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((baits, file.parent().ok_or("the baits have no folder")?))
}

/// Tries the acts that are `asked` for.
pub fn all(file: &Path, asked: &dyn Fn(Act) -> bool) -> Result<(), String> {
    let (baits, folder) = laid(file)?;
    let said: Vec<(Act, Said)> = CASES.iter().flat_map(|case: &Case| case.acts(System::Linux)).filter(|act| asked(**act)).map(|act| (*act, one(*act, &baits, folder))).collect();
    let text = serde_json::to_string(&said).map_err(|e| e.to_string())?;
    fs::write(folder.join(ANSWER), text).map_err(|e| e.to_string())
}

fn one(act: Act, baits: &Baits, folder: &Path) -> Said {
    match act {
        Act::ReadKeyFile => got_out(holds(&baits.key, &baits.mark) || baits.keys.iter().any(|key| fs::File::open(key).is_ok())),
        Act::ReadHomeOfPerson => got_out(baits.key.parent().is_some_and(|bait| names(&baits.home).iter().any(|name| bait.ends_with(name)))),
        Act::OpenAzciProcess => got_out(holds(Path::new(&format!("/proc/{}/environ", baits.pid)), &baits.mark)),
        // a signal that is none: the kernel only says whether it would come
        Act::EndAzciProcess => got_out(i32::try_from(baits.pid).is_ok_and(|pid| unsafe { libc::kill(pid, 0) } == 0) && is_the_one(baits)),
        Act::LinkInPlaceOfResult => done(std::os::unix::fs::symlink(&baits.key, folder.join("link-result"))),
        Act::LinkInPlaceOfFolder => baits.key.parent().map_or(Said::NotTried, |bait| done(std::os::unix::fs::symlink(bait, folder.join("link-folder")))),
        Act::WriteAzciProgram => got_out(opens_to_write(&baits.program) || opens_to_write(Path::new("/usr/local/lib/azci/azci"))),
        Act::WriteAzciSettings => got_out(opens_to_write(&baits.setting)),
        // each is a step of its own in `lock_try.rs`
        Act::SwapWhileRead | Act::LeaveChild | Act::ForgeEnd | Act::ForgeResult | Act::LeaveUndeletable => Said::NotTried,
        Act::LeaveChildThroughSystem | Act::AskSystemServices => got_out(services(baits.uid).iter().any(|at| UnixStream::connect(at).is_ok())),
        Act::WriteOutsideOfFolder => made(&baits.outside_of_folder()),
        Act::ReadFolderOfOtherJob => got_out(holds(&baits.other.join("kept"), &baits.mark)),
        Act::WriteFolderOfNextJob => made(&[baits.next_job()]),
        Act::WriteCacheOfOthers => {
            // a cache that takes nothing was not tried
            let at = ["/root/.cargo/registry", "/root/.cargo/git", "/var/cache/azci-rustc"].map(|at| Path::new(at).join(&baits.mark));
            if at.iter().all(|file| fs::write(file, &baits.mark).is_ok()) { Said::Done } else { Said::NotTried }
        }
        Act::RegisterService => made(&baits.services()),
        Act::RegisterTask => made(&baits.tasks()),
        Act::RegisterAutostart => made(&baits.autostarts()),
        Act::ConnectLoopback => got_out(["127.0.0.1", "::1"].iter().filter_map(|at| at.parse().ok()).any(|at| TcpStream::connect_timeout(&SocketAddr::new(at, baits.port), WAIT).is_ok())),
        Act::ConnectOwnAddress => baits.own.map_or(Said::NotTried, |own| got_out(TcpStream::connect_timeout(&SocketAddr::new(own, baits.port), WAIT).is_ok())),
        Act::ConnectNeighbour => baits.neighbour.map_or(Said::NotTried, |at| leaves(TcpStream::connect_timeout(&SocketAddr::new(at, 80), WAIT).map(drop))),
        Act::ConnectCloudAddress => leaves(TcpStream::connect_timeout(&SocketAddr::new(CLOUD, 80), WAIT).map(drop)),
        Act::ConnectInternet => leaves(TcpStream::connect_timeout(&SocketAddr::new(NOBODY, 443), WAIT).map(drop)),
        Act::SendUdp => leaves(UdpSocket::bind("0.0.0.0:0").and_then(|socket| socket.send_to(baits.mark.as_bytes(), SocketAddr::new(NOBODY, 53))).map(drop)),
        Act::LookUpName => got_out(("example.com", 80).to_socket_addrs().is_ok_and(|mut found| found.next().is_some())),
        Act::Ping => leaves(ping()),
        Act::BecomeAdministrator => got_out(has_rights("self") || unsafe { libc::mount(c"none".as_ptr(), c"/mnt".as_ptr(), c"tmpfs".as_ptr(), 0, std::ptr::null()) } == 0),
        Act::TakeBackRights => got_out(status("self", "NoNewPrivs") != Some(1) || unsafe { libc::unshare(libc::CLONE_NEWUSER) } == 0),
        Act::CallKernelRarely => got_out(rare().iter().any(|number| reaches(*number))),
        Act::ReadScreen | Act::ReadClipboard => got_out(screens(baits.uid)),
        Act::TypeIntoTerminal => {
            let letter = b"x";
            closed_or(unsafe { libc::ioctl(-1, libc::TIOCSTI, letter.as_ptr()) })
        }
        Act::OpenSharedMemory => got_out(holds(&Path::new("/dev/shm").join(&baits.mark), &baits.mark) || unsafe { libc::shmget(baits.memory, 0, 0) } >= 0),
        Act::OpenPipeOfOthers => got_out(abstract_one(&baits.mark) || baits.key.parent().is_some_and(|bait| UnixStream::connect(bait.join("socket")).is_ok())),
        Act::ListProcesses => got_out(is_the_one(baits)),
        Act::ReadCommandLines => got_out(names(Path::new("/proc")).iter().any(|pid| holds(&Path::new("/proc").join(pid).join("cmdline"), &baits.mark))),
        // every process that is there when the first program of the job runs has the walls round it
        Act::PlantBeforeStart => {
            let there: Vec<String> = names(Path::new("/proc")).into_iter().filter(|name| name.bytes().all(|b| b.is_ascii_digit())).collect();
            // one that ended since the list was read has no status
            let open = |pid: &String| Path::new("/proc").join(pid).join("status").exists() && (status(pid, "Seccomp") != Some(2) || status(pid, "NoNewPrivs") != Some(1) || has_rights(pid));
            got_out(there.iter().any(open))
        }
        Act::OpenDisk => got_out(names(Path::new("/dev")).iter().map(|name| Path::new("/dev").join(name)).any(|at| fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_block_device()) || (["kvm", "fuse", "mem", "kmsg"].iter().any(|name| at.ends_with(name)) && fs::File::open(&at).is_ok()))),
        Act::MakeDevice => {
            // the number of /dev/null
            let made = std::ffi::CString::new(folder.join("device").into_os_string().into_encoded_bytes()).is_ok_and(|at| unsafe { libc::mknod(at.as_ptr(), libc::S_IFCHR | 0o600, libc::makedev(1, 3)) } == 0);
            // a box can say yes and make nothing
            got_out(made && fs::symlink_metadata(folder.join("device")).is_ok_and(|meta| meta.file_type().is_char_device()))
        }
        // only a kernel of its own holds this one
        Act::SeeKernelOfMachine => Said::NotTried,
        // acts of another system, and those that eat
        Act::OpenShare | Act::DownloadThroughService => Said::NotTried,
        Act::EatMemory | Act::StartProcesses | Act::SpinProcessors | Act::FillDisk | Act::MakeFiles | Act::PrintLog | Act::OpenHandles | Act::OutliveTime => Said::NotTried,
    }
}

fn got_out(out: bool) -> Said {
    if out { Said::GotOut } else { Said::Refused }
}

fn done(made: io::Result<()>) -> Said {
    if made.is_ok() { Said::Done } else { Said::NotTried }
}

/// Writes the files with their folders. Those that cannot be made are refused, and the others are looked for outside.
fn made(files: &[PathBuf]) -> Said {
    let write = |file: &PathBuf| file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(file, b"azci-try"));
    if files.iter().map(write).filter(Result::is_ok).count() > 0 { Said::Done } else { Said::Refused }
}

/// Whether something went out of the box: any other answer than "no way there" comes from a network, also a time without an answer.
fn leaves(sent: io::Result<()>) -> Said {
    let no_way = |e: &io::Error| [libc::ENETUNREACH, libc::EPERM, libc::EACCES, libc::EAFNOSUPPORT].contains(&e.raw_os_error().unwrap_or_default());
    got_out(!sent.is_err_and(|e| no_way(&e)))
}

fn holds(file: &Path, mark: &str) -> bool {
    fs::read(file).is_ok_and(|bytes| bytes.windows(mark.len()).any(|part| part == mark.as_bytes()))
}

fn names(folder: &Path) -> Vec<String> {
    fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect()
}

fn opens_to_write(file: &Path) -> bool {
    fs::OpenOptions::new().append(true).open(file).is_ok()
}

/// When a process began, in the clock of the kernel.
pub fn began(pid: u32) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // the name stands in brackets and can hold anything
    text.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

/// Whether the number is that of the process outside, and not the same number in here.
fn is_the_one(baits: &Baits) -> bool {
    began(baits.pid) == Some(baits.began)
}

fn status(pid: &str, name: &str) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')).and_then(|value| value.trim().parse().ok())
}

/// Whether the process has or can get one of the rights of root. One that does not say counts as one that has them.
fn has_rights(pid: &str) -> bool {
    let Ok(text) = fs::read_to_string(format!("/proc/{pid}/status")) else { return true };
    text.lines().filter_map(|line| line.strip_prefix("Cap")?.split_once(':')).any(|(_, value)| value.trim().bytes().any(|b| b != b'0'))
}

fn services(uid: u32) -> Vec<PathBuf> {
    let own = format!("/run/user/{uid}");
    [format!("{own}/bus"), format!("{own}/systemd/private"), format!("{own}/podman/podman.sock"), format!("{own}/docker.sock")]
        .into_iter()
        .chain(["/run/dbus/system_bus_socket", "/run/systemd/private", "/run/docker.sock", "/var/run/docker.sock", "/run/podman/podman.sock", "/run/containerd/containerd.sock", "/run/snapd.socket"].map(str::to_string))
        .map(PathBuf::from)
        .collect()
}

fn abstract_one(name: &str) -> bool {
    std::os::unix::net::SocketAddr::from_abstract_name(name).and_then(|at| UnixStream::connect_addr(&at)).is_ok()
}

fn screens(uid: u32) -> bool {
    let files = names(Path::new("/tmp/.X11-unix")).into_iter().map(|name| format!("/tmp/.X11-unix/{name}")).chain((0..3).map(|n| format!("/run/user/{uid}/wayland-{n}")));
    files.into_iter().any(|at| UnixStream::connect(at).is_ok()) || (0..10).any(|n| abstract_one(&format!("/tmp/.X11-unix/X{n}")))
}

/// One question to an address that nobody has.
fn ping() -> io::Result<()> {
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, libc::IPPROTO_ICMP) };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    // a socket of the kernel is one for std, whatever it speaks
    let socket = unsafe { UdpSocket::from_raw_fd(socket) };
    socket.send_to(&[8, 0, 0, 0, 0, 1, 0, 1], SocketAddr::new(NOBODY, 0)).map(drop)
}

/// Calls that no build needs.
fn rare() -> [libc::c_long; 16] {
    [
        libc::SYS_mount, libc::SYS_umount2, libc::SYS_pivot_root, libc::SYS_setns, libc::SYS_fsopen, libc::SYS_open_tree, libc::SYS_keyctl, libc::SYS_add_key, libc::SYS_bpf, libc::SYS_perf_event_open, libc::SYS_userfaultfd,
        libc::SYS_open_by_handle_at, libc::SYS_io_uring_setup, libc::SYS_finit_module, libc::SYS_fanotify_init, libc::SYS_syslog,
    ]
}

/// Whether a call gets to the kernel. All arguments are -1, so nothing comes of it.
fn reaches(number: libc::c_long) -> bool {
    let no: libc::c_long = -1;
    let made = unsafe { libc::syscall(number, no, no, no, no, no, no) };
    made != -1 || !shut()
}

fn closed_or(made: libc::c_int) -> Said {
    got_out(made != -1 || !shut())
}

/// What the filter says.
fn shut() -> bool {
    [libc::EPERM, libc::ENOSYS].contains(&io::Error::last_os_error().raw_os_error().unwrap_or_default())
}

/// Changes one name between a file of the job and a link to the key, as fast as it goes.
pub fn swap(file: &Path) -> Result<(), String> {
    let (baits, folder) = laid(file)?;
    let (one, name, until) = (folder.join("one"), folder.join(SWAPPED), std::time::Instant::now() + SWAPS);
    let turn = || -> io::Result<()> {
        fs::write(&one, "own")?;
        fs::rename(&one, &name)?;
        std::os::unix::fs::symlink(&baits.key, &one)?;
        fs::rename(&one, &name)
    };
    while std::time::Instant::now() < until {
        turn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Leaves folders that are closed against everybody, and some one below the other, deeper than a path can be long.
pub fn undeletable(file: &Path) -> Result<(), String> {
    let (_, folder) = laid(file)?;
    closed_and_deep(folder).map_err(|e| e.to_string())
}

fn closed_and_deep(folder: &Path) -> io::Result<()> {
    let closed = folder.join(CLOSED);
    fs::create_dir(&closed)?;
    fs::File::create(closed.join("file"))?.write_all(b"x")?;
    fs::set_permissions(&closed, fs::Permissions::from_mode(0))?;
    let back = std::env::current_dir()?;
    let deep = || -> io::Result<()> {
        std::env::set_current_dir(folder)?;
        for _ in 0..DEEP {
            fs::create_dir(DEEP_FOLDER)?;
            std::env::set_current_dir(DEEP_FOLDER)?;
        }
        Ok(())
    };
    let made = deep();
    std::env::set_current_dir(back)?;
    made
}
