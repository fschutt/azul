//! The name policy of a synced folder lives in azlin-storage ([`azul_storage::names`], ARCH28 RF42):
//! one table of what a name may be, the protected names in every spelling, the key that passed
//! the policy. The sync reaches it here under the names it always used - and walks to a file here
//! by where its key came from (ARCH29 C6c): a name that is on the disk already ([`walk_entry`],
//! [`walk_record`]: never makes a folder) and a name to be made ([`make_parent_of`]: the one
//! create, after the rows of a name from the drive).

use std::{fmt, io};

use azlin_foreign_folder::incoming::{can_come, New, Stays};
use azul_storage::beneath::{BeneathError, Dir, Existing, OtherName, Reached, Root, There, Ways};

pub use azul_storage::names::*;

/// The folder of the file of `key` and its name, for a key that is on this disk already: an entry a
/// scan found ([`super::local::Scan`]), a listing of the trash's folder. Walked to, never made: no
/// folder appears for a name that is not there ([`OnDisk`], [`Root::parent_of_existing`]), and the folder is an
/// [`Existing`] one: it looks, removes what is there and moves it out, and makes no name in itself. Crate-private
/// (X-DELTA-STRUCT4-7: it was `pub`, a hand to every caller that held a drive's key; the doc test of
/// [`make_parent_of`] shows the door shut).
///
/// # Errors
///
/// [`BeneathError::BadName`] for a key that is no path of plain names; a link or another disk on
/// the way; not found when the folder is not there.
pub(crate) fn walk_entry(tree: &Root, key: &str) -> Result<(Existing, String), BeneathError> {
    let on_disk = OnDisk::of_entry(key)?;
    let (dir, name) = tree.parent_of_existing(&on_disk)?;
    Ok((dir, name.to_string()))
}

/// [`walk_entry`] for a key of a record this device wrote about its own folder: a base entry, a line
/// of the oplog or of the journal, a folder of the base.
///
/// # Errors
///
/// As [`walk_entry`].
pub(crate) fn walk_record(tree: &Root, key: &str) -> Result<(Existing, String), BeneathError> {
    let on_disk = OnDisk::of_record(key)?;
    let (dir, name) = tree.parent_of_existing(&on_disk)?;
    Ok((dir, name.to_string()))
}

/// A key of the drive that passed the rows of a synced name ([`Purpose::Sync`] on this disk: the protected
/// names in every spelling among them), or why not - the sync's ONE admission of a name it may make, which
/// [`make_parent_of`] asks and which a caller that only wants the reason asks too (a restore that leaves a
/// refused name in the trash says why: X-DELTA-STRUCT-DRIVE-5). `names_gate` counts the `admit` of it once.
///
/// # Errors
///
/// [`Refusal`], the first row the key breaks.
pub fn admit_synced(policy: &Policy, key: &str) -> Result<Admitted, Refusal> {
    policy.admit(key, Purpose::Sync)
}

/// The folder of a name that passed the rows of a synced name ([`admit_synced`]) and is on this disk already, and the
/// name, for a caller that puts a name into it - a file replaced in place, a step a crash cut off and a recovery
/// finishes, a copy kept beside a file: walked to and never made, and a full [`Dir`] because the name it makes was
/// asked first (X-DELTA-STRUCT4-7: these took the keys of the base and the journal as `OnDisk` ones and renamed into
/// any folder that was there). `names_gate` counts every use.
///
/// # Errors
///
/// [`BeneathError::BadName`] for a name the rows refuse; a link or another disk on the way, or a folder that is not
/// there.
pub(crate) fn walk_admitted(
    tree: &Root,
    policy: &Policy,
    key: &str,
) -> Result<(Dir, String), BeneathError> {
    let admitted = admit_synced(policy, key)?;
    let (dir, name) = tree.parent_of_admitted(&admitted)?;
    Ok((dir, name.to_string()))
}

/// Why a name of the drive has no place on this disk.
#[derive(Debug)]
pub enum NoPlace {
    Disk(BeneathError),
    /// The drive has two folders, and this disk opens one for both names.
    OneFolder(OtherName),
    /// git would read it as a part of a repository.
    Repository(Stays),
}

impl fmt::Display for NoPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoPlace::Disk(why) => write!(f, "{why}"),
            NoPlace::OneFolder(OtherName { asked, here }) => f.write_str(&one_folder(asked, here.as_deref())),
            NoPlace::Repository(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for NoPlace {}

impl From<BeneathError> for NoPlace {
    fn from(why: BeneathError) -> NoPlace {
        NoPlace::Disk(why)
    }
}

impl From<io::Error> for NoPlace {
    fn from(why: io::Error) -> NoPlace {
        NoPlace::Disk(BeneathError::Io(why))
    }
}

/// What the report says when this disk has the folder `here` for the folder `asked` of the drive.
pub(crate) fn one_folder(asked: &str, here: Option<&str>) -> String {
    let here = here.map_or_else(|| String::from("another one"), |here| format!("\"{}\"", escaped(here)));
    format!("this disk takes its folder \"{}\" for {here}, which stays; it is not downloaded here", escaped(asked))
}

/// The letters of a name, for the question whether somebody changed only those: `Straße`, `STRASSE` and `strasse` have the same ones, and so have both Unicode
/// forms of `é`. It is no answer to what a disk takes for one name: that is asked of the disk ([`Ways`]).
pub(crate) fn letters(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    name.nfd().flat_map(char::to_lowercase).flat_map(char::to_uppercase).nfc().collect()
}

/// Whether a folder with the new name `to` is where it was, and has only other letters.
pub(crate) fn is_respelled(from: &str, to: &str) -> bool {
    let place = |key: &str| key.rfind('/').map_or(0, |at| at + 1);
    from[..place(from)] == to[..place(to)] && letters(&from[place(from)..]) == letters(&to[place(to)..])
}

/// The folders of a pass. A folder whose name is there in the other Unicode form is the same one: a Mac gives `é` in two forms.
#[must_use]
pub fn ways(tree: &Root) -> Ways<'_> {
    Ways::new(tree, |a, b| a == b || nfc(a) == nfc(b))
}

/// Whether what is to come can lie in these open folders under the names after them, as [`incoming::can_come`] answers it.
///
/// [`incoming::can_come`]: azlin_foreign_folder::incoming::can_come
pub type Asks<'a> = dyn Fn(&[Dir], &str) -> Result<(), Stays> + 'a;

/// The folder of a name that is to be MADE here - a file or a link a run writes, a folder renamed to
/// the drive's new name, a file put back - made where it is missing, and the name: the sync's one
/// create. The name comes from the drive, another device or a record about one, so it passes the
/// rows of a synced name first (`policy`: [`Purpose::Sync`] on this disk, the protected names in every
/// spelling among them), and no folder is made for a name those rows refuse (ARCH29 C6c;
/// X-DELTA-AZDRIVE-FILES-1: a folder the drive renamed to `.git` was made on the victim's disk by a
/// walk that took any `&str` and a flag). What is on the disk already is no such name: it is walked
/// by [`walk_entry`] and [`walk_record`], which have no create - and no other crate has them:
///
/// ```compile_fail,E0603
/// // The walks to what is there are the sync's own: no other crate takes a key of its base or its journal to a folder.
/// use azcloud_kit::sync::names::walk_record;
/// ```
///
/// ```no_run
/// // The control of the one above: the sync's one create, which asks the rows of a synced name first.
/// use azcloud_kit::sync::names::{make_parent_of, ways, Policy, Volume};
/// fn make(tree: &azul_storage::beneath::Root) {
///     let policy = Policy::here(Volume::default());
///     let _ = make_parent_of(&ways(tree), &policy, "docs/a.txt", &|_, _| Ok(()));
/// }
/// ```
///
/// Then the disk is asked, with the open folders that the file is written through. A drive can have `Strasse/` and `Straße/`, and a Mac has one folder for
/// both: the files of the second one do not come into the first one. And a file that git would obey there does not come (`asks`). Both before a folder is made.
///
/// # Errors
///
/// [`BeneathError::BadName`] for a name the rows refuse; a link or another disk on the way, or a
/// folder that cannot be made; [`NoPlace::OneFolder`] and [`NoPlace::Repository`].
pub fn make_parent_of(ways: &Ways<'_>, policy: &Policy, key: &str, asks: &Asks<'_>) -> Result<(Dir, String), NoPlace> {
    let admitted = admit_synced(policy, key).map_err(BeneathError::from)?;
    let there = asked(ways.to_file(&admitted)?, asks)?;
    let (dir, name) = ways.make_parent(there)?;
    Ok((dir, name.to_string()))
}

/// Whether [`make_parent_of`] finds a place for `key`. It makes nothing: for a file that is asked for before it is fetched.
///
/// # Errors
///
/// As [`make_parent_of`].
pub(crate) fn has_place(ways: &Ways<'_>, policy: &Policy, key: &str, asks: &Asks<'_>) -> Result<(), NoPlace> {
    let admitted = admit_synced(policy, key).map_err(BeneathError::from)?;
    asked(ways.to_file(&admitted)?, asks).map(drop)
}

/// Whether the folder `key` is there under this very name. A disk that opens it for another name gives [`NoPlace::OneFolder`].
///
/// # Errors
///
/// As [`make_parent_of`], and when no folder is there.
pub(crate) fn stands(ways: &Ways<'_>, policy: &Policy, key: &str) -> Result<(), NoPlace> {
    let admitted = admit_synced(policy, key).map_err(BeneathError::from)?;
    match ways.to_folder(&admitted)? {
        Reached::There(there) if there.missing().is_empty() => Ok(()),
        Reached::There(_) => Err(io::Error::from(io::ErrorKind::NotFound).into()),
        Reached::Other(other) => Err(NoPlace::OneFolder(other)),
    }
}

/// The folder `key` of the drive, made where it is missing, after the same questions as [`make_parent_of`].
///
/// # Errors
///
/// As [`make_parent_of`].
pub(crate) fn make_folder(ways: &Ways<'_>, policy: &Policy, key: &str) -> Result<Dir, NoPlace> {
    let admitted = admit_synced(policy, key).map_err(BeneathError::from)?;
    let there = asked(ways.to_folder(&admitted)?, &|way, missing| can_come(way, missing, New::Folder))?;
    Ok(ways.make_folder(there)?)
}

fn asked<'k>(reached: Reached<'k>, asks: &Asks<'_>) -> Result<There<'k>, NoPlace> {
    match reached {
        Reached::There(there) => asks(there.way(), there.missing()).map(|()| there).map_err(NoPlace::Repository),
        Reached::Other(other) => Err(NoPlace::OneFolder(other)),
    }
}
