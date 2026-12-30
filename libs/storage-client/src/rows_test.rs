use azlin_seams::hash48;
use azlin_space_log::{PathHash, Row, VersionId};

use super::{on_this_disk, Compared, Done, First, Todo, Where};

const EACH: [Compared; 4] = [
    Compared::Same,
    Compared::Other,
    Compared::NotThere,
    Compared::NotKnown,
];

fn version(number: u8) -> VersionId {
    VersionId::of(&[number])
}

/// The path that a file had before it was moved.
fn before() -> PathHash {
    PathHash::from_hash(hash48("azlin-test-path-v1", &[b"old/plan.txt"]))
}

/// What a row does when these versions lie at its path and at the path before. `None`: nothing lies there.
fn with_files(row: Row, here: Option<VersionId>, there: Option<VersionId>) -> Done {
    on_this_disk(&row, |place, version| {
        let file = match place {
            Where::Here => here,
            Where::Before(path) => {
                assert_eq!(path, before());
                there
            }
        };
        match file {
            None => Compared::NotThere,
            Some(file) if file == *version => Compared::Same,
            Some(_) => Compared::Other,
        }
    })
}

#[test]
fn the_table() {
    let (was, now, own) = (version(1), version(2), version(3));
    let take = |now, first| Todo::Take { now, first };
    let changed = Row::Changed { was, now };
    let rows = [
        (Row::New { now }, None, take(now, First::Free)),
        (Row::New { now }, Some(now), Todo::Nothing),
        (Row::New { now }, Some(own), take(now, First::SecondName)),
        (changed, Some(was), take(now, First::ToTrash)),
        (changed, Some(now), Todo::Nothing),
        (changed, Some(own), take(now, First::SecondName)),
        // It was deleted here, and somebody else went on with it.
        (changed, None, take(now, First::Free)),
        (Row::Gone { was }, Some(was), Todo::Trash),
        (Row::Gone { was }, Some(own), Todo::KeepAndSend),
        (Row::Gone { was }, None, Todo::Nothing),
    ];
    for (row, file, here) in rows {
        let done = with_files(row, file, None);
        assert_eq!(done, Done { here, before: None }, "{row:?} on {file:?}");
    }
}

#[test]
fn a_file_with_a_new_name() {
    let (it, own) = (version(1), version(3));
    let row = Row::Moved {
        from: before(),
        version: it,
    };
    let take = |first| Todo::Take { now: it, first };
    let rows = [
        // The ordinary case: the program gives it the new name.
        (None, Some(it), take(First::Free), Todo::Trash),
        (Some(it), None, Todo::Nothing, Todo::Nothing),
        // Somebody made a copy here before the move came.
        (Some(it), Some(it), Todo::Nothing, Todo::Trash),
        (Some(own), Some(it), take(First::SecondName), Todo::Trash),
        // It was changed at the old place.
        (None, Some(own), take(First::Free), Todo::KeepAndSend),
        (Some(it), Some(own), Todo::Nothing, Todo::KeepAndSend),
        (
            Some(own),
            Some(own),
            take(First::SecondName),
            Todo::KeepAndSend,
        ),
        (None, None, take(First::Free), Todo::Nothing),
    ];
    for (here, there, at_here, at_before) in rows {
        let expected = Done {
            here: at_here,
            before: Some(at_before),
        };
        assert_eq!(
            with_files(row, here, there),
            expected,
            "{here:?} and {there:?}"
        );
    }
}

/// The disk with the folder is unplugged. Every row waits, and no file is taken for a deleted one.
#[test]
fn what_cannot_be_read_waits() {
    let (was, now) = (version(1), version(2));
    let rows = [
        Row::New { now },
        Row::Changed { was, now },
        Row::Gone { was },
        Row::Moved {
            from: before(),
            version: was,
        },
    ];
    for row in rows {
        let done = on_this_disk(&row, |_, _| Compared::NotKnown);
        assert_eq!(done.here, Todo::Wait, "{row:?}");
        assert!(matches!(done.before, None | Some(Todo::Wait)), "{row:?}");
    }
    // Half of a move is not done either.
    let moved = Row::Moved {
        from: before(),
        version: was,
    };
    for known in EACH {
        for unknown in [Where::Here, Where::Before(before())] {
            let done = on_this_disk(&moved, |place, _| {
                if place == unknown {
                    Compared::NotKnown
                } else {
                    known
                }
            });
            let expected = Done {
                here: Todo::Wait,
                before: Some(Todo::Wait),
            };
            assert_eq!(done, expected, "{known:?}, {unknown:?} cannot be read");
        }
    }
}

/// Whatever another device writes into its entry: a file that no row knows stays on this disk.
#[test]
fn no_row_takes_the_work_of_this_computer() {
    let (one, two) = (version(1), version(2));
    let rows = [
        Row::New { now: one },
        Row::Changed { was: one, now: two },
        Row::Changed { was: one, now: one },
        Row::Gone { was: one },
        Row::Moved {
            from: before(),
            version: one,
        },
    ];
    for row in rows {
        let done = on_this_disk(&row, |_, _| Compared::Other);
        for todo in [Some(done.here), done.before].into_iter().flatten() {
            let stays = match todo {
                Todo::Nothing | Todo::KeepAndSend | Todo::Wait => true,
                Todo::Take { first, .. } => first == First::SecondName,
                Todo::Trash => false,
            };
            assert!(stays, "{row:?}: {todo:?}");
        }
    }
}
