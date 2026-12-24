//! The compiled program of the server functions on the disk. The host reads it at every start, without a check of what the machine code does, so a
//! file that is damaged (a full disk, a server that lost its power) can end the host. It must not do that at every start for ever: a file that no host
//! has come through, or that the engine refuses, is thrown away and compiled again.

use std::{
    fs::{self, File},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

/// One compiled program in the cache folder.
#[derive(Debug)]
pub(super) struct Kept {
    file: PathBuf,
}

impl Kept {
    /// `name` tells the program and the engine that it was compiled for.
    pub(super) fn new(cache: &Path, name: &str) -> Kept {
        Kept { file: cache.join(format!("{name}.bin")) }
    }

    /// The file that is there while a host reads the program.
    fn mark(&self) -> PathBuf {
        self.file.with_extension("trying")
    }

    fn part(&self, pid: u32) -> PathBuf {
        self.file.with_extension(format!("{pid}.part"))
    }

    /// Whether the program can be read. One that the last host began to read and did not come through is removed.
    pub(super) fn is_there(&self) -> Result<bool, String> {
        if self.mark().exists() {
            say(&format!("the engine ended while it read {}: it is compiled again", self.file.display()));
            remove(&self.file)?;
            remove(&self.mark())?;
        }
        Ok(self.file.is_file())
    }

    /// Writes the program with `make`. It takes its name when it is whole and on the disk.
    pub(super) fn write(&self, make: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
        self.sweep();
        let part = self.part(std::process::id());
        make(&part)?;
        File::open(&part).and_then(|file| file.sync_all()).map_err(|error| format!("{}: {error}", part.display()))?;
        fs::rename(&part, &self.file).map_err(|error| format!("{}: {error}", self.file.display()))
    }

    /// Reads the program with `read`. One that it refuses is removed, so the next host compiles it. A folder that takes no mark (a full disk) keeps
    /// nobody from reading a good program.
    pub(super) fn read<T>(&self, read: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
        let mark = self.mark();
        if let Err(error) = File::create(&mark) {
            say(&format!("{}: {error}", mark.display()));
        }
        let read = read(&self.file).map_err(|why| match remove(&self.file) {
            Ok(()) => format!("{}: {why}; it is compiled again", self.file.display()),
            Err(also) => format!("{}: {why}; {also}", self.file.display()),
        });
        if let Err(why) = remove(&mark) {
            say(&why);
        }
        read
    }

    /// Removes what hosts left that ended while they compiled this program.
    fn sweep(&self) {
        let (Some(folder), Some(stem)) = (self.file.parent(), self.file.file_stem().and_then(|stem| stem.to_str())) else { return };
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let pid = name.to_str().and_then(|name| name.strip_prefix(stem)?.strip_prefix('.')?.strip_suffix(".part")?.parse::<u32>().ok());
            if pid.is_some_and(|pid| !crate::sys::alive(pid)) {
                // drop: what cannot be removed now is tried again with the next program
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// One line for the log. Not `eprintln!`, which panics when nobody reads it, and a panic ends the host.
fn say(text: &str) {
    // drop: nobody reads the log, and the host goes on all the same
    let _ = writeln!(io::stderr(), "azrun: {text}");
}

fn remove(file: &Path) -> Result<(), String> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(format!("{}: {error}", file.display())),
        Ok(()) | Err(_) => Ok(()),
    }
}

#[cfg(test)]
#[path = "kept_test.rs"]
mod tests;
