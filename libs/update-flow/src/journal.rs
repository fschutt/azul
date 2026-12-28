//! How far an update got: one small file, written and on the disk before the step that it names. Example: after a power cut it says `PuttingIn`, so
//! the files may be half old and half new and the copy is put back. A file that cannot be read is an error: a machine without an update has no such file.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::check::Findings;

/// The number of the form of the file.
pub const FORMAT: u32 = 2;
/// The most bytes of the file.
pub const MOST_BYTES: u64 = 4 << 20;
const FILE: &str = "update.json";

/// How far an update got: what is being done now. What comes next says [`Stage::next`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// A new version is known and checked. The tests before run.
    Known,
    /// The part is being closed to the outside.
    Closing,
    /// The part is closed. The copy is being made.
    Keeping,
    /// The copy is whole. The new version is being put in: it may be there, or half of it.
    PuttingIn,
    /// The new version is in place. The tests after run.
    PutIn,
    /// The new version is good and stays. It is being opened: from here on something may have come in, and the copy is old.
    Opening,
    /// The new version is open. The tests run once more, now from outside as well.
    Opened,
    /// The copy is being put back.
    GoingBack,
    /// The old version is whole in its place, and from here on the copy is only kept. It is being started, opened and tested.
    OldInPlace,
}

impl Stage {
    pub const FIRST: Stage = Stage::Known;

    /// The next one in the order of the file: the way forward to its end, then the way back. `None` after the last. Tests walk through
    /// all stages with it, beginning at [`Stage::FIRST`].
    #[must_use]
    pub const fn next(self) -> Option<Stage> {
        match self {
            Stage::Known => Some(Stage::Closing),
            Stage::Closing => Some(Stage::Keeping),
            Stage::Keeping => Some(Stage::PuttingIn),
            Stage::PuttingIn => Some(Stage::PutIn),
            Stage::PutIn => Some(Stage::Opening),
            Stage::Opening => Some(Stage::Opened),
            Stage::Opened => Some(Stage::GoingBack),
            Stage::GoingBack => Some(Stage::OldInPlace),
            Stage::OldInPlace => None,
        }
    }

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Stage::Known => "known",
            Stage::Closing => "closing",
            Stage::Keeping => "keeping",
            Stage::PuttingIn => "putting-in",
            Stage::PutIn => "put-in",
            Stage::Opening => "opening",
            Stage::Opened => "opened",
            Stage::GoingBack => "going-back",
            Stage::OldInPlace => "old-in-place",
        }
    }

    /// How often a stage is begun before the update gives it up. Example: putting the new version in broke off twice, so the third start puts the old
    /// version back. Opening has no such other way, and giving up leaves the part closed, so it is tried 10 times and a person is told at the third.
    #[must_use]
    pub const fn most_starts(self) -> u32 {
        match self {
            Stage::Known | Stage::Closing | Stage::Keeping | Stage::PuttingIn | Stage::PutIn => 2,
            Stage::Opening | Stage::Opened | Stage::GoingBack | Stage::OldInPlace => 10,
        }
    }
}

/// Whether the part was closed for this update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Gate {
    NotAsked,
    /// It was closed, or that was tried: it has to be opened at the end.
    Shut,
    /// This kind of part stays open.
    NotNeeded,
}

/// Who is at work on the update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    /// A run, or it was broken off.
    Runs,
    /// The run is over and the update waits for a person.
    Waits,
}

/// What is written down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub format: u32,
    /// The name of this update, for what it makes and has to find again.
    pub run: String,
    /// Which part: a name of [`crate::part::Part::id`].
    pub part: String,
    pub from: String,
    pub to: String,
    pub stage: Stage,
    /// How often this stage was begun.
    pub starts: u32,
    /// The stage took longer than it may, and the run was ended.
    pub late: bool,
    /// Somebody was told that this update has trouble.
    pub alerted: bool,
    pub standing: Standing,
    pub gate: Gate,
    /// Milliseconds since 1970.
    pub began_ms: u64,
    /// When each stage began, in milliseconds since 1970: what took how long.
    pub times: Vec<(Stage, u64)>,
    /// The first moment in which something may have come in to the new version. None before it was opened.
    pub opened_ms: Option<u64>,
    /// What the tests before found.
    pub before: Findings,
    /// Where the copy is, when it is whole. None before the copy was made.
    pub copy: Option<String>,
    /// Why it goes back.
    pub why: Option<String>,
}

impl Journal {
    #[must_use]
    pub fn new(part: &str, from: &str, to: &str, now_ms: u64) -> Journal {
        Journal {
            format: FORMAT,
            run: format!("{now_ms}-{}", std::process::id()),
            part: part.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            stage: Stage::FIRST,
            starts: 0,
            late: false,
            alerted: false,
            standing: Standing::Runs,
            gate: Gate::NotAsked,
            began_ms: now_ms,
            times: Vec::new(),
            opened_ms: None,
            before: Findings::default(),
            copy: None,
            why: None,
        }
    }
}

/// Makes the folder, and forces each new one into the one above it: else a power cut takes the folder away with the file in it.
fn make_folder(folder: &Path) -> io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    let above = folder.parent().filter(|above| !above.as_os_str().is_empty());
    if let Some(above) = above {
        make_folder(above)?;
    }
    if let Err(e) = fs::create_dir(folder) {
        // somebody else made it in this moment
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    sync_folder(above.unwrap_or(Path::new(".")))
}

/// The place of the file.
#[derive(Clone, Debug)]
pub struct Place {
    folder: PathBuf,
}

fn named(path: &Path, e: &io::Error) -> String {
    format!("{}: {e}", path.display())
}

/// A rename is on the disk when its folder is.
fn sync_folder(folder: &Path) -> io::Result<()> {
    if cfg!(unix) {
        File::open(folder)?.sync_all()?;
    }
    Ok(())
}

impl Place {
    #[must_use]
    pub fn new(folder: &Path) -> Place {
        Place { folder: folder.to_path_buf() }
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn file(&self) -> PathBuf {
        self.folder.join(FILE)
    }

    /// The update that is under way or was broken off; `None` without one.
    ///
    /// # Errors
    ///
    /// The file is there and cannot be read, or is of a form that this program does not know.
    pub fn read(&self) -> Result<Option<Journal>, String> {
        let path = self.file();
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(named(&path, &e)),
        };
        let mut bytes = Vec::new();
        file.take(MOST_BYTES + 1).read_to_end(&mut bytes).map_err(|e| named(&path, &e))?;
        if bytes.len() as u64 > MOST_BYTES {
            return Err(format!("{}: longer than {MOST_BYTES} bytes", path.display()));
        }
        let journal: Journal = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        if journal.format != FORMAT {
            return Err(format!("{}: written by another version (form {}, this one reads {FORMAT})", path.display(), journal.format));
        }
        Ok(Some(journal))
    }

    /// Writes it whole: after a cut the file has the old text or the new one.
    ///
    /// # Errors
    ///
    /// The disk.
    pub fn write(&self, journal: &Journal) -> Result<(), String> {
        let (path, part) = (self.file(), self.folder.join("update.json.part"));
        let text = serde_json::to_vec_pretty(journal).map_err(|e| e.to_string())?;
        if text.len() as u64 > MOST_BYTES {
            return Err(format!("{}: longer than {MOST_BYTES} bytes", path.display()));
        }
        make_folder(&self.folder).map_err(|e| named(&self.folder, &e))?;
        let written = File::create(&part).and_then(|mut file| {
            file.write_all(&text)?;
            file.sync_all()
        });
        written.map_err(|e| named(&part, &e))?;
        fs::rename(&part, &path).and_then(|()| sync_folder(&self.folder)).map_err(|e| named(&path, &e))
    }

    /// The update is over.
    ///
    /// # Errors
    ///
    /// The disk. The file is still there then, and the next [`crate::flow::resume`] takes it up.
    pub fn clear(&self) -> Result<(), String> {
        let path = self.file();
        match fs::remove_file(&path) {
            Ok(()) => sync_folder(&self.folder).map_err(|e| named(&path, &e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(named(&path, &e)),
        }
    }
}

#[cfg(test)]
#[path = "journal_test.rs"]
mod tests;
