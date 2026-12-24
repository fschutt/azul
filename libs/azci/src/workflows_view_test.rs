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
    needs: [test, lint]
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

/// The file judged by the list of the tools in this program: the one that this computer keeps can be older.
fn judge_kept(path: &Path) -> Judged {
    judge_by(path, Sources::Kept, &Stop::default(), || Catalogue::from_manifest(crate::runtime::MANIFEST, "tools.json"))
}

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
        let Opened::Repository { root: open, files, more_files: 0 } = open(&picked) else { panic!("{} is a repository", picked.display()) };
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
    assert_eq!(keys, ["lint", "test", "publish", "mac"]);
    assert_eq!((jobs[1].times, jobs[1].after.as_slice()), (2, ["lint".to_string()].as_slice()));
    assert_eq!(jobs[1].steps, ["uses actions/checkout", "Sort the orders"]);
    assert_eq!((jobs[1].name.as_str(), jobs[2].after.as_slice()), ("Test", ["lint".to_string(), "Test".to_string()].as_slice()));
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
    let judged = judge_kept(&path);
    assert_eq!(flow(&judged.row).jobs.len(), 4);
    let Jobs::Placed(places) = judged.jobs else { panic!("{:?}", judged.jobs) };
    assert_eq!(places["lint"], Place::Here);
    assert_eq!(places["mac"], Place::OwnMachine(Why::Needs(Cause::System(Os::Mac))));
    assert_eq!(places["publish"], Place::Part(vec!["step 1".to_string()]));

    fs::write(&path, "jobs: \"half").expect("the file");
    let judged = judge_kept(&path);
    assert_eq!(judged.jobs, Jobs::Broken);
    assert!(matches!(judged.row.read, Read::Broken(_)));
}

/// The places of the jobs of this workflow in a repository.
fn places(name: &str, text: &str) -> BTreeMap<String, Place> {
    let root = repository(name, &[(".github/workflows/ci.yml", text)]);
    match judge_kept(&root.join(".github/workflows/ci.yml")).jobs {
        Jobs::Placed(places) => places,
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn a_job_that_waits_for_one_that_does_not_run_here_is_left_out() {
    let job = |name: &str, more: &str| format!("  {name}:\n    runs-on: ubuntu-latest\n{more}    steps:\n      - run: sort a\n");
    let text = format!("on: push\njobs:\n  app:\n    name: Mac app\n    runs-on: macos-latest\n    steps:\n      - run: sort a\n{}{}{}", job("report", "    needs: app\n"), job("mail", "    needs: report\n"), job("last", "    needs: app\n    if: always()\n"));
    let places = places("waits", &text);
    assert_eq!(places["report"], Place::LeftOut(Left::Needs("Mac app".to_string())));
    assert_eq!(places["mail"], Place::LeftOut(Left::Needs("report".to_string())));
    assert_eq!(places["last"], Place::Here);
}

#[test]
fn a_file_that_would_fill_the_memory_is_refused_or_cut() {
    let steps = "      - run: sort a\n".repeat(1_000);
    let cells: Vec<String> = (0..256).map(|cell| cell.to_string()).collect();
    let jobs: String = (0..20).map(|job| format!("  job{job}:\n    runs-on: ubuntu-latest\n    strategy: {{matrix: {{cell: [{}]}}}}\n    steps:\n{steps}", cells.join(", "))).collect();
    let root = repository("large", &[(".github/workflows/ci.yml", &format!("on: push\njobs:\n{jobs}"))]);
    let Opened::File(file) = open(&root.join(".github/workflows/ci.yml")) else { panic!("a workflow file") };
    assert!(matches!(&file.read, Read::Broken(why) if why.contains("too large")), "{:?}", file.read);

    let many: String = (0..300).map(|job| format!("  job{job}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: {}\n", "x".repeat(5_000))).collect();
    let root = repository("many", &[(".github/workflows/ci.yml", &format!("on: push\njobs:\n{many}"))]);
    let path = root.join(".github/workflows/ci.yml");
    let Opened::File(file) = open(&path) else { panic!("a workflow file") };
    assert_eq!((flow(&file).jobs.len(), flow(&file).more_jobs), (MOST_ROWS, 100));
    let Jobs::Placed(places) = judge_kept(&path).jobs else { panic!("the jobs are placed") };
    assert!(format!("{:?}", places["job0"]).len() < 2 * LONGEST, "{:?}", places["job0"]);
}

#[test]
fn a_pattern_of_many_stars_and_a_file_in_no_repository_end() {
    let stars = format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/cache@v4\n        with:\n          path: x\n          key: ${{{{ hashFiles('{}') }}}}\n", "*".repeat(100_000));
    assert_eq!(places("stars", &stars).len(), 1);
    let root = repository("alone", &[]);
    fs::remove_dir_all(root.join(".github")).expect("no repository");
    fs::write(root.join("ci.yml"), CI).expect("a file");
    // the folder of the test is in the repository of azul: what is asked is only that it answers
    let Opened::File(file) = open(&root.join("ci.yml")) else { panic!("a workflow file") };
    assert_eq!(flow(&file).jobs.len(), 4);
}

#[cfg(unix)]
#[test]
fn azci_is_looked_for_where_it_is_installed_and_then_on_the_path() {
    let home = repository("program", &[("one/azci", "#!/bin/sh"), ("two/azci", "#!/bin/sh"), ("text/azci", "no program")]);
    let exe = |folder: &str| {
        crate::scratch::write_exe(&home.join(folder).join("azci"), "#!/bin/sh\n").expect("a program");
        Program::At(home.join(folder).join("azci"))
    };
    let (one, two) = (exe("one"), exe("two"));
    let find = |path: &str| {
        let path = path.replace('@', &home.to_string_lossy());
        program_in(None, &|name| match name {
            "HOME" => Some(home.as_os_str().to_owned()),
            "PATH" => Some(path.clone().into()),
            _ => None,
        })
    };
    assert_eq!(find("one:@/text:@/gone"), Program::NotInstalled, "a folder that is not named in full and a file that is no program are none");
    assert_eq!((find("@/text:@/one:@/two"), find("@/two:@/one")), (one, two));
    fs::create_dir_all(home.join(".local/bin")).expect("a folder");
    assert_eq!(exe(".local/bin"), find("@/one"));
    // the azci of the window's own package wins over every other one; a package without one changes nothing
    let packaged = |folder: &str| program_in(Some(&home.join(folder)), &|name| (name == "HOME").then(|| home.as_os_str().to_owned()));
    assert_eq!((packaged("two"), packaged("text")), (Program::At(home.join("two/azci")), find("")));
}

#[test]
fn pages_that_the_run_brings_online_itself_are_not_left_out() {
    let text = "on: push\njobs:\n  site:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sort a\n      - uses: actions/deploy-pages@v4\n";
    let workflow = crate::workflow::read(text, "ci.yml", &crate::workflow::Options::default()).expect("a workflow");
    let place = |pages: bool| here(&workflow, &workflow.jobs[0], &Listing::none().with_pages(pages));
    assert!(matches!(place(false), Place::Part(steps) if steps.len() == 1));
    assert_eq!(place(true), Place::Here);
}

#[test]
fn the_switch_for_the_results_is_there_for_a_repository_on_a_known_server_only() {
    let root = repository("results", &[]);
    let store = root.join("store");
    let git = |words: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&*root).args(words).status().expect("git").success(), "{words:?}");
    git(&["init", "-q", "-b", "main"]);
    assert_eq!(results_in(&store, &root), Ok(Results::NoServer));
    git(&["remote", "add", "origin", "https://git.example.org/acme/site"]);
    assert_eq!(results_in(&store, &root), Ok(Results::NoServer), "nobody knows what kind of server that is");
    git(&["remote", "set-url", "origin", "git@github.com:acme/site.git"]);
    let at = |switch| Ok(Results::At { host: "github.com".to_string(), switch });
    assert_eq!(results_in(&store, &root), at(Switch::Off));
    crate::azci_approve::Switches::of(&store, &root).expect("a list").switch_commit_status(Switch::On).expect("kept");
    assert_eq!(results_in(&store, &root), at(Switch::On));
}

#[cfg(all(feature = "mesh", unix))]
#[test]
fn the_button_signs_in_this_process_and_an_agent_presses_it_in_vain() {
    use crate::{agent::strict_from, approval::Holds, azci_approve::{native_lane, NotNative}, mesh::net::{approved::find_in, util::Home}};
    use azul_storage::key_file::NoKeyring;
    let root = repository("button", &[]);
    let store = Store::open_at(root.join("azci")).expect("a store");
    let node = store.root.join("node");
    let (name, text) = ("github.com/acme/site", r#"{"version": 1, "native": {}}"#);
    let shown = Proposal::first(name, Holds::Here, "main", &"a".repeat(40), Some(text)).expect("a proposal");
    let press = |who: &str| approve_by(&strict_from(&|name| (name == "AZCI_AGENT").then(|| who.to_string())), &store, &Home::for_signing(node.clone(), Arc::new(NoKeyring)), &shown);
    let kept = || find_in(&Home::at(node.clone()), name).expect("the approvals can be read");
    assert!(press("on").expect_err("an agent").contains("an agent opened this program"));
    assert!(kept().is_none() && !node.exists(), "not even a key was made for it");
    assert_eq!(press("off"), Ok(Approved::Yes { silent: Vec::new() }));
    // the azci of this computer finds it, with the key that the window made
    assert_eq!(kept().map(|approval| (approval.commit, approval.asks.len())), Some(("a".repeat(40), 1)));
    assert_eq!(native_lane("acme/site", &|name| find_in(&Home::at(node.clone()), name)), Ok(()));
    assert!(matches!(native_lane("acme/other", &|name| find_in(&Home::at(node.clone()), name)), Err(NotNative::Shut(_))));
    // what was shown is no longer what counts: it is not signed over that
    assert!(press("off").expect_err("it changed meanwhile").contains("meanwhile"));
}

#[test]
fn a_key_that_reads_as_the_job_of_a_called_file_is_refused() {
    let root = repository("key", &[(".github/workflows/ci.yml", "on: push\njobs:\n  \"a / b\":\n    runs-on: ubuntu-latest\n    steps:\n      - run: sort a\n")]);
    let Opened::File(file) = open(&root.join(".github/workflows/ci.yml")) else { panic!("a workflow file") };
    assert!(matches!(&file.read, Read::Broken(why) if why.contains("a / b")), "{:?}", file.read);
}

#[test]
fn a_computer_without_an_engine_has_the_door_of_the_one_that_a_run_fetches() {
    let root = repository("no-engine", &[]);
    let store = Store { root: root.join("no-store") };
    let pinned = std::env::var_os("AZCI_WASMER").is_none() && crate::runtime::target(std::env::consts::OS, std::env::consts::ARCH).is_some();
    if pinned {
        assert!(has_a_door(&store));
    }
    assert!(!store.root.exists(), "a look makes no store");
}
