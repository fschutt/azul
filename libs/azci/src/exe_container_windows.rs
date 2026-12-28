//! The container of one program of another machine: an AppContainer of Windows without any capability, as browsers use it for a page.
//!
//! What it closes, each tried on Windows Server 2025 where the account `azci-job` alone left it open:
//! - files: the program writes only in the folders that name its container. The account alone may write in `C:\ProgramData`, `C:\Windows\Temp` and others;
//! - the network, also where Windows itself connects for a program: shares of this machine and of others, name lookups, pings;
//! - WMI, which starts a process outside the job object;
//! - the other processes of its own account: they stand higher, so it can neither end nor write to them.
//!
//! The container has the name of the job, so the folders of another job do not name it.
//!
//! Only a process of the account can put a program of that account into a container, so the service starts azci itself there (`first`), and that one makes the
//! container, starts the program in it and ends with its exit code.

use std::{ffi::c_void, ptr};

use windows_sys::Win32::{
    Foundation::{RtlNtStatusToDosError, HANDLE, WAIT_OBJECT_0},
    Security::{FreeSid, Isolation::DeriveAppContainerSidFromAppContainerName, PSID, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY},
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::{CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, CREATE_NO_WINDOW, INFINITE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW},
    },
};

use crate::{
    exe_jail_windows::{failed, text_of, wide, Held},
    exe_words,
};

/// `azci __exe-first CONTAINER DESKTOP FOLDER PROGRAM WORDS...`
pub const FIRST: &str = "__exe-first";
/// The exit code of a first process whose program never ran; why stands in the log.
pub const NOT_STARTED: u32 = 0xE0A2_C1F1;

/// The name of the container of a job. The code of a job is random.
pub fn name_of(job: &std::path::Path) -> Result<String, String> {
    let code = job.file_name().and_then(|name| name.to_str()).ok_or("the job has no code")?;
    Ok(format!("azci.job.{code}"))
}

/// The number of a container, which stands in the lists of rights.
pub struct Container(PSID);

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: Windows gave it out in `of`, and nothing else gives it back.
        unsafe { FreeSid(self.0) };
    }
}

impl Container {
    pub fn of(name: &str) -> Result<Container, String> {
        let (name, mut made) = (wide(name), ptr::null_mut());
        // SAFETY: the name ends with a zero, and the pointer is to a local value.
        let code = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &raw mut made) };
        if code < 0 || made.is_null() { Err(format!("the name of the container: {code:#x}")) } else { Ok(Container(made)) }
    }

    /// `S-1-15-2-...`
    pub fn text(&self) -> Result<String, String> {
        text_of(self.0)
    }
}

/// `NtCreateLowBoxToken` stands in no header. The usual way to start a program in a container wants a profile folder of the account, which it has not.
type LowBox = unsafe extern "system" fn(*mut HANDLE, HANDLE, u32, *const c_void, PSID, u32, *const c_void, u32, *const HANDLE) -> i32;

fn low_box() -> Result<LowBox, String> {
    let library = wide("ntdll.dll");
    // SAFETY: ntdll is in every process, and both names end with a zero.
    let found = unsafe { GetProcAddress(GetModuleHandleW(library.as_ptr()), c"NtCreateLowBoxToken".as_ptr().cast()) }.ok_or("this Windows makes no containers")?;
    // SAFETY: the function has these arguments since Windows 8.
    Ok(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, LowBox>(found) })
}

/// The rights of this process, closed into the container.
fn token(container: &Container) -> Result<Held, String> {
    // every right that the kind of thing has
    const ALL: u32 = 0x000F_01FF;
    let mut own: HANDLE = ptr::null_mut();
    // SAFETY: the handle of this process needs no closing, and the pointer is to a local value.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &raw mut own) } == 0 {
        return Err(failed("the rights of this process"));
    }
    let (own, make, mut made) = (Held(own), low_box()?, ptr::null_mut());
    // SAFETY: no name, no capability and no handle is given, and the pointers are to values that live until the call returns.
    let status = unsafe { make(&raw mut made, own.0, ALL, ptr::null(), container.0, 0, ptr::null(), 0, ptr::null()) };
    if status < 0 {
        // SAFETY: the call takes a number.
        let why = std::io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) }.cast_signed());
        return Err(format!("the container: {why}"));
    }
    Ok(Held(made))
}

/// Starts the program in its container, waits for it and ends with its exit code.
pub fn first(args: &[String]) -> ! {
    let code = run(args).unwrap_or_else(|why| {
        eprintln!("AzCI: {why}");
        NOT_STARTED
    });
    std::process::exit(code.cast_signed())
}

fn run(args: &[String]) -> Result<u32, String> {
    let [container, desktop, folder, program, words @ ..] = args else { return Err("azci starts this by itself".to_string()) };
    let token = token(&Container::of(container)?)?;
    let (mut line, program, folder, mut desktop) = (wide(exe_words::line(program, words)?), wide(program), wide(folder), wide(desktop));
    // SAFETY: the calls take a number.
    let [input, output, error] = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|which| unsafe { GetStdHandle(which) });
    let about = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: desktop.as_mut_ptr(), dwFlags: STARTF_USESTDHANDLES, hStdInput: input, hStdOutput: output, hStdError: error, ..Default::default() };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: every text ends with a zero, the line may be written to, and all of them live until the call returns. The program gets the variables of this process, which
    // are its own already, and stands in the same job object.
    let done = unsafe { CreateProcessAsUserW(token.0, program.as_ptr(), line.as_mut_ptr(), ptr::null(), ptr::null(), 1, CREATE_NO_WINDOW, ptr::null(), folder.as_ptr(), &raw const about, &raw mut made) };
    if done == 0 {
        return Err(failed("the program in its container"));
    }
    let (process, _thread, mut code) = (Held(made.hProcess), Held(made.hThread), 0);
    // SAFETY: the handle is open, and the number lives until the call returns.
    if unsafe { WaitForSingleObject(process.0, INFINITE) } != WAIT_OBJECT_0 || unsafe { GetExitCodeProcess(process.0, &raw mut code) } == 0 {
        return Err(failed("the end of the program"));
    }
    Ok(code)
}
