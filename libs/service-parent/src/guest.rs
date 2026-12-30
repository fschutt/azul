//! The variables that a program in the engine gets.
//!
//! azci and azrun start Wasmer with one `--env NAME=VALUE` for each variable. There the engine takes no empty value, and it cuts the blanks at both ends
//! of the word: with `--env FOO=` it ends at once, and with `--env "FOO=a "` the program gets `a`. From a file (`--env-file`) it takes every value as it
//! is, so such a value goes into the file. A secret goes there too, because every user of a machine can read the command line of a process.

use std::{
    collections::HashSet,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

/// Why the engine gets no variables.
#[must_use]
#[derive(Debug)]
pub enum NotGiven {
    /// The value of this variable goes into the file, and the engine reads no such name there.
    Name(String),
    /// The disk did not take the file: there may be room at the next try.
    Unwritten(PathBuf, io::Error),
}

impl fmt::Display for NotGiven {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotGiven::Name(name) => write!(out, "the variable {name:?} is a secret, or its value is empty or has a blank at one of its ends: the engine takes that only for a name of letters, digits, _ and ."),
            NotGiven::Unwritten(file, why) => write!(out, "{}: {why}", file.display()),
        }
    }
}

/// Which way a variable takes to the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Line,
    File,
}

/// Whether the engine reads exactly this name and this value from its command line.
fn way_of(name: &str, value: &str) -> Way {
    let fits = !name.is_empty() && !name.contains('=') && name.trim_start() == name && !value.is_empty() && value.trim() == value;
    if fits { Way::Line } else { Way::File }
}

/// The words of the command line that give the variables to the program. Those of `open` may stand on it, those of `hidden` hold a secret and may not.
/// `file` is written when one of them goes into it, and it is one of the words then. Its folder is there and is closed to other users. The caller takes the
/// file away when the engine has ended.
///
/// Of several variables with one name the program gets the last one, and those of `open` come after those of `hidden`.
pub fn words(open: &[(String, String)], hidden: &[(String, String)], file: &Path) -> Result<Vec<String>, NotGiven> {
    let all: Vec<(Way, &(String, String))> = hidden.iter().map(|one| (Way::File, one)).chain(open.iter().map(|one| (way_of(&one.0, &one.1), one))).collect();
    let (mut names, mut last) = (HashSet::new(), Vec::new());
    for &(way, one) in all.iter().rev() {
        if names.insert(one.0.as_str()) {
            last.push((way, one));
        }
    }
    let (mut words, mut text) = (Vec::new(), String::new());
    for (way, (name, value)) in last.into_iter().rev() {
        match way {
            Way::Line => words.extend(["--env".to_string(), format!("{name}={value}")]),
            Way::File if is_name_in_a_file(name) => text.push_str(&format!("{name}=\"{}\"\n", quoted(value))),
            Way::File => return Err(NotGiven::Name(name.clone())),
        }
    }
    if !text.is_empty() {
        write(file, &text).map_err(|why| NotGiven::Unwritten(file.to_path_buf(), why))?;
        words.extend(["--env-file".to_string(), file.display().to_string()]);
    }
    Ok(words)
}

/// The names that the engine reads in such a file. With another one in it the engine refuses the whole file.
fn is_name_in_a_file(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// A value between the double quotes of such a file. The signs that mean something there are the ones of a shell.
fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for letter in value.chars() {
        match letter {
            '\n' => out.push_str("\\n"),
            '\\' | '"' | '$' => out.extend(['\\', letter]),
            letter => out.push(letter),
        }
    }
    out
}

/// The number of the next file that is written.
static NEXT: AtomicU32 = AtomicU32::new(0);

/// Writes a file that only this user reads and that nobody changes. A reader finds the old one or the new one, and never a part.
fn write(file: &Path, text: &str) -> io::Result<()> {
    // a program that starts again with the same variables needs no room on the disk
    if fs::read(file).is_ok_and(|have| have == text.as_bytes()) {
        return Ok(());
    }
    // Several starts write side by side: each has a file of its own, and the last one to take the name has the same text as the others. The number of
    // a file that an earlier process with the number of this one has left is not free.
    let (fresh, to) = loop {
        let fresh = file.with_extension(format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match new_file(&fresh) {
            Err(why) if why.kind() == io::ErrorKind::AlreadyExists => {}
            made => break (fresh, made?),
        }
    };
    let written = io::Write::write_all(&mut &to, text.as_bytes()).and_then(|()| fs::rename(&fresh, file));
    if written.is_err() {
        // drop: the first error is the one to tell
        let _ = fs::remove_file(&fresh);
    }
    written
}

fn new_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o400);
    options.open(path)
}

#[cfg(test)]
#[path = "guest_test.rs"]
mod tests;
