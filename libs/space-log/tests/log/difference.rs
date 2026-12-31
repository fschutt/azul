//! What an entry did to the files: the rows that name it, and the limits above which a person is asked.

use azlin_seams::{SpaceId, UnixTime};
use azlin_space_log::testkit::{Log, Person};
use azlin_space_log::{
    most_at_once, to_confirm, Asks, Checked, Difference, EntryRef, Files, Kind, Losses, NotTaken,
    PathHash, Refusal, Row, RowList, SaysYes, Touched, VersionId,
};

use crate::world::{number, World};

fn version(of: &str) -> VersionId {
    VersionId::of(of.as_bytes())
}

/// Files at these paths. Each has the version of its path.
fn files<'f>(paths: impl IntoIterator<Item = &'f str>) -> Files<'f> {
    paths
        .into_iter()
        .map(|path| (path, version(path)))
        .collect()
}

/// The names of so many files in the space, none of them in a folder.
fn names(count: usize) -> Vec<String> {
    (0..count).map(|at| format!("{at:05}.txt")).collect()
}

fn of(names: &[String]) -> Files<'_> {
    files(names.iter().map(String::as_str))
}

#[test]
fn a_file_with_another_path_is_neither_new_nor_gone() {
    let one = version("1");
    let two = version("2");
    let before = Files::from([
        ("a/changed", one),
        ("a/gone", two),
        ("a/moved", version("3")),
        ("a/same", one),
    ]);
    let after = Files::from([
        ("a/changed", two),
        ("a/same", one),
        ("b/moved", version("3")),
        ("b/new", version("4")),
    ]);
    let difference = Difference::between(&before, &after);
    let touched = [
        Touched::New {
            path: "b/new",
            now: version("4"),
        },
        Touched::Changed {
            path: "a/changed",
            was: one,
            now: two,
        },
        Touched::Gone {
            path: "a/gone",
            was: two,
        },
        Touched::Moved {
            from: "a/moved",
            path: "b/moved",
            version: version("3"),
        },
    ];
    assert_eq!(difference.files(), touched);
    let rows = RowList::new([
        Row::New { now: version("4") },
        Row::Changed { was: one, now: two },
        Row::Gone { was: two },
        Row::Moved {
            from: PathHash::of(&["a", "moved"]),
            version: version("3"),
        },
    ]);
    assert_eq!(difference.rows(), rows);
    assert_eq!(difference.losses(), {
        let taken = 1;
        Losses {
            taken,
            ..Losses::none(4)
        }
    });
    assert_eq!(difference.changed_or_gone(), 2);
}

/// Two of three files with the same bytes have other paths. Every device names the same two.
#[test]
fn of_files_with_the_same_bytes_everybody_names_the_same_ones() {
    let empty = version("");
    let before = Files::from([("a", empty), ("b", empty), ("c", empty)]);
    let after = Files::from([("x", empty), ("y", empty)]);
    let rows = Difference::between(&before, &after).rows().unwrap();
    let moved = |from: &str| Row::Moved {
        from: PathHash::of(&[from]),
        version: empty,
    };
    let expected = [Row::Gone { was: empty }, moved("a"), moved("b")];
    assert_eq!(rows, RowList::new(expected).unwrap());
}

impl World {
    /// Bob writes an entry with these rows, and says out of how many files it takes some away.
    fn bob_says(&mut self, rows: &RowList, of: u64) -> Checked {
        let mut body = self.log.change(&self.bob);
        if let Kind::Change { losses, .. } = &mut body.kind {
            *losses = Losses::none(of);
        }
        let entry = self.log.add_with_list(&self.bob, body, rows).unwrap();
        self.taken(&entry)
    }
}

/// This person says yes to an entry, without a passkey.
fn yes(log: &mut Log, person: &Person, to: &EntryRef) -> EntryRef {
    let mut body = log.change(person);
    body.kind = Kind::Yes {
        to: *to,
        passkey: None,
    };
    log.add(person, &body).unwrap()
}

/// Bob's laptop says that it took one file away, and four are gone. A list that leaves out a change, or a count of all files that is too
/// high, are the same thing.
#[test]
fn rows_that_say_less_than_the_truth_are_refused() {
    let before = files(["a", "b", "c", "d", "e"]);
    let mut after = files(["e"]);
    after.insert("f", version("f"));
    let honest = Difference::between(&before, &after).rows().unwrap();
    let mut world = World::new();
    world.anna_writes(1);
    let entry = world.bob_says(&honest, 5);
    let named = entry.names_the_difference(&world.log, &before, &after);
    assert_eq!(named.unwrap().gone().count(), 4);

    let without = |left_out: &dyn Fn(&Row) -> bool| {
        let rows = honest.rows().iter().copied();
        RowList::new(rows.filter(|row| !left_out(row))).unwrap()
    };
    let one_gone =
        without(&|row| *row != Row::Gone { was: version("a") } && matches!(row, Row::Gone { .. }));
    let nothing_new = without(&|row| matches!(row, Row::New { .. }));
    for (rows, of, says) in [(&one_gone, 5, 1), (&nothing_new, 5, 4), (&honest, 5_000, 4)] {
        let entry = world.bob_says(rows, of);
        let other_rows = Refusal::OtherRows {
            number: entry.entry().number(),
            says,
            gone: 4,
        };
        assert_eq!(
            entry.names_the_difference(&world.log, &before, &after),
            Err(NotTaken::Refused(other_rows))
        );
    }
}

/// A yes changes no file.
#[test]
fn an_entry_that_only_says_yes_leaves_the_files_as_they_are() {
    let mut world = World::new();
    let change = world.anna_writes(1);
    let yes = yes(&mut world.log, &world.bob, &change);
    let yes = world.taken(&yes);
    let (before, after) = (files(["a", "b"]), files(["a", "b", "c"]));
    assert!(yes
        .names_the_difference(&world.log, &before, &before)
        .is_ok());
    let other_files = Refusal::OtherFiles {
        number: number(2),
        like: number(1),
    };
    assert_eq!(
        yes.names_the_difference(&world.log, &before, &after),
        Err(NotTaken::Refused(other_files))
    );
}

/// Each limit, exactly at it and one above it.
#[test]
fn a_person_is_asked_above_each_limit_and_not_at_it() {
    // (files before, how many of them are gone, what is asked)
    let more_than_half = |gone, of| Some(Asks::MoreThanHalf { gone, of });
    for (there_were, gone, expected) in [
        (1, 1, None),
        (2, 2, Some(Asks::All { of: 2 })),
        (15, 10, None),
        (22, 11, None),
        (21, 11, more_than_half(11, 21)),
        (12, 11, more_than_half(11, 12)),
        (10, 10, Some(Asks::All { of: 10 })),
        (0, 0, None),
    ] {
        let names = names(there_were);
        let (before, after) = (of(&names), of(&names[gone..]));
        let difference = Difference::between(&before, &after);
        let asks = difference.asks(&|_| true);
        assert_eq!(asks, expected, "{gone} of {there_were}");
    }
}

/// Somebody takes every file out of a folder and leaves the folder. That is what a tool or a damaged disk does. A person who deletes a folder
/// deletes it with its files.
#[test]
fn a_folder_that_stays_and_has_lost_all_its_files_is_a_reason_to_ask() {
    let names = names(100);
    let mut before = of(&names);
    before.extend(files([
        "taxes/2030/a.pdf",
        "taxes/2030/b.pdf",
        "taxes/c.pdf",
    ]));
    let mut after = of(&names);
    let emptied = Some(Asks::Folder {
        path: "taxes/2030",
        files: 2,
    });
    after.extend(files(["taxes/c.pdf"]));
    let difference = Difference::between(&before, &after);
    assert_eq!(difference.asks(&|_| true), emptied);
    assert_eq!(difference.asks(&|folder| folder != "taxes/2030"), None);
    // One of the two is still there.
    after.extend(files(["taxes/2030/b.pdf"]));
    assert_eq!(Difference::between(&before, &after).asks(&|_| true), None);
}

#[test]
fn what_one_device_does_within_five_minutes_counts_together() {
    let at = |seconds: u64, files: u64| (UnixTime::from_secs(1_800_000_000 + seconds), files);
    assert_eq!(most_at_once([]), 0);
    assert_eq!(most_at_once([at(299, 100), at(0, 101)]), 201);
    assert_eq!(most_at_once([at(0, 101), at(300, 100)]), 101);
    assert_eq!(most_at_once([at(0, 90), at(200, 90), at(400, 90)]), 180);
}

/// The yes of a passkey is for one entry at one place, and for one number of files.
#[test]
fn a_yes_fits_nothing_else() {
    let mut world = World::new();
    let (first, second) = (world.anna_writes(1), world.anna_writes(1));
    let space = world.log.space();
    let other_space = SpaceId::from_bytes([9; 16]);
    let asked = to_confirm(space, number(3), &second, 4_000);
    for other in [
        to_confirm(other_space, number(3), &second, 4_000),
        to_confirm(space, number(4), &second, 4_000),
        to_confirm(space, number(3), &first, 4_000),
        to_confirm(space, number(3), &second, 4_001),
    ] {
        assert_ne!(asked, other);
    }
}

/// A program with a fault runs on one computer. So the yes of another one counts, and its own does not.
#[test]
fn a_yes_without_a_passkey_comes_from_another_device() {
    let mut world = World::new();
    let entry = world.anna_writes(1);
    let change = world.taken(&entry);
    let by_bob = yes(&mut world.log, &world.bob, &entry);
    let by_bob = world.taken(&by_bob);
    assert_eq!(by_bob.says_yes_to(&change), Some(SaysYes::AnotherDevice));
    let by_anna = yes(&mut world.log, &world.anna, &entry);
    let by_anna = world.taken(&by_anna);
    assert_eq!(by_anna.says_yes_to(&change), Some(SaysYes::TheSameDevice));
    assert_eq!(by_anna.says_yes_to(&by_bob), None);
    assert_eq!(change.says_yes_to(&change), None);
}
