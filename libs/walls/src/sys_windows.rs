//! Windows: the container, the job object and the switches of a new process, all there before its program begins.
//!
//! The program begins in the container and in the job object, without its first instruction run. Then the system is asked whether it is where it should be, and
//! only then it goes on. The job object ends with its last handle, which is in [`Child`]: so a program ends with the process that started it, however that ends.

use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsHandle, AsRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::ExitStatus,
    ptr,
};

use windows_sys::Win32::{
    Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        JobObjects::{
            CreateJobObjectW, IsProcessInJob, JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{
            CreateProcessAsUserW, DeleteProcThreadAttributeList, GetExitCodeProcess, GetProcessMitigationPolicy, InitializeProcThreadAttributeList, ProcessASLRPolicy, ProcessChildProcessPolicy,
            ProcessExtensionPointDisablePolicy, ProcessFontDisablePolicy, ProcessImageLoadPolicy, ProcessStrictHandleCheckPolicy, ProcessSystemCallDisablePolicy, ResumeThread,
            UpdateProcThreadAttribute, WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROCESS_INFORMATION, PROCESS_MITIGATION_POLICY, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
        },
    },
};

use crate::{
    container_windows::{own, wide, Container, Place, Right},
    lock::{Fault, Field, Locks, NotStarted, Policy, Seen, Step, Which},
    lock_windows,
    may::{Files, Io, May, Memory, Parent, User, Words},
    offers::{Filter, Landlock, Offers},
    process::Process,
    variables::Variables,
};

/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`.
const NO_CHILD: u32 = 1;
/// The switches of `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`, each "always on": data is no code and the heap ends the process when it is damaged; addresses are
/// random (bottom up, with high entropy); a wrong handle ends the process; no win32k; no extension points; no fonts of the program; no library from another
/// machine, none that a low program wrote, and those of Windows first. Not among them: "no code of its own", because an engine makes code.
const SWITCHES: u64 = 0x01 | 0x04 | 1 << 12 | 1 << 16 | 1 << 20 | 1 << 24 | 1 << 28 | 1 << 32 | 1 << 48 | 1 << 52 | 1 << 56 | 1 << 60;
/// What the system has to say of a process with these switches, and with no process of its own: the kind and the bits.
static SWITCHED: [(PROCESS_MITIGATION_POLICY, u32); 7] = [
    (ProcessASLRPolicy, 0b101),
    (ProcessStrictHandleCheckPolicy, 1),
    (ProcessSystemCallDisablePolicy, 1),
    (ProcessExtensionPointDisablePolicy, 1),
    (ProcessFontDisablePolicy, 1),
    (ProcessImageLoadPolicy, 0b11),
    (ProcessChildProcessPolicy, 1),
];
/// The exit code of a program that [`Child::kill`] ended.
pub const ENDED: u32 = 0x4000_0001;

pub fn landlock() -> Landlock {
    Landlock::NotBuilt
}

pub fn filter() -> Filter {
    Filter::NotThere
}

/// A program that runs behind its locks. It ends when this goes.
#[derive(Debug)]
pub struct Started {
    pub child: Child,
    /// The process, for whoever has to end it later.
    pub process: Process,
    /// How they stand. None of them is refused.
    pub locks: Locks,
}

/// The program, with the calls that [`std::process::Child`] has.
#[derive(Debug)]
pub struct Child {
    process: OwnedHandle,
    job: OwnedHandle,
    number: u32,
    /// The streams that were a [`Io::Pipe`].
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}

impl Child {
    #[must_use]
    pub fn id(&self) -> u32 {
        self.number
    }

    fn ended_within(&self, most: u32) -> io::Result<Option<ExitStatus>> {
        let mut code = 0;
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), most) } {
            WAIT_TIMEOUT => Ok(None),
            // SAFETY: the handle is open, and the number lives until the call returns.
            WAIT_OBJECT_0 if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &raw mut code) } != 0 => Ok(Some(ExitStatus::from_raw(code))),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.ended_within(0)
    }

    /// Closes its input and waits for its end.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.stdin = None;
        self.ended_within(INFINITE)?.ok_or_else(|| io::ErrorKind::TimedOut.into())
    }

    /// Ends the program, whatever it does.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn kill(&mut self) -> io::Result<()> {
        self.end()
    }

    /// [`Child::kill`] for whoever only borrows it.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the handle is open.
        done(unsafe { TerminateJobObject(self.job.as_raw_handle(), ENDED) })
    }

    /// The job object, to look at the memory and to change its limit.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn job(&self) -> io::Result<Job> {
        self.job.try_clone().map(Job)
    }

    /// The bytes that the program holds now.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn holds(&self) -> io::Result<u64> {
        let mut about = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        // SAFETY: the handle is open, and the struct says its own size and begins as the one that the call names.
        done(unsafe { K32GetProcessMemoryInfo(self.process.as_raw_handle(), (&raw mut about).cast::<PROCESS_MEMORY_COUNTERS>(), about.cb) })?;
        Ok(about.PrivateUsage as u64)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // the job object ends with its last handle, and somebody may have one ([`Child::job`]). drop: a program that has ended already is what is wanted
        let _ = self.end();
    }
}

/// The job object of a program.
#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    /// The most bytes that it held at one time, and the most that it may hold. They stand after its end too.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn most(&self) -> io::Result<(u64, u64)> {
        let about = limits_of(&self.0)?;
        Ok((about.PeakJobMemoryUsed as u64, about.JobMemoryLimit as u64))
    }

    /// Another limit for its memory. What it holds already stays with it.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn hold_to(&self, memory: u64) -> io::Result<()> {
        let mut limits = limits_of(&self.0)?;
        limits.JobMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
        set_limits(&self.0, &limits)
    }
}

/// The error of the system for an answer that is 0.
fn done(answer: i32) -> io::Result<()> {
    if answer == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn limits_of(job: &OwnedHandle) -> io::Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: the struct is the one of its class, with its own size, and lives until the call returns.
    done(unsafe {
        QueryInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw mut limits).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32, ptr::null_mut())
    })?;
    Ok(limits)
}

fn set_limits(job: &OwnedHandle, limits: &JOBOBJECT_EXTENDED_LIMIT_INFORMATION) -> io::Result<()> {
    // SAFETY: as in `limits_of`.
    done(unsafe { SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, ptr::from_ref(limits).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) })
}

/// A job object for one process, with so much memory.
fn job(memory: Memory) -> io::Result<OwnedHandle> {
    // SAFETY: both pointers may be null.
    let job = own(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    match memory {
        Memory::Most(bytes) => {
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            limits.JobMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
        }
        Memory::HeldByTheCaller | Memory::Open => {}
    }
    set_limits(&job, &limits)?;
    Ok(job)
}

/// The list of what a new process gets besides its command line. What it names has to live as long as it does.
struct Attributes(Vec<usize>);

impl Attributes {
    fn of(count: u32) -> io::Result<Attributes> {
        let mut size = 0;
        // SAFETY: the first call only says the size.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &raw mut size) };
        let mut room = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: the room is as large as the system wants it.
        done(unsafe { InitializeProcThreadAttributeList(room.as_mut_ptr().cast(), count, 0, &raw mut size) })?;
        Ok(Attributes(room))
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// `value` lives until the process was made.
    fn add<T>(&mut self, which: u32, value: &[T]) -> io::Result<()> {
        // SAFETY: the list was begun, and the size is that of the value.
        done(unsafe { UpdateProcThreadAttribute(self.pointer(), 0, which as usize, value.as_ptr().cast(), size_of_val(value), ptr::null_mut(), ptr::null()) })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was begun in `of`.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

/// The variables as Windows wants them: in the order of their names without a look at the case, each with a zero, and one more zero.
fn block(variables: &Variables) -> Vec<u16> {
    let mut all: Vec<_> = variables.iter().collect();
    all.sort_by_key(|(name, _)| name.to_ascii_uppercase());
    let mut block: Vec<u16> = all.into_iter().flat_map(|(name, value)| name.encode_wide().chain([u16::from(b'=')]).chain(value.encode_wide()).chain([0]).collect::<Vec<u16>>()).collect();
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// The words as one line, which a program of Windows takes apart again. `None` for a word with a zero in it.
fn line(words: &[&OsStr]) -> Option<Vec<u16>> {
    const QUOTE: u16 = b'"' as u16;
    const BACK: u16 = b'\\' as u16;
    let mut line = Vec::new();
    for word in words {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        line.push(QUOTE);
        let mut backs = 0;
        for letter in word.encode_wide() {
            match letter {
                0 => return None,
                BACK => backs += 1,
                // the strokes before a quote are doubled, and one more makes the quote a letter
                QUOTE => {
                    line.extend(std::iter::repeat_n(BACK, backs + 1));
                    backs = 0;
                }
                _ => backs = 0,
            }
            line.push(letter);
        }
        line.extend(std::iter::repeat_n(BACK, backs));
        line.push(QUOTE);
    }
    line.push(0);
    Some(line)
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

/// Opens the files of the description to the container, and only them.
fn open(container: &Container, program: &Path, files: &Files, hidden: &[PathBuf]) -> Result<(), Fault> {
    let real_hidden: Vec<(&PathBuf, PathBuf)> = hidden.iter().map(|path| (path, real(path))).collect();
    let rights = std::iter::once((Right::Read, program))
        .chain(files.run.iter().chain(&files.read).map(|path| (Right::Read, path.as_path())))
        .chain(files.sockets.iter().map(|path| (Right::Connect, path.as_path())))
        .chain(files.write.iter().map(|path| (Right::Write, path.as_path())));
    for (right, path) in rights {
        let fault = |error: io::Error| Fault::Path { path: path.to_path_buf(), error: error.kind() };
        if !path.is_absolute() {
            return Err(fault(io::ErrorKind::InvalidInput.into()));
        }
        // it is judged by where it leads, after it was opened: a link that somebody changes meanwhile changes nothing
        let place = Place::open(path).map_err(fault)?;
        if place.leads.parent().is_none() {
            return Err(Fault::OpensEverything(path.to_path_buf()));
        }
        if let Some((hidden, _)) = real_hidden.iter().find(|(_, hidden)| hidden.starts_with(&place.leads) || place.leads.starts_with(hidden)) {
            return Err(Fault::OpensHidden { open: path.to_path_buf(), hidden: (*hidden).clone() });
        }
        container.may(right, &place).map_err(fault)?;
    }
    for path in hidden {
        let fault = |error: io::Error| Fault::Path { path: path.clone(), error: error.kind() };
        match Place::look(path) {
            // it opens itself to the container, or a folder above it does
            Ok(place) if container.is_named_by(&place).map_err(fault)? => return Err(Fault::OpensHidden { open: path.clone(), hidden: path.clone() }),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(fault(error)),
        }
    }
    Ok(())
}

/// One stream of the program: its end, and ours.
fn stream(io: Io, reads: bool) -> io::Result<(OwnedHandle, Option<File>)> {
    match io {
        Io::Nothing => Ok((OpenOptions::new().read(reads).write(!reads).open("NUL")?.into(), None)),
        Io::To(handle) => Ok((handle, None)),
        Io::Pipe => {
            let (reader, writer) = io::pipe()?;
            let (reader, writer): (OwnedHandle, OwnedHandle) = (reader.into(), writer.into());
            Ok(if reads { (reader, Some(writer.into())) } else { (writer, Some(reader.into())) })
        }
    }
}

/// Handles that a new process may take over, until this goes.
struct Lent(Vec<HANDLE>);

impl Lent {
    fn of(handles: &[&OwnedHandle]) -> io::Result<Lent> {
        let mut lent = Lent(Vec::new());
        for handle in handles {
            let raw = handle.as_raw_handle();
            // the system does not take the same one twice
            if !lent.0.contains(&raw) {
                // SAFETY: the handle is open as long as it is borrowed.
                done(unsafe { SetHandleInformation(raw, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?;
                lent.0.push(raw);
            }
        }
        Ok(lent)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        for handle in &self.0 {
            // SAFETY: `of` borrowed them, and they are open until `start` ends. drop: a start by this crate names what goes along, whatever this says
            unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT, 0) };
        }
    }
}

/// How the locks for `may` stand on this machine, without a start.
#[must_use]
pub fn locks(may: &May, _offers: Offers) -> Locks {
    lock_windows::locks(may)
}

/// Starts a program behind the locks of `may`. When this comes back with an error, no program runs.
///
/// Its variables are only those of `may`, also without `SystemRoot`, which a program needs that opens sockets.
///
/// # Errors
///
/// [`NotStarted`], with the lock that is the reason.
pub fn start(words: Words, may: &May, _offers: Offers, policy: Policy) -> Result<Started, NotStarted> {
    let locks = lock_windows::locks(may);
    locks.judged(policy)?;
    let refused = |which: Which, fault: Fault| NotStarted::Refused(vec![(which, fault)]);
    // nobody can hear of refused calls here, because there is no list of calls, and the lock says so
    let Words { program, name, words, folder, stdin, stdout, stderr, handles, parent, umask, group, heard: _ } = words;
    match parent {
        Parent::TakesItAlong => {}
        Parent::LeavesIt => return Err(refused(Which::Processes, Fault::NotForThisSystem(Field::Parent))),
    }
    if group.is_some() {
        return Err(refused(Which::Limits, Fault::NotForThisSystem(Field::Group)));
    }
    if umask.is_some() {
        return Err(refused(Which::Files, Fault::NotForThisSystem(Field::Umask)));
    }
    let User::Container(called) = &may.user else { return Err(refused(Which::User, Fault::NotForThisSystem(Field::User))) };
    let system = |error: &io::Error| error.raw_os_error().unwrap_or(0);
    let container = Container::of(called).map_err(|error| refused(Which::User, Fault::Container(system(&error))))?;
    open(&container, &program, &may.files, &may.hidden).map_err(|fault| refused(Which::Files, fault))?;
    let token = container.token().map_err(|error| refused(Which::User, Fault::Container(system(&error))))?;
    let job = job(may.limits.memory).map_err(|error| refused(Which::Limits, Fault::Job(system(&error))))?;

    let ((input, stdin), (output, stdout), (errors, stderr)) =
        (stream(stdin, true).map_err(NotStarted::System)?, stream(stdout, false).map_err(NotStarted::System)?, stream(stderr, false).map_err(NotStarted::System)?);
    let step = |step: Step, which: Which| move |error: io::Error| NotStarted::Refused(vec![(which, Fault::Step { step, error: error.raw_os_error().unwrap_or(0) })]);
    let lent = Lent::of(&[&input, &output, &errors].into_iter().chain(&handles).collect::<Vec<_>>()).map_err(step(Step::Handles, Which::Handles))?;
    let jobs = [job.as_raw_handle()];
    let mut list = Attributes::of(4).map_err(NotStarted::System)?;
    list.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &lent.0).map_err(step(Step::Handles, Which::Handles))?;
    list.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs).map_err(|error| refused(Which::Limits, Fault::Job(system(&error))))?;
    list.add(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &[NO_CHILD]).map_err(step(Step::NoNewRights, Which::Rights))?;
    list.add(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &[SWITCHES]).map_err(step(Step::NoNewRights, Which::Rights))?;
    let about = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: input.as_raw_handle(),
            hStdOutput: output.as_raw_handle(),
            hStdError: errors.as_raw_handle(),
            ..Default::default()
        },
        lpAttributeList: list.pointer(),
    };
    let first = name.as_deref().unwrap_or(program.as_os_str());
    let bad_word = || NotStarted::Program(io::ErrorKind::InvalidInput.into());
    let mut line = line(&std::iter::once(first).chain(words.iter().map(|word| word.as_os_str())).collect::<Vec<_>>()).ok_or_else(bad_word)?;
    if [program.as_os_str(), folder.as_os_str()].iter().any(|path| path.encode_wide().any(|letter| letter == 0)) {
        return Err(bad_word());
    }
    let (program, folder, block) = (wide(&program), wide(&folder), block(&may.variables));
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: every text ends with a zero, the line may be written to, the block ends with two zeros, and all that the list names lives until the call returns.
    let answer = unsafe {
        CreateProcessAsUserW(
            token.as_raw_handle(),
            program.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            // without a console: one is a process of its own, which the job object does not let in, and no program starts then
            DETACHED_PROCESS | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            block.as_ptr().cast(),
            folder.as_ptr(),
            (&raw const about).cast(),
            &raw mut made,
        )
    };
    done(answer).map_err(NotStarted::Program)?;
    drop(lent);
    let (process, thread) = (own(made.hProcess).map_err(NotStarted::System)?, own(made.hThread).map_err(NotStarted::System)?);
    // from here on the program ends with `child`, also when one of the looks below fails
    let child = Child { process, job, number: made.dwProcessId, stdin, stdout, stderr };
    look(&container, &child).map_err(|(which, seen)| refused(which, Fault::NotSeen(seen)))?;
    let process = Process::of(child.id()).map_err(|error| refused(Which::Processes, Fault::NotSeen(Seen::Status(error.kind()))))?;
    // SAFETY: the handle is open. The program was stopped once, so this lets it run.
    if unsafe { ResumeThread(thread.as_raw_handle()) } != 1 {
        return Err(NotStarted::System(io::Error::last_os_error()));
    }
    Ok(Started { child, process, locks })
}

/// What the system says of the new process, before its program begins.
fn look(container: &Container, child: &Child) -> Result<(), (Which, Seen)> {
    let not_read = |which: Which| move |error: io::Error| (which, Seen::Status(error.kind()));
    if !container.holds(child.process.as_handle()).map_err(not_read(Which::User))? {
        return Err((Which::User, Seen::Container));
    }
    let mut is_in = 0;
    // SAFETY: both handles are open, and the number lives until the call returns.
    done(unsafe { IsProcessInJob(child.process.as_raw_handle(), child.job.as_raw_handle(), &raw mut is_in) }).map_err(not_read(Which::Limits))?;
    if is_in == 0 {
        return Err((Which::Limits, Seen::Job));
    }
    for (kind, wanted) in SWITCHED {
        let mut bits = 0u32;
        // SAFETY: the handle is open, and each of these kinds is one number of 32 bits.
        done(unsafe { GetProcessMitigationPolicy(child.process.as_raw_handle(), kind, (&raw mut bits).cast(), size_of::<u32>()) }).map_err(not_read(Which::Rights))?;
        if bits & wanted != wanted {
            return Err((Which::Rights, Seen::Switches));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "sys_windows_test.rs"]
mod tests;
