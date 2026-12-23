use super::*;
use crate::scratch::Scratch;

/// A repository with these files, by their path in it.
fn repository(name: &str, files: &[(&str, &str)]) -> Scratch {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests");
    let root = Scratch::new(folder.join(format!("workflows-view-{name}-{}-{}", std::process::id(), crate::clock::now_ns())));
    fs::create_dir_all(root.join(".github/workflows")).expect("the folder of the workflows");
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
        fs::write(path, text).expect("a file");
    }
    root
}

const CI: &str = "name: Build and test
on: [push, pull_request]
jobs:
  publish:
    name: Put it online
    needs: [test, mac]
    runs-on: ubuntu-latest
    steps:
      - run: gh release create v1 notes.md
  test:
    name: Test
    needs: lint
    runs-on: ubuntu-latest
    strategy:
      matrix:
        part: [cart, search]
    steps:
      - uses: actions/checkout@v4
      - name: Sort the orders
        run: sort orders.txt
  lint:
    runs-on: ubuntu-latest
    steps:
      - run: grep -r TODO texts
  mac:
    needs: lint
    runs-on: macos-latest
    steps:
      - run: xcodebuild -scheme Shop
";

fn flow(file: &FileRow) -> &Flow {
    match &file.read {
        Read::Flow(flow) => flow,
        Read::Broken(why) => panic!("{}: {why}", file.file),
    }
}

#[test]
fn a_repository_shows_every_workflow_and_the_one_that_cannot_be_read() {
    let clock = "on:\n  schedule:\n    - cron: '0 3 * * *'\n  workflow_dispatch:\njobs:\n  report:\n    runs-on: ubuntu-latest\n    steps:\n      - run: wc -l orders.txt\n";
    let root = repository("all", &[(".github/workflows/ci.yml", CI), (".github/workflows/nightly.yaml", clock), (".github/workflows/release.yml", "on: push\njobs: \"half\n"), (".github/workflows/notes.txt", "no workflow")]);
    // a folder in the repository opens the repository
    fs::create_dir_all(root.join("src")).expect("a folder");
    for picked in [root.to_path_buf(), root.join("src")] {
        let Opened::Repository { root: open, files } = open(&picked) else { panic!("{} is a repository", picked.display()) };
        assert_eq!(open, root.to_path_buf());
        let names: Vec<&str> = files.iter().map(|file| file.file.as_str()).collect();
        assert_eq!(names, ["ci.yml", "nightly.yaml", "release.yml"]);
        assert_eq!((flow(&files[0]).name.as_str(), &flow(&files[0]).starts), ("Build and test", &vec![Start::Push, Start::PullRequest]));
        assert_eq!(flow(&files[1]).starts, [Start::Schedule, Start::ByHand]);
        let Read::Broken(why) = &files[2].read else { panic!("half a file was read") };
        assert!(!why.is_empty() && !why.contains(&*root.to_string_lossy()), "{why}");
    }
}

#[test]
fn the_jobs_stand_in_the_order_in_which_they_run_with_their_steps() {
    let root = repository("order", &[(".github/workflows/ci.yml", CI)]);
    let Opened::File(file) = open(&root.join(".github/workflows/ci.yml")) else { panic!("a workflow file") };
    let jobs = &flow(&file).jobs;
    let keys: Vec<&str> = jobs.iter().map(|job| job.key.as_str()).collect();
    assert_eq!(keys, ["lint", "test", "mac", "publish"]);
    assert_eq!((jobs[1].times, jobs[1].after.as_slice()), (2, ["lint".to_string()].as_slice()));
    assert_eq!(jobs[1].steps, ["actions/checkout@v4", "Sort the orders"]);
    assert_eq!(jobs[3].after.len(), 2);
}

#[test]
fn what_is_no_workflow_says_why() {
    let root = repository("none", &[("docs/index.txt", "text"), ("docs/note.yml.txt", "text")]);
    let folder = root.join("docs");
    assert_eq!(open(&folder), Opened::Not(NotOpened::NoWorkflows));
    assert_eq!(open(&folder.join("index.txt")), Opened::Not(NotOpened::OtherFile));
    assert_eq!(open(&folder.join("gone")), Opened::Not(NotOpened::Gone));
}

#[test]
fn a_check_says_of_each_job_where_it_runs_and_asks_nobody() {
    let root = repository("check", &[(".github/workflows/ci.yml", CI)]);
    let path = root.join(".github/workflows/ci.yml");
    let judged = judge(&path, Sources::Kept);
    assert_eq!(flow(&judged.row).jobs.len(), 4);
    let Jobs::Placed(places) = judged.jobs else { panic!("{:?}", judged.jobs) };
    assert_eq!(places["lint"], Place::Here);
    assert!(matches!(&places["mac"], Place::OwnMachine(Why::Systems(all)) if *all == [Os::Mac]), "{:?}", places["mac"]);
    assert_ne!(places["publish"], Place::Here);

    fs::write(&path, "jobs: \"half").expect("the file");
    let judged = judge(&path, Sources::Kept);
    assert_eq!(judged.jobs, Jobs::Broken);
    assert!(matches!(judged.row.read, Read::Broken(_)));
}
