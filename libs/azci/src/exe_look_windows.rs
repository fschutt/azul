//! What still runs under the account of the programs, seen by the system itself.
//!
//! The service has no rights over other accounts, so Windows does not tell it whose a process is, and a process of the account can hide from everybody of
//! its own account or end the one that looks. So the set-up makes a second task, `azci-look`, which runs as SYSTEM. The service may start it, but not
//! choose what it does. It ends every process of the accounts that programs had until none is left, removes the folders that a job closed to the service, removes those
//! accounts, makes a new one for the next program (`exe_account_windows`), and writes what it found into `Azlin\look\last`, a file that only the system writes. An answer that does not come, that is old or that cannot be read is no answer: something may be left.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_SUCCESS, LUID},
    Security::{
        AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeValueW, TokenUser, SE_BACKUP_NAME, SE_DEBUG_NAME, SE_PRIVILEGE_ENABLED, SE_RESTORE_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        TOKEN_QUERY, TOKEN_USER,
    },
    System::{
        RemoteDesktop::{WTSEnumerateProcessesExW, WTSFreeMemoryExW, WTSTypeProcessInfoLevel0, WTS_PROCESS_INFOW},
        SystemInformation::GetTickCount64,
        Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE},
    },
};

use crate::{
    exe_account_windows::{self, Ours},
    exe_container_windows,
    exe_jail_windows::{failed, text_of, Held, ENDED},
    exe_net_windows,
    fsio::{self, io_error},
    own_end::Left,
    step_read,
};

/// `azci __exe-look`, the whole of what the task does.
pub const VERB: &str = "__exe-look";
/// Beside the answer: why it is not a good one.
const WHY: &str = "why";
const TASK: &str = "azci-look";
/// In the folder of a job: names in it that the service could not remove.
const CLOSED: &str = "closed";
/// The names of folders that the system removes for the service, and no others.
const MAY_GO: [&str; 2] = ["spent", "own"];
const WAIT: Duration = Duration::from_secs(60);
const EVERY_SESSION: u32 = 0xFFFF_FFFE;

/// What the system found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    Something,
}

impl Found {
    fn word(self) -> &'static str {
        match self {
            Found::Nothing => "nothing",
            Found::Something => "something",
        }
    }

    fn of(word: &str) -> Option<Found> {
        [Found::Nothing, Found::Something].into_iter().find(|found| found.word() == word)
    }
}

fn since_start() -> u64 {
    // SAFETY: the call has no arguments.
    unsafe { GetTickCount64() }
}

/// `%ProgramData%\Azlin`, by the program that runs: `Azlin\bin\azci.exe`. No variable has a say in it.
fn root() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let bin = me.parent().filter(|bin| bin.ends_with("bin")).ok_or("azci was not set up as a server here")?;
    Ok(bin.parent().ok_or("a program without a folder")?.to_path_buf())
}

/// Where the answers of the system stand, and the account of the next program.
pub fn folder() -> Result<PathBuf, String> {
    Ok(root()?.join("look"))
}

/// Reads an answer: when the look began, in milliseconds since the start of the machine, and what it found.
fn read(text: &str) -> Option<(u64, Found)> {
    let (began, word) = text.trim().split_once(' ')?;
    Some((began.parse().ok()?, Found::of(word)?))
}

/// Has the system end every program of the account and look for what is left.
pub fn left() -> Left {
    match asked() {
        Ok(Found::Nothing) => Left::Nothing,
        Ok(Found::Something) => {
            let why = folder().and_then(|look| fsio::read_text_capped(&look.join(WHY), 4096)).unwrap_or_else(|_| "no reason was written".to_string());
            eprintln!("AzCI: the clean-up after a program did not end well: {}", why.trim());
            Left::Programs
        }
        Err(why) => {
            eprintln!("AzCI: whether the program left something running is not known: {why}");
            Left::Programs
        }
    }
}

fn asked() -> Result<Found, String> {
    let file = root()?.join("look").join("last");
    let answer = || fsio::read_text_capped(&file, 100).ok();
    // the count of the machine begins again with it: an answer from before a restart can have a larger number
    let old = answer();
    let (from, began) = (since_start(), Instant::now());
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).ok_or("the variable SystemRoot is not set")?.join("System32");
    let mut started: Option<Instant> = None;
    loop {
        if let Some((_, found)) = answer().filter(|text| Some(text) != old.as_ref()).and_then(|text| read(&text)).filter(|(began, _)| *began >= from) {
            return Ok(found);
        }
        if began.elapsed() > WAIT {
            return Err(format!("the task {TASK} gave no answer in {} seconds", WAIT.as_secs()));
        }
        // a look that began before the question is no answer, so the task starts again after it
        if started.is_none_or(|at| at.elapsed() > Duration::from_secs(3)) {
            let run = Command::new(system.join("schtasks.exe")).args(["/run", "/tn", TASK]).current_dir(&system).stdin(Stdio::null()).output().map_err(|e| format!("schtasks: {e}"))?;
            if !run.status.success() {
                return Err(format!("the task {TASK} does not start: {}", String::from_utf8_lossy(&run.stderr).trim()));
            }
            started = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Removes a folder of a job; what the program closed to the service goes with the help of the system.
pub fn remove(job: &Path, name: &str) -> Result<(), String> {
    let Err(why) = step_read::remove_below(job, name) else { return Ok(()) };
    let note = job.join(CLOSED);
    crate::private::write(&note, "").map_err(|e| io_error(&note, &e))?;
    let looked = asked();
    // drop: a note that stays makes the next look remove what is gone already
    let _ = fs::remove_file(&note);
    looked?;
    match fs::symlink_metadata(job.join(name)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(why),
    }
}

/// `azci __exe-look`, as SYSTEM: what is left of the last program goes, and the next one gets an account of its own.
pub fn command(args: &[String]) -> Result<u8, String> {
    let [] = args else { return Err("the task of azci starts this".to_string()) };
    let root = root()?;
    let began = since_start();
    for name in [SE_DEBUG_NAME, SE_BACKUP_NAME, SE_RESTORE_NAME] {
        lend(name)?;
    }
    let found = match renew(&root) {
        Ok(()) => Found::Nothing,
        Err(why) => {
            // the task has no window: the service shows this file
            fsio::write_whole(&root.join("look").join(WHY), &why)?;
            Found::Something
        }
    };
    fsio::write_whole(&root.join("look").join("last"), format!("{began} {}\n", found.word()))?;
    Ok(0)
}

fn renew(root: &Path) -> Result<(), String> {
    let old = exe_account_windows::all()?;
    let until = Instant::now() + Duration::from_secs(20);
    while end_all(&old)? > 0 {
        if Instant::now() > until {
            return Err("a program does not end, or a process has no account that Windows names".to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    clear(&root.join("azci").join("jobs"));
    for account in &old {
        exe_account_windows::remove(account)?;
    }
    exe_container_windows::open_nul(true)?;
    let (new, password) = exe_account_windows::make()?;
    // closed before anybody knows its password
    exe_net_windows::off(&new.sid)?;
    exe_account_windows::hand_over(&root.join("look"), &new, &password)
}

/// Removes in every job that has the note what its program had. The service writes these folders, so everything goes through open folders and by fixed names.
fn clear(jobs: &Path) {
    let Ok(Ok(all)) = step_read::below(jobs, "").map(|stands| match stands {
        step_read::Stands::Folder(folder) => folder.names(),
        _ => Err("no folder".to_string()),
    }) else {
        return;
    };
    for job in all.iter().filter_map(|name| name.to_str()) {
        if matches!(step_read::below(jobs, &format!("{job}/{CLOSED}")), Ok(step_read::Stands::File(_))) {
            for name in MAY_GO {
                // drop: the service sees that the folder is still there, and says so
                let _ = step_read::remove_below(jobs, &format!("{job}/{name}"));
            }
        }
    }
}

/// Lets this process use a right that SYSTEM has and that sleeps.
fn lend(name: windows_sys::core::PCWSTR) -> Result<(), String> {
    let (mut token, mut which) = (ptr::null_mut(), LUID::default());
    // SAFETY: the handle of this process needs no closing, and the pointers are to local values.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(failed("the rights of the system"));
    }
    let token = Held(token);
    // SAFETY: the name is one of Windows and ends with a zero.
    if unsafe { LookupPrivilegeValueW(ptr::null(), name, &raw mut which) } == 0 {
        return Err(failed("a right of the system"));
    }
    let mut on = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
    on.Privileges[0].Luid = which;
    on.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    // SAFETY: the struct lives until the call returns. The call also succeeds when the right was not given, so the last error is asked as well.
    let done = unsafe { AdjustTokenPrivileges(token.0, 0, &raw const on, 0, ptr::null_mut(), ptr::null_mut()) != 0 && GetLastError() == ERROR_SUCCESS };
    if done { Ok(()) } else { Err(failed("only the system may look")) }
}

fn account_of(process: &Held) -> Result<String, String> {
    let mut token = ptr::null_mut();
    // SAFETY: the handle is open, and the pointer is to a local value.
    if unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(failed("the account of a process"));
    }
    // numbers of 8 bytes: the answer begins with a pointer
    let (token, mut room, mut length) = (Held(token), [0u64; 32], 0);
    // SAFETY: the room is as large as it is said to be.
    if unsafe { GetTokenInformation(token.0, TokenUser, room.as_mut_ptr().cast(), size_of_val(&room) as u32, &raw mut length) } == 0 {
        return Err(failed("the account of a process"));
    }
    // SAFETY: the call filled the room with this struct, whose number points into the room.
    text_of(unsafe { (*room.as_ptr().cast::<TOKEN_USER>()).User.Sid })
}

/// Ends every process of the accounts and says how many there were. A process whose account Windows does not name counts as well.
fn end_all(accounts: &[Ours]) -> Result<usize, String> {
    let of_them = |sid: &str| accounts.iter().any(|account| account.sid == sid);
    let (mut level, mut list, mut count) = (0u32, ptr::null_mut::<u16>(), 0u32);
    // SAFETY: null stands for this machine, and the pointers are to local values.
    if unsafe { WTSEnumerateProcessesExW(ptr::null_mut(), &raw mut level, EVERY_SESSION, &raw mut list, &raw mut count) } == 0 {
        return Err(failed("the list of the processes"));
    }
    // SAFETY: the call gave out as many entries of this kind as it says.
    let all: &[WTS_PROCESS_INFOW] = unsafe { std::slice::from_raw_parts(list.cast(), count as usize) };
    let mut found = 0;
    for one in all {
        // 0 is no process, and 4 is the kernel
        if [0, 4].contains(&one.ProcessId) {
            continue;
        }
        if one.pUserSid.is_null() {
            eprintln!("AzCI: process {} has no account that Windows names", one.ProcessId);
            found += 1;
            continue;
        }
        // an account that cannot be written down counts as well
        if text_of(one.pUserSid).map_or(true, |account| of_them(&account)) {
            found += 1;
            // SAFETY: the call takes three numbers; null: it has ended by itself, or the next look finds it again.
            let process = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, one.ProcessId) };
            if !process.is_null() {
                let process = Held(process);
                // the number of a process that has just ended can be the one of another already
                if account_of(&process).is_ok_and(|account| of_them(&account)) {
                    // SAFETY: the handle is open.
                    unsafe { TerminateProcess(process.0, ENDED) };
                }
            }
        }
    }
    // SAFETY: the list is the one that the call gave out.
    unsafe { WTSFreeMemoryExW(WTSTypeProcessInfoLevel0, list.cast(), count) };
    Ok(found)
}

#[cfg(test)]
#[path = "exe_look_windows_test.rs"]
mod tests;
