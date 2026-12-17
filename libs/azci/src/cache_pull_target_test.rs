//! The targets of `azci cache pull`: which files a word picks, what the jobs of a file need, the lock files of a checkout and the lines about
//! the tools. The workflow files are small ones that a test writes into a checkout of its own; no request leaves the process.

use std::path::{Path, PathBuf};

use super::*;
use crate::step_plan::Closed;

fn checkout(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pulltarget-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::canonicalize(&root).unwrap()
}

fn sample() -> Catalogue {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample");
    Catalogue::from_manifest(&fs::read_to_string(file).unwrap(), "tools.json").unwrap()
}

const LOCK: &str = "[[package]]\nname = \"serde\"\nversion = \"1.0.1\"\n\n[[package]]\nname = \"serde-json\"\nversion = \"2.0.0\"\n";

fn workflow(on: &str, steps: &[&str]) -> String {
    let run = steps.iter().map(|s| format!("      - run: {s}\n")).collect::<String>();
    format!("name: t\non: {on}\njobs:\n  build:\n    runs-on: ubuntu-22.04\n    steps:\n{run}")
}

fn needs_of(root: &Path, word: &str) -> Needs {
    let chosen = choose(word, Some(root)).unwrap();
    walk(&chosen, &sample(), &mut Closed("no step cache in the test".to_string())).unwrap()
}

#[test]
fn programs_and_actions_name_the_ecosystem_of_their_entries() {
    for (what, ecosystem) in [("cargo", "rust"), ("rustc", "rust"), ("dtolnay/rust-toolchain", "rust"), ("go", "go"), ("actions/setup-go", "go")] {
        assert_eq!(ecosystem_of(what), Some(ecosystem), "{what}");
    }
    for what in ["git", "sort", "actions/checkout", "Cargo", ""] {
        assert_eq!(ecosystem_of(what), None, "{what}");
    }
    assert!(is_event_word("ci") && is_event_word("ci:push") && is_event_word("ci:pr"));
    assert!(!is_event_word("ci.yml") && !is_event_word("cipher") && !is_event_word("rust.yml"));
}

#[test]
fn an_event_word_picks_the_files_the_event_starts_and_a_file_name_is_the_file() {
    let root = checkout("choose", &[(".github/workflows/push.yml", &workflow("push", &["echo a"])), (".github/workflows/pr.yml", &workflow("pull_request", &["echo b"]))]);
    let names = |chosen: &Chosen| chosen.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    let push = choose("ci:push", Some(&root)).unwrap();
    assert_eq!(names(&push), ["push.yml"]);
    assert!(push.notes.iter().any(|n| n.contains("pr.yml: not started by push")), "{:?}", push.notes);
    assert_eq!(push.event.as_ref().map(|e| e.name.as_str()), Some("push"));
    assert_eq!(names(&choose("ci", Some(&root)).unwrap()), ["push.yml"], "a bare ci is ci:push");
    assert_eq!(names(&choose("ci:pr", Some(&root)).unwrap()), ["pr.yml"]);
    let none = choose("ci:schedule", Some(&root)).unwrap_err();
    assert!(none.contains("ci:schedule starts no workflow file here") && none.contains("push.yml: not started by schedule"), "{none}");
    assert!(choose("ci:Push!", Some(&root)).unwrap_err().contains("an event is named like"));
    let file = choose("some/dir/x.yml", None).unwrap();
    assert_eq!((file.files, file.event.is_none(), file.notes.len()), (vec![PathBuf::from("some/dir/x.yml")], true, 0));
}

#[test]
fn the_lock_files_of_a_checkout_come_in_the_order_of_their_names_and_the_build_folders_stay_out() {
    let root = checkout(
        "locks",
        &[
            ("Cargo.lock", LOCK),
            ("libs/a/Cargo.lock", LOCK),
            ("libs/a/Cargo.toml", "x"),
            ("target/debug/Cargo.lock", LOCK),
            ("node_modules/p/Cargo.lock", LOCK),
            (".git/Cargo.lock", LOCK),
            ("a/b/c/d/Cargo.lock", LOCK),
            ("a/b/c/d/e/Cargo.lock", LOCK),
        ],
    );
    let shown: Vec<String> = lock_files(&root).iter().map(|p| p.strip_prefix(&root).unwrap().display().to_string()).collect();
    assert_eq!(shown, ["Cargo.lock", "a/b/c/d/Cargo.lock", "libs/a/Cargo.lock"], "four folders deep is read, five is not");
    assert!(lock_files(&root.join("libs/a/Cargo.toml")).is_empty(), "a file is no folder");
}

#[test]
fn the_jobs_of_a_push_name_their_ecosystems_their_crates_and_their_tools() {
    let steps = ["cargo build --release && sort list.txt", "go test ./...", "git status"];
    let root = checkout("walk", &[(".github/workflows/ci.yml", &workflow("push", &steps)), ("Cargo.lock", LOCK), ("libs/b/Cargo.lock", "[[package]]\nname = \"itoa\"\nversion = \"1.0.0\"\n")]);
    let needs = needs_of(&root, "ci:push");
    assert_eq!(needs.ecosystems, BTreeSet::from(["go".to_string(), "rust".to_string()]));
    assert_eq!(needs.files.len(), 1);
    assert_eq!(needs.locks, ["Cargo.lock", "libs/b/Cargo.lock"]);
    assert_eq!(needs.pairs, BTreeSet::from([("serde".to_string(), "1.0.1".to_string()), ("serde_json".to_string(), "2.0.0".to_string()), ("itoa".to_string(), "1.0.0".to_string())]));
    for tool in ["cargo", "coreutils", "git"] {
        assert!(needs.tools.contains(tool), "{tool}: {:?}", needs.tools);
    }
    assert!(!needs.tools.contains("go"), "go has no tool in the list: {:?}", needs.tools);
    assert_eq!(needs.wanted(), Wanted::Targets { pairs: needs.pairs.clone(), whole: BTreeSet::from(["go".to_string()]) });
    let lines = needs.lines("ci:push");
    assert!(lines[0].starts_with("pull: ci:push reads 1 workflow file; the jobs make entries of the ecosystems go, rust; 2 Cargo.lock files name 3 crates; "), "{}", lines[0]);
    assert!(lines[0].ends_with(" tools of the tool store"), "{}", lines[0]);
}

#[test]
fn a_workflow_file_is_read_by_its_name_and_a_job_that_builds_rust_reads_the_locks_of_the_checkout() {
    let text = workflow("push", &["cargo test"]);
    let root = checkout("file", &[(".github/workflows/ci.yml", &text), ("Cargo.lock", LOCK)]);
    let chosen = choose(root.join(".github/workflows/ci.yml").to_str().unwrap(), None).unwrap();
    let needs = walk(&chosen, &sample(), &mut Closed("none".to_string())).unwrap();
    assert_eq!((needs.ecosystems.len(), needs.locks.len(), needs.pairs.len()), (1, 1, 2));
    assert!(needs.ecosystems.contains("rust"));
}

#[test]
fn a_rust_job_in_a_checkout_that_lacks_a_usable_lock_file_says_so() {
    let text = workflow("push", &["cargo build"]);
    let bare = checkout("bare", &[(".github/workflows/ci.yml", &text)]);
    let needs = needs_of(&bare, "ci:push");
    assert!(needs.pairs.is_empty() && needs.locks.is_empty());
    assert!(needs.notes.iter().any(|n| n.contains("holds no Cargo.lock")), "{:?}", needs.notes);
    let broken = checkout("broken", &[(".github/workflows/ci.yml", &text), ("Cargo.lock", "this is = = no toml"), ("libs/c/Cargo.lock", LOCK)]);
    let needs = needs_of(&broken, "ci:push");
    assert_eq!(needs.locks, ["libs/c/Cargo.lock"]);
    assert!(needs.notes.iter().any(|n| n.starts_with("Cargo.lock: ") && n.contains("no TOML")), "{:?}", needs.notes);
}

#[test]
fn jobs_that_make_no_entries_read_no_lock_file_and_name_no_entry_of_the_cache() {
    let root = checkout("plain", &[(".github/workflows/ci.yml", &workflow("push", &["echo hello"])), ("Cargo.lock", LOCK)]);
    let needs = needs_of(&root, "ci:push");
    assert!(needs.ecosystems.is_empty() && needs.locks.is_empty() && needs.pairs.is_empty());
    assert_eq!(needs.wanted(), Wanted::Targets { pairs: BTreeSet::new(), whole: BTreeSet::new() });
    assert!(needs.lines("ci:push")[0].contains("the ecosystems none; 0 Cargo.lock files name 0 crates"), "{}", needs.lines("ci:push")[0]);
}

#[test]
fn a_dry_pull_names_the_tools_and_a_real_pull_brings_them() {
    assert_eq!(bring_tools(&Needs::default(), false, &|_| panic!("no tool is asked for")), Tools::NoneNamed);
    let needs = Needs { tools: BTreeSet::from(["cargo".to_string(), "coreutils".to_string()]), ..Needs::default() };
    let names = vec!["cargo".to_string(), "coreutils".to_string()];
    let dry = bring_tools(&needs, true, &|_| panic!("a dry pull brings no tool"));
    assert_eq!((&dry, dry.code()), (&Tools::WouldCome(names.clone()), 0));
    assert_eq!(dry.line().as_deref(), Some("pull (dry): the tool store would give 2 tools: cargo, coreutils"));
    let here = bring_tools(&needs, false, &|names| {
        assert_eq!(names, ["cargo", "coreutils"]);
        Ok(4)
    });
    assert_eq!((&here, here.code()), (&Tools::Here { names: names.clone(), ready: 4 }, 0));
    assert_eq!(here.line().as_deref(), Some("pull: 4 tools of the tool store are on this machine: cargo, coreutils"));
    let missing = bring_tools(&needs, false, &|_| Err("the tool store gave no answer".to_string()));
    assert_eq!(missing.code(), 1, "a target whose tools are missing is not ready");
    assert_eq!(missing.line().as_deref(), Some("pull: the tools cargo, coreutils were not brought: the tool store gave no answer"));
}
