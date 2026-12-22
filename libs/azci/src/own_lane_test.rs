//! The own lane: who may use it, the place of a job from one commit to the next, a command and what ends it.
#![cfg(unix)]

use super::*;
use crate::scratch::{Held, Scratch};

const REPO: &str = "alice/shop";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-own-lane-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    private::make_folder(&folder).unwrap();
    Scratch::new(folder.canonicalize().unwrap())
}

fn in_git(dir: &Path, args: &[&str]) -> String {
    let who = ["-c", "user.name=a", "-c", "user.email=a@localhost", "-c", "commit.gpgsign=false"];
    git_line(dir, &who.iter().chain(args).copied().collect::<Vec<_>>()).unwrap()
}

/// A repository with one commit and the origin `REPO`.
fn repository(base: &Path) -> PathBuf {
    let dir = base.join("repo");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/one"), "1").unwrap();
    fs::write(dir.join("src/two"), "2").unwrap();
    fs::write(dir.join(".gitignore"), "target/\nout/\n").unwrap();
    in_git(&dir, &["init", "-q", "-b", "master"]);
    in_git(&dir, &["remote", "add", "origin", &format!("https://github.com/{REPO}")]);
    commit(&dir);
    dir
}

fn commit(dir: &Path) -> String {
    in_git(dir, &["add", "-A"]);
    in_git(dir, &["commit", "-q", "-m", "x"]);
    head_of(dir).unwrap()
}

fn allow(root: &Path) {
    native_linux::write(root, &native_linux::List { repos: vec![REPO.to_string()], ..Default::default() }).unwrap();
}

fn take(base: &Path, repo: &Path, sha: &str) -> Result<Place, String> {
    Place::take(base, repo, REPO, sha, "build", Duration::ZERO, &|| false, &mut |_| {})
}

#[test]
fn a_repository_runs_natively_only_when_it_is_on_the_list_also_from_a_linked_worktree() {
    let base = folder("list");
    let repo = repository(&base);
    let why = admitted(&base, &repo).unwrap_err();
    assert!(why.contains("azci native allow repo alice/shop"), "{why}");
    allow(&base);
    assert_eq!(admitted(&base, &repo).unwrap(), REPO);
    assert_eq!(admitted(&base, &repo.join("src")).unwrap(), REPO);
    let linked = base.join("linked");
    in_git(&repo, &["worktree", "add", "-q", "--detach", linked.to_str().unwrap()]);
    assert_eq!(admitted(&base, &linked).unwrap(), REPO);
    // another repository of the same owner is another line
    in_git(&repo, &["remote", "set-url", "origin", "https://github.com/alice/other"]);
    assert!(admitted(&base, &repo).unwrap_err().contains("alice/other"));
    // a name that only looks like it: another host
    in_git(&repo, &["remote", "set-url", "origin", "https://example.org/alice/shop"]);
    assert!(admitted(&base, &repo).is_err());
}

#[test]
fn the_list_keeps_its_repositories_and_takes_no_other_text_for_one() {
    let list = native_linux::List { repos: vec![REPO.to_string(), "bob/x.y-z_1".to_string()], ..Default::default() };
    assert_eq!(native_linux::List::parse(&list.to_text()), list);
    for bad in ["alice", "alice/", "/shop", "alice/shop/more", "a b/c", "../x", "alice/..", "-a/b"] {
        assert!(native_linux::valid_repo(bad).is_err(), "{bad}");
    }
    assert_eq!(native_linux::valid_repo("Alice/Shop").unwrap(), REPO);
}

#[test]
fn a_pull_request_never_runs_here() {
    assert!(takes_event(Some("push"), Some("refs/heads/master")).is_ok());
    assert!(takes_event(None, None).is_ok());
    assert!(takes_event(Some("pull_request"), None).is_err());
    assert!(takes_event(Some("pull_request_target"), None).is_err());
    assert!(takes_event(Some("push"), Some("refs/pull/7/merge")).is_err());
}

#[test]
fn a_place_goes_to_the_next_commit_and_keeps_only_what_a_build_tool_marked() {
    let base = folder("place");
    let repo = repository(&base);
    let first = head_of(&repo).unwrap();
    let place = take(&base, &repo, &first).unwrap();
    let dir = place.dir.clone();
    assert_eq!(fs::read_to_string(dir.join("src/one")).unwrap(), "1");
    let old = fs::metadata(dir.join("src/two")).unwrap().modified().unwrap();
    // what a job leaves: cargo's folder, an ignored folder without the mark, a file, a link out of the place, a changed and a removed source
    fs::create_dir_all(dir.join("target/debug")).unwrap();
    fs::write(dir.join("target/CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
    fs::write(dir.join("target/debug/lib"), "built").unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    fs::write(dir.join("out/old"), "x").unwrap();
    fs::write(dir.join("left"), "x").unwrap();
    std::os::unix::fs::symlink(&repo, dir.join("away")).unwrap();
    fs::write(dir.join("src/one"), "changed by a job").unwrap();
    drop(place);

    fs::write(repo.join("src/one"), "new").unwrap();
    let second = commit(&repo);
    let place = take(&base, &repo, &second).unwrap();
    assert_eq!(head_of(&dir).unwrap(), second);
    assert_eq!(fs::read_to_string(dir.join("src/one")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dir.join("target/debug/lib")).unwrap(), "built");
    // a file that the commit did not change keeps its time: cargo does not compile it again
    assert_eq!(fs::metadata(dir.join("src/two")).unwrap().modified().unwrap(), old);
    for gone in ["out", "left", "away"] {
        assert!(fs::symlink_metadata(dir.join(gone)).is_err(), "{gone}");
    }
    assert!(repo.join("src/two").is_file(), "the folder behind the link stays");
    drop(place);
    assert!(take(&base, &repo, "master").is_err());
    assert!(take(&base, &repo, &"0".repeat(40)).is_err());
}

#[test]
fn a_place_holds_one_job_and_the_next_one_says_that_it_waits() {
    let base = folder("turns");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let held = take(&base, &repo, &sha).unwrap();
    let mut said = Vec::new();
    let why = Place::take(&base, &repo, REPO, &sha, "build", Duration::ZERO, &|| false, &mut |line| said.push(line.to_string())).unwrap_err();
    assert!(why.contains("not free"), "{why}");
    assert!(said.iter().any(|line| line.contains("waits")), "{said:?}");
    // another name is another place
    let other = Place::take(&base, &repo, REPO, &sha, "gates", Duration::ZERO, &|| false, &mut |_| {}).unwrap();
    assert_ne!(other.dir, held.dir);
    drop(held);
    assert!(take(&base, &repo, &sha).is_ok());
}

#[test]
fn a_job_names_its_place_and_a_name_that_leads_out_of_the_folder_is_refused() {
    let named = |name: &str| place_of(&[(PLACE_VARIABLE.to_string(), name.to_string())]);
    assert_eq!(place_of(&[]).unwrap(), "build");
    assert_eq!(named("gates").unwrap(), "gates");
    for bad in ["", "..", "a/b", "a b", "a.lock"] {
        assert!(named(bad).is_err(), "{bad}");
    }
}

#[test]
fn several_words_stay_the_words_of_one_program() {
    let line = |words: &[&str]| command_of(&words.iter().map(|word| (*word).to_string()).collect::<Vec<_>>());
    assert_eq!(line(&["cd x && cargo test"]), "cd x && cargo test");
    assert_eq!(line(&["cargo", "test", "-p", "a=b"]), "cargo test -p a=b");
    // joined by blanks this would run `bash -c false` and then `true`: a red check that reads as green
    assert_eq!(line(&["bash", "-c", "false && true"]), "bash -c 'false && true'");
    assert_eq!(line(&["echo", ""]), "echo ''");
}

fn command(base: &Path, folder: &Path, text: &str) -> (Store, Job) {
    let store = Store { root: base.to_path_buf() };
    let job = runner::prepare(&store, &Spec { command: text.to_string(), ..Spec::default() }, |_| Ok(())).unwrap();
    note_command(&job, folder).unwrap();
    (store, job)
}

#[test]
fn a_command_runs_in_the_folder_of_the_caller_and_ends_with_the_code_of_bash() {
    let base = folder("command");
    let repo = repository(&base);
    allow(&base);
    let (store, job) = command(&base, &repo.join("src"), "A=5 && pwd | cat && echo \"a is $A\" && exit 10");
    assert!(is_command(&job));
    assert_eq!(supervise(&store, &job), (Status::Failed, Some(10), None));
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains(repo.join("src").to_str().unwrap()) && log.contains("a is 5"), "{log}");
    let (store, job) = command(&base, &repo, "true");
    assert_eq!(supervise(&store, &job), (Status::Passed, Some(0), None));
    // off the list again: nothing runs
    native_linux::write(&base, &native_linux::List::default()).unwrap();
    let (store, job) = command(&base, &repo, "touch ran");
    assert_eq!(supervise(&store, &job).1, Some(127));
    assert!(!repo.join("ran").exists());
}

#[test]
fn a_cancelled_command_ends_with_everything_it_started() {
    let base = folder("cancel");
    let repo = repository(&base);
    allow(&base);
    let (store, job) = command(&base, &repo, "sh -c 'echo $$ > inner; exec sleep 300' & echo $$ > outer; sleep 300");
    let running = job.clone();
    let began = Instant::now();
    let watch = std::thread::spawn(move || supervise(&store, &running));
    while !(repo.join("inner").is_file() && repo.join("outer").is_file() && job.dir.join(GROUP_FILE).is_file()) {
        assert!(began.elapsed() < Duration::from_secs(20), "it did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    job.request_cancel().unwrap();
    assert_eq!(watch.join().unwrap().0, Status::Cancelled);
    assert!(began.elapsed() < Duration::from_secs(60));
    assert!(!job.dir.join(GROUP_FILE).exists());
    let inner = fs::read_to_string(repo.join("inner")).unwrap();
    let alive = || Command::new("kill").args(["-0", inner.trim()]).stderr(Stdio::null()).status().unwrap().success();
    let until = Instant::now() + Duration::from_secs(10);
    while alive() {
        assert!(Instant::now() < until, "the inner process still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn what_a_command_leaves_running_ends_with_it() {
    let base = folder("left");
    let job = Held::new(Store { root: base.to_path_buf() }.create(&Spec::default()).unwrap(), Scratch::new(base.join("none")));
    let mut bash = Command::new("bash");
    bash.args(["-c", "sleep 300 > /dev/null 2>&1 & echo $! > pid"]).current_dir(&*base);
    assert_eq!(run_noted(&job, &mut bash, Duration::from_secs(30)).unwrap(), Ended::Code(0));
    let pid = fs::read_to_string(base.join("pid")).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success() {
        assert!(Instant::now() < until, "it still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_service_finds_cargo_and_a_step_gets_the_paths_of_its_place() {
    let base = folder("variables");
    assert_eq!(with_cargo("/usr/bin", Some(base.join("not-there"))), "/usr/bin");
    let bin = base.to_path_buf();
    assert_eq!(with_cargo("/usr/bin", Some(bin.clone())), format!("{}:/usr/bin", bin.display()));
    assert_eq!(with_cargo(&format!("/usr/bin:{}", bin.display()), Some(bin.clone())), format!("/usr/bin:{}", bin.display()));
    // the folders of the programs that an action asked for come first
    let merged = merged(vec![("PATH".to_string(), "/usr/bin".to_string()), ("A".to_string(), "1".to_string())], &[("A".to_string(), "2".to_string())], &[PathBuf::from("/node/bin")]);
    let path = &merged.iter().find(|(name, _)| name == "PATH").unwrap().1;
    assert!(path.starts_with("/node/bin:") && path.ends_with("/usr/bin"), "{path}");
    assert_eq!(merged.iter().filter(|(name, _)| name == "A").map(|(_, value)| value.as_str()).collect::<Vec<_>>(), ["2"]);
    let repo = repository(&base);
    let variables = job_variables(&repo, &base.join("tmp"));
    let value = |name: &str| variables.iter().find(|(there, _)| there == name).map(|(_, value)| value.clone()).unwrap_or_default();
    assert_eq!(value("GITHUB_WORKSPACE"), repo.display().to_string());
    assert_eq!(value("GITHUB_SHA"), head_of(&repo).unwrap());
    assert_eq!(value("RUNNER_TEMP"), base.join("tmp").display().to_string());
    // two jobs beside each other never write into one file
    assert!(Path::new(&value("GITHUB_STEP_SUMMARY")).starts_with(base.join("tmp")));
    assert!(variables.iter().all(|(name, _)| name != "GITHUB_ENV" && name != "GITHUB_OUTPUT"));
}

#[test]
fn the_compilers_of_a_job_go_through_the_cache_and_say_so_in_a_log_of_the_job() {
    let log = Path::new("/jobs/x/rustc-cache.log");
    let variables = cache_variables(log);
    let value = |name: &str| variables.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str());
    assert_eq!(value("RUSTC_WRAPPER"), std::env::current_exe().unwrap().to_str());
    assert_eq!((value("AZCI_CACHE_PRIMARY"), value("AZCI_CACHE_TESTS"), value("AZCI_CACHE_LOG")), (Some("1"), Some("0"), log.to_str()));
}

#[test]
fn build_folders_over_their_limit_are_made_anew_and_a_file_with_two_names_counts_once() {
    let base = folder("limit");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let target = place.dir.join("target");
    fs::create_dir_all(target.join("debug")).unwrap();
    fs::write(target.join("CACHEDIR.TAG"), "x").unwrap();
    fs::write(target.join("debug/lib"), vec![0u8; 1000]).unwrap();
    fs::hard_link(target.join("debug/lib"), target.join("debug/again")).unwrap();
    assert_eq!(bytes_of(&target), 1001);
    let source = Source::of(&repo, &sha).unwrap();
    let mut said = Vec::new();
    prepare(&place.dir, &source, &sha, 1001, &mut |line| said.push(line.to_string())).unwrap();
    assert!(target.join("debug/lib").is_file() && said.last().unwrap().contains("target"), "{said:?}");
    prepare(&place.dir, &source, &sha, 1000, &mut |line| said.push(line.to_string())).unwrap();
    assert!(!target.exists() && place.dir.join("src/one").is_file(), "{said:?}");
}

#[test]
fn a_job_that_is_cancelled_while_it_waits_for_its_place_ends() {
    let base = folder("wait");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let _held = take(&base, &repo, &sha).unwrap();
    let why = Place::take(&base, &repo, REPO, &sha, "build", Duration::from_secs(600), &|| true, &mut |_| {}).unwrap_err();
    assert!(why.contains("cancelled"), "{why}");
}

#[test]
fn a_watcher_of_another_remote_needs_that_repository_on_the_list() {
    let base = folder("remote");
    let repo = repository(&base);
    allow(&base);
    in_git(&repo, &["remote", "add", "fork", "https://github.com/mallory/shop"]);
    assert_eq!(admitted_from(&base, &repo, "origin").unwrap(), REPO);
    let why = admitted_from(&base, &repo, "fork").unwrap_err();
    assert!(why.contains("mallory/shop"), "{why}");
    assert!(admitted_from(&base, &repo, "--all").is_err());
}

#[test]
fn a_commit_that_is_here_from_a_pull_request_or_another_remote_only_is_refused_under_every_name() {
    let base = folder("foreign");
    let repo = repository(&base);
    let own = head_of(&repo).unwrap();
    in_git(&repo, &["checkout", "-q", "--detach"]);
    fs::write(repo.join("src/one"), "by a stranger").unwrap();
    let theirs = commit(&repo);
    in_git(&repo, &["checkout", "-q", "master"]);
    // nothing names it: the person made it here
    own_commit(&repo, &theirs).unwrap();
    for name in ["refs/pull/7/head", "refs/remotes/bob/master", "refs/remotes/origin/pr/7", "refs/azci/watch/pull%2F7%2Fhead"] {
        in_git(&repo, &["update-ref", name, &theirs]);
        assert!(own_commit(&repo, &theirs).unwrap_err().contains(name), "{name}");
        own_commit(&repo, &own).unwrap();
        in_git(&repo, &["update-ref", "-d", name]);
    }
    // fetched without a name
    fs::write(repo.join(".git/FETCH_HEAD"), format!("{theirs}\t\t'refs/pull/7/head' of https://github.com/alice/shop\n")).unwrap();
    assert!(own_commit(&repo, &theirs).unwrap_err().contains("pull request"));
    fs::remove_file(repo.join(".git/FETCH_HEAD")).unwrap();
    // merged: it is a commit of the repository now
    in_git(&repo, &["update-ref", "refs/pull/7/head", &theirs]);
    in_git(&repo, &["update-ref", "refs/remotes/origin/master", &theirs]);
    own_commit(&repo, &theirs).unwrap();
}

#[test]
fn the_next_job_of_a_place_obeys_nothing_that_the_one_before_set() {
    let base = folder("settings");
    let repo = repository(&base);
    let first = head_of(&repo).unwrap();
    let place = take(&base, &repo, &first).unwrap();
    let dir = place.dir.clone();
    // a hook, a part of the files only, another work tree, a file that git is told not to look at
    let elsewhere = base.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(dir.join(".git/hooks")).unwrap();
    let hook = dir.join(".git/hooks/post-checkout");
    fs::write(&hook, format!("#!/bin/sh\ntouch {}/hooked\n", base.display())).unwrap();
    fs::set_permissions(&hook, <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
    in_git(&dir, &["update-index", "--assume-unchanged", "src/two"]);
    in_git(&dir, &["sparse-checkout", "set", "nothing"]);
    in_git(&dir, &["config", "core.worktree", elsewhere.to_str().unwrap()]);
    drop(place);
    fs::write(repo.join("src/two"), "new").unwrap();
    let second = commit(&repo);
    let _place = take(&base, &repo, &second).unwrap();
    assert_eq!((fs::read_to_string(dir.join("src/one")).unwrap(), fs::read_to_string(dir.join("src/two")).unwrap()), ("1".to_string(), "new".to_string()));
    assert!(!base.join("hooked").exists() && fs::read_dir(&elsewhere).unwrap().next().is_none());
}

#[test]
fn a_place_that_a_job_locked_or_filled_with_odd_names_serves_the_next_one() {
    use std::os::unix::fs::PermissionsExt;
    let base = folder("odd");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let dir = place.dir.clone();
    fs::create_dir_all(dir.join("out/deep")).unwrap();
    fs::write(dir.join("out/deep/file"), "x").unwrap();
    fs::set_permissions(dir.join("out/deep"), fs::Permissions::from_mode(0o500)).unwrap();
    // a name that is no text: Linux takes it
    let odd = dir.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"odd\xff"));
    let made = fs::write(&odd, "x").is_ok();
    fs::write(dir.join(".git/index"), "no index").unwrap();
    drop(place);
    let _place = take(&base, &repo, &sha).unwrap();
    assert!(!dir.join("out").exists() && !(made && odd.exists()));
    assert_eq!(fs::read_to_string(dir.join("src/one")).unwrap(), "1");
}

#[test]
fn a_place_that_is_a_link_is_refused_and_what_is_behind_it_stays() {
    let base = folder("link");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let work = base.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("mine"), "hours of work").unwrap();
    let folder = base.join(PLACES).join(REPO.replace('/', "--"));
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(&work, folder.join("build")).unwrap();
    assert!(take(&base, &repo, &sha).unwrap_err().contains("link"));
    assert_eq!(fs::read_to_string(work.join("mine")).unwrap(), "hours of work");
}

#[test]
fn the_print_of_a_commit_is_of_the_commit_and_not_of_what_is_staged() {
    let base = folder("print");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let digest = |tree: crate::ci_cache::Tree| tree.digest_for("x.yml", &crate::ci_cache::Reads::Whole);
    let clean = digest(crate::ci_cache::Tree::of_commit(&repo, &sha).unwrap());
    fs::write(repo.join("src/one"), "broken").unwrap();
    in_git(&repo, &["add", "-A"]);
    assert_eq!(clean, digest(crate::ci_cache::Tree::of_commit(&repo, &sha).unwrap()));
    let next = commit(&repo);
    assert_ne!(clean, digest(crate::ci_cache::Tree::of_commit(&repo, &next).unwrap()));
    // the mode of a file, and a workflow file that is not the one of the job
    fs::write(repo.join("src/one"), "1").unwrap();
    fs::set_permissions(repo.join("src/two"), <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
    let mode = commit(&repo);
    assert_ne!(clean, digest(crate::ci_cache::Tree::of_commit(&repo, &mode).unwrap()));
    fs::create_dir_all(repo.join(".github/workflows")).unwrap();
    fs::write(repo.join(".github/workflows/other.yml"), "on: push").unwrap();
    let other = commit(&repo);
    assert_ne!(digest(crate::ci_cache::Tree::of_commit(&repo, &mode).unwrap()), digest(crate::ci_cache::Tree::of_commit(&repo, &other).unwrap()));
}

#[test]
fn a_job_with_services_or_a_container_does_not_run_without_them() {
    let read = |text: &str| crate::workflow::read(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n{text}    steps:\n      - run: 'true'\n"), "x.yml", &crate::workflow::Options::default()).unwrap();
    let why = |text: &str| unmet(&read(text).jobs[0]);
    assert_eq!(why(""), None);
    assert!(why("    services:\n      db: { image: postgres }\n").unwrap().contains("services:"));
    assert!(why("    container: alpine\n").unwrap().contains("container:"));
}

#[test]
fn a_native_job_gives_way_to_the_machine_unless_the_machine_says_less() {
    assert_eq!([None, Some("0"), Some(" 5 "), Some("20"), Some("-5"), Some("x")].map(rank), [19, 0, 5, 19, 19, 19]);
}

#[test]
fn a_place_whose_git_folder_became_a_link_is_made_anew_and_the_other_repository_stays() {
    let base = folder("git-link");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let dir = place.dir.clone();
    let other = base.join("other");
    fs::create_dir_all(&other).unwrap();
    in_git(&other, &["init", "-q", "-b", "work"]);
    fs::write(other.join(".git/hooks/mine"), "x").unwrap();
    let settings = fs::read_to_string(other.join(".git/config")).unwrap();
    fs::remove_dir_all(dir.join(".git")).unwrap();
    std::os::unix::fs::symlink(other.join(".git"), dir.join(".git")).unwrap();
    drop(place);
    let _place = take(&base, &repo, &sha).unwrap();
    assert!(fs::symlink_metadata(dir.join(".git")).unwrap().is_dir());
    assert!(other.join(".git/hooks/mine").is_file());
    assert_eq!(fs::read_to_string(other.join(".git/config")).unwrap(), settings);
}

#[test]
fn a_commit_that_the_clone_does_not_have_costs_no_warm_place() {
    let base = folder("warm");
    let repo = repository(&base);
    let sha = head_of(&repo).unwrap();
    let place = take(&base, &repo, &sha).unwrap();
    let mark = place.dir.join("target/CACHEDIR.TAG");
    fs::create_dir_all(mark.parent().unwrap()).unwrap();
    fs::write(&mark, "x").unwrap();
    drop(place);
    assert!(take(&base, &repo, &"1".repeat(40)).unwrap_err().contains("has no commit"));
    assert!(mark.is_file());
}
