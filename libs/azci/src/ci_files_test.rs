use std::fs;

use super::*;
use crate::scratch::Scratch;

fn at(full: &str) -> RunRef {
    RunRef::parse(full).unwrap()
}

fn into(base: &str) -> RunRef {
    at("refs/pull/7/merge").between(Some(base), Some("topic")).unwrap()
}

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

/// The files of which nobody knows whether they are for this commit.
fn open(selection: &Selection) -> Vec<String> {
    let mut names: Vec<String> = selection.open.iter().map(|(file, _)| file.file_name().unwrap().to_string_lossy().into_owned()).collect();
    names.sort();
    names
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
    let on_master = select(&root, "push", Some(&at("refs/heads/master"))).unwrap();
    assert_eq!(names(&on_master), ["both.yml", "master.yml"]);
    assert!(on_master.notes.iter().any(|n| n.contains("master.yml") && n.contains("paths") && n.contains("assumed to match")), "{:?}", on_master.notes);
    assert!(on_master.notes.iter().any(|n| n.contains("tags.yml") && n.contains("only tags")), "{:?}", on_master.notes);
    assert!(on_master.notes.iter().any(|n| n.contains("pr.yml") && n.contains("on: pull_request")), "{:?}", on_master.notes);
    assert_eq!(names(&select(&root, "push", Some(&at("refs/heads/release/1.2/x"))).unwrap()), ["both.yml", "master.yml"]);
    let feature = select(&root, "push", Some(&at("refs/heads/feature"))).unwrap();
    assert_eq!(names(&feature), ["both.yml"]);
    assert!(feature.notes.iter().any(|n| n.contains("the branch feature is not in on.push.branches")), "{:?}", feature.notes);
    // a commit whose branch nobody named: a file that asks for the branch is not started, and the answer says how to name it
    let bare = select(&root, "push", None).unwrap();
    assert_eq!(names(&bare), ["both.yml"]);
    assert!(bare.notes.iter().any(|n| n.contains("master.yml") && n.contains("is not known here") && n.contains("--as refs/heads/NAME")), "{:?}", bare.notes);
    assert!(bare.notes.iter().any(|n| n.contains("tags.yml") && n.contains("not known here")), "{:?}", bare.notes);
    // the run has to say that it left them out: nobody knows whether they are for this commit
    assert_eq!(open(&bare), ["master.yml", "tags.yml"]);
    assert!(open(&on_master).is_empty() && open(&feature).is_empty(), "a filter that keeps a file out is an answer");
}

#[test]
fn a_tag_starts_the_files_for_tags_and_no_file_for_a_branch() {
    let both = "on:\n  push:\n    branches: [main]\n    tags: ['v[0-9]+.[0-9]+', '!v0.*']\njobs: {}\n";
    let not_beta = "on:\n  push:\n    tags-ignore: ['*-beta']\njobs: {}\n";
    let root = checkout("tags", &[("master.yml", PUSH_MASTER), ("both.yml", BOTH), ("tags.yml", TAGS), ("two.yml", both), ("ignore.yml", not_beta)]);
    let of = |full: &str| names(&select(&root, "push", Some(&at(full))).unwrap());
    assert_eq!(of("refs/tags/v1.2"), ["both.yml", "ignore.yml", "tags.yml", "two.yml"]);
    assert_eq!(of("refs/tags/v0.2"), ["both.yml", "ignore.yml", "tags.yml"]);
    assert_eq!(of("refs/tags/x-beta"), ["both.yml"]);
    assert_eq!(of("refs/heads/main"), ["both.yml", "two.yml"]);
    // a branch that is named like a tag is a branch, and a tag that is named like a branch is a tag
    assert_eq!(of("refs/heads/v1.2"), ["both.yml"]);
    assert_eq!(of("refs/tags/master"), ["both.yml", "ignore.yml"]);
}

#[test]
fn a_pull_request_is_filtered_by_the_branch_it_goes_into() {
    let main = "on:\n  pull_request:\n    branches: [main]\njobs: {}\n";
    let closed = "on:\n  pull_request:\n    types: [closed]\njobs: {}\n";
    let opened = "on:\n  pull_request:\n    types: [opened, labeled]\njobs: {}\n";
    let root = checkout("base", &[("main.yml", main), ("closed.yml", closed), ("opened.yml", opened), ("any.yml", PR)]);
    let of = |at: Option<&RunRef>| names(&select(&root, "pull_request", at).unwrap());
    assert_eq!(of(Some(&into("main"))), ["any.yml", "main.yml", "opened.yml"]);
    assert_eq!(of(Some(&into("other"))), ["any.yml", "opened.yml"]);
    // the base is not known: the file that asks for it stays out, and that is said
    assert_eq!(open(&select(&root, "pull_request", None).unwrap()), ["main.yml"]);
    assert_eq!(of(Some(&at("refs/pull/7/merge"))), ["any.yml", "opened.yml"]);
    assert_eq!(of(None), ["any.yml", "opened.yml"]);
    // GitHub starts a file for new pull requests once, and not again for each commit
    assert_eq!(of(Some(&into("main").doing("opened").unwrap())), ["any.yml", "main.yml", "opened.yml"]);
    assert_eq!(of(Some(&into("main").doing("synchronize").unwrap())), ["any.yml", "main.yml"]);
}

#[test]
fn a_filter_with_a_number_is_a_filter_and_one_that_holds_no_names_starts_nothing() {
    let file = |filter: &str| format!("on:\n  push:\n    {filter}\njobs: {{}}\n");
    let texts: Vec<(String, String)> = [
        ("empty.yml", "branches: []"),
        ("map.yml", "branches: {a: b}"),
        ("mixed.yml", "branches: [main, 1.5]"),
        ("nothing.yml", "branches:"),
        ("number.yml", "branches: 2024"),
        ("numbers.yml", "branches: [2024, 2025]"),
        ("odd.yml", "branches-ignore: [[main]]"),
    ]
    .iter()
    .map(|(name, filter)| (name.to_string(), file(filter)))
    .collect();
    let files: Vec<(&str, &str)> = texts.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
    let root = checkout("numbers", &files);
    let of = |at: Option<&RunRef>| names(&select(&root, "push", at).unwrap());
    assert_eq!(of(Some(&at("refs/heads/main"))), ["mixed.yml"]);
    assert_eq!(of(Some(&at("refs/heads/1.5"))), ["mixed.yml"]);
    assert_eq!(of(Some(&at("refs/heads/2024"))), ["number.yml", "numbers.yml"]);
    assert!(of(None).is_empty());
    // a filter that cannot be read says neither yes nor no
    let selection = select(&root, "push", Some(&at("refs/heads/main"))).unwrap();
    assert_eq!(open(&selection), ["empty.yml", "map.yml", "nothing.yml", "odd.yml"]);
    assert!(selection.open.iter().any(|(file, why)| file.ends_with("empty.yml") && why.contains("on.push.branches is not a list of names")), "{:?}", selection.open);
}

#[test]
fn a_file_that_a_filter_keeps_out_is_named_apart_from_the_files_of_other_events() {
    let root = checkout("kept", &[("master.yml", PUSH_MASTER), ("pr.yml", PR), ("both.yml", BOTH)]);
    let topic = select(&root, "push", Some(&at("refs/heads/topic"))).unwrap();
    let lines: Vec<&str> = topic.kept_out.iter().map(|(_, line)| line.as_str()).collect();
    assert!(lines.len() == 1 && lines[0].contains("master.yml: not started by push"), "{lines:?}");
    // without a branch nobody knows whether the filter keeps it out
    let bare = select(&root, "push", None).unwrap();
    assert_eq!((bare.kept_out.len(), open(&bare)), (0, vec!["master.yml".to_string()]));
}

#[test]
fn a_run_after_another_workflow_is_filtered_by_its_branch() {
    let after = "on:\n  workflow_run:\n    workflows: [CI]\n    branches: [main]\njobs: {}\n";
    let queue = "on:\n  merge_group:\n    branches: [main]\njobs: {}\n";
    let root = checkout("after", &[("after.yml", after), ("queue.yml", queue)]);
    for (event, name) in [("workflow_run", "after.yml"), ("merge_group", "queue.yml")] {
        assert_eq!(names(&select(&root, event, Some(&at("refs/heads/main"))).unwrap()), [name]);
        assert!(names(&select(&root, event, Some(&at("refs/heads/other"))).unwrap()).is_empty());
        assert!(names(&select(&root, event, None).unwrap()).is_empty());
    }
}

#[test]
fn a_pull_request_starts_its_files_and_a_file_of_a_called_workflow_is_left_out() {
    let root = checkout("pr", &[("master.yml", PUSH_MASTER), ("pr.yml", PR), ("both.yml", BOTH), ("called.yml", CALLED)]);
    assert_eq!(names(&select(&root, "pull_request", Some(&into("x"))).unwrap()), ["both.yml", "pr.yml"]);
    assert_eq!(names(&select(&root, "workflow_call", None).unwrap()), ["called.yml"]);
}

#[test]
fn a_file_that_cannot_be_read_is_an_error_naming_it() {
    let root = checkout("bad", &[("bad.yml", "on: [push\n")]);
    let why = select(&root, "push", None).unwrap_err();
    assert!(why.contains("bad.yml"), "{why}");
}

#[test]
fn a_workflow_file_that_stands_for_more_nodes_than_its_text_shows_ends_the_selection_with_its_name() {
    let text = format!(
        "on: push\nx: &x [{}]\ny: [{}]\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n",
        vec!["1"; 1000].join(","),
        vec!["*x"; 300].join(",")
    );
    let root = checkout("bomb", &[("big.yml", &text)]);
    let why = select(&root, "push", Some(&at("refs/heads/master"))).unwrap_err();
    assert!(why.contains("big.yml") && why.contains("more than 200000 YAML nodes"), "{why}");
}
