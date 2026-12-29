//! The walls of a program of another machine on Windows.
//!
//! - an account of its own without rights, made for this one program and removed after it (`exe_account_windows`): the files of azci, its keys and the folders of
//!   the people are closed to it;
//! - a container of its own (`exe_container_windows`): it writes in the folders of its job only and has no network. The filters of `exe_net_windows` close the
//!   network to the account once more;
//! - a job object: memory, processors, the number of processes, no way out of it, no clipboard and no switch-off. It ends with the last handle, so also when azci is
//!   killed. The first process is put in before its first instruction runs, so all that it starts is inside too;
//! - a desktop of its own, so it has no window in common with azci;
//! - after it, the system itself ends everything that still runs under that account, counts it and removes the account (`exe_look_windows`). So there is one
//!   program at a time.
//!
//! A program under this account has the sign-in of azci as well, and Windows would let it read and end the processes of azci: `own_process_windows` closes
//! them.
//!
//! The service has a window station of its own, and a program that loads `user32.dll`, as most do, ends at once when it may not use it. So the account and the
//! containers get the rights to use the station, and none to change who else may. No window of azci is there.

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
    Foundation::{CloseHandle, LocalFree, SetHandleInformation, GENERIC_ALL, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::{
        Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SetEntriesInAclW, SetSecurityInfo, ACCESS_MODE, EXPLICIT_ACCESS_W, GRANT_ACCESS, REVOKE_ACCESS, SE_OBJECT_TYPE, SE_WINDOW_OBJECT, TRUSTEE_IS_SID},
        ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation, JobObjectBasicUIRestrictions, JobObjectCpuRateControlInformation, JobObjectExtendedLimitInformation,
            QueryInformationJobObject, SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PRIORITY_CLASS, JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
            JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
            JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        },
        StationsAndDesktops::{CloseDesktop, CreateDesktopW, GetProcessWindowStation, GetUserObjectInformationW, HDESK, UOI_NAME},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{
            CreateProcessWithLogonW, GetExitCodeProcess, ResumeThread, TerminateProcess, WaitForSingleObject, BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_SUSPENDED,
            CREATE_UNICODE_ENVIRONMENT, LOGON_WITH_PROFILE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
        },
    },
};

use azlin_secrets::Zeroizing;

use crate::{
    exe_box::{First, Most, Plan},
    exe_account_windows,
    exe_container_windows::{self, Container},
    exe_screen_windows::{self, Screen},
    exe_look_windows, exe_words,
    fsio::{self, io_error},
    own_end::Left,
};

pub const HOW: &str = "under an account of their own that is gone afterwards, in the folder of the job, in a container without a network and without the folders of anybody else";
/// What a program needs of the window station and the desktop it starts in, found by trying on Windows Server 2025: with fewer rights `user32.dll` does not
/// start. Not among them: to change the list of rights and to take the object over.
const ON_THE_STATION: u32 = 0x0002_036f;
const ON_THE_DESKTOP: u32 = 0x0002_01ff;
/// What the program is told with when azci ends it.
pub const ENDED: u32 = 0x4000_0001;

/// A handle that is closed when it goes.
pub struct Held(pub HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and this value alone closes it.
        unsafe { CloseHandle(self.0) };
    }
}

impl Held {
    /// A handle that a call of Windows returned; null and `INVALID_HANDLE_VALUE` stand for an error.
    pub fn of(handle: HANDLE, what: &str) -> Result<Held, String> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE { Err(failed(what)) } else { Ok(Held(handle)) }
    }
}

pub fn failed(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

struct Account {
    name: String,
    password: Zeroizing<String>,
    /// Its number, `S-1-5-21-...`.
    sid: String,
}

/// The account that the last look made. Only the system writes the file, and only azci and the administrators read it.
fn account() -> Result<Account, String> {
    let file = exe_look_windows::folder()?.join(exe_account_windows::FILE);
    let text = Zeroizing::new(fsio::read_text_capped(&file, 4096)?);
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    match (lines.next(), lines.next(), lines.next()) {
        (Some(name), Some(password), Some(sid)) => Ok(Account { name: name.to_string(), password: Zeroizing::new(password.to_string()), sid: sid.to_string() }),
        _ => Err(format!("{}: a name, a password and a number are needed", file.display())),
    }
}

pub fn stands() -> Result<(), String> {
    match exe_look_windows::folder() {
        Ok(folder) if folder.is_dir() => Ok(()),
        _ => Err("azci was not set up as a server here: azci native server".to_string()),
    }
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
    /// The first process: it ends with the exit code of the program.
    program: Held,
    _desktop: Desktop,
    /// One program at a time: what is left of it is found by its account.
    _alone: fs::File,
    /// For a program that runs only while no person is signed in: when that was asked last.
    person_asked: Option<Instant>,
}

/// How often it is asked whether a person signed in.
const ASK_EVERY: Duration = Duration::from_secs(1);

fn no_person() -> Result<(), String> {
    match exe_screen_windows::now()? {
        Screen::Free => Ok(()),
        Screen::Person => Err("somebody is signed in at this machine, and with --ability dotnet the program could start a service of Windows under that account. Sign out there, then start it again".to_string()),
    }
}

/// How much of all processors together the program gets, in hundredths of a percent: all but one of them, and half of a single one.
fn rate(processors: u64) -> u32 {
    match u32::try_from(processors).unwrap_or(u32::MAX) {
        0 | 1 => 5000,
        all => (u64::from(all - 1) * 10_000 / u64::from(all)) as u32,
    }
}

fn object(most: Most) -> Result<Held, String> {
    // SAFETY: both pointers may be null.
    let object = Held::of(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) }, "CreateJobObject")?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION | JOB_OBJECT_LIMIT_PRIORITY_CLASS;
    // below the service, which has to stop it on time
    limits.BasicLimitInformation.PriorityClass = BELOW_NORMAL_PRIORITY_CLASS;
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
    let mut processors = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION { ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, ..Default::default() };
    processors.Anonymous.CpuRate = rate(most.cpus);
    // SAFETY: each struct is the one of its class, with its own size, and lives until the call returns.
    let set = unsafe {
        SetInformationJobObject(object.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) != 0
            && SetInformationJobObject(object.0, JobObjectBasicUIRestrictions, (&raw const screen).cast(), size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32) != 0
            && SetInformationJobObject(object.0, JobObjectCpuRateControlInformation, (&raw const processors).cast(), size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32) != 0
    };
    if set { Ok(object) } else { Err(failed("the limits of the job object")) }
}

/// Memory of Windows that is given back when it goes.
pub struct Local(pub *mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: a call of Windows gave it out, and null is taken too.
        unsafe { LocalFree(self.0) };
    }
}

/// The number of an account, as it is written: `S-1-5-21-...`.
pub fn text_of(number: PSID) -> Result<String, String> {
    let mut text = ptr::null_mut();
    // SAFETY: the number is a whole one, and the pointer is to a local value.
    if unsafe { ConvertSidToStringSidW(number, &raw mut text) } == 0 {
        return Err(failed("the number of an account"));
    }
    let _text = Local(text.cast());
    // SAFETY: the text ends with a zero and lives until `_text` goes.
    let length = (0..).take_while(|at| unsafe { *text.add(*at) } != 0).count();
    // SAFETY: as above.
    Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) }))
}

/// Changes who may use a window station, a desktop or a device: the account gets `rights` beside those that may already, or what it had is taken back.
pub fn let_use(object: HANDLE, kind: SE_OBJECT_TYPE, sid: &str, mode: ACCESS_MODE, rights: u32, what: &str) -> Result<(), String> {
    let told = |code: u32, step: &str| if code == 0 { Ok(()) } else { Err(format!("{what}, {step}: {}", std::io::Error::from_raw_os_error(code.cast_signed()))) };
    if object.is_null() {
        return Err(failed(what));
    }
    let who = exe_account_windows::sid(sid)?;
    let (mut before, mut about, mut after): (*mut ACL, PSECURITY_DESCRIPTOR, *mut ACL) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: the handle belongs to this process, and the pointers are to local values. `before` points into `about`.
    let code = unsafe { GetSecurityInfo(object, kind, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), &raw mut before, ptr::null_mut(), &raw mut about) };
    let _about = Local(about);
    told(code, "its rights")?;
    let mut entry = EXPLICIT_ACCESS_W { grfAccessPermissions: rights, grfAccessMode: mode, ..Default::default() };
    (entry.Trustee.TrusteeForm, entry.Trustee.ptstrName) = (TRUSTEE_IS_SID, who.0.cast());
    // SAFETY: one entry, whose number is whole and lives until the call returns.
    let code = unsafe { SetEntriesInAclW(1, &raw const entry, before, &raw mut after) };
    let _after = Local(after.cast());
    told(code, "the new rights")?;
    // SAFETY: the list was made by the call above.
    told(unsafe { SetSecurityInfo(object, kind, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), after, ptr::null()) }, "setting them")
}

fn station() -> HANDLE {
    // SAFETY: the handle needs no closing.
    unsafe { GetProcessWindowStation() }.cast()
}

/// The desktop of one program, which goes with it. The station forgets the account and the container then.
struct Desktop {
    handle: HDESK,
    /// With its station: `Service-0x0-...\\azci.job...`.
    name: String,
    let_in: Vec<String>,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: `make` opened it, and this value alone closes it.
        unsafe { CloseDesktop(self.handle) };
        for sid in &self.let_in {
            if let Err(why) = let_use(station(), SE_WINDOW_OBJECT, sid, REVOKE_ACCESS, 0, "the window station") {
                eprintln!("AzCI: {why}");
            }
        }
    }
}

impl Desktop {
    fn make(name: &str, who: [&str; 2]) -> Result<Desktop, String> {
        let called = wide(name);
        // SAFETY: the name ends with a zero, and null stands for the usual.
        let handle = unsafe { CreateDesktopW(called.as_ptr(), ptr::null(), ptr::null(), 0, GENERIC_ALL, ptr::null()) };
        if handle.is_null() {
            return Err(failed("a desktop for the program"));
        }
        let mut desktop = Desktop { handle, name: String::new(), let_in: Vec::new() };
        let (mut room, mut length) = ([0u16; 128], 0);
        // SAFETY: the room is as large as it is said to be. One place stays empty, so the text ends with a zero.
        if unsafe { GetUserObjectInformationW(station(), UOI_NAME, room.as_mut_ptr().cast(), 254, &raw mut length) } == 0 {
            return Err(failed("the name of the window station"));
        }
        desktop.name = format!("{}\\{name}", String::from_utf16_lossy(room.split(|unit| *unit == 0).next().unwrap_or(&[])));
        for sid in who {
            desktop.let_in.push(sid.to_string());
            let_use(station(), SE_WINDOW_OBJECT, sid, GRANT_ACCESS, ON_THE_STATION, "the window station")?;
            let_use(desktop.handle.cast(), SE_WINDOW_OBJECT, sid, GRANT_ACCESS, ON_THE_DESKTOP, "the desktop")?;
        }
        Ok(desktop)
    }
}

/// Starts a program under the account, still, and puts it into `object` before it runs.
fn start(account: &Account, object: &Held, desktop: &Desktop, program: &Path, line: &str, variables: &[(String, String)], folder: &Path, log: &fs::File) -> Result<Held, String> {
    let (name, password) = (wide(&account.name), Zeroizing::new(wide(account.password.as_str())));
    let (here, program, folder, mut line, block) = (wide("."), wide(program), wide(folder), wide(line), exe_words::block(variables));
    crate::own_process_windows::close_sign_in()?;
    let mut desktop = wide(&desktop.name);
    let nothing = fs::File::open("NUL").map_err(|e| format!("NUL: {e}"))?;
    for file in [log, &nothing] {
        // SAFETY: the handle is open while `file` lives.
        if unsafe { SetHandleInformation(file.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(failed("the handle of the log"));
        }
    }
    let about = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: desktop.as_mut_ptr(),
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
            // the container needs a place in the registry of the account
            LOGON_WITH_PROFILE,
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

/// Gives the account and the container the folders that the program writes, and not the folders above them. The program needs both.
fn hand_over(account: &Account, container: &str, folders: [&Path; 3]) -> Result<(), String> {
    for folder in folders {
        let done = Command::new("icacls").arg(folder).args(["/grant", &format!("*{}:(OI)(CI)M", account.sid), &format!("*{container}:(OI)(CI)M"), "/T", "/C", "/Q"]).stdin(Stdio::null()).output().map_err(|e| format!("icacls: {e}"))?;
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
    let person_asked = if plan.abilities.iter().any(|ability| ability.only_without_a_person()) {
        no_person()?;
        Some(Instant::now())
    } else {
        None
    };
    let alone = fsio::lock_file_for(&account_lock()?, FOR_A_LOOK)?.ok_or("another program of another machine runs here, and there is one at a time")?;
    // what an azci left that was killed goes, and this program gets a new account
    if exe_look_windows::left() == Left::Programs {
        return Err("whether a program of an earlier job still runs here is not known, or it could not be ended".to_string());
    }
    let (account, name) = (account()?, exe_container_windows::name_of(plan.job)?);
    let container = Container::of(&name)?.text()?;
    let (program, work) = (plain(&plan.program), plain(&plan.work));
    hand_over(&account, &container, [&work, &plain(&plan.home), &plain(&plan.tmp)])?;
    let (object, desktop) = (object(plan.most)?, Desktop::make(&name, [&account.sid, &container])?);
    let log = crate::private::append(&plan.log).map_err(|e| io_error(&plan.log, &e))?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut words = vec![exe_container_windows::FIRST.to_string(), name, desktop.name.clone(), work.display().to_string(), exe_container_windows::abilities_word(plan.abilities), program.display().to_string()];
    words.extend(plan.words.iter().cloned());
    let line = exe_words::line(&me.display().to_string(), &words)?;
    // the first process starts in a folder that is open to it: that of the system
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let program = start(&account, &object, &desktop, &me, &line, &variables(plan, &account), Path::new(&system), &log)?;
    Ok(Raised { object, program, _desktop: desktop, _alone: alone, person_asked })
}

/// The job object of a killed azci is gone with it. What stands in none is ended by the next program and by this.
pub fn end_of(_: &Path) -> Left {
    match account_lock().and_then(|lock| fsio::lock_file(&lock)) {
        Ok(Some(_alone)) => exe_look_windows::left(),
        // the program of another job runs: before it started, everything else under the account was ended
        Ok(None) => Left::Nothing,
        Err(why) => {
            eprintln!("AzCI: whether the program left something running is not known: {why}");
            Left::Programs
        }
    }
}

/// Removes a folder of a job, also what the program closed to azci.
pub fn remove(job: &Path, name: &str) -> Result<(), String> {
    exe_look_windows::remove(job, name)
}

/// How long the next program waits for the end of the look after the last one.
const FOR_A_LOOK: Duration = Duration::from_secs(70);

/// Held by the one that uses the account, for a program or for a sweep.
fn account_lock() -> Result<PathBuf, String> {
    Ok(crate::job::Store::default_root()?.join("exe-account.lock"))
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
            WAIT_TIMEOUT => {
                if self.person_asked.is_some_and(|asked| asked.elapsed() >= ASK_EVERY) {
                    if let Err(why) = no_person() {
                        return Ok(First::Over(why));
                    }
                    self.person_asked = Some(Instant::now());
                }
                Ok(First::Runs)
            }
            // the 32 bits as they are: a crash is a large number (0xC0000005), and 0 is 0 only
            WAIT_OBJECT_0 => Ok(match code(&self.program)? {
                exe_container_windows::NOT_STARTED => First::NotStarted("the lines above say why".to_string()),
                exe_container_windows::TOO_MUCH_OPEN => First::Over(format!("it had more than {} things open", exe_container_windows::MOST_OPEN)),
                code => First::Code(code.cast_signed()),
            }),
            _ => Err(failed("waiting for the program")),
        }
    }

    /// Ends the job object, and has the system look for what stands in none.
    pub fn end(self) -> Left {
        // SAFETY: the handle is open.
        let ended = unsafe { TerminateJobObject(self.object.0, ENDED) } != 0;
        let left = exe_look_windows::left();
        if ended && self.stands_empty() { left } else { Left::Programs }
    }

    /// Whether Windows counts no process in the job object any more.
    fn stands_empty(&self) -> bool {
        let mut count = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the struct is the one of its class, with its size, and lives until the call returns.
        let asked = unsafe { QueryInformationJobObject(self.object.0, JobObjectBasicAccountingInformation, (&raw mut count).cast(), size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32, ptr::null_mut()) };
        asked != 0 && count.ActiveProcesses == 0
    }
}
