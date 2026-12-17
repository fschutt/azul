use super::*;
use crate::scratch::Scratch;

fn checkout(name: &str, files: &[(&str, &str)]) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-files-{name}-{}", std::process::id())));
    for (file, text) in files {
        let path = root.join(".github/workflows").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

const PUSH_MASTER: &str = "on:\n  push:\n    branches: [master, 'release/**']\n    paths: ['src/**']\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
const PR: &str = "on: pull_request\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
const BOTH: &str = "on: [push, pull_request]\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
const TAGS: &str = "on:\n  push:\n    tags: ['v*']\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
const CALLED: &str = "on: workflow_call\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";

fn names(selection: &Selection) -> Vec<String> {
    selection.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect()
}

#[test]
fn the_words_of_an_event_are_named_as_github_names_them() {
    assert_eq!(event_of("ci:push").unwrap(), "push");
    assert_eq!(event_of("ci:pr").unwrap(), "pull_request");
    assert_eq!(event_of("ci:schedule").unwrap(), "schedule");
    assert_eq!(event_of("ci:dispatch").unwrap(), "workflow_dispatch");
    assert!(event_of("ci:").is_err() && event_of("ci:Push!").is_err() && event_of("push").is_err());
}

#[test]
fn a_push_starts_the_files_that_list_it_and_the_branch_filter_is_applied() {
    let root = checkout("push", &[("master.yml", PUSH_MASTER), ("pr.yml", PR), ("both.yml", BOTH), ("tags.yml", TAGS), ("called.yml", CALLED)]);
    let on_master = select(&root, "push", Some("master")).unwrap();
    assert_eq!(names(&on_master), ["both.yml", "master.yml"]);
    assert!(on_master.notes.iter().any(|n| n.contains("master.yml") && n.contains("paths") && n.contains("assumed to match")), "{:?}", on_master.notes);
    assert!(on_master.notes.iter().any(|n| n.contains("tags.yml") && n.contains("only tags")), "{:?}", on_master.notes);
    assert!(on_master.notes.iter().any(|n| n.contains("pr.yml") && n.contains("on: pull_request")), "{:?}", on_master.notes);
    assert_eq!(names(&select(&root, "push", Some("release/1.2/x")).unwrap()), ["both.yml", "master.yml"]);
    let feature = select(&root, "push", Some("feature")).unwrap();
    assert_eq!(names(&feature), ["both.yml"]);
    assert!(feature.notes.iter().any(|n| n.contains("the branch feature is not in on.push.branches")), "{:?}", feature.notes);
    // a head with no branch: the filter is not applied, and the answer says so
    let detached = select(&root, "push", None).unwrap();
    assert_eq!(names(&detached), ["both.yml", "master.yml"]);
    assert!(detached.notes.iter().any(|n| n.contains("a detached head")), "{:?}", detached.notes);
}

#[test]
fn a_pull_request_starts_its_files_and_a_file_of_a_called_workflow_is_left_out() {
    let root = checkout("pr", &[("master.yml", PUSH_MASTER), ("pr.yml", PR), ("both.yml", BOTH), ("called.yml", CALLED)]);
    assert_eq!(names(&select(&root, "pull_request", Some("x")).unwrap()), ["both.yml", "pr.yml"]);
    assert_eq!(names(&select(&root, "workflow_call", None).unwrap()), ["called.yml"]);
}

#[test]
fn a_file_that_cannot_be_read_is_an_error_naming_it() {
    let root = checkout("bad", &[("bad.yml", "on: [push\n")]);
    let why = select(&root, "push", None).unwrap_err();
    assert!(why.contains("bad.yml"), "{why}");
}

#[test]
fn the_branch_of_a_checkout_is_read_from_its_head_file() {
    let root = checkout("head", &[("a.yml", BOTH)]);
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
    assert_eq!(current_branch(&root).as_deref(), Some("feature/x"));
    fs::write(root.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
    assert_eq!(current_branch(&root), None);
}

#[test]
fn a_workflow_file_that_stands_for_more_nodes_than_its_text_shows_ends_the_selection_with_its_name() {
    let text = format!(
        "on: push\nx: &x [{}]\ny: [{}]\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n",
        vec!["1"; 1000].join(","),
        vec!["*x"; 300].join(",")
    );
    let root = checkout("bomb", &[("big.yml", &text)]);
    let why = select(&root, "push", Some("master")).unwrap_err();
    assert!(why.contains("big.yml") && why.contains("more than 200000 YAML nodes"), "{why}");
}
