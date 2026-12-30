//! The newest list of each channel that this computer has checked, and what it says about the version to go back to.
//!
//! The list is kept beside the date of it (`<azlin>/apps/.updates/<channel>/list.json`) at every look, also when it offers nothing. Example: 0.3.1
//! is installed, and only a later list says that 0.3.0 has a hole. Nothing is newer than 0.3.1, so no release brings that list along.
//!
//! **What is kept is only shown.** Nothing is installed, offered or refused because of it: any program of the person can write the file.
//!
//! No azul types here: tested without a window.

use std::path::PathBuf;

use azul_app_release::{
    bundle::{Bundle, FILE_MAX},
    list::List,
    marks::{Marks, Place},
    Refusal,
};

use super::{read_json, read_small_text, write_bytes, AppPaths, Release, RELEASE_FILE};
use crate::azlin_config::Channel;

fn file(place: &Place) -> PathBuf {
    place.list_file().with_file_name("list.json")
}

/// Keeps `bundle`, a checked list of the channel of `place`. When it cannot be written, the date beside it is newer than the list that is
/// there, and [`hole_of`] says that it does not know.
pub(super) fn keep(bundle: &Bundle, place: &Place) {
    let (path, bytes) = (file(place), bundle.to_bytes());
    // Every app looks, and mostly nothing is new.
    if read_small_text(&path, FILE_MAX).is_some_and(|there| there.as_bytes() == bytes) {
        return;
    }
    if let Err(e) = write_bytes(&path, &bytes) {
        eprintln!("[update] {}: {e}", path.display());
    }
}

/// Whether a version of an app has a security hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hole {
    Known,
    NoneKnown,
    /// The newest list that this computer has seen cannot be read, or none names the app.
    NotKnown,
}

/// What the lists say about `version` of the app of `paths`: the kept ones and the one that came with the installed version. A hole that one of
/// them names is known. That there is none says only the newest list that this computer has seen.
#[must_use]
pub fn hole_of(paths: &AppPaths, version: &str) -> Hole {
    let places = Channel::ALL.map(|channel| paths.marks(channel));
    let kept = places.iter().filter_map(|place| {
        let text = read_small_text(&file(place), FILE_MAX)?;
        // collapse-ok: a damaged file is the answer "not known"
        Bundle::from_bytes(text.as_bytes()).ok()
    });
    let installed = read_json::<Release>(&paths.current().join(RELEASE_FILE));
    let lists: Vec<List> = kept
        .chain(installed.and_then(|release| release.proof))
        // collapse-ok: the same
        .filter_map(|bundle| List::parse(&bundle.list.text).ok())
        .collect();
    if lists
        .iter()
        .any(|list| list.safe_from(&paths.key).has_hole(version))
    {
        return Hole::Known;
    }
    let names_the_app = lists.iter().any(|list| list.newest(&paths.key).is_some());
    let newest = lists.iter().map(|list| list.issued).max();
    let seen: Result<Vec<u64>, Refusal> = places
        .iter()
        .map(|place| Marks::read(place).map(|marks| marks.issued))
        .collect();
    match (seen, newest) {
        (Ok(seen), Some(newest))
            if names_the_app && seen.iter().all(|issued| *issued <= newest) =>
        {
            Hole::NoneKnown
        }
        (Ok(_) | Err(_), Some(_) | None) => Hole::NotKnown,
    }
}

#[cfg(test)]
#[path = "seen_test.rs"]
mod tests;
