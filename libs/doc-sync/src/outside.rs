//! A file of the document that was changed by something else: another program, a sync tool, an older app.

use crate::{
    edit::Refused,
    gate::Rights,
    id::Person,
    model::Node,
    op::Owner,
    replica::{Conflict, Kept, Replica},
    state::Role,
    wire::Bad,
};

/// The members of a document without a log: it has no lines to ask about.
pub(crate) struct Nobody;

impl Rights for Nobody {
    fn latest(&self) -> u64 {
        0
    }

    fn role(&self, _: Person, _: u64) -> Option<Role> {
        None
    }

    fn released_level(&self) -> u16 {
        0
    }
}

/// Two versions of a document as one.
#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    pub node: Node,
    /// The fields both changed. `node` shows one value, the other is here.
    pub conflicts: Vec<Conflict>,
    /// Texts whose place one of the two removed.
    pub kept: Vec<Kept>,
}

/// Merges two versions of a document that has no log, against the one both were made from: what
/// a save does when the file is not the one that was read any more. `mine` shows where both changed a
/// field. The same three versions give the same document on every device.
///
/// # Errors
///
/// A value is longer than [`crate::VALUE_MAX`].
pub fn merge3(base: &Node, mine: &Node, theirs: &Node) -> Result<Merged, Refused> {
    let [root, a, b] = [0u8, 1, 2].map(|n| Person([n; 16]));
    let mut start = Replica::new(root, 1);
    start.edit(1, false, |e| e.become_node(Owner::Root, base))?;
    let start = start.settle_alone().map_err(|_| Refused::Stopped)?;
    let mut one = Replica::open(a, 1, Some(&start), None, &Nobody).map_err(|_| Refused::Stopped)?;
    let mut two = Replica::open(b, 1, Some(&start), None, &Nobody).map_err(|_| Refused::Stopped)?;
    // The later stamp shows; a large document takes a few stamps of its own.
    one.edit(1 << 41, false, |e| e.become_node(Owner::Root, mine))?;
    two.edit(1 << 40, false, |e| e.become_node(Owner::Root, theirs))?;
    for change in two.steps_from(0) {
        one.hear(change, Role::Edit);
    }
    Ok(Merged { node: one.read(), conflicts: one.conflicts(), kept: one.kept() })
}

impl Replica {
    /// The document as it is in the log now, to keep beside a file that is written from it. Take it when
    /// [`Replica::is_saved`]: a file with steps that are not in the log has no snapshot.
    #[must_use]
    pub fn snapshot(&self) -> Option<Vec<u8>> {
        self.is_saved().then(|| self.settled().encode())
    }

    /// Takes in a file that is not the one that was written from the snapshot `base`: what is different in
    /// it is done here as this person's steps, beside everything others did since. Without `base` nobody
    /// knows what the file's author removed and what they never had, so nothing is removed.
    ///
    /// # Errors
    ///
    /// The person may not write, a value is too long, or `base` is no snapshot.
    pub fn merge_outside(&mut self, now: u64, base: Option<&[u8]>, file: &Node) -> Result<(), Refused> {
        let Some(base) = base else {
            return self.edit(now, false, |e| e.add_from(Owner::Root, file));
        };
        self.merge_from(now, base, file).map_err(|_| Refused::Stopped)?
    }

    fn merge_from(&mut self, now: u64, base: &[u8], file: &Node) -> Result<Result<(), Refused>, Bad> {
        // Somebody who had the document as it was, and made the file's version of it.
        let mut other = Replica::open(self.me().person, 0, Some(base), None, &Nobody)?;
        let before = other.settled().clone();
        if let Err(why) = other.edit(now, false, |e| e.become_node(Owner::Root, file)) {
            return Ok(Err(why));
        }
        if other.is_saved() {
            return Ok(Ok(()));
        }
        let (after, who) = (other.state().clone(), other.me());
        Ok(self.edit(now, false, |e| crate::carry::carry(e, &before, &after, who)))
    }
}

#[cfg(test)]
#[path = "outside_test.rs"]
mod outside_test;
