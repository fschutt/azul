//! Whom a file or a folder of this machine belongs to. Whoever made a repository says what git does there, so azci works in one of this user or of the
//! system, and in another one only when the person named it (`git.rs`).

use std::{fmt, io, path::Path};

/// An account, as the system names it: the number of a user on Unix, a SID (`S-1-5-21-...`) on Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account(String);

/// The accounts of the system itself, which can change every file anyway: root.
#[cfg(not(windows))]
static OF_THE_SYSTEM: [&str; 1] = ["0"];
/// The accounts of the system itself, which can change every file anyway: SYSTEM, and the group of the administrators, to which Windows gives what a
/// program with their rights makes.
#[cfg(windows)]
static OF_THE_SYSTEM: [&str; 2] = ["S-1-5-18", "S-1-5-32-544"];

impl Account {
    /// The user with this number.
    #[cfg(not(windows))]
    pub fn user(number: u32) -> Account {
        Account(number.to_string())
    }

    #[cfg(test)]
    pub fn named(name: &str) -> Account {
        Account(name.to_string())
    }

    pub fn is_of_the_system(&self) -> bool {
        OF_THE_SYSTEM.contains(&self.0.as_str())
    }
}

impl fmt::Display for Account {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.0)
    }
}

/// Whom the entry at this path belongs to: the entry itself, not what a link leads to. An error when the system does not say it.
#[cfg(unix)]
pub fn of(at: &Path) -> io::Result<Account> {
    std::fs::symlink_metadata(at).map(|meta| Account::user(std::os::unix::fs::MetadataExt::uid(&meta)))
}

#[cfg(windows)]
pub use on_windows::{me, of};

#[cfg(not(any(unix, windows)))]
pub fn of(_at: &Path) -> io::Result<Account> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(windows)]
mod on_windows {
    use std::{
        ffi::c_void,
        fs::OpenOptions,
        io,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
        path::Path,
        ptr::null_mut,
    };

    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE},
        Security::{
            Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT},
            GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    use super::Account;

    /// Whom the entry at this path belongs to: the entry itself, not what a link leads to. An error when the system does not say it.
    pub fn of(at: &Path) -> io::Result<Account> {
        // a folder opens only with the first flag, and a link itself only with the second
        let entry = OpenOptions::new()
            .access_mode(READ_CONTROL)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(at)?;
        let mut owner: PSID = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the handle is open, both out-pointers live across the call, and null stands for what is not asked for.
        let code = unsafe {
            GetSecurityInfo(entry.as_raw_handle(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, null_mut(), null_mut(), null_mut(), &mut descriptor)
        };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        // SAFETY: the call wrote a SID, which lies in the descriptor, or null.
        let account = unsafe { account(owner) };
        // SAFETY: the call allocated the descriptor. It is freed once, and `owner` is not used again.
        unsafe { LocalFree(descriptor) };
        account
    }

    /// The user that runs azci, the same with the rights of an administrator and without them.
    pub fn me() -> io::Result<Account> {
        let mut token: HANDLE = null_mut();
        // SAFETY: the handle of this process needs no closing, and `token` lives across the call.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // units of eight bytes, because the answer begins with a pointer. It takes 16 bytes, and the longest SID behind it 68
        let mut room = [0u64; 32];
        let mut written = 0u32;
        // SAFETY: the room has the length that is given.
        let done = unsafe { GetTokenInformation(token, TokenUser, room.as_mut_ptr().cast::<c_void>(), std::mem::size_of_val(&room) as u32, &mut written) };
        let why = io::Error::last_os_error();
        // SAFETY: the handle that `OpenProcessToken` gave, closed once.
        unsafe { CloseHandle(token) };
        if done == 0 {
            return Err(why);
        }
        // SAFETY: the call wrote a TOKEN_USER to the begin of the room, and its SID points into the room.
        unsafe { account((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
    }

    /// # Safety
    ///
    /// `sid` is null or points at a SID.
    unsafe fn account(sid: PSID) -> io::Result<Account> {
        if sid.is_null() {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "the file system keeps no owners"));
        }
        let mut text: *mut u16 = null_mut();
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let length = (0..).take_while(|at| *text.add(*at) != 0).count();
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast::<c_void>());
        Ok(Account(name))
    }
}

#[cfg(test)]
#[path = "owner_test.rs"]
mod tests;
