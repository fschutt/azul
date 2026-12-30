//! Files that hold a secret: read with a cap, checked for their mode, written with mode 0600 in a
//! folder of mode 0700. On Windows a file and a folder that are made private here get an access list for this user, the system and
//! the administrators (`azul_storage::durable`), and the access list of one that is there already is read ([`OpenFile::check_private`]).
//! What lies in the folder of the computer (`C:\ProgramData\azdrive`) counts for every user, and has to belong to the administrators ([`check_the_computers`]).

use std::{
    ffi::OsStr,
    fs,
    io::{Read, Write},
    path::Path,
};

#[cfg(any(windows, test))]
use azul_storage::beneath::win::{self, Right};
use azul_storage::beneath::Dir;

#[cfg(any(windows, test))]
use super::exit::DENIED;
use super::exit::{Failure, CANNOT_CREATE, CONFIG, IO, REFUSED};

/// A file that is open to be read. Who else can get at it is asked of the open file, and the bytes come from it too: between a question that goes by
/// the name and the reading, somebody could put another file at this name, or take it away and bring it back.
///
/// Example: Bob has made the folder of the computer, with a `config` in it, and renames his folder for the moment of the question. By its name
/// "nothing is there", which is no reason to refuse, and the reading right after it finds his file.
#[derive(Debug)]
pub struct OpenFile<'a> {
    file: fs::File,
    path: &'a Path,
}

impl<'a> OpenFile<'a> {
    /// # Errors
    ///
    /// A failure (2, `file-missing`) for a file that is not there, and (74) for one that cannot be opened.
    pub fn open(path: &'a Path) -> Result<OpenFile<'a>, Failure> {
        match fs::File::open(path) {
            Ok(file) => Ok(OpenFile { file, path }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Failure::new(REFUSED, "file-missing", format!("{} is not there", path.display()))),
            Err(e) => Err(Failure::io(&path.display().to_string(), &e)),
        }
    }

    /// The name that it was opened by, for a message.
    #[must_use]
    pub fn path(&self) -> &'a Path {
        self.path
    }

    /// Its bytes, at most `max` of them. They are read once.
    ///
    /// # Errors
    ///
    /// As [`read_open_capped`].
    pub fn read(&self, max: u64) -> Result<Vec<u8>, Failure> {
        read_open_capped(&self.file, self.path, max)
    }

    /// A file that holds a secret must be of this user or of root, and not readable by group or others. On Windows its access list may name only
    /// this user, the system and the administrators.
    ///
    /// # Errors
    ///
    /// A failure (78, `file-too-open` or `other-owner`) that says what to run, and (74) for a file whose mode cannot be read.
    pub fn check_private(&self, what: &str) -> Result<(), Failure> {
        #[cfg(windows)]
        return is_private_with(self.path, self.others_with(Right::ReadOrChange), what);
        #[cfg(unix)]
        is_private_with(self.path, self.file.metadata(), what)
    }

    /// A file that holds no secret must be of this user or of root, and not writable by group or others.
    ///
    /// # Errors
    ///
    /// As [`OpenFile::check_private`].
    pub fn check_not_writable(&self, what: &str) -> Result<(), Failure> {
        #[cfg(windows)]
        return is_not_writable_with(self.path, self.others_with(Right::Change), what);
        #[cfg(unix)]
        is_not_writable_with(self.path, self.file.metadata(), what)
    }

    #[cfg(windows)]
    fn others_with(&self, right: Right) -> std::io::Result<win::Others> {
        win::others_of(win::listed_open(&self.file)?.as_ref(), right)
    }

    /// As [`check_the_computers`], for a file that is about to be read: the file itself is judged as it is open here, and each folder on the way to it
    /// has to be there.
    ///
    /// # Errors
    ///
    /// As [`check_the_computers`], and (74) when a folder on the way was taken away meanwhile.
    pub fn check_the_computers(&self, folder: &Path) -> Result<(), Failure> {
        #[cfg(windows)]
        {
            let (folder, path) = (full(folder)?, full(self.path)?);
            let (folder, path) = (folder.to_string_lossy(), path.to_string_lossy());
            let Some(way) = way_down(&folder, &path) else { return Ok(()) };
            let file = way.last().map(|last| Path::new(*last));
            judged_way(
                &way,
                &|place| on_the_way_to_an_open_file(look(place)?, Some(place) == file, || win::listed_open(&self.file)),
                &win::account_name,
            )
        }
        #[cfg(not(windows))]
        {
            // drop: only Windows looks at the path, it is no answer of a call
            let _ = folder;
            Ok(())
        }
    }

    /// Refuses a credentials file for the login of the computer when a task that runs as the system would not take it. `folder` is the folder of the
    /// computer. The login says so at once, and not the task at night. On Unix root takes the files of every user.
    ///
    /// Example: Anna, an administrator, gives a file from her own folder. It is hers, so each program that she starts can change it.
    ///
    /// # Errors
    ///
    /// A failure (78, `file-too-open`) that says where the file has to be, and (74) for a list that cannot be read.
    pub fn check_credentials_of_the_computer(&self, folder: &Path) -> Result<(), Failure> {
        #[cfg(windows)]
        {
            let others = win::listed_open(&self.file).map(|listed| win::others_than_the_system(listed.as_ref(), Right::ReadOrChange));
            judged_credentials(folder, self.path, others)
        }
        #[cfg(not(windows))]
        {
            // drop: only Windows looks at the path, it is no answer of a call
            let _ = folder;
            Ok(())
        }
    }
}

/// Reads at most `max` bytes of a file.
///
/// # Errors
///
/// As [`OpenFile::open`] and [`read_open_capped`].
pub fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, Failure> {
    OpenFile::open(path)?.read(max)
}

/// Reads at most `max` bytes of a file that is open; `path` names it in a message.
///
/// # Errors
///
/// A failure (2) for one that is over the cap, (74) for a read error.
pub fn read_open_capped(file: &fs::File, path: &Path, max: u64) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Failure::io(&path.display().to_string(), &e))?;
    if bytes.len() as u64 > max {
        return Err(Failure::new(
            REFUSED,
            "file-too-big",
            format!("{} is larger than {max} bytes, the most this command reads", path.display()),
        ));
    }
    Ok(bytes)
}

/// The number of the user that this program runs as.
#[cfg(unix)]
pub(super) fn me() -> u32 {
    azul_storage::scratch::user_number()
}

/// Windows has no such number. The checks there read the access list, which names the user.
#[cfg(not(unix))]
pub(super) fn me() -> u32 {
    0
}

/// Which other users can get at a file, beside its owner.
#[cfg(unix)]
#[derive(Clone, Copy)]
pub(crate) enum Others {
    Read = 0o077,
    Write = 0o022,
}

/// What the system says of a file, which decides who can get at it.
#[cfg(unix)]
type Known = fs::Metadata;
#[cfg(windows)]
type Known = win::Others;

/// [`OpenFile::check_private`] with the answer of the system for this question.
fn is_private_with(path: &Path, known: std::io::Result<Known>, what: &str) -> Result<(), Failure> {
    #[cfg(windows)]
    return judged_file(path, Right::ReadOrChange, known, what).map_err(|why| for_a_task(why, win::runs_as_the_system()));
    #[cfg(unix)]
    check_mode(path, known, me(), Others::Read, |mode| format!("{} is readable by others (mode {mode:03o}): {what}. Change its mode with chmod 600", path.display()))
}

/// [`OpenFile::check_not_writable`] with the answer of the system for this question.
fn is_not_writable_with(path: &Path, known: std::io::Result<Known>, what: &str) -> Result<(), Failure> {
    #[cfg(windows)]
    return judged_file(path, Right::Change, known, what).map_err(|why| for_a_task(why, win::runs_as_the_system()));
    #[cfg(unix)]
    check_mode(path, known, me(), Others::Write, |mode| format!("{} can be changed by others (mode {mode:03o}): {what}. Change its mode with chmod go-w", path.display()))
}

/// The answer of the system for a file by its name. `None` when nothing is there: it is not refused, and who reads it next says so.
fn by_its_name(path: &Path, answer: std::io::Result<Known>) -> Option<std::io::Result<Known>> {
    // Windows does not take a long relative path in the same way for the access list and for the file: "not found" from the first counts only when
    // the second says so too.
    let is_missing = || fs::metadata(path).is_err_and(|why| why.kind() == std::io::ErrorKind::NotFound);
    match answer {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && is_missing() => None,
        answer => Some(answer),
    }
}

/// [`OpenFile::check_private`] for a file whose folder nobody else can change, by its name. One that is not there is not refused here.
///
/// # Errors
///
/// As [`OpenFile::check_private`].
pub fn check_private(path: &Path, what: &str) -> Result<(), Failure> {
    #[cfg(windows)]
    let answer = win::others_with(path, Right::ReadOrChange);
    #[cfg(unix)]
    let answer = fs::metadata(path);
    by_its_name(path, answer).map_or(Ok(()), |answer| is_private_with(path, answer, what))
}

/// [`OpenFile::check_not_writable`] for a file whose folder nobody else can change, by its name. One that is not there is not refused here.
///
/// # Errors
///
/// As [`OpenFile::check_private`].
pub fn check_not_writable(path: &Path, what: &str) -> Result<(), Failure> {
    #[cfg(windows)]
    let answer = win::others_with(path, Right::Change);
    #[cfg(unix)]
    let answer = fs::metadata(path);
    by_its_name(path, answer).map_or(Ok(()), |answer| is_not_writable_with(path, answer, what))
}

/// Refuses a file that `others` can get at, and one that belongs to somebody else than `me`: its owner can change it, and its mode, at any time.
#[cfg(unix)]
pub(crate) fn check_mode(path: &Path, meta: std::io::Result<fs::Metadata>, me: u32, others: Others, refused: impl Fn(u32) -> String) -> Result<(), Failure> {
    use std::os::unix::fs::MetadataExt;
    let meta = meta.map_err(|e| Failure::io(&path.display().to_string(), &e))?;
    check_owner(path, meta.uid(), me)?;
    let mode = meta.mode() & 0o777;
    if mode & others as u32 != 0 {
        return Err(Failure::config("file-too-open", refused(mode)));
    }
    Ok(())
}

/// What the access list of a file on Windows means for this program: `others` is who has `right` on it besides this user, the system and the
/// administrators. Its owner is among them when it is somebody else. A list that cannot be read is no yes, whatever the reason.
///
/// Example: a key file in `C:\Users\anna` belongs to her alone. One in a folder that she made at `C:\keys` can be read by every user of the
/// computer, because Windows hands that right on from `C:\`.
#[cfg(any(windows, test))]
fn judged_file(path: &Path, right: Right, others: std::io::Result<win::Others>, what: &str) -> Result<(), Failure> {
    let (who, others_are_all) = match others {
        Ok(win::Others::Nobody) => return Ok(()),
        Ok(others) => (named(&others), others == win::Others::Everybody),
        Err(e) => return Err(Failure::io(&path.display().to_string(), &e)),
    };
    let path = path.display();
    let can = match right {
        Right::ReadOrChange => "readable by others",
        Right::Change | Right::TakeAway | Right::AddOrTakeAway => "open to changes by others",
    };
    Err(Failure::config("file-too-open", format!("{path} is {can} ({who}): {what}. {}", way_out(others_are_all, &path.to_string(), ""))))
}

/// What a person can do about it. `inside` is what `icacls` needs for a folder, so that the files in it get the same list. The system keeps its
/// right, as on every file that Windows makes for a person. The first command takes away what somebody was given by hand.
/// The names stand in quotes, because PowerShell takes a bracket without them for a command. A stick or a card (FAT, exFAT) keeps no access lists,
/// so nothing can be set there.
#[cfg(any(windows, test))]
fn way_out(everybody: bool, path: &str, inside: &str) -> String {
    if everybody {
        return String::from("Its disk may keep no access lists, as a USB stick does. Copy it to a folder of your own on this computer");
    }
    format!("Leave it to yourself with icacls \"{path}\" /reset and then icacls \"{path}\" /inheritance:r /grant:r \"<your user name>:{inside}F\" \"*S-1-5-18:{inside}F\". When it belongs to somebody else, take it over first with icacls \"{path}\" /setowner <your user name>")
}

/// As [`judged_file`], for a folder and the right to take away what is in it. A folder for a public file may be open to somebody whom a person has
/// named, and one for a secret to nobody.
#[cfg(any(windows, test))]
fn judged_folder(dir: &Path, for_mode: u32, others: std::io::Result<win::Others>) -> Result<(), Failure> {
    let others = others.map_err(|e| Failure::io(&dir.display().to_string(), &e))?;
    let is_open = match &others {
        win::Others::Nobody => false,
        win::Others::These(_) => is_private(for_mode) || others.is_everybody(),
        win::Others::Everybody => true,
    };
    if !is_open {
        return Ok(());
    }
    let (dir, who) = (dir.display(), named(&others));
    Err(Failure::config(
        "dir-too-open",
        format!(
            "{dir} can be changed by others ({who}): a file in it could be taken away and put back. {}",
            way_out(others == win::Others::Everybody, &dir.to_string(), "(OI)(CI)"),
        ),
    ))
}

/// Adds what helps a task that runs as the system: it takes no file of a person, not even one that this person has kept to herself. Example: Anna
/// has set up her backup in the Task Scheduler to run as the system, and the files of `azdrive login` belong to her.
#[cfg(any(windows, test))]
fn for_a_task(mut failure: Failure, runs_as_the_system: bool) -> Failure {
    if runs_as_the_system {
        failure.message.push_str(". This program runs as the system, which takes no file of a person. Let the task run as the user whose files these are");
    }
    failure
}

/// What is at a place in the folder of the computer.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    /// A link leads out of the folder, to a place that nobody has judged.
    Link,
    /// A folder and its access list; `None` when the disk keeps no access lists.
    Folder(Option<win::Listed>),
    /// As above, for a file.
    File(Option<win::Listed>),
}

/// What counts for a place on the way to a file that is open already. `found` is what is there by its name now, and `of_the_file` is the access list of
/// the open file.
#[cfg(any(windows, test))]
fn on_the_way_to_an_open_file(found: Found, is_the_file: bool, of_the_file: impl FnOnce() -> std::io::Result<Option<win::Listed>>) -> std::io::Result<Found> {
    match found {
        // The file was opened through this place. Whoever took it away can bring it back.
        Found::Nothing => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "it was taken away while a file in it was read")),
        Found::Link => Ok(Found::Link),
        Found::Folder(_) | Found::File(_) if is_the_file => of_the_file().map(Found::File),
        Found::Folder(listed) => Ok(Found::Folder(listed)),
        Found::File(listed) => Ok(Found::File(listed)),
    }
}

/// The places from `folder` down to `path`, each with the one above it in front of it. `None` when `path` does not lie in `folder`.
#[cfg(any(windows, test))]
fn way_down<'a>(folder: &str, path: &'a str) -> Option<Vec<&'a str>> {
    if !win::is_under(folder, path) {
        return None;
    }
    let first = folder.trim_end_matches('\\').len();
    let path = path.trim_end_matches('\\');
    let ends = path.char_indices().filter(|(at, letter)| *letter == '\\' && *at >= first).map(|(at, _)| at);
    ends.chain([path.len()]).map(|end| path.get(..end)).collect()
}

/// Refuses what lies in the folder of the computer when somebody besides the system and the administrators can change it: its files count for every
/// user, and every user may make a folder in `C:\ProgramData`. `way` leads from this folder down to the file ([`way_down`]). A folder is judged
/// before a name in it is looked at, so nobody can exchange what comes after it. It does not matter who runs the program.
///
/// Example: Bob has made `C:\ProgramData\azdrive` with a `config` that names his own drive. The backup of Anna, who has no login yet, and the one of
/// a task of the system both stop here. They do not go on without that file: the administrator may have asked in it for backups that are sealed.
#[cfg(any(windows, test))]
fn judged_way(way: &[&str], look: &dyn Fn(&Path) -> std::io::Result<Found>, name_of: &dyn Fn(&str) -> Option<String>) -> Result<(), Failure> {
    let folder = way.first().copied().unwrap_or_default();
    let wanted = way.last().copied().unwrap_or_default();
    let refused = |code: &str, what: String| {
        Failure::config(
            code,
            format!(
                "{what}. {wanted} is not used: only the system and the administrators may change what lies in {folder}, because it counts for every \
user of this computer. An administrator has to look at what is in there and remove or rename {folder}. azdrive login --system, run as an \
administrator, makes a new one"
            ),
        )
    };
    let called = |sid: &str| name_of(sid).map_or_else(|| sid.to_string(), |name| format!("{name} ({sid})"));
    for place in way {
        let (listed, right, code) = match look(Path::new(place)) {
            Ok(Found::Nothing) => return Ok(()),
            Ok(Found::Link) => return Err(refused("is-link", format!("{place} is a link and leads somewhere else"))),
            Ok(Found::Folder(listed)) => (listed, Right::AddOrTakeAway, "dir-too-open"),
            Ok(Found::File(listed)) => (listed, Right::Change, "file-too-open"),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(need_an_administrator(Path::new(place))),
            Err(e) => return Err(Failure::io(place, &e)),
        };
        match win::of_the_computer(listed.as_ref(), right) {
            Ok(()) => {}
            Err(win::NotTheComputers::Owner(owner)) => {
                return Err(refused("other-owner", format!("{place} belongs to {}, who can change it at any time", called(&owner))));
            }
            Err(win::NotTheComputers::OpenTo(others)) => {
                let who = match &others {
                    win::Others::These(sids) => sids.iter().map(|sid| called(sid)).collect::<Vec<_>>().join(", "),
                    win::Others::Nobody | win::Others::Everybody => named(&others),
                };
                return Err(refused(code, format!("{place} can be changed by others ({who})")));
            }
        }
    }
    Ok(())
}

/// The folder of the computer is closed to this user.
#[cfg(any(windows, test))]
fn need_an_administrator(place: &Path) -> Failure {
    Failure::new(
        DENIED,
        "need-root",
        format!(
            "{} is for the administrators alone. --system needs an administrator: start the command from a window that you opened with \"Run as administrator\"",
            place.display()
        ),
    )
}

/// Refuses `path`, a file or a folder, when it lies in `folder`, the folder of the computer, and somebody who is no administrator can change it or a
/// folder on the way to it. What lies somewhere else is not judged here, and what is not there is not refused: for a file that is read next this is no
/// answer ([`OpenFile::check_the_computers`]).
///
/// On Unix nothing is to be asked: root alone can make `/etc/azdrive`.
///
/// # Errors
///
/// A failure (78, `other-owner`, `file-too-open`, `dir-too-open` or `is-link`) that names the place and who can change it, (77, `need-root`) for a
/// folder that this user may not look at, and (74) for a list that cannot be read.
pub fn check_the_computers(folder: &Path, path: &Path) -> Result<(), Failure> {
    #[cfg(windows)]
    {
        let (folder, path) = (full(folder)?, full(path)?);
        match way_down(&folder.to_string_lossy(), &path.to_string_lossy()) {
            Some(way) => judged_way(&way, &look, &win::account_name),
            None => Ok(()),
        }
    }
    #[cfg(not(windows))]
    {
        // drop: only Windows looks at the two paths, they are no answer of a call
        let _ = (folder, path);
        Ok(())
    }
}

#[cfg(windows)]
fn full(path: &Path) -> Result<std::path::PathBuf, Failure> {
    std::path::absolute(path).map_err(|e| Failure::io(&path.display().to_string(), &e))
}

#[cfg(windows)]
fn look(place: &Path) -> std::io::Result<Found> {
    let meta = match fs::symlink_metadata(place) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Found::Nothing),
        Err(e) => return Err(e),
    };
    // a junction, which every user can make, is one too
    if meta.file_type().is_symlink() {
        return Ok(Found::Link);
    }
    let listed = win::listed(place)?;
    Ok(if meta.is_dir() { Found::Folder(listed) } else { Found::File(listed) })
}

#[cfg(any(windows, test))]
fn judged_credentials(folder: &Path, file: &Path, others: std::io::Result<win::Others>) -> Result<(), Failure> {
    let who = match others {
        Ok(win::Others::Nobody) => return Ok(()),
        Ok(others) => named(&others),
        Err(e) => return Err(Failure::io(&file.display().to_string(), &e)),
    };
    let (file, folder) = (file.display(), folder.display());
    Err(Failure::config(
        "file-too-open",
        format!(
            "{file} can be read or changed by somebody who is no administrator ({who}), and with --system every task of this computer relies on it. \
Copy it into {folder} as an administrator and give the copy with --credentials. A file that is moved there keeps its owner"
        ),
    ))
}

/// Makes the folder of the computer for `azdrive login --system`. On Windows it belongs to the administrators from its first moment and is closed to
/// everybody else, and what is made in it later is so too. One that is there already is judged and not changed. On Unix the first file that is
/// written into it makes it, with mode 0700.
///
/// # Errors
///
/// As [`check_the_computers`]; (77, `need-root`) for a user who is no administrator, and (74).
pub fn make_the_computers_dir(folder: &Path) -> Result<(), Failure> {
    #[cfg(windows)]
    match win::make_dir_of_the_computer(folder) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) if e.raw_os_error().is_some_and(win::needs_an_administrator) => return Err(need_an_administrator(folder)),
        Err(e) => return Err(Failure::io(&folder.display().to_string(), &e)),
    }
    check_the_computers(folder, folder)
}

/// The others in a message, as `icacls` and the security page of a file show an unknown one.
#[cfg(any(windows, test))]
fn named(others: &win::Others) -> String {
    match others {
        win::Others::Nobody => String::from("nobody"),
        win::Others::These(sids) => sids.join(", "),
        win::Others::Everybody => String::from("everybody"),
    }
}

/// Refuses what belongs to neither this user (`me`) nor root. Root itself takes what the person at the command line names; the jobs that root runs
/// by itself have a stricter check, of every folder above too (`only_root`).
#[cfg(unix)]
pub(crate) fn check_owner(path: &Path, owner: u32, me: u32) -> Result<(), Failure> {
    if me == 0 || owner == 0 || owner == me {
        return Ok(());
    }
    Err(Failure::config(
        "other-owner",
        format!("{} belongs to another user (number {owner}), who can change it at any time. Take a place of your own, or change its owner with chown", path.display()),
    ))
}

/// Makes the folder (and its parents) with mode 0700 where it is new. A folder that is there is checked and not changed: it must not
/// be open for writing to every user (a folder with the sticky bit, such as `/tmp`, may be: others cannot rename or delete what is
/// not theirs in it), and it must be of this user or of root.
///
/// # Errors
///
/// A failure (74), and a failure (78, `dir-too-open` or `other-owner`) for a folder that somebody else can change.
pub fn make_private_dir(dir: &Path) -> Result<(), Failure> {
    make_private_dir_of(dir, me())
}

/// [`make_private_dir`] for the user `me`.
pub(crate) fn make_private_dir_of(dir: &Path, me: u32) -> Result<(), Failure> {
    if dir.is_dir() {
        return check_folder(dir, me, 0o700);
    }
    create_dir_with_mode(dir, 0o700)
}

/// Makes the folder (and its parents) with this mode where it is new. A folder that is there is not
/// changed.
///
/// # Errors
///
/// A failure (74).
pub fn make_dir(dir: &Path, mode: u32) -> Result<(), Failure> {
    if dir.is_dir() {
        return Ok(());
    }
    create_dir_with_mode(dir, mode)
}

/// The folder and the parents that are not there, each with `mode` (the umask can only take bits off), and the folder itself with exactly `mode`.
fn create_dir_with_mode(dir: &Path, mode: u32) -> Result<(), Failure> {
    #[cfg(not(unix))]
    if is_private(mode) {
        return azul_storage::durable::create_private_dirs(dir).map_err(|e| Failure::io(&dir.display().to_string(), &e));
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, mode);
    builder.create(dir).map_err(|e| Failure::io(&dir.display().to_string(), &e))?;
    set_mode(dir, mode)
}

/// A folder for a file of this mode must not be one that every user can write to (without the sticky bit). One for a secret must also be of this user or
/// of root. The folder with the numbers for the node exporter may be of the exporter's user.
#[cfg(unix)]
fn check_folder(dir: &Path, me: u32, for_mode: u32) -> Result<(), Failure> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(dir).map_err(|e| Failure::io(&dir.display().to_string(), &e))?;
    if is_private(for_mode) {
        check_owner(dir, meta.uid(), me)?;
    }
    let mode = meta.mode();
    if mode & 0o002 != 0 && mode & 0o1000 == 0 {
        return Err(Failure::config(
            "dir-too-open",
            format!("{} can be changed by every user (mode {:03o}): a file in it could be taken away and put back. Change its mode with chmod o-w", dir.display(), mode & 0o777),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn check_folder(dir: &Path, _me: u32, for_mode: u32) -> Result<(), Failure> {
    judged_folder(dir, for_mode, win::others_with(dir, Right::TakeAway)).map_err(|why| for_a_task(why, win::runs_as_the_system()))
}

/// Writes the folder `dir` to the disk: the names in it (a file that was renamed into it) are there after a power loss.
///
/// # Errors
///
/// The error of the disk, for a folder that cannot be opened or written out (a system that cannot write out a folder, such as Windows, gives one).
pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), Failure> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| Failure::io(&path.display().to_string(), &e))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), Failure> {
    Ok(())
}

/// Writes a file with the mode (0600 for a secret, 0644 for a public key). The bytes go to a
/// file next to it and are renamed, so a reader sees the old file or the new one. With
/// `replace` false the file is made only where none is: the finished file is linked to its name, which fails when the
/// name is taken, so of several writers (threads, programs) that race for one name exactly one wins and the others are
/// told `exists`. On a disk that cannot link, the file is checked once more and renamed.
///
/// # Errors
///
/// A failure (73, `exists`) when the file is there and `replace` is false; (74) for an error of
/// the disk.
pub fn write_file(path: &Path, bytes: &[u8], mode: u32, replace: bool) -> Result<(), Failure> {
    let exists = || {
        Failure::new(
            CANNOT_CREATE,
            "exists",
            format!("{} is there already. It is not replaced without --force", path.display()),
        )
    };
    if !replace && path.exists() {
        return Err(exists());
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if parent.is_dir() {
            check_folder(parent, me(), mode)?;
        } else {
            create_dir_with_mode(parent, 0o700)?;
        }
    }
    let name = path
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().to_string());
    // The name of the temporary file is of this process and this thread, so that two threads that write the same
    // file at the same moment do not share it.
    let thread: String = format!("{:?}", std::thread::current().id())
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let temp = path.with_file_name(format!(".{name}.azdrive-tmp-{}-{thread}", std::process::id()));
    let result = (|| -> Result<(), Failure> {
        let mut file = open_new(&temp, mode).map_err(|e| Failure::io(&temp.display().to_string(), &e))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| Failure::io(&temp.display().to_string(), &e))?;
        drop(file);
        if replace {
            return fs::rename(&temp, path).map_err(|e| Failure::io(&path.display().to_string(), &e));
        }
        match fs::hard_link(&temp, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(exists()),
            Err(_) => {
                // A disk without links: the best that is left is the check and the rename.
                if path.exists() {
                    return Err(exists());
                }
                fs::rename(&temp, path).map_err(|e| Failure::io(&path.display().to_string(), &e))
            }
        }
    })();
    // The name of the finished file is a second link to it, or (a failure, a rename) the temporary file is gone or unfinished.
    let _ = fs::remove_file(&temp);
    if result.is_ok() {
        // The name is in the folder when the bytes are on the disk: without this a power loss can leave the old name or none (`seen.txt`
        // must not go back to an older state). A system that cannot write a folder out keeps the file as it was.
        if let Some(parent) = path.parent() {
            let _ = sync_dir(if parent.as_os_str().is_empty() { Path::new(".") } else { parent });
        }
    }
    result
}

#[cfg(unix)]
fn open_new(path: &Path, mode: u32) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

#[cfg(not(unix))]
fn open_new(path: &Path, mode: u32) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    if is_private(mode) {
        return azul_storage::durable::open_private(path, &options);
    }
    let file = options.open(path)?;
    // In a folder of the computer each file belongs to the administrators, and not to the one of them who made it. Who may read it is what the folder
    // says: the numbers for a monitoring program are of no use to it when its user cannot read them.
    #[cfg(windows)]
    if let Err(why) = win::give_to_the_computer(path) {
        drop(file);
        // drop: the caller hears why the write failed; a file that stays is an empty one with a temporary name, which nobody reads
        let _ = fs::remove_file(path);
        return Err(why);
    }
    Ok(file)
}

/// Whether a file or a folder of this mode is for its owner alone.
fn is_private(mode: u32) -> bool {
    mode & 0o077 == 0
}

/// The failure for a path that could not be read as a config or key: used where the caller has
/// no better word.
#[must_use]
pub fn unreadable(path: &Path, error: &std::io::Error) -> Failure {
    if error.kind() == std::io::ErrorKind::NotFound {
        Failure::new(CONFIG, "file-missing", format!("{} is not there", path.display()))
    } else {
        Failure::new(IO, "io", format!("{}: {error}", path.display()))
    }
}

/// How many names [`PartFile::commit_beside`] tries.
const BESIDE_TRIED: u32 = 100;

/// A file that is written under a temporary name next to its target and renamed when everything
/// has been written. A file that is dropped without [`PartFile::commit`] is removed, so a failed
/// download leaves nothing behind. An existing target is replaced only with `replace`.
pub struct PartFile {
    file: fs::File,
    temp: std::path::PathBuf,
    target: std::path::PathBuf,
    replace: bool,
}

impl PartFile {
    /// Opens the temporary file with `mode` (0600 for a dump), making the folder of the target
    /// when it is new.
    ///
    /// # Errors
    ///
    /// A failure (73, `exists`) when the target is there and `replace` is false; (74) for an error
    /// of the disk.
    pub fn create(target: &Path, mode: u32, replace: bool) -> Result<PartFile, Failure> {
        if !replace && target.exists() {
            return Err(Failure::new(
                CANNOT_CREATE,
                "exists",
                format!("{} is there already. It is not replaced without --force", target.display()),
            ));
        }
        if target.is_dir() {
            return Err(Failure::new(
                CANNOT_CREATE,
                "is-folder",
                format!("{} is a folder. Give a file name", target.display()),
            ));
        }
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| Failure::io(&parent.display().to_string(), &e))?;
        }
        let name = target
            .file_name()
            .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().to_string());
        let temp = target.with_file_name(format!(".{name}.azdrive-part-{}", std::process::id()));
        let file = open_new(&temp, mode).map_err(|e| Failure::io(&temp.display().to_string(), &e))?;
        Ok(PartFile {
            file,
            temp,
            target: target.to_path_buf(),
            replace,
        })
    }

    /// What to write to.
    pub fn writer(&mut self) -> &mut fs::File {
        &mut self.file
    }

    /// Where the file is until then, for a writer that opens it by its name.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.temp
    }

    /// Flushes to disk and renames to the target.
    ///
    /// # Errors
    ///
    /// A failure (74) for an error of the disk; (73) when the target appeared meanwhile and
    /// `replace` is false.
    pub fn commit(mut self) -> Result<(), Failure> {
        self.finish()?;
        fs::rename(&self.temp, &self.target)
            .map_err(|e| Failure::io(&self.target.display().to_string(), &e))?;
        self.temp = std::path::PathBuf::new();
        Ok(())
    }

    /// Gives the file the name of the target with `ending` behind it, and leaves the target as it is. Where the file is now comes back.
    /// A file that has this name stays, and the new one gets a number: somebody may have opened the first one and worked in it.
    ///
    /// # Errors
    ///
    /// As [`PartFile::commit`]; 73 when a hundred such names are taken.
    pub fn commit_beside(mut self, ending: &str) -> Result<std::path::PathBuf, Failure> {
        let target = std::mem::take(&mut self.target);
        // The target is not touched, so it may be there.
        self.replace = true;
        self.finish()?;
        for number in 1..=BESIDE_TRIED {
            let mut name = target.clone().into_os_string();
            name.push(ending);
            if number > 1 {
                name.push(format!("-{number}"));
            }
            let beside = std::path::PathBuf::from(name);
            // A link is refused when the name is taken, and a rename is not. The temporary name goes when `self` does.
            match fs::hard_link(&self.temp, &beside) {
                Ok(()) => return Ok(beside),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) if fs::symlink_metadata(&beside).is_ok() => {}
                // A disk without links.
                Err(_) => {
                    fs::rename(&self.temp, &beside).map_err(|e| Failure::io(&beside.display().to_string(), &e))?;
                    self.temp = std::path::PathBuf::new();
                    return Ok(beside);
                }
            }
        }
        Err(Failure::new(
            CANNOT_CREATE,
            "exists",
            format!("{}{ending} and {} more like it are there already. Remove those that you do not need", target.display(), BESIDE_TRIED - 1),
        ))
    }

    /// As [`PartFile::commit`], for a file that somebody else wrote. `asks` hears the open folder and the name that the file gets there, right before it gets it:
    /// a sync can have brought other files into the folder since the transfer began.
    ///
    /// # Errors
    ///
    /// As [`PartFile::commit`], and what `asks` answers.
    pub fn commit_if(mut self, asks: &dyn Fn(&Dir, &str) -> Result<(), Failure>) -> Result<(), Failure> {
        self.finish()?;
        let shown = self.target.display().to_string();
        let parent = self.target.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let folder = Dir::open_following(parent).map_err(|why| Failure::io(&shown, &why))?;
        let names = (self.temp.file_name().and_then(OsStr::to_str), self.target.file_name().and_then(OsStr::to_str));
        let (Some(temp), Some(name)) = names else {
            return Err(Failure::new(CANNOT_CREATE, "bad-name", format!("{shown} is no name for a file here. Give another one")));
        };
        asks(&folder, name)?;
        folder.rename(temp, &folder, name).map_err(|why| Failure::new(IO, "io", format!("{shown}: {why}")))?;
        self.temp = std::path::PathBuf::new();
        Ok(())
    }

    /// Everything is on the disk, and the name is still free when it has to be.
    fn finish(&self) -> Result<(), Failure> {
        self.file
            .sync_all()
            .map_err(|e| Failure::io(&self.temp.display().to_string(), &e))?;
        if !self.replace && self.target.exists() {
            return Err(Failure::new(
                CANNOT_CREATE,
                "exists",
                format!("{} appeared while it was written. It is not replaced", self.target.display()),
            ));
        }
        Ok(())
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if !self.temp.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

#[cfg(test)]
#[path = "perm_test.rs"]
mod tests;
