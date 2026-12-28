//! Closes this process of azci to every other account of the machine.
//!
//! Windows lets all processes of one sign-in look into each other: the list of rights of a new process names the sign-in, with the rights to read its memory
//! and to end it. A program that azci starts under the account `azci-job` gets the sign-in of azci as well (`CreateProcessWithLogonW` puts it there, for the
//! screen), so it could read the keys out of the memory of the service, and end it. Seen on a real Windows Server 2025.
//!
//! So the first thing that azci does is a list of its own, for this process and as the default of everything that it makes later: its owner, the system and
//! the administrators. The processes that azci starts take the default along. What Windows itself started beside azci (the `cmd.exe` of the task, the host of
//! its console) is closed by `close_sign_in`, before the first program of another machine starts.

use std::ptr;

use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, HANDLE, INVALID_HANDLE_VALUE},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        GetSecurityDescriptorDacl, GetTokenInformation, SetKernelObjectSecurity, SetTokenInformation, TokenDefaultDacl, TokenStatistics, ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        TOKEN_ADJUST_DEFAULT, TOKEN_DEFAULT_DACL, TOKEN_QUERY, TOKEN_STATISTICS,
    },
    Storage::FileSystem::WRITE_DAC,
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
        Threading::{GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

/// All rights for the owner, the system and the administrators, and none for anybody else. The number is all rights of a process, and of a thread.
const THIS_PROCESS: &str = "D:P(A;;0x1fffff;;;OW)(A;;0x1fffff;;;SY)(A;;0x1fffff;;;BA)";
/// The same for a thing of any kind.
const NEW_THINGS: &str = "D:(A;;GA;;;OW)(A;;GA;;;SY)(A;;GA;;;BA)";

fn failed(what: &str) -> String {
    format!("closing this process to other accounts, {what}: {}", std::io::Error::last_os_error())
}

/// A list of rights, given back to Windows when it goes.
struct Rights(PSECURITY_DESCRIPTOR);

impl Drop for Rights {
    fn drop(&mut self) {
        // SAFETY: Windows gave it out in `Rights::of`, and this value alone gives it back.
        unsafe { LocalFree(self.0) };
    }
}

impl Rights {
    fn of(text: &str) -> Result<Rights, String> {
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut made: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: the text ends with a zero, and the pointer is to a local value.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &raw mut made, ptr::null_mut()) } == 0 {
            return Err(failed("the list"));
        }
        Ok(Rights(made))
    }

    /// Points into this list.
    fn entries(&self) -> Result<*mut ACL, String> {
        let (mut there, mut by_default, mut entries) = (0, 0, ptr::null_mut());
        // SAFETY: the list is a whole one, and the pointers are to local values.
        let read = unsafe { GetSecurityDescriptorDacl(self.0, &raw mut there, &raw mut entries, &raw mut by_default) };
        // no entries at all would mean: open to everybody
        if read == 0 || there == 0 || entries.is_null() { Err(failed("its entries")) } else { Ok(entries) }
    }
}

/// A handle that is closed when it goes.
struct Open(HANDLE);

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and this value alone closes it.
        unsafe { CloseHandle(self.0) };
    }
}

/// Closes this process, and what it makes from now on. It can be called again.
pub fn close() -> Result<(), String> {
    let new_things = Rights::of(NEW_THINGS)?;
    let default = TOKEN_DEFAULT_DACL { DefaultDacl: new_things.entries()? };
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the handle of this process needs no closing, and the pointer is to a local value.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT, &raw mut token) } == 0 {
        return Err(failed("its token"));
    }
    let token = Open(token);
    // SAFETY: the struct is the one of its class, with its size; it and the list behind it live until the call returns.
    if unsafe { SetTokenInformation(token.0, TokenDefaultDacl, (&raw const default).cast(), size_of::<TOKEN_DEFAULT_DACL>() as u32) } == 0 {
        return Err(failed("the default"));
    }
    let this = Rights::of(THIS_PROCESS)?;
    // SAFETY: both handles stand for the caller and need no closing; the list lives until the calls return.
    let set = unsafe { SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, this.0) != 0 && SetKernelObjectSecurity(GetCurrentThread(), DACL_SECURITY_INFORMATION, this.0) != 0 };
    if set { Ok(()) } else { Err(failed("the process")) }
}

/// The number of the sign-in that a process belongs to; the handle has the right to ask.
fn sign_in(process: HANDLE) -> Result<(u32, i32), String> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pointer is to a local value.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(failed("the token of a process"));
    }
    let token = Open(token);
    let (mut about, mut length) = (TOKEN_STATISTICS::default(), 0);
    // SAFETY: the struct is the one of its class, with its size, and lives until the call returns.
    if unsafe { GetTokenInformation(token.0, TokenStatistics, (&raw mut about).cast(), size_of::<TOKEN_STATISTICS>() as u32, &raw mut length) } == 0 {
        return Err(failed("the sign-in of a process"));
    }
    Ok((about.AuthenticationId.LowPart, about.AuthenticationId.HighPart))
}

/// Closes this process and every other one of the same sign-in: a program under another account gets exactly this sign-in. An error means that one stayed
/// open, and then no program may start.
pub fn close_sign_in() -> Result<(), String> {
    close()?;
    // SAFETY: the handle of this process needs no closing.
    let mine = sign_in(unsafe { GetCurrentProcess() })?;
    let rights = Rights::of(THIS_PROCESS)?;
    // SAFETY: the call takes two numbers.
    let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if list == INVALID_HANDLE_VALUE {
        return Err(failed("the list of the processes"));
    }
    let list = Open(list);
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: the struct says its own size and lives as long as the loop.
    let mut more = unsafe { Process32FirstW(list.0, &raw mut entry) } != 0;
    while more {
        // SAFETY: the call takes three numbers. Null: the process is gone, or it belongs to somebody else.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | WRITE_DAC, 0, entry.th32ProcessID) };
        if !process.is_null() {
            let process = Open(process);
            // one that ends just now has no sign-in to ask for any more: it is closed like those of azci
            let of_another = sign_in(process.0).is_ok_and(|its| its != mine);
            // SAFETY: the handle has the right to set the list, which lives until the call returns.
            if !of_another && unsafe { SetKernelObjectSecurity(process.0, DACL_SECURITY_INFORMATION, rights.0) } == 0 {
                return Err(failed("another process of azci"));
            }
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(list.0, &raw mut entry) } != 0;
    }
    Ok(())
}
