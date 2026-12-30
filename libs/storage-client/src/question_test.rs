use std::{collections::BTreeSet, time::Duration};

use azlin_space_log::VersionId;

use super::{losses, question, Change, Files, Question, Recently, Since, Unreadable, AT_ONCE};

fn version(path: &str) -> VersionId {
    VersionId::of(path.as_bytes())
}

/// Files with these paths, each with a version of its own. The folders in which they lie are there.
fn files<'a>(paths: &[&'a str]) -> Files<'a> {
    let mut files = Files::default();
    for path in paths {
        files.files.insert(*path, version(path));
        for (at, _) in path.match_indices('/') {
            files.folders.insert(&path[..at]);
        }
    }
    files
}

/// `count` paths in the folder `docs`.
fn paths(count: usize) -> Vec<String> {
    (0..count).map(|nr| format!("docs/{nr:05}.txt")).collect()
}

fn all_of(paths: &[String]) -> Files<'_> {
    files(&paths.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The same without the folders: whoever deletes a folder takes it away too.
fn without_folders<'a>(files: &Files<'a>) -> Files<'a> {
    Files {
        folders: BTreeSet::new(),
        ..files.clone()
    }
}

fn asked(before: &Files<'_>, after: &Files<'_>) -> Option<Question> {
    question(&Change {
        before,
        after,
        day_before: before,
        at_once: 0,
        unreadable: Unreadable::NotSeen,
    })
}

fn gone(taken: u64, of: u64) -> Option<Question> {
    let since = Since::TheEntryBefore;
    Some(Question::Gone { taken, of, since })
}

/// A program sees an empty folder, because the disk with the files is not there.
#[test]
fn an_unplugged_disk_deletes_nothing_without_a_question() {
    for count in [2, 5, 4_200] {
        let paths = paths(count);
        let after = asked(&all_of(&paths), &Files::default());
        assert_eq!(after, gone(count as u64, count as u64), "{count} files");
    }
}

#[test]
fn at_each_number_and_one_above_it() {
    // More than ten, and more than half.
    for (of, taken, is_asked) in [
        (20, 10, false),
        (21, 10, false),
        (21, 11, true),
        (22, 11, false),
        (23, 12, true),
        (19, 10, false),
        (4_000, 2_000, false),
        (4_000, 2_001, true),
    ] {
        let paths = paths(of);
        let (before, after) = (all_of(&paths), all_of(&paths[taken..]));
        let expected = if is_asked {
            gone(taken as u64, of as u64)
        } else {
            None
        };
        assert_eq!(asked(&before, &after), expected, "{taken} of {of}");
    }
    // One file is nothing to ask about, even when it is all.
    let one = files(&["docs/a.txt"]);
    assert_eq!(asked(&one, &Files::default()), None);

    let (none, few) = (Files::default(), files(&["a", "b", "c"]));
    let with = |at_once, unreadable| {
        question(&Change {
            before: &none,
            after: &few,
            day_before: &none,
            at_once,
            unreadable,
        })
    };
    assert_eq!(with(200, Unreadable::Counted(9)), None);
    let many = Some(Question::AtOnce { files: 201 });
    assert_eq!(with(201, Unreadable::Counted(9)), many);
    assert_eq!(with(201, Unreadable::NotSeen), many);
    let blackmail = Some(Question::LooksLikeBlackmail { files: 10 });
    assert_eq!(with(10, Unreadable::Counted(10)), blackmail);
}

/// Three of a thousand files are gone, and they were all of one folder. The folder is still there: a person would have deleted it too.
#[test]
fn a_folder_that_is_empty_now() {
    let mut all = paths(1_000);
    let tax = ["tax/2027/a.pdf", "tax/2027/b.pdf", "tax/2027/c.pdf"];
    all.extend(tax.map(String::from));
    let before = all_of(&all);
    let mut after = all_of(&all[..1_000]);
    assert_eq!(asked(&before, &after), None, "the folder went too");
    after.folders.insert("tax/2027");
    let emptied = |folder: &str, taken| {
        Some(Question::Emptied {
            folder: folder.to_owned(),
            taken,
            since: Since::TheEntryBefore,
        })
    };
    assert_eq!(asked(&before, &after), emptied("tax/2027", 3));
    // The outermost one is named.
    after.folders.insert("tax");
    assert_eq!(asked(&before, &after), emptied("tax", 3));
    // One file is left in it.
    after.files.insert(tax[0], version(tax[0]));
    assert_eq!(asked(&before, &after), None);
    // A folder with one file.
    let before = files(&["docs/a.txt", "docs/b.txt", "one/c.txt"]);
    let mut after = files(&["docs/a.txt", "docs/b.txt"]);
    after.folders.insert("one");
    assert_eq!(asked(&before, &after), None);
}

/// A program with a fault deletes 40 of 1,000 files in every hour. No entry is above a number.
#[test]
fn a_little_in_every_hour_is_a_lot_in_a_day() {
    let paths = paths(1_000);
    let day_before = all_of(&paths);
    let mut asked_at = None;
    for hour in 1..=24 {
        let before = all_of(&paths[(hour - 1) * 40..]);
        let after = all_of(&paths[hour * 40..]);
        assert_eq!(asked(&before, &after), None, "hour {hour}");
        let change = Change {
            before: &before,
            after: &after,
            day_before: &day_before,
            at_once: 40,
            unreadable: Unreadable::NotSeen,
        };
        if let Some(why) = question(&change) {
            asked_at = Some((hour, why));
            break;
        }
    }
    let why = Question::Gone {
        taken: 520,
        of: 1_000,
        since: Since::TheDayBefore,
    };
    assert_eq!(asked_at, Some((13, why)));
}

/// Somebody was away for a year. In 400 entries ten files went each time, and ten others came: that is the work of a year.
#[test]
fn ten_files_in_each_of_400_entries_are_a_year_of_work() {
    let paths = paths(4_200);
    let state = |entry: usize| all_of(&paths[entry * 10..entry * 10 + 200]);
    for entry in 1..=400 {
        let (before, after) = (state(entry - 1), state(entry));
        assert_eq!(asked(&before, &after), None, "entry {entry}");
    }
}

/// A folder gets another name: all its files have another path, and none of them is gone.
#[test]
fn a_file_with_another_name_is_not_gone() {
    let mut before = Files::default();
    let mut after = Files::default();
    let (old, new) = (paths(300), paths(300));
    let new: Vec<String> = new
        .iter()
        .map(|path| path.replace("docs", "papers"))
        .collect();
    for (old, new) in old.iter().zip(&new) {
        before.files.insert(old, version(old));
        after.files.insert(new, version(old));
    }
    assert_eq!(losses(&before, &after), (0, 300));
    assert_eq!(asked(&before, &after), None);

    // One new file is the place of one old file. Here three files with one content were deleted, and a fourth was moved.
    let same = version("same");
    let copies = ["a", "b", "c", "d"];
    let before = Files {
        files: copies.map(|path| (path, same)).into(),
        ..Files::default()
    };
    let after = Files {
        files: [("e", same)].into(),
        ..Files::default()
    };
    assert_eq!(losses(&before, &after), (3, 4));
}

/// A person deletes a folder with a hundred files out of a thousand. Nobody is asked, as today.
#[test]
fn a_deleted_folder_needs_no_question() {
    let mut all = paths(900);
    all.extend((0..100).map(|nr| format!("old/{nr}.txt")));
    let before = all_of(&all);
    let after = all_of(&all[..900]);
    assert_eq!(asked(&before, &after), None);
    let bare = without_folders(&after);
    assert_eq!(asked(&before, &bare), None);
}

#[test]
fn what_was_done_in_the_last_five_minutes() {
    let mut recently = Recently::default();
    let start = Duration::from_secs(1_000);
    assert_eq!(recently.count(start, 100), 100);
    let almost = start + AT_ONCE - Duration::from_secs(1);
    assert_eq!(recently.count(almost, 101), 201);
    assert_eq!(recently.count(start + AT_ONCE, 0), 101, "the first is over");
    // The entry says a time from last week. It is counted with the others.
    assert_eq!(recently.count(Duration::ZERO, 50), 151);
    recently.said_yes();
    assert_eq!(recently.count(start + AT_ONCE, 7), 7);
}
