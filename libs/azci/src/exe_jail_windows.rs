//! The walls of a program of another machine on Windows.
//!
//! - an account of its own (`azci-job`) without rights, made when azci was set up: the files of azci, its keys and the folders of the people are closed to it,
//!   and it has no connection to anywhere, this machine included (`exe_net_windows`);
//! - a job object: memory, the number of processes, no way out of it, no clipboard and no switch-off. It ends with the last handle, so also when azci is
//!   killed. The program is put in while it still stands still, so nothing of it ever runs outside;
//! - after it, everything that still runs under that account is ended: a program can ask a service of Windows to start another one, which stands in no job
//!   object. So there is one program at a time.
//!
//! A program under this account has the sign-in of azci as well, and Windows would let it read and end the processes of azci: `own_process_windows` closes
//! them.
//!
//! The service has a window station of its own, and a program that loads `user32.dll`, as most do, ends at once when its account may not use it. So the
//! account gets the rights to use the station and its desktop, and none to change who else may. No window of azci is there.

use std::{
    ffi::OsStr,
    fs,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::{
        Authorization::{GetSecurityInfo, SetEntriesInAclW, SetSecurityInfo, EXPLICIT_ACCESS_W, GRANT_ACCESS, SE_WINDOW_OBJECT, TRUSTEE_IS_NAME},
        ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    },
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_UI_RESTRICTIONS,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
            JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        },
        StationsAndDesktops::{GetProcessWindowStation, GetThreadDesktop},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{
            CreateProcessWithLogonW, GetCurrentThreadId, GetExitCodeProcess, OpenProcess, ResumeThread, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, STARTF_USESTDHANDLES, STARTUPINFOW,
        },
        WindowsProgramming::GetUserNameW,
    },
};

use azlin_secrets::Zeroizing;

use crate::{
    exe_box::{First, Most, Plan},
    exe_words,
    fsio::{self, io_error},
    own_end::Left,
};

pub const HOW: &str = "under the account azci-job, in the folder of the job, without network connections (name lookups and pings still leave) and without the folders of anybody else";
/// The hidden verb that ends everything that runs under the account of the programs. It runs under that account itself.
pub const SWEEP: &str = "__exe-sweep";
/// The name and the password of the account, one on each line, beside the folder of azci. Only azci and the administrators read it.
const ACCOUNT_FILE: &str = "exe-account";
/// What a program needs of the window station and the desktop it starts in, found by trying on Windows Server 2025: with fewer rights `user32.dll` does not
/// start. Not among them: to change the list of rights, to take the object over, to read the screen.
const ON_THE_STATION: u32 = 0x0002_036f;
const ON_THE_DESKTOP: u32 = 0x0002_01ff;
/// What the program is told with when azci ends it.
const ENDED: u32 = 0x4000_0001;

/// A handle that is closed when it goes.
struct Held(HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nothing else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

impl Held {
    /// A handle that a call of Windows returned; null and `INVALID_HANDLE_VALUE` stand for an error.
    fn of(handle: HANDLE, what: &str) -> Result<Held, String> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE { Err(failed(what)) } else { Ok(Held(handle)) }
    }
}

fn failed(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

struct Account {
    name: String,
    password: Zeroizing<String>,
}

fn account_file() -> Result<PathBuf, String> {
    let root = crate::job::Store::default_root()?;
    Ok(root.join(ACCOUNT_FILE))
}

fn account() -> Result<Account, String> {
    let file = account_file()?;
    let text = Zeroizing::new(fsio::read_text_capped(&file, 4096).map_err(|why| format!("the account for programs is missing: azci was not set up as a server here ({why})"))?);
    let mut lines = text.lines().map(str::trim);
    match (lines.next().filter(|name| !name.is_empty()), lines.next().filter(|password| !password.is_empty())) {
        (Some(name), Some(password)) => Ok(Account { name: name.to_string(), password: Zeroizing::new(password.to_string()) }),
        _ => Err(format!("{}: a name and a password are needed", file.display())),
    }
}

pub fn stands() -> Result<(), String> {
    account().map(|_| ())
}

fn memory_mb() -> Result<u64, String> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the struct says its own length and lives until the call returns.
    if unsafe { GlobalMemoryStatusEx(&raw mut status) } == 0 {
        return Err(failed("the memory of this machine"));
    }
    Ok(status.ullTotalPhys >> 20)
}

/// Half of the memory, and at most 8 GB.
pub fn most() -> Result<Most, String> {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    Ok(Most { cpus, memory: (memory_mb()? / 2).clamp(256, 8192), processes: 512, open: 0, disk: 10 * 1024, files: 500_000, log: 50 })
}

/// A program in its job object.
pub struct Raised {
    object: Held,
    program: Held,
    /// One program at a time: what is left of it is found by its account.
    _alone: fs::File,
}

fn object(most: Most) -> Result<Held, String> {
    // SAFETY: both pointers may be null.
    let object = Held::of(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) }, "CreateJobObject")?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = u32::try_from(most.processes).unwrap_or(512);
    limits.JobMemoryLimit = usize::try_from(most.memory << 20).unwrap_or(usize::MAX);
    let screen = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    // SAFETY: each struct is the one of its class, with its own size, and lives until the call returns.
    let set = unsafe {
        SetInformationJobObject(object.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) != 0
            && SetInformationJobObject(object.0, JobObjectBasicUIRestrictions, (&raw const screen).cast(), size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32) != 0
    };
    if set { Ok(object) } else { Err(failed("the limits of the job object")) }
}

/// Memory of Windows that is given back when it goes.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: a call of Windows gave it out, and null is taken too.
        unsafe { LocalFree(self.0) };
    }
}

/// Lets the account use a window station or a desktop, beside those that may already.
fn let_use(object: HANDLE, account: &Account, rights: u32, what: &str) -> Result<(), String> {
    let told = |code: u32, step: &str| if code == 0 { Ok(()) } else { Err(format!("{what}, {step}: {}", std::io::Error::from_raw_os_error(code.cast_signed()))) };
    if object.is_null() {
        return Err(failed(what));
    }
    let mut name = wide(&account.name);
    let (mut before, mut about, mut after): (*mut ACL, PSECURITY_DESCRIPTOR, *mut ACL) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: the handle belongs to this process, and the pointers are to local values. `before` points into `about`.
    let code = unsafe { GetSecurityInfo(object, SE_WINDOW_OBJECT, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), &raw mut before, ptr::null_mut(), &raw mut about) };
    let _about = Local(about);
    told(code, "its rights")?;
    let mut entry = EXPLICIT_ACCESS_W { grfAccessPermissions: rights, grfAccessMode: GRANT_ACCESS, ..Default::default() };
    entry.Trustee.TrusteeForm = TRUSTEE_IS_NAME;
    entry.Trustee.ptstrName = name.as_mut_ptr();
    // SAFETY: one entry, whose name ends with a zero and lives until the call returns.
    let code = unsafe { SetEntriesInAclW(1, &raw const entry, before, &raw mut after) };
    let _after = Local(after.cast());
    told(code, "the new rights")?;
    // SAFETY: the list was made by the call above.
    told(unsafe { SetSecurityInfo(object, SE_WINDOW_OBJECT, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), after, ptr::null()) }, "setting them")
}

fn let_on_the_station(account: &Account) -> Result<(), String> {
    // SAFETY: neither handle is closed by the caller.
    let (station, desktop) = unsafe { (GetProcessWindowStation(), GetThreadDesktop(GetCurrentThreadId())) };
    let_use(station.cast(), account, ON_THE_STATION, "the window station")?;
    let_use(desktop.cast(), account, ON_THE_DESKTOP, "the desktop")
}

/// Starts a program under the account, still, and puts it into `object` before it runs.
fn start(account: &Account, object: &Held, program: &Path, line: &str, variables: &[(String, String)], folder: &Path, log: &fs::File) -> Result<Held, String> {
    let (name, password) = (wide(&account.name), Zeroizing::new(wide(account.password.as_str())));
    let (here, program, folder, mut line, block) = (wide("."), wide(program), wide(folder), wide(line), exe_words::block(variables));
    crate::own_process_windows::close_sign_in()?;
    let_on_the_station(account)?;
    let nothing = fs::File::open("NUL").map_err(|e| format!("NUL: {e}"))?;
    for file in [log, &nothing] {
        // SAFETY: the handle is open while `file` lives.
        if unsafe { SetHandleInformation(file.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(failed("the handle of the log"));
        }
    }
    let about = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESTDHANDLES,
        hStdInput: nothing.as_raw_handle(),
        hStdOutput: log.as_raw_handle(),
        hStdError: log.as_raw_handle(),
        ..Default::default()
    };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: every text ends with a zero, the line may be written to, the block ends with two zeros, and all of them live until the call returns.
    let done = unsafe {
        CreateProcessWithLogonW(
            name.as_ptr(),
            here.as_ptr(),
            password.as_ptr(),
            0,
            program.as_ptr(),
            line.as_mut_ptr(),
            CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            block.as_ptr().cast(),
            folder.as_ptr(),
            &raw const about,
            &raw mut made,
        )
    };
    if done == 0 {
        return Err(failed("CreateProcessWithLogon"));
    }
    let (process, thread) = (Held(made.hProcess), Held(made.hThread));
    // SAFETY: the handles are open. A program that is in no job object never gets to run.
    unsafe {
        if AssignProcessToJobObject(object.0, process.0) == 0 {
            let why = failed("the program does not go into its job object");
            TerminateProcess(process.0, ENDED);
            return Err(why);
        }
        if ResumeThread(thread.0) == u32::MAX {
            return Err(failed("the program does not start"));
        }
    }
    Ok(process)
}

/// The variables that programs of Windows need, then those of the sender: the first of two counts.
fn variables(plan: &Plan<'_>, account: &Account) -> Vec<(String, String)> {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let (home, tmp) = (plan.home.display().to_string(), plan.tmp.display().to_string());
    let mut out: Vec<(String, String)> = [
        ("SystemRoot", system.clone()),
        ("windir", system.clone()),
        ("SystemDrive", system.chars().take(2).collect()),
        ("ComSpec", format!("{system}\\System32\\cmd.exe")),
        ("PATH", format!("{system}\\System32;{system};{system}\\System32\\Wbem;{system}\\System32\\WindowsPowerShell\\v1.0")),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD".to_string()),
        ("NUMBER_OF_PROCESSORS", plan.most.cpus.to_string()),
        ("OS", "Windows_NT".to_string()),
        ("USERNAME", account.name.clone()),
        ("USERPROFILE", home.clone()),
        ("HOME", home.clone()),
        ("APPDATA", home.clone()),
        ("LOCALAPPDATA", home),
        ("TEMP", tmp.clone()),
        ("TMP", tmp),
    ]
    .map(|(name, value)| (name.to_string(), value))
    .to_vec();
    out.extend(plan.variables.iter().cloned());
    out
}

/// Gives the account the folders that it writes, and nothing above them.
fn hand_over(account: &Account, folders: [&Path; 3]) -> Result<(), String> {
    for folder in folders {
        let done = Command::new("icacls").arg(folder).args(["/grant", &format!("{}:(OI)(CI)M", account.name), "/T", "/C", "/Q"]).stdin(Stdio::null()).output().map_err(|e| format!("icacls: {e}"))?;
        if !done.status.success() {
            return Err(format!("icacls {}: {}", folder.display(), String::from_utf8_lossy(&done.stderr).trim()));
        }
    }
    Ok(())
}

/// Folders without the `\\?\` in front, which `cmd` and many programs do not take.
fn plain(path: &Path) -> PathBuf {
    path.to_str().and_then(|text| text.strip_prefix(r"\\?\")).filter(|text| !text.starts_with("UNC\\")).map_or_else(|| path.to_path_buf(), PathBuf::from)
}

pub fn raise(plan: &Plan<'_>) -> Result<Raised, String> {
    let account = account()?;
    let alone = fsio::lock_file_for(&account_lock()?, FOR_A_LOOK)?.ok_or("another program of another machine runs here, and there is one at a time")?;
    // what an azci left that was killed
    if sweep(&account) == Left::Programs {
        return Err("a program of an earlier job still runs here and could not be ended".to_string());
    }
    let (program, work) = (plain(&plan.program), plain(&plan.work));
    hand_over(&account, [&work, &plan.home, &plan.tmp])?;
    let object = object(plan.most)?;
    let log = crate::private::append(&plan.log).map_err(|e| io_error(&plan.log, &e))?;
    let line = exe_words::line(&program.display().to_string(), plan.words)?;
    let program = start(&account, &object, &program, &line, &variables(plan, &account), &work, &log)?;
    Ok(Raised { object, program, _alone: alone })
}

/// The job object of a killed azci is gone with it. What stands in none is ended by the next program and by this.
pub fn end_of(_: &Path) -> Left {
    let Ok(account) = account() else { return Left::Nothing };
    match account_lock().and_then(|lock| fsio::lock_file(&lock)) {
        Ok(Some(_alone)) => sweep(&account),
        // the program of another job runs: before it started, everything else under the account was ended
        Ok(None) => Left::Nothing,
        Err(why) => {
            eprintln!("AzCI: whether the program left something running is not known: {why}");
            Left::Programs
        }
    }
}

/// How long the next program waits for the end of the look after the last one.
const FOR_A_LOOK: Duration = Duration::from_secs(70);

/// Held by the one that uses the account, for a program or for a sweep.
fn account_lock() -> Result<PathBuf, String> {
    Ok(account_file()?.with_extension("lock"))
}

/// Starts this azci under the account of the programs, which ends all others of that account.
fn sweep(account: &Account) -> Left {
    let swept = (|| -> Result<u32, String> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let line = exe_words::line(&me.display().to_string(), &[SWEEP.to_string(), account.name.clone()])?;
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let object = object(Most { cpus: 1, memory: 256, processes: 4, open: 0, disk: 0, files: 0, log: 0 })?;
        let nothing = fs::OpenOptions::new().write(true).open("NUL").map_err(|e| format!("NUL: {e}"))?;
        let process = start(account, &object, &me, &line, &[("SystemRoot".to_string(), system.clone())], Path::new(&system), &nothing)?;
        // SAFETY: the handle is open.
        if unsafe { WaitForSingleObject(process.0, 60_000) } != WAIT_OBJECT_0 {
            return Err("it takes too long".to_string());
        }
        code(&process)
    })();
    match swept {
        Ok(0) => Left::Nothing,
        Ok(1) => Left::Programs,
        Ok(code) => {
            eprintln!("AzCI: whether the program left something running is not known: the look for it ended with {code:#x}");
            Left::Programs
        }
        Err(why) => {
            eprintln!("AzCI: whether the program left something running is not known: {why}");
            Left::Programs
        }
    }
}

fn code(process: &Held) -> Result<u32, String> {
    let mut code = 0u32;
    // SAFETY: the handle is open, and the number lives until the call returns.
    if unsafe { GetExitCodeProcess(process.0, &raw mut code) } == 0 { Err(failed("the exit code of the program")) } else { Ok(code) }
}

impl Raised {
    pub fn look(&mut self) -> Result<First, String> {
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(self.program.0, 0) } {
            WAIT_TIMEOUT => Ok(First::Runs),
            // the 32 bits as they are: a crash is a large number (0xC0000005), and 0 is 0 only
            WAIT_OBJECT_0 => code(&self.program).map(|code| First::Code(code.cast_signed())),
            _ => Err(failed("waiting for the program")),
        }
    }

    pub fn end(self) -> Left {
        // SAFETY: the handle is open.
        let ended = unsafe { TerminateJobObject(self.object.0, ENDED) } != 0;
        let swept = account().map_or(Left::Programs, |account| sweep(&account));
        if ended { swept } else { Left::Programs }
    }
}

/// The account that this process runs under.
fn my_account() -> Result<String, String> {
    let mut name = [0u16; 257];
    let mut length = name.len() as u32;
    // SAFETY: the length is the one of the array, and both live until the call returns.
    if unsafe { GetUserNameW(name.as_mut_ptr(), &raw mut length) } == 0 {
        return Err(failed("the name of this account"));
    }
    let end = name.iter().position(|letter| *letter == 0).unwrap_or(name.len());
    Ok(String::from_utf16_lossy(&name[..end]))
}

/// `azci __exe-sweep ACCOUNT`: ends every other process that this account may end, until a look finds none. The account has no rights, so those are its
/// own. Under another account than the one that is named it ends nothing: an administrator may end nearly everything.
pub fn sweep_here(args: &[String]) -> Result<u8, String> {
    let me = my_account()?;
    if args != [me.clone()] {
        return Err(format!("azci starts this by itself, under the account of the programs; this is {me}"));
    }
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        if others()? == 0 {
            return Ok(0);
        }
        if Instant::now() > until {
            return Ok(1);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ends what it can and says how many there were.
fn others() -> Result<usize, String> {
    // SAFETY: the call takes two numbers.
    let list = Held::of(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }, "the list of the processes")?;
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let (me, mut found) = (std::process::id(), 0);
    // SAFETY: the struct says its own size and lives as long as the loop.
    let mut more = unsafe { Process32FirstW(list.0, &raw mut entry) } != 0;
    while more {
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != me {
            // SAFETY: the call takes three numbers; null is an answer.
            let process = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
            if !process.is_null() {
                let process = Held(process);
                // SAFETY: the handle is open.
                unsafe {
                    // one that has ended already and is still named by somebody's handle does not count
                    if WaitForSingleObject(process.0, 0) == WAIT_TIMEOUT {
                        found += 1;
                        TerminateProcess(process.0, ENDED);
                    }
                }
            }
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(list.0, &raw mut entry) } != 0;
    }
    Ok(found)
}
