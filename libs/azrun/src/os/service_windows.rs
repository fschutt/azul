//! The end of a program that runs as a service of Windows, or in a console: what TERM and INT are elsewhere.
//!
//! A service has to tell the service manager that it runs, and that it stopped: a process that ends without a word counts as a crash and is started again.

#![allow(unsafe_code)]

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, IntoRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr,
    sync::{Condvar, Mutex, OnceLock, PoisonError},
    thread,
};

use windows_sys::{
    core::{BOOL, PWSTR},
    Win32::System::{
        Console::{GetStdHandle, SetConsoleCtrlHandler, SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE},
        Services::{
            RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING,
            SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
        },
    },
};

/// How far the program is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    #[default]
    Runs,
    AskedToEnd,
    Ended,
}

/// The number the service manager gave the program; 0 in a console.
#[derive(Default)]
struct Told {
    step: Step,
    manager: usize,
}

/// Windows calls the functions below without a value of ours, and there is one service in a process.
static TOLD: OnceLock<(Mutex<Told>, Condvar)> = OnceLock::new();

/// How long the end may take before the service manager loses its patience, in milliseconds.
const MOST_MILLIS: u32 = 10_000;

fn go_to(step: Step) {
    let (told, changed) = TOLD.get_or_init(Default::default);
    let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
    if step > told.step {
        told.step = step;
        say(told.manager, step);
        changed.notify_all();
    }
}

fn wait_for(step: Step) {
    let (told, changed) = TOLD.get_or_init(Default::default);
    let told = told.lock().unwrap_or_else(PoisonError::into_inner);
    drop(changed.wait_while(told, |told| told.step < step));
}

fn say(manager: usize, step: Step) {
    if manager == 0 {
        return;
    }
    let (state, accepts, wait): (SERVICE_STATUS_CURRENT_STATE, _, _) = match step {
        Step::Runs => (SERVICE_RUNNING, SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN, 0),
        Step::AskedToEnd => (SERVICE_STOP_PENDING, 0, MOST_MILLIS),
        Step::Ended => (SERVICE_STOPPED, 0, 0),
    };
    let status = SERVICE_STATUS { dwServiceType: SERVICE_WIN32_OWN_PROCESS, dwCurrentState: state, dwControlsAccepted: accepts, dwWaitHint: wait, ..Default::default() };
    // SAFETY: the number is the one that Windows gave out for this service, and the struct lives until the call returns.
    unsafe { SetServiceStatus(manager as _, &raw const status) };
}

unsafe extern "system" fn asked(what: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    if [SERVICE_CONTROL_STOP, SERVICE_CONTROL_SHUTDOWN].contains(&what) {
        go_to(Step::AskedToEnd);
    }
    0
}

/// Windows calls this once it has started the program as a service, on a thread of its own.
unsafe extern "system" fn begun(_: u32, _: *mut PWSTR) {
    // A service with a process of its own needs no name here.
    let name = [0u16];
    // SAFETY: the name ends with a zero, and the function lives as long as the program.
    let manager = unsafe { RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(asked), ptr::null()) } as usize;
    {
        let mut told = TOLD.get_or_init(Default::default).0.lock().unwrap_or_else(PoisonError::into_inner);
        told.manager = manager;
        say(manager, told.step);
    }
    wait_for(Step::Ended);
}

/// Ctrl+C, a window that is closed, or the end of the session.
unsafe extern "system" fn console(_: u32) -> BOOL {
    go_to(Step::AskedToEnd);
    1
}

/// Waits until the service manager or the person at the console wants the program to end.
pub fn wait_until_asked() {
    let manager = thread::Builder::new().name("service-manager".to_string()).spawn(|| {
        let mut name = [0u16];
        let table = [SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(begun) }, SERVICE_TABLE_ENTRYW::default()];
        // SAFETY: the table ends with an empty entry and lives until the call returns, which is when the service has ended; at once for a program that is no
        // service.
        unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    });
    // SAFETY: the function lives as long as the program.
    let console = unsafe { SetConsoleCtrlHandler(Some(console), 1) } != 0;
    if manager.is_err() && !console {
        // Nobody could ask, and the program could only be killed: the same as without the thread for the signals elsewhere.
        std::process::exit(71);
    }
    wait_for(Step::AskedToEnd);
}

/// The program has written what it had to and ends now. Without this the service manager takes the end for a crash.
pub fn ended() {
    go_to(Step::Ended);
}

/// The most bytes of a log file. There are two: a full one takes the place of the one before.
const MOST_LOG: u64 = 8 * 1024 * 1024;

/// A service of Windows has nowhere to write to. Its lines go into `NAME.log` beside the path that follows `flag` in the arguments, from the first one on. A
/// program that has somewhere to write to is left alone.
pub fn log_beside(args: &[String], flag: &str, name: &str) {
    // SAFETY: the call takes a number.
    let has = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if !has.is_null() && has as isize != -1 {
        return;
    }
    let beside = args.iter().position(|word| word == flag).and_then(|at| args.get(at + 1)).map(Path::new).and_then(Path::parent);
    let Some(path) = beside.map(|folder| folder.join(format!("{name}.log"))) else { return };
    // drop: a service without a log runs all the same, and there is nobody to tell
    let _ = log_into(path);
}

fn log_into(path: PathBuf) -> io::Result<()> {
    let mut log = Log::open(path)?;
    let (mut reader, writer) = io::pipe()?;
    thread::Builder::new().name("log".to_string()).spawn(move || {
        let mut piece = [0u8; 16 * 1024];
        while let Ok(count @ 1..) = reader.read(&mut piece) {
            // drop: a full disk costs lines of the log and not the service, which waits when nobody reads
            let _ = log.write(&piece[..count]);
        }
    })?;
    let writer = OwnedHandle::from(writer);
    for (which, handle) in [(STD_OUTPUT_HANDLE, writer.try_clone()?), (STD_ERROR_HANDLE, writer)] {
        // SAFETY: the handle is open, and nobody closes it: it belongs to the process from here on.
        if unsafe { SetStdHandle(which, handle.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _ = handle.into_raw_handle();
    }
    Ok(())
}

struct Log {
    path: PathBuf,
    file: File,
    length: u64,
}

impl Log {
    fn open(path: PathBuf) -> io::Result<Log> {
        let file = File::options().create(true).append(true).open(&path)?;
        let length = file.metadata()?.len();
        Ok(Log { path, file, length })
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.length >= MOST_LOG {
            fs::rename(&self.path, self.path.with_extension("log.1"))?;
            *self = Log::open(self.path.clone())?;
        }
        self.length += bytes.len() as u64;
        self.file.write_all(bytes)
    }
}

#[cfg(test)]
#[path = "service_windows_test.rs"]
mod tests;
