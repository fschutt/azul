//! An account of its own for each program of another machine. The system makes it, before the program and after the one before it is gone with all that it had:
//! its processes, its folder below `C:\Users` and its part of the registry. So a program never finds files, processes or settings of the one before, and what it set to start by itself goes with its account.
//!
//! The service cannot make accounts, and it cannot say which one it wants: it starts the task of `exe_look_windows`, which does all of this in one go. The name
//! and the password of the new account stand in `Azlin\look\account`, which only the system writes and the service reads.
//!
//! An account is one of these when its description is [`MARK`]. Only an administrator can write a description.

use std::{ffi::c_void, path::Path, ptr};

use azlin_secrets::Zeroizing;
use azul_crypto::{rng::OsRng, Rng};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA},
    NetworkManagement::NetManagement::{
        NERR_Success, NetApiBufferFree, NetLocalGroupAddMembers, NetUserAdd, NetUserDel, NetUserEnum, LOCALGROUP_MEMBERS_INFO_0, UF_DONT_EXPIRE_PASSWD, UF_PASSWD_CANT_CHANGE, UF_SCRIPT, USER_INFO_1,
        USER_INFO_10, USER_PRIV_USER,
    },
    Security::{Authorization::ConvertStringSidToSidW, LookupAccountNameW, LookupAccountSidW, PSID},
    UI::Shell::DeleteProfileW,
};

use crate::exe_jail_windows::{failed, text_of, wide, Local};

/// `azci native server --undo` removes the accounts that have them.
pub const MARK: &str = "One program of another machine, for azci";
/// In the folder of the look.
pub const FILE: &str = "account";
const BEFORE: &str = "azci-";
/// `S-1-5-32-545`: its name is another one on a Windows in another language.
const USERS: &str = "S-1-5-32-545";
/// More accounts than any machine has.
const MOST: usize = 10_000;

/// An account that this file made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ours {
    pub name: String,
    pub sid: String,
}

fn told(code: u32, what: &str) -> Result<(), String> {
    if code == NERR_Success { Ok(()) } else { Err(format!("{what}: {}", std::io::Error::from_raw_os_error(code.cast_signed()))) }
}

/// A list that Windows gave out.
struct Given(*mut u8);

impl Drop for Given {
    fn drop(&mut self) {
        // SAFETY: the call gave it out, and null is taken too.
        unsafe { NetApiBufferFree(self.0.cast::<c_void>()) };
    }
}

fn text(at: *const u16) -> String {
    if at.is_null() {
        return String::new();
    }
    // SAFETY: the text ends with a zero.
    let length = (0..).take_while(|n| unsafe { *at.add(*n) } != 0).count();
    // SAFETY: as above.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(at, length) })
}

/// All accounts of this kind.
pub fn all() -> Result<Vec<Ours>, String> {
    let (mut found, mut resume) = (Vec::new(), 0u32);
    loop {
        let (mut list, mut read, mut there) = (ptr::null_mut(), 0u32, 0u32);
        // SAFETY: null stands for this machine, and the pointers are to local values.
        let code = unsafe { NetUserEnum(ptr::null(), 10, 0, &raw mut list, 1 << 16, &raw mut read, &raw mut there, &raw mut resume) };
        let list = Given(list);
        if code != ERROR_MORE_DATA {
            told(code, "the accounts of this machine")?;
        }
        for at in 0..read as usize {
            // SAFETY: the call gave out as many entries of this kind as it says.
            let one = unsafe { &*list.0.cast::<USER_INFO_10>().add(at) };
            if text(one.usri10_comment) == MARK {
                let name = text(one.usri10_name);
                found.push(Ours { sid: sid_of(&name)?, name });
            }
        }
        if code != ERROR_MORE_DATA {
            return Ok(found);
        }
        if found.len() > MOST {
            return Err("too many accounts".to_string());
        }
    }
}

fn sid_of(name: &str) -> Result<String, String> {
    // numbers of 4 bytes: the longest number of an account has 68 bytes
    let (mut sid, mut size, mut domain, mut length, mut kind) = ([0u32; 17], 68u32, [0u16; 256], 256u32, 0);
    let name = wide(name);
    // SAFETY: both rooms are as large as they are said to be.
    if unsafe { LookupAccountNameW(ptr::null(), name.as_ptr(), sid.as_mut_ptr().cast(), &raw mut size, domain.as_mut_ptr(), &raw mut length, &raw mut kind) } == 0 {
        return Err(failed("the number of an account"));
    }
    text_of(sid.as_mut_ptr().cast())
}

/// Removes an account with its folder and its part of the registry. Its processes are gone already.
pub fn remove(account: &Ours) -> Result<(), String> {
    let sid = wide(&account.sid);
    // SAFETY: the text ends with a zero, and null stands for the usual place on this machine.
    if unsafe { DeleteProfileW(sid.as_ptr(), ptr::null(), ptr::null()) } == 0 {
        let why = std::io::Error::last_os_error();
        // one that never started a program has none
        if why.raw_os_error() != Some(ERROR_FILE_NOT_FOUND.cast_signed()) {
            return Err(format!("the folder of the account {}: {why}", account.name));
        }
    }
    let name = wide(&account.name);
    // SAFETY: the name ends with a zero.
    told(unsafe { NetUserDel(ptr::null(), name.as_ptr()) }, "removing an account")
}

/// The random signs of a name and of a password. The end of the password has the kinds of signs that a rule for passwords asks for.
fn random(length: usize) -> Result<Zeroizing<String>, String> {
    const SIGNS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = Zeroizing::new(vec![0u8; length]);
    OsRng.fill(&mut bytes).map_err(|_| "this machine gives no random numbers".to_string())?;
    Ok(Zeroizing::new(bytes.iter().map(|byte| char::from(SIGNS[usize::from(byte % 32)])).collect()))
}

/// Makes a new account without any rights but to sign in here.
pub fn make() -> Result<(Ours, Zeroizing<String>), String> {
    let name = format!("{BEFORE}{}", random(10)?.as_str());
    let password = Zeroizing::new(format!("{}aZ1!", random(48)?.as_str()));
    let (mut called, mut secret, mut about) = (wide(&name), Zeroizing::new(wide(password.as_str())), wide(MARK));
    let account = USER_INFO_1 {
        usri1_name: called.as_mut_ptr(),
        usri1_password: secret.as_mut_ptr(),
        usri1_priv: USER_PRIV_USER,
        usri1_comment: about.as_mut_ptr(),
        usri1_flags: UF_SCRIPT | UF_DONT_EXPIRE_PASSWD | UF_PASSWD_CANT_CHANGE,
        ..Default::default()
    };
    // SAFETY: the struct is the one of level 1, and its texts live until the call returns.
    told(unsafe { NetUserAdd(ptr::null(), 1, (&raw const account).cast(), ptr::null_mut()) }, "a new account")?;
    let made = Ours { sid: sid_of(&name)?, name };
    join_users(&made).inspect_err(|_| {
        // drop: the next look removes it by its mark
        let _ = remove(&made);
    })?;
    Ok((made, password))
}

/// Puts the account into the group of the usual accounts, which may sign in on this machine.
fn join_users(account: &Ours) -> Result<(), String> {
    let (users, member) = (sid(USERS)?, sid(&account.sid)?);
    let (mut name, mut length, mut domain, mut domain_length, mut kind) = ([0u16; 256], 256u32, [0u16; 256], 256u32, 0);
    // SAFETY: both rooms are as large as they are said to be, and the number is a whole one.
    if unsafe { LookupAccountSidW(ptr::null(), users.0, name.as_mut_ptr(), &raw mut length, domain.as_mut_ptr(), &raw mut domain_length, &raw mut kind) } == 0 {
        return Err(failed("the group of the usual accounts"));
    }
    let entry = LOCALGROUP_MEMBERS_INFO_0 { lgrmi0_sid: member.0 };
    // SAFETY: one entry of level 0, which lives until the call returns.
    told(unsafe { NetLocalGroupAddMembers(ptr::null(), name.as_ptr(), 0, (&raw const entry).cast(), 1) }, "the group of the usual accounts")
}

/// The number of an account as Windows takes it.
pub fn sid(text: &str) -> Result<Local, String> {
    let (text, mut made): (_, PSID) = (wide(text), ptr::null_mut());
    // SAFETY: the text ends with a zero, and the pointer is to a local value.
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut made) } == 0 { Err(failed("the number of an account")) } else { Ok(Local(made)) }
}

/// Writes the name, the password and the number for the service. The file gets the rights of its folder, which is closed to everybody else.
pub fn hand_over(look: &Path, account: &Ours, password: &str) -> Result<(), String> {
    let text = Zeroizing::new(format!("{}\n{password}\n{}\n", account.name, account.sid));
    crate::fsio::write_whole(&look.join(FILE), text.as_str())
}
