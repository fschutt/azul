//! The seam to the systems: a look at a place, and taking something away there.
//!
//! The app implements it over ssh, azproxy and azci. [`super::fake`] implements it in memory with
//! sign-ins that really check, for the tests. Every call blocks and runs on a worker.

use crate::{
    access::model::{Account, Aside, Place, Ref, Seen},
    admin_model::Who,
    words::Words,
};

/// Why a place gave no answer, or did not do it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Off {
    /// The reason, for the list of what is open.
    pub why: Words,
    /// Trying again by itself may help (a server that is off). A refusal waits for a person.
    pub again: bool,
}

impl Off {
    /// The place cannot be reached now.
    #[must_use]
    pub fn unreachable(why: Words) -> Off {
        Off { why, again: true }
    }

    /// The place said no.
    #[must_use]
    pub fn refused(why: Words) -> Off {
        Off { why, again: false }
    }
}

/// What is to be taken away at one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    pub place: Place,
    /// The person: a system finds what is theirs by the mail address, when they have one.
    pub person: Who,
    /// The things that are known to be theirs.
    pub items: Vec<Ref>,
    /// Also everything the place itself says is theirs when the work runs.
    pub whole: bool,
}

/// Things that could not be taken away, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stuck {
    /// Empty when the place did not say which things there are.
    pub items: Vec<Ref>,
    pub off: Off,
}

/// What came of it, as a second look at the place says.
///
/// Every thing is taken away by itself. When a server does not take the change of who may give it orders, the SSH keys of the person go all the same, and
/// the keys for orders are in `stuck` with the reason.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Taken {
    /// What is gone.
    pub gone: Vec<Ref>,
    /// What is still there.
    pub left: Vec<Ref>,
    /// What could not be taken away, or not be looked at again. The step stays open while something is here.
    pub stuck: Vec<Stuck>,
    /// The machines that did not take it, by name: access is still open there.
    pub missed: Vec<String>,
    /// Why access may still be open although nothing of `left` is there: the step stays open with it.
    pub open: Option<Words>,
    /// What the person left behind that lets nobody in, for example versions of a page: a person is asked whether it stays.
    pub left_behind: Option<Words>,
    /// The accounts on a server where a removed key was back in the file when it was read again. The step then stays open.
    pub back: Vec<Account>,
    /// What was stopped with the accounts that ended.
    pub kept: Vec<Aside>,
    /// How to tell the locked mailboxes from ones that came back from an old copy: address and mark.
    pub marks: Vec<(String, String)>,
}

impl Taken {
    /// These could not be taken away, because of `off`. The work goes on with the next ones.
    pub fn stuck_with(&mut self, items: impl IntoIterator<Item = Ref>, off: Off) {
        match self.stuck.iter_mut().find(|stuck| stuck.off == off) {
            Some(stuck) => stuck.items.extend(items),
            None => self.stuck.push(Stuck { items: items.into_iter().collect(), off }),
        }
    }

    /// Everything that is not gone, for the names on the page.
    pub fn not_gone(&self) -> impl Iterator<Item = &Ref> {
        self.left.iter().chain(self.stuck.iter().flat_map(|stuck| &stuck.items))
    }
}

/// The systems of a workspace.
pub trait AccessSystems: Send + Sync {
    /// What is at `place` now. Changes nothing.
    ///
    /// # Errors
    ///
    /// The place cannot be reached, or cannot say.
    fn look(&self, place: &Place) -> Result<Seen, Off>;

    /// Takes away what [`Take`] says, ends the sessions that came of it, and looks again. Doing it
    /// twice is the same as doing it once: what is gone already counts as gone.
    ///
    /// # Errors
    ///
    /// The place cannot be reached or refused. Part of it may have happened: the step stays open.
    fn take(&self, take: &Take) -> Result<Taken, Off>;

    /// Lets a sign-in at `place` last at most `hours`. Returns the machines that did not take it.
    ///
    /// # Errors
    ///
    /// As [`AccessSystems::take`].
    fn limit_hours(&self, place: &Place, hours: u64) -> Result<Vec<String>, Off>;

    /// Starts the programs again that a server stopped when it ended the account. Returns the names of those that did not start.
    ///
    /// # Errors
    ///
    /// As [`AccessSystems::take`].
    fn start_again(&self, server: &str, account: &str) -> Result<Vec<String>, Off>;
}
