//! A task that is moved to another project of the group.
//!
//! It gets a number there, and stays what it is: the uid, the comments, the history. The old number keeps a copy that says where the task is
//! now, so the old id and every link to it still lead there. Somebody who did not know of it yet and changes the old copy changes the task all
//! the same: [`carry`] keeps the two copies together.

use crate::{
    book::{Book, Edit},
    ground::Shelf,
    ids::{Dice, Far, Uid},
    numbers::Given,
    sheet::Merged,
    stamp::Stamp,
    task::{Fate, Reach, Task, TaskCell, TaskField},
};

/// How the moving of a task ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
    /// It is there now.
    To(Far),
    /// There is no such task, or the other project has not arrived yet.
    NotThere,
    /// The other project has no number in hand: the drive has to be reached first. Nothing was moved.
    NoNumber(Given),
}

/// Moves a task from one project to another one. `cells`: its column, its place and its sprint there.
pub fn relocate(
    (from, to): (&mut Book, &mut Book),
    uid: Uid,
    cells: Vec<TaskCell>,
    now: u64,
    shelf: &dyn Shelf,
    dice: &mut dyn Dice,
) -> Moved {
    let (Some(task), Some(old), true) = (from.task(uid).cloned(), whereabouts(from, uid), to.project().is_some()) else {
        return Moved::NotThere;
    };
    to.know(&task);
    // It comes back when it was in that project before, to the number that it had there.
    let copy = everywhere(&task);
    match to.receive(copy, shelf, dice) {
        Given::Number(_) => {}
        given @ (Given::NoneLeft | Given::NotSaved(_)) => {
            to.send_back(uid);
            return Moved::NoNumber(given);
        }
    }
    let Some(new) = whereabouts(to, uid) else { return Moved::NotThere };
    // The new one first: if everything ends in between, the task is in both projects, and `carry` finishes the move.
    for cell in cells.into_iter().chain([TaskCell::From(old), TaskCell::Fate(Fate::Here)]) {
        to.write(uid, cell, now);
    }
    if let Some(task) = to.task(uid).cloned() {
        from.know(&task);
    }
    from.write(uid, TaskCell::Fate(Fate::Moved(new.clone())), now);
    Moved::To(new)
}

/// Where a task is in this project.
fn whereabouts(book: &Book, uid: Uid) -> Option<Far> {
    book.address(uid).map(|address| Far { project: book.id(), address })
}

/// The part of a task that goes along to another project.
fn everywhere(task: &Task) -> Task {
    let mut copy = Task { uid: task.uid, born: task.born.clone(), sheet: Default::default() };
    for change in task.sheet.changes() {
        use crate::sheet::Cell;
        match change.set.field().reach() {
            Reach::Everywhere => copy.sheet.add(change.clone()),
            Reach::ThisProject => {}
        }
    }
    copy
}

/// What a copy says about where the task is, and since when.
fn fate(task: &Task) -> Option<(Stamp, Fate)> {
    task.sheet.newest(&TaskField::Fate).and_then(|change| match &change.set {
        TaskCell::Fate(fate) => Some((change.at, fate.clone())),
        _other_fields => None,
    })
}

/// Keeps the two copies of the tasks together that were moved between two projects: both have every change, and the last move counts, also
/// when two people moved a task to two places. Answers how many tasks were changed.
pub fn carry(a: &mut Book, b: &mut Book, now: u64) -> usize {
    let both: Vec<Uid> = a.tasks().map(|task| task.uid).filter(|uid| b.task(*uid).is_some()).collect();
    both.into_iter().filter(|uid| carry_one(a, b, *uid, now)).count()
}

fn carry_one(a: &mut Book, b: &mut Book, uid: Uid, now: u64) -> bool {
    let (Some(in_a), Some(in_b)) = (a.task(uid).cloned(), b.task(uid).cloned()) else { return false };
    let to_a = a.join_in(everywhere(&in_b));
    let to_b = b.join_in(everywhere(&in_a));
    let mut is_changed = to_a.got || to_b.got;
    a.know(&in_b);
    b.know(&in_a);
    // Where the newest word about it says that it is.
    let (fate_a, fate_b) = (fate(&in_a), fate(&in_b));
    let is_a_newer = fate_a.as_ref().map(|(at, _)| *at) > fate_b.as_ref().map(|(at, _)| *at);
    let (newest, own) = if is_a_newer { (fate_a, whereabouts(a, uid)) } else { (fate_b, whereabouts(b, uid)) };
    let place = match newest {
        Some((_, Fate::Moved(far))) => Some(far),
        Some((_, Fate::Here | Fate::Deleted)) | None => own,
    };
    let Some(place) = place else { return is_changed };
    for book in [a, b] {
        let says = book.task(uid).and_then(fate).map(|(_, fate)| fate);
        let is_here = place.project == book.id();
        match says {
            Some(Fate::Moved(far)) if !is_here && far == place => {}
            Some(Fate::Here | Fate::Deleted) | None if is_here => {}
            Some(Fate::Moved(_)) if is_here => {
                is_changed |= matches!(book.set(uid, TaskCell::Fate(Fate::Here), now), Edit::Done);
            }
            Some(Fate::Moved(_) | Fate::Here | Fate::Deleted) | None => {
                is_changed |= matches!(book.set(uid, TaskCell::Fate(Fate::Moved(place.clone())), now), Edit::Done);
            }
        }
    }
    is_changed
}

/// Nothing is lost when nobody looks at this: it is only what a merge says of itself.
impl Merged {
    /// Whether the two copies were the same.
    #[must_use]
    pub fn is_same(self) -> bool {
        !self.got && !self.lacks
    }
}

#[cfg(test)]
#[path = "moving_test.rs"]
mod tests;
