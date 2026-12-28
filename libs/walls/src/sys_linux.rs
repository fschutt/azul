//! Linux: the calls of the system, and the order in which a new process shuts itself in.

use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, RwLock},
    time::Duration,
};

use azlin_syscalls::{
    attributes::Places,
    linux::{watch, Ear, Ready, Watching},
    ways::{self, Ways},
    Machine,
};

use crate::{
    landlock::{length, Missing, Plan, Rule, OF_A_FILE, READ},
    lock::{Fault, Field, Locks, NotStarted, Policy, Seen, Step, Which},
    lock_linux,
    may::{Heard, Limits, May, Memory, Net, OwnProcess, Parent, To, Words},
    offers::{Filter, Landlock, Offers},
    process::Process,
};

pub use std::process::Child;

/// `struct landlock_ruleset_attr`, `struct landlock_path_beneath_attr` and `struct landlock_net_port_attr`.
#[repr(C)]
struct Handled {
    files: u64,
    ports: u64,
    outside: u64,
}
#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: RawFd,
}
#[repr(C)]
struct Port {
    allowed: u64,
    port: u64,
}

const VERSION: u32 = 1;
const BELOW: u32 = 1;
const PORT: u32 = 2;
/// `SECCOMP_GET_ACTION_AVAIL`.
const HAS: libc::c_ulong = 2;

pub fn landlock() -> Landlock {
    // SAFETY: without a struct and with this flag the call only gives a number back.
    let version = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<Handled>(), 0usize, VERSION) };
    match u32::try_from(version) {
        Ok(version) => Landlock::Version(version),
        Err(_) => match last_error() {
            libc::ENOSYS => Landlock::NotBuilt,
            libc::EOPNOTSUPP => Landlock::SwitchedOff,
            other => Landlock::Closed(other),
        },
    }
}

pub fn filter() -> Filter {
    let watch = azlin_syscalls::TELL;
    // SAFETY: the call reads one number, which lives until it returns.
    let there = unsafe { libc::syscall(libc::SYS_seccomp, HAS, 0 as libc::c_ulong, &raw const watch) } == 0;
    if there && Machine::here().is_some() { Filter::There } else { Filter::NotThere }
}

fn last_error() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn new_handle(raw: libc::c_long) -> io::Result<OwnedFd> {
    let error = io::Error::last_os_error();
    match RawFd::try_from(raw) {
        // SAFETY: the callers give the answer of a call that makes a new handle, which nobody else has.
        Ok(raw @ 0..) => Ok(unsafe { OwnedFd::from_raw_fd(raw) }),
        Ok(_) | Err(_) => Err(error),
    }
}

/// Where a path leads, also when its last parts are not there yet.
fn real(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|there| {
            let real = there.canonicalize().ok()?;
            Some(path.strip_prefix(there).map_or(real.clone(), |rest| if rest.as_os_str().is_empty() { real } else { real.join(rest) }))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// What the program must never see, by where it really is.
struct Hidden(Vec<PathBuf>);

impl Hidden {
    fn of(may: &May) -> Result<Hidden, Fault> {
        match may.hidden.iter().find(|path| !path.is_absolute()) {
            Some(path) => Err(Fault::Path { path: path.clone(), error: io::ErrorKind::InvalidInput }),
            None => Ok(Hidden(may.hidden.iter().map(|path| real(path)).collect())),
        }
    }
}

/// Whether a file is one of `/proc`, wherever that is mounted.
fn is_of_processes(place: &File) -> io::Result<bool> {
    // SAFETY: the struct holds numbers only, all zero is a value of it, and it lives until the call returns.
    let mut disk: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    done(libc::c_long::from(unsafe { libc::fstatfs(place.as_raw_fd(), &raw mut disk) }))?;
    Ok(i64::from(disk.f_type) == i64::from(libc::PROC_SUPER_MAGIC))
}

/// Opens the place of a rule. It is judged by where it really leads, after it was opened: a link that somebody changes meanwhile changes nothing.
fn opened(path: &Path, hidden: &Hidden) -> Result<File, Fault> {
    let fault = |error: &io::Error| Fault::Path { path: path.to_path_buf(), error: error.kind() };
    if !path.is_absolute() {
        return Err(Fault::Path { path: path.to_path_buf(), error: io::ErrorKind::InvalidInput });
    }
    let name = CString::new(path.as_os_str().as_bytes()).map_err(|error| fault(&error.into()))?;
    // SAFETY: the name lives until the call returns.
    let place = new_handle(libc::c_long::from(unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) })).map(File::from).map_err(|error| fault(&error))?;
    let leads = fs::read_link(format!("/proc/self/fd/{}", place.as_raw_fd())).map_err(|error| fault(&error))?;
    if leads == Path::new("/") {
        return Err(Fault::OpensEverything(path.to_path_buf()));
    }
    if is_of_processes(&place).map_err(|error| fault(&error))? && !path.starts_with("/proc") {
        return Err(Fault::LeadsToProcesses(path.to_path_buf()));
    }
    match hidden.0.iter().find(|hidden| hidden.starts_with(&leads) || leads.starts_with(hidden)) {
        Some(hidden) => Err(Fault::OpensHidden { open: path.to_path_buf(), hidden: hidden.clone() }),
        None => Ok(place),
    }
}

/// Gives the list to the kernel.
fn made(plan: &Plan, version: u32, hidden: &Hidden) -> Result<OwnedFd, Fault> {
    let step = |error: io::Error| Fault::Step { step: Step::Landlock, error: error.raw_os_error().unwrap_or(0) };
    let handled = Handled { files: plan.files, ports: plan.ports, outside: plan.outside };
    // SAFETY: the call reads `length` bytes of `handled`, which is never more than it has, and its layout is the one of linux/landlock.h.
    let rules = new_handle(unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &raw const handled, length(version), 0u32) }).map_err(step)?;
    for rule in &plan.rules {
        let done = match rule {
            Rule::Below { path, rights, missing } => {
                let place = match (opened(path, hidden), missing) {
                    (Ok(place), _) => place,
                    (Err(Fault::Path { error: io::ErrorKind::NotFound, .. }), Missing::IsPassedOver) => continue,
                    (Err(fault), _) => return Err(fault),
                };
                let is_folder = place.metadata().map_err(|error| Fault::Path { path: path.clone(), error: error.kind() })?.is_dir();
                let allowed = if is_folder { *rights } else { rights & OF_A_FILE };
                if allowed == 0 {
                    continue;
                }
                let rule = Beneath { allowed, parent: place.as_raw_fd() };
                // SAFETY: the call reads one rule, which lives until it returns, as does the handle in it.
                unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), BELOW, &raw const rule, 0u32) }
            }
            Rule::Port { port, rights } => {
                let rule = Port { allowed: *rights, port: u64::from(*port) };
                // SAFETY: as above.
                unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), PORT, &raw const rule, 0u32) }
            }
        };
        if done != 0 {
            return Err(step(io::Error::last_os_error()));
        }
    }
    Ok(rules)
}

/// A program that runs behind its locks.
#[derive(Debug)]
pub struct Started {
    pub child: Child,
    /// How they stand. None of them is refused.
    pub locks: Locks,
    /// The process, for whoever has to end it later.
    pub process: Process,
    /// Answers the calls that the program has to ask for, as long as this value is there. Without it they are refused.
    watching: Option<Watching>,
}

impl Started {
    /// Takes the watch out, to keep it apart from the child. Drop it only when the program has ended.
    pub fn watching(&mut self) -> Option<Watching> {
        self.watching.take()
    }
}

/// The most bytes that the memory of a crashed program may have on the disk. 0 is for files alone: a machine that hands it to a program does so with 0
/// too, and with 1 it does neither.
const NO_CORE: u64 = 1;

/// How often a program that somebody still writes to is started again, and the time between. A program that was made a moment ago is in the hands of
/// every process that another thread has just begun, until that one has started its own program.
const BUSY: u32 = 40;
const BUSY_WAIT: Duration = Duration::from_millis(25);

/// How the locks for `may` stand on a machine that offers `offers`. It starts nothing.
pub fn locks(may: &May, offers: Offers) -> Locks {
    // SAFETY: a plain number.
    lock_linux::locks(may, offers, unsafe { libc::geteuid() })
}

/// Starts a program behind the locks of `may`. When this comes back with an error, no program runs.
///
/// # Errors
///
/// [`NotStarted`], with the lock that is the reason.
pub fn start(words: Words, may: &May, offers: Offers, policy: Policy) -> Result<Started, NotStarted> {
    let locks = locks(may, offers);
    locks.judged(policy)?;
    if may.limits.memory == Memory::HeldByTheCaller && words.group.is_none() {
        return Err(NotStarted::Refused(vec![(Which::Limits, Fault::NotForThisSystem(Field::Memory))]));
    }
    // no version is a fault of the locks above
    let Landlock::Version(version) = offers.landlock else { return Err(files(Fault::NoLandlock(offers.landlock))) };
    let hidden = Hidden::of(may).map_err(files)?;
    let rules = made(&Plan::of(&words.program, may, version), version, &hidden).map_err(files)?;
    if let Net::ByTheWatch { local: Some(folder), .. } = &may.net {
        // the watch connects to every socket in it
        opened(folder, &hidden).map_err(|fault| NotStarted::Refused(vec![(Which::Services, fault)]))?;
    }
    let places = may.files.write.iter().map(|path| opened(path, &hidden).map(OwnedFd::from)).collect::<Result<_, _>>().map(Places::of).map_err(files)?;
    if words.group.as_ref().is_some_and(|group| group.as_raw_fd() < 3) {
        // a stream of the program would stand in its place
        return Err(NotStarted::Refused(vec![(Which::Limits, Fault::Step { step: Step::Group, error: libc::EBADF })]));
    }
    let above = filters(std::process::id()).map_err(NotStarted::System)?;
    let ready = || azlin_syscalls::linux::ready(may.calls).map_err(NotStarted::System);
    let (calls, mut ear) = ready()?;
    let calls = Arc::new(RwLock::new(calls));
    let (mut said, say) = pipe().map_err(NotStarted::System)?;

    let Words { program, name, words, folder, stdin, stdout, stderr, handles, parent, umask, group, heard } = words;
    let mut command = Command::new(&program);
    command.args(words).env_clear().envs(may.variables.iter()).current_dir(folder).stdin(stdin).stdout(stdout).stderr(stderr);
    if let Some(name) = name {
        command.arg0(name);
    }
    let inside = Inside { group, handles, umask, rules, calls: Arc::clone(&calls), say, parent, me: std::process::id(), limits: may.limits, own_process: may.files.own_process };
    // SAFETY: `shut` calls the system and nothing else: it takes no lock and no memory.
    unsafe { command.pre_exec(move || inside.shut()) };
    let mut tries = 0;
    let spawned = loop {
        match command.spawn() {
            Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy && tries < BUSY => {
                tries += 1;
                // the process that failed has used up its filter: the next one gets its own
                let (fresh, its_ear) = ready()?;
                ear = its_ear;
                *calls.write().unwrap_or_else(std::sync::PoisonError::into_inner) = fresh;
                std::thread::sleep(BUSY_WAIT);
            }
            other => break other,
        }
    };
    // with it goes the last end of the pipe on this side, and what is read below has an end
    drop(command);
    let child = spawned.map_err(|error| {
        let mut byte = [0u8; 1];
        // the new process has ended: what it had to say is there
        match said.read(&mut byte).ok().filter(|read| *read == 1).and_then(|_| Step::of(byte[0])) {
            Some(step) => NotStarted::Refused(vec![(lock_of(step), Fault::Step { step, error: error.raw_os_error().unwrap_or(0) })]),
            None => NotStarted::Program(error),
        }
    })?;
    let checked = look(child.id(), above).and_then(|()| {
        let process = Process::of(child.id()).map_err(|error| (Which::Processes, Seen::Status(error.kind())))?;
        Ok((process, watched(ear, child.id(), may, places, heard)?))
    });
    match checked {
        Ok((process, watching)) => Ok(Started { child, locks, process, watching }),
        Err((which, seen)) => {
            end(child);
            Err(NotStarted::Refused(vec![(which, Fault::NotSeen(seen))]))
        }
    }
}

/// Begins to answer the calls of the program that it has to ask for. When nobody shall hear of them, the ear is closed here: a call that waits in an ear
/// that nobody reads would wait for ever.
fn watched(ear: Ear, child: u32, may: &May, places: Places, heard: Option<Heard>) -> Result<Option<Watching>, (Which, Seen)> {
    let failed = |error: io::Error| (Which::Calls, Seen::Status(error.kind()));
    let Net::ByTheWatch { to, local } = &may.net else {
        // the watch makes each `listen` and each `chmod`: without it the program gets an error for them
        let listens = matches!(&may.net, Net::Only { listen, .. } if !listen.is_empty());
        let heard = match heard {
            Some(heard) => heard,
            None if listens || !may.files.write.is_empty() => Box::new(|_| {}),
            None => return Ok(None),
        };
        // without one the calls are refused all the same, and nobody counts
        return ear.listener().map_err(failed)?.map(|listener| watch(listener, places, heard)).transpose().map_err(failed);
    };
    let listener = ear.listener().map_err(failed)?.ok_or((Which::Calls, Seen::Watch))?;
    let internet = match to {
        To::Nothing => ways::Internet::Closed,
        To::Only(door) => ways::Internet::Only(*door),
        To::Ports(ports) => ways::Internet::Ports(ports.clone()),
    };
    let ways = Ways { internet, local: local.clone() };
    ways::serve(listener, child, ways, places, heard.unwrap_or_else(|| Box::new(|_| {}))).map(Some).map_err(failed)
}

fn files(fault: Fault) -> NotStarted {
    NotStarted::Refused(vec![(Which::Files, fault)])
}

/// Ends it with what it has started. A program that made a session of its own by then is only reached by the control group.
fn end(mut child: Child) {
    if let Ok(group) = i32::try_from(child.id()) {
        // SAFETY: the child made this group before its program began, and nobody has waited for it: the number is its own.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    // drop: one that has ended already cannot be ended again, and how it ended does not matter
    let _ = child.kill();
    let _ = child.wait();
}

fn pipe() -> io::Result<(File, OwnedFd)> {
    let mut ends = [0; 2];
    // SAFETY: the call writes two numbers.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both are new and nobody else has them.
    unsafe { Ok((File::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1]))) }
}

/// What the kernel says of the new process. The program runs already, and nothing that it does can change these two lines back.
fn look(child: u32, above: Option<u32>) -> Result<(), (Which, Seen)> {
    let status = fs::read_to_string(format!("/proc/{child}/status")).map_err(|error| (Which::Rights, Seen::Status(error.kind())))?;
    let says = |name: &str, value: &str| status.lines().filter_map(|line| line.split_once(':')).any(|(there, said)| there == name && said.trim() == value);
    if !says("NoNewPrivs", "1") {
        return Err((Which::Rights, Seen::NoNewRights));
    }
    if !says("Seccomp", "2") {
        return Err((Which::Calls, Seen::Filter));
    }
    // both lines are passed on: when this process has a filter itself, only their number says that there is one more
    match (above, filters(child).map_err(|error| (Which::Calls, Seen::Status(error.kind())))?) {
        (Some(above), Some(has)) if has <= above => Err((Which::Calls, Seen::Filter)),
        _ => Ok(()),
    }
}

/// How many filters stand over a process; `None` for a kernel that does not say (before 5.9).
fn filters(process: u32) -> io::Result<Option<u32>> {
    let status = fs::read_to_string(format!("/proc/{process}/status"))?;
    Ok(status.lines().find_map(|line| line.strip_prefix("Seccomp_filters:")?.trim().parse().ok()))
}

fn lock_of(step: Step) -> Which {
    match step {
        Step::Session | Step::Parent => Which::Processes,
        Step::Group | Step::Limits | Step::OpenFiles => Which::Limits,
        Step::Handles => Which::Handles,
        Step::NoNewRights => Which::Rights,
        Step::OwnProcess | Step::Landlock | Step::TryLandlock => Which::Files,
        Step::Calls => Which::Calls,
    }
}

/// What the new process needs, made before it is there.
struct Inside {
    group: Option<File>,
    /// They stay open in the program, under the numbers that they have here.
    handles: Vec<OwnedFd>,
    umask: Option<u32>,
    rules: OwnedFd,
    /// Written only by the thread that starts the process, and never while it does: in the new process nobody holds it.
    calls: Arc<RwLock<Ready>>,
    say: OwnedFd,
    parent: Parent,
    me: u32,
    limits: Limits,
    own_process: OwnProcess,
}

/// The error of the system for an answer that is not 0.
fn done(answer: libc::c_long) -> io::Result<()> {
    if answer == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

impl Inside {
    /// Runs between the fork and the start of the program.
    fn shut(&self) -> io::Result<()> {
        self.steps().map_err(|(step, error)| {
            let byte = step as u8;
            // SAFETY: one byte into an open pipe that is empty. drop: without it the error is told as one of the program
            unsafe { libc::write(self.say.as_raw_fd(), (&raw const byte).cast(), 1) };
            error
        })
    }

    fn steps(&self) -> Result<(), (Step, io::Error)> {
        let at = |step: Step| move |error: io::Error| (step, error);
        // SAFETY: calls of the system with plain numbers, or with structs that live until the call returns.
        unsafe {
            // no terminal, and a group that only the program is in
            if libc::setsid() < 0 {
                return Err((Step::Session, io::Error::last_os_error()));
            }
            if self.parent == Parent::TakesItAlong {
                done(libc::c_long::from(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0))).map_err(at(Step::Parent))?;
                // the parent may have gone before the line above: then nobody would send the signal
                if u32::try_from(libc::getppid()) != Ok(self.me) {
                    return Err((Step::Parent, io::Error::from_raw_os_error(libc::ESRCH)));
                }
            }
            if let Some(group) = &self.group {
                if libc::write(group.as_raw_fd(), c"0".as_ptr().cast(), 1) != 1 {
                    return Err((Step::Group, io::Error::last_os_error()));
                }
            }
            // what somebody left open here is closed when the program begins
            done(libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC)).map_err(at(Step::Handles))?;
            for handle in &self.handles {
                // the first three are the streams by now, whatever had these numbers before
                if handle.as_raw_fd() < 3 {
                    return Err((Step::Handles, io::Error::from_raw_os_error(libc::EBADF)));
                }
                done(libc::c_long::from(libc::fcntl(handle.as_raw_fd(), libc::F_SETFD, 0))).map_err(at(Step::Handles))?;
            }
            for (which, most) in [(libc::RLIMIT_CORE, NO_CORE), (libc::RLIMIT_FSIZE, self.limits.file)] {
                let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
                done(libc::c_long::from(libc::setrlimit(which, &raw const limit))).map_err(at(Step::Limits))?;
            }
            if let Some(umask) = self.umask {
                libc::umask(umask);
            }
            done(libc::c_long::from(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong))).map_err(at(Step::NoNewRights))?;
            if self.own_process == OwnProcess::Readable {
                self.open_own_process().map_err(at(Step::OwnProcess))?;
            }
            done(libc::syscall(libc::SYS_landlock_restrict_self, self.rules.as_raw_fd(), 0u32)).map_err(at(Step::Landlock))?;
            // a try, and not only the word of the kernel: no description may open the root
            let root = libc::open(c"/".as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC);
            if root >= 0 {
                return Err((Step::TryLandlock, io::Error::from_raw_os_error(libc::ENOTRECOVERABLE)));
            }
            // any other error says nothing of Landlock
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EACCES) {
                return Err((Step::TryLandlock, error));
            }
        }
        match self.calls.try_read() {
            Ok(calls) => calls.enter().map_err(at(Step::Calls))?,
            Err(_) => return Err((Step::Calls, io::Error::from_raw_os_error(libc::EBUSY))),
        }
        let limit = libc::rlimit64 { rlim_cur: self.limits.open, rlim_max: self.limits.open };
        // SAFETY: the kernel reads one struct, which lives until the call returns. Every list lets a process set its own limits.
        done(unsafe { libc::syscall(libc::SYS_prlimit64, 0, libc::RLIMIT_NOFILE, &raw const limit, std::ptr::null_mut::<libc::rlimit64>()) }).map_err(at(Step::OpenFiles))
    }

    fn open_own_process(&self) -> io::Result<()> {
        // SAFETY: as in `steps`; the handle is new, and it is closed here.
        unsafe {
            let own = libc::open(c"/proc/self".as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if own < 0 {
                return Err(io::Error::last_os_error());
            }
            let rule = Beneath { allowed: READ, parent: own };
            let answer = done(libc::syscall(libc::SYS_landlock_add_rule, self.rules.as_raw_fd(), BELOW, &raw const rule, 0u32));
            libc::close(own);
            answer
        }
    }
}

#[cfg(test)]
#[path = "sys_linux_test.rs"]
mod tests;
