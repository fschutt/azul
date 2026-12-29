use std::{fs, process::Command};

use super::*;
use crate::scratch::Scratch;

fn git(at: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(at).args(["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn write(root: &Path, path: &str, text: &str) {
    fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    fs::write(root.join(path), text).unwrap();
}

fn flow(run: &str) -> String {
    format!("on: [push, pull_request]\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: {run}\n")
}

/// A repository whose branch `main` asks for one host, and a checkout of a change that asks for others.
fn repository(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-derive-{name}-{}", std::process::id())));
    let (store, work) = (root.join("store"), root.join("work"));
    fs::create_dir_all(&store).unwrap();
    fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["remote", "add", "origin", "https://github.com/acme/site.git"]);
    write(&work, ".github/workflows/ci.yml", &flow("bash scripts/get.sh"));
    write(&work, "scripts/get.sh", "#!/bin/bash\ncurl https://good.example.com/x\ngit fetch origin\nmake\n");
    write(&work, "Makefile", "all:\n\tcargo build\n");
    write(&work, "Cargo.lock", "version = 4\n");
    write(&work, "go.sum", "");
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "one"]);
    git(&work, &["checkout", "-q", "-b", "change"]);
    write(&work, "scripts/get.sh", "#!/bin/bash\ncurl https://evil.example.net/x\nmake\n");
    write(&work, "Makefile", "all:\n\tgo build ./...\n");
    write(&work, ".github/workflows/new.yml", &flow("curl https://new.example.net"));
    write(&work, ".npmrc", "registry=https://npm.example.net/\n");
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "two"]);
    (root, store, work)
}

fn hosts(derived: &Derived) -> Vec<&str> {
    derived.hosts.iter().map(|(_, host)| host.as_str()).collect::<BTreeSet<_>>().into_iter().collect()
}

/// The job `a` of a workflow file.
fn job(file: &str) -> Who {
    Who::Job { file: file.to_string(), job: "a".to_string() }
}

#[test]
fn a_run_opens_what_its_files_and_the_lock_files_name() {
    let (_root, store, work) = repository("own");
    git(&work, &["checkout", "-q", "main"]);
    let derived = of_run(&store, &work, &[], None);
    assert_eq!(hosts(&derived), ["github.com", "good.example.com", "index.crates.io", "static.crates.io"]);
    assert!(derived.first.starts_with("there is no azci.json, so the network is narrow: 4 hosts are open") && derived.notes.is_empty(), "{derived:?}");
    // one file of the run, and not the other
    git(&work, &["checkout", "-q", "change"]);
    let one = of_run(&store, &work, &[work.join(".github/workflows/new.yml")], None);
    assert_eq!(one.hosts, BTreeSet::from([(job("new.yml"), "new.example.net".to_string())]));
}

#[test]
fn a_host_that_one_job_names_stays_closed_for_the_others() {
    let (_root, store, work) = repository("jobs");
    let derived = of_run(&store, &work, &[], None);
    let mut rules = crate::azci_json::Rules { derived: derived.hosts.clone(), ..crate::azci_json::Rules::default() }.of_job(&job("new.yml"));
    assert!(rules.opens("new.example.net") && !rules.opens("evil.example.net"));
    // the hosts of all jobs, given to the rules of one: only its own come in
    rules.add_derived(derived.hosts.clone());
    assert!(!rules.opens("evil.example.net"));
    let mut other = crate::azci_json::Rules::default().of_job(&job("ci.yml"));
    other.add_derived(derived.hosts);
    assert!(other.opens("evil.example.net") && !other.opens("new.example.net"));
}

#[test]
fn a_pull_request_opens_what_the_branch_that_it_goes_to_names() {
    let (_root, store, work) = repository("pull");
    // the change says how files are written down, and nobody asks it
    write(&work, ".gitattributes", "* working-tree-encoding=UTF-16\n");
    let files = [work.join(".github/workflows/ci.yml"), PathBuf::from(".github/workflows/new.yml")];
    let at = RunRef::parse("refs/pull/7/merge").unwrap().between(Some("main"), Some("change")).unwrap();
    let derived = of_run(&store, &work, &files, Some(Some(&at)));
    assert_eq!(hosts(&derived), ["github.com", "good.example.com", "index.crates.io", "static.crates.io"], "{:?}", derived.notes);
    assert_eq!(fs::read_dir(store.join("ci-door")).unwrap().count(), 0, "the files of the branch are gone again");
    // which branch it goes to is not known, or there is no such one
    for at in [None, Some(RunRef::parse("refs/pull/7/merge").unwrap())] {
        let derived = of_run(&store, &work, &files, Some(at.as_ref()));
        assert!(derived.hosts.is_empty() && derived.first.starts_with("no host is open") && derived.first.contains("--base BRANCH"), "{derived:?}");
    }
}

/// The change writes `go build` into the Makefile, where `main` has `cargo build`. A run of the change itself gets the hosts of go. Its pull request gets
/// those of cargo, because the Makefile of `main` counts there.
#[test]
fn a_makefile_that_a_pull_request_changes_or_brings_opens_no_host() {
    let (_root, store, work) = repository("makefile");
    let files = [work.join(".github/workflows/ci.yml")];
    let (cargo, go) = ("index.crates.io", "proxy.golang.org");
    let own = of_run(&store, &work, &files, None);
    assert!(hosts(&own).contains(&go) && !hosts(&own).contains(&cargo), "{own:?}");
    let at = RunRef::parse("refs/pull/7/merge").unwrap().between(Some("main"), Some("change")).unwrap();
    let pull = || of_run(&store, &work, &files, Some(Some(&at)));
    assert!(hosts(&pull()).contains(&cargo) && !hosts(&pull()).contains(&go), "changed: {:?}", pull());
    // make takes a GNUmakefile before a Makefile, and `main` has none
    write(&work, "GNUmakefile", "all:\n\tgo build ./...\n");
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "three"]);
    assert!(hosts(&pull()).contains(&cargo) && !hosts(&pull()).contains(&go), "brought: {:?}", pull());
}

#[test]
fn a_command_opens_its_own_hosts_and_a_lock_file_opens_its_own_only_to_the_package_manager() {
    let (_root, _, work) = repository("command");
    assert_eq!(hosts(&of_command(&work, "curl -fsS \"https://a.example.com/x\" && echo '${{ no }}'")), ["a.example.com"]);
    assert_eq!(hosts(&of_command(&work, "cargo build")), ["index.crates.io", "static.crates.io"]);
}

#[test]
fn only_small_files_that_say_something_are_written_down() {
    for (mode, path, size, wanted) in [
        ("100644", ".github/workflows/a.yml", 9, true), ("100755", "tools/get", 9, true), ("100644", "tools/get", 9, false), ("120000", "a.sh", 9, false), ("100644", "a.sh", 2 << 20, false),
        ("100644", "x/package-lock.json", 9 << 20, true), ("100644", "Makefile", 9, true), ("100644", "web/package.json", 9, true), ("100644", "Makefile", 2 << 20, false), ("100644", "photo.png", 9, false),
    ] {
        assert_eq!(says_something(mode, path, size), wanted, "{path}");
    }
}
