//! The walls of one program on Windows, apart from what the runner knows of apps: a container, a job object and the switches of the process.
//!
//! - the container is an AppContainer without any capability: the program opens only what names its container or every container (the programs of Windows
//!   itself), it reaches no network, also none of this machine, and it can neither read nor end the other processes of its account;
//! - the job object holds the memory and lets one process run. It ends with its last handle, so also when the runner is killed;
//! - the switches: no process of its own, no win32k, no library from another machine, no foreign library that Windows would load into it;
//! - of the handles of the runner it gets those that are named and no other one.
//!
//! What Linux has and Windows has not: a list of the system calls that a program may make.

#![allow(unsafe_code)]

use std::{
    ffi::{c_void, OsStr},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr,
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::{LocalFree, RtlNtStatusToDosError, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::{
        Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W, GRANT_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID},
        FreeSid,
        Isolation::DeriveAppContainerSidFromAppContainerName,
        ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR, PSID, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    },
    Storage::FileSystem::{DELETE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE},
    System::{
        JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::{
            CreateProcessAsUserW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess, InitializeProcThreadAttributeList, OpenProcessToken, UpdateProcThreadAttribute,
            WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
        },
    },
};

/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`.
const NO_CHILD: u32 = 1;
/// The switches of `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`, each "always on": data is no code and the heap ends the process when it is damaged; addresses are
/// random (bottom up, with high entropy); a wrong handle ends the process; no win32k; no extension points; no fonts of the program;
/// no image from another machine, none that a low program wrote, and those of Windows first. Not among them: "no code of its own", because the engine makes code.
pub const SWITCHES: u64 = 0x01 | 0x04 | 1 << 12 | 1 << 16 | 1 << 20 | 1 << 24 | 1 << 28 | 1 << 32 | 1 << 48 | 1 << 52 | 1 << 56 | 1 << 60;
/// The exit code of a program that the runner ended.
pub const ENDED: u32 = 0x4000_0001;

fn failed(what: &str) -> String {
    format!("{what}: {}", io::Error::last_os_error())
}

fn told(code: u32, what: &str) -> Result<(), String> {
    if code == 0 { Ok(()) } else { Err(format!("{what}: {}", io::Error::from_raw_os_error(code.cast_signed()))) }
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// A handle that a call of Windows made.
fn own(handle: HANDLE, what: &str) -> Result<OwnedHandle, String> {
    // SAFETY: the call that made it says that it is open, and nothing else closes it.
    if handle.is_null() { Err(failed(what)) } else { Ok(unsafe { OwnedHandle::from_raw_handle(handle) }) }
}

/// Memory of Windows that is given back when it goes.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: a call of Windows gave it out, and null is taken too.
        unsafe { LocalFree(self.0) };
    }
}

/// The number of a container, which stands in the lists of rights. It comes from the name alone, on every machine the same.
pub struct Container(PSID);

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: Windows gave it out in `of`, and nothing else gives it back.
        unsafe { FreeSid(self.0) };
    }
}

/// What a program may do with a folder and all that is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    /// Read, and start as a program.
    Read,
    Write,
}

impl Container {
    /// # Errors
    ///
    /// A name of more than 64 characters, or one with characters that Windows does not take.
    pub fn of(name: &str) -> Result<Container, String> {
        let (wide_name, mut made) = (wide(name), ptr::null_mut());
        // SAFETY: the name ends with a zero, and the pointer is to a local value.
        let code = unsafe { DeriveAppContainerSidFromAppContainerName(wide_name.as_ptr(), &raw mut made) };
        if code < 0 || made.is_null() { Err(format!("the name of the container {name}: {code:#x}")) } else { Ok(Container(made)) }
    }

    /// `S-1-15-2-...`
    ///
    /// # Errors
    ///
    /// The one of Windows.
    pub fn text(&self) -> Result<String, String> {
        let mut text = ptr::null_mut();
        // SAFETY: the number is a whole one, and the pointer is to a local value.
        if unsafe { ConvertSidToStringSidW(self.0, &raw mut text) } == 0 {
            return Err(failed("the number of the container"));
        }
        let _text = Local(text.cast());
        // SAFETY: the text ends with a zero and lives until `_text` goes.
        let length = (0..).take_while(|at| unsafe { *text.add(*at) } != 0).count();
        // SAFETY: as above.
        Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) }))
    }

    /// Names the container in the list of rights of `path`, beside those that stand there. What is in a folder, also later, takes it over.
    ///
    /// # Errors
    ///
    /// The one of Windows, with the path.
    pub fn may(&self, right: Right, path: &Path) -> Result<(), String> {
        let (name, what) = (wide(path), path.display().to_string());
        let (mut before, mut about, mut after): (*mut ACL, PSECURITY_DESCRIPTOR, *mut ACL) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
        // SAFETY: the name ends with a zero, and the pointers are to local values. `before` points into `about`.
        let code = unsafe { GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), &raw mut before, ptr::null_mut(), &raw mut about) };
        let _about = Local(about);
        told(code, &format!("the rights of {what}"))?;
        let rights = match right {
            Right::Read => FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            Right::Write => FILE_GENERIC_READ | FILE_GENERIC_EXECUTE | FILE_GENERIC_WRITE | DELETE,
        };
        let mut entry = EXPLICIT_ACCESS_W { grfAccessPermissions: rights, grfAccessMode: GRANT_ACCESS, grfInheritance: if path.is_dir() { CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE } else { 0 }, ..Default::default() };
        (entry.Trustee.TrusteeForm, entry.Trustee.ptstrName) = (TRUSTEE_IS_SID, self.0.cast());
        // SAFETY: one entry, whose number is whole and lives until the call returns.
        let code = unsafe { SetEntriesInAclW(1, &raw const entry, before, &raw mut after) };
        let _after = Local(after.cast());
        told(code, &format!("the new rights of {what}"))?;
        // SAFETY: the name ends with a zero, and the list was made by the call above.
        told(unsafe { SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), after, ptr::null()) }, &format!("to set the rights of {what}"))
    }
}

/// `NtCreateLowBoxToken` stands in no header. The documented way to start a program in a container wants a profile folder of the account, which the account of
/// a service has not.
type LowBox = unsafe extern "system" fn(*mut HANDLE, HANDLE, u32, *const c_void, PSID, u32, *const c_void, u32, *const HANDLE) -> i32;

fn low_box() -> Result<LowBox, String> {
    let library = wide("ntdll.dll");
    // SAFETY: ntdll is in every process, and both names end with a zero.
    let found = unsafe { GetProcAddress(GetModuleHandleW(library.as_ptr()), c"NtCreateLowBoxToken".as_ptr().cast()) }.ok_or("this Windows makes no containers")?;
    // SAFETY: the function has these arguments since Windows 8.
    Ok(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, LowBox>(found) })
}

/// The rights of this process, closed into the container.
fn token(container: &Container) -> Result<OwnedHandle, String> {
    // every right that the kind of thing has
    const ALL: u32 = 0x000F_01FF;
    let (mut mine, mut made): (HANDLE, HANDLE) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: the handle of this process needs no closing, and the pointer is to a local value.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &raw mut mine) } == 0 {
        return Err(failed("the rights of this process"));
    }
    let (mine, make) = (own(mine, "the rights of this process")?, low_box()?);
    // SAFETY: no name, no capability and no handle is given, and the pointers are to values that live until the call returns.
    let status = unsafe { make(&raw mut made, mine.as_raw_handle(), ALL, ptr::null(), container.0, 0, ptr::null(), 0, ptr::null()) };
    if status < 0 {
        // SAFETY: the call takes a number.
        return told(unsafe { RtlNtStatusToDosError(status) }.max(1), "the container").and(Err(String::new()));
    }
    own(made, "the container")
}

/// The list of what a new process gets besides its command line. The values that it names have to live as long as it does.
struct Attributes(Vec<usize>);

impl Attributes {
    fn of(count: u32) -> Result<Attributes, String> {
        let mut size = 0;
        // SAFETY: the first call only says the size.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &raw mut size) };
        let mut list = Attributes(vec![0; size.div_ceil(size_of::<usize>())]);
        // SAFETY: the room is as large as Windows wants it.
        if unsafe { InitializeProcThreadAttributeList(list.pointer(), count, 0, &raw mut size) } == 0 {
            // `Drop` is for a list that was begun
            std::mem::forget(list);
            return Err(failed("the list for the new process"));
        }
        Ok(list)
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// `value` lives until the process was made.
    fn add<T>(&mut self, which: u32, value: &[T], what: &str) -> Result<(), String> {
        // SAFETY: the list was begun, and the size is that of the value.
        if unsafe { UpdateProcThreadAttribute(self.pointer(), 0, which as usize, value.as_ptr().cast(), size_of_val(value), ptr::null_mut(), ptr::null()) } == 0 { Err(failed(what)) } else { Ok(()) }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was begun in `of`.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

/// A program to start behind the walls.
pub struct Start<'a> {
    pub container: &'a Container,
    pub program: &'a Path,
    /// The whole command line, with the name of the program first, as Windows wants it: the words are quoted already.
    pub line: &'a str,
    /// All of its variables; it gets none of the runner.
    pub env: &'a [(String, String)],
    pub folder: &'a Path,
    /// Input, output and errors.
    pub standard: [BorrowedHandle<'a>; 3],
    /// The other handles that it gets, under the same numbers.
    pub handles: &'a [BorrowedHandle<'a>],
    /// The most memory of the job, in bytes.
    pub memory: u64,
    /// [`SWITCHES`], or fewer for a program that does not start with all of them.
    pub switches: u64,
}

/// A running program. It ends when this goes.
pub struct Child {
    process: OwnedHandle,
    job: OwnedHandle,
}

fn job(memory: u64) -> Result<OwnedHandle, String> {
    // SAFETY: both pointers may be null.
    let job = own(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) }, "the job object")?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.JobMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
    // SAFETY: the struct is the one of its class, with its own size, and lives until the call returns.
    let set = unsafe { SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) };
    if set == 0 { Err(failed("the limits of the job object")) } else { Ok(job) }
}

/// The variables as Windows wants them: in the order of their names, each with a zero, and one more zero.
fn block(env: &[(String, String)]) -> Result<Vec<u16>, String> {
    let mut env: Vec<_> = env.iter().collect();
    env.sort_by_key(|(name, _)| name.to_uppercase());
    let mut block = Vec::new();
    for (name, value) in env {
        if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
            return Err(format!("the variable {name:?} cannot be given to a program on Windows"));
        }
        block.extend(wide(format!("{name}={value}")));
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

impl Start<'_> {
    /// Starts the program. It never runs outside of its walls: container, job object and switches are there when Windows makes the process.
    ///
    /// # Errors
    ///
    /// The wall that cannot be built. No program runs then.
    pub fn run(&self) -> Result<Child, String> {
        let (token, job) = (token(self.container)?, job(self.memory)?);
        let handles: Vec<HANDLE> = self.standard.iter().chain(self.handles).map(AsRawHandle::as_raw_handle).collect();
        let mut named: Vec<HANDLE> = Vec::new();
        for handle in &handles {
            if !named.contains(handle) {
                // SAFETY: the handle is open as long as it is borrowed.
                if unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
                    return Err(failed("a handle for the program"));
                }
                named.push(*handle);
            }
        }
        let jobs = [job.as_raw_handle()];
        let mut list = Attributes::of(4)?;
        list.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &named, "the handles of the program")?;
        list.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs, "the job object of the program")?;
        list.add(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &[NO_CHILD], "no process of the program's own")?;
        list.add(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &[self.switches], "the switches of the program")?;
        let about = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW { cb: size_of::<STARTUPINFOEXW>() as u32, dwFlags: STARTF_USESTDHANDLES, hStdInput: handles[0], hStdOutput: handles[1], hStdError: handles[2], ..Default::default() },
            lpAttributeList: list.pointer(),
        };
        let (program, mut line, folder, block) = (wide(self.program), wide(self.line), wide(self.folder), block(self.env)?);
        let mut made = PROCESS_INFORMATION::default();
        // SAFETY: every text ends with a zero, the line may be written to, the block ends with two zeros, and all that the list names lives until the call
        // returns.
        let done = unsafe {
            CreateProcessAsUserW(
                token.as_raw_handle(),
                program.as_ptr(),
                line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                // without a console: one is a process of its own, which the job object does not let in, and no program starts then
                DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                block.as_ptr().cast(),
                folder.as_ptr(),
                (&raw const about).cast(),
                &raw mut made,
            )
        };
        let why = failed("the program in its container");
        for handle in &named {
            // SAFETY: as above. Another start gets its own list, so this only closes the way for a start that has none.
            unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT, 0) };
        }
        if done == 0 {
            return Err(why);
        }
        let _thread = own(made.hThread, "the program in its container")?;
        Ok(Child { process: own(made.hProcess, "the program in its container")?, job })
    }
}

impl Child {
    /// The exit code, or `None` when the program still runs after `most`.
    ///
    /// # Errors
    ///
    /// The one of Windows.
    pub fn wait(&self, most: Duration) -> Result<Option<u32>, String> {
        let (most, mut code) = (u32::try_from(most.as_millis()).unwrap_or(u32::MAX - 1), 0);
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), most) } {
            WAIT_TIMEOUT => Ok(None),
            // SAFETY: the handle is open, and the number lives until the call returns.
            WAIT_OBJECT_0 if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &raw mut code) } != 0 => Ok(Some(code)),
            _ => Err(failed("waiting for the program")),
        }
    }

    /// Ends the program, whatever it does.
    ///
    /// # Errors
    ///
    /// The one of Windows.
    pub fn end(&self) -> Result<(), String> {
        // SAFETY: the handle is open.
        if unsafe { TerminateJobObject(self.job.as_raw_handle(), ENDED) } == 0 { Err(failed("the end of the program")) } else { Ok(()) }
    }
}
