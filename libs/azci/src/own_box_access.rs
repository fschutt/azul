//! Who may start the copy of azci that root made for the boxes ([`crate::own_box_program`]).
//!
//! AppArmor gives the copy the right to make namespaces, whoever starts it, and a program that starts it can steer it. So the right to start the file is what
//! counts: no check inside the program would help. The file belongs to root with mode 0750, and its access list (a POSIX ACL, which the kernel looks at in
//! each start) has a line for each account that the administrator named. That counts at once, without a group and without a new login.
//!
//! A file system without access lists cannot say it, and azci says so ([`NoList::NotKept`]). Then `--everyone` opens the copy to every account, or nothing does.

use std::{collections::BTreeMap, fs, path::Path};

/// What an account or a group may do with the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    /// Read it and start it.
    Start,
    /// Nothing: a line of the administrator that keeps an account out although one of its groups may.
    Nothing,
}

/// The accounts and the groups that have a line in the access list, by their numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub users: BTreeMap<u32, May>,
    pub groups: BTreeMap<u32, May>,
}

/// Who may start the file, beside root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    /// Every account of the machine: the administrator said `--everyone`.
    Everyone,
    Named(Named),
}

impl Access {
    /// Whether the account `uid`, which is in `groups`, may start the file. The kernel asks in this order too: the line of the account decides alone.
    pub fn lets(&self, uid: u32, groups: &[u32]) -> bool {
        let named = match self {
            Access::Everyone => return true,
            Access::Named(named) => named,
        };
        match named.users.get(&uid) {
            _ if uid == 0 => true,
            Some(may) => *may == May::Start,
            None => groups.iter().any(|group| named.groups.get(group) == Some(&May::Start)),
        }
    }
}

/// Why there is no access list to read or none to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoList {
    /// The file has none.
    None,
    /// This file system or this kernel keeps none.
    NotKept,
    Failed(String),
}

/// The access lists of files: the ones of the kernel, or the table of a test.
pub trait Lists {
    fn read(&self, file: &Path) -> Result<Vec<u8>, NoList>;
    fn write(&self, file: &Path, list: &[u8]) -> Result<(), NoList>;
    fn end(&self, file: &Path) -> Result<(), NoList>;
}

/// The kernel's own.
pub struct OfTheKernel;

// ---------------------------------------------------------------------------------------------------------------
// the bytes of a list, as the kernel takes them: `struct posix_acl_xattr_header`, then a tag, the rights and a number for each line

const VERSION: u32 = 2;
/// The number of a line that needs none.
const NO_NUMBER: u32 = u32::MAX;
const OWNER: u16 = 0x01;
const USER: u16 = 0x02;
const OWNING_GROUP: u16 = 0x04;
const GROUP: u16 = 0x08;
/// The most that any line but the one of the owner and the one of the others gives.
const MASK: u16 = 0x10;
const OTHERS: u16 = 0x20;
const READ: u16 = 4;
const START: u16 = 1;
const ALL: u16 = 7;

impl May {
    fn bits(self) -> u16 {
        match self {
            May::Start => READ | START,
            May::Nothing => 0,
        }
    }
}

fn bytes_of(named: &Named) -> Vec<u8> {
    let lines = |tag: u16, of: &BTreeMap<u32, May>| of.iter().map(|(number, may)| (tag, may.bits(), *number)).collect::<Vec<_>>();
    let mut all = vec![(OWNER, ALL, NO_NUMBER)];
    all.extend(lines(USER, &named.users));
    all.push((OWNING_GROUP, READ | START, NO_NUMBER));
    all.extend(lines(GROUP, &named.groups));
    all.extend([(MASK, READ | START, NO_NUMBER), (OTHERS, 0, NO_NUMBER)]);
    let mut bytes = VERSION.to_le_bytes().to_vec();
    for (tag, rights, number) in all {
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&rights.to_le_bytes());
        bytes.extend_from_slice(&number.to_le_bytes());
    }
    bytes
}

/// What a list says. One with a line that azci does not know is an error: nobody would know whom it lets in.
fn read_bytes(bytes: &[u8]) -> Result<Access, String> {
    let lines = match bytes.split_first_chunk::<4>() {
        Some((version, lines)) if u32::from_le_bytes(*version) == VERSION && lines.len() % 8 == 0 => lines,
        Some(_) | None => return Err("it is no access list of version 2".to_string()),
    };
    let lines: Vec<(u16, u16, u32)> = lines.chunks_exact(8).map(|line| (u16::from_le_bytes([line[0], line[1]]), u16::from_le_bytes([line[2], line[3]]), u32::from_le_bytes([line[4], line[5], line[6], line[7]]))).collect();
    let most = lines.iter().find(|(tag, ..)| *tag == MASK).map_or(ALL, |(_, rights, _)| *rights);
    let may = |rights: u16| if rights & most & START == START { May::Start } else { May::Nothing };
    let mut named = Named::default();
    for (tag, rights, number) in lines {
        match tag {
            USER => drop(named.users.insert(number, may(rights))),
            GROUP => drop(named.groups.insert(number, may(rights))),
            OTHERS if rights & START == START => return Ok(Access::Everyone),
            OWNER | OWNING_GROUP | MASK | OTHERS => {}
            other => return Err(format!("it has a line of the kind {other:#x}, which azci does not know")),
        }
    }
    Ok(Access::Named(named))
}

// ---------------------------------------------------------------------------------------------------------------

/// Who may start `file` now.
pub fn of(file: &Path, lists: &dyn Lists) -> Result<Access, String> {
    let failed = |why: String| format!("who may start {} cannot be read: {why}", file.display());
    match lists.read(file) {
        Ok(bytes) => read_bytes(&bytes).map_err(failed),
        Err(NoList::None | NoList::NotKept) => {
            let mode = mode_of(file).map_err(|e| failed(e.to_string()))?;
            Ok(if mode & 0o001 == 0 { Access::Named(Named::default()) } else { Access::Everyone })
        }
        Err(NoList::Failed(why)) => Err(failed(why)),
    }
}

/// Lets those start `file`, and nobody else but root. It is read back: a file system can take a list and drop it.
pub fn give(file: &Path, access: &Access, lists: &dyn Lists) -> Result<(), String> {
    match access {
        Access::Everyone => {
            match lists.end(file) {
                Ok(()) | Err(NoList::None | NoList::NotKept) => {}
                Err(NoList::Failed(why)) => return Err(format!("the access list of {} stays: {why}", file.display())),
            }
            set_mode(file, 0o755)?;
        }
        Access::Named(named) => {
            // closed first: at no moment can somebody start it whom the list does not name
            set_mode(file, 0o750)?;
            match lists.write(file, &bytes_of(named)) {
                Ok(()) => {}
                Err(NoList::None | NoList::NotKept) => return Err(NOT_KEPT.to_string()),
                Err(NoList::Failed(why)) => return Err(format!("{} gets no access list: {why}", file.display())),
            }
        }
    }
    if of(file, lists)? == *access { Ok(()) } else { Err(format!("{}: the system took the access list and shows another one", file.display())) }
}

static NOT_KEPT: &str = "The file system of /usr/lib keeps no access lists, so azci cannot let only the accounts that you name start its copy. With --everyone every account of this machine can start it, and make namespaces with it";

#[cfg(unix)]
fn mode_of(file: &Path) -> std::io::Result<u32> {
    fs::metadata(file).map(|meta| std::os::unix::fs::PermissionsExt::mode(&meta.permissions()))
}

#[cfg(unix)]
fn set_mode(file: &Path, mode: u32) -> Result<(), String> {
    fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(mode)).map_err(|e| crate::fsio::io_error(file, &e))
}

/// Only Linux makes boxes.
#[cfg(not(unix))]
fn mode_of(file: &Path) -> std::io::Result<u32> {
    fs::metadata(file).map(|_| 0)
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "linux")]
mod kernel {
    use std::{ffi::CString, io, os::unix::ffi::OsStrExt, path::Path};

    use super::{Lists, NoList, OfTheKernel};

    const NAME: &std::ffi::CStr = c"system.posix_acl_access";
    /// The kernel keeps no value of more bytes.
    const MOST_BYTES: usize = 64 << 10;

    fn name_of(file: &Path) -> Result<CString, NoList> {
        CString::new(file.as_os_str().as_bytes()).map_err(|e| NoList::Failed(e.to_string()))
    }

    fn why() -> NoList {
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ENODATA) => NoList::None,
            Some(libc::EOPNOTSUPP | libc::ENOSYS) => NoList::NotKept,
            Some(_) | None => NoList::Failed(error.to_string()),
        }
    }

    impl Lists for OfTheKernel {
        fn read(&self, file: &Path) -> Result<Vec<u8>, NoList> {
            let file = name_of(file)?;
            let mut bytes = vec![0u8; MOST_BYTES];
            // SAFETY: both names live until the call returns, and it writes at most the length of the buffer.
            let read = unsafe { libc::lgetxattr(file.as_ptr(), NAME.as_ptr(), bytes.as_mut_ptr().cast(), bytes.len()) };
            let read = usize::try_from(read).map_err(|_| why())?;
            bytes.truncate(read);
            Ok(bytes)
        }

        fn write(&self, file: &Path, list: &[u8]) -> Result<(), NoList> {
            let file = name_of(file)?;
            // SAFETY: both names and the bytes live until the call returns, and the length is theirs.
            let done = unsafe { libc::lsetxattr(file.as_ptr(), NAME.as_ptr(), list.as_ptr().cast(), list.len(), 0) };
            if done == 0 { Ok(()) } else { Err(why()) }
        }

        fn end(&self, file: &Path) -> Result<(), NoList> {
            let file = name_of(file)?;
            // SAFETY: both names live until the call returns.
            let done = unsafe { libc::lremovexattr(file.as_ptr(), NAME.as_ptr()) };
            if done == 0 { Ok(()) } else { Err(why()) }
        }
    }
}

/// Only Linux makes boxes, and only there is a copy.
#[cfg(not(target_os = "linux"))]
impl Lists for OfTheKernel {
    fn read(&self, _: &Path) -> Result<Vec<u8>, NoList> {
        Err(NoList::NotKept)
    }

    fn write(&self, _: &Path, _: &[u8]) -> Result<(), NoList> {
        Err(NoList::NotKept)
    }

    fn end(&self, _: &Path) -> Result<(), NoList> {
        Err(NoList::NotKept)
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// An account of this machine, not root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
}

impl Account {
    /// An account as sudo or the system names it. The name goes into the path of a file and into words of other programs.
    pub fn new(name: &str, uid: u32) -> Result<Account, String> {
        let is_name = !name.is_empty() && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        match (is_name, uid) {
            (false, _) => Err(format!("{name:?} is no name of an account")),
            (true, 0) => Err(format!("{name} is root, and root needs no box: name the account whose jobs run here")),
            (true, _) => Ok(Account { name: name.to_string(), uid }),
        }
    }

    /// The account with this name.
    pub fn named(name: &str) -> Result<Account, String> {
        match system::uid_of(name)? {
            Some(uid) => Account::new(name, uid),
            None => Err(format!("this machine has no account {name:?}")),
        }
    }

    /// The name of the account with this number, when the system has one.
    pub fn name_of(uid: u32) -> Option<String> {
        system::name_of(uid)
    }
}

/// The groups that this process is in.
pub fn own_groups() -> Vec<u32> {
    system::own_groups()
}

#[cfg(unix)]
mod system {
    use std::{ffi::{CStr, CString}, io, mem::MaybeUninit, ptr};

    /// The longest line of an account that is read.
    const MOST_BYTES: usize = 64 << 10;

    type Texts = Vec<libc::c_char>;

    /// Asks the system for one account and takes from the answer what `take` wants of it.
    fn asked<T>(call: impl Fn(*mut libc::passwd, &mut Texts, *mut *mut libc::passwd) -> libc::c_int, take: impl Fn(&libc::passwd) -> T) -> Result<Option<T>, String> {
        let (mut entry, mut texts, mut found) = (MaybeUninit::<libc::passwd>::zeroed(), vec![0; MOST_BYTES], ptr::null_mut());
        let said = call(entry.as_mut_ptr(), &mut texts, &raw mut found);
        match said {
            // SAFETY: the call says that it wrote the entry, whose texts lie in the buffer that lives until the end of this function.
            0 if !found.is_null() => Ok(Some(take(unsafe { &*found }))),
            // POSIX lets a system answer an unknown name with some of these
            0 | libc::ENOENT | libc::ESRCH => Ok(None),
            other => Err(format!("the accounts of this machine cannot be read: {}", io::Error::from_raw_os_error(other))),
        }
    }

    pub fn uid_of(name: &str) -> Result<Option<u32>, String> {
        let Ok(name) = CString::new(name) else { return Ok(None) };
        // SAFETY: the name lives until the call returns, and it writes into the entry and at most the length of the texts.
        asked(|entry, texts, found| unsafe { libc::getpwnam_r(name.as_ptr(), entry, texts.as_mut_ptr(), texts.len(), found) }, |entry| entry.pw_uid)
    }

    pub fn name_of(uid: u32) -> Option<String> {
        // SAFETY: the call writes into the entry and at most the length of the texts.
        let call = |entry, texts: &mut Texts, found| unsafe { libc::getpwuid_r(uid, entry, texts.as_mut_ptr(), texts.len(), found) };
        // SAFETY: the name is null or a text with an end in the buffer of the call.
        let name = asked(call, |entry| (!entry.pw_name.is_null()).then(|| unsafe { CStr::from_ptr(entry.pw_name) }.to_string_lossy().into_owned()));
        name.ok().flatten().flatten()
    }

    pub fn own_groups() -> Vec<u32> {
        // SAFETY: without room the call only counts, and then it writes at most as many numbers as there is room for.
        let mut groups = vec![0; usize::try_from(unsafe { libc::getgroups(0, ptr::null_mut()) }).unwrap_or(0)];
        let room = libc::c_int::try_from(groups.len()).unwrap_or(0);
        // SAFETY: as above.
        let read = unsafe { libc::getgroups(room, groups.as_mut_ptr()) };
        groups.truncate(usize::try_from(read).unwrap_or(0));
        // SAFETY: getegid reads a number of this process.
        groups.push(unsafe { libc::getegid() });
        groups
    }
}

/// Only Linux makes boxes, and only there are such accounts.
#[cfg(not(unix))]
mod system {
    pub fn uid_of(_: &str) -> Result<Option<u32>, String> {
        Ok(None)
    }

    pub fn name_of(_: u32) -> Option<String> {
        None
    }

    pub fn own_groups() -> Vec<u32> {
        Vec::new()
    }
}

#[cfg(test)]
#[path = "own_box_access_test.rs"]
pub mod tests;
