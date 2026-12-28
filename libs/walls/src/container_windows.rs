//! The container of one program on Windows: an AppContainer without any capability. The program opens only what names its container or every container (the
//! libraries of Windows), it reaches no network, also none of this machine, and it can neither read nor end the other processes of its account. No profile
//! of the account is needed, so the account of a service can make one.
//!
//! It is the usual form of a container and not the strict one ("less privileged"): that one wants a loaded profile, and no socket can be made in it.

use std::{
    ffi::{c_void, OsStr},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{LocalFree, RtlNtStatusToDosError, HANDLE},
    Security::{
        Authorization::{GetSecurityInfo, SetEntriesInAclW, SetSecurityInfo, EXPLICIT_ACCESS_W, GRANT_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID},
        CreateWellKnownSid, EqualSid, FreeSid, GetAce, GetTokenInformation,
        Isolation::DeriveAppContainerSidFromAppContainerName,
        TokenAppContainerSid, TokenCapabilities, TokenIsAppContainer, WinBuiltinAnyPackageSid, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
        INHERIT_ONLY_ACE, OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR, PSID, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_INFORMATION_CLASS, TOKEN_QUERY,
    },
    Storage::FileSystem::{
        GetFinalPathNameByHandleW, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        READ_CONTROL, WRITE_DAC,
    },
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

/// `ACCESS_ALLOWED_ACE_TYPE`.
const ALLOWS: u8 = 0;
/// The longest path of Windows, in 16-bit letters.
const LONGEST_PATH: usize = 32_768;
/// `SECURITY_MAX_SID_SIZE`, in words of 8 bytes.
const LONGEST_SID: usize = 9;

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn number(error: u32) -> io::Error {
    io::Error::from_raw_os_error(error.cast_signed())
}

/// The error of a call that gives it back, where 0 is none.
fn told(error: u32) -> io::Result<()> {
    if error == 0 { Ok(()) } else { Err(number(error)) }
}

/// A handle that a call of Windows has just made.
pub fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    // SAFETY: the callers give the answer of a call that makes a new handle, which nobody else has.
    if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(unsafe { OwnedHandle::from_raw_handle(handle) }) }
}

/// Memory of Windows that is given back when this goes.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: a call of Windows gave it out, and null is taken too.
        unsafe { LocalFree(self.0) };
    }
}

/// What the program may do with a place and all that is below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    /// Read, and start as a program.
    Read,
    /// Also connect to the sockets in it.
    Connect,
    Write,
}

impl Right {
    const fn mask(self) -> u32 {
        match self {
            Right::Read => FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            Right::Connect => FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            Right::Write => FILE_GENERIC_READ | FILE_GENERIC_EXECUTE | FILE_GENERIC_WRITE | DELETE,
        }
    }
}

/// A file or a folder that was opened, and where it really is.
pub struct Place {
    file: File,
    pub leads: PathBuf,
    is_folder: bool,
}

impl Place {
    /// # Errors
    ///
    /// The one of the system.
    pub fn open(path: &Path) -> io::Result<Place> {
        Place::with(path, READ_CONTROL | WRITE_DAC)
    }

    /// To look at its rights only.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn look(path: &Path) -> io::Result<Place> {
        Place::with(path, READ_CONTROL)
    }

    fn with(path: &Path, access: u32) -> io::Result<Place> {
        let file = OpenOptions::new().access_mode(access).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)?;
        let mut leads = vec![0u16; LONGEST_PATH];
        // SAFETY: the handle is open, and the call writes at most as many letters as there is room for.
        let length = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), leads.as_mut_ptr(), LONGEST_PATH as u32, 0) } as usize;
        if length == 0 || length > LONGEST_PATH {
            return Err(io::Error::last_os_error());
        }
        leads.truncate(length);
        let leads = PathBuf::from(std::ffi::OsString::from_wide(&leads));
        let is_folder = path.metadata()?.is_dir();
        Ok(Place { file, leads, is_folder })
    }

    fn rights(&self) -> io::Result<(*mut ACL, Local)> {
        let (mut list, mut about): (*mut ACL, PSECURITY_DESCRIPTOR) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the handle is open, and the pointers are to local values. `list` points into `about`.
        told(unsafe { GetSecurityInfo(self.file.as_raw_handle(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), &raw mut list, ptr::null_mut(), &raw mut about) })?;
        Ok((list, Local(about)))
    }

    /// What the list of this place gives `who`: the rights here, and those that what is made in it takes over.
    fn given(&self, who: &[PSID]) -> io::Result<(u32, u32)> {
        let (list, _about) = self.rights()?;
        if list.is_null() {
            // a place without a list is open to everybody
            return Ok((u32::MAX, u32::MAX));
        }
        let (mut here, mut below) = (0, 0);
        // SAFETY: the list lives until `_about` goes.
        for at in 0..u32::from(unsafe { (*list).AceCount }) {
            let mut entry = ptr::null_mut();
            // SAFETY: the number is one of the list.
            if unsafe { GetAce(list, at, &raw mut entry) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every entry begins with this head, and one of this kind is this struct with the number of an account at its end.
            let (kind, flags, mask, its) = unsafe {
                let head = entry.cast::<ACE_HEADER>().read_unaligned();
                let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
                (head.AceType, u32::from(head.AceFlags), (&raw const (*entry).Mask).read_unaligned(), (&raw mut (*entry).SidStart).cast::<c_void>())
            };
            // SAFETY: both are whole numbers of accounts; `its` is looked at only for the kind of entry that has one there.
            if kind != ALLOWS || !who.iter().any(|one| unsafe { EqualSid(*one, its) } != 0) {
                continue;
            }
            if flags & INHERIT_ONLY_ACE == 0 {
                here |= mask;
            }
            if flags & (CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE) == CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE {
                below |= mask;
            }
        }
        Ok((here, below))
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

/// The number that stands for every container.
fn every_container() -> io::Result<[u64; LONGEST_SID]> {
    let mut room = [0u64; LONGEST_SID];
    let mut size = size_of_val(&room) as u32;
    // SAFETY: the room is as large as the largest number.
    if unsafe { CreateWellKnownSid(WinBuiltinAnyPackageSid, ptr::null_mut(), room.as_mut_ptr().cast(), &raw mut size) } == 0 { Err(io::Error::last_os_error()) } else { Ok(room) }
}

impl Container {
    /// # Errors
    ///
    /// A name of more than 64 letters, or one with letters that Windows does not take.
    pub fn of(name: &str) -> io::Result<Container> {
        let (name, mut made) = (wide(name), ptr::null_mut());
        // SAFETY: the name ends with a zero, and the pointer is to a local value.
        let code = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &raw mut made) };
        // the lower half of such an answer is the error
        if code < 0 || made.is_null() { Err(number(code.cast_unsigned() & 0xFFFF)) } else { Ok(Container(made)) }
    }

    /// Whether the list of the place names this container or every one, for whatever right.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn is_named_by(&self, place: &Place) -> io::Result<bool> {
        let mut every = every_container()?;
        place.given(&[self.0, every.as_mut_ptr().cast()]).map(|rights| rights != (0, 0))
    }

    /// Names the container in the list of the place, beside those that stand there. What is in a folder, also later, takes it over. A place that opens
    /// itself to it already is left as it is.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn may(&self, right: Right, place: &Place) -> io::Result<()> {
        let mut every = every_container()?;
        let (here, below) = place.given(&[self.0, every.as_mut_ptr().cast()])?;
        let has = |given: u32| given & right.mask() == right.mask();
        if has(here) && (!place.is_folder || has(below)) {
            return Ok(());
        }
        let (before, _about) = place.rights()?;
        let mut entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: right.mask(),
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: if place.is_folder { CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE } else { 0 },
            ..Default::default()
        };
        (entry.Trustee.TrusteeForm, entry.Trustee.ptstrName) = (TRUSTEE_IS_SID, self.0.cast());
        let mut after = ptr::null_mut();
        // SAFETY: one entry, whose number is whole and lives until the call returns.
        let made = unsafe { SetEntriesInAclW(1, &raw const entry, before, &raw mut after) };
        let _after = Local(after.cast());
        told(made)?;
        // SAFETY: the handle is open, and the list was made by the call above.
        told(unsafe { SetSecurityInfo(place.file.as_raw_handle(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, ptr::null_mut(), ptr::null_mut(), after, ptr::null()) })
    }

    /// The rights of this process, closed into the container.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn token(&self) -> io::Result<OwnedHandle> {
        // every right that the kind of thing has
        const ALL: u32 = 0x000F_01FF;
        let (mut mine, mut made): (HANDLE, HANDLE) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the handle of this process needs no closing, and the pointer is to a local value.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &raw mut mine) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mine, make) = (own(mine)?, low_box()?);
        // SAFETY: no name, no capability and no handle is given, and the pointers are to values that live until the call returns.
        let status = unsafe { make(&raw mut made, mine.as_raw_handle(), ALL, ptr::null(), self.0, 0, ptr::null(), 0, ptr::null()) };
        if status < 0 {
            // SAFETY: the call takes a number.
            return Err(number(unsafe { RtlNtStatusToDosError(status) }));
        }
        own(made)
    }

    /// Whether the system says that this process is in the container and has no capability.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn holds(&self, process: BorrowedHandle<'_>) -> io::Result<bool> {
        let mut token = ptr::null_mut();
        // SAFETY: the handle is open, and the pointer is to a local value.
        if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &raw mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = own(token)?;
        let (is, sid, capabilities) = (about(&token, TokenIsAppContainer)?, about(&token, TokenAppContainerSid)?, about(&token, TokenCapabilities)?);
        // SAFETY: the first word of this answer is a pointer into the same answer, or null; the numbers of accounts are whole.
        let same = unsafe { sid.as_ptr().cast::<PSID>().read() };
        // SAFETY: as above.
        let same = !same.is_null() && unsafe { EqualSid(same, self.0) } != 0;
        // the first half of the first word is a number in both
        Ok(is[0] as u32 == 1 && same && capabilities[0] as u32 == 0)
    }
}

/// What the system says of a token, in words of 8 bytes, at least one.
fn about(token: &OwnedHandle, what: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut size = 0;
    // SAFETY: without room the call only says the size.
    unsafe { GetTokenInformation(token.as_raw_handle(), what, ptr::null_mut(), 0, &raw mut size) };
    let mut room = vec![0u64; (size as usize).div_ceil(8).max(1)];
    // SAFETY: the room has the size that is said here.
    if unsafe { GetTokenInformation(token.as_raw_handle(), what, room.as_mut_ptr().cast(), size_of_val(room.as_slice()) as u32, &raw mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(room)
}

/// `NtCreateLowBoxToken` stands in no header. The documented way to start a program in a container wants a profile folder of the account.
type LowBox = unsafe extern "system" fn(*mut HANDLE, HANDLE, u32, *const c_void, PSID, u32, *const c_void, u32, *const HANDLE) -> i32;

fn low_box() -> io::Result<LowBox> {
    let library = wide("ntdll.dll");
    // SAFETY: ntdll is in every process, and both names end with a zero.
    let found = unsafe { GetProcAddress(GetModuleHandleW(library.as_ptr()), c"NtCreateLowBoxToken".as_ptr().cast()) }.ok_or(io::ErrorKind::Unsupported)?;
    // SAFETY: the function has these arguments since Windows 8.
    Ok(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, LowBox>(found) })
}
