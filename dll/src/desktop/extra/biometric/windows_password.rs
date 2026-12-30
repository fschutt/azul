//! The password dialog of Windows, for a user whose Windows Hello is not set up.
//!
//! `CredUIPromptForWindowsCredentialsW` shows the system's own dialog, with what the user signs in to Windows with. It checks nothing: what it
//! gives goes to `LsaLogonUser`, and the answer is a yes only when that signs in the user who runs this process. The app never sees the
//! password.

use azul_core::biometric::BiometricResult;
use windows::{
    core::{HSTRING, PCWSTR, PSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_SUCCESS, HANDLE, HWND, LUID, NTSTATUS},
        Security::{
            AllocateLocallyUniqueId,
            Authentication::Identity::{
                LsaConnectUntrusted, LsaDeregisterLogonProcess, LsaFreeReturnBuffer, LsaLogonUser, LsaNtStatusToWinError, LSA_STRING, SECURITY_LOGON_TYPE,
            },
            Credentials::{CredUIPromptForWindowsCredentialsW, CredUnPackAuthenticationBufferW, CREDUIWIN_ENUMERATE_CURRENT_USER, CREDUI_INFOW, CRED_PACK_PROTECTED_CREDENTIALS},
            EqualSid, GetTokenInformation, TokenUser, QUOTA_LIMITS, TOKEN_QUERY, TOKEN_SOURCE, TOKEN_USER,
        },
        System::{
            Com::CoTaskMemFree,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

/// How many wrong passwords one question takes.
const MOST_TRIES: usize = 3;

/// A sign-in of somebody who sits at the computer (`Interactive`).
const AT_THE_COMPUTER: SECURITY_LOGON_TYPE = SECURITY_LOGON_TYPE(2);

/// The buffer that the dialog gives: it is zeroed before it goes.
struct Typed {
    data: *mut core::ffi::c_void,
    len: u32,
    package: u32,
}

impl Drop for Typed {
    fn drop(&mut self) {
        if self.data.is_null() {
            return;
        }
        // SAFETY: the dialog allocated `len` bytes with the allocator of COM.
        unsafe {
            for at in 0..self.len as usize {
                core::ptr::write_volatile(self.data.cast::<u8>().add(at), 0);
            }
            CoTaskMemFree(Some(self.data));
        }
    }
}

/// What the dialog came to.
enum Dialog {
    Typed(Typed),
    Closed,
    Failed,
}

/// Whose password was typed.
enum Checked {
    /// The one of the user of this process.
    His,
    /// His account has none: whoever sits here signs in with an empty line.
    Blank,
    /// A wrong one, or another account's: the code that the dialog shows as its sentence.
    Wrong(u32),
    Failed,
}

/// Asks with `message` over the window `parent`. Blocking.
pub fn ask(parent: HWND, message: &HSTRING) -> BiometricResult {
    let mut error = 0;
    for _ in 0..MOST_TRIES {
        let typed = match dialog(parent, message, error) {
            Dialog::Typed(typed) => typed,
            Dialog::Closed => return BiometricResult::Cancelled,
            Dialog::Failed => return BiometricResult::Error,
        };
        match check(&typed) {
            Checked::His => return BiometricResult::FellBackToPasscode,
            Checked::Blank => return BiometricResult::Unavailable,
            Checked::Wrong(code) => error = code,
            Checked::Failed => return BiometricResult::Error,
        }
    }
    BiometricResult::Failed
}

fn dialog(parent: HWND, message: &HSTRING, error: u32) -> Dialog {
    let info = CREDUI_INFOW {
        cbSize: core::mem::size_of::<CREDUI_INFOW>() as u32,
        hwndParent: parent,
        pszMessageText: PCWSTR(message.as_ptr()),
        ..CREDUI_INFOW::default()
    };
    let mut typed = Typed { data: core::ptr::null_mut(), len: 0, package: 0 };
    // SAFETY: every pointer is to a local that lives as long as the call.
    let code = unsafe {
        CredUIPromptForWindowsCredentialsW(Some(&info), error, &mut typed.package, None, 0, &mut typed.data, &mut typed.len, None, CREDUIWIN_ENUMERATE_CURRENT_USER)
    };
    if code == ERROR_SUCCESS.0 && !typed.data.is_null() {
        Dialog::Typed(typed)
    } else if code == ERROR_CANCELLED.0 {
        Dialog::Closed
    } else {
        Dialog::Failed
    }
}

fn check(typed: &Typed) -> Checked {
    // SAFETY: every pointer is to a local that lives as long as the call; each handle and buffer that a call gives is given back once.
    unsafe {
        let mut lsa = HANDLE::default();
        if LsaConnectUntrusted(&mut lsa).is_err() {
            return Checked::Failed;
        }
        let name = *b"azul";
        let origin = LSA_STRING { Length: name.len() as u16, MaximumLength: name.len() as u16, Buffer: PSTR(name.as_ptr().cast_mut()) };
        let mut source = TOKEN_SOURCE::default();
        for (to, from) in source.SourceName.iter_mut().zip(name) {
            *to = from as _;
        }
        if AllocateLocallyUniqueId(&mut source.SourceIdentifier).is_err() {
            let _ = LsaDeregisterLogonProcess(lsa); // drop: the handle goes with the process
            return Checked::Failed;
        }
        let (mut profile, mut profile_len) = (core::ptr::null_mut(), 0);
        let (mut session, mut token, mut quotas, mut detail) = (LUID::default(), HANDLE::default(), QUOTA_LIMITS::default(), 0);
        let status: NTSTATUS = LsaLogonUser(
            lsa, &origin, AT_THE_COMPUTER, typed.package, typed.data, typed.len, None, &source, &mut profile, &mut profile_len, &mut session, &mut token, &mut quotas, &mut detail,
        );
        let _ = LsaDeregisterLogonProcess(lsa); // drop: the handle goes with the process
        if status.is_err() {
            return Checked::Wrong(LsaNtStatusToWinError(status));
        }
        if !profile.is_null() {
            let _ = LsaFreeReturnBuffer(profile); // drop: the memory goes with the process
        }
        let is_his = is_the_user_of_this_process(token);
        let _ = CloseHandle(token); // drop: the handle goes with the process
        match is_his {
            // ERROR_LOGON_FAILURE: the sentence about a wrong name or password
            Ok(false) => Checked::Wrong(1326),
            Ok(true) => match line_of(typed) {
                Line::Blank => Checked::Blank,
                Line::Typed | Line::Card => Checked::His,
                Line::NotKnown => Checked::Failed,
            },
            Err(_) => Checked::Failed,
        }
    }
}

/// What the person signed in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// An empty line.
    Blank,
    /// A password.
    Typed,
    /// A card with its PIN: there is no password that could be empty.
    Card,
    /// Windows does not tell. It may have been an empty line, so this is no proof of who sits here.
    NotKnown,
}

impl Line {
    /// `kind` is the first number of what the dialog gave (`KERB_LOGON_SUBMIT_TYPE`), `password_is_empty` what Windows unpacked.
    fn of(kind: Option<u32>, password_is_empty: Option<bool>) -> Self {
        match (kind, password_is_empty) {
            // KerbSmartCardLogon, KerbSmartCardUnlockLogon, KerbCertificateLogon, KerbCertificateUnlockLogon
            (Some(6 | 8 | 13 | 15), _) => Self::Card,
            (_, Some(true)) => Self::Blank,
            (_, Some(false)) => Self::Typed,
            (_, None) => Self::NotKnown,
        }
    }
}

fn line_of(typed: &Typed) -> Line {
    let kind = (typed.len >= 4).then(|| {
        // SAFETY: the dialog allocated `len` bytes, which are four at least.
        unsafe { core::ptr::read_unaligned(typed.data.cast::<u32>()) }
    });
    let mut name = [0u16; 514];
    let mut domain = [0u16; 338];
    let mut password = [0u16; 257];
    let (mut name_len, mut domain_len, mut password_len) = (name.len() as u32, domain.len() as u32, password.len() as u32);
    // SAFETY: each length is the one of its room.
    let read = unsafe {
        CredUnPackAuthenticationBufferW(
            CRED_PACK_PROTECTED_CREDENTIALS,
            typed.data,
            typed.len,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_len,
            Some(PWSTR(domain.as_mut_ptr())),
            Some(&mut domain_len),
            Some(PWSTR(password.as_mut_ptr())),
            &mut password_len,
        )
    };
    let password_is_empty = read.is_ok().then_some(password[0] == 0);
    for unit in &mut password {
        // SAFETY: a place of a local.
        unsafe { core::ptr::write_volatile(unit, 0) };
    }
    Line::of(kind, password_is_empty)
}

/// Whether the user of `token` is the one who runs this process.
unsafe fn is_the_user_of_this_process(token: HANDLE) -> windows::core::Result<bool> {
    let mut own = HANDLE::default();
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut own)?;
    let mine = user_of(own);
    let _ = CloseHandle(own); // drop: the handle goes with the process
    let (mine, his) = (mine?, user_of(token)?);
    let sid = |room: &[u64]| (*room.as_ptr().cast::<TOKEN_USER>()).User.Sid;
    Ok(EqualSid(sid(&mine), sid(&his)).is_ok())
}

/// A `TOKEN_USER` with the id it points to, in one room.
unsafe fn user_of(token: HANDLE) -> windows::core::Result<Vec<u64>> {
    let mut len = 0;
    let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len); // drop: it only says how much room it wants
    let mut room = vec![0u64; (len as usize).div_ceil(8).max(core::mem::size_of::<TOKEN_USER>().div_ceil(8))];
    GetTokenInformation(token, TokenUser, Some(room.as_mut_ptr().cast()), (room.len() * 8) as u32, &mut len)?;
    Ok(room)
}

#[cfg(test)]
#[path = "windows_password_test.rs"]
mod tests;
