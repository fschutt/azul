use std::{
    cell::RefCell,
    collections::BTreeSet,
};

use super::*;

#[test]
fn the_run_of_a_commit_starts_with_the_form_of_azci_run_that_main_takes() {
    let words = run_arguments("ci:push", "78a1e424", "yup-g96x-47p");
    assert_eq!(words, ["run", "ci:push", "--ref", "78a1e424", "--run", "yup-g96x-47p"]);
    assert_eq!(crate::removed_word(&words[0], &words[1..]), None, "the first word of a run is no word that answers with one line");
}

#[test]
fn the_removal_says_whether_a_service_was_there() {
    assert_eq!(removal_line("systemd user unit", "azci-watch-x", true), "removed the systemd user unit azci-watch-x");
    assert_eq!(removal_line("systemd user unit", "azci-watch-x", false), "no systemd user unit azci-watch-x is installed here");
}

fn sha(n: u8) -> String {
    std::iter::repeat_n(char::from_digit(u32::from(n), 16).unwrap(), 40).collect()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(ToString::to_string).collect()
}

#[derive(Default)]
struct FakeGit {
    refs: RefCell<BTreeMap<String, String>>,
    broken: RefCell<BTreeSet<String>>,
    down: RefCell<bool>,
}

impl FakeGit {
    fn set(&self, name: &str, commit: String) {
        self.refs.borrow_mut().insert(name.to_string(), commit);
    }
}

impl Git for FakeGit {
    fn ls_remote(&self, _remote: &str, _pull_requests: bool) -> Result<String, String> {
        if *self.down.borrow() {
            return Err("could not resolve host".to_string());
        }
        Ok(self.refs.borrow().iter().map(|(n, s)| format!("{s}\t{n}\n")).collect())
    }

    fn fetch(&self, _remote: &str, reference: &str) -> Result<String, String> {
        if self.broken.borrow().contains(reference) {
            return Err("fetch failed".to_string());
        }
        self.refs.borrow().get(reference).cloned().ok_or_else(|| "no such ref".to_string())
    }
}

#[derive(Default)]
struct FakeRuns {
    started: RefCell<Vec<(String, String)>>,
    going: RefCell<BTreeSet<Code>>,
    stopped: RefCell<Vec<Code>>,
}

fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

impl Runs for FakeRuns {
    fn start(&self, word: &str, commit: &str) -> Result<Code, String> {
        let run = c(self.started.borrow().len() as u64 + 1);
        self.started.borrow_mut().push((word.to_string(), commit.to_string()));
        self.going.borrow_mut().insert(run);
        Ok(run)
    }

    fn going(&self, run: Code) -> bool {
        self.going.borrow().contains(&run)
    }

    fn stop(&self, run: Code) {
        self.stopped.borrow_mut().push(run);
        self.going.borrow_mut().remove(&run);
    }
}

fn watch<'a>(git: &'a FakeGit, runs: &'a FakeRuns, word: &str) -> Watch<'a> {
    Watch { remote: "origin".to_string(), word: word.to_string(), git, runs }
}

#[test]
fn the_first_look_notes_what_is_there_and_starts_no_run() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    git.set("refs/heads/dev", sha(2));
    git.set("refs/tags/v1", sha(3));
    let mut state = State::default();
    let lines = look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(lines, ["origin: 2 branches are there; a new commit on one of them runs ci:push"]);
    assert!(runs.started.borrow().is_empty());
    assert_eq!(state.seen.as_ref().unwrap().len(), 2, "a tag is no branch");
}

#[test]
fn a_new_commit_is_run_once() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    let lines = look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(lines, [format!("refs/heads/main: {} is new, ci:push runs it as run {}", short(&sha(2)), c(1))]);
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), sha(2))]);
    // the same commit at the next look: no run
    assert!(look(&watch(&git, &runs, "ci:push"), &mut state).unwrap().is_empty());
    assert_eq!(runs.started.borrow().len(), 1, "once");
}

#[test]
fn a_newer_commit_stops_the_run_of_the_earlier_one() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    look(&w, &mut state).unwrap();
    git.set("refs/heads/main", sha(3));
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(runs.stopped.borrow().as_slice(), [c(1)]);
    assert_eq!(lines[0], format!("refs/heads/main: run {} of {} stopped, {} is newer", c(1), short(&sha(2)), short(&sha(3))));
    assert_eq!(runs.started.borrow().len(), 2);
    assert_eq!(state.active["refs/heads/main"], Active { sha: sha(3), run: c(2) });
}

#[test]
fn a_run_that_has_ended_is_not_stopped() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    look(&w, &mut state).unwrap();
    runs.going.borrow_mut().clear();
    git.set("refs/heads/main", sha(3));
    let lines = look(&w, &mut state).unwrap();
    assert!(runs.stopped.borrow().is_empty());
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[test]
fn a_branch_that_is_gone_stops_its_run() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    git.set("refs/heads/topic", sha(2));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.set("refs/heads/topic", sha(3));
    look(&w, &mut state).unwrap();
    git.refs.borrow_mut().remove("refs/heads/topic");
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines, [format!("refs/heads/topic: gone from origin, run {} stopped", c(1))]);
    assert!(!state.seen.as_ref().unwrap().contains_key("refs/heads/topic"));
}

#[test]
fn a_commit_that_could_not_be_fetched_is_tried_again() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    git.broken.borrow_mut().insert("refs/heads/main".to_string());
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines, ["refs/heads/main: fetch failed; looked at again next time"]);
    assert!(runs.started.borrow().is_empty());
    git.broken.borrow_mut().clear();
    look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), 1);
}

#[test]
fn a_remote_that_does_not_answer_says_what_to_try() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    *git.down.borrow_mut() = true;
    let why = look(&watch(&git, &runs, "ci:push"), &mut State::default()).unwrap_err();
    assert!(why.starts_with("origin: could not resolve host\nNext: check the remote with `git ls-remote origin`"), "{why}");
}

#[test]
fn ci_pr_follows_the_pull_requests_and_ci_push_the_branches() {
    let answer = format!("{}\trefs/pull/7/head\n{}\trefs/pull/7/merge\n{}\trefs/heads/main\n{}\trefs/pull//head\n{}\trefs/pull/x/head\n", sha(1), sha(2), sha(3), sha(4), sha(5));
    assert_eq!(parse_refs(&answer, true).keys().collect::<Vec<_>>(), ["refs/pull/7/head"]);
    assert_eq!(parse_refs(&answer, false).keys().collect::<Vec<_>>(), ["refs/heads/main"]);
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/pull/7/head", sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:pr");
    assert!(look(&w, &mut state).unwrap()[0].contains("1 pull requests"));
    git.set("refs/pull/7/head", sha(2));
    assert!(look(&w, &mut state).unwrap()[0].contains(&format!("ci:pr runs it as run {}", c(1))));
}

#[test]
fn another_event_is_not_followed_and_the_next_line_says_how_to_run_it() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    let why = look(&watch(&git, &runs, "ci:schedule"), &mut State::default()).unwrap_err();
    assert!(why.contains("follows ci:push and ci:pr, not schedule") && why.contains("Next: azci run ci:schedule"), "{why}");
}

#[test]
fn bad_lines_of_the_answer_are_left_out() {
    let answer = format!("short\trefs/heads/a\n{}\trefs/heads/\n{}refs/heads/b\n{}\trefs/heads/ok\n", sha(1), sha(2), sha(3));
    assert_eq!(parse_refs(&answer, false).keys().collect::<Vec<_>>(), ["refs/heads/ok"]);
}

#[test]
fn what_the_watcher_saw_survives_its_file() {
    let mut state = State::default();
    state.seen = Some(BTreeMap::from([("refs/heads/main".to_string(), sha(1))]));
    state.active.insert("refs/heads/main".to_string(), Active { sha: sha(1), run: c(9) });
    assert_eq!(State::parse(&state.to_text()), state);
    assert_eq!(State::parse("").seen, None, "no file: no first look yet");
    assert_eq!(State::parse("azci-watch 1\nlooked\n").seen, Some(BTreeMap::new()));
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-watch-state-{}/x.state", std::process::id()));
    state.save(&file).unwrap();
    assert_eq!(State::load(&file), state);
}

#[test]
fn the_arguments_default_to_origin_and_a_minute_and_cap_the_wait() {
    let (a, notes) = parse(&[]).unwrap();
    assert_eq!((a.word.as_str(), a.remote.as_str(), a.every), ("ci:push", "origin", 60));
    assert!(notes.is_empty());
    let (a, notes) = parse(&words("ci:pr --remote up --every 5 --parallel 3 --manifest m.json --once")).unwrap();
    assert_eq!((a.word.as_str(), a.remote.as_str(), a.every, a.once), ("ci:pr", "up", 10, true));
    assert_eq!(a.extra, ["--parallel", "3", "--manifest", "m.json"]);
    assert!(notes[0].contains("--every 5 is outside 10 to 86400 seconds: 10 is used"), "{notes:?}");
    assert_eq!(parse(&words("--every 999999")).unwrap().0.every, 86_400);
    for bad in ["--once --remove", "--every x", "--remote -x", "--remote", "ci:push ci:pr", "main", "--wat"] {
        assert!(parse(&words(bad)).is_err(), "{bad}");
    }
}

#[test]
fn the_service_runs_the_hidden_entry_in_the_folder_and_the_line_says_how_to_remove_it() {
    let store = Store { root: PathBuf::from("/home/me/.azci") };
    let (a, _) = parse(&words("ci:pr --remote up --parallel 2")).unwrap();
    let unit = unit_of(&a, Path::new("/home/me/proj"), Path::new("/usr/bin/azci"), &store, Path::new("/home/me/.azlin/ci"));
    assert_eq!(unit.name, "azci-watch-proj-up-ci-pr");
    assert_eq!(unit.args, ["__ci-watch", "ci:pr", "--remote", "up", "--every", "60", "--parallel", "2"]);
    assert_eq!(unit.folder, Path::new("/home/me/proj"));
    assert_eq!(unit.env, [("AZCI_HOME".to_string(), "/home/me/.azci".to_string()), ("AZCI_NODE_HOME".to_string(), "/home/me/.azlin/ci".to_string())]);
    let line = installed_line(Manager::Systemd, &unit, &a);
    assert_eq!(
        line,
        "installed the systemd user unit azci-watch-proj-up-ci-pr: it looks at up every 60 s and runs ci:pr for each new commit; it opens no port; remove it with: azci uninstall --watcher ci:pr --remote up"
    );
    // the arguments of the unit are the arguments of the watch
    assert_eq!(parse(&unit.args[1..]).unwrap().0, a);
}

#[test]
fn two_repositories_of_one_name_keep_their_own_state() {
    let store = Store { root: PathBuf::from("/s") };
    let one = state_file(&store, Path::new("/a/proj"), "origin", "ci:push");
    let two = state_file(&store, Path::new("/b/proj"), "origin", "ci:push");
    assert_ne!(one, two);
    assert!(one.starts_with("/s/ci/watch") && one.to_string_lossy().contains("proj-origin-ci-push-"), "{one:?}");
    assert_ne!(one, state_file(&store, Path::new("/a/proj"), "origin", "ci:pr"));
}

// ---------------------------------------------------------------------------------------------------------------
// a local bare repository

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn a_new_commit_pushed_to_a_local_bare_repository_is_seen_and_run_once() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-watch-git-{}", std::process::id()));
    let (bare, work) = (root.join("origin.git"), root.join("work"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&work).unwrap();
    git(&bare, &["init", "--bare", "--quiet"]);
    git(&work, &["init", "--quiet"]);
    git(&work, &["remote", "add", "origin", &bare.display().to_string()]);
    fs::write(work.join("a.txt"), "one").unwrap();
    git(&work, &["add", "a.txt"]);
    git(&work, &["commit", "--quiet", "-m", "one"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let (real, runs) = (RealGit { repo: work.clone() }, FakeRuns::default());
    let w = Watch { remote: "origin".to_string(), word: "ci:push".to_string(), git: &real, runs: &runs };
    let mut state = State::default();
    let first = look(&w, &mut state).unwrap();
    assert!(first[0].contains("1 branches are there"), "{first:?}");
    assert!(runs.started.borrow().is_empty());
    fs::write(work.join("a.txt"), "two").unwrap();
    git(&work, &["commit", "--quiet", "-am", "two"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let head = git(&work, &["rev-parse", "HEAD"]);
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), head)]);
    assert!(look(&w, &mut state).unwrap().is_empty(), "the same commit is not run again");
    assert_eq!(runs.started.borrow().len(), 1);
}
