use std::collections::BTreeSet;

use azlin_keys::{Span, UnixTime};

use super::*;
use crate::ids::PackName;

const READ_AT: UnixTime = UnixTime::from_secs(1_800_000_000);

fn object(name: &str, days_old: u32, stands: Stands) -> Object {
    Object {
        name: name.to_owned(),
        hash: PackName::from_bytes([9; 32]),
        since: READ_AT.checked_sub(Span::days(days_old)).unwrap(),
        stands,
    }
}

fn in_use(names: &[&str]) -> InUse {
    let all = names.iter().map(|name| (*name).to_owned()).collect();
    InUse::new(&LOG, all, "log/005f-new", READ_AT).unwrap()
}

fn names(objects: &[Object]) -> Vec<&str> {
    objects.iter().map(|object| object.name.as_str()).collect()
}

/// Entry 91 has brought Bob's `contract.pdf`. Two years and many cleanings later the file is still there. The
/// entry stays with its list, whatever the storage says about it. A year later the file is removed, and with it
/// goes the entry.
#[test]
fn an_entry_is_kept_as_long_as_a_version_that_it_brought() {
    let bobs = ["log/005b-bob", "log/005b-bob.versions"];
    for stands in [Stands::Needed, Stands::Free, Stands::Unnamed] {
        let listed = || {
            let bobs = bobs.map(|name| object(name, 730, stands));
            bobs.into_iter()
                .chain([object("log/005f-new", 1, Stands::Needed)])
        };
        let with_the_file = in_use(&[bobs[0], bobs[1], "log/005f-new"]);
        assert_eq!(old_objects(listed(), &with_the_file), OldObjects::default());

        let without = in_use(&["log/005f-new"]);
        let old = old_objects(listed(), &without);
        match stands {
            // First an entry has to say that it is not needed any more.
            Stands::Needed => {
                assert_eq!(names(&old.free), bobs);
                assert!(old.delete.is_empty());
            }
            Stands::Free | Stands::Unnamed => {
                assert_eq!(names(&old.delete), bobs);
                assert!(old.free.is_empty());
            }
        }
    }
}

/// While the log was read, somebody has written entry 96. The list of what is in use does not know it.
#[test]
fn what_is_younger_than_the_reading_stays() {
    let mut later = object("log/0060-later", 0, Stands::Needed);
    for after in [1, 0] {
        later.since = READ_AT.checked_add(Span::secs(after)).unwrap();
        for stands in [Stands::Needed, Stands::Free, Stands::Unnamed] {
            later.stands = stands;
            let old = old_objects([later.clone()], &in_use(&["log/005f-new"]));
            assert_eq!(old, OldObjects::default());
        }
    }
}

/// Two devices have written entry 95 at the same time. One of them has lost, and its object is left.
#[test]
fn the_entry_that_lost_goes_after_two_weeks() {
    let used = in_use(&["log/005f-new"]);
    for (days, goes) in [(13, false), (14, true)] {
        let lost = object("log/005f-other", days, Stands::Unnamed);
        let old = old_objects([lost.clone()], &used);
        assert!(old.free.is_empty());
        assert_eq!(old.delete == [lost], goes, "{days} days");
    }
}

#[test]
fn objects_of_other_folders_are_not_judged() {
    let used = in_use(&["log/005f-new"]);
    let others = ["wal/0001.pack", "index/head", "logs/1"];
    for stands in [Stands::Needed, Stands::Free, Stands::Unnamed] {
        let listed = others.map(|name| object(name, 900, stands));
        assert_eq!(old_objects(listed, &used), OldObjects::default());
    }
}

/// If an empty list were taken, the whole log would go.
#[test]
fn a_list_without_the_newest_entry_is_refused() {
    let new = |names: &[&str]| {
        let names: BTreeSet<String> = names.iter().map(|name| (*name).to_owned()).collect();
        InUse::new(&LOG, names, "log/005f-new", READ_AT)
    };
    assert_eq!(new(&[]), Err(NotJudged::WithoutTheNewest));
    assert_eq!(new(&["log/005b-bob"]), Err(NotJudged::WithoutTheNewest));
    let other = new(&["log/005f-new", "wal/0001.pack"]);
    assert_eq!(other, Err(NotJudged::OtherFolder));
    assert!(new(&["log/005f-new", "origins/ab"]).is_ok());
}
