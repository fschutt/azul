//! What this crate asks of Windows that std does not tell (ARCH28 RF49 / AR5a-9).
//!
//! std gives a file's size, times and attributes on Windows. It gives no file identity (the volume
//! serial number and the file index `GetFileInformationByHandle` returns), no change time, no
//! reparse tag, no free space, no name of the file system, and its rename cannot be told to write
//! through. Without them a Windows file had `ino = dev = ctime = 0` - "no identity" (AZ-W6) -, the
//! disk-reserve guard was off because the free space of a disk was "unknown" and unknown was read
//! as endless (AZ-W3), a FAT32 stick took 4 GiB and then failed in the middle of a file, and every
//! reparse point was a link (AZ-W15).
//!
//! The module has two halves.
//!
//! - **The model** has no system call and is built, and tested, on every host - the policy tests
//!   run with Windows' numbers on a Mac and on Linux: FILETIME arithmetic, what a reparse point makes
//!   of an entry, how the numbers of a handle become a [`Stat`], which file systems cap a file, which
//!   errors say "another program has it".
//! - **The calls** are `cfg(windows)` and thin: each fills an [`Info`] (or answers one number) and
//!   hands it to the model. Nothing here runs without a Windows machine; the CI job
//!   `windows_storage_check` builds it, and `cargo test -p azlin-storage --features encryption win`
//!   on a Windows machine runs its tests (`windows_` in their names).
//!
//! A policy that differs by system takes a [`crate::name::System`] as a value - `System::here()` is the
//! one place that asks which system this is - so it is tested for Windows on every host; the
//! dispatch to this file is by `cfg`.

use std::io;

use crate::root::{Kind, Stat};

// ---- The model: nothing here asks the system anything ----

/// `FILE_ATTRIBUTE_READONLY`.
pub const ATTR_READONLY: u32 = 0x0000_0001;
/// `FILE_ATTRIBUTE_DIRECTORY`.
pub const ATTR_DIRECTORY: u32 = 0x0000_0010;
/// `FILE_ATTRIBUTE_REPARSE_POINT`: a link, a mount point, or a file a filter driver serves.
pub const ATTR_REPARSE_POINT: u32 = 0x0000_0400;
/// `FILE_ATTRIBUTE_OFFLINE`: the bytes are on slow storage; reading them recalls them.
pub const ATTR_OFFLINE: u32 = 0x0000_1000;
/// `FILE_ATTRIBUTE_RECALL_ON_OPEN` (a cloud placeholder: opening it downloads it).
pub const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
/// `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` (a cloud placeholder: reading it downloads it).
pub const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

/// A tag with this bit set names another file system object - a symbolic link, a junction, a
/// volume mount point, a WSL link - whose target a path walks into.
const TAG_NAME_SURROGATE: u32 = 0x2000_0000;
/// `IO_REPARSE_TAG_WOF`: a file compressed by the Windows Overlay Filter (CompactOS); it reads as
/// itself.
const TAG_WOF: u32 = 0x8000_0017;
/// `IO_REPARSE_TAG_DEDUP`: a file the data deduplication service stores in chunks; it reads as itself.
const TAG_DEDUP: u32 = 0x8000_0013;
/// `IO_REPARSE_TAG_ONEDRIVE`: OneDrive's older placeholders.
const TAG_ONEDRIVE: u32 = 0x8000_0021;
/// `IO_REPARSE_TAG_CLOUD` and its sixteen variants (`CLOUD_1` .. `CLOUD_F`, which differ in the
/// bits of [`TAG_CLOUD_MASK`]): the Cloud Files API's placeholders (OneDrive Files On-Demand).
const TAG_CLOUD: u32 = 0x9000_001A;
const TAG_CLOUD_MASK: u32 = 0x0000_F000;

/// 100-nanosecond ticks from 1601-01-01 (a FILETIME's zero) to 1970-01-01.
const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// A FILETIME - 100 ns ticks since 1601 - as nanoseconds since 1970. 0 for 1970 itself and before
/// it: the value every [`Stat`] time has "where unknown" (the Unix side clamps the same way).
#[must_use]
pub fn filetime_ns(ticks: i64) -> u64 {
    if ticks <= UNIX_EPOCH_TICKS {
        return 0;
    }
    ((ticks - UNIX_EPOCH_TICKS) as u64).saturating_mul(100)
}

/// The 64-bit file index a handle's information gives, from its two halves.
#[must_use]
pub fn file_index(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// Whether a reparse point with this tag reads as the file or folder itself: the placeholders of a
/// sync provider, a compressed file, a deduplicated one. Every other tag - above all those that
/// name another object - is a link: nothing is read or walked through it.
#[must_use]
pub fn is_transparent_tag(tag: u32) -> bool {
    if tag & TAG_NAME_SURROGATE != 0 {
        return false;
    }
    matches!(tag, TAG_WOF | TAG_DEDUP | TAG_ONEDRIVE) || tag & !TAG_CLOUD_MASK == TAG_CLOUD
}

/// What an entry with these attributes and this reparse tag (0 when it is none or the tag could not
/// be read) is for a sync: a folder, a file, or a [`Kind::Link`] - something that is not read, not
/// walked into and not taken for deleted.
///
/// A file whose bytes are not on this computer - a cloud placeholder that reading would download,
/// an offline file that reading would recall - is a link too: hashing every placeholder of a
/// OneDrive folder would download all of it. A folder placeholder is a folder (listing it asks for
/// names, not for bytes).
#[must_use]
pub fn kind_of(attributes: u32, reparse_tag: u32) -> Kind {
    let folder = attributes & ATTR_DIRECTORY != 0;
    if attributes & ATTR_REPARSE_POINT != 0 {
        if !is_transparent_tag(reparse_tag) {
            return Kind::Link;
        }
        if !folder
            && attributes & (ATTR_RECALL_ON_DATA_ACCESS | ATTR_RECALL_ON_OPEN | ATTR_OFFLINE) != 0
        {
            return Kind::Link;
        }
    } else if !folder && attributes & ATTR_OFFLINE != 0 {
        return Kind::Link;
    }
    if folder {
        Kind::Dir
    } else {
        Kind::File
    }
}

/// What the system said of one file or folder, as plain numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub attributes: u32,
    /// The reparse tag; 0 when the entry is no reparse point or the tag could not be read.
    pub reparse_tag: u32,
    pub size: u64,
    /// The last write, as a FILETIME.
    pub written: i64,
    /// The change time (any change of data or metadata), as a FILETIME; 0 when the system did not
    /// give one - then it is not compared.
    pub changed: i64,
    /// The volume's serial number.
    pub volume: u64,
    /// The file index within the volume; 0 when there is none.
    pub index: u64,
    /// The file system's file id is wider than the 64-bit index (ReFS): the index alone does not
    /// name one file, so the file has no identity here.
    pub wide_id: bool,
    pub links: u32,
}

impl Info {
    /// What the entry is ([`kind_of`]).
    #[must_use]
    pub fn kind(&self) -> Kind {
        kind_of(self.attributes, self.reparse_tag)
    }

    /// The same as a [`Stat`]: the volume serial number and the file index are `dev` and `ino` -
    /// both 0 where the file has no identity (an index of 0, or an id wider than the index).
    #[must_use]
    pub fn stat(&self) -> Stat {
        let known = self.index != 0 && !self.wide_id;
        Stat {
            kind: self.kind(),
            size: self.size,
            mtime_ns: filetime_ns(self.written),
            ctime_ns: filetime_ns(self.changed),
            ino: if known { self.index } else { 0 },
            dev: if known { self.volume } else { 0 },
            mode: if self.attributes & ATTR_READONLY != 0 {
                0o444
            } else {
                0o644
            },
            nlink: u64::from(self.links),
        }
    }
}

/// The largest file FAT and FAT32 hold: 4 GiB less one byte. The one number: the macOS and Linux
/// probes of [`crate::root::file_size_limit`] answer it too.
pub const FAT_FILE_MAX: u64 = (1 << 32) - 1;

/// The largest file the file system called `name` (as `GetVolumeInformation` names it: `NTFS`,
/// `FAT32`, `exFAT`, `ReFS`) holds, when that is below what a sync meets; `None` for the others.
#[must_use]
pub fn fat_cap(name: &str) -> Option<u64> {
    let name = name.trim();
    (name.eq_ignore_ascii_case("FAT32") || name.eq_ignore_ascii_case("FAT")).then_some(FAT_FILE_MAX)
}

/// Whether `path`, a resolved path as `GetFinalPathNameByHandle` writes it (`\\?\C:\...`, links
/// and junctions resolved, the names as stored), lies at or below `root`, another one: at a
/// component boundary (`C:\sync2` is not below `C:\sync`), without regard to case (Windows ignores
/// it).
#[must_use]
pub fn is_under(root: &str, path: &str) -> bool {
    let root = root.trim_end_matches('\\').to_lowercase();
    let path = path.to_lowercase();
    path == root
        || path
            .strip_prefix(root.as_str())
            .is_some_and(|rest| rest.starts_with('\\'))
}

/// The extended-length form of the absolute Windows path `full` - `C:\a` as `\\?\C:\a`,
/// `\\server\share\a` as `\\?\UNC\server\share\a` -, which the system takes past 260 characters.
/// `None` for a path that is already `\\?\` or `\\.\` (it needs nothing) and for one that is not
/// absolute. std does this for its own calls; the wide calls of this module do it themselves.
#[must_use]
pub fn verbatim_text(full: &str) -> Option<String> {
    if full.starts_with(r"\\?\") || full.starts_with(r"\\.\") {
        return None;
    }
    if let Some(share) = full.strip_prefix(r"\\") {
        return Some(format!(r"\\?\UNC\{share}"));
    }
    let bytes = full.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\')
        .then(|| format!(r"\\?\{full}"))
}

/// A path of this many bytes or more is given to the wide calls in its extended-length form.
pub const LONG_PATH: usize = 240;

/// `ERROR_SHARING_VIOLATION`: another program has the file open and does not share it.
pub const ERROR_SHARING_VIOLATION: i32 = 32;
/// `ERROR_LOCK_VIOLATION`: another program has locked the part of the file asked for.
pub const ERROR_LOCK_VIOLATION: i32 = 33;

/// Whether the Windows error number `code` says another program has the file (open without sharing
/// it, or a range of it locked): the file is not broken, it is busy.
#[must_use]
pub fn is_held_open_code(code: i32) -> bool {
    matches!(code, ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
}

/// Whether `e` says another program holds the file ([`is_held_open_code`]). On other systems no
/// error says it: their numbers 32 and 33 are other errors.
#[must_use]
pub fn is_held_open(e: &io::Error) -> bool {
    #[cfg(windows)]
    {
        e.raw_os_error().is_some_and(is_held_open_code)
    }
    #[cfg(not(windows))]
    {
        let _ = e;
        false
    }
}

/// The waits, in milliseconds, between the tries of a rename another program holds up (a virus
/// scanner or an indexer has the new file open for a moment): five tries after the first, a second
/// at most.
pub const HELD_BACKOFF_MS: [u64; 5] = [20, 50, 120, 300, 600];

/// What making something private to this user came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Private {
    /// The access list holds this user, the system and the administrators, and nobody else; what
    /// is made inside a private folder inherits it.
    Kept,
    /// The file system keeps no access lists (FAT, exFAT): there is nobody to keep out, as with a
    /// Unix `chmod` on such a disk.
    NoAcls,
}

/// Whether `text` has the shape of a SID string (`S-1-5-21-...`): the one thing that is put into
/// an access list's text.
#[must_use]
pub fn is_sid_string(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("S-1-") else {
        return false;
    };
    !rest.is_empty()
        && !rest.starts_with('-')
        && !rest.ends_with('-')
        && !rest.contains("--")
        && rest.chars().all(|c| c.is_ascii_digit() || c == '-')
}

/// The access list of something private to the user, as SDDL: protected (nothing is inherited from
/// the folder above - a data volume's root grants its users read), full access for the system
/// (backup and virus scanners), the administrators and the user `user_sid`; for a folder, inherited
/// by what is made inside. `None` for a `user_sid` that is no SID string.
#[must_use]
pub fn private_sddl(user_sid: &str, folder: bool) -> Option<String> {
    if !is_sid_string(user_sid) {
        return None;
    }
    let inherit = if folder { "OICI" } else { "" };
    Some(format!(
        "D:P(A;{inherit};FA;;;SY)(A;{inherit};FA;;;BA)(A;{inherit};FA;;;{user_sid})"
    ))
}

/// The access list and the owner of something that counts for every user of the computer, as SDDL: the system and the administrators may do
/// everything, and nobody else may even look. The owner is the group of the administrators, because an owner may write the list: a file that Anna
/// made as an administrator and that belongs to her can be changed by each program that she starts later without that right.
#[must_use]
pub fn computers_sddl(folder: bool) -> String {
    let inherit = if folder { "OICI" } else { "" };
    format!("O:BAD:P(A;{inherit};FA;;;SY)(A;{inherit};FA;;;BA)")
}

/// Whether the Windows error number `code` says that only an administrator can do this (`ERROR_ACCESS_DENIED`, `ERROR_INVALID_OWNER`,
/// `ERROR_PRIVILEGE_NOT_HELD`).
#[must_use]
pub fn needs_an_administrator(code: i32) -> bool {
    matches!(code, 5 | 1307 | 1314)
}

/// Whether the Windows error number `code` says the file system keeps no access lists
/// (`ERROR_INVALID_FUNCTION`, `ERROR_NOT_SUPPORTED`).
#[must_use]
pub fn means_no_acls(code: i32) -> bool {
    matches!(code, 1 | 50)
}

/// The right to write the access list.
const WRITE_DAC: u32 = 0x4_0000;

/// One entry of an access list that gives rights: whom, as the text of the SID, and which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub sid: String,
    /// The access mask, as Windows counts it (`FILE_READ_DATA` is 1).
    pub mask: u32,
}

/// What somebody else must not be able to do with a file or folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    /// Read a file or change it: the question for a file that holds a secret.
    ReadOrChange,
    /// Change a file: the question for a file that says what a program does.
    Change,
    /// Take away a folder or what others keep in it, and so put a file of their own at its name.
    TakeAway,
    /// Put something into a folder, or take away the folder or what is in it: the question for a folder whose files count for every user.
    AddOrTakeAway,
}

impl Right {
    /// The bits of an access mask that give this right. Whoever may change the access list or the owner gives himself the rest.
    #[must_use]
    pub const fn mask(self) -> u32 {
        const READ_DATA: u32 = 0x1;
        const WRITE_DATA: u32 = 0x2;
        const APPEND_DATA: u32 = 0x4;
        const DELETE_CHILD: u32 = 0x40;
        const DELETE: u32 = 0x1_0000;
        const WRITE_OWNER: u32 = 0x8_0000;
        const GENERIC_ALL: u32 = 0x1000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const GENERIC_READ: u32 = 0x8000_0000;
        const OWN: u32 = WRITE_DAC | WRITE_OWNER | GENERIC_ALL;
        const CHANGE: u32 = OWN | WRITE_DATA | APPEND_DATA | DELETE | GENERIC_WRITE;
        match self {
            Right::ReadOrChange => CHANGE | READ_DATA | GENERIC_READ,
            Right::Change => CHANGE,
            // DELETE is the folder itself: whoever may take it away puts one of his own at its name.
            Right::TakeAway => OWN | DELETE_CHILD | DELETE,
            // For a folder these two bits are "add a file" and "add a folder".
            Right::AddOrTakeAway => CHANGE | DELETE_CHILD,
        }
    }
}

/// Who besides this user, the system and the administrators has a right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Others {
    Nobody,
    /// These, each as the text of the SID (`S-1-5-32-545` are the users of the computer).
    These(Vec<String>),
    /// Everybody: the file has no access list, or its file system keeps none (FAT, exFAT).
    Everybody,
}

impl Others {
    /// Whether every user of the computer or the network is among them, and not only somebody whom a person named.
    #[must_use]
    pub fn is_everybody(&self) -> bool {
        /// Everyone, the network, whoever sits at the computer, anonymous ones, the authenticated ones, the users, the guests.
        const MANY: [&str; 7] = ["S-1-1-0", "S-1-5-2", "S-1-5-4", "S-1-5-7", "S-1-5-11", "S-1-5-32-545", "S-1-5-32-546"];
        match self {
            Others::Nobody => false,
            Others::These(sids) => sids.iter().any(|sid| MANY.contains(&sid.as_str())),
            Others::Everybody => true,
        }
    }
}

/// The SID of the system itself.
const SYSTEM: &str = "S-1-5-18";

/// The SID of the group of the administrators of this computer.
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// Whether a SID is the group of the administrators of a domain, who are administrators of each of its computers: the number 512 at the end is
/// theirs alone.
fn is_domain_admins(sid: &str) -> bool {
    sid.starts_with("S-1-5-21-") && sid.ends_with("-512")
}

/// Who besides `user_sid`, the system and the administrators has `right`. `grants` is the access list; `None` when there is none, which gives
/// everybody every right. An entry that refuses is not counted: it could only make the answer too strict, never too mild.
#[must_use]
pub fn others(grants: Option<&[Grant]>, user_sid: &str, right: Right) -> Others {
    /// The system, the administrators, and the owner of the file, who stands in the list with a name of his own too.
    const TRUSTED: [&str; 3] = [SYSTEM, ADMINISTRATORS, "S-1-3-4"];
    let Some(grants) = grants else {
        return Others::Everybody;
    };
    let mut found: Vec<String> = grants
        .iter()
        .filter(|grant| grant.mask & right.mask() != 0)
        .filter(|grant| grant.sid != user_sid && !TRUSTED.contains(&grant.sid.as_str()) && !is_domain_admins(&grant.sid))
        .map(|grant| grant.sid.clone())
        .collect();
    found.sort();
    found.dedup();
    if found.is_empty() {
        Others::Nobody
    } else {
        Others::These(found)
    }
}

/// Whose a file or folder is, and who may do what with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The owner, as the text of the SID.
    pub owner: String,
    /// The entries of the access list; `None` when there is none, which gives everybody every right.
    pub grants: Option<Vec<Grant>>,
}

impl Listed {
    /// Who besides `user_sid`, the system and the administrators has `right`. The owner may write the access list, whatever stands in it, so
    /// he has every right.
    #[must_use]
    pub fn others(&self, user_sid: &str, right: Right) -> Others {
        let with_the_owner = self.grants.as_ref().map(|grants| {
            let owner = Grant { sid: self.owner.clone(), mask: WRITE_DAC };
            grants.iter().cloned().chain([owner]).collect::<Vec<Grant>>()
        });
        others(with_the_owner.as_deref(), user_sid, right)
    }
}

/// Why something that counts for every user of the computer is not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotTheComputers {
    /// It belongs to this one, as the text of the SID, who can change it at any time.
    Owner(String),
    /// These have the right too.
    OpenTo(Others),
}

/// Whether something that counts for every user of the computer is in the hands of its administrators alone. Who runs this program does not
/// matter: the answer is the same for Anna, for Bob and for a task that runs as the system. `None` stands for a disk that keeps no access lists.
///
/// Example: every user may make a folder in `C:\ProgramData`. Bob makes `azdrive` there, with a `config` in it that names his own drive. Without this
/// question the next backup of Anna would go to Bob.
///
/// # Errors
///
/// [`NotTheComputers`] says who can change it.
pub fn of_the_computer(listed: Option<&Listed>, right: Right) -> Result<(), NotTheComputers> {
    let Some(listed) = listed else {
        return Err(NotTheComputers::OpenTo(Others::Everybody));
    };
    let owner = listed.owner.as_str();
    if owner != SYSTEM && owner != ADMINISTRATORS && !is_domain_admins(owner) {
        return Err(NotTheComputers::Owner(listed.owner.clone()));
    }
    // No person is asked for, so nobody counts besides the system and the administrators.
    match listed.others(SYSTEM, right) {
        Others::Nobody => Ok(()),
        others => Err(NotTheComputers::OpenTo(others)),
    }
}

/// Who besides the system and the administrators has `right`, whoever runs this program. `None` stands for a disk that keeps no access lists.
#[must_use]
pub fn others_than_the_system(listed: Option<&Listed>, right: Right) -> Others {
    listed.map_or(Others::Everybody, |listed| listed.others(SYSTEM, right))
}

// ---- The calls: Windows only ----

#[cfg(windows)]
pub use sys::{
    account_name, file_system_name, final_path, free_space, fstat, give_to_the_computer, lies_in_a_folder_of_the_computer, listed,
    listed_open, lstat, make_dir_of_the_computer, make_private, open_dir, others_of, others_with, rename, resolved, runs_as_the_system, stat,
};

#[cfg(windows)]
mod sys {
    use std::{
        ffi::c_void,
        fs::{File, OpenOptions},
        io,
        mem::size_of,
        os::windows::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::Path,
        sync::Arc,
        time::Duration,
    };

    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW,
                GetNamedSecurityInfoW, GetSecurityInfo, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            GetAce, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation, LookupAccountSidW,
            TokenUser, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE,
            OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{
            CreateDirectoryW, FileAttributeTagInfo, FileBasicInfo, FileIdInfo, GetDiskFreeSpaceExW,
            GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
            GetVolumeInformationByHandleW, GetVolumeInformationW, GetVolumePathNameW, MoveFileExW, BY_HANDLE_FILE_INFORMATION,
            FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
            VOLUME_NAME_DOS,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    use super::{
        computers_sddl, file_index, is_held_open, means_no_acls, of_the_computer, private_sddl, verbatim_text,
        Grant, Info, Listed, Others, Private, Right, SYSTEM,
        ATTR_REPARSE_POINT, HELD_BACKOFF_MS, LONG_PATH, WRITE_DAC,
    };
    use crate::root::Stat;

    /// `ERROR_ACCESS_DENIED`.
    const ERROR_ACCESS_DENIED: i32 = 5;

    /// `path` as the wide calls need it: a long one (std converts for its own calls; these calls
    /// do not) in its extended-length form, made absolute first; a short one as it is.
    fn extended(path: &Path) -> std::borrow::Cow<'_, Path> {
        if path.as_os_str().len() < LONG_PATH {
            return std::borrow::Cow::Borrowed(path);
        }
        match std::path::absolute(path) {
            Ok(full) => match full.to_str().and_then(verbatim_text) {
                Some(text) => std::borrow::Cow::Owned(std::path::PathBuf::from(text)),
                None => std::borrow::Cow::Owned(full),
            },
            Err(_) => std::borrow::Cow::Borrowed(path),
        }
    }

    /// `path` as the NUL-terminated UTF-16 the wide calls take; a NUL inside it would end the path
    /// early (at another file), so such a path is refused.
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let path = extended(path);
        let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a NUL in the path",
            ));
        }
        units.push(0);
        Ok(units)
    }

    /// The folder or file at `path` opened for its attributes only: no data access, so no sharing
    /// violation can come of another program holding it. With `follow` false a reparse point is
    /// opened as itself.
    fn open_attributes(path: &Path, follow: bool) -> io::Result<File> {
        let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
        if !follow {
            flags |= FILE_FLAG_OPEN_REPARSE_POINT;
        }
        OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(flags)
            .open(path)
    }

    /// The folder or file at `path` opened for its attributes only, links followed: a handle to ask
    /// [`final_path`] about.
    pub fn open_dir(path: &Path) -> io::Result<File> {
        open_attributes(path, true)
    }

    /// The path the system resolves `file` to, as `\\?\C:\...` (or `\\?\UNC\server\share\...`): links and
    /// junctions resolved, the names as stored. Where a file really is, whatever path it was opened
    /// by.
    pub fn final_path(file: &File) -> io::Result<String> {
        /// Longer than any path the system writes (32 767 units).
        const MOST: usize = 32 * 1024;
        let handle = file.as_raw_handle();
        let mut buffer = vec![0u16; 512];
        loop {
            // SAFETY: `handle` is open for the call and the buffer is as long as said.
            let len = unsafe {
                GetFinalPathNameByHandleW(
                    handle,
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    VOLUME_NAME_DOS,
                )
            } as usize;
            if len == 0 {
                return Err(io::Error::last_os_error());
            }
            if len < buffer.len() {
                return Ok(String::from_utf16_lossy(&buffer[..len]));
            }
            // Too small: `len` is the size needed, the terminating NUL included.
            if len > MOST {
                return Err(io::Error::other("a path longer than the system writes"));
            }
            buffer.resize(len, 0);
        }
    }

    /// The path the folder `path` resolves to, once; `None` when the system does not say.
    pub fn resolved(path: &Path) -> Option<Arc<str>> {
        let folder = open_attributes(path, true).ok()?;
        final_path(&folder).ok().map(Arc::from)
    }

    /// One `GetFileInformationByHandleEx` class into `out`.
    fn by_class<T>(handle: HANDLE, class: i32, out: &mut T) -> bool {
        // SAFETY: `handle` is open for the call (the caller holds the file it came from), `out` is a
        // plain `repr(C)` struct of the size passed.
        unsafe {
            GetFileInformationByHandleEx(
                handle,
                class,
                (out as *mut T).cast::<c_void>(),
                size_of::<T>() as u32,
            ) != 0
        }
    }

    /// What the system says of the file `handle` is open on. The handle needs the right to read
    /// attributes (every read handle has it; the files this crate makes are opened to read and write
    /// for that).
    fn info_of_handle(handle: HANDLE) -> io::Result<Info> {
        let mut by_handle = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: as `by_class`; the struct is the one this call fills.
        if unsafe { GetFileInformationByHandle(handle, &mut by_handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // The change time is not in the information above. A system that does not give it leaves it
        // 0, which no comparison uses.
        let mut basic = FILE_BASIC_INFO::default();
        let changed = if by_class(handle, FileBasicInfo, &mut basic) {
            basic.ChangeTime
        } else {
            0
        };
        // A reparse point's tag says whether it is a link or a file a filter serves; a tag that
        // cannot be read stays 0, which is a link (nothing is read through it).
        let mut reparse_tag = 0;
        if by_handle.dwFileAttributes & ATTR_REPARSE_POINT != 0 {
            let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
            if by_class(handle, FileAttributeTagInfo, &mut tag) {
                reparse_tag = tag.ReparseTag;
            }
        }
        // ReFS gives files 128-bit ids; its 64-bit index does not name one file. NTFS' id is the
        // index with zeros above it. A system that cannot answer keeps the index it has.
        let mut id = FILE_ID_INFO::default();
        let wide_id = by_class(handle, FileIdInfo, &mut id)
            && id.FileId.Identifier[8..].iter().any(|byte| *byte != 0);
        Ok(Info {
            attributes: by_handle.dwFileAttributes,
            reparse_tag,
            size: (u64::from(by_handle.nFileSizeHigh) << 32) | u64::from(by_handle.nFileSizeLow),
            written: filetime_ticks(
                by_handle.ftLastWriteTime.dwHighDateTime,
                by_handle.ftLastWriteTime.dwLowDateTime,
            ),
            changed,
            volume: u64::from(by_handle.dwVolumeSerialNumber),
            index: file_index(by_handle.nFileIndexHigh, by_handle.nFileIndexLow),
            wide_id,
            links: by_handle.nNumberOfLinks,
        })
    }

    fn filetime_ticks(high: u32, low: u32) -> i64 {
        i64::try_from(file_index(high, low)).unwrap_or(i64::MAX)
    }

    /// What std's own metadata says, for an entry that would not open for its attributes (an access
    /// control list that denies even that): no identity, no change time, every reparse point a link.
    fn info_of_metadata(meta: &std::fs::Metadata) -> Info {
        Info {
            attributes: meta.file_attributes(),
            reparse_tag: 0,
            size: meta.len(),
            written: i64::try_from(meta.last_write_time()).unwrap_or(i64::MAX),
            changed: 0,
            volume: 0,
            index: 0,
            wide_id: false,
            links: 1,
        }
    }

    fn info_at(path: &Path, follow: bool) -> io::Result<Info> {
        match open_attributes(path, follow) {
            Ok(file) => info_of_handle(file.as_raw_handle()),
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => {
                let meta = if follow {
                    std::fs::metadata(path)
                } else {
                    std::fs::symlink_metadata(path)
                }?;
                Ok(info_of_metadata(&meta))
            }
            Err(e) => Err(e),
        }
    }

    /// The `lstat` of the entry at `path`: a reparse point is itself.
    pub fn lstat(path: &Path) -> io::Result<Stat> {
        info_at(path, false).map(|info| info.stat())
    }

    /// The `stat` of the entry at `path`, a link followed.
    pub fn stat(path: &Path) -> io::Result<Stat> {
        info_at(path, true).map(|info| info.stat())
    }

    /// The `fstat` of an open file.
    pub fn fstat(file: &File) -> io::Result<Stat> {
        info_of_handle(file.as_raw_handle()).map(|info| info.stat())
    }

    /// The bytes free for this user on the disk of `path` (quotas counted). `path` is a folder of the
    /// disk; a UNC share needs its trailing backslash.
    pub fn free_space(path: &Path) -> io::Result<u64> {
        let mut folder = path.as_os_str().to_os_string();
        if !folder.to_string_lossy().ends_with('\\') {
            folder.push("\\");
        }
        let folder = wide(Path::new(&folder))?;
        let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
        // SAFETY: a NUL-terminated wide path and three out-pointers to u64s that live across the call.
        if unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut available, &mut total, &mut free) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(available)
    }

    /// `FILE_PERSISTENT_ACLS`: the file system keeps access lists.
    const FILE_PERSISTENT_ACLS: u32 = 0x0000_0008;

    /// What `GetVolumeInformation` says of the volume `path` is on: its file system's flags and name.
    fn volume_info(path: &Path) -> io::Result<(u32, String)> {
        const ROOT: usize = 1024;
        const NAME: usize = 64;
        let path = wide(path)?;
        let mut root = vec![0u16; ROOT];
        // SAFETY: a NUL-terminated wide path and a buffer of the length passed.
        if unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), ROOT as u32) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mut flags, mut name) = (0u32, vec![0u16; NAME]);
        // SAFETY: `root` is NUL-terminated by the call above; the flags and the name buffer (of the
        // length passed) live across the call; the other out-pointers are null, which it allows.
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut flags,
                name.as_mut_ptr(),
                NAME as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let end = name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(name.len());
        let name = std::ffi::OsString::from_wide(&name[..end])
            .to_string_lossy()
            .into_owned();
        Ok((flags, name))
    }

    /// The name of the file system of the volume `path` is on (`NTFS`, `FAT32`, `exFAT`, `ReFS`).
    pub fn file_system_name(path: &Path) -> io::Result<String> {
        volume_info(path).map(|(_, name)| name)
    }

    /// Whether the volume of `path` keeps access lists.
    fn keeps_acls(path: &Path) -> io::Result<bool> {
        volume_info(path).map(|(flags, _)| flags & FILE_PERSISTENT_ACLS != 0)
    }

    /// The text of a NUL-terminated UTF-16 string the system allocated.
    ///
    /// # Safety
    ///
    /// `text` points at a NUL-terminated UTF-16 string.
    unsafe fn text_of(text: *const u16) -> String {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }

    /// A SID as its text (`S-1-5-18`).
    ///
    /// # Safety
    ///
    /// `sid` points at a SID.
    unsafe fn sid_text(sid: PSID) -> io::Result<String> {
        let mut text: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        // `text` is the NUL-terminated string the call allocated; freed once, here.
        let words = text_of(text);
        LocalFree(text.cast::<c_void>());
        Ok(words)
    }

    /// The entries of an access list that give rights on the file or folder itself.
    ///
    /// # Safety
    ///
    /// `dacl` points at an access list.
    unsafe fn grants_of(dacl: *const ACL) -> io::Result<Vec<Grant>> {
        /// `ACCESS_ALLOWED_ACE_TYPE`, and the same with a condition at its end (`ACCESS_ALLOWED_CALLBACK_ACE_TYPE`).
        const ALLOWED: [u8; 2] = [0, 9];
        /// `ACCESS_DENIED_ACE_TYPE`, and the same with a condition.
        const DENIED: [u8; 2] = [1, 10];
        let mut grants = Vec::new();
        for index in 0..u32::from((*dacl).AceCount) {
            let mut entry: *mut c_void = std::ptr::null_mut();
            if GetAce(dacl, index, &mut entry) == 0 {
                return Err(io::Error::last_os_error());
            }
            let head = *entry.cast::<ACE_HEADER>();
            // one that is only handed on to what is made inside, or that refuses
            if u32::from(head.AceFlags) & INHERIT_ONLY_ACE != 0 || DENIED.contains(&head.AceType) {
                continue;
            }
            if !ALLOWED.contains(&head.AceType) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the access list has an entry of the kind {}, which no file has", head.AceType),
                ));
            }
            let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
            let sid = std::ptr::addr_of_mut!((*entry).SidStart).cast::<c_void>();
            grants.push(Grant { sid: sid_text(sid)?, mask: (*entry).Mask });
        }
        Ok(grants)
    }

    /// Whose the file or folder at `path` is, and its access list. `None` when its disk keeps none (FAT, exFAT).
    ///
    /// # Errors
    ///
    /// The list cannot be read. That is no answer: the caller must not take it for "nobody else".
    pub fn listed(path: &Path) -> io::Result<Option<Listed>> {
        if !keeps_acls(path)? {
            return Ok(None);
        }
        let target = wide(path)?;
        // SAFETY: a NUL-terminated wide path, and out-pointers that live across the call.
        listed_by(|owner, dacl, descriptor| unsafe {
            GetNamedSecurityInfoW(
                target.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                owner,
                std::ptr::null_mut(),
                dacl,
                std::ptr::null_mut(),
                descriptor,
            )
        })
        .map(Some)
    }

    /// As [`listed`], for a file that is open for reading: the answer is about the file that is read, whatever is at its name by now.
    ///
    /// # Errors
    ///
    /// As [`listed`].
    pub fn listed_open(file: &File) -> io::Result<Option<Listed>> {
        let handle = file.as_raw_handle();
        let mut flags = 0u32;
        // SAFETY: the handle is open for the call, and the flags live across it. The other out-pointers are null, which it allows.
        let known = unsafe {
            GetVolumeInformationByHandleW(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut flags,
                std::ptr::null_mut(),
                0,
            )
        };
        if known == 0 {
            return Err(io::Error::last_os_error());
        }
        if flags & FILE_PERSISTENT_ACLS == 0 {
            return Ok(None);
        }
        // SAFETY: the handle is open for the call and has the right to read the list, as every handle for reading; the out-pointers live across it.
        listed_by(|owner, dacl, descriptor| unsafe {
            GetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                owner,
                std::ptr::null_mut(),
                dacl,
                std::ptr::null_mut(),
                descriptor,
            )
        })
        .map(Some)
    }

    /// The owner and the access list that `ask` gets from the system. It answers with the number of an error, 0 for none, and fills a pointer to the
    /// owner, one to the list and one to the descriptor that both stand in.
    fn listed_by(ask: impl FnOnce(&mut PSID, &mut *mut ACL, &mut PSECURITY_DESCRIPTOR) -> u32) -> io::Result<Listed> {
        let mut owner: PSID = std::ptr::null_mut();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let code = ask(&mut owner, &mut dacl, &mut descriptor);
        if code != 0 {
            return Err(i32::try_from(code).map_or_else(|_| io::Error::other("the access list was not given"), io::Error::from_raw_os_error));
        }
        let answer = (|| {
            if owner.is_null() {
                // It was asked for, and it may write the access list: without its name there is no answer.
                return Err(io::Error::new(io::ErrorKind::InvalidData, "the access list names no owner"));
            }
            // SAFETY: the owner and the access list of the descriptor the call above made, which is freed after this.
            let owner = unsafe { sid_text(owner) }?;
            let grants = if dacl.is_null() {
                None
            } else {
                // SAFETY: as above.
                Some(unsafe { grants_of(dacl) }?)
            };
            Ok(Listed { owner, grants })
        })();
        // SAFETY: the descriptor that the system allocated for this answer, freed once.
        unsafe { LocalFree(descriptor) };
        answer
    }

    /// Who besides this user, the system and the administrators has `right` on the file or folder at `path`: read from its access list, and from
    /// its owner, who may change that list. A program that runs as the system asks for the system alone, and the owner counts as somebody else:
    /// every user may put a file into `C:\ProgramData`, so a file there that belongs to Bob is Bob's word and not the word of the computer.
    ///
    /// # Errors
    ///
    /// As [`listed`].
    pub fn others_with(path: &Path, right: Right) -> io::Result<Others> {
        others_of(listed(path)?.as_ref(), right)
    }

    /// [`others_with`] for something whose access list was read already ([`listed_open`]).
    ///
    /// # Errors
    ///
    /// The user who runs this program cannot be asked for.
    pub fn others_of(listed: Option<&Listed>, right: Right) -> io::Result<Others> {
        match listed {
            None => Ok(Others::Everybody),
            Some(listed) => Ok(listed.others(&user_sid()?, right)),
        }
    }

    /// The name of an account as Windows shows it (`DESKTOP-7\bob`), for a message. `None` when this computer knows no name for it, as for a user who
    /// was removed.
    #[must_use]
    pub fn account_name(sid: &str) -> Option<String> {
        let text: Vec<u16> = sid.encode_utf16().chain(std::iter::once(0)).collect();
        let mut account: PSID = std::ptr::null_mut();
        // SAFETY: a NUL-terminated wide string, and an out-pointer that lives across the call.
        if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut account) } == 0 {
            return None;
        }
        // The longest name of a user has 256 characters, and the longest name of a domain 255.
        let (mut name, mut domain) = ([0u16; 300], [0u16; 300]);
        let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
        let mut kind = 0;
        // SAFETY: the SID the call above made, two buffers with their lengths, and out-pointers that live across the call.
        let found = unsafe {
            LookupAccountSidW(
                std::ptr::null(),
                account,
                name.as_mut_ptr(),
                &mut name_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut kind,
            )
        };
        // SAFETY: the SID `ConvertStringSidToSidW` allocated, freed once.
        unsafe { LocalFree(account) };
        if found == 0 {
            return None;
        }
        // After a success both lengths are without the NUL at the end.
        let text = |buffer: &[u16], len: u32| buffer.get(..len as usize).map(String::from_utf16_lossy);
        let (name, domain) = (text(&name, name_len)?, text(&domain, domain_len)?);
        Some(if domain.is_empty() { name } else { format!("{domain}\\{name}") })
    }

    /// Whether this process runs as the system, as a task of the Task Scheduler can. For the wording of a message only: an account that cannot be
    /// asked for is not called the system.
    #[must_use]
    pub fn runs_as_the_system() -> bool {
        user_sid().is_ok_and(|sid| sid == SYSTEM)
    }

    /// The SID of the user this process runs as, as `S-1-5-21-...` (the same account elevated or not).
    fn user_sid() -> io::Result<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: the pseudo handle of this process; `token` receives a handle that is closed below.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let sid = (|| {
            // The first call only asks how long the answer is (it fails with ERROR_INSUFFICIENT_BUFFER).
            let mut needed = 0u32;
            // SAFETY: a null buffer of length 0 and one out-pointer to a u32.
            unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            // Eight-byte units: the answer holds pointers.
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
            // SAFETY: a buffer of the length passed.
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast::<c_void>(),
                    (buffer.len() * 8) as u32,
                    &mut needed,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: the call filled a TOKEN_USER at the start of the buffer; it is aligned to 8.
            let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
            // SAFETY: a SID the call above wrote into `buffer`.
            unsafe { sid_text(user.User.Sid) }
        })();
        // SAFETY: the handle `OpenProcessToken` returned, closed once.
        unsafe { CloseHandle(token) };
        sid
    }

    /// Makes the file or folder at `path` - which the caller has just made, so this user owns it -
    /// private to this user: a protected access list ([`private_sddl`]) that gives full access to the
    /// system, the administrators and this user and nobody else, and for a folder is inherited by
    /// what is made inside. A file system that keeps no access lists is [`Private::NoAcls`], not a
    /// failure; any other refusal is an error - a secret is not left readable because the protection
    /// did not take.
    ///
    /// In a folder of the computer ([`make_dir_of_the_computer`]) the user is left out and the administrators own it, as they own the folder.
    /// Example: Anna runs `azdrive login --system` as an administrator. With her name in the list, a program that she starts later without that
    /// right could change what a task of the system reads.
    pub fn make_private(path: &Path, folder: bool) -> io::Result<Private> {
        if !keeps_acls(path)? {
            return Ok(Private::NoAcls);
        }
        if lies_in_a_folder_of_the_computer(path) {
            return with_descriptor(&computers_sddl(folder), |descriptor| {
                give(path, descriptor, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION)
            });
        }
        let sddl = private_sddl(&user_sid()?, folder).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "the system's user id is no SID")
        })?;
        with_descriptor(&sddl, |descriptor| {
            give(path, descriptor, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION)
        })
    }

    /// Gives the file at `path`, which this program has just made, to the administrators when it lies in a folder of the computer
    /// ([`lies_in_a_folder_of_the_computer`]). It keeps the access list that it has from this folder: whoever may read the folder may read the file.
    /// Somewhere else nothing changes.
    ///
    /// Example: Anna, an administrator, writes the numbers for a monitoring program, which has a user of its own that may read the folder and change
    /// nothing in it. That user can go on reading, and no program that Anna starts later without the right of an administrator can change the file.
    ///
    /// # Errors
    ///
    /// Windows refuses the new owner.
    pub fn give_to_the_computer(path: &Path) -> io::Result<()> {
        if !lies_in_a_folder_of_the_computer(path) {
            return Ok(());
        }
        with_descriptor(&computers_sddl(false), |descriptor| give(path, descriptor, OWNER_SECURITY_INFORMATION)).map(|_| ())
    }

    /// Whether the administrators alone can put something into the folder above `path`. When its list cannot be read the answer is no: what is made
    /// there is then private to this user, and whoever wants it to be the computer's asks before it is read ([`of_the_computer`]).
    #[must_use]
    pub fn lies_in_a_folder_of_the_computer(path: &Path) -> bool {
        let above = path.parent().filter(|above| !above.as_os_str().is_empty()).unwrap_or(Path::new("."));
        listed(above).is_ok_and(|listed| of_the_computer(listed.as_ref(), Right::AddOrTakeAway).is_ok())
    }

    /// Makes the folder `path`, which belongs to the administrators and is closed to everybody else ([`computers_sddl`]). It has its access list
    /// from the first moment, so nobody can put a file into it before. A folder that is there already is an error and stays as it is.
    ///
    /// # Errors
    ///
    /// [`needs_an_administrator`](super::needs_an_administrator) knows the number of the error that a person without that right gets.
    pub fn make_dir_of_the_computer(path: &Path) -> io::Result<()> {
        let target = wide(path)?;
        with_descriptor(&computers_sddl(true), |descriptor| {
            let with = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            // SAFETY: a NUL-terminated wide path and a descriptor, which both live across the call.
            if unsafe { CreateDirectoryW(target.as_ptr(), &with) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })
    }

    /// Gives `then` the descriptor that `sddl` describes, and frees it afterwards.
    fn with_descriptor<T>(sddl: &str, then: impl FnOnce(PSECURITY_DESCRIPTOR) -> io::Result<T>) -> io::Result<T> {
        let sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: a NUL-terminated wide SDDL string; the descriptor the call allocates is freed below.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = then(descriptor);
        // SAFETY: the descriptor `ConvertStringSecurityDescriptorToSecurityDescriptorW` allocated,
        // freed once.
        unsafe { LocalFree(descriptor) };
        result
    }

    /// Puts the access list and the owner of `descriptor` on the file or folder at `path`, each of them when `what` asks for it.
    fn give(path: &Path, descriptor: PSECURITY_DESCRIPTOR, what: u32) -> io::Result<Private> {
        let target = wide(path)?;
        let (mut present, mut defaulted) = (0i32, 0i32);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: a descriptor of `with_descriptor`; three out-pointers that live across the call.
        if unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) } == 0
            || present == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the access list has no DACL",
            ));
        }
        let mut owner: PSID = std::ptr::null_mut();
        // SAFETY: as above, with two out-pointers.
        if unsafe { GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a NUL-terminated wide path; `dacl` and `owner` point into `descriptor`, which lives across the call. The owner is null when the
        // descriptor names none, and is then not asked for in `what`.
        let code = unsafe {
            SetNamedSecurityInfoW(
                target.as_ptr(),
                SE_FILE_OBJECT,
                what,
                owner,
                std::ptr::null_mut(),
                dacl,
                std::ptr::null(),
            )
        };
        match i32::try_from(code) {
            Ok(0) => Ok(Private::Kept),
            Ok(code) if means_no_acls(code) => Ok(Private::NoAcls),
            Ok(code) => Err(io::Error::from_raw_os_error(code)),
            Err(_) => Err(io::Error::other("the access list was refused")),
        }
    }

    /// Flushes the file at `to`, just renamed by std's rename (which is not written through and
    /// leaves NTFS no folder to flush), by its handle: `FlushFileBuffers` makes the journal's
    /// entries up to the file's rename durable, which is what `MOVEFILE_WRITE_THROUGH` asked of the
    /// rename that was refused (X-DELTA-AZDRIVE-FILES-14). The rename stands either way.
    fn flush_renamed(to: &Path) {
        // collapse-ok: the rename is done; a file that cannot be opened for writing (a sharing
        // rule) is left with the durability std's rename has, as before.
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(to) {
            let _ = file.sync_all();
        }
    }

    /// Renames `from` to `to`, written through to the disk before it returns
    /// (`MOVEFILE_WRITE_THROUGH`: NTFS has no folder to flush, so this is the one way a rename
    /// is known durable). With `replace` an existing `to` is replaced; without it the rename
    /// fails with `AlreadyExists` when `to` is taken, in the same step (no look between). A program
    /// that holds the file for a moment (a virus scanner, an indexer: a sharing or lock violation) is
    /// waited for through [`HELD_BACKOFF_MS`]; a replace that is refused for access - a read-only
    /// target, one open with delete sharing - is std's rename, which replaces both.
    pub fn rename(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        let (source, target) = (wide(from)?, wide(to)?);
        let flags = MOVEFILE_WRITE_THROUGH
            | if replace {
                MOVEFILE_REPLACE_EXISTING
            } else {
                0
            };
        let mut waits = HELD_BACKOFF_MS.iter();
        loop {
            // SAFETY: two NUL-terminated wide paths that live across the call.
            if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), flags) } != 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if is_held_open(&error) {
                if let Some(wait) = waits.next() {
                    std::thread::sleep(Duration::from_millis(*wait));
                    continue;
                }
            } else if replace && error.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
                std::fs::rename(from, to)?;
                flush_renamed(to);
                return Ok(());
            }
            return Err(error);
        }
    }
}
