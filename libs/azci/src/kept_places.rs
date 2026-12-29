//! What azci keeps in a folder or on a drive that a person named (`--logs-to`, `--artifacts-to`, `[storage] location`): a note of every
//! file it put there, so that it can take its own files away again and no other.
//!
//! - `[storage] keep_days = N` removes azci's files from the places N days after they were put there. Without it they stay.
//! - A full place: with `[storage] when_full = "evict"` (the default) the oldest files that azci put there go and the file is tried
//!   again, unless it is larger than all of them together; the files of the run that is being sent stay. With `"fail"` the file stays on
//!   this machine. Either way `azci status` says so until a file fits again.
//!
//! ```text
//! <store>/kept-places       one line for each file: <ms> <bytes> <TAB> <place> <TAB> <name>
//! <store>/place-full        <ms> <TAB> <place> <TAB> <what happened>
//! ```

use std::{fs, path::Path};

use crate::{
    clock::{iso_time, now_ms},
    job::Store,
    location::{Folder, PutError},
    mesh::settings::{self, WhenFull},
};

const NOTES: &str = "kept-places";
const FULL: &str = "place-full";
/// How often room is made for one file.
const ROUNDS: usize = 4;

/// How many files went, and their bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub count: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Note {
    at: u64,
    bytes: u64,
    place: String,
    name: String,
}

impl Note {
    fn line(&self) -> String {
        format!("{} {}\t{}\t{}\n", self.at, self.bytes, self.place, self.name)
    }

    fn parse(line: &str) -> Option<Note> {
        let mut parts = line.splitn(3, '\t');
        let (at, bytes) = parts.next()?.split_once(' ')?;
        Some(Note { at: at.parse().ok()?, bytes: bytes.parse().ok()?, place: parts.next()?.to_string(), name: parts.next()?.to_string() })
    }
}

fn read(store: &Store) -> Vec<Note> {
    fs::read_to_string(store.root.join(NOTES)).unwrap_or_default().lines().filter_map(Note::parse).collect()
}

/// Changes the notes; processes take turns.
fn change(store: &Store, how: impl FnOnce(&mut Vec<Note>)) -> Result<(), String> {
    let file = store.root.join(NOTES);
    crate::fsio::locked(&file, || {
        let mut notes = read(store);
        how(&mut notes);
        crate::fsio::write_whole(&file, notes.iter().map(Note::line).collect::<String>())
    })
}

/// Removes the files of `gone` from their places, and their notes. A file that is not there any more counts as removed. `known` is a
/// place that is open already.
fn remove(store: &Store, gone: &[Note], known: Option<&Folder>) -> Kept {
    let mut kept = Kept::default();
    let mut done = Vec::new();
    for note in gone {
        let Some(place) = known.filter(|place| place.name() == note.place).cloned().or_else(|| Folder::of_location(&note.place)) else { continue };
        if place.remove(&note.name).is_ok() {
            kept.count += 1;
            kept.bytes += note.bytes;
            done.push(note.clone());
        }
    }
    let _ = change(store, |notes| notes.retain(|note| !done.contains(note)));
    kept
}

/// Puts a file of this machine into a place, sealed on a drive, and notes it. A full place is dealt with as the settings say.
pub fn put(store: &Store, place: &Folder, name: &str, file: &Path, bytes: u64) -> Result<(), String> {
    if name.contains(['\t', '\n']) {
        return Err("a tab or a line break in the name".to_string());
    }
    let when_full = settings::load(store).storage_when_full.unwrap_or_default();
    for round in 0.. {
        match place.put_sealed(name, file, crate::step_place::Whose::Azci) {
            Ok(()) => break,
            Err(PutError::Other(why)) => return Err(why),
            Err(PutError::Full(why)) => {
                // the files of one run have its code as their first folder: what was just sent does not go for what comes next
                let same_run = |other: &str| name.split_once('/').is_some_and(|(run, _)| crate::job::Code::parse(run).is_some() && other.split_once('/').is_some_and(|(of, _)| of == run));
                let mut mine: Vec<Note> = read(store).into_iter().filter(|note| note.place == place.name() && note.name != name && !same_run(&note.name)).collect();
                mine.sort_by_key(|note| note.at);
                let all: u64 = mine.iter().map(|note| note.bytes).sum();
                if all < bytes {
                    mine.clear();
                }
                // a tenth of what is there each time, at least the size of the file
                let want = (all / 10).max(bytes);
                let mut room = 0;
                let oldest: Vec<Note> = mine
                    .into_iter()
                    .take_while(|note| {
                        let enough = room >= want;
                        room += note.bytes;
                        !enough
                    })
                    .collect();
                let gone = if when_full == WhenFull::Evict && round < ROUNDS { remove(store, &oldest, Some(place)) } else { Kept::default() };
                let said = if gone.count > 0 { format!("{} old files of azci went", gone.count) } else { "new files stay on this machine".to_string() };
                let _ = crate::fsio::write_whole(&store.root.join(FULL), format!("{}\t{}\t{said}", now_ms(), place.name()));
                if gone.count == 0 {
                    return Err(format!("{} is full: {why}", place.name()));
                }
            }
        }
    }
    let note = Note { at: now_ms(), bytes, place: place.name(), name: name.to_string() };
    change(store, |notes| {
        notes.retain(|old| (old.place != note.place) || (old.name != note.name));
        notes.push(note);
    })?;
    // a place that has just taken a file without making room for it is not full any more
    if full(store).is_some_and(|(at, of, _)| of == place.name() && now_ms().saturating_sub(at) > 60_000) {
        let _ = fs::remove_file(store.root.join(FULL));
    }
    Ok(())
}

/// When a place was full last: the time, the place and what happened.
fn full(store: &Store) -> Option<(u64, String, String)> {
    let text = fs::read_to_string(store.root.join(FULL)).ok()?;
    let mut parts = text.splitn(3, '\t');
    Some((parts.next()?.parse().ok()?, parts.next()?.to_string(), parts.next()?.trim().to_string()))
}

/// The line of `azci status` about a full place.
pub fn full_line(store: &Store) -> Option<String> {
    let (at, place, said) = full(store)?;
    Some(format!("{place} was full at {}: {said}", iso_time(at)))
}

/// Removes azci's files from the places when `[storage] keep_days` is over.
pub fn sweep(store: &Store, at: u64) -> Kept {
    let Some(days) = settings::load(store).storage_keep_days.filter(|days| *days > 0) else { return Kept::default() };
    let old: Vec<Note> = read(store).into_iter().filter(|note| at.saturating_sub(note.at) > days.saturating_mul(86_400_000)).collect();
    if old.is_empty() { Kept::default() } else { remove(store, &old, None) }
}

#[cfg(all(test, unix))]
#[path = "kept_places_test.rs"]
mod tests;
