//! The walls of a native box: `azci __box FILE` builds them around itself and becomes the first process inside.
//!
//! There is no other program and no daemon behind this: no podman, no crun, no right of the machine. The order of the steps is where such programs
//! have failed, so it is written down here with the reason of each:
//!
//!  1. The scope. The user's systemd has put this process into a cgroup with the limits before it began. Nothing of the box ever ran without them.
//!  2. Limits that go with a process (open files, no core files, first to go when the memory runs out, the processors where the cgroup cannot).
//!  3. A new user namespace, alone and first, with one user in it: root inside is this user outside. All rights that the next steps need are rights
//!     over things of this namespace only. No other user exists, so nothing can be given to one.
//!  4. The other namespaces: files, processes, network, messages between processes, names, cgroups. The cgroup one after step 1, so that the box sees
//!     its own limits as the top. Then a fork: the first process of the new process namespace is the one that goes on.
//!  5. No mount of the box is seen outside, and none from outside comes in later (private, before the first mount).
//!  6. The files: the image below, an own folder over it. Then every other mount, the outer ones first. What is mounted was opened before by a path
//!     without a link, and what it is mounted on is opened inside of the new root the same way, and both are used by their handles: a link that an
//!     earlier job left in the checkout leads nowhere (the mount races of runc: CVE-2025-31133, CVE-2025-52565, CVE-2025-52881). A mount gets
//!     read-only, no set-id programs and no devices before anybody can see it. No program of a job runs yet.
//!  7. /proc is that of the new process namespace. What it can change of the machine is read-only, what it tells of the kernel's memory is covered.
//!     The devices are six handles of the machine that are looked at by their numbers first.
//!  8. The new root becomes the root and the old one is taken off. Before the next program starts, the working folder is `/` and every handle but
//!     the four that are named here is closed: a handle or a folder of the machine that is left open is a way out (CVE-2024-21626).
//!  9. The network of the box is a loopback.
//! 10. No program gets new rights, and then all rights go, also those that a later program could get back. After the mounts, which need them.
//! 11. The filter of system calls (`own_filter.rs`), last: it closes what the steps above used.
//! 12. The next program is the copy of azci in the box, on a read-only mount: whatever a job does to `/proc/1/exe`, it is not the file of the machine
//!     (CVE-2019-5736). It looks at the walls from inside before it says that the box stands ([`crate::own_box`]).
//!
//! No program enters a box later. A step is started by the first process, which was born inside: it is asked over a socket that lies outside, and gets
//! two pipes and nothing else ([`step`], [`serve`]). Each step is under Landlock on top, so it cannot look into the first process.

use std::{
    collections::HashMap,
    ffi::CString,
    fs, io,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            ffi::OsStrExt,
            net::{UnixListener, UnixStream},
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::own_filter;

/// The hidden words: the program that builds the walls, and the one that asks for a step.
pub const WORD: &str = "__box";
pub const STEP: &str = "__box-step";
/// The handle by which the first process gets the socket of the steps.
const LISTENER: RawFd = 3;
/// What azci says when it could not start a step at all.
pub const NOT_STARTED: u8 = 125;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    Write,
    Read,
    /// It is read, and what is written over it goes to `upper`.
    Over,
}

/// One mount of the box.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mount {
    /// A path of the machine that no job has a hand in, without a link.
    pub from: PathBuf,
    /// What lies below it, where a job may have been: no part of it may be a link.
    #[serde(default)]
    pub below: PathBuf,
    pub to: String,
    pub how: How,
    /// For [`How::Over`]: a folder with `up` and `work`.
    #[serde(default)]
    pub upper: PathBuf,
}

/// What the box is made of.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    /// An empty folder of the machine that the root is mounted on.
    pub root: PathBuf,
    /// The layers of the image, the top one first.
    pub layers: Vec<PathBuf>,
    /// The folder with `up` and `work`, where the box writes.
    pub upper: PathBuf,
    pub mounts: Vec<Mount>,
    pub open: u64,
    pub shm_mb: u64,
    pub cpus: u64,
    /// The socket that takes the steps, outside of the box.
    pub socket: PathBuf,
    /// The first program inside with its words.
    pub first: Vec<String>,
}

/// What a step is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Request {
    pub words: Vec<String>,
    pub variables: Vec<(String, String)>,
    pub folder: String,
    /// Not a step: every program of the job ends.
    #[serde(default)]
    pub end: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Answer {
    code: u8,
    #[serde(default)]
    why: String,
}

// ---------------------------------------------------------------------------------------------------------------
// the kernel

type Done<T = ()> = Result<T, String>;

fn checked(what: &str, answer: libc::c_long) -> Done<libc::c_long> {
    if answer < 0 { Err(format!("{what}: {}", io::Error::last_os_error())) } else { Ok(answer) }
}

fn words(text: impl AsRef<[u8]>) -> Done<CString> {
    CString::new(text.as_ref()).map_err(|_| "a path has a zero byte".to_string())
}

const NO_LINKS: u64 = 0x04 | 0x02; // RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS
const BENEATH: u64 = 0x08;

#[repr(C)]
struct How2 {
    flags: u64,
    mode: u64,
    resolve: u64,
}

/// A handle on `path` below `folder` that says where it is and reads nothing.
fn handle(folder: RawFd, path: &Path, resolve: u64) -> Done<OwnedFd> {
    let name = words(path.as_os_str().as_bytes())?;
    let how = How2 { flags: (libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64, mode: 0, resolve };
    // SAFETY: the name and the struct live until the call returns, and the size is that of the struct.
    let fd = checked(&path.display().to_string(), unsafe { libc::syscall(libc::SYS_openat2, folder, name.as_ptr(), &raw const how, size_of::<How2>()) })?;
    // SAFETY: the kernel has just made this handle, and nobody else has it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

fn about(fd: &OwnedFd) -> Done<libc::stat> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: the call writes one stat into the buffer.
    checked("fstat", libc::c_long::from(unsafe { libc::fstat(fd.as_raw_fd(), stat.as_mut_ptr()) }))?;
    // SAFETY: the call succeeded, so the struct is written.
    Ok(unsafe { stat.assume_init() })
}

fn is_folder(fd: &OwnedFd) -> Done<bool> {
    Ok(about(fd)?.st_mode & libc::S_IFMT == libc::S_IFDIR)
}

/// The path by which the kernel finds the thing behind a handle, wherever that is now.
fn by_handle(fd: &OwnedFd) -> String {
    format!("/proc/self/fd/{}", fd.as_raw_fd())
}

const NOT_WRITTEN: u64 = libc::MS_RDONLY;
const QUIET: u64 = libc::MS_NOSUID | libc::MS_NODEV;

fn mount(source: &str, target: &str, kind: &str, flags: u64, options: &str) -> Done {
    let (from, to, name, data) = (words(source)?, words(target)?, words(kind)?, words(options)?);
    // SAFETY: the four texts live until the call returns.
    checked(&format!("mount of {kind}"), libc::c_long::from(unsafe { libc::mount(from.as_ptr(), to.as_ptr(), name.as_ptr(), flags, data.as_ptr().cast()) })).map(drop)
}

#[repr(C)]
struct Attributes {
    set: u64,
    clear: u64,
    propagation: u64,
    userns: u64,
}

const RDONLY: u64 = 1;
const NOSUID: u64 = 2;
const NODEV: u64 = 4;
const NOEXEC: u64 = 8;

/// Mounts what is behind `source` on `target`, both by their handles, with its attributes from the first moment on.
fn bind(source: &OwnedFd, target: &OwnedFd, attributes: u64) -> Done {
    let empty = c"";
    let flags = libc::c_long::from(libc::AT_EMPTY_PATH) | 1 | libc::c_long::from(libc::O_CLOEXEC); // OPEN_TREE_CLONE
    // SAFETY: an empty name with AT_EMPTY_PATH is the handle itself.
    let tree = checked("open_tree", unsafe { libc::syscall(libc::SYS_open_tree, source.as_raw_fd(), empty.as_ptr(), flags) })?;
    // SAFETY: the kernel has just made this handle.
    let tree = unsafe { OwnedFd::from_raw_fd(tree as RawFd) };
    let wanted = Attributes { set: attributes, clear: 0, propagation: 0, userns: 0 };
    // SAFETY: the struct lives until the call returns, and the size is its own.
    checked("mount_setattr", unsafe { libc::syscall(libc::SYS_mount_setattr, tree.as_raw_fd(), empty.as_ptr(), libc::AT_EMPTY_PATH, &raw const wanted, size_of::<Attributes>()) })?;
    // SAFETY: both names are empty: the handles are the two ends (MOVE_MOUNT_F_EMPTY_PATH | MOVE_MOUNT_T_EMPTY_PATH).
    checked("move_mount", unsafe { libc::syscall(libc::SYS_move_mount, tree.as_raw_fd(), empty.as_ptr(), target.as_raw_fd(), empty.as_ptr(), 0x44u64) }).map(drop)
}

/// What stands at `to` inside of the new root, made when it is not there. No part of the way may be a link.
fn place(root: &OwnedFd, to: &str, folder: bool) -> Done<OwnedFd> {
    let parts: Vec<&str> = to.split('/').filter(|part| !part.is_empty()).collect();
    if parts.is_empty() || parts.iter().any(|part| matches!(*part, "." | "..")) {
        return Err(format!("{to:?} is no place in a box"));
    }
    let mut at = root.try_clone().map_err(|e| e.to_string())?;
    for (number, part) in parts.iter().enumerate() {
        let name = words(part)?;
        // what is there already stays; when it could not be made, opening it says so
        if folder || number + 1 < parts.len() {
            // SAFETY: the name lives until the call returns.
            unsafe { libc::mkdirat(at.as_raw_fd(), name.as_ptr(), 0o755) };
        } else {
            // SAFETY: the same; an empty file that is there already stays.
            let fd = unsafe { libc::openat(at.as_raw_fd(), name.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644) };
            // SAFETY: a handle that the kernel has just made is closed once.
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
        }
        at = handle(at.as_raw_fd(), Path::new(part), NO_LINKS | BENEATH).map_err(|why| format!("{to} in the box: {why}"))?;
    }
    if is_folder(&at)? != folder {
        return Err(format!("{to} in the box is of another kind than what belongs there"));
    }
    Ok(at)
}

fn overlay(target: &str, lower: &[PathBuf], upper: &Path) -> Done {
    let plain = |path: &Path| path.to_str().filter(|text| text.starts_with('/') && !text.contains([':', ',', '\\', '"'])).map(str::to_string).ok_or_else(|| format!("{}: such a path cannot be in a box", path.display()));
    let below = lower.iter().map(|path| plain(path)).collect::<Result<Vec<_>, _>>()?.join(":");
    let options = format!("lowerdir={below},upperdir={},workdir={},userxattr", plain(&upper.join("up"))?, plain(&upper.join("work"))?);
    mount("overlay", target, "overlay", QUIET, &options).map_err(|why| format!("the layers of the files: {why}"))
}

// ---------------------------------------------------------------------------------------------------------------
// the walls

/// `azci __box FILE`
pub fn enter(args: &[String]) -> Result<u8, String> {
    let file = args.first().ok_or("the plan of the box is missing")?;
    let plan: Plan = serde_json::from_str(&crate::fsio::read_text_capped(Path::new(file), 1 << 20)?).map_err(|e| format!("{file}: {e}"))?;
    let bound = limits(&plan)?;
    let listener = listener(&plan.socket)?;
    // what whoever started this left open is not for the box
    close_from(LISTENER + 1)?;
    alone(&plan.root)?;
    // SAFETY: this process has one thread: `command` comes here before azci starts another.
    let child = checked("fork", libc::c_long::from(unsafe { libc::fork() }))? as libc::pid_t;
    if child != 0 {
        drop(listener);
        return Ok(guard(child));
    }
    // it ends with the process that waits for it
    // SAFETY: plain numbers.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        libc::setsid();
    }
    inside(&plan, bound).map(|never| match never {})
}

/// Waits for the first process of the box and ends as it ended.
fn guard(child: libc::pid_t) -> u8 {
    let mut status = 0;
    // SAFETY: plain numbers and one int that the call writes. The handles of the box are the box's: this process holds none of them open.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0);
        libc::close(0);
        libc::close(1);
        libc::close(LISTENER);
        while libc::waitpid(child, &raw mut status, 0) < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
    }
    std::process::ExitStatus::from_raw(status).code().and_then(|code| u8::try_from(code).ok()).unwrap_or(137)
}

/// Step 2. Whether the box is held to its processors by their names, because its cgroup has no limit of them.
fn limits(plan: &Plan) -> Done<bool> {
    let limit = |kind, most: u64| {
        let mut now = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: the calls read and write the one struct.
        unsafe {
            libc::getrlimit(kind, &raw mut now);
            let most = (most as libc::rlim_t).min(now.rlim_max);
            let wanted = libc::rlimit { rlim_cur: most, rlim_max: most };
            libc::setrlimit(kind, &raw const wanted)
        }
    };
    if limit(libc::RLIMIT_NOFILE, plan.open) != 0 || limit(libc::RLIMIT_CORE, 0) != 0 {
        return Err(format!("the limits of the first process: {}", io::Error::last_os_error()));
    }
    fs::write("/proc/self/oom_score_adj", "1000").map_err(|e| format!("the order when the memory runs out: {e}"))?;
    let own = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let own = own.lines().find_map(|line| line.strip_prefix("0::")).ok_or("this machine has no cgroups of version 2")?;
    let folder = Path::new("/sys/fs/cgroup").join(own.trim_start_matches('/'));
    if !own.ends_with(".scope") {
        return Err(format!("the box is in no scope of its own: {own}"));
    }
    if fs::read_to_string(folder.join("cpu.max")).is_ok_and(|text| !text.starts_with("max")) {
        return Ok(false);
    }
    // SAFETY: a set of bits that is written and read by the calls of its own library.
    unsafe {
        let (mut there, mut own): (libc::cpu_set_t, libc::cpu_set_t) = (std::mem::zeroed(), std::mem::zeroed());
        checked("the processors", libc::c_long::from(libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &raw mut there)))?;
        let all: Vec<usize> = (0..libc::CPU_SETSIZE as usize).filter(|cpu| libc::CPU_ISSET(*cpu, &there)).collect();
        // two boxes side by side begin at different ones
        let begin = std::process::id() as usize % all.len().max(1);
        all.iter().cycle().skip(begin).take((plan.cpus as usize).min(all.len())).for_each(|cpu| libc::CPU_SET(*cpu, &mut own));
        checked("the processors", libc::c_long::from(libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &raw const own)))?;
    }
    Ok(true)
}

fn listener(socket: &Path) -> Done<UnixListener> {
    let _ = fs::remove_file(socket);
    let listener = UnixListener::bind(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    // SAFETY: the number is free or gets closed by the call, and the copy stays open over the start of the next program.
    checked("dup2", libc::c_long::from(unsafe { libc::dup2(listener.as_raw_fd(), LISTENER) }))?;
    if listener.as_raw_fd() == LISTENER {
        // SAFETY: a flag of a handle of this process.
        unsafe { libc::fcntl(LISTENER, libc::F_SETFD, 0) };
    }
    Ok(listener)
}

fn close_from(first: RawFd) -> Done {
    // SAFETY: no handle above the four is used after this.
    checked("close_range", unsafe { libc::syscall(libc::SYS_close_range, first as libc::c_uint, libc::c_uint::MAX, 0) }).map(drop)
}

/// Steps 3 and 4.
fn alone(root: &Path) -> Done {
    // SAFETY: plain numbers.
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    // SAFETY: this process has one thread.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } != 0 {
        return Err(format!("this machine lets azci make no box: {}", io::Error::last_os_error()));
    }
    for (name, text) in [("setgroups", "deny".to_string()), ("uid_map", format!("0 {uid} 1\n")), ("gid_map", format!("0 {gid} 1\n"))] {
        fs::write(format!("/proc/self/{name}"), text).map_err(|e| format!("this machine lets azci make no box: {name}: {e}"))?;
    }
    let all = libc::CLONE_NEWNS | libc::CLONE_NEWPID | libc::CLONE_NEWNET | libc::CLONE_NEWIPC | libc::CLONE_NEWUTS | libc::CLONE_NEWCGROUP;
    // SAFETY: the same.
    checked("the namespaces of the box", libc::c_long::from(unsafe { libc::unshare(all) }))?;
    fs::metadata(root).map(drop).map_err(|e| format!("{}: {e}", root.display()))
}

enum Never {}

/// Steps 5 to 12, in the first process of the box.
fn inside(plan: &Plan, bound: bool) -> Done<Never> {
    let none: *const libc::c_char = std::ptr::null();
    // SAFETY: only the root and the flags count for this kind of mount.
    checked("the mounts of the box", libc::c_long::from(unsafe { libc::mount(none, c"/".as_ptr(), none, libc::MS_REC | libc::MS_PRIVATE, none.cast()) }))?;
    // the devices, by their handles and their numbers, before anything lies over /dev
    let mut devices = Vec::new();
    for (name, major, minor) in [("null", 1, 3), ("zero", 1, 5), ("full", 1, 7), ("random", 1, 8), ("urandom", 1, 9), ("tty", 5, 0)] {
        let device = handle(libc::AT_FDCWD, &Path::new("/dev").join(name), NO_LINKS)?;
        let is = about(&device)?;
        if is.st_mode & libc::S_IFMT != libc::S_IFCHR || (libc::major(is.st_rdev), libc::minor(is.st_rdev)) != (major, minor) {
            return Err(format!("/dev/{name} of this machine is not what it is called"));
        }
        devices.push((name, device));
    }
    // step 6
    let mut mounts: Vec<(&Mount, Option<OwnedFd>)> = Vec::new();
    for one in &plan.mounts {
        let source = if one.how == How::Over { None } else {
            let base = handle(libc::AT_FDCWD, &one.from, NO_LINKS)?;
            Some(if one.below.as_os_str().is_empty() { base } else { handle(base.as_raw_fd(), &one.below, NO_LINKS | BENEATH)? })
        };
        mounts.push((one, source));
    }
    mounts.sort_by_key(|(one, _)| one.to.split('/').filter(|part| !part.is_empty()).count());
    overlay(plan.root.to_str().ok_or("the folder of the box is not UTF-8")?, &plan.layers, &plan.upper)?;
    let root = handle(libc::AT_FDCWD, &plan.root, NO_LINKS)?;
    own_files(&root, &devices, plan.shm_mb)?;
    for (one, source) in &mounts {
        match source {
            Some(source) => {
                let target = place(&root, &one.to, is_folder(source)?)?;
                bind(source, &target, NOSUID | NODEV | if one.how == How::Read { RDONLY } else { 0 }).map_err(|why| format!("{}: {why}", one.to))?;
            }
            None => overlay(&by_handle(&place(&root, &one.to, true)?), std::slice::from_ref(&one.from), &one.upper)?,
        }
    }
    drop((mounts, devices));
    // step 8
    // SAFETY: the handle is the mounted root; both names are the folder that the process stands in.
    unsafe {
        checked("the root of the box", libc::c_long::from(libc::fchdir(root.as_raw_fd())))?;
        checked("pivot_root", libc::syscall(libc::SYS_pivot_root, c".".as_ptr(), c".".as_ptr()))?;
        checked("the root of the machine", libc::c_long::from(libc::umount2(c".".as_ptr(), libc::MNT_DETACH)))?;
        checked("the root of the box", libc::c_long::from(libc::chdir(c"/".as_ptr())))?;
    }
    drop(root);
    close_from(LISTENER + 1)?;
    if std::env::current_dir().ok().as_deref() != Some(Path::new("/")) || Path::new("/").join(plan.root.strip_prefix("/").unwrap_or(&plan.root)).exists() {
        return Err("the root of the machine is still there".to_string());
    }
    names_and_network()?;
    no_rights()?;
    own_filter::install(bound).map_err(|e| format!("the filter of system calls: {e}"))?;
    // step 12
    let first: Vec<CString> = plan.first.iter().map(words).collect::<Result<_, _>>()?;
    let mut pointers: Vec<*const libc::c_char> = first.iter().map(|word| word.as_ptr()).collect();
    pointers.push(std::ptr::null());
    let environment = [c"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".as_ptr(), std::ptr::null()];
    // SAFETY: both lists end with a null and live until the program is another one.
    unsafe { libc::execve(*pointers.first().ok_or("the box has no first program")?, pointers.as_ptr(), environment.as_ptr()) };
    Err(format!("the first program of the box: {}", io::Error::last_os_error()))
}

/// Step 7: /proc, /sys, /dev and /tmp of the box.
fn own_files(root: &OwnedFd, devices: &[(&str, OwnedFd)], shm_mb: u64) -> Done {
    let on = |to: &str, kind: &str, flags: u64, options: &str| -> Done {
        let target = place(root, to, true)?;
        mount(kind, &by_handle(&target), kind, flags, options).map_err(|why| format!("{to}: {why}"))
    };
    on("/proc", "proc", QUIET | libc::MS_NOEXEC, "")?;
    on("/sys", "sysfs", QUIET | libc::MS_NOEXEC | NOT_WRITTEN, "")?;
    on("/sys/fs/cgroup", "cgroup2", QUIET | libc::MS_NOEXEC | NOT_WRITTEN, "")?;
    on("/dev", "tmpfs", libc::MS_NOSUID | libc::MS_NOEXEC, "mode=755,size=1m,nr_inodes=1k")?;
    for (name, device) in devices {
        bind(device, &place(root, &format!("/dev/{name}"), false)?, NOSUID | NOEXEC)?;
    }
    on("/dev/pts", "devpts", libc::MS_NOSUID | libc::MS_NOEXEC, "newinstance,ptmxmode=0666,mode=0620")?;
    on("/dev/shm", "tmpfs", QUIET, &format!("mode=1777,size={shm_mb}m,nr_inodes=100k"))?;
    let dev = place(root, "/dev", true)?;
    for (name, to) in [(c"ptmx", c"pts/ptmx"), (c"fd", c"/proc/self/fd"), (c"stdin", c"/proc/self/fd/0"), (c"stdout", c"/proc/self/fd/1"), (c"stderr", c"/proc/self/fd/2")] {
        // SAFETY: two texts that the program holds.
        checked("/dev", libc::c_long::from(unsafe { libc::symlinkat(to.as_ptr(), dev.as_raw_fd(), name.as_ptr()) }))?;
    }
    // what a program could change of the machine is read-only
    for name in ["sys", "sysrq-trigger", "bus", "fs", "irq", "acpi", "scsi"] {
        if let Some(there) = below_proc(root, name)? {
            bind(&there, &there, RDONLY | NOSUID | NODEV | NOEXEC)?;
        }
    }
    // what tells of the memory and the keys of the machine reads as nothing: the covered device cannot be opened (`NODEV`)
    let null = &devices.iter().find(|(name, _)| *name == "null").ok_or("no /dev/null")?.1;
    for name in ["kcore", "keys", "timer_list", "latency_stats", "sched_debug", "kmsg", "kallsyms", "key-users"] {
        if let Some(there) = below_proc(root, name)? {
            bind(null, &there, RDONLY | NOSUID | NODEV | NOEXEC)?;
        }
    }
    let firmware = place(root, "/sys", true)?;
    if let Ok(there) = handle(firmware.as_raw_fd(), Path::new("firmware"), NO_LINKS | BENEATH) {
        mount("tmpfs", &by_handle(&there), "tmpfs", QUIET | libc::MS_NOEXEC | NOT_WRITTEN, "size=4k,nr_inodes=1")?;
    }
    Ok(())
}

/// A file of the /proc of the box, when the kernel has it. It is looked at that it is one of /proc.
fn below_proc(root: &OwnedFd, name: &str) -> Done<Option<OwnedFd>> {
    let proc = place(root, "/proc", true)?;
    let Ok(there) = handle(proc.as_raw_fd(), Path::new(name), NO_LINKS | BENEATH) else { return Ok(None) };
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: the call writes one struct, which is read when it says that it did.
    let kind = unsafe {
        checked("fstatfs", libc::c_long::from(libc::fstatfs(there.as_raw_fd(), stat.as_mut_ptr())))?;
        stat.assume_init().f_type
    };
    if i64::from(kind) == 0x9FA0 { Ok(Some(there)) } else { Err(format!("/proc/{name} of the box is not one of /proc")) }
}

/// Step 9.
fn names_and_network() -> Done {
    let name = b"runner";
    // SAFETY: the text and its length belong together.
    checked("the name of the box", libc::c_long::from(unsafe { libc::sethostname(name.as_ptr().cast(), name.len() as _) }))?;
    // SAFETY: `ifreq` is plain data; the kernel reads its name and flags.
    unsafe {
        let socket = checked("the loopback", libc::c_long::from(libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0)))? as RawFd;
        let mut asked: libc::ifreq = std::mem::zeroed();
        asked.ifr_name[0] = b'l' as libc::c_char;
        asked.ifr_name[1] = b'o' as libc::c_char;
        asked.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
        let done = libc::ioctl(socket, libc::SIOCSIFFLAGS as _, &raw const asked);
        let why = io::Error::last_os_error();
        libc::close(socket);
        if done < 0 { Err(format!("the loopback: {why}")) } else { Ok(()) }
    }
}

/// Step 10. Root of the box keeps none of the 41 rights: it is the owner of all its files anyway.
fn no_rights() -> Done {
    // SAFETY: plain numbers; the two structs of `capset` have the layout of version 3 and live until it returns.
    unsafe {
        checked("no new rights", libc::c_long::from(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)))?;
        for right in 0..64 {
            if libc::prctl(libc::PR_CAPBSET_DROP, right, 0, 0, 0) != 0 {
                let why = io::Error::last_os_error();
                if why.raw_os_error() == Some(libc::EINVAL) && right > 30 {
                    break;
                }
                return Err(format!("the right {right}: {why}"));
            }
        }
        libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0);
        let (head, sets) = ([0x2008_0522u32, 0], [0u32; 6]);
        checked("the rights of the box", libc::syscall(libc::SYS_capset, head.as_ptr(), sets.as_ptr())).map(drop)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the steps, inside

/// The steps that run, by the number of their process.
type Running = Arc<Mutex<HashMap<libc::pid_t, std::sync::mpsc::Sender<i32>>>>;

/// Takes steps from the socket that [`enter`] opened, until the box ends. Called by the first process, which is the parent of all that lose theirs.
pub fn serve() -> Result<(), String> {
    // SAFETY: a flag of this process; no program of the job looks into it or takes one of its handles.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    // SAFETY: `enter` has left the socket at this number, and nobody else in this process has it.
    let listener = unsafe { UnixListener::from_raw_fd(LISTENER) };
    // SAFETY: a flag of that handle: no program of a step gets it.
    unsafe { libc::fcntl(LISTENER, libc::F_SETFD, libc::FD_CLOEXEC) };
    let under = landlock().map(Arc::new);
    let running = Running::default();
    let own = running.clone();
    std::thread::spawn(move || reap(&own));
    std::thread::spawn(move || {
        for asked in listener.incoming().flatten() {
            let (running, under) = (running.clone(), under.clone());
            std::thread::spawn(move || {
                let answer = serve_one(&asked, &running, under.as_deref()).unwrap_or_else(|why| Answer { code: NOT_STARTED, why });
                let _ = (&asked).write_all(serde_json::to_string(&answer).unwrap_or_default().as_bytes());
            });
        }
    });
    Ok(())
}

/// Collects every process that ends. The lock is held while a step starts, so nobody collects one that std still asks for.
fn reap(running: &Running) {
    loop {
        // SAFETY: the call writes one struct that nobody reads; the process stays there to be collected below.
        let there = unsafe {
            let mut about = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
            libc::waitid(libc::P_ALL, 0, about.as_mut_ptr(), libc::WEXITED | libc::WNOWAIT)
        };
        if there != 0 {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let mut steps = running.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let mut status = 0;
            // SAFETY: the call writes one int.
            let process = unsafe { libc::waitpid(-1, &raw mut status, libc::WNOHANG) };
            if process <= 0 {
                break;
            }
            if let Some(step) = steps.remove(&process) {
                let _ = step.send(status);
            }
        }
    }
}

fn serve_one(asked: &UnixStream, running: &Running, under: Option<&OwnedFd>) -> Done<Answer> {
    let (text, handles) = received(asked)?;
    let request: Request = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    if request.end {
        // -1 is every process of the box but this one
        for _ in 0..50 {
            // SAFETY: plain numbers.
            if unsafe { libc::kill(-1, libc::SIGKILL) } != 0 {
                return Ok(Answer::default());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        return Err("the programs of the step do not end".to_string());
    }
    let [out, errors]: [OwnedFd; 2] = handles.try_into().map_err(|_| "the pipes of the step are missing")?;
    let mut command = Command::new(request.words.first().ok_or("the step has no words")?);
    command.args(&request.words[1..]).env_clear().envs(request.variables).current_dir(&request.folder);
    command.stdin(std::process::Stdio::null()).stdout(out).stderr(errors);
    let rules = under.map(AsRawFd::as_raw_fd);
    // SAFETY: between the fork and the start of the program only these system calls are made.
    unsafe {
        command.pre_exec(move || {
            libc::setsid();
            match rules {
                Some(rules) if libc::syscall(libc::SYS_landlock_restrict_self, rules, 0) != 0 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        });
    }
    let (tell, told) = std::sync::mpsc::channel();
    let started = {
        let mut steps = running.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let started = command.spawn();
        if let Ok(child) = &started {
            steps.insert(child.id() as libc::pid_t, tell);
        }
        started
    };
    // the pipes go with it: nobody here holds an end of them
    drop(command);
    if let Err(e) = started {
        return Ok(Answer { code: 127, why: format!("{}: {e}", request.words[0]) });
    }
    let status = std::process::ExitStatus::from_raw(told.recv().map_err(|_| "the step is lost")?);
    let code = status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    Ok(Answer { code: u8::try_from(code & 0xFF).unwrap_or(u8::MAX), why: String::new() })
}

/// The rules of Landlock for every step, where the kernel has them without breaking a move of a file into another folder (version 2): no devices are made. What
/// counts more: a program under them cannot look into one that is not, which the first process is.
fn landlock() -> Option<OwnedFd> {
    const REFER: u64 = 1 << 13;
    const DEVICES: u64 = 1 << 6 | 1 << 11; // MAKE_CHAR, MAKE_BLOCK
    #[repr(C, packed)]
    struct Below {
        allowed: u64,
        folder: i32,
    }
    // SAFETY: no struct and the flag that asks for the version.
    let version = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u64>(), 0usize, 1u32) };
    if version < 2 {
        return None;
    }
    let handled = REFER | DEVICES;
    let root = handle(libc::AT_FDCWD, Path::new("/"), NO_LINKS).ok()?;
    let rule = Below { allowed: REFER, folder: root.as_raw_fd() };
    // SAFETY: the structs live until the calls return, and each size is that of its struct.
    unsafe {
        let rules = libc::syscall(libc::SYS_landlock_create_ruleset, &raw const handled, size_of::<u64>(), 0u32);
        if rules < 0 {
            return None;
        }
        let rules = OwnedFd::from_raw_fd(rules as RawFd);
        (libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1, &raw const rule, 0u32) == 0).then_some(rules)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the socket between the two sides

const MOST_REQUEST: usize = 8 << 20;

/// A request: its length, its text, and with the first byte the two pipes.
fn send(to: &UnixStream, text: &[u8], handles: &[RawFd]) -> Done {
    let length = u32::try_from(text.len()).map_err(|_| "the step is too long")?.to_le_bytes();
    let mut part = libc::iovec { iov_base: length.as_ptr().cast_mut().cast(), iov_len: length.len() };
    let mut space = [0u64; 8];
    // SAFETY: the message points to the length and to the space for two handles, which both live until the call returns; the macros of the library say
    // where in the space the handles go.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut part;
        message.msg_iovlen = 1;
        if !handles.is_empty() {
            let size = size_of_val(handles) as u32;
            message.msg_control = space.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(size) as _;
            let head = libc::CMSG_FIRSTHDR(&raw const message);
            (*head).cmsg_level = libc::SOL_SOCKET;
            (*head).cmsg_type = libc::SCM_RIGHTS;
            (*head).cmsg_len = libc::CMSG_LEN(size) as _;
            std::ptr::copy_nonoverlapping(handles.as_ptr(), libc::CMSG_DATA(head).cast(), handles.len());
        }
        if checked("the socket of the box", libc::sendmsg(to.as_raw_fd(), &raw const message, libc::MSG_NOSIGNAL) as libc::c_long)? != 4 {
            return Err("the socket of the box took a part".to_string());
        }
    }
    let mut to = to;
    to.write_all(text).map_err(|e| format!("the socket of the box: {e}"))
}

fn received(from: &UnixStream) -> Done<(Vec<u8>, Vec<OwnedFd>)> {
    let mut length = [0u8; 4];
    let mut part = libc::iovec { iov_base: length.as_mut_ptr().cast(), iov_len: length.len() };
    let mut space = [0u64; 8];
    let mut handles = Vec::new();
    // SAFETY: as in `send`; the kernel says how much of the space it has filled, and each handle it gives is owned once.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut part;
        message.msg_iovlen = 1;
        message.msg_control = space.as_mut_ptr().cast();
        message.msg_controllen = size_of_val(&space) as _;
        let read = checked("the socket of the box", libc::recvmsg(from.as_raw_fd(), &raw mut message, libc::MSG_CMSG_CLOEXEC | libc::MSG_WAITALL) as libc::c_long)?;
        let head = libc::CMSG_FIRSTHDR(&raw const message);
        if !head.is_null() && (*head).cmsg_type == libc::SCM_RIGHTS {
            let count = ((*head).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
            for number in 0..count {
                handles.push(OwnedFd::from_raw_fd(std::ptr::read_unaligned(libc::CMSG_DATA(head).cast::<RawFd>().add(number))));
            }
        }
        if read != 4 {
            return Err("the request is cut".to_string());
        }
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MOST_REQUEST {
        return Err("the request is too long".to_string());
    }
    let mut text = vec![0; length];
    let mut from = from;
    from.read_exact(&mut text).map_err(|e| e.to_string())?;
    Ok((text, handles))
}

// ---------------------------------------------------------------------------------------------------------------
// the steps, outside

fn pipe() -> Done<[OwnedFd; 2]> {
    let mut ends = [0; 2];
    // SAFETY: the call writes two handles, which are owned once.
    unsafe {
        checked("a pipe", libc::c_long::from(libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC)))?;
        Ok(ends.map(|end| OwnedFd::from_raw_fd(end)))
    }
}

/// `azci __box-step SOCKET FILE`: asks the box for the step that is written in the file, passes on what it prints, and ends as it ends.
pub fn step(args: &[String]) -> Result<u8, String> {
    let [socket, file] = args else { return Err(format!("{STEP} SOCKET FILE")) };
    let text = crate::fsio::read_text_capped(Path::new(file), MOST_REQUEST as u64)?;
    let _ = fs::remove_file(file);
    Ok(ask(Path::new(socket), text.as_bytes()).unwrap_or_else(|why| {
        eprintln!("AzCI: the step did not start: {why}");
        NOT_STARTED
    }))
}

fn ask(socket: &Path, text: &[u8]) -> Done<u8> {
    let box_ = UnixStream::connect(socket).map_err(|e| format!("the box does not answer: {e}"))?;
    let ([out, to_out], [errors, to_errors]) = (pipe()?, pipe()?);
    send(&box_, text, &[to_out.as_raw_fd(), to_errors.as_raw_fd()])?;
    drop((to_out, to_errors));
    let mut said = Vec::new();
    let mut open = [Some(box_.as_raw_fd()), Some(out.as_raw_fd()), Some(errors.as_raw_fd())];
    let mut buffer = vec![0u8; 64 << 10];
    while open[0].is_some() {
        let mut asked: Vec<libc::pollfd> = open.iter().map(|fd| libc::pollfd { fd: fd.unwrap_or(-1), events: libc::POLLIN, revents: 0 }).collect();
        // SAFETY: the list and its length belong together.
        if unsafe { libc::poll(asked.as_mut_ptr(), asked.len() as _, -1) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted { continue } else { return Err("poll".to_string()) }
        }
        // what was printed goes before the answer
        for at in [1, 2, 0] {
            if asked[at].revents != 0 {
                let read = read_from(asked[at].fd, &mut buffer);
                match (read, at) {
                    (0, _) => open[at] = None,
                    (count, 0) => said.extend_from_slice(&buffer[..count]),
                    (count, _) => print(at, &buffer[..count]),
                }
            }
        }
    }
    // the step has ended. What it left running can hold the pipes: what is in them now is still told
    for (at, end) in [(1, &out), (2, &errors)] {
        // SAFETY: a flag of a handle of this process.
        unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        loop {
            match read_from(end.as_raw_fd(), &mut buffer) {
                0 => break,
                count => print(at, &buffer[..count]),
            }
        }
    }
    let answer: Answer = serde_json::from_slice(&said).map_err(|_| "the box ended before the step did".to_string())?;
    if !answer.why.is_empty() {
        eprintln!("AzCI: {}", answer.why);
    }
    Ok(answer.code)
}

fn read_from(fd: RawFd, buffer: &mut [u8]) -> usize {
    // SAFETY: the kernel writes at most the length of the buffer.
    usize::try_from(unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) }).unwrap_or(0)
}

fn print(at: usize, bytes: &[u8]) {
    let _ = if at == 1 { io::stdout().write_all(bytes).and_then(|()| io::stdout().flush()) } else { io::stderr().write_all(bytes) };
}

/// Ends every program of the job in the box behind `socket`, and leaves the box.
pub fn end_all(socket: &Path) -> Result<(), String> {
    let asked = UnixStream::connect(socket).map_err(|e| e.to_string())?;
    asked.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(&Request { end: true, ..Request::default() }).map_err(|e| e.to_string())?;
    send(&asked, &text, &[])?;
    let mut said = Vec::new();
    (&asked).read_to_end(&mut said).map_err(|e| e.to_string())?;
    serde_json::from_slice::<Answer>(&said).map_err(|e| e.to_string()).and_then(|answer| if answer.why.is_empty() { Ok(()) } else { Err(answer.why) })
}

#[cfg(test)]
#[path = "own_jail_test.rs"]
mod tests;
