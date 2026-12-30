//! Which process a number means. A number alone is no name: after the end of a process, and after a restart of the machine, another program can
//! have it. Here a process is its number, the time it started and the boot it started in, and "the system does not say" is an answer of its own.
//!
//! [`Process`] and [`Runs`] have the shape and the words of `azlin_run_program::Process`; they go, and that one is used, when azlin-run-program answers on macOS
//! and Windows too. The notes in the files of a run stay here.

use std::{fmt, io, path::Path, str::FromStr};

/// One process of this machine, for as long as the machine runs. In the files of a run: `NUMBER MOMENT`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    number: u32,
    moment: String,
}

/// What became of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Runs {
    Yes,
    /// Also when another process has its number now, or the machine was started again.
    No,
    /// The system does not say. Do not take it for either.
    NotKnown(io::ErrorKind),
}

/// What a file says that names a process.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Note {
    Named(Process),
    /// The file is missing, or still empty because it is being written.
    NotThere,
    /// It cannot be read, or it holds a number without a start, for example `4711`: any later process can have that number.
    NotKnown(String),
}

impl Process {
    /// The process that has this number now: `NotFound` when there is none.
    pub fn of(number: u32) -> io::Result<Process> {
        Ok(Process { number, moment: moment(number)? })
    }

    pub fn number(&self) -> u32 {
        self.number
    }

    /// Whether this very process still runs.
    pub fn runs(&self) -> Runs {
        self.against(moment(self.number))
    }

    fn against(&self, found: io::Result<String>) -> Runs {
        match found {
            Ok(moment) if moment == self.moment => Runs::Yes,
            Ok(_) => Runs::No,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Runs::No,
            Err(error) => Runs::NotKnown(error.kind()),
        }
    }
}

impl fmt::Display for Process {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.number, self.moment)
    }
}

/// These words do not name a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoProcess;

impl FromStr for Process {
    type Err = NoProcess;

    fn from_str(text: &str) -> Result<Process, NoProcess> {
        let (number, moment) = text.trim_end().split_once(' ').ok_or(NoProcess)?;
        let number = number.parse().map_err(|_| NoProcess)?;
        if moment.is_empty() || moment.contains(char::is_whitespace) {
            return Err(NoProcess);
        }
        Ok(Process { number, moment: moment.to_string() })
    }
}

/// The line for a file about the process with this number: `4711 98234-BOOT`. When the system does not say the start, it is the number alone, and
/// [`note_in`] answers [`Note::NotKnown`] for such a file.
pub fn line_of(number: u32) -> String {
    Process::of(number).map_or_else(|_| number.to_string(), |process| process.to_string())
}

/// Names the process with this number in the file at `path`. The work goes on without the note, and the person hears what that means.
pub fn note_down(path: &Path, number: u32) {
    if let Err(why) = crate::private::write(path, line_of(number)) {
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
    text.parse().map_or_else(|NoProcess| Note::NotKnown(format!("{}: names no process with its start", path.display())), Note::Named)
}

/// When the process with this number started: the clock ticks since the boot, and the id of the boot.
#[cfg(target_os = "linux")]
pub fn moment(number: u32) -> io::Result<String> {
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH);
    let stat = match std::fs::read(format!("/proc/{number}/stat")) {
        Ok(stat) => String::from_utf8_lossy(&stat).into_owned(),
        // a container without /proc has no such file for a process that runs either: the answer is "not known"
        Err(e) if gone(&e) && Path::new("/proc/self/stat").exists() => return Err(io::ErrorKind::NotFound.into()),
        Err(e) if gone(&e) => return Err(io::ErrorKind::Unsupported.into()),
        Err(e) => return Err(e),
    };
    // a missing id of the boot is no missing process
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(|e| if gone(&e) { io::ErrorKind::Unsupported.into() } else { e })?;
    // the name in brackets may hold spaces and brackets: the numbers follow the last one, the start time is the 20th of them
    let ticks = stat.rsplit_once(')').and_then(|(_, numbers)| numbers.split_whitespace().nth(19)).ok_or(io::ErrorKind::InvalidData)?;
    Ok(format!("{ticks}-{}", boot.trim()))
}

/// When the process with this number started: seconds and microseconds of the clock, and the id of the boot.
#[cfg(target_os = "macos")]
pub fn moment(number: u32) -> io::Result<String> {
    let pid = libc::c_int::try_from(number).map_err(|_| io::ErrorKind::NotFound)?;
    // SAFETY: the struct holds numbers and byte arrays only, all zero is a value of it.
    let mut about: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the call writes at most `size` bytes into `about`, which lives until it returns.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut about).cast(), size) };
    if written != size {
        let error = io::Error::last_os_error();
        return Err(if error.raw_os_error() == Some(libc::ESRCH) { io::ErrorKind::NotFound.into() } else { error });
    }
    let mut boot = [0u8; 64];
    let mut length = boot.len();
    // SAFETY: the name ends with a zero, the call writes at most `length` bytes into `boot`.
    if unsafe { libc::sysctlbyname(c"kern.bootsessionuuid".as_ptr(), boot.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) } != 0 {
        // whatever it says, it is not about the process
        return Err(io::ErrorKind::Unsupported.into());
    }
    let boot = String::from_utf8_lossy(&boot[..length.min(boot.len())]).trim_end_matches('\0').to_string();
    Ok(format!("{}.{:06}-{boot}", about.pbi_start_tvsec, about.pbi_start_tvusec))
}

/// When the process with this number started: the clock of the system in steps of 100 ns. That time goes on over a restart, so it names the boot as
/// well.
#[cfg(windows)]
pub fn moment(number: u32) -> io::Result<String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE},
    };
    if number == 0 {
        return Err(io::ErrorKind::NotFound.into());
    }
    // SAFETY: the call takes numbers only.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, number) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return Err(if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) { io::ErrorKind::NotFound.into() } else { error });
    }
    // SAFETY: the handle was just opened, and nobody else closes it.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.cast()) };
    // a process that has ended keeps its number while somebody holds a handle of it
    // SAFETY: the handle is open.
    match unsafe { WaitForSingleObject(handle.as_raw_handle().cast(), 0) } {
        WAIT_TIMEOUT => {}
        WAIT_OBJECT_0 => return Err(io::ErrorKind::NotFound.into()),
        _ => return Err(io::Error::last_os_error()),
    }
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut start, mut end, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is open, and the four times live until the call returns.
    if unsafe { GetProcessTimes(handle.as_raw_handle().cast(), &raw mut start, &raw mut end, &raw mut kernel, &raw mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format!("{}", (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime)))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn moment(_number: u32) -> io::Result<String> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
#[path = "process_id_test.rs"]
mod tests;
