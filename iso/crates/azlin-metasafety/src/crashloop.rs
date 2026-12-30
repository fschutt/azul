//! A server that stops again and again at one entry stops trying (planning/architecture.md section 2.4: "a voter that stops three times on
//! the same entry stops retrying").
//!
//! After each start the server writes down the first entry it is about to apply, on its disk, and crosses it out once that entry is
//! committed. If the program finds the note at its next start, it died in between, and the note counts how often. One note for each start
//! is enough: an entry that kills the program was not committed, so it is the first one again after the restart. The entries behind the
//! first one cost no write.
//!
//! Example: entry 50 kills the program. Start 1 begins at entry 50 and notes it. Start 2 finds the note and writes "1", start 3 "2",
//! start 4 "3" and does not touch entry 50 any more: the server says which entry it is and waits for a skip or for another release. The
//! release stands in the note, so a new release that can apply the entry gets tries of its own.
//!
//! An apply that comes back with an error, without the program dying, is counted at once ([`count_stop`]). A loss of power in the first
//! entry after a start counts as well; it takes three in a row to be wrong about it, and [`forget`] is the way out.

use azlin_regbase::{LogIndex, SmallText};

use crate::entry::EntryHash;
use crate::text::{Lines, NotOurs};

/// How often a server stops at one entry before it leaves it alone (planning/architecture.md section 2.4).
pub const STOPS_BEFORE_GIVING_UP: u8 = 3;

const HEAD: &str = "azlin-apply-marker 1";
const MAX_MARKER: usize = 1024;

/// The note about the entry that is being applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub index: LogIndex,
    pub entry: EntryHash,
    /// How often the program died over it, at most [`STOPS_BEFORE_GIVING_UP`].
    pub stops: u8,
    /// The release of the program that tried.
    pub release: SmallText,
}

/// What the disk holds is no [`Marker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the note about the entry being applied does not read")]
pub struct NotAMarker;

impl From<NotOurs> for NotAMarker {
    fn from(_: NotOurs) -> NotAMarker {
        NotAMarker
    }
}

impl Marker {
    /// The bytes for the disk.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        format!(
            "{HEAD}\nindex {}\nentry {}\nstops {}\nrelease {}\n",
            self.index, self.entry, self.stops, self.release
        )
        .into_bytes()
    }

    /// Reads [`Marker::to_bytes`].
    ///
    /// # Errors
    /// Any other bytes. The caller must not take that for "there is no note".
    pub fn from_bytes(bytes: &[u8]) -> Result<Marker, NotAMarker> {
        let mut lines = Lines::of(bytes, HEAD, MAX_MARKER)?;
        let index = LogIndex::new(lines.number("index")?);
        let entry = EntryHash::parse(lines.value("entry")?).ok_or(NotAMarker)?;
        let stops = u8::try_from(lines.number("stops")?).map_err(|_| NotAMarker)?;
        let release = SmallText::new(lines.value("release")?).map_err(|_| NotAMarker)?;
        lines.end()?;
        if stops > STOPS_BEFORE_GIVING_UP {
            return Err(NotAMarker);
        }
        Ok(Marker {
            index,
            entry,
            stops,
            release,
        })
    }
}

/// What the disk says about the last apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastApply {
    /// There is no note: the last apply came to its end.
    Finished,
    /// An apply began, and its end was not written down.
    Begun(Marker),
}

/// The note could not be read or written, with the words of the system.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the note about the entry being applied: {0}")]
pub struct MarkerFault(pub String);

/// The place of the note. A write counts only when it is on the disk (`fsync`), because the program may die in the next moment.
pub trait MarkerStore {
    /// # Errors
    /// It cannot be read, or it does not read as a [`Marker`].
    fn load(&mut self) -> Result<LastApply, MarkerFault>;

    /// # Errors
    /// It is not on the disk.
    fn store(&mut self, marker: &Marker) -> Result<(), MarkerFault>;

    /// # Errors
    /// The old one may still be there.
    fn clear(&mut self) -> Result<(), MarkerFault>;
}

/// The entry that this server leaves alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stuck {
    pub index: LogIndex,
    pub entry: EntryHash,
}

/// What a start found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// The last apply came to its end.
    Clean,
    /// The program died over an entry and tries it again.
    Again { index: LogIndex, stops: u8 },
    /// It died over it three times and does not try it again.
    Stuck(Stuck),
}

/// Reads the note at the start of the program and counts the stop. `applied` is the last entry that is committed on this server's disk,
/// `release` the release that starts.
///
/// # Errors
/// The note cannot be read or written. The server applies no entry then.
///
/// Caller: [`crate::guard::Guard::start`].
pub fn on_start(
    notes: &mut impl MarkerStore,
    applied: LogIndex,
    release: &SmallText,
) -> Result<Start, MarkerFault> {
    let marker = match notes.load()? {
        LastApply::Finished => return Ok(Start::Clean),
        LastApply::Begun(marker) => marker,
    };
    if marker.index <= applied {
        // the entry was committed, only the crossing out was cut off
        notes.clear()?;
        return Ok(Start::Clean);
    }
    if marker.release != *release {
        // the stops of another release do not count for this one; the next note begins at zero
        return Ok(Start::Clean);
    }
    count(notes, marker)
}

/// One more stop at the entry of `marker`, written down.
fn count(notes: &mut impl MarkerStore, marker: Marker) -> Result<Start, MarkerFault> {
    let stuck = Stuck {
        index: marker.index,
        entry: marker.entry,
    };
    if marker.stops >= STOPS_BEFORE_GIVING_UP {
        return Ok(Start::Stuck(stuck));
    }
    let stops = marker.stops.saturating_add(1);
    notes.store(&Marker { stops, ..marker })?;
    if stops >= STOPS_BEFORE_GIVING_UP {
        Ok(Start::Stuck(stuck))
    } else {
        Ok(Start::Again {
            index: stuck.index,
            stops,
        })
    }
}

/// Counts a stop without a restart: the apply of this entry came back with an error.
///
/// # Errors
/// The note cannot be read or written.
///
/// Caller: [`crate::guard::Guard::failed`].
pub fn count_stop(
    notes: &mut impl MarkerStore,
    index: LogIndex,
    entry: EntryHash,
    release: &SmallText,
) -> Result<Start, MarkerFault> {
    let stops = stops_at(notes, index, entry, release)?;
    count(
        notes,
        Marker {
            index,
            entry,
            stops,
            release: release.clone(),
        },
    )
}

/// The stops that this release had at this entry, as the note says.
fn stops_at(
    notes: &mut impl MarkerStore,
    index: LogIndex,
    entry: EntryHash,
    release: &SmallText,
) -> Result<u8, MarkerFault> {
    Ok(match notes.load()? {
        LastApply::Begun(old)
            if old.index == index && old.entry == entry && old.release == *release =>
        {
            old.stops
        }
        LastApply::Begun(_) | LastApply::Finished => 0,
    })
}

/// Writes down that `entry` is applied next. The stops that the same release had at the same entry stay in the note.
///
/// # Errors
/// The note is not on the disk. Then the entry must not be applied: if it killed the program, nobody would count it.
///
/// Caller: [`crate::guard::Guard::before`].
pub fn before_apply(
    notes: &mut impl MarkerStore,
    index: LogIndex,
    entry: EntryHash,
    release: &SmallText,
) -> Result<(), MarkerFault> {
    let stops = stops_at(notes, index, entry, release)?;
    notes.store(&Marker {
        index,
        entry,
        stops,
        release: release.clone(),
    })
}

/// Crosses the note out: the operator says that the entry is to be tried again, for example after three losses of power.
///
/// # Errors
/// The old note may still be there.
///
/// Caller: [`crate::guard::Guard::retry`].
pub fn forget(notes: &mut impl MarkerStore) -> Result<(), MarkerFault> {
    notes.clear()
}

#[cfg(test)]
#[path = "crashloop_test.rs"]
mod tests;
