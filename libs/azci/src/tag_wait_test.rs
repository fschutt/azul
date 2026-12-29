use super::*;
use crate::{ci_watch::State, scratch::Scratch};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A store with the state of one watcher of the checkout `repo`, in which these tags wait.
fn watched(name: &str, tags: &[&str]) -> (Scratch, Store, PathBuf, PathBuf) {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tag-wait-{name}-{}", std::process::id())));
    let repo = root.join("shop");
    fs::create_dir_all(&repo).unwrap();
    let store = Store { root: root.join("store") };
    let state = ci_watch::state_file(&store, &repo, "origin", "ci:push");
    let waiting = tags.iter().map(|tag| ((*tag).to_string(), Tag::new("origin", "ci:push", tag, COMMIT, &[]))).collect();
    State { seen: Some(BTreeMap::new()), waiting, ..State::default() }.save(&state).unwrap();
    (root, store, repo, state)
}

fn names(open: &Open) -> Vec<&str> {
    open.tags.keys().map(String::as_str).collect()
}

/// `azci check` prints these lines, and `--json` the same in `open_problems`.
#[test]
fn a_check_shows_a_waiting_tag_until_it_is_settled() {
    let (_root, store, repo, state) = watched("shown", &["refs/tags/v1", "refs/tags/v2"]);
    let open = Open::of(&store, &repo);
    let lines = open.lines();
    assert_eq!(lines.len(), 2);
    let command = format!("git fetch origin refs/tags/v1 && azci run ci:push --ref {COMMIT} --as refs/tags/v1");
    assert!(lines[0].starts_with(&format!("open problem: refs/tags/v1 at commit {COMMIT} waits")) && lines[0].contains(&command), "{lines:?}");
    assert_eq!(open.json()["tags"][0], json!({"tag": "refs/tags/v1", "commit": COMMIT, "build": command, "leave": "azci cancel refs/tags/v1"}));
    // it stays at every check
    assert_eq!(Open::of(&store, &repo), open);
    // one is left as it is, the other one is built by hand
    assert_eq!(leave(&store, &repo, &["refs/tags/v1".to_string()]).unwrap(), BTreeSet::from(["refs/tags/v1".to_string()]));
    assert_eq!(names(&Open::of(&store, &repo)), ["refs/tags/v2"]);
    built_by_hand(&store, &repo, "refs/tags/v2", &COMMIT.replace('0', "9")).unwrap();
    assert_eq!(names(&Open::of(&store, &repo)), ["refs/tags/v2"], "another commit was built");
    built_by_hand(&store, &repo, "refs/tags/v2", COMMIT).unwrap();
    assert_eq!(Open::of(&store, &repo), Open::default());
    assert_eq!(decided(&state).unwrap().len(), 2, "both are there for the next look of the watcher");
}

#[test]
fn another_checkout_has_no_part_in_it() {
    let (root, store, _repo, _) = watched("other", &["refs/tags/v1"]);
    assert_eq!(Open::of(&store, &root.join("other/shop")), Open::default());
}

#[test]
fn a_pattern_names_several_tags_and_a_wrong_name_is_an_error() {
    let (_root, store, repo, _) = watched("pattern", &["refs/tags/v0.1", "refs/tags/v0.2+build", "refs/tags/v1"]);
    let leave = |word: &str| leave(&store, &repo, &[word.to_string()]);
    assert!(leave("refs/tags/v9").unwrap_err().contains("azci check"));
    assert!(leave("v1").is_err());
    assert_eq!(leave("refs/tags/v0.2+build").unwrap().len(), 1, "a name counts as it is written");
    assert_eq!(leave("refs/tags/v0.*").unwrap().len(), 1);
    assert_eq!(names(&Open::of(&store, &repo)), ["refs/tags/v1"]);
}

#[test]
fn a_damaged_file_is_shown_and_does_not_hide_the_other_watchers() {
    let (_root, store, repo, state) = watched("fault", &["refs/tags/v1"]);
    let second = ci_watch::state_file(&store, &repo, "backup", "ci:push");
    fs::write(&second, "half a file").unwrap();
    let open = Open::of(&store, &repo);
    assert_eq!((names(&open), open.faults.len()), (vec!["refs/tags/v1"], 1));
    assert!(leave(&store, &repo, &["refs/tags/v1".to_string()]).is_err());
    assert!(names(&Open::of(&store, &repo)).is_empty(), "the decision counts for the watcher whose file is whole");
    // decisions that cannot be read settle no tag
    fs::write(decided_file(&state), "no tab").unwrap();
    assert!(decided(&state).is_err());
    assert_eq!(Open::of(&store, &repo).faults.len(), 2);
}

/// Everybody who may push can choose the name of a tag, and a person copies the command into a shell.
#[test]
fn the_name_of_a_tag_is_quoted_for_the_shell() {
    let tag = Tag::new("origin", "ci:push", "refs/tags/v1;id>$HOME", COMMIT, &["--native".to_string()]);
    assert_eq!(tag.command, format!("git fetch origin 'refs/tags/v1;id>$HOME' && azci run ci:push --ref {COMMIT} --as 'refs/tags/v1;id>$HOME' --native"));
}
