//! A task that is moved to another project of the group.
//!
//! It gets a number there, and stays what it is: the uid, the comments, the history. The old number keeps a copy that says where the task is
//! now, so the old id and every link to it still lead there. Somebody who did not know of it yet and changes the old copy changes the task all
//! the same: [`carry`] keeps the two copies together.

use crate::{
    book::{Book, Edit},
    ground::{Shelf, ShelfTrouble},
    ids::{Dice, Far, Uid},
    numbers::Given,
    sheet::{Cell, Sheet},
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
    /// The disk did not take it. The task is in both projects until [`carry`] has finished the move.
    Unsaved(ShelfTrouble),
}

/// Moves a task from one project to another one. `cells`: its column, its place and its sprint there. Both projects are saved.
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
    match to.receive(everywhere(&task), shelf, dice) {
        Given::Number(_) => {}
        given @ (Given::NoneLeft | Given::NotSaved(_)) => return Moved::NoNumber(given),
    }
    let Some(new) = whereabouts(to, uid) else { return Moved::NotThere };
    // What the old project says about where the task is comes before the move.
    to.know(&task);
    for cell in cells.into_iter().chain([TaskCell::From(old), TaskCell::Fate(Fate::Here)]) {
        to.put(uid, cell, now);
    }
    // The new one is on the disk before the old one says that the task has gone.
    if let Err(why) = to.save(shelf) {
        return Moved::Unsaved(why);
    }
    if let Some(task) = to.task(uid) {
        from.know(task);
    }
    from.put(uid, TaskCell::Fate(Fate::Moved(new.clone())), now);
    match from.save(shelf) {
        Ok(()) => Moved::To(new),
        Err(why) => Moved::Unsaved(why),
    }
}

/// Where a task is in this project.
fn whereabouts(book: &Book, uid: Uid) -> Option<Far> {
    book.address(uid).map(|address| Far { project: book.id(), address })
}

/// The part of a task that goes along to another project.
fn everywhere(task: &Task) -> Task {
    let mut sheet = Sheet::default();
    for change in task.sheet.changes() {
        match change.set.field().reach() {
            Reach::Everywhere => sheet.add(change.clone()),
            Reach::ThisProject => {}
        }
    }
    Task { uid: task.uid, born: task.born.clone(), sheet }
}

/// What a copy says about where the task is, and since when.
fn fate(task: &Task) -> Option<(Stamp, Fate)> {
    let change = task.sheet.newest(&TaskField::Fate)?;
    if let TaskCell::Fate(fate) = &change.set { Some((change.at, fate.clone())) } else { None }
}

/// Keeps the two copies of the tasks together that were moved between two projects: both have every change, and the last move counts, also
/// when two people moved a task to two places. Answers how many tasks were changed.
pub fn carry(a: &mut Book, b: &mut Book, now: u64) -> usize {
    let both: Vec<Uid> = a.tasks().map(|task| task.uid).filter(|uid| b.task(*uid).is_some()).collect();
    both.into_iter().filter(|uid| carry_one(a, b, *uid, now)).count()
}

fn carry_one(a: &mut Book, b: &mut Book, uid: Uid, now: u64) -> bool {
    let (Some(in_a), Some(in_b)) = (a.task(uid).cloned(), b.task(uid).cloned()) else { return false };
    let to_a = a.join_copy(everywhere(&in_b));
    let to_b = b.join_copy(everywhere(&in_a));
    let mut is_changed = to_a.got || to_b.got;
    a.know(&in_b);
    b.know(&in_a);
    // The newest word about it says where it is.
    let (fate_a, fate_b) = (fate(&in_a), fate(&in_b));
    let is_a_newer = fate_a.as_ref().map(|(at, _)| *at) > fate_b.as_ref().map(|(at, _)| *at);
    let (newest, own) = if is_a_newer { (fate_a, whereabouts(a, uid)) } else { (fate_b, whereabouts(b, uid)) };
    let place = match newest.map(|(_, fate)| fate) {
        Some(Fate::Moved(far)) => Some(far),
        Some(Fate::Here | Fate::Deleted) | None => own,
    };
    let Some(place) = place else { return is_changed };
    for book in [a, b] {
        let is_here = place.project == book.id();
        let set = match book.task(uid).and_then(fate).map(|(_, fate)| fate) {
            Some(Fate::Moved(far)) if !is_here && far == place => None,
            Some(Fate::Here | Fate::Deleted) | None if is_here => None,
            Some(Fate::Moved(_)) if is_here => Some(Fate::Here),
            Some(Fate::Moved(_) | Fate::Here | Fate::Deleted) | None => Some(Fate::Moved(place.clone())),
        };
        if let Some(fate) = set {
            is_changed |= book.set(uid, TaskCell::Fate(fate), now) == Edit::Done;
        }
    }
    is_changed
}

#[cfg(test)]
#[path = "moving_test.rs"]
mod tests;
