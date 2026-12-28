//! Which process a number means. A number alone is no name: after the end of a process, and after a restart of the machine, another program can
//! have it. Here a process is its number, the time it started and the boot it started in, and "the system does not say" is an answer of its own.

use std::path::Path;

/// What the system says of a number.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Born {
    /// The process that has the number started then: one word, the same at every question and another one for every later process.
    At(String),
    /// No process has it.
    NoProcess,
    /// The system gave no answer, and why.
    NotKnown(String),
}

/// One process, as the files of a run name it: `NUMBER START`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub number: u32,
    since: String,
}

/// How a process is that was written down earlier.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Alive {
    /// The same process still runs.
    Same,
    /// It has ended; its number is free, or another process has it.
    Gone,
    /// The system gave no answer, and why.
    NotKnown(String),
}

/// What a file says that names a process.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Note {
    Named(Process),
    /// There is no such file, or nothing is in it yet.
    NotThere,
    /// It cannot be read, or it names a number without a start, and that names nobody.
    NotKnown(String),
}

impl Process {
    /// This process.
    pub fn here() -> Result<Process, String> {
        Process::of(std::process::id())
    }

    /// The process that has this number now.
    pub fn of(number: u32) -> Result<Process, String> {
        match born(number) {
            Born::At(since) => Ok(Process { number, since }),
            Born::NoProcess => Err(format!("no process has the number {number}")),
            Born::NotKnown(why) => Err(why),
        }
    }

    /// The line for a file about the process with this number. A start that the system does not say stays out: such a line names nobody, and its
    /// reader hears that.
    pub fn line_of(number: u32) -> String {
        Process::of(number).map_or_else(|_| number.to_string(), |process| process.text())
    }

    /// The line for a file.
    pub fn text(&self) -> String {
        format!("{} {}", self.number, self.since)
    }

    pub fn parse(text: &str) -> Result<Process, String> {
        let wrong = || format!("{:?} names no process with its start", crate::textfmt::cut(text.trim(), 60));
        let (number, since) = text.trim().split_once(' ').ok_or_else(wrong)?;
        let number = number.parse().map_err(|_| wrong())?;
        if since.is_empty() || since.contains(char::is_whitespace) {
            return Err(wrong());
        }
        Ok(Process { number, since: since.to_string() })
    }

    /// Whether this very process still runs.
    pub fn now(&self) -> Alive {
        self.against(born(self.number))
    }

    fn against(&self, found: Born) -> Alive {
        match found {
            Born::At(since) if since == self.since => Alive::Same,
            Born::At(_) | Born::NoProcess => Alive::Gone,
            Born::NotKnown(why) => Alive::NotKnown(why),
        }
    }
}

/// Names the process with this number in the file at `path`. The work goes on without the note, and the person hears what that means.
pub fn note_down(path: &Path, number: u32) {
    if let Err(why) = crate::private::write(path, Process::line_of(number)) {
        eprintln!("AzCI: {}: {why}; whether process {number} still runs cannot be seen from outside", path.display());
    }
}

/// The most bytes of a file that names a process.
const MOST_NOTE_BYTES: usize = 256;

/// The process that the file at `path` names. A link is not followed.
pub fn note_in(path: &Path) -> Note {
    match std::fs::symlink_metadata(path) {
        Ok(about) if about.is_file() => {}
        Ok(_) => return Note::NotKnown(format!("{}: a link or a folder, and not a file", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Note::NotThere,
        Err(e) => return Note::NotKnown(crate::fsio::io_error(path, &e)),
    }
    let text = match crate::fsio::read_capped(path, MOST_NOTE_BYTES) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(why) => return Note::NotKnown(why),
    };
    if text.trim().is_empty() {
        return Note::NotThere;
    }
    Process::parse(&text).map_or_else(|why| Note::NotKnown(format!("{}: {why}", path.display())), Note::Named)
}

/// When the process with this number started: the clock ticks since the boot, and the id of the boot.
#[cfg(target_os = "linux")]
pub fn born(number: u32) -> Born {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH);
    let stat = match std::fs::read(format!("/proc/{number}/stat")) {
        Ok(stat) => String::from_utf8_lossy(&stat).into_owned(),
        // without /proc no number is there, and that says nothing of the process
        Err(e) if gone(&e) && Path::new("/proc/self/stat").exists() => return Born::NoProcess,
        Err(e) => return Born::NotKnown(format!("/proc/{number}/stat: {e}")),
    };
    let boot = match std::fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        Ok(boot) => boot,
        Err(e) => return Born::NotKnown(format!("/proc/sys/kernel/random/boot_id: {e}")),
    };
    // the name in brackets may hold spaces and brackets: the numbers follow the last one, the start time is the 20th of them
    match stat.rsplit_once(')').and_then(|(_, numbers)| numbers.split_whitespace().nth(19)) {
        Some(ticks) => Born::At(format!("{ticks}-{}", boot.trim())),
        None => Born::NotKnown(format!("/proc/{number}/stat has no start time")),
    }
}

/// When the process with this number started: seconds and microseconds of the clock, and the id of the boot.
#[cfg(target_os = "macos")]
pub fn born(number: u32) -> Born {
    let Ok(pid) = libc::c_int::try_from(number) else { return Born::NoProcess };
    // SAFETY: the struct holds numbers and byte arrays only, all zero is a value of it.
    let mut about: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the call writes at most `size` bytes into `about`, which lives until it returns.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut about).cast(), size) };
    if written != size {
        let error = std::io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ESRCH) { Born::NoProcess } else { Born::NotKnown(format!("process {number}: {error}")) };
    }
    let mut boot = [0u8; 64];
    let mut length = boot.len();
    // SAFETY: the name ends with a zero, the call writes at most `length` bytes into `boot`.
    if unsafe { libc::sysctlbyname(c"kern.bootsessionuuid".as_ptr(), boot.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) } != 0 {
        return Born::NotKnown(format!("the id of this boot: {}", std::io::Error::last_os_error()));
    }
    let boot = String::from_utf8_lossy(&boot[..length.min(boot.len())]).trim_end_matches('\0').to_string();
    Born::At(format!("{}.{:06}-{boot}", about.pbi_start_tvsec, about.pbi_start_tvusec))
}

/// When the process with this number started: the clock of the system in steps of 100 ns. That time goes on over a restart, so it names the boot as
/// well.
#[cfg(windows)]
pub fn born(number: u32) -> Born {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE},
    };
    if number == 0 {
        return Born::NoProcess;
    }
    let failed = || format!("process {number}: {}", std::io::Error::last_os_error());
    // SAFETY: the call takes numbers only.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, number) };
    if handle.is_null() {
        let none = std::io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32);
        return if none { Born::NoProcess } else { Born::NotKnown(failed()) };
    }
    // SAFETY: the handle was just opened, and nobody else closes it.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.cast()) };
    // a process that has ended keeps its number while somebody holds a handle of it
    // SAFETY: the handle is open.
    match unsafe { WaitForSingleObject(handle.as_raw_handle().cast(), 0) } {
        WAIT_TIMEOUT => {}
        WAIT_OBJECT_0 => return Born::NoProcess,
        _ => return Born::NotKnown(failed()),
    }
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut start, mut end, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is open, and the four times live until the call returns.
    if unsafe { GetProcessTimes(handle.as_raw_handle().cast(), &raw mut start, &raw mut end, &raw mut kernel, &raw mut user) } == 0 {
        return Born::NotKnown(failed());
    }
    Born::At(format!("{}", (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime)))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn born(_number: u32) -> Born {
    Born::NotKnown("this system is not asked for the start of a process".to_string())
}

#[cfg(test)]
#[path = "process_id_test.rs"]
mod tests;
