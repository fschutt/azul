//! Closes this process of azci to every other account of the machine.
//!
//! Windows lets all processes of one sign-in look into each other: the list of rights of a new process names the sign-in, with the rights to read its memory
//! and to end it. A program that azci starts under the account `azci-job` gets the sign-in of azci as well (`CreateProcessWithLogonW` puts it there, for the
//! screen), so it could read the keys out of the memory of the service, and end it. Seen on a real Windows Server 2025.
//!
//! So the first thing that azci does is a list of its own, for this process and as the default of everything that it makes later: its owner, the system and
//! the administrators. The processes that azci starts take the default along.

use std::ptr;

use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, HANDLE},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        GetSecurityDescriptorDacl, SetKernelObjectSecurity, SetTokenInformation, TokenDefaultDacl, ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_ADJUST_DEFAULT, TOKEN_DEFAULT_DACL,
    },
    System::Threading::{GetCurrentProcess, GetCurrentThread, OpenProcessToken},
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
        // SAFETY: Windows gave it out in `Rights::of`, and nothing else gives it back.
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

struct Token(HANDLE);

impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nothing else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

/// Closes this process, and what it makes from now on. A second time changes nothing.
pub fn close() -> Result<(), String> {
    let new_things = Rights::of(NEW_THINGS)?;
    let default = TOKEN_DEFAULT_DACL { DefaultDacl: new_things.entries()? };
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the handle of this process needs no closing, and the pointer is to a local value.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT, &raw mut token) } == 0 {
        return Err(failed("its token"));
    }
    let token = Token(token);
    // SAFETY: the struct is the one of its class, with its size; it and the list behind it live until the call returns.
    if unsafe { SetTokenInformation(token.0, TokenDefaultDacl, (&raw const default).cast(), size_of::<TOKEN_DEFAULT_DACL>() as u32) } == 0 {
        return Err(failed("the default"));
    }
    let this = Rights::of(THIS_PROCESS)?;
    // SAFETY: both handles stand for the caller and need no closing; the list lives until the calls return.
    let set = unsafe { SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, this.0) != 0 && SetKernelObjectSecurity(GetCurrentThread(), DACL_SECURITY_INFORMATION, this.0) != 0 };
    if set { Ok(()) } else { Err(failed("the process")) }
}
