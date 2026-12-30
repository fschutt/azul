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

/// How urgent a release is for this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Ordinary,
    /// The installed version has a known hole, and the release does not have it. "Skip this version" does not count for it.
    Security,
}

impl Release {
    /// What the list that came with the release says about it, for a computer that has `installed` of the app `app`.
    #[must_use]
    pub fn weight(&self, app: &str, installed: &str) -> Weight {
        let list = self
            .proof
            .as_ref()
            // collapse-ok: the engine has read this list; one without signatures (a test build) names no hole
            .and_then(|bundle| List::parse(&bundle.list.text).ok());
        let closes = list.is_some_and(|list| {
            let holes = list.safe_from(app);
            holes.has_hole(installed) && !holes.has_hole(&self.version)
        });
        if closes {
            Weight::Security
        } else {
            Weight::Ordinary
        }
    }
}

/// Whether a version of an app has a security hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hole {
    Known,
    NoneKnown,
    /// The newest list that this computer has seen cannot be read, or does not name the app, or another channel names a hole that may be in it.
    NotKnown,
}

/// Whether `back`, the version of the app of `paths` to go back to, has a hole.
///
/// The list of its own channel answers. A hole that the other channel names counts when its fix is within reach of the own channel. A fix that is
/// ahead of it, 0.4.0-beta.2 when stable has 0.3.3, says nothing of 0.3.2: the own list has answered it when it is the newer one, else nobody has.
#[must_use]
pub fn hole_of(paths: &AppPaths, back: &Release) -> Hole {
    let Some(own_channel) = Channel::parse(&back.channel) else {
        return Hole::NotKnown;
    };
    let kept = Channel::ALL.iter().filter_map(|channel| {
        let text = read_small_text(&file(&paths.marks(*channel)), FILE_MAX)?;
        // collapse-ok: a damaged file is the answer "not known"
        Bundle::from_bytes(text.as_bytes()).ok()
    });
    let installed = read_json::<Release>(&paths.current().join(RELEASE_FILE));
    let lists: Vec<List> = kept
        .chain(installed.and_then(|release| release.proof))
        .chain(back.proof.clone())
        // collapse-ok: the same
        .filter_map(|bundle| List::parse(&bundle.list.text).ok())
        .collect();
    let newest_of = |channel: Channel| {
        let of_it = lists.iter().filter(|list| list.channel == channel.name());
        of_it.max_by_key(|list| list.issued)
    };
    let Some(own) = newest_of(own_channel) else {
        return Hole::NotKnown;
    };
    let Some(offered) = own.newest(&paths.key) else {
        return Hole::NotKnown;
    };
    if offered.safe_from.has_hole(&back.version) {
        return Hole::Known;
    }
    let answers = Channel::ALL.map(|channel| {
        let list = newest_of(channel);
        let named = list
            .and_then(|list| list.newest(&paths.key))
            .filter(|release| release.safe_from.has_hole(&back.version));
        let is_ahead = named.is_some_and(|r| r.safe_from.is_ahead_of(&r.version, &offered.version));
        if named.is_some() && !is_ahead {
            return Hole::Known;
        }
        let issued = list.map_or(0, |list| list.issued);
        match Marks::read(&paths.marks(channel)) {
            // There may have been a newer list.
            Err(_) => Hole::NotKnown,
            Ok(seen) if seen.issued > issued.max(own.issued) => Hole::NotKnown,
            Ok(_) if is_ahead && issued > own.issued => Hole::NotKnown,
            Ok(_) => Hole::NoneKnown,
        }
    });
    [Hole::Known, Hole::NotKnown]
        .into_iter()
        .find(|answer| answers.contains(answer))
        .unwrap_or(Hole::NoneKnown)
}

#[cfg(test)]
#[path = "seen_test.rs"]
mod tests;
