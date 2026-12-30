//! Changes that go back by themselves when nobody confirms them.
//!
//! A new rule for signing in can shut out the person who made it. So the old settings are written down before anything is changed, together with a
//! time. The app then connects once more under the new rules and says yes ([`crate::frame::Order::Keep`]). Without that yes a timer starts the program
//! after some minutes, and it puts the old settings back. The same happens when the machine was started again in between, or when the program stopped in
//! the middle of the change.
//!
//! ```text
//! with_undo(files) -> the old files are in /var/lib/NAME/undo, and the timer runs
//! put(..), put(..) -> only files that were named, so nothing is changed that cannot go back
//! made()           -> the time for the yes begins; without this call the old files come back at once
//! ```

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::{Read, Why};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    home::Home,
    kernel::Moment,
    machine::{Boot, Machine, NoTimer},
    place::{Content, Place},
};
use crate::{frame, Digest, HexBytes, Number, Refusal, StatePart};

/// The largest file that can go back.
const FILE_MOST: u64 = 1 << 20;

/// The file `undo`. When it is not there, nothing waits.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Undone<A> {
    Waits(Plan<A>),
    CameBack { of: Number },
}

/// How the machine becomes what it was.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan<A> {
    pub of: Number,
    /// The key that gave the order ([`crate::PublicKey::print`]). The yes has to come from it too: that somebody else gets in says nothing about this
    /// person.
    pub by: Digest,
    pub boot: Boot,
    pub until: Moment,
    pub phase: Phase,
    pub files: Vec<Old>,
    /// What has to happen after the old files are back, for example that sshd reads them.
    pub again: Vec<A>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Phase {
    /// The change is being made. When no order is carried out and it is still this, the program stopped in the middle.
    Open,
    /// The new settings work since `at`, and the yes is missing.
    Made { at: Moment },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Old {
    pub path: PathBuf,
    pub was: Was,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Was {
    NotThere,
    File { mode: u32, bytes: HexBytes },
}

/// Why a change that can go back was not begun. Nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoUndo {
    /// One of the files cannot be read as it is now.
    File(Why),
    /// The old settings could not be written down.
    NotRecorded,
    Timer(NoTimer),
    /// The machine does not say how long it runs, so the time for the yes cannot be measured.
    NoClock,
}

/// Why a file was not changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotChanged {
    /// It was not named when the change began, so it could not go back.
    NotNamed,
    Not(Why),
}

/// Whether old settings go back now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Due {
    Now,
    Later,
}

/// A clock that cannot be read counts as "now": the old settings let the person in, and the new ones may not.
pub(crate) fn due(phase: Phase, boot: &Boot, until: Moment, machine: &dyn Machine) -> Due {
    match phase {
        Phase::Open => Due::Now,
        Phase::Made { .. } => match (machine.boot(), machine.now()) {
            (Read::Known(found), Read::Known(now)) if found == *boot && now < until => Due::Later,
            (Read::Known(_) | Read::NotThere | Read::NotKnown(_), Read::Known(_) | Read::NotThere | Read::NotKnown(_)) => Due::Now,
        },
    }
}

/// Something that the program does after old files came back.
pub trait Again {
    type Again: Serialize + DeserializeOwned;

    /// Does it, and looks whether it worked.
    ///
    /// # Errors
    ///
    /// [`NotAgain`]. It is tried once more after a minute.
    fn again(&mut self, what: &Self::Again, place: &Place) -> Result<(), NotAgain>;
}

/// It did not work, for example because the service did not take its old settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAgain;

/// What waits on this machine, after everything whose time is over went back.
///
/// # Errors
///
/// The record of the old settings cannot be read.
pub(crate) fn settle<W: Again>(work: &mut W, home: &Home, machine: &dyn Machine) -> Result<frame::Undo, Refusal> {
    match home.load_undo::<Undone<W::Again>>()? {
        Read::NotThere => Ok(frame::Undo::Quiet),
        Read::NotKnown(_) => Err(Refusal::State(StatePart::Undo)),
        Read::Known(Undone::CameBack { of }) => Ok(frame::Undo::CameBack { of }),
        Read::Known(Undone::Waits(plan)) => match due(plan.phase, &plan.boot, plan.until, machine) {
            Due::Later => Ok(frame::Undo::Waits { of: plan.of }),
            Due::Now => Ok(match put_back(work, home, &plan) {
                Ok(()) => frame::Undo::CameBack { of: plan.of },
                Err(NotBack) => frame::Undo::Fails { of: plan.of },
            }),
        },
    }
}

/// Some of the old settings are not back. The plan stays, and the timer goes on trying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotBack;

/// Puts the old settings back. All steps are tried, also after one that failed.
pub(crate) fn put_back<W: Again>(work: &mut W, home: &Home, plan: &Plan<W::Again>) -> Result<(), NotBack> {
    let mut all = Ok(());
    for old in &plan.files {
        let step = match &old.was {
            Was::NotThere => home.place().remove(&old.path),
            Was::File { mode, bytes } => home.place().put(&old.path, &Content { bytes: Zeroizing::new(bytes.0.clone()), mode: *mode }),
        };
        all = all.and(step.map_err(|_| NotBack));
    }
    for what in &plan.again {
        // `and` takes a value: the step is done also when one before it failed
        all = all.and(work.again(what, home.place()).map_err(|NotAgain| NotBack));
    }
    all?;
    home.save_undo(&Undone::<W::Again>::CameBack { of: plan.of }).map_err(|_| NotBack)
}

/// A change that goes back by itself. It writes only the files that were named at its beginning.
pub struct Undoable<'a, A> {
    home: &'a Home,
    machine: &'a dyn Machine,
    limit: Duration,
    plan: Plan<A>,
}

impl<'a, A: Serialize> Undoable<'a, A> {
    /// Writes down what `files` hold now, and starts the timer.
    pub(crate) fn begin(home: &'a Home, machine: &'a dyn Machine, (of, by): (Number, Digest), files: &[&Path], again: Vec<A>, limit: Duration) -> Result<Undoable<'a, A>, NoUndo> {
        let mut old = Vec::new();
        for path in files {
            let was = match home.place().read(path, FILE_MOST) {
                Read::Known(content) => Was::File { mode: content.mode, bytes: HexBytes(content.bytes.to_vec()) },
                Read::NotThere => Was::NotThere,
                Read::NotKnown(why) => return Err(NoUndo::File(why)),
            };
            old.push(Old { path: path.to_path_buf(), was });
        }
        let Read::Known(boot) = machine.boot() else { return Err(NoUndo::NoClock) };
        let until = after(machine, limit).ok_or(NoUndo::NoClock)?;
        let change = Undoable { home, machine, limit, plan: Plan { of, by, boot, until, phase: Phase::Open, files: old, again } };
        change.save().map_err(|_| NoUndo::NotRecorded)?;
        match machine.wake(home.name()) {
            Ok(()) => Ok(change),
            Err(why) => {
                // drop: nothing was changed. A plan that stays is found by the next order, which writes the same files once more
                let _ = home.forget_undo();
                Err(NoUndo::Timer(why))
            }
        }
    }

    fn save(&self) -> Result<(), Refusal> {
        // `Undone` owns its plan, and this one is still needed
        #[derive(Serialize)]
        #[serde(rename_all = "kebab-case")]
        enum Saved<'b, A> {
            Waits(&'b Plan<A>),
        }
        self.home.save_undo(&Saved::Waits(&self.plan))
    }

    fn named(&self, path: &Path) -> Result<(), NotChanged> {
        if self.plan.files.iter().any(|old| old.path == path) { Ok(()) } else { Err(NotChanged::NotNamed) }
    }

    /// Writes one of the files that were named.
    ///
    /// # Errors
    ///
    /// [`NotChanged`]. The file is as it was.
    pub fn put(&mut self, path: &Path, content: &Content) -> Result<(), NotChanged> {
        self.named(path)?;
        self.home.place().put(path, content).map_err(NotChanged::Not)
    }

    /// Takes one of the files that were named away.
    ///
    /// # Errors
    ///
    /// [`NotChanged`].
    pub fn remove(&mut self, path: &Path) -> Result<(), NotChanged> {
        self.named(path)?;
        self.home.place().remove(path).map_err(NotChanged::Not)
    }

    /// The new settings work. From now on the time for the yes runs, and a connection that begins after this moment can give it.
    ///
    /// # Errors
    ///
    /// It could not be written down. The caller ends the order as stopped, and the old settings come back.
    pub fn made(mut self) -> Result<(), NoUndo> {
        let Read::Known(at) = self.machine.now() else { return Err(NoUndo::NoClock) };
        self.plan.phase = Phase::Made { at };
        self.plan.until = after(self.machine, self.limit).ok_or(NoUndo::NoClock)?;
        self.save().map_err(|_| NoUndo::NotRecorded)
    }
}

fn after(machine: &dyn Machine, limit: Duration) -> Option<Moment> {
    match machine.now() {
        Read::Known(now) => u64::try_from(limit.as_millis()).ok().and_then(|limit| now.0.checked_add(limit)).map(Moment),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

#[cfg(test)]
#[path = "undo_test.rs"]
mod undo_test;
