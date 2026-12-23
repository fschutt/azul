//! Two windows (two programs) have one file open, and each writes the file's whole archive. The one that comes second finds another archive
//! than the one it read: what the other window did since ([`between`]) comes into it first ([`AppState::take_theirs`]), and then it writes.
//!
//! The ids are each window's own. A stroke, a slash and a clip are known by what they are, a note by its place.

use std::collections::BTreeSet;

use crate::{
    clip_part,
    conversation::Phase,
    deletion::Deletion,
    model::{Note, NoteState, Stroke},
    session::Loaded,
    AppState,
};

/// What another window did to a file's archive since this one read or wrote it.
#[derive(Debug, Default, PartialEq)]
pub struct Theirs {
    /// What it took away: the ids here.
    gone_strokes: BTreeSet<u64>,
    gone_slashes: BTreeSet<u64>,
    gone_notes: BTreeSet<u64>,
    /// The notes it wrote in, with the ids here.
    changed: Vec<Note>,
    /// What it added.
    came: Loaded,
}

impl Theirs {
    /// Whether it did nothing that is not here too.
    #[must_use]
    pub fn is_nothing(&self) -> bool {
        *self == Self { came: Loaded { root: self.came.root.clone(), file: self.came.file.clone(), ..Loaded::default() }, ..Self::default() }
    }
}

pub(crate) fn same_stroke(a: &Stroke, b: &Stroke) -> bool {
    a.page == b.page && a.started_unix_ms == b.started_unix_ms && a.points == b.points
}

pub(crate) fn same_slash(a: &Deletion, b: &Deletion) -> bool {
    a.page == b.page && a.words == b.words
}

fn same_place(a: &Note, b: &Note) -> bool {
    (a.page, a.x, a.y) == (b.page, b.x, b.y)
}

/// Whether the two say the same, whatever their ids are.
fn same_words(a: &Note, b: &Note) -> bool {
    Note { id: a.id, ..b.clone() } == *a
}

/// The ids of what stands in `ours` and `base` and not in `now`: it was taken away there.
fn gone<T>(base: &[T], now: &[T], ours: &[T], same: fn(&T, &T) -> bool, id: fn(&T) -> u64) -> BTreeSet<u64> {
    let has = |list: &[T], one: &T| list.iter().any(|other| same(other, one));
    ours.iter().filter(|one| has(base, one) && !has(now, one)).map(id).collect()
}

/// What another window did: `base` is the archive as this window read or wrote it last, `now` the one that is there, `ours` what this window
/// has.
#[must_use]
pub fn between(base: &Loaded, now: Loaded, ours: &Loaded) -> Theirs {
    let mut theirs = Theirs {
        gone_strokes: gone(&base.strokes, &now.strokes, &ours.strokes, same_stroke, |stroke| stroke.id),
        gone_slashes: gone(&base.slashes, &now.slashes, &ours.slashes, same_slash, |slash| slash.id),
        // (a note that was written in here stays, also when it was taken away there)
        gone_notes: ours
            .notes
            .iter()
            .filter(|note| base.notes.iter().any(|b| same_place(b, note) && same_words(b, note)) && !now.notes.iter().any(|n| same_place(n, note)))
            .map(|note| note.id)
            .collect(),
        changed: Vec::new(),
        came: Loaded { root: now.root, file: now.file, ..Loaded::default() },
    };
    let new = |stroke: &Stroke| !base.strokes.iter().chain(&ours.strokes).any(|known| same_stroke(known, stroke));
    theirs.came.strokes = now.strokes.into_iter().filter(new).collect();
    let new = |slash: &Deletion| !base.slashes.iter().chain(&ours.slashes).any(|known| same_slash(known, slash));
    theirs.came.slashes = now.slashes.into_iter().filter(new).collect();
    theirs.came.clips = now.clips.into_iter().filter(|clip| !base.clips.iter().chain(&ours.clips).any(|known| clip_part::holds(known, clip))).collect();
    for note in now.notes {
        let was = base.notes.iter().find(|b| same_place(b, &note));
        let here = ours.notes.iter().find(|o| same_place(o, &note));
        if was.is_some_and(|was| same_words(was, &note)) || here.is_some_and(|here| same_words(here, &note)) {
            continue;
        }
        match here {
            // only the other window wrote in it
            Some(here) if was.is_some_and(|was| same_words(was, here)) => theirs.changed.push(Note { id: here.id, ..note }),
            // it is new, or both wrote in it (then both stay), or it was taken away here while the other window wrote in it
            Some(_) | None => theirs.came.notes.push(note),
        }
    }
    theirs
}

impl AppState {
    /// What another window did to the open file ([`between`]) is done here too. `false`: it did nothing.
    pub(crate) fn take_theirs(&mut self, theirs: Theirs) -> bool {
        if theirs.is_nothing() {
            return false;
        }
        let gone: Vec<(u64, usize)> = self.strokes.iter().filter(|s| theirs.gone_strokes.contains(&s.id)).map(|s| (s.id, s.page)).collect();
        self.strokes.retain(|stroke| !theirs.gone_strokes.contains(&stroke.id));
        for (id, page) in gone {
            self.stroke_gone(id);
            self.ink.touch(page);
        }
        for slash in self.slashes.iter().filter(|slash| theirs.gone_slashes.contains(&slash.id)) {
            self.ink.touch(slash.page);
        }
        self.slashes.retain(|slash| !theirs.gone_slashes.contains(&slash.id));
        // (a note somebody speaks into here, or an agent works on, is left as it is)
        let busy: BTreeSet<u64> =
            self.notes.iter().filter(|n| n.state == NoteState::Listening || n.talk.phase == Phase::Working).map(|n| n.id).collect();
        for id in theirs.gone_notes.difference(&busy) {
            self.note_gone(*id);
        }
        let mut came = theirs.came;
        for changed in theirs.changed {
            if busy.contains(&changed.id) {
                came.notes.push(changed);
            } else if let Some(note) = self.notes.iter_mut().find(|note| note.id == changed.id) {
                *note = changed;
            }
        }
        // a clip that went on over there takes the place of its beginning
        self.clips.retain(|clip| !came.clips.iter().any(|came| clip_part::holds(came, clip)));
        self.add(came);
        true
    }
}

#[cfg(test)]
#[path = "session_merge_test.rs"]
mod session_merge_test;
