//! Folders whose files the system reads by itself, at a login or at the start of a program.
//!
//! What another member puts into a shared drive comes down by itself. In the home folder that would be a program start:
//!
//! ```text
//! /Users/me                      synced with the drive of a club
//! /Users/me/.zshrc               written by another member, run by the next terminal
//! /Users/me/Library/LaunchAgents/x.plist    run at the next login
//! ```
//!
//! The other way round, `/Users/me/.ssh/id_ed25519` would go up to all members. So [`check`] refuses such a folder before it is paired
//! with a drive: the home folder and what holds it, its hidden folders, the folders of the system.

use std::{
    ffi::OsStr,
    fmt, fs, io,
    path::{Component, Path, PathBuf, Prefix},
};

use crate::{
    beneath::name::System,
    names::{fold, Volume},
};

/// Why a folder is not one that other people may write into.
#[derive(Debug)]
pub enum StartPlace {
    /// It is the home folder, or the home folder lies in it.
    Home,
    /// It is this folder, lies in it, or holds it: the system starts programs from there or reads its settings there.
    Reads(String),
    /// Nobody can tell where the path leads: a link to nothing, or a folder that may not be read.
    Unknown(io::Error),
}

impl fmt::Display for StartPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartPlace::Home => f.write_str("it is the home folder, or holds it"),
            StartPlace::Reads(place) => write!(f, "the system starts programs from {place}"),
            StartPlace::Unknown(e) => write!(f, "it cannot be read: {e}"),
        }
    }
}

impl std::error::Error for StartPlace {}

/// Whether other people may write into `folder`, which need not be there yet. Links in both paths are followed first, so a link to the
/// home folder counts as the home folder. A phone has no `home`: there only the folders of the system count.
///
/// # Errors
///
/// [`StartPlace`] says which rule the folder breaks.
pub fn check(folder: &Path, home: Option<&Path>) -> Result<(), StartPlace> {
    let real = |path: &Path| real_path(path).map(|path| names_of(&path)).map_err(StartPlace::Unknown);
    let home = home.map(real).transpose()?;
    judge(System::here(), &real(folder)?, home.as_deref())
}

/// `path` without links. What is not there yet keeps its name below the deepest folder that is there.
fn real_path(path: &Path) -> io::Result<PathBuf> {
    let mut there = path;
    loop {
        match fs::canonicalize(there) {
            Ok(real) => {
                let rest = path.strip_prefix(there).unwrap_or(Path::new(""));
                return Ok(if rest.as_os_str().is_empty() { real } else { real.join(rest) });
            }
            // The name is there and leads nowhere: a link to nothing. Whoever makes its target later chooses the folder.
            Err(e) if e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(there).is_ok() => return Err(e),
            Err(e) if e.kind() == io::ErrorKind::NotFound => match there.parent() {
                Some(parent) => there = parent,
                None => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
}

/// The names of a path from the top: `/Users/me` is `Users`, `me`, and `C:\Users\me` is `C:`, `Users`, `me`.
fn names_of(path: &Path) -> Vec<String> {
    let text = |part: &OsStr| part.to_string_lossy().into_owned();
    path.components()
        .filter_map(|part| match part {
            Component::Prefix(prefix) => Some(match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => format!("{}:", char::from(letter)),
                _ => text(prefix.as_os_str()),
            }),
            Component::Normal(name) => Some(text(name)),
            Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect()
}

/// Folders below the home folder that are refused. A name that begins with a dot is refused too, whatever it is: `.config`, `.ssh`.
fn of_home(system: System) -> &'static [&'static [&'static str]] {
    match system {
        // `bin` is in the path of a login shell on many systems.
        System::Macos => &[&["Library"], &["Applications"], &["bin"]],
        System::Linux => &[&["bin"]],
        System::Windows => &[&["AppData"], &["Documents", "WindowsPowerShell"], &["Documents", "PowerShell"]],
    }
}

/// Folders of the system. On Windows they are named below the disk.
fn of_system(system: System) -> &'static [&'static [&'static str]] {
    match system {
        System::Macos => &[
            &["Applications"],
            &["Library"],
            &["System"],
            &["bin"],
            &["opt"],
            &["private", "etc"],
            &["private", "var", "at"],
            &["sbin"],
            &["usr"],
        ],
        System::Linux => &[
            &["bin"],
            &["boot"],
            &["etc"],
            &["lib"],
            &["lib64"],
            &["opt"],
            &["sbin"],
            &["usr"],
            &["var", "spool"],
        ],
        System::Windows => &[&["Windows"], &["Program Files"], &["Program Files (x86)"], &["ProgramData"]],
    }
}

/// The rule itself, on names, so that each system's list is tested on every system.
pub(crate) fn judge(system: System, folder: &[String], home: Option<&[String]>) -> Result<(), StartPlace> {
    let volume = Volume {
        case_insensitive: system != System::Linux,
        norm_insensitive: system != System::Linux,
        ..Volume::default()
    };
    let same = |a: &str, b: &str| fold(a, &volume) == fold(b, &volume);
    // Whether `path` begins with the names of `start`.
    let begins = |path: &[String], start: &[&str]| path.len() >= start.len() && path.iter().zip(start).all(|(a, b)| same(a, b));
    let shown = |names: &[&str]| match system {
        System::Windows => names.join("\\"),
        System::Macos | System::Linux => format!("/{}", names.join("/")),
    };
    let folder_names: Vec<&str> = folder.iter().map(String::as_str).collect();

    if let Some(home) = home {
        if begins(home, &folder_names) {
            return Err(StartPlace::Home);
        }
        let home_names: Vec<&str> = home.iter().map(String::as_str).collect();
        if begins(folder, &home_names) {
            let below = &folder[home.len()..];
            let hidden = below[0].starts_with('.').then(|| vec![below[0].as_str()]);
            let listed = || of_home(system).iter().find(|place| begins(below, place)).map(|place| place.to_vec());
            return match hidden.or_else(listed) {
                Some(place) => Err(StartPlace::Reads(shown(&[home_names, place].concat()))),
                None => Ok(()),
            };
        }
    }
    // On Windows the first name is the disk.
    let (disk, below) = match system {
        System::Windows => folder.split_at(folder.len().min(1)),
        System::Macos | System::Linux => folder.split_at(0),
    };
    let below_names: Vec<&str> = below.iter().map(String::as_str).collect();
    let holds = |place: &[&str]| {
        let place: Vec<String> = place.iter().map(ToString::to_string).collect();
        // A whole disk may be a data disk. The one that Windows lies on holds the home folder as well.
        !below.is_empty() && begins(&place, &below_names)
    };
    match of_system(system).iter().find(|place| begins(below, place) || holds(place)) {
        Some(place) => {
            let disk: Vec<&str> = disk.iter().map(String::as_str).collect();
            Err(StartPlace::Reads(shown(&[&disk[..], *place].concat())))
        }
        None if system != System::Windows && folder.is_empty() => Err(StartPlace::Reads(shown(&[]))),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "start_places_test.rs"]
mod start_places_test;
