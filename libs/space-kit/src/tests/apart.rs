//! Two computers work in one space without a connection, each in a copy of the folder. Then the two folders become one again. A file that both folders have,
//! and that is not the same in both, is there once afterwards: from the first folder or from the second one. The manifest of the index is such a file.

use std::collections::BTreeMap;

use super::*;

/// The files that are in the space before. The text of each one is its name, and the name says what becomes of it.
const BEFORE: [&str; 8] = ["same", "anna renames", "ben renames", "anna deletes", "ben deletes", "anna changes", "ben changes", "both"];

pub(crate) fn put_files_of_before(space: &Space) {
    let drive = space.drive().unwrap();
    for name in BEFORE {
        drive.put(&format!("{name}.txt"), name.as_bytes()).unwrap();
    }
}

/// What the program of `me` does in the space "team" while the one of `other` does the same with its names in its folder.
pub(crate) fn work_alone(service: &Service, me: &str, other: &str) {
    let drive = service.space("team", false).unwrap().drive().unwrap();
    drive.put(&format!("{me} adds.txt"), me.as_bytes()).unwrap();
    drive.rename(&format!("{me} renames.txt"), &format!("{me} renamed.txt")).unwrap();
    drive.delete(&format!("{me} deletes.txt")).unwrap();
    drive.put(&format!("{me} changes.txt"), b"changed").unwrap();
    // The other one changes this file.
    drive.delete(&format!("{other} changes.txt")).unwrap();
    drive.put("both.txt", me.as_bytes()).unwrap();
}

/// The files that everybody has to see afterwards, when the index that lies there first is the one of Ben, or the one of Anna. The computer whose index
/// does not lie there brings its files in, and where both have changed a file its version gets a name of its own.
pub(crate) fn files_of_both(is_ben_first: bool) -> BTreeMap<String, String> {
    let [(first, _), (second, computer)] = if is_ben_first { [("ben", "Ben"), ("anna", "Anna")] } else { [("anna", "Anna"), ("ben", "Ben")] };
    let copy = format!("both (conflict, {computer})");
    let files = [
        ("same", "same"),
        ("anna adds", "anna"),
        ("ben adds", "ben"),
        ("anna renamed", "anna renames"),
        ("ben renamed", "ben renames"),
        ("anna changes", "changed"),
        ("ben changes", "changed"),
        ("both", first),
        (copy.as_str(), second),
    ];
    files.map(|(name, text)| (format!("{name}.txt"), text.to_string())).into()
}

/// The files of the space "team" with their texts.
pub(crate) fn files(service: &Service) -> BTreeMap<String, String> {
    files_in(service.space("team", false).unwrap().drive().unwrap().as_ref())
}

/// The files of `drive` with their texts.
pub(crate) fn files_in(drive: &dyn Drive) -> BTreeMap<String, String> {
    let there = names(drive).into_iter();
    there.map(|name| (name.clone(), String::from_utf8(drive.get(&name).unwrap()).unwrap())).collect()
}

/// Nobody changes the key. Ben is an editor, and each of the two computers can be the one whose index does not lie there.
#[test]
fn the_files_of_both_are_in_the_space_whichever_index_lies_there() {
    for (is_ben_first, caches) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("Ben first: {is_ben_first}, caches: {caches}");
        let dir = folder();
        let pc = |name: &'static str| if caches { Computer::with_cache(dir.path(), name) } else { Computer::new(dir.path(), name) };
        let (annas, bens) = (pc("Anna"), pc("Ben"));
        let anna = annas.connect().unwrap();
        let space = anna.space("team", true).unwrap();
        let ben = bens.join(&anna.invite_member("Ben").unwrap()).unwrap();
        space.grant("Ben", Role::Editor).unwrap();
        put_files_of_before(&space);
        assert_eq!(files(&ben).len(), BEFORE.len(), "{case}");

        let copy = folder();
        copy_tree(dir.path(), copy.path());
        let bens = bens.at_copy(copy.path());
        work_alone(&anna, "anna", "ben");
        work_alone(&bens.connect().unwrap(), "ben", "anna");
        come_together(copy.path(), dir.path(), is_ben_first);

        // Each program starts and looks, as programs do.
        let pcs = [annas.at_copy(dir.path()), bens.at_copy(dir.path())];
        for pc in &pcs {
            files(&pc.connect().unwrap());
        }
        for pc in &pcs {
            let service = pc.connect().unwrap();
            assert_eq!(files(&service), files_of_both(is_ben_first), "{case}: {}: {:?}", pc.name, service.unfinished());
            let is_open = |left: &Unfinished| matches!(left.work, Work::TakeInIndex { .. });
            assert!(!service.unfinished().iter().any(is_open), "{case}: {}: {:?}", pc.name, service.unfinished());
        }
        // Both write on, and each sees what the other one has written.
        for (pc, name) in pcs.iter().zip(["anna", "ben"]) {
            let drive = pc.connect().unwrap().space("team", false).unwrap().drive().unwrap();
            drive.put(&format!("{name} goes on.txt"), name.as_bytes()).unwrap();
        }
        for pc in &pcs {
            assert_eq!(files(&pc.connect().unwrap()).len(), files_of_both(is_ben_first).len() + 2, "{case}: {}", pc.name);
        }
    }
}

/// Anna puts Cleo out, and her computer seals the index under a new key. Ben does not know that yet, and works on under the old one. When his index lies there
/// afterwards, Anna's computer puts hers back.
#[test]
fn files_that_were_written_under_the_old_key_come_into_the_index_under_the_new_one() {
    for is_ben_first in [false, true] {
        let dir = folder();
        let (annas, bens) = (Computer::new(dir.path(), "Anna"), Computer::new(dir.path(), "Ben"));
        let anna = annas.connect().unwrap();
        let space = anna.space("team", true).unwrap();
        bens.join(&anna.invite_member("Ben").unwrap()).unwrap();
        let cleo = Computer::new(dir.path(), "Cleo").join(&anna.invite_member("Cleo").unwrap()).unwrap();
        space.grant("Ben", Role::Editor).unwrap();
        space.grant("Cleo", Role::Editor).unwrap();
        put_files_of_before(&space);

        let copy = folder();
        copy_tree(dir.path(), copy.path());
        let bens = bens.at_copy(copy.path());
        work_alone(&bens.connect().unwrap(), "ben", "anna");
        space.revoke("Cleo").unwrap();
        work_alone(&anna, "anna", "ben");
        come_together(copy.path(), dir.path(), is_ben_first);

        let pcs = [annas.at_copy(dir.path()), bens.at_copy(dir.path())];
        for pc in &pcs {
            files(&pc.connect().unwrap());
        }
        for pc in &pcs {
            let service = pc.connect().unwrap();
            assert_eq!(files(&service), files_of_both(false), "Ben first: {is_ben_first}: {}: {:?}", pc.name, service.unfinished());
        }
        assert!(cleo.space("team", false).and_then(|space| space.drive()).is_err());
        // Dora joins now and has the newest key: she reads the files that Ben wrote under the old one, too.
        let anna = pcs[0].connect().unwrap();
        let dora = Computer::new(dir.path(), "Dora").join(&anna.invite_member("Dora").unwrap()).unwrap();
        anna.space("team", false).unwrap().grant("Dora", Role::Viewer).unwrap();
        assert_eq!(files(&dora), files_of_both(false), "Ben first: {is_ben_first}");
    }
}

/// Ben, a manager, puts Dora out, and his computer seals the index under a new key. At the same time Anna takes the rank of a manager from him, so her list
/// holds and his key does not count. His index lies there afterwards. Anna's computer puts hers back, and his brings in what he wrote.
#[test]
fn the_index_of_somebody_who_is_no_manager_any_more_gives_way() {
    let dir = folder();
    let (annas, bens) = (Computer::new(dir.path(), "Anna"), Computer::new(dir.path(), "Ben"));
    let anna = annas.connect().unwrap();
    let space = anna.space("team", true).unwrap();
    bens.join(&anna.invite_member("Ben").unwrap()).unwrap();
    let dora = Computer::new(dir.path(), "Dora").join(&anna.invite_member("Dora").unwrap()).unwrap();
    space.grant("Ben", Role::Manager).unwrap();
    space.grant("Dora", Role::Editor).unwrap();
    put_files_of_before(&space);

    let copy = folder();
    copy_tree(dir.path(), copy.path());
    let bens = bens.at_copy(copy.path());
    let ben = bens.connect().unwrap();
    ben.space("team", false).unwrap().revoke("Dora").unwrap();
    work_alone(&ben, "ben", "anna");
    space.grant("Ben", Role::Editor).unwrap();
    work_alone(&anna, "anna", "ben");
    come_together(copy.path(), dir.path(), true);

    let pcs = [annas.at_copy(dir.path()), bens.at_copy(dir.path())];
    for _ in 0..3 {
        for pc in &pcs {
            // drop: a computer can wait for the other one here
            let _ = pc.connect().unwrap().space("team", false).and_then(|space| space.drive());
        }
    }
    for pc in &pcs {
        let service = pc.connect().unwrap();
        assert_eq!(files(&service), files_of_both(false), "{}: {:?}", pc.name, service.unfinished());
    }
    assert_eq!(files(&dora), files_of_both(false));
}
