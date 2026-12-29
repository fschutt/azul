//! The azci that makes the boxes of native jobs where AppArmor gives the right to it only by a profile: a copy at [`PROGRAM`], which root wrote.
//!
//! A profile names a path, and whatever lies there has the right. A program in the home folder of a user can be exchanged by every program of that user,
//! so `sudo azci native box` ([`crate::own_box_setup`]) copies azci to a folder in which only root writes. The copy is judged before it gets its name:
//! it is read back, its sha384 is compared, and the signature of the release has to name these very bytes. The file that it was made from can change in the
//! meantime, and nothing of it is started as root. A program without that signature is taken with `--unsigned` only.
//!
//! The profile gives its right to whoever starts the copy, so only root and the accounts that the administrator named can: [`crate::own_box_access`].
//!
//! azci asks the copy for a box when both are the same build ([`maker`]): the plan of a box is read by the program that builds the walls, and another
//! build could overlook a wall that it does not know.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{Env, Program as Starts, Run, Time};

use crate::{
    cache_trust, fsio,
    own_box_access::{self, Access, Lists},
    private,
    program_source::{self, Source},
    replicate,
    update::{Program, MOST_PROGRAM_BYTES},
    update_record,
};

/// Where the copy lies.
pub static PROGRAM: &str = "/usr/lib/azci/azci";
/// How long a program may think about its own version.
const VERSION_TIME: Duration = Duration::from_secs(20);
/// The user and the group `nobody`.
const NOBODY: u32 = 65534;
const ROOT: u32 = 0;

/// What happens to a program that no release names, for example one that a person built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsigned {
    Refused,
    /// The administrator said `--unsigned`.
    Taken,
}

/// Whether the release key signed a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signature {
    Good,
    /// Why nothing says so.
    NotShown(String),
}

/// A program that is about to be copied: its open file, and the path that it is known by.
pub struct Original {
    pub path: PathBuf,
    pub file: fs::File,
}

/// What is asked about a copy.
pub struct Questions<'a> {
    /// Whether the release key signed the copy. The path is the one of the original: its signature can lie beside it.
    pub signature: &'a dyn Fn(&Path, &Program) -> Signature,
    /// The version that the copy says of itself.
    pub version: &'a dyn Fn(&Path) -> Result<String, String>,
}

/// A copy beside the place where it will lie. It goes with this value unless it was put there.
#[derive(Debug)]
pub struct RootsCopy {
    at: PathBuf,
    pub sha384: String,
}

impl Drop for RootsCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.at); // drop: it has its name already, or it was refused
        if let Some(folder) = self.at.parent() {
            let _ = fs::remove_dir(folder); // drop: a folder with something in it stays
        }
    }
}

/// Gives what is read from the first one to the second one too.
struct Through<R, W>(R, W);

impl<R: Read, W: Write> Read for Through<R, W> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.0.read(into)?;
        self.1.write_all(&into[..read])?;
        Ok(read)
    }
}

impl RootsCopy {
    /// Writes a copy of `original` beside `place` and reads it back. Only root can read it until [`RootsCopy::open_to`] names the others.
    pub fn beside(place: &Path, original: &Original) -> Result<(RootsCopy, Program), String> {
        let folder = place.parent().ok_or_else(|| format!("{}: this is no path of a program", place.display()))?;
        match fs::create_dir(folder) {
            Ok(()) => open_folder(folder)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(fsio::io_error(folder, &e)),
        }
        let at = folder.join(format!(".azci.{}.new", std::process::id()));
        let _ = fs::remove_file(&at); // drop: what a run with the same number left; one that stays makes the next line fail
        let mut copy = RootsCopy { at, sha384: String::new() };
        let failed = |e: io::Error| fsio::io_error(&copy.at, &e);
        let file = private::create_new(&copy.at).map_err(failed)?;
        let read = replicate::sha384_of_reader(Through((&original.file).take(MOST_PROGRAM_BYTES + 1), &file)).map_err(|why| format!("{}: {why}", original.path.display()))?;
        file.sync_all().map_err(failed)?;
        let program = Program::read(&copy.at, &replicate::sha384_of).map_err(|why| format!("{}: {why}", original.path.display()))?;
        if read.strip_prefix("sha384:") != Some(program.sha384.as_str()) {
            return Err(format!("{}: the disk gives back other bytes than were written", copy.at.display()));
        }
        if (program.os, program.arch) != ("linux", std::env::consts::ARCH) {
            return Err(format!("{} is a program for {} {}, and not for this machine", original.path.display(), program.os, program.arch));
        }
        copy.sha384.clone_from(&program.sha384);
        Ok((copy, program))
    }

    /// Says what the copy is, or why it is not taken. `there`: the sha384 of the program that lies in the place now. One that root took before is taken
    /// again without a question.
    pub fn judged(&self, original: &Original, program: &Program, unsigned: Unsigned, there: Option<&str>, ask: &Questions) -> Result<String, String> {
        let (path, sha384) = (original.path.display(), self.sha384.as_str());
        let standing = match ((ask.signature)(&original.path, program), unsigned) {
            (Signature::Good, Unsigned::Refused | Unsigned::Taken) => "signed by the release key".to_string(),
            (Signature::NotShown(_), Unsigned::Refused | Unsigned::Taken) if there == Some(sha384) => "the administrator took it before".to_string(),
            (Signature::NotShown(why), Unsigned::Taken) => format!("NOT signed by the release key as far as azci can see ({why}), and taken because of --unsigned"),
            (Signature::NotShown(why), Unsigned::Refused) => {
                return Err(format!(
                    "{path} (sha384 {sha384}) is not taken: nothing shows that the release key signed it ({why}). `azci update` brings the newest release. For a program that you built yourself, add --unsigned"
                ));
            }
        };
        let version = (ask.version)(&self.at).map_err(|why| format!("{path} is not taken: {why}"))?;
        Ok(format!("{path}: azci {version}, sha384 {sha384}, {standing}"))
    }

    /// Says who may start the copy, before it lies in its place.
    pub fn open_to(&self, access: &Access, lists: &dyn Lists) -> Result<(), String> {
        own_box_access::give(&self.at, access, lists)
    }

    /// Gives the copy its name, in one step: at any moment a whole program lies there, and nobody can start it who is not named.
    pub fn put(self, place: &Path) -> Result<(), String> {
        fs::rename(&self.at, place).map_err(|e| fsio::io_error(place, &e))?;
        let found = digest(place)?;
        if found.as_deref() == Some(self.sha384.as_str()) { Ok(()) } else { Err(format!("{}: other bytes lie there than azci put there", place.display())) }
    }
}

/// Everybody may see the folder of the copy, and only root writes there. Who may start what lies in it is another question.
fn open_folder(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| fsio::io_error(path, &e))?;
    let _ = path;
    Ok(())
}

/// Lets the group with this number read and start the file, or nobody but root with [`ROOT`].
#[cfg(unix)]
fn for_group(file: &Path, group: u32) -> Result<(), String> {
    let mode = if group == ROOT { 0o700 } else { 0o750 };
    std::os::unix::fs::chown(file, None, Some(group)).and_then(|()| fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(mode))).map_err(|e| fsio::io_error(file, &e))
}

/// Only Linux makes boxes.
#[cfg(not(unix))]
fn for_group(_: &Path, _: u32) -> Result<(), String> {
    Ok(())
}

/// The sha384 of the program at `place`, or `None` when there is none.
pub fn digest(place: &Path) -> Result<Option<String>, String> {
    match fs::File::open(place) {
        Ok(file) => replicate::sha384_of_reader(file).map(|sha384| Some(sha384.trim_start_matches("sha384:").to_string())).map_err(|why| format!("{}: {why}", place.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(fsio::io_error(place, &e)),
    }
}

/// The signature of a copy: the files beside the original, else the newest release of the host that the install scripts take.
pub fn signature(original: &Path, program: &Program) -> Signature {
    let release = match cache_trust::release_key() {
        Ok(release) => release,
        Err(why) => return Signature::NotShown(why),
    };
    if update_record::check_beside(original, program, &release).is_ok() {
        return Signature::Good;
    }
    // the folder of the store is for a manifest that is kept, and this one is not
    match program_source::newest_names(&Source::of_this_computer(Path::new("/")), program) {
        Ok(()) => Signature::Good,
        Err(why) => Signature::NotShown(why),
    }
}

/// What the program says to `--version`. It runs as the user nobody, who can do nothing here, and that user can start the file for as long as it is asked.
/// It is not in its place then, so the profile gives it no right.
pub fn version(program: &Path) -> Result<String, String> {
    let id = |name: &str| format!("--{name}={NOBODY}");
    let words = [id("reuid"), id("regid"), "--clear-groups".to_string(), "--no-new-privs".to_string(), program.display().to_string(), "--version".to_string()];
    // root starts it: no folder that somebody else can write to is looked in
    for_group(program, NOBODY)?;
    let ran = Run::new(Starts::file("/usr/bin/setpriv"), words, Env::Empty, Time::AtMost(VERSION_TIME)).folder("/").run().map_err(|why| why.to_string());
    for_group(program, ROOT)?;
    let ran = ran?;
    let said = ran.out.text();
    let version = said.trim().strip_prefix("azci ").filter(|version| (1..=64).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b)));
    match version {
        Some(version) if ran.went_well() => Ok(version.to_string()),
        Some(_) | None => Err(format!("asked for its version it {}, and azci names its version there", ran.end)),
    }
}

/// Which azci makes the boxes for the one at `own`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    /// Itself: there is no copy, or it is the copy.
    Itself,
    /// The copy, which is the same build.
    TheCopy,
    /// Itself, although there is a copy: that one is another build.
    ItselfBesideAnother,
    /// Itself, although there is a copy: this account may not read or start it.
    ItselfBesideAClosed,
}

pub fn maker(own: &Path, copy: &Path) -> Result<Maker, String> {
    if own == copy {
        return Ok(Maker::Itself);
    }
    match fs::metadata(copy) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Maker::Itself),
        Err(e) => return Err(fsio::io_error(copy, &e)),
        Ok(_) => {}
    }
    match fs::File::open(copy) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(Maker::ItselfBesideAClosed),
        Err(e) => return Err(fsio::io_error(copy, &e)),
        Ok(_) => {}
    }
    let same = fsio::same_bytes(own, copy).map_err(|e| format!("{} and {} cannot be compared: {e}", own.display(), copy.display()))?;
    Ok(if same { Maker::TheCopy } else { Maker::ItselfBesideAnother })
}

#[cfg(test)]
#[path = "own_box_program_test.rs"]
mod tests;
