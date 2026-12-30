//! What a device does on its own disk with a file that an entry changed.
//!
//! Another device has changed the files of a space, and its entry has a row for each of them ([`Row`]). Here somebody may have worked on the
//! same file meanwhile. Nothing of that is lost: what the row knows gives way, and what it does not know stays.
//!
//! | the row | the disk has the version before | it has the new version already | it has something else |
//! |---|---|---|---|
//! | [`Row::New`] | - | nothing to do | both stay: the file from here gets a second name with the name of this computer, and goes up as a new one |
//! | [`Row::Changed`] | the new one takes its place, the old one goes into the trash folder | nothing to do | both stay |
//! | [`Row::Gone`] | it goes into the trash folder, and is never deleted at once | - | it stays and goes up again as a new file |
//! | [`Row::Moved`] | it gets the new name | nothing to do | both stay |
//!
//! Example: Carl deletes `plan.txt`, and Anna has written two more pages into it on the train. Her computer keeps the file, sends it again
//! and says "deleted by Carl, changed here, kept".
//!
//! The rows of an entry are used only after [`azlin_space_log`] has found that they name the whole difference to the entry before, and after
//! [`crate::question()`] has found that nobody has to be asked.

use azlin_space_log::{PathHash, Row, VersionId};

/// One of the two places that a row speaks of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    /// The path of the row.
    Here,
    /// The path that the file had before. Only a [`Row::Moved`] has one.
    Before(PathHash),
}

/// What lies at a place, compared with one version of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compared {
    /// The file has the content of this version. A file that is kept in the storage only, and stands in the folder as a name, counts as the
    /// version that it stands for.
    Same,
    /// A file with another content, or a folder.
    Other,
    /// There is no file, and the folder around it was read whole.
    NotThere,
    /// It could not be read: the disk is unplugged, or the system refuses the folder. It is never taken for an empty one.
    NotKnown,
}

/// What becomes of the path of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Todo {
    /// The disk is right as it is.
    Nothing,
    /// This version comes to the path.
    Take {
        now: VersionId,
        /// What happens to the file that lies there.
        first: First,
    },
    /// The file goes into the trash folder.
    Trash,
    /// The file stays and goes up again as a new one. The person is told who deleted it.
    KeepAndSend,
    /// Nobody can say now what lies there. The row is asked again later, and until then nothing of this file is sent either: the program
    /// would take it for a deleted one.
    Wait,
}

/// What happens to the file that lies where a version is to come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// There is none.
    Free,
    /// It is the version before, and goes into the trash folder.
    ToTrash,
    /// It is a work of its own. It gets a second name with the name of this computer, and goes up as a new file.
    SecondName,
}

/// What a row does on this disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    /// At the path of the row.
    pub here: Todo,
    /// At the path before, for a file with a new name. When `here` takes the version whose file goes into the trash there, the program may
    /// give that file the new name and needs not to fetch it.
    pub before: Option<Todo>,
}

/// Reads the table above for one row. `compare` looks at the disk and says how the file at a place stands to a version.
///
/// Between this answer and the change on the disk somebody can save the file. So the program looks at it once more when it moves it, and
/// begins again when it is another one.
pub fn on_this_disk(row: &Row, mut compare: impl FnMut(Where, &VersionId) -> Compared) -> Done {
    let alone = |here| Done { here, before: None };
    match row {
        Row::New { now } => alone(arrives(*now, None, |version| compare(Where::Here, version))),
        Row::Changed { was, now } => alone(arrives(*now, Some(*was), |version| {
            compare(Where::Here, version)
        })),
        Row::Gone { was } => alone(leaves(compare(Where::Here, was))),
        Row::Moved { from, version } => {
            let before = leaves(compare(Where::Before(*from), version));
            let here = arrives(*version, None, |version| compare(Where::Here, version));
            // Half a move would show the file twice, or not at all.
            if before == Todo::Wait || here == Todo::Wait {
                return Done {
                    here: Todo::Wait,
                    before: Some(Todo::Wait),
                };
            }
            Done {
                here,
                before: Some(before),
            }
        }
    }
}

fn arrives(
    now: VersionId,
    was: Option<VersionId>,
    mut compare: impl FnMut(&VersionId) -> Compared,
) -> Todo {
    let take = |first| Todo::Take { now, first };
    match compare(&now) {
        Compared::Same => Todo::Nothing,
        Compared::NotThere => take(First::Free),
        Compared::NotKnown => Todo::Wait,
        Compared::Other => match was.as_ref().map(compare) {
            Some(Compared::Same) => take(First::ToTrash),
            Some(Compared::Other) | None => take(First::SecondName),
            // It lay there a moment ago.
            Some(Compared::NotThere | Compared::NotKnown) => Todo::Wait,
        },
    }
}

fn leaves(it: Compared) -> Todo {
    match it {
        Compared::Same => Todo::Trash,
        Compared::Other => Todo::KeepAndSend,
        Compared::NotThere => Todo::Nothing,
        Compared::NotKnown => Todo::Wait,
    }
}

#[cfg(test)]
#[path = "rows_test.rs"]
mod tests;
