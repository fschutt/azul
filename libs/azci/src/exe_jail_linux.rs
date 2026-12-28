//! The walls of a program of another machine on Linux. They work for a user without root, also where the system forbids namespaces.
//!
//! - a scope of the systemd of this user, in the slice of all native jobs: memory, processors, the number of processes, and the time after which systemd
//!   ends it even when azci is gone. All that the program starts stands in it, and it ends in one go;
//! - Landlock: the program reads the system folders and writes its own ones. The home folder, the keys and the store of azci are closed;
//! - the two filters of `exe_filter.rs`: no network, no service of the user, no signal to a process outside;
//! - an environment of its own.
//!
//! What it does not have, unlike the box of a native job: a user of its own and a process list of its own. It sees the names and the command lines of the
//! other processes.

use std::{
    ffi::CString,
    fs,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, process::{CommandExt, ExitStatusExt}},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use serde::{Deserialize, Serialize};

use crate::{
    exe_box::{First, Most, Plan},
    exe_filter,
    fsio::io_error,
    landlock,
    own_box,
    own_end::Left,
    own_limits::{self, Limits},
};

pub const HOW: &str = "as this user, in the folder of the job, without a network and without your home folder";
/// The hidden verb of the first process of the scope, which becomes the program.
pub const FIRST: &str = "__exe-first";
/// What stands in the file `told` when the program is about to start.
const STARTS: &str = "starts\n";
/// The Landlock of the kernel that also holds back who cuts a file (Linux 6.2).
const LEAST: u32 = 3;
/// The one that keeps signals inside (Linux 6.12).
const SIGNALS: u32 = 6;

/// The program in its scope.
pub struct Raised {
    first: Child,
    job: PathBuf,
}

/// What the first process gets, in a file of the job folder.
#[derive(Debug, Serialize, Deserialize)]
struct Start {
    scope: String,
    program: PathBuf,
    words: Vec<String>,
    variables: Vec<(String, String)>,
    work: PathBuf,
    own: Vec<PathBuf>,
    told: PathBuf,
    open: u64,
    disk_mb: u64,
}

fn run_folder() -> PathBuf {
    let named = std::env::var_os("XDG_RUNTIME_DIR").filter(|text| !text.is_empty()).map(PathBuf::from);
    named.unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", crate::native_linux::current_uid())))
}

/// Whether this machine has all of the walls.
pub fn stands() -> Result<(), String> {
    if crate::native_linux::current_uid() == 0 {
        return Err("azci runs as root here, and a program of another machine never does".to_string());
    }
    match landlock::abi_version() {
        Some(version) if version >= LEAST => {}
        Some(_) | None => return Err("it needs Linux 6.2 or newer with Landlock".to_string()),
    }
    if !run_folder().join("systemd/private").exists() {
        return Err("the systemd of this user does not run (sudo loginctl enable-linger USER starts it with the machine)".to_string());
    }
    Ok(())
}

pub fn most() -> Result<Most, String> {
    let limits = Limits::here(Limits::small())?;
    Ok(Most { cpus: limits.cpus, memory: limits.memory, processes: limits.processes, open: limits.open, disk: limits.disk, files: limits.files, log: limits.log })
}

/// Starts the program behind its walls.
pub fn raise(plan: &Plan<'_>) -> Result<Raised, String> {
    stands()?;
    own_limits::slice()?;
    let scope = own_box::name_of(plan.job);
    let told = plan.job.join("told");
    let mut variables: Vec<(String, String)> = vec![("PATH".into(), "/usr/bin:/bin".into()), ("LANG".into(), "C.UTF-8".into())];
    variables.extend([("HOME", &plan.home), ("TMPDIR", &plan.tmp)].map(|(name, path)| (name.to_string(), path.display().to_string())));
    variables.extend(plan.variables.iter().cloned());
    let start = Start {
        scope: scope.clone(),
        program: plan.program.clone(),
        words: plan.words.to_vec(),
        variables,
        work: plan.work.clone(),
        own: vec![plan.work.clone(), plan.home.clone(), plan.tmp.clone()],
        told: told.clone(),
        open: plan.most.open,
        disk_mb: plan.most.disk,
    };
    let file = plan.job.join("start.json");
    crate::private::write(&file, serde_json::to_string(&start).map_err(|e| e.to_string())?).map_err(|e| io_error(&file, &e))?;
    let log = crate::private::append(&plan.log).map_err(|e| io_error(&plan.log, &e))?;
    let errors = log.try_clone().map_err(|e| io_error(&plan.log, &e))?;
    let mut command = Command::new("systemd-run");
    command.args(["--user", "--scope", "--quiet", "--collect"]).arg(format!("--slice={}", own_limits::SLICE)).arg(format!("--unit={scope}"));
    let most = plan.most;
    // systemd ends it a little after azci would have, for the case that azci is gone
    for limit in [
        format!("MemoryMax={}M", most.memory),
        "MemorySwapMax=0".to_string(),
        format!("TasksMax={}", most.processes),
        format!("CPUQuota={}%", most.cpus * 100),
        format!("RuntimeMaxSec={}", plan.seconds + 120),
        "TimeoutStopSec=5".to_string(),
    ] {
        command.arg(format!("--property={limit}"));
    }
    command
        .arg("--")
        .arg(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg(FIRST)
        .arg(&file)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_RUNTIME_DIR", run_folder())
        .current_dir(&plan.work)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors);
    let first = command.spawn().map_err(|e| format!("systemd-run: {e}"))?;
    Ok(Raised { first, job: plan.job.to_path_buf() })
}

/// Ends everything in the scope of the job in this folder.
pub fn end_of(job: &Path) -> Left {
    own_box::gone_from(&own_box::name_of(job))
}

/// Removes a folder of a job, also one whose folders the program closed.
pub fn remove(job: &Path, name: &str) -> Result<(), String> {
    crate::own_lane::remove_tree(&job.join(name))
}

impl Raised {
    pub fn look(&mut self) -> Result<First, String> {
        let Some(status) = self.first.try_wait().map_err(|e| format!("waiting for the program: {e}"))? else { return Ok(First::Runs) };
        // the program cannot write this file: one that says anything else stands for a program that never ran
        let told = match fs::read_to_string(self.job.join("told")) {
            Ok(told) => told,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(First::NotStarted(format!("its scope of systemd did not come up ({status})"))),
            Err(e) => return Ok(First::NotStarted(format!("what its first process said cannot be read: {e}"))),
        };
        if told != STARTS {
            return Ok(First::NotStarted(told.strip_prefix(STARTS).unwrap_or(&told).trim().to_string()));
        }
        Ok(match (status.code(), status.signal()) {
            (Some(code), _) => First::Code(code),
            (None, Some(signal)) => First::Signal(signal),
            (None, None) => First::NotStarted(format!("nobody knows how it ended ({status})")),
        })
    }

    pub fn end(mut self) -> Left {
        let left = end_of(&self.job);
        // systemd-run that hangs before its scope stands is in no scope
        // drop: one that ended already cannot be ended again
        let _ = self.first.kill();
        // drop: how it ended was read before, or does not matter for a program that azci ended
        let _ = self.first.wait();
        left
    }
}

/// `azci __exe-first FILE`: closes the walls around itself and becomes the program. It comes back only when that failed.
pub fn first(args: &[String]) -> Result<u8, String> {
    let file = args.first().ok_or("which program?")?;
    let start: Start = serde_json::from_str(&crate::fsio::read_text_capped(Path::new(file), 16 << 20)?).map_err(|e| format!("{file}: {e}"))?;
    let told = crate::private::create(&start.told).map_err(|e| io_error(&start.told, &e))?;
    let why = match enter(&start, &told) {
        Ok(never) => match never {},
        Err(why) => why,
    };
    // through the open file: the path is closed for this process by now
    std::io::Write::write_all(&mut &told, why.as_bytes()).map_err(|e| e.to_string())?;
    Ok(127)
}

fn enter(start: &Start, mut told: &fs::File) -> Result<std::convert::Infallible, String> {
    limits_hold(&start.scope)?;
    let system = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let disk = start.disk_mb << 20;
    for (which, most) in [(libc::RLIMIT_CORE, 0), (libc::RLIMIT_NOFILE, start.open), (libc::RLIMIT_FSIZE, disk)] {
        let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
        // SAFETY: the struct lives until the call returns.
        if unsafe { libc::setrlimit(which, &raw const limit) } != 0 {
            return Err(system("setrlimit"));
        }
    }
    // SAFETY: neither call takes memory. A session of its own: no terminal, and a group that only the program is in. The open files of azci close with the exec.
    unsafe {
        if libc::setsid() < 0 {
            return Err(system("setsid"));
        }
        if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC) != 0 {
            return Err(system("close_range"));
        }
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(system("no_new_privs"));
        }
    }
    let version = landlock::abi_version().filter(|version| *version >= LEAST).ok_or("the kernel has no Landlock that is new enough")?;
    fence(version, &start.own)?;
    let mut command = Command::new(&start.program);
    command.args(&start.words).env_clear().envs(start.variables.iter().map(|(name, value)| (name, value))).current_dir(&start.work);
    std::io::Write::write_all(&mut told, STARTS.as_bytes()).map_err(|e| format!("the job folder: {e}"))?;
    exe_filter::install(version >= SIGNALS).map_err(|e| format!("the filter of system calls: {e}"))?;
    Err(format!("{}: {}", start.program.file_name().unwrap_or_default().to_string_lossy(), command.exec()))
}

/// The process stands in the scope, and the kernel has its limits: a systemd that may not set one leaves it out without an error, so azci reads the limits back.
fn limits_hold(scope: &str) -> Result<(), String> {
    let text = fs::read_to_string("/proc/self/cgroup").map_err(|e| format!("/proc/self/cgroup: {e}"))?;
    let at = text.lines().find_map(|line| line.strip_prefix("0::/")).ok_or("the machine has no cgroup v2")?;
    if !at.ends_with(&format!("/{scope}.scope")) {
        return Err("the program would not stand in the scope of its job".to_string());
    }
    let folder = Path::new("/sys/fs/cgroup").join(at);
    for limit in ["memory.max", "pids.max"] {
        let value = fs::read_to_string(folder.join(limit)).map_err(|e| format!("{limit}: {e}"))?;
        if value.trim().parse::<u64>().is_err() {
            return Err(format!("the systemd of this user sets no {limit}"));
        }
    }
    Ok(())
}

#[repr(C)]
struct Ruleset {
    files: u64,
    ports: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    folder: i32,
}

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_FOLDER: u64 = 1 << 3;
/// `MAKE_CHAR` and `MAKE_BLOCK`: devices.
const DEVICES: u64 = 1 << 6 | 1 << 11;
const TRUNCATE: u64 = 1 << 14;
/// All rights of files up to `TRUNCATE`.
const ALL: u64 = (1 << 15) - 1;
/// No abstract socket and no signal to a process outside.
const SCOPED: u64 = 1 | 1 << 1;

/// The folders that every program reads. Secrets of the machine are closed to this user anyway, and those of the user are in none of them.
static READ: [&str; 11] = ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/etc", "/proc", "/sys/devices/system", "/sys/fs/cgroup", "/sys/kernel/mm/transparent_hugepage"];
static DEVICE: [&str; 5] = ["/dev/null", "/dev/zero", "/dev/full", "/dev/random", "/dev/urandom"];

/// Closes every file but those of the lists and the folders in `own`.
fn fence(version: u32, own: &[PathBuf]) -> Result<(), String> {
    let system = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let rules = Ruleset { files: ALL, ports: 0, scoped: if version >= SIGNALS { SCOPED } else { 0 } };
    // an older kernel knows a shorter struct
    let size = if version >= SIGNALS { 24usize } else { 8 };
    // SAFETY: the struct lives until the call returns, and `size` is within it.
    let made = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &raw const rules, size, 0u32) };
    let made = i32::try_from(made).ok().filter(|fd| *fd >= 0).ok_or_else(|| system("landlock_create_ruleset"))?;
    // SAFETY: the call returned a new descriptor, and this value alone owns it.
    let set = unsafe { OwnedFd::from_raw_fd(made) };
    for path in READ {
        // a folder that this machine does not have stays closed
        if Path::new(path).exists() {
            open_to(&set, Path::new(path), EXECUTE | READ_FILE | READ_FOLDER)?;
        }
    }
    for path in DEVICE {
        open_to(&set, Path::new(path), READ_FILE | WRITE_FILE | TRUNCATE)?;
    }
    for folder in own {
        open_to(&set, folder, ALL & !DEVICES)?;
    }
    // SAFETY: the call takes a descriptor and a number.
    if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, set.as_raw_fd(), 0u32) } != 0 {
        return Err(system("landlock_restrict_self"));
    }
    Ok(())
}

fn open_to(set: &OwnedFd, path: &Path, allowed: u64) -> Result<(), String> {
    let failed = || format!("{}: {}", path.display(), std::io::Error::last_os_error());
    let name = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: `name` ends with a zero byte and lives until the call returns.
    let fd = unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(failed());
    }
    // SAFETY: open returned a new descriptor, and this value alone owns it.
    let held = unsafe { OwnedFd::from_raw_fd(fd) };
    let rule = Beneath { allowed, folder: held.as_raw_fd() };
    // SAFETY: the struct is the one that the kernel names for this kind of rule, and lives until the call returns.
    if unsafe { libc::syscall(libc::SYS_landlock_add_rule, set.as_raw_fd(), 1, &raw const rule, 0u32) } != 0 {
        return Err(failed());
    }
    Ok(())
}
