//! The container of one program of another machine: an AppContainer of Windows in its strict form, as browsers use it for a page.
//!
//! What it closes, each tried on Windows Server 2025 where the account alone left it open:
//! - files: the program writes only in the folders that name its container. An account alone may write in `C:\ProgramData`, `C:\Windows\Temp` and others;
//! - the network, also where Windows itself connects for a program: shares of this machine and of others, name lookups, pings;
//! - WMI and the task scheduler, which start a process outside the job object;
//! - the other processes of its own account: they stand higher, so it can neither end nor write to them. It sees none in the list either.
//!
//! The strict form means that it opens only what names its container or is open to all strict ones, such as the libraries of the system. What it may do
//! beside that is the list `MAY`, and for a program whose sender asked for more also the list of that ability.
//!
//! Only a process of the account can put a program of that account into a container, so the service starts azci itself there (`first`), and that one makes the
//! container, starts the program in it, counts what it has open and ends with its exit code.

use std::ptr;

use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::{
        Authorization::{GRANT_ACCESS, REVOKE_ACCESS, SE_KERNEL_OBJECT},
        FreeSid,
        Isolation::{CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName, GetAppContainerFolderPath},
        PSID, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
    },
    Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE, READ_CONTROL, WRITE_DAC},
    System::{
        Com::CoTaskMemFree,
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        JobObjects::{JobObjectBasicProcessIdList, QueryInformationJobObject},
        Threading::{
            CreateProcessW, GetExitCodeProcess, GetProcessHandleCount, InitializeProcThreadAttributeList, OpenProcess, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW,
            EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
        },
    },
};

use crate::{
    exe_account_windows,
    exe_ask::Ability,
    exe_jail_windows::{failed, let_use, text_of, wide, Held},
    exe_words,
};

/// `azci __exe-first CONTAINER DESKTOP FOLDER ABILITIES PROGRAM WORDS...`
pub const FIRST: &str = "__exe-first";
/// The exit code of a first process whose program never ran; why stands in the log.
pub const NOT_STARTED: u32 = 0xE0A2_C1F1;
/// The exit code of a first process whose program had more than [`MOST_OPEN`] things open.
pub const TOO_MUCH_OPEN: u32 = 0xE0A2_C1F2;

/// The name of the container of a job. The code of a job is random.
pub fn name_of(job: &std::path::Path) -> Result<String, String> {
    let code = job.file_name().and_then(|name| name.to_str()).ok_or("the job has no code")?;
    Ok(format!("azci.job.{code}"))
}

/// The number of a container, which stands in the lists of rights.
pub struct Container(PSID);

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: Windows gave it out in `of`, and this value alone gives it back.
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

/// What a program may do beside the little that every strict container may, each as the number that it has on every Windows. This is the whole list: something
/// new that a later Windows offers stays closed until somebody adds it here.
const MAY: [&str; 2] = [
    // registryRead: reads the registry where every user may. Without it no program in the container starts another one (error 5).
    "S-1-15-3-1024-1065365936-1281604716-3511738428-1654721687-432734479-3232135806-4053264122-3456934681",
    NUL,
];
/// An ability that azci made up (`azciNul`), so that only its programs have it. The device NUL lets it in, see [`open_nul`].
const NUL: &str = "S-1-15-3-1024-1588536300-1761653-3718869012-3112387444-2869854640-2285936115-2681692985-2674119414";
/// With `--ability dotnet`.
const DOTNET: [&str; 2] = [
    // lpacCom: starts COM in its own process. Without it each thread of the pool of .NET ends at once, and PowerShell waits forever.
    // A service of COM has its own list of who may start it, and those lists decide what a program with this ability reaches; asks_windows.c asks them.
    "S-1-15-3-1024-2405443489-874036122-4286035555-1823921565-1746547431-2453885448-3625952902-991631256",
    // lpacInstrumentation: registers its own records for the tools that look at programs. Without it PowerShell ends with an error of its class PSEtwLog.
    "S-1-15-3-1024-3153509613-960666767-3724611135-2725662640-12138253-543910227-1950414635-4190290187",
];

/// The abilities as one word for the first process: `dotnet`, or `-` for none.
pub fn abilities_word(abilities: &[Ability]) -> String {
    if abilities.is_empty() { "-".to_string() } else { abilities.iter().map(|ability| ability.word()).collect::<Vec<_>>().join(",") }
}

fn numbers_of(word: &str) -> Result<Vec<&'static str>, String> {
    let mut all = MAY.to_vec();
    for one in word.split(',').filter(|one| *one != "-") {
        match Ability::of(one).ok_or("azci starts this by itself")? {
            Ability::DotNet => all.extend(DOTNET),
        }
    }
    Ok(all)
}

/// Lets the programs of azci use the device NUL, or takes that back. Windows lets every account use it and no container, so `echo x> nul` ended with
/// "Access is denied". The entry names the ability [`NUL`] alone: other containers of the machine stay as they are. Windows forgets it at a restart, so
/// the look before each program makes it again. Only an administrator or the system can do this.
pub fn open_nul(open: bool) -> Result<(), String> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    let nul = std::fs::OpenOptions::new().access_mode(READ_CONTROL | WRITE_DAC).open(r"\\.\NUL").map_err(|e| format!("the device NUL: {e}"))?;
    let mode = if open { GRANT_ACCESS } else { REVOKE_ACCESS };
    let_use(nul.as_raw_handle(), SE_KERNEL_OBJECT, NUL, mode, FILE_GENERIC_READ | FILE_GENERIC_WRITE, "the device NUL")
}

const SE_GROUP_ENABLED: u32 = 4;

/// How often the first process counts what the program has open.
const LOOK_MS: u32 = 250;
/// How much all processes of a program have open together. Windows has no limit for that, and what is open takes memory of the system itself.
pub const MOST_OPEN: u32 = 200_000;

/// What the program may not do even where the container would let it, as the numbers of Windows: no code of others through windows and keyboards, no fonts from
/// files (they are read in the kernel), and no programs from shares.
const NOT_EVEN: u64 = (1 << 32) | (1 << 48) | (1 << 52);

/// The attributes of a start, with all that they point to.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> Result<Attributes, String> {
        let mut size = 0;
        // SAFETY: asked without a list, the call says how large it has to be.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &raw mut size) };
        let mut list = Attributes(vec![0; size.div_ceil(size_of::<usize>())]);
        // SAFETY: the room is as large as the call asked for.
        if unsafe { InitializeProcThreadAttributeList(list.at(), count, 0, &raw mut size) } == 0 { Err(failed("the way to start a program")) } else { Ok(list) }
    }

    fn at(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// `value` has to live until the program is started.
    fn set<T: ?Sized>(&mut self, which: u32, value: &T) -> Result<(), String> {
        // SAFETY: the list was made for as many as are set, and the size is the one of the value.
        let done = unsafe { UpdateProcThreadAttribute(self.at(), 0, which as usize, ptr::from_ref(value).cast(), size_of_val(value), ptr::null_mut(), ptr::null()) };
        if done == 0 { Err(failed(&format!("the way to start a program, {which:#x}"))) } else { Ok(()) }
    }
}

/// Starts the program in its container, waits for it and ends with its exit code.
pub fn first(args: &[String]) -> ! {
    let code = run(args).unwrap_or_else(|why| {
        eprintln!("AzCI: {why}");
        NOT_STARTED
    });
    std::process::exit(code.cast_signed())
}

/// Makes the container known to Windows. The account was made for this program, so a container with this name that is there already is a sign of a mix-up, and the start ends.
fn make(name: &str) -> Result<Container, String> {
    let (wide_name, mut made) = (wide(name), ptr::null_mut());
    // SAFETY: the texts end with a zero, no capability is given, and the pointer is to a local value.
    let code = unsafe { CreateAppContainerProfile(wide_name.as_ptr(), wide_name.as_ptr(), wide_name.as_ptr(), ptr::null(), 0, &raw mut made) };
    if code < 0 || made.is_null() {
        return Err(format!("the container: {code:#x}"));
    }
    let container = Container(made);
    // Windows gives it a folder below the one of the account, and azci does not count what is written there. The program has the folders of its job
    let (number, mut path) = (wide(container.text()?), ptr::null_mut());
    // SAFETY: the text ends with a zero, and the pointer is to a local value.
    let code = unsafe { GetAppContainerFolderPath(number.as_ptr(), &raw mut path) };
    if code < 0 || path.is_null() {
        return Err(format!("the folder of the container: {code:#x}"));
    }
    // SAFETY: the text ends with a zero.
    let length = (0..).take_while(|at| unsafe { *path.add(*at) } != 0).count();
    // SAFETY: as above.
    let folder = std::path::PathBuf::from(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(path, length) }));
    // SAFETY: the call gave the text out this way.
    unsafe { CoTaskMemFree(path.cast()) };
    let folder = folder.parent().ok_or("the folder of the container has none above it")?;
    std::fs::remove_dir_all(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
    // When a program starts in a container, Windows changes its TEMP and LOCALAPPDATA to folders below the LOCALAPPDATA it is given, here
    // `own\home\Packages\azci.job.x\AC\Temp`, and makes neither. They lie in the folder of the job, so they are counted and go with it
    let local = std::env::var_os("LOCALAPPDATA").ok_or("the program was given no LOCALAPPDATA")?;
    let temp = std::path::Path::new(&local).join("Packages").join(name).join("AC").join("Temp");
    std::fs::create_dir_all(&temp).map_err(|e| crate::fsio::io_error(&temp, &e))?;
    Ok(container)
}

fn run(args: &[String]) -> Result<u32, String> {
    let [name, desktop, folder, abilities, program, words @ ..] = args else { return Err("azci starts this by itself".to_string()) };
    let container = make(name)?;
    let (mut line, program, folder, mut desktop) = (wide(exe_words::line(program, words)?), wide(program), wide(folder), wide(desktop));
    // SAFETY: the calls take a number.
    let [input, output, error] = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|which| unsafe { GetStdHandle(which) });
    // each one once, or Windows takes none of them
    let mut handles = vec![input, output, error];
    handles.sort_unstable();
    handles.dedup();
    let may = numbers_of(abilities)?.into_iter().map(|number| exe_account_windows::sid(number)).collect::<Result<Vec<_>, String>>()?;
    let mut has: Vec<SID_AND_ATTRIBUTES> = may.iter().map(|number| SID_AND_ATTRIBUTES { Sid: number.0, Attributes: SE_GROUP_ENABLED }).collect();
    let capabilities = SECURITY_CAPABILITIES { AppContainerSid: container.0, CapabilityCount: has.len() as u32, Capabilities: has.as_mut_ptr(), Reserved: 0 };
    let mut attributes = Attributes::new(4)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities)?;
    // not what every program in a container may open, only what is open to all of them by name
    attributes.set(PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY, &1u32)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles.as_slice())?;
    attributes.set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &NOT_EVEN)?;
    let mut about = STARTUPINFOEXW { lpAttributeList: attributes.at(), ..Default::default() };
    about.StartupInfo = STARTUPINFOW { cb: size_of::<STARTUPINFOEXW>() as u32, lpDesktop: desktop.as_mut_ptr(), dwFlags: STARTF_USESTDHANDLES, hStdInput: input, hStdOutput: output, hStdError: error, ..Default::default() };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: every text ends with a zero, the line may be written to, and all of them and the attributes live until the call returns. The program gets the
    // variables of this process, which are its own already, and stands in the same job object.
    let done = unsafe {
        CreateProcessW(program.as_ptr(), line.as_mut_ptr(), ptr::null(), ptr::null(), 1, CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT, ptr::null(), folder.as_ptr(), (&raw const about).cast(), &raw mut made)
    };
    if done == 0 {
        return Err(failed("the program in its container"));
    }
    let (process, _thread, mut code) = (Held(made.hProcess), Held(made.hThread), 0);
    loop {
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(process.0, LOOK_MS) } {
            WAIT_OBJECT_0 => break,
            WAIT_TIMEOUT if open_in_the_job()? > MOST_OPEN => {
                // the service ends everything when this process has ended
                return Ok(TOO_MUCH_OPEN);
            }
            WAIT_TIMEOUT => {}
            _ => return Err(failed("the end of the program")),
        }
    }
    // SAFETY: the handle is open, and the number lives until the call returns.
    if unsafe { GetExitCodeProcess(process.0, &raw mut code) } == 0 { Err(failed("the end of the program")) } else { Ok(code) }
}

/// How much the processes of the job have open together.
fn open_in_the_job() -> Result<u32, String> {
    // two counts of 4 bytes, and then the processes
    let mut room = [0usize; 1 + 1024];
    // SAFETY: the room is as large as it is said to be, and null stands for the job of this process.
    if unsafe { QueryInformationJobObject(ptr::null_mut(), JobObjectBasicProcessIdList, room.as_mut_ptr().cast(), size_of_val(&room) as u32, ptr::null_mut()) } == 0 {
        return Err(failed("the processes of the job"));
    }
    let listed = (room[0] >> 32).min(1024);
    let mut sum = 0u32;
    for id in &room[1..=listed] {
        // SAFETY: the call takes three numbers.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *id as u32) };
        // null: it has ended since
        if !process.is_null() {
            let (process, mut count) = (Held(process), 0);
            // SAFETY: the handle is open, and the pointer is to a local value.
            if unsafe { GetProcessHandleCount(process.0, &raw mut count) } != 0 {
                sum = sum.saturating_add(count);
            }
        }
    }
    Ok(sum)
}

#[cfg(test)]
#[path = "exe_container_windows_test.rs"]
mod tests;
