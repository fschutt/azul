use std::{
    cell::RefCell,
    collections::BTreeSet,
};

use super::*;

#[test]
fn the_run_of_a_commit_starts_with_the_form_of_azci_run_that_main_takes() {
    let words = run_arguments("ci:push", "78a1e424", "yup-g96x-47p");
    assert_eq!(words, ["run", "ci:push", "--ref", "78a1e424", "--run", "yup-g96x-47p"]);
    assert_eq!(crate::removed_word(&words[0], &words[1..]), None, "the first word of a run is a word that azci takes");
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
    /// The account of each pull request; a missing entry is an author that gh fails to name.
    authors: RefCell<BTreeMap<String, String>>,
    /// The refs that were asked for their author, in order.
    asked: RefCell<Vec<String>>,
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

    fn author(&self, _remote: &str, reference: &str) -> Result<String, String> {
        self.asked.borrow_mut().push(reference.to_string());
        self.authors.borrow().get(reference).cloned().ok_or_else(|| "gh: not logged in".to_string())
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
    Watch { remote: "origin".to_string(), word: word.to_string(), git, runs, accept: &[] }
}

fn watch_accepting<'a>(git: &'a FakeGit, runs: &'a FakeRuns, word: &str, accept: &'a [String]) -> Watch<'a> {
    Watch { remote: "origin".to_string(), word: word.to_string(), git, runs, accept }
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
    let w = Watch { remote: "origin".to_string(), word: "ci:push".to_string(), git: &real, runs: &runs, accept: &[] };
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

fn pull(n: usize) -> String {
    format!("refs/pull/{n}/head")
}

#[test]
fn fifty_changed_pull_request_heads_start_at_most_two_runs_in_one_look_and_the_rest_are_named_as_waiting() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=50 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:pr");
    look(&w, &mut state).unwrap();
    for n in 1..=50 {
        git.set(&pull(n), sha(2));
    }
    let lines = look(&w, &mut state).unwrap();
    println!("{}", lines.join("\n"));
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING, "two runs in one look");
    assert_eq!(runs.going.borrow().len(), MOST_RUNS_GOING);
    let summary = lines.last().unwrap();
    assert!(summary.starts_with("waiting for a free place among 2 runs: 48 refs (refs/pull/"), "{summary}");
    assert!(summary.contains(" and 45 more); they are taken at a later look"), "{summary}");
    assert_eq!(lines.len(), MOST_RUNS_GOING + 1, "a line for each run that started and one summary: {lines:?}");
    // the refs that waited are unseen: they are the new commits of the next look
    let seen = state.seen.as_ref().unwrap();
    assert_eq!(seen.values().filter(|s| **s == sha(2)).count(), MOST_RUNS_GOING);
    // while both runs go, a look only tells the summary
    assert_eq!(look(&w, &mut state).unwrap().len(), 1, "only the summary");
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING);
}

#[test]
fn the_refs_that_waited_are_run_as_the_runs_end_and_two_runs_go_at_most_at_any_time() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=9 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:pr");
    look(&w, &mut state).unwrap();
    for n in 1..=9 {
        git.set(&pull(n), sha(2));
    }
    let mut looks = 0;
    while runs.started.borrow().len() < 9 {
        looks += 1;
        assert!(looks < 20, "every ref is run in the end");
        look(&w, &mut state).unwrap();
        assert!(runs.going.borrow().len() <= MOST_RUNS_GOING, "at most two runs go: {}", runs.going.borrow().len());
        runs.going.borrow_mut().clear();
    }
    assert_eq!(looks, 5, "nine refs, two runs at a look");
    assert_eq!(runs.started.borrow().iter().map(|(_, commit)| commit.clone()).collect::<BTreeSet<_>>(), BTreeSet::from([sha(2)]));
    assert!(look(&w, &mut state).unwrap().is_empty(), "every head is seen");
}

#[test]
fn a_newer_head_replaces_the_run_of_its_ref_inside_the_cap_while_a_new_ref_waits() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=3 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:pr");
    look(&w, &mut state).unwrap();
    git.set(&pull(1), sha(2));
    git.set(&pull(2), sha(2));
    look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), 2);
    git.set(&pull(1), sha(3));
    git.set(&pull(3), sha(2));
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(runs.stopped.borrow().as_slice(), [c(1)], "the run that the ref had is stopped");
    assert_eq!(runs.started.borrow().len(), 3, "its newer head takes the place of that run");
    assert_eq!(state.active[&pull(1)].sha, sha(3));
    assert!(lines.last().unwrap().contains("1 ref (refs/pull/3/head)"), "{lines:?}");
}

#[test]
fn a_ref_name_with_a_colon_or_another_name_that_git_refuses_is_skipped() {
    for name in ["refs/heads/a:b", "refs/heads/a..b", "refs/heads/a b", "refs/heads/a~1", "refs/heads/a^", "refs/heads/a?", "refs/heads/a*", "refs/heads/a[0]", "refs/heads/a\\b", "refs/heads/.hidden", "refs/heads/x/.y", "refs/heads/x.lock", "refs/heads/x.lock/y", "refs/heads/end.", "refs/heads/end/", "refs/heads/a//b", "refs/heads/a@{1}", "refs/heads/tab\there"] {
        assert!(!ref_name_is_fine(name), "{name}");
    }
    for name in ["refs/heads/main", "refs/heads/feature/a-b_c.d", "refs/heads/v1.2.3", "refs/heads/\u{fc}ber", "refs/heads/a@b"] {
        assert!(ref_name_is_fine(name), "{name}");
    }
    let answer = format!("{}\trefs/heads/main\n{}\trefs/heads/a:b\n{}\trefs/heads/x..y\n{}\trefs/heads/fine/one\n", sha(1), sha(2), sha(3), sha(4));
    let refs = parse_refs(&answer, false);
    assert_eq!(refs.keys().map(String::as_str).collect::<Vec<_>>(), ["refs/heads/fine/one", "refs/heads/main"]);
}

#[test]
fn the_pull_requests_of_the_accounts_that_are_named_run_and_the_others_are_said_once() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=3 {
        git.set(&pull(n), sha(1));
    }
    git.authors.borrow_mut().extend([(pull(1), "alice".to_string()), (pull(2), "mallory".to_string()), (pull(3), "Bob".to_string())]);
    let accept = vec!["ALICE".to_string(), "bob".to_string()];
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let mut state = State::default();
    look(&w, &mut state).unwrap();
    for n in 1..=3 {
        git.set(&pull(n), sha(2));
    }
    let lines = look(&w, &mut state).unwrap();
    println!("{}", lines.join("\n"));
    assert_eq!(runs.started.borrow().len(), 2, "alice and Bob run, the account of the third is left out");
    let said = lines.iter().find(|l| l.starts_with("refs/pull/2/head")).unwrap();
    assert_eq!(said, &format!("refs/pull/2/head: {} is by mallory, who is not one of the accounts of --accept (ALICE, bob): not run", short(&sha(2))));
    // each head is asked once: the next look leaves the three alone
    let asked = git.asked.borrow().len();
    assert_eq!(asked, 3);
    assert!(look(&w, &mut state).unwrap().is_empty());
    assert_eq!(git.asked.borrow().len(), asked, "a head that was judged stays judged");
    // a newer head of the same pull request is asked again
    git.set(&pull(2), sha(3));
    runs.going.borrow_mut().clear();
    look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), asked + 1);
}

#[test]
fn every_account_runs_when_accept_is_left_out_and_gh_stays_unasked() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set(&pull(1), sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:pr");
    look(&w, &mut state).unwrap();
    git.set(&pull(1), sha(2));
    look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), 1);
    assert!(git.asked.borrow().is_empty());
}

#[test]
fn an_author_that_gh_fails_to_name_is_asked_again_at_the_next_look_in_one_line() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=4 {
        git.set(&pull(n), sha(1));
    }
    let accept = vec!["alice".to_string()];
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let mut state = State::default();
    look(&w, &mut state).unwrap();
    for n in 1..=4 {
        git.set(&pull(n), sha(2));
    }
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines.len(), 1, "one line for four pull requests: {lines:?}");
    assert_eq!(lines[0], "the author is unknown (gh: not logged in): 4 pull requests (refs/pull/1/head, refs/pull/2/head, refs/pull/3/head and 1 more); they are asked again at the next look");
    assert!(runs.started.borrow().is_empty());
    git.authors.borrow_mut().extend((1..=4).map(|n| (pull(n), "alice".to_string())));
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING, "the author is known, the cap holds: {lines:?}");
}

#[test]
fn a_look_asks_gh_for_ten_authors_at_most_and_the_rest_wait_for_the_next_look() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=25 {
        git.set(&pull(n), sha(1));
        git.authors.borrow_mut().insert(pull(n), "stranger".to_string());
    }
    let accept = vec!["alice".to_string()];
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let mut state = State::default();
    look(&w, &mut state).unwrap();
    for n in 1..=25 {
        git.set(&pull(n), sha(2));
    }
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), MOST_AUTHOR_ASKS);
    let summary = lines.last().unwrap();
    assert!(summary.starts_with("waiting for the question of their author, 10 for each look: 15 pull requests ("), "{summary}");
    look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), 2 * MOST_AUTHOR_ASKS);
    look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), 25, "every head is asked in the end");
    assert!(look(&w, &mut state).unwrap().is_empty());
}

#[test]
fn accept_is_a_list_of_accounts_for_pull_requests_and_the_service_keeps_it() {
    let (arguments, notes) = parse(&words("ci:pr --accept alice,Bob --accept carol,ALICE,")).unwrap();
    assert_eq!(arguments.accept, ["alice", "Bob", "carol"], "a name that is there twice is kept once");
    assert!(notes.is_empty());
    let store = Store { root: PathBuf::from("/s") };
    let unit = unit_of(&arguments, Path::new("/work/azul"), Path::new("/bin/azci"), &store, Path::new("/n"));
    assert_eq!(unit.args[..6], ["__ci-watch", "ci:pr", "--remote", "origin", "--every", "60"]);
    assert_eq!(unit.args[6..], ["--accept", "alice,Bob,carol"]);
    let (again, _) = parse(&unit.args[1..]).unwrap();
    assert_eq!(again.accept, arguments.accept, "the service reads what the command wrote");
    let (plain, _) = parse(&words("ci:pr")).unwrap();
    assert!(plain.accept.is_empty());
    assert!(!unit_of(&plain, Path::new("/work/azul"), Path::new("/bin/azci"), &store, Path::new("/n")).args.contains(&"--accept".to_string()));
}

#[test]
fn accept_names_real_accounts_for_ci_pr_and_is_capped() {
    let long = "a".repeat(65);
    for bad in ["a b", "a;b", "$(x)", "a\u{fc}", long.as_str()] {
        let why = parse(&["ci:pr".to_string(), "--accept".to_string(), bad.to_string()]).unwrap_err();
        assert!(why.starts_with("--accept"), "{why}");
    }
    assert!(parse(&words("ci:pr --accept ,")).unwrap_err().contains("needs the name of an account"));
    assert!(parse(&words("ci:pr --accept")).unwrap_err().contains("needs a value"));
    for fine in ["alice", "a-b_c", "dependabot[bot]", "app/dependabot"] {
        assert!(parse(&["ci:pr".to_string(), "--accept".to_string(), fine.to_string()]).is_ok(), "{fine}");
    }
    let why = parse(&words("ci:push --accept alice")).unwrap_err();
    assert_eq!(why, "--accept limits the pull requests that run: name ci:pr");
    assert!(parse(&words("--accept alice")).is_err(), "the default word is ci:push");
    let many: Vec<String> = (0..60).map(|n| format!("user{n}")).collect();
    let (arguments, notes) = parse(&["ci:pr".to_string(), "--accept".to_string(), many.join(",")]).unwrap();
    assert_eq!(arguments.accept.len(), MOST_ACCOUNTS);
    assert_eq!(notes, ["--accept names more than 50 accounts: the first 50 are used"]);
}

#[test]
fn the_github_repository_of_a_remote_address_is_read_for_the_question_of_the_author() {
    for (url, expected) in [
        ("https://github.com/fschutt/azul", Some("fschutt/azul")),
        ("https://github.com/fschutt/azul.git", Some("fschutt/azul")),
        ("https://github.com/fschutt/azul/", Some("fschutt/azul")),
        ("git@github.com:fschutt/azul.git", Some("fschutt/azul")),
        ("ssh://git@github.com/fschutt/azul.git", Some("fschutt/azul")),
        ("git://github.com/o/n", Some("o/n")),
        ("https://gitlab.com/o/n", None),
        ("https://github.com/o", None),
        ("https://github.com/o/n/extra", None),
        ("https://github.com/o/n;x", None),
        ("/srv/git/azul.git", None),
        ("", None),
    ] {
        assert_eq!(github_repository(url).as_deref(), expected, "{url}");
    }
}
