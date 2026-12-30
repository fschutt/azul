//! What a line of the log does, the same for everybody who reads it.
//!
//! The log gives an order, says who signed a line, and which rights the signer knew. A line counts by the
//! role its signer had there. Rights only go forward: once a line was signed with newer rights, a line
//! signed with older ones is refused, so a removed person cannot write as if it had not happened.

use azul_crypto::hash::Digest;

use crate::{
    id::{Actor, Person},
    op::{Change, Line, Op, LEVEL},
    state::{Role, State, Why, REACH_MAX},
};

/// A line of the document's log, as the log hands it out: in order, its signature checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its number, from 1 on without gaps.
    pub number: u64,
    /// Who signed it.
    pub by: Person,
    /// The number of the last entry of the signed list of members its signer knew; signed with the line.
    ///
    /// **The log refuses** a line that names an entry the list does not have (when the line is added, and when
    /// it is read), and one of somebody who may not even comment. This crate cannot: a list that is behind
    /// looks the same from here, so it waits for the entry ([`Stop::Members`]), and a made-up number would
    /// make everybody wait for good.
    pub rights: u64,
    pub body: Vec<u8>,
}

/// So many lines before a snapshot stay as they are: whoever wrote without a network and had read one of them still merges by ids, and may take own steps
/// back. An editor with a changed program cannot take that from the others, because a line that lets go of younger ones is of a wrong form for everybody.
/// (A line does not say when it was written, so the rule cannot be one of days.) The number is part of the log's rules: two programs with two numbers
/// would read one log differently.
pub const HISTORY: u64 = 400;

/// The signed list of who may do what.
pub trait Rights {
    /// The number of its last entry.
    fn latest(&self) -> u64;
    /// What `who` might do after the entry `at`. `None`: the list does not reach there yet.
    fn role(&self, who: Person, at: u64) -> Option<Role>;
    /// The highest level of a document that the signed list of releases names, as far as this device has the list; 0 without one. A manager may raise a
    /// document to a level that this program does not know, and only this list says that there is a program for it.
    fn released_level(&self) -> u16;
    /// [`HISTORY`]. Only the tests of this crate say less: their logs have a few lines, and they are about what happens when text goes.
    #[cfg(test)]
    fn history(&self) -> u64 {
        HISTORY
    }
}

/// The rights as they were when the device's own copy was read: a level that was not released then stops nobody now, either. The session looks at the list
/// of today with its first tick, and reads the log again when there is something to judge.
pub(crate) struct AsRead<'a>(pub &'a dyn Rights);

impl Rights for AsRead<'_> {
    fn latest(&self) -> u64 {
        self.0.latest()
    }

    fn role(&self, who: Person, at: u64) -> Option<Role> {
        self.0.role(who, at)
    }

    fn released_level(&self) -> u16 {
        0
    }

    #[cfg(test)]
    fn history(&self) -> u64 {
        self.0.history()
    }
}

#[cfg(not(test))]
fn history(_: &dyn Rights) -> u64 {
    HISTORY
}
#[cfg(test)]
fn history(rights: &dyn Rights) -> u64 {
    rights.history()
}

/// The youngest line that a snapshot after the line `covers` lets go of; 0: of none.
pub(crate) fn youngest_floor(covers: u64, rights: &dyn Rights) -> u64 {
    covers.saturating_sub(history(rights))
}

/// Why the log is not read on. Nothing is dropped: the same line is tried again later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The document needs an app that knows this level of the format.
    Newer(u16),
    /// The list of members does not reach to what the line was signed with.
    Members(u64),
    /// This is not the next line.
    Order,
}

/// What a line did.
#[derive(Debug, Default)]
pub(crate) struct Folded {
    pub taken: Vec<Change>,
    pub refused: Vec<(Actor, u64, Why)>,
    /// The whole line was refused.
    pub why: Option<Why>,
    /// The horizon moved.
    pub cut: bool,
    /// A snapshot of the state just before this line is not what the line says.
    pub differs: Option<Digest>,
}

impl State {
    /// Applies the next line.
    pub(crate) fn fold(&mut self, entry: &Entry, rights: &dyn Rights) -> Result<Folded, Stop> {
        if entry.number != self.line + 1 {
            return Err(Stop::Order);
        }
        let mut out = Folded::default();
        let role = if entry.rights < self.high {
            Err(Why::StaleRights)
        } else {
            Ok(rights.role(entry.by, entry.rights).ok_or(Stop::Members(entry.rights))?)
        };
        let line = Line::decode(&entry.body);
        // Levels go up one by one. A jump further is a line of a wrong form for everybody, for programs that know more levels, too: otherwise one line with
        // the level 65,535 would stop the document for good, because no version of the program would ever know it.
        // The next level stops this program only when the signed list of releases names it. Else a manager could stop a document today with a level that comes
        // in a year. Everybody writes on, and the state remembers that it did not judge this line (`State::unjudged`).
        if let (Ok(Role::Manage), Ok(Line::Raise { level })) = (role, &line) {
            if *level > LEVEL && level.checked_sub(1) == Some(self.level) && *level <= rights.released_level() {
                return Err(Stop::Newer(*level));
            }
        }
        if let Ok(role) = role {
            if role >= Role::Comment {
                self.high = entry.rights;
            }
        }
        // Whoever opens the document for the first time believes a line that names a snapshot, when somebody who edits signed it (`Session::snapshot_after`).
        // So the snapshot is compared whatever else is wrong with the line. Example: the line is signed with the list of members from before. It is refused
        // here, and somebody who comes new would open the snapshot all the same.
        if let Ok(Line::Mark { covers, digest, .. }) = &line {
            let is_believed = rights.role(entry.by, entry.rights).is_some_and(|role| role >= Role::Edit);
            // (Not when a raise was passed over: whoever knows the level has another state, and is right.)
            if is_believed && self.unjudged.is_none() && *covers == self.line && self.digest() != *digest {
                out.differs = Some(digest.clone());
            }
        }
        match (role, line) {
            (Err(why), Ok(Line::Changes(changes))) => {
                out.refused = changes.iter().map(|c| (c.actor, c.start, why)).collect();
                out.why = Some(why);
            }
            (Err(why), _) => out.why = Some(why),
            (_, Err(_)) => out.why = Some(Why::Form),
            (Ok(role), Ok(Line::Changes(changes))) => {
                let mut reach = 0u64;
                for change in changes {
                    // Work that has no bound but the line's: taking the same steps back a thousand times.
                    let (more, times) = (change.reach(), change.ops.iter().filter(|o| matches!(o, Op::Toggle { .. })).count());
                    if (reach > 0 || times > 1) && reach.saturating_add(more) > REACH_MAX {
                        out.refused.push((change.actor, change.start, Why::Form));
                        continue;
                    }
                    reach += more;
                    match self.check(&change, entry.by, role) {
                        Ok(()) => {
                            self.apply(&change, entry.number);
                            out.taken.push(change);
                        }
                        Err(why) => out.refused.push((change.actor, change.start, why)),
                    }
                }
            }
            (Ok(role), Ok(Line::Mark { covers, floor, .. })) => {
                if role < Role::Edit {
                    out.why = Some(Why::NotAllowed);
                } else if covers > self.line || floor > youngest_floor(covers, rights) {
                    out.why = Some(Why::Form);
                } else {
                    let before = self.horizon;
                    self.cut(floor);
                    out.cut = self.horizon != before;
                }
            }
            // Whoever opens the document from a snapshot, or did, looks for this line.
            (Ok(role), Ok(Line::Reject { .. })) => {
                if role < Role::Edit {
                    out.why = Some(Why::NotAllowed);
                }
            }
            (Ok(role), Ok(Line::Raise { level })) => {
                if role < Role::Manage {
                    out.why = Some(Why::NotAllowed);
                } else if level.checked_sub(1) == Some(self.level) {
                    if level <= LEVEL {
                        self.level = level;
                    } else {
                        self.unjudged = Some(level);
                    }
                } else {
                    out.why = Some(Why::Form);
                }
            }
        }
        self.line = entry.number;
        Ok(out)
    }
}
