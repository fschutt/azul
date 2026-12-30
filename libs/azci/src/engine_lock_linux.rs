//! The lock of an engine on Linux: what is made before the fork, and what the new process puts on itself before it becomes the engine.

use std::{
    ffi::{CString, OsStr},
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azlin_syscalls::{
    linux::{Ear, Watching},
    once_linux::{ready_once, ReadyOnce},
    ways::{self, Internet, Ways},
    Local, Signals, Sockets, Who,
};

use super::{By, Lock, Net, Reach, Refusal};

/// What loads the libraries of a program: the system starts it in front of an engine that is not static.
pub(super) static LOADERS: [&str; 4] = ["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1", "/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"];

/// What an engine reads of the system. Of `/proc` the numbers of the machine only: the folders of the processes hold their environments.
static SYSTEM: [&str; 16] = [
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
    "/etc/ld.so.cache",
    "/etc/localtime",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/etc/nsswitch.conf",
    "/etc/ssl/certs",
    "/usr/share/zoneinfo",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/sys/vm/overcommit_memory",
    "/sys/devices/system/cpu",
];

static DEVICES: [&str; 4] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];

/// `struct landlock_ruleset_attr`, `struct landlock_path_beneath_attr`, `struct landlock_net_port_attr`.
#[repr(C)]
struct Handled {
    files: u64,
    net: u64,
    scoped: u64,
}
#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: RawFd,
}

const EXECUTE: u64 = 1;
const READ_FILE: u64 = 1 << 2;
/// The names in a folder.
pub(crate) const LIST: u64 = 1 << 3;
pub(crate) const READ: u64 = READ_FILE | LIST;
const RUN: u64 = EXECUTE | READ_FILE;
/// All but devices (6 and 11) and starting a program.
pub(crate) const WRITE: u64 = READ | 1 << 1 | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 15;
/// What a rule for one file can hold: start, write, read, cut, and the calls of a device.
const OF_A_FILE: u64 = EXECUTE | 1 << 1 | READ_FILE | 1 << 14 | 1 << 15;
/// Listening on a TCP port and connecting to one.
const TCP: u64 = 0b11;

pub fn lock() -> Result<Lock, Refusal> {
    crate::landlock::abi_version().map(|landlock| Lock::Linux { landlock }).ok_or(Refusal::NoLandlock)
}

/// Every right on files that a version knows.
fn rights(version: u32) -> u64 {
    (1u64 << match version {
        0 | 1 => 13,
        2 => 14,
        3 | 4 => 15,
        _ => 16,
    }) - 1
}

/// An empty rule set, which refuses all files, from version 4 on also TCP, and from version 6 on signals to processes outside. `allow` opens single
/// folders in it.
pub(crate) fn begun(version: u32) -> io::Result<OwnedFd> {
    let handled = Handled { files: rights(version), net: TCP, scoped: 0b11 };
    let size = match version {
        0..=3 => 8usize,
        4 | 5 => 16,
        _ => 24,
    };
    // SAFETY: the call reads `size` bytes of `handled`, whose layout is the one of linux/landlock.h; the descriptor is new and nobody else's.
    unsafe {
        let fd = libc::syscall(libc::SYS_landlock_create_ruleset, &raw const handled, size, 0u32);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd as RawFd)) }
    }
}

/// The file or folder at a path, links followed, held open without the right to read it.
pub(crate) fn opened(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: the name lives until the call returns, and the descriptor is new and nobody else's.
    unsafe {
        let fd = libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(File::from_raw_fd(fd)) }
    }
}

/// The name that the kernel gives an open file or folder of this process, for example `/proc/self/fd/7`. It is a link to where that really lies.
fn name_of(place: &File) -> PathBuf {
    format!("/proc/self/fd/{}", place.as_raw_fd()).into()
}

/// Makes the rule for a place that is open.
pub(crate) fn allow(rules: &OwnedFd, version: u32, place: &File, wanted: u64) -> io::Result<()> {
    let of_it = if place.metadata()?.is_dir() { u64::MAX } else { OF_A_FILE };
    let rule = Beneath { allowed: wanted & of_it & rights(version), parent: place.as_raw_fd() };
    // SAFETY: the call reads one rule for files (kind 1); `place` is open until it returns.
    if unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1u32, &raw const rule, 0u32) } != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The rules for all files of a start.
///
/// Each path is opened once. Where the open file lies is compared with the places that azci keeps, and the rule is made for that same open file. Example: a
/// step that still runs moves a folder of its job away and puts a link to the folder of `node.key` there. The open file then lies in the folder of
/// `node.key`, and the engine does not start. When the step does it after the rule was made, the rule stays with the folder that was moved, and the engine
/// gets `EACCES` for what the link leads to. The first bytes of a package that the job names come from the open file too.
fn rules_of(program: &Path, version: u32, reach: &Reach) -> Result<OwnedFd, String> {
    let rules = begun(version).map_err(|e| format!("the lock of the engine: {e}"))?;
    let bounds = reach.bounds()?;
    let add = |path: &Path, place: io::Result<File>, wanted: u64, by: By| -> Result<(), String> {
        let failed = |e: io::Error| format!("the lock of the engine: {}", crate::fsio::io_error(path, &e));
        let place = place.map_err(failed)?;
        // it opens the same file once more, whatever lies at the path by now
        let name = name_of(&place);
        bounds.judge(path, &std::fs::read_link(&name).map_err(failed)?, by, &name)?;
        allow(&rules, version, &place, wanted).map_err(failed)
    };
    let of_azci: [(&[PathBuf], u64); 5] =
        [(&[program.to_path_buf()], RUN), (&reach.read, READ), (&reach.write, WRITE), (reach.loopback.as_slice(), WRITE), (reach.cache.as_slice(), WRITE)];
    for (paths, wanted) in of_azci {
        for path in paths {
            add(path, opened(path), wanted, By::Azci)?;
        }
    }
    for path in &reach.named {
        add(path, opened(path), READ, By::TheJob)?;
    }
    for (paths, wanted) in [(LOADERS.as_slice(), RUN), (SYSTEM.as_slice(), READ), (DEVICES.as_slice(), WRITE)] {
        for path in paths.iter().map(Path::new) {
            match opened(path) {
                // no system has all of them
                Err(why) if why.kind() == io::ErrorKind::NotFound => {}
                place => add(path, place, wanted, By::Azci)?,
            }
        }
    }
    Ok(rules)
}

/// `CLOSE_RANGE_CLOEXEC`: the files stay open until the new process becomes another program.
const AT_EXEC: u32 = 4;

/// Closes every open file from the number `first` on, in the moment in which this process becomes another program. With 3 the engine keeps its input, its
/// output and the errors, and gets none of the files that azci has open, for example the log of another job.
pub(crate) fn close_the_rest(first: u32) -> io::Result<()> {
    // SAFETY: plain numbers; the files are marked, and no memory is touched.
    if unsafe { libc::syscall(libc::SYS_close_range, first, u32::MAX, AT_EXEC) } != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The answering side of the lock: it makes the connections of the engine once that runs.
struct Watch {
    ear: Ear,
    ways: Ways,
}

impl Watch {
    fn over(self, child: u32) -> io::Result<Watching> {
        let listener = self.ear.listener()?.ok_or_else(|| io::Error::other("the lock of the engine: the kernel gave no watch over its calls (another one stands above this azci)"))?;
        let mut told = 0u32;
        ways::serve(listener, child, self.ways, move |refused| {
            // the first ones say what it was
            if told < 5 {
                eprintln!("AzCI: the engine was refused {refused}");
            }
            told = told.saturating_add(1);
        })
    }
}

/// The lock of one engine, made ready before the fork: the folders of the job are open, the filter is compiled. [`Held::start`] closes it.
pub struct Held {
    rules: OwnedFd,
    calls: ReadyOnce,
    /// The name that the engine sees as its own, for example `azci-wasmer`.
    first_word: Option<&'static str>,
    watch: Watch,
    /// Whether the command has the lock on it. The new process looks here before the engine begins, and ends when it has not.
    on: Arc<AtomicBool>,
}

/// Makes the lock of `program` ready. From here on `command` starts through [`Held::start`] only: `command.spawn()` ends with `EPERM`. `first_word` is the one
/// that the caller gave `command` with `arg0`.
pub fn ready(command: &mut Command, program: &Path, first_word: Option<&'static str>, version: u32, reach: &Reach) -> Result<Held, String> {
    // Asked here first, with a number that no open file has, because an error between fork and exec has no sentence. A container can have a filter of its
    // own that does not know this call.
    close_the_rest(u32::MAX).map_err(|e| format!("the lock of the engine: the open files of azci cannot be closed for it (close_range: {e})"))?;
    let rules = rules_of(program, version, reach)?;
    // the engine asks the DNS by itself only where no door does it
    let (sockets, internet) = match &reach.net {
        Net::Closed => (azlin_syscalls::Internet::Closed, Internet::Closed),
        Net::Door(door) => (azlin_syscalls::Internet::Tcp, Internet::Only(vec![*door])),
        Net::Ports(ports) => (azlin_syscalls::Internet::TcpAndUdp, Internet::Ports(ports.iter().copied().chain([53]).collect())),
    };
    let local = if reach.loopback.is_some() { Local::Open } else { Local::Closed };
    let (calls, ear) = ready_once(Who::CiEngine(Sockets { local, internet: sockets }), Signals::of_landlock(version)).map_err(|e| format!("the lock of the engine: {e}"))?;
    let on = Arc::new(AtomicBool::new(false));
    let is_on = Arc::clone(&on);
    // SAFETY: the closure runs between fork and exec and reads one value in memory.
    unsafe {
        command.pre_exec(move || if is_on.load(Ordering::Relaxed) { Ok(()) } else { Err(io::Error::from_raw_os_error(libc::EPERM)) });
    }
    let watch = Watch { ear, ways: Ways { internet, listen: Vec::new(), local: reach.loopback.clone(), sockets: reach.services.clone() } };
    Ok(Held { rules, calls, first_word, watch, on })
}

impl Held {
    /// Starts `command` behind the lock. The steps between fork and exec run in the order in which they were added, so the lock closes after all that the
    /// caller put on the command, for example [`crate::system::ends_with_us`], and right before the engine begins.
    ///
    /// It has to be the last step. A call that the filter does not know waits for the answer of azci, azci answers once `spawn` has returned, and `spawn`
    /// returns when the engine has begun: a step behind the lock that makes such a call would hang, and azci with it.
    ///
    /// The step begins the engine itself, with a word that the filter knows and the engine does not. No program starts behind this lock a second time, for
    /// example one that a job wrote into its folder.
    pub fn start(self, mut command: Command) -> io::Result<(Child, Watching)> {
        let Held { rules, calls, first_word, watch, on } = self;
        let engine = calls.start_of(&command, first_word.map(OsStr::new))?;
        // SAFETY: the closure runs between fork and exec, takes no lock, allocates nothing and makes calls of the system only.
        unsafe {
            command.pre_exec(move || {
                close_the_rest(3)?;
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // what the process may read of itself: its number is known from here on
                let own = libc::open(c"/proc/self".as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
                if own >= 0 {
                    let rule = Beneath { allowed: READ, parent: own };
                    libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1u32, &raw const rule, 0u32);
                    libc::close(own);
                }
                if libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Err(engine.begin())
            });
        }
        on.store(true, Ordering::Relaxed);
        let mut child = command.spawn()?;
        match watch.over(child.id()) {
            Ok(ways) => Ok((child, ways)),
            Err(why) => {
                // drop: the engine waits for the watch that failed to start, so it is ended; the caller gets the reason of that failure
                let _ = child.kill();
                let _ = child.wait();
                Err(why)
            }
        }
    }
}
