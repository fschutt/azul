//! How far an update got: one small file, written and on the disk before the step that it names. After a power cut it says whether the new version may be
//! in place. A file that cannot be read is an error and never "no update".

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::check::Findings;

/// The number of the form of the file.
pub const FORMAT: u32 = 1;
/// The most bytes of the file.
pub const MOST_BYTES: u64 = 4 << 20;
const FILE: &str = "update.json";

/// How far an update got. The order is the order of the steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// A new version is known and checked. The tests before run.
    Known,
    /// The tests before are written down. The copy is made.
    TestedBefore,
    /// The copy is whole. Nothing is replaced yet.
    CopyKept,
    /// The new version is being put in: it may be there, or half of it.
    PuttingIn,
    /// The new version is in place. The tests after run.
    PutIn,
    /// The copy is being put back.
    GoingBack,
}

impl Stage {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Stage::Known => "known",
            Stage::TestedBefore => "tested-before",
            Stage::CopyKept => "copy-kept",
            Stage::PuttingIn => "putting-in",
            Stage::PutIn => "put-in",
            Stage::GoingBack => "going-back",
        }
    }
}

/// What is written down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub format: u32,
    /// Which part: a name of [`crate::part::Part::id`].
    pub part: String,
    pub from: String,
    pub to: String,
    pub stage: Stage,
    /// Milliseconds since 1970.
    pub began_ms: u64,
    /// When each stage began, in milliseconds since 1970: what took how long.
    pub times: Vec<(Stage, u64)>,
    /// What the tests before found.
    pub before: Findings,
    /// Where the copy is, when it is whole.
    pub copy: Option<String>,
    /// Why it goes back.
    pub why: Option<String>,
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
    match fs::create_dir(folder) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        Ok(()) | Err(_) => {}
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

    /// The update that was begun and not ended; `None` when there is none.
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
