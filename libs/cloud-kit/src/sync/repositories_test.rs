use super::*;
use crate::sync::remote::RemoteFile;

fn keys(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(ToString::to_string).collect()
}

fn drive(names: &[&str]) -> RemoteIndex {
    RemoteIndex { files: names.iter().map(|name| (name.to_string(), RemoteFile::default())).collect(), ..RemoteIndex::empty() }
}

fn down(key: &str) -> Action {
    Action::Download { key: key.to_string() }
}

/// The keys that stay in the plan, and the folders that the report names.
fn held(mut actions: Vec<Action>, here: &[&str], there: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut report = SyncReport::default();
    Repositories::of(&keys(here), &drive(there)).hold_files(&mut actions, &mut report);
    let stay = actions.iter().map(|action| action.key().to_string()).collect();
    (stay, report.problems.iter().map(|problem| problem.key.clone()).collect())
}

#[test]
fn a_repository_under_another_name_is_not_brought_here() {
    let names = ["a/b/HEAD", "a/b/config", "a/b/objects/pack/x", "a/b/refs/heads/main", "a/c.txt", "HEAD"];
    let (stay, told) = held(names.iter().map(|name| down(name)).collect(), &[], &names);
    assert_eq!(stay, ["a/c.txt", "HEAD"]);
    assert_eq!(told, ["a/b"]);
}

/// The folder has two of the three already, and the drive brings the third.
#[test]
fn the_names_here_count_too() {
    let (stay, told) = held(vec![down("b/head"), down("c.txt")], &["b/objects/x", "b/refs/y"], &["b/head", "c.txt"]);
    assert_eq!((stay, told), (vec!["c.txt".to_string()], vec!["b".to_string()]));
}

/// The settings are what somebody else would change in a repository of the person.
#[test]
fn an_own_repository_goes_up_and_takes_no_change() {
    let own = ["p.git/HEAD", "p.git/config", "p.git/objects/x", "p.git/refs/y"];
    let up = Action::Upload { key: "p.git/refs/y".to_string() };
    let copy = Action::Conflict { key: "p.git/HEAD".to_string(), copy: "p.git/HEAD (2)".to_string() };
    let (stay, told) = held(vec![up, down("p.git/config"), copy], &own, &own);
    assert_eq!((stay, told), (vec!["p.git/refs/y".to_string()], vec!["p.git".to_string()]));
}

/// A folder without files is enough for git.
#[test]
fn an_empty_folder_does_not_complete_a_repository() {
    let mut report = SyncReport::default();
    let mut all = Repositories::of(&keys(&["b/HEAD", "b/objects", "c"]), &drive(&["b/refs/y"]));
    let make = |key: &str| FolderAction::Make { key: key.to_string(), id: String::new() };
    let mut folders = vec![make("b/refs"), make("b"), make("c/refs")];
    all.hold_folders(&mut folders, &mut report);
    assert_eq!(folders, [make("b"), make("c/refs")]);
    let mut files = vec![down("b/refs/y")];
    all.hold_files(&mut files, &mut report);
    assert!(files.is_empty());
    assert_eq!(report.problems.len(), 1, "one row for each folder");
}

#[test]
fn a_renamed_folder_does_not_complete_a_repository() {
    let here = keys(&["t/HEAD", "t/objects/x", "t/refs_", "t/refs_/y", "own/HEAD", "own/objects/x", "own/refs/y", "own"]);
    let one = |from: &str, to: &str| [(from.to_string(), to.to_string())];
    assert!(appear(&here, &one("t/refs_", "t/refs")));
    assert!(!appear(&here, &one("t/refs_", "t/notes")));
    assert!(!appear(&here, &one("own", "mine")));
}
