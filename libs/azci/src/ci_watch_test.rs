use std::{
    cell::RefCell,
    collections::BTreeSet,
};

use super::*;
use crate::{
    azci_approve::{Switch, Switches},
    end::Final,
    scratch::Scratch,
};

#[test]
fn the_run_of_a_commit_starts_with_the_form_of_azci_run_that_main_takes() {
    let words = run_arguments("ci:push", "78a1e424", "yup-g96x-47p", &RunRef::parse("refs/heads/topic").unwrap());
    assert_eq!(words, ["run", "ci:push", "--ref", "78a1e424", "--run", "yup-g96x-47p", "--as", "refs/heads/topic"]);
    let words_of_pull = run_arguments("ci:pr", "78a1e424", "yup-g96x-47p", &RunRef::parse("refs/pull/7/merge").unwrap());
    assert_eq!(words_of_pull[6..], ["--node", "here", "--as", "refs/pull/7/merge"], "the commits of a pull request go to no other machine");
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

fn parse_refs(answer: &str, pull_requests: bool) -> BTreeMap<String, String> {
    parse_refs_counted(answer, pull_requests).0
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(ToString::to_string).collect()
}

#[derive(Default)]
struct FakeGit {
    refs: RefCell<BTreeMap<String, String>>,
    broken: RefCell<BTreeSet<String>>,
    down: RefCell<bool>,
    /// The account of each pull request; a missing entry gets `fallback`; when that is empty too, gh fails to name the author.
    authors: RefCell<BTreeMap<String, String>>,
    fallback: RefCell<Option<String>>,
    /// The login that owns the repository of the head of a pull request; a missing entry is the account of its author.
    heads: RefCell<BTreeMap<String, String>>,
    /// The id of a login; a missing entry is `id-` and the login in lower case.
    ids: RefCell<BTreeMap<String, String>>,
    /// The id of the author of a pull request, when the account is another one than the id of its login says.
    author_ids: RefCell<BTreeMap<String, String>>,
    /// The commit that a fetch names instead of the listed one.
    moved: RefCell<BTreeMap<String, String>>,
    /// The logins that GitHub fails to name.
    unknown: RefCell<BTreeSet<String>>,
    owner: RefCell<Option<String>>,
    login: RefCell<Option<String>>,
    /// The refs that were asked for their author, in order.
    asked: RefCell<Vec<String>>,
    /// The refs whose private ref was removed, in order, and the refs whose removal fails.
    forgotten: RefCell<Vec<String>>,
    refused_forget: RefCell<BTreeSet<String>>,
}

impl FakeGit {
    fn set(&self, name: &str, commit: String) {
        self.refs.borrow_mut().insert(name.to_string(), commit);
    }

    fn account_of(&self, login: &str) -> Account {
        let id = self.ids.borrow().get(login).cloned().unwrap_or_else(|| format!("id-{}", login.to_ascii_lowercase()));
        Account { id, login: login.to_string() }
    }
}

fn acct(login: &str) -> Account {
    Account { id: format!("id-{}", login.to_ascii_lowercase()), login: login.to_string() }
}

fn author_of(login: &str) -> Author {
    Author { who: acct(login), head: acct(login) }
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
        if let Some(other) = self.moved.borrow().get(reference) {
            return Ok(other.clone());
        }
        self.refs.borrow().get(reference).cloned().ok_or_else(|| "no such ref".to_string())
    }

    fn forget(&self, reference: &str) -> Result<(), String> {
        if self.refused_forget.borrow().contains(reference) {
            return Err("fatal: the ref is locked".to_string());
        }
        self.forgotten.borrow_mut().push(reference.to_string());
        Ok(())
    }

    fn author(&self, _remote: &str, reference: &str) -> Result<Author, String> {
        self.asked.borrow_mut().push(reference.to_string());
        let login = self.authors.borrow().get(reference).cloned().or_else(|| self.fallback.borrow().clone()).ok_or_else(|| "gh: not logged in".to_string())?;
        let head = self.heads.borrow().get(reference).cloned().unwrap_or_else(|| login.clone());
        let mut who = self.account_of(&login);
        if let Some(id) = self.author_ids.borrow().get(reference) {
            who.id = id.clone();
        }
        Ok(Author { who, head: self.account_of(&head) })
    }

    fn branches(&self, _remote: &str, reference: &str) -> Result<Option<(String, String)>, String> {
        if self.broken.borrow().contains("branches") {
            return Err("gh: not logged in".to_string());
        }
        if self.broken.borrow().contains("no branches") {
            return Ok(None);
        }
        if self.broken.borrow().contains("odd branches") {
            return Ok(Some(("main".to_string(), "-topic".to_string())));
        }
        Ok(Some(("main".to_string(), format!("topic-{}", reference.len()))))
    }

    fn owner(&self, _remote: &str) -> Result<Account, String> {
        self.owner.borrow().as_deref().map(|login| self.account_of(login)).ok_or_else(|| "the address of origin is not a github.com repository".to_string())
    }

    fn login(&self) -> Result<Account, String> {
        self.login.borrow().as_deref().map(|login| self.account_of(login)).ok_or_else(|| "gh: not logged in".to_string())
    }

    fn account(&self, login: &str) -> Result<Account, String> {
        if self.unknown.borrow().contains(login) {
            return Err("gh: HTTP 404".to_string());
        }
        Ok(self.account_of(login))
    }
}

static EVERYONE: Accepted = Accepted { any: true, accounts: Vec::new(), incomplete: false };

#[derive(Default)]
struct FakeRuns {
    started: RefCell<Vec<(String, String)>>,
    /// What each run was told of its ref.
    refs: RefCell<Vec<RunRef>>,
    going: RefCell<BTreeSet<Code>>,
    stopped: RefCell<Vec<Code>>,
    /// The runs whose process ended without a summary.
    died: RefCell<BTreeMap<Code, WentAway>>,
    /// The runs whose state cannot be read, and why.
    silent: RefCell<BTreeMap<Code, String>>,
}

fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

impl Runs for FakeRuns {
    fn start(&self, word: &str, commit: &str, at: &RunRef) -> Result<Code, String> {
        self.refs.borrow_mut().push(at.clone());
        let run = c(self.started.borrow().len() as u64 + 1);
        self.started.borrow_mut().push((word.to_string(), commit.to_string()));
        self.going.borrow_mut().insert(run);
        Ok(run)
    }

    fn going(&self, run: Code) -> Going {
        if let Some(why) = self.silent.borrow().get(&run) {
            return Going::NotKnown(why.clone());
        }
        if self.going.borrow().contains(&run) { Going::Yes } else { Going::No }
    }

    fn stop(&self, run: Code) {
        self.stopped.borrow_mut().push(run);
        self.going.borrow_mut().remove(&run);
    }

    fn ending(&self, run: Code) -> Ending {
        self.died.borrow().get(&run).cloned().map_or(Ending::Told, Ending::Died)
    }
}

fn watch<'a>(git: &'a FakeGit, runs: &'a FakeRuns, word: &str) -> Watch<'a> {
    Watch { remote: "origin".to_string(), word: word.to_string(), git, runs, accept: &EVERYONE, let_finish: false, only: &[], files: &[], extra: &[] }
}

fn watch_accepting<'a>(git: &'a FakeGit, runs: &'a FakeRuns, word: &str, accept: &'a Accepted) -> Watch<'a> {
    Watch { remote: "origin".to_string(), word: word.to_string(), git, runs, accept, let_finish: false, only: &[], files: &[], extra: &[] }
}

fn accounts(names: &[&str]) -> Accepted {
    Accepted { any: false, accounts: names.iter().map(|name| Pinned { login: name.to_string(), id: Some(acct(name).id) }).collect(), incomplete: false }
}

/// A remote of the owner `owner`, whose pull requests are all opened by `owner` unless a test says otherwise.
fn owned() -> FakeGit {
    let git = FakeGit::default();
    *git.owner.borrow_mut() = Some("owner".to_string());
    *git.login.borrow_mut() = Some("me".to_string());
    *git.fallback.borrow_mut() = Some("owner".to_string());
    git
}

#[test]
fn the_first_look_notes_what_is_there_and_starts_no_run() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    git.set("refs/heads/dev", sha(2));
    git.set("refs/tags/v1", sha(3));
    let mut state = State::default();
    let lines = look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(lines, ["origin: 2 branches and 1 tag are there; a new commit on one of them runs ci:push"]);
    assert!(runs.started.borrow().is_empty());
    assert_eq!(state.seen.as_ref().unwrap().len(), 3);
}

#[test]
fn a_new_commit_is_run_once() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    let lines = look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(lines, [format!("refs/heads/main: {} is new, ci:push runs it as run {}", id8(&sha(2)), c(1))]);
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), sha(2))]);
    // the same commit at the next look: no run
    assert!(look(&watch(&git, &runs, "ci:push"), &mut state).unwrap().is_empty());
    assert_eq!(runs.started.borrow().len(), 1, "once");
}

#[test]
fn with_let_finish_three_pushes_are_the_run_that_goes_and_then_the_newest() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    let w = Watch { let_finish: true, ..watch(&git, &runs, "ci:push") };
    look(&w, &mut state).unwrap();
    for commit in [2, 3, 4] {
        git.set("refs/heads/main", sha(commit));
        look(&w, &mut state).unwrap();
    }
    assert!(runs.stopped.borrow().is_empty(), "the run that goes says something about its commit");
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), sha(2))]);
    // it ends: the newest commit is next, and the one between is left out
    runs.going.borrow_mut().clear();
    look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), sha(2)), ("ci:push".to_string(), sha(4))]);
    runs.going.borrow_mut().clear();
    assert!(look(&w, &mut state).unwrap().is_empty());
}

#[test]
fn the_service_keeps_the_words_of_the_own_lane_and_a_pull_request_has_none_of_them() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    let (arguments, _) = parse(&words("ci:push --native --let-finish")).unwrap();
    assert!(arguments.let_finish && arguments.extra == ["--native"]);
    let unit = unit_of(&arguments, Path::new("/r/shop"), Path::new("/bin/azci"), &Store { root: PathBuf::from("/s") }, Path::new("/n"));
    let (again, _) = parse(&unit.args[1..]).unwrap();
    assert_eq!(again, arguments, "the service reads back what the person typed");
    assert!(parse(&words("ci:pr --native")).unwrap_err().contains("pull request"));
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
    assert_eq!(lines[0], format!("refs/heads/main: run {} of {} stopped, {} is newer", c(1), id8(&sha(2)), id8(&sha(3))));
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
    assert_eq!(git.forgotten.borrow().as_slice(), ["refs/heads/topic"], "the ref of the watcher goes with the branch");
}

#[test]
fn a_branch_that_is_gone_is_said_when_its_ref_of_the_watcher_stays() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    git.set("refs/heads/topic", sha(2));
    git.refused_forget.borrow_mut().insert("refs/heads/topic".to_string());
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.refs.borrow_mut().remove("refs/heads/topic");
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines, ["refs/heads/topic: the ref of the watcher stays in the repository: fatal: the ref is locked"]);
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
    assert!(look(&w, &mut state).unwrap()[1].contains("1 pull requests"));
    git.set("refs/pull/7/head", sha(2));
    assert!(look(&w, &mut state).unwrap()[1].contains(&format!("ci:pr runs it as run {}", c(1))));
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
    state.authors.insert("refs/pull/3/head".to_string(), (sha(2), Author { who: acct("alice"), head: acct("bob") }));
    state.refused.insert("refs/pull/3/head".to_string(), sha(2));
    (state.looks, state.ask_from, state.ask_pause) = (12, 15, 2);
    assert_eq!(State::parse(&state.to_text()), (state.clone(), Ok(())));
    assert_eq!(State::parse("azci-watch 2\nend\n"), (State::default(), Ok(())));
    assert_eq!(read_back("azci-watch 2\nlooked\nend\n").seen, Some(BTreeMap::new()));
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-watch-state-{}", std::process::id())));
    let file = folder.join("x.state");
    state.save(&file).unwrap();
    assert_eq!(State::load(&file), Loaded::Known(state));
}

/// The state of a text that is whole.
fn read_back(text: &str) -> State {
    let (state, whole) = State::parse(text);
    assert_eq!(whole, Ok(()), "{text}");
    state
}

/// A watcher that followed two branches, a tag and a pull request, and the file of its state. Since then `dev` got a commit.
fn a_state_file(root: &Path) -> (PathBuf, FakeGit) {
    fs::create_dir_all(root).unwrap();
    let git = FakeGit::default();
    for (name, n) in [("refs/heads/dev", 1), ("refs/heads/main", 2), ("refs/tags/v1", 3)] {
        git.set(name, sha(n));
    }
    let mut state = State::default();
    let file = root.join("x.state");
    assert!(round(&watch(&git, &FakeRuns::default(), "ci:push"), &mut state, &file).unwrap().save_failed.is_none());
    git.set("refs/heads/dev", sha(9));
    (file, git)
}

/// What the watcher that starts with this file runs at its first look, and its lines.
fn started_with(file: &Path, git: &FakeGit) -> (Vec<String>, Vec<String>) {
    let (mut state, _) = State::load(file).state(file);
    let runs = FakeRuns::default();
    let lines = look(&watch(git, &runs, "ci:push"), &mut state).unwrap();
    let started = runs.refs.borrow().iter().map(|at| at.full().to_string()).collect();
    (started, lines)
}

#[test]
fn only_a_state_file_that_is_not_there_is_a_first_look() {
    let root = scratch("first");
    let (file, git) = a_state_file(&root);
    assert_eq!(State::load(&root.join("none.state")), Loaded::First);
    assert_eq!(State::load(&root.join("no-folder/none.state")), Loaded::First);
    assert!(started_with(&root.join("none.state"), &git).0.is_empty());
    assert_eq!(started_with(&file, &git).0, ["refs/heads/dev"], "a whole file: the commit that waits runs");
}

#[test]
fn a_damaged_state_file_runs_what_it_does_not_show_and_stays_under_another_name() {
    let root = scratch("damaged");
    let (file, git) = a_state_file(&root);
    let whole = fs::read_to_string(&file).unwrap();
    let up_to_main = whole.find("seen\trefs/heads/main").unwrap();
    let cases = [
        ("empty", String::new(), Damage::NoHead, vec!["refs/heads/dev", "refs/heads/main"]),
        ("zeros", "\0".repeat(4096), Damage::NoHead, vec!["refs/heads/dev", "refs/heads/main"]),
        ("cut off before main", whole[..up_to_main].to_string(), Damage::CutOff, vec!["refs/heads/dev", "refs/heads/main"]),
        ("cut off inside of main", whole[..up_to_main + 40].to_string(), Damage::CutOff, vec!["refs/heads/dev", "refs/heads/main"]),
        ("without its end", whole.replace("end\n", ""), Damage::CutOff, vec!["refs/heads/dev"]),
        ("a line of another kind", whole.replace("looked\n", "looked\nwhat\n"), Damage::Line(3), vec!["refs/heads/dev"]),
    ];
    for (name, text, why, runs) in cases {
        fs::write(&file, &text).unwrap();
        let Loaded::Damaged { why: found, kept: Kept::As(kept), .. } = State::load(&file) else { panic!("{name}") };
        assert_eq!(found, why, "{name}");
        assert_eq!(fs::read_to_string(&kept).unwrap(), text, "{name}");
        assert_eq!(fs::read_to_string(&file).unwrap(), text, "{name}: until a state is saved a restart finds the same, and no first look");
        assert_eq!(started_with(&file, &git).0, runs, "{name}");
        // the next state goes over the old file, and the kept one stays
        State::default().save(&file).unwrap();
        assert_eq!(fs::read_to_string(&kept).unwrap(), text, "{name}");
    }
}

#[test]
fn a_state_file_that_cannot_be_read_is_no_first_look() {
    let root = scratch("unreadable");
    let (_, git) = a_state_file(&root);
    // a folder and a link without a target: reading them fails for every user, also for root
    let mut places = vec![root.join("folder.state")];
    fs::create_dir(&places[0]).unwrap();
    #[cfg(unix)]
    {
        places.push(root.join("link.state"));
        std::os::unix::fs::symlink("nowhere", &places[1]).unwrap();
    }
    for file in places {
        assert!(matches!(State::load(&file), Loaded::Damaged { why: Damage::NotRead(_), .. }), "{}", file.display());
        let (_, line) = State::load(&file).state(&file);
        assert!(line.is_some_and(|line| line.contains("it cannot be read")));
        assert_eq!(started_with(&file, &git).0, ["refs/heads/dev", "refs/heads/main"]);
    }
}

/// A watcher that starts with a damaged state file and makes one look: a branch with a new commit, and the tag `v1`, which may be an old release.
fn after_a_damaged_file(file: &Path, git: &FakeGit, runs: &FakeRuns) -> (State, Vec<String>) {
    fs::write(file, "").unwrap();
    let (mut state, _) = State::load(file).state(file);
    let lines = round(&watch(git, runs, "ci:push"), &mut state, file).unwrap().lines;
    (state, lines)
}

#[test]
fn after_a_damaged_file_the_branches_run_and_the_tag_waits_until_somebody_decides() {
    let root = scratch("damaged-tag");
    let (file, git) = a_state_file(&root);
    let v1 = git.refs.borrow()["refs/tags/v1"].clone();
    let runs = FakeRuns::default();
    let (mut state, lines) = after_a_damaged_file(&file, &git, &runs);
    // the message has the tag, its commit and the command
    let command = format!("git fetch origin refs/tags/v1 && azci run ci:push --ref {v1} --as refs/tags/v1");
    assert!(lines.iter().any(|line| line.starts_with(&format!("refs/tags/v1 at commit {v1} waits")) && line.contains(&command) && line.contains("azci cancel refs/tags/v1")), "{lines:?}");
    let started = || runs.refs.borrow().iter().map(|at| at.full().to_string()).collect::<Vec<_>>();
    assert_eq!(started(), ["refs/heads/dev", "refs/heads/main"], "branches go on as usual");
    // looks and restarts of the watcher do not end the wait, and a new commit of a branch runs meanwhile
    for n in [7, 8] {
        state = read_back(&fs::read_to_string(&file).unwrap());
        assert_eq!(state.waiting["refs/tags/v1"].command, command);
        git.set("refs/heads/dev", sha(n));
        round(&watch(&git, &runs, "ci:push"), &mut state, &file).unwrap();
    }
    assert_eq!(started(), ["refs/heads/dev", "refs/heads/main", "refs/heads/dev", "refs/heads/dev"]);
    // a new tag is no doubt: it runs
    git.set("refs/tags/v2", sha(5));
    runs.going.borrow_mut().clear();
    round(&watch(&git, &runs, "ci:push"), &mut state, &file).unwrap();
    assert_eq!(started().last().map(String::as_str), Some("refs/tags/v2"));
    assert_eq!(state.waiting.keys().collect::<Vec<_>>(), ["refs/tags/v1"]);
}

#[test]
fn a_waiting_tag_that_is_moved_runs_and_one_that_is_taken_away_waits_no_more() {
    let root = scratch("moved-tag");
    let (file, git) = a_state_file(&root);
    let runs = FakeRuns::default();
    let (mut state, _) = after_a_damaged_file(&file, &git, &runs);
    runs.going.borrow_mut().clear();
    git.set("refs/tags/v1", sha(6));
    round(&watch(&git, &runs, "ci:push"), &mut state, &file).unwrap();
    assert_eq!(runs.refs.borrow().last().map(|at| at.full().to_string()).as_deref(), Some("refs/tags/v1"));
    assert!(state.waiting.is_empty());
    let (mut state, _) = after_a_damaged_file(&file, &git, &runs);
    assert_eq!(state.waiting.len(), 1);
    git.refs.borrow_mut().remove("refs/tags/v1");
    round(&watch(&git, &runs, "ci:push"), &mut state, &file).unwrap();
    assert!(state.waiting.is_empty());
}

/// The file is damaged a second time and loses the line of the tag: the tag waits again and does not count as seen.
#[test]
fn a_waiting_tag_whose_line_is_lost_waits_again() {
    let root = scratch("damaged-twice");
    let (file, git) = a_state_file(&root);
    let runs = FakeRuns::default();
    let (state, _) = after_a_damaged_file(&file, &git, &runs);
    let text: String = state.to_text().lines().filter(|line| !line.starts_with("waits") && *line != "end").map(|line| format!("{line}\n")).collect();
    assert!(!text.contains("refs/tags/v1"), "{text}");
    fs::write(&file, text).unwrap();
    let (mut state, _) = State::load(&file).state(&file);
    look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(state.waiting.keys().collect::<Vec<_>>(), ["refs/tags/v1"]);
}

/// `--only main` leaves the tags out. Without the option they are noted at the next look, and none of them is built.
#[test]
fn the_old_tags_run_nothing_when_only_is_taken_away() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    git.set("refs/tags/v1", sha(2));
    let only = ["main".to_string()];
    let mut state = State::default();
    for _ in 0..2 {
        look(&Watch { only: &only, ..watch(&git, &runs, "ci:push") }, &mut state).unwrap();
    }
    look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert!(runs.started.borrow().is_empty());
    git.set("refs/tags/v2", sha(3));
    look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(told(&runs), ["--as refs/tags/v2"]);
}

/// The accounts decide whose code runs, and a refused head is shown as seen: a damaged file is no proof of either.
#[test]
fn a_damaged_file_proves_nothing_about_a_pull_request() {
    let root = scratch("damaged-pull");
    fs::create_dir_all(&root).unwrap();
    let mut state = State { seen: Some(BTreeMap::from([(pull(1), sha(1)), ("refs/heads/main".to_string(), sha(2))])), ..State::default() };
    state.authors.insert(pull(1), (sha(1), author_of("alice")));
    state.refused.insert(pull(1), sha(1));
    let file = root.join("x.state");
    fs::write(&file, state.to_text().replace("end\n", "")).unwrap();
    let (state, _) = State::load(&file).state(&file);
    assert_eq!(state.seen, Some(BTreeMap::from([("refs/heads/main".to_string(), sha(2))])));
    assert!(state.authors.is_empty() && state.refused.is_empty());
}

#[test]
fn a_run_that_nobody_can_ask_about_keeps_its_place_and_is_named_once() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    look(&w, &mut state).unwrap();
    runs.going.borrow_mut().clear();
    runs.silent.borrow_mut().insert(c(1), "denied".to_string());
    let lines = look(&w, &mut state).unwrap();
    assert!(matches!(lines.as_slice(), [line] if line.contains("is not known (denied): it keeps its place")), "{lines:?}");
    assert!(look(&w, &mut state).unwrap().is_empty(), "it is said once");
    assert!(state.active.contains_key("refs/heads/main"));
}

/// After a restart of the machine the number of a run belongs to another program. The number of this test stands for it.
#[test]
fn a_run_whose_number_another_program_has_now_does_not_go() {
    let root = scratch("reused");
    let runs = RealRuns::new(PathBuf::from("azci"), root.clone(), Store { root: root.join("store") }, Vec::new());
    let folder = runs.folder(c(7));
    fs::create_dir_all(&folder).unwrap();
    let here = std::process::id();
    for (text, going) in [(crate::process_id::line_of(here), Going::Yes), (format!("{here} 1"), Going::No), (String::new(), Going::Yes)] {
        fs::write(folder.join("run.pid"), &text).unwrap();
        assert_eq!(runs.going(c(7)), going, "{text:?}");
    }
    fs::write(folder.join("run.pid"), here.to_string()).unwrap();
    assert!(matches!(runs.going(c(7)), Going::NotKnown(_)), "a number alone names nobody");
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
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-watch-git-{}", std::process::id())));
    let (bare, work) = (root.join("origin.git"), root.join("work"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&work).unwrap();
    git(&bare, &["init", "--bare", "--quiet"]);
    git(&work, &["init", "--quiet"]);
    git(&work, &["remote", "add", "origin", &bare.display().to_string()]);
    fs::write(work.join("a.txt"), "one").unwrap();
    fs::create_dir_all(work.join(".github/workflows")).unwrap();
    fs::write(work.join(".github/workflows/ci.yml"), "on: push\njobs: {}\n").unwrap();
    git(&work, &["add", "a.txt", ".github"]);
    git(&work, &["commit", "--quiet", "-m", "one"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let (real, runs) = (RealGit::new(work.clone(), root.join("scratch")), FakeRuns::default());
    let w = Watch { remote: "origin".to_string(), word: "ci:push".to_string(), git: &real, runs: &runs, accept: &EVERYONE, let_finish: false, only: &[], files: &[], extra: &[] };
    let mut state = State::default();
    let first = look(&w, &mut state).unwrap();
    assert!(first[0].contains("1 branch and 0 tags are there"), "{first:?}");
    assert!(runs.started.borrow().is_empty());
    fs::write(work.join("a.txt"), "two").unwrap();
    git(&work, &["commit", "--quiet", "-am", "two"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let head = git(&work, &["rev-parse", "HEAD"]);
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), head.clone())]);
    assert!(look(&w, &mut state).unwrap().is_empty(), "the same commit is not run again");
    assert_eq!(runs.started.borrow().len(), 1);
    // the commit is kept in a ref of the watcher: what it names is independent of FETCH_HEAD
    assert_eq!(private_ref("refs/heads/main"), "refs/azci/watch/heads%2Fmain");
    assert_eq!(private_ref("refs/pull/5/head"), "refs/azci/watch/pull%2F5%2Fhead");
    assert_eq!(private_ref("refs/heads/100%/x"), "refs/azci/watch/heads%2F100%25%2Fx");
    assert_eq!(git(&work, &["rev-parse", &private_ref("refs/heads/main")]), head);
    git(&work, &["push", "--quiet", "origin", "HEAD~1:refs/heads/side"]);
    git(&work, &["fetch", "--quiet", "origin", "refs/heads/side"]);
    assert_eq!(real.fetch("origin", "refs/heads/main").unwrap(), head, "a fetch of the user in between leaves the ref as it is");
}

#[test]
fn the_branches_topic_and_topic_part_each_keep_a_ref_of_the_watcher_until_they_are_gone() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-watch-refs-{}", std::process::id())));
    let (bare, work) = (root.join("origin.git"), root.join("work"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&work).unwrap();
    git(&bare, &["init", "--bare", "--quiet"]);
    git(&work, &["init", "--quiet"]);
    git(&work, &["remote", "add", "origin", &bare.display().to_string()]);
    fs::write(work.join("a.txt"), "one").unwrap();
    git(&work, &["add", "a.txt"]);
    git(&work, &["commit", "--quiet", "-m", "one"]);
    let head = git(&work, &["rev-parse", "HEAD"]);
    let real = RealGit::new(work.clone(), root.join("scratch"));
    for name in ["refs/heads/topic", "refs/heads/100%/x.y", "refs/pull/5/head"] {
        git(&work, &["push", "--quiet", "origin", &format!("HEAD:{name}")]);
        git(&work, &["check-ref-format", &private_ref(name)]);
        assert_eq!(real.fetch("origin", name).unwrap(), head, "{name}");
    }
    // a remote holds one of the two names at a time: topic is deleted there and topic/part comes in its place, and the watcher keeps both
    git(&work, &["push", "--quiet", "origin", ":refs/heads/topic"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/topic/part"]);
    git(&work, &["check-ref-format", &private_ref("refs/heads/topic/part")]);
    assert_eq!(real.fetch("origin", "refs/heads/topic/part").unwrap(), head);
    for name in ["refs/heads/topic", "refs/heads/topic/part", "refs/heads/100%/x.y", "refs/pull/5/head"] {
        assert_eq!(git(&work, &["rev-parse", &private_ref(name)]), head, "{name}");
    }
    real.forget("refs/heads/topic/part").unwrap();
    let left = git(&work, &["for-each-ref", "--format=%(refname)", "refs/azci/watch/"]);
    assert!(!left.contains("topic%2Fpart"), "{left}");
    assert!(left.lines().any(|l| l == "refs/azci/watch/heads%2Ftopic"), "{left}");
    assert_eq!(left.lines().count(), 3, "{left}");
    // forgetting a ref that was only listed succeeds quietly, and the form with folders is cleaned up
    real.forget("refs/heads/other").unwrap();
    git(&work, &["update-ref", "refs/azci/watch/heads/legacy", &head]);
    real.forget("refs/heads/legacy").unwrap();
    assert_eq!(git(&work, &["for-each-ref", "--format=%(refname)", "refs/azci/watch/heads/"]), "");
    fs::remove_dir_all(&root).unwrap();
}

fn pull(n: usize) -> String {
    format!("refs/pull/{n}/head")
}

/// A look at pull requests 1 to `count` that were at `sha(1)` and are at `sha(2)`, with the policy of the accounts given.
fn changed(git: &FakeGit, runs: &FakeRuns, accept: &Accepted, count: usize) -> (State, Vec<String>) {
    for n in 1..=count {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch_accepting(git, runs, "ci:pr", accept);
    look(&w, &mut state).unwrap();
    for n in 1..=count {
        git.set(&pull(n), sha(2));
    }
    let lines = look(&w, &mut state).unwrap();
    (state, lines)
}

#[test]
fn fifty_changed_pull_request_heads_start_at_most_two_runs_in_one_look_and_the_rest_are_named_as_waiting() {
    let (git, runs) = (owned(), FakeRuns::default());
    let accept = accounts(&["owner"]);
    let (mut state, lines) = changed(&git, &runs, &accept, 50);
    println!("{}", lines.join("\n"));
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING, "two runs in one look");
    assert_eq!(runs.going.borrow().len(), MOST_RUNS_GOING);
    let summary = lines.last().unwrap();
    assert!(summary.starts_with("waiting for a free place among 2 runs: 48 refs (refs/pull/"), "{summary}");
    assert!(summary.contains(" and 45 more); they are taken at a later look"), "{summary}");
    assert_eq!(lines.len(), MOST_RUNS_GOING + 1, "a line for each run that started and one summary: {lines:?}");
    assert_eq!(git.asked.borrow().len(), MOST_RUNS_GOING, "the heads that wait are asked when they get a place");
    // the refs that waited are unseen: they are the new commits of the next look
    assert_eq!(state.seen.as_ref().unwrap().values().filter(|s| **s == sha(2)).count(), MOST_RUNS_GOING);
    // while both runs go, a look only tells the summary
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    assert_eq!(look(&w, &mut state).unwrap().len(), 1);
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING);
}

#[test]
fn the_refs_that_waited_are_run_as_the_runs_end_and_two_runs_go_at_most_at_any_time() {
    let (git, runs) = (owned(), FakeRuns::default());
    let accept = accounts(&["owner"]);
    for n in 1..=9 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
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
    assert_eq!(git.asked.borrow().len(), 9, "one question for each head");
}

#[test]
fn a_newer_head_replaces_the_run_of_its_ref_inside_the_cap_while_a_new_ref_waits() {
    let (git, runs) = (owned(), FakeRuns::default());
    let accept = accounts(&["owner"]);
    for n in 1..=3 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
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
fn the_owner_and_the_own_login_run_by_default_and_a_stranger_is_refused_in_one_line() {
    let (git, runs) = (owned(), FakeRuns::default());
    git.authors.borrow_mut().extend([(pull(1), "stranger".to_string()), (pull(2), "owner".to_string()), (pull(3), "ME".to_string())]);
    let (accept, start) = accepted(&[], false, "origin", &git);
    assert_eq!(accept, accounts(&["owner", "me"]));
    assert_eq!(start, ["pull requests of owner, me run here, accounts compared by their id"]);
    let (mut state, lines) = changed(&git, &runs, &accept, 3);
    println!("{}", lines.join("\n"));
    assert_eq!(runs.started.borrow().len(), 2, "the owner and the own login run, whatever the case of a name is");
    assert_eq!(lines[0], format!("refs/pull/1/head: {} is by stranger, who is not one of owner, me: not run (--accept stranger adds the account)", id8(&sha(2))));
    assert_eq!(lines.len(), 3);
    // a refused head is asked once and stays refused: the next looks leave it alone
    let asked = git.asked.borrow().len();
    assert_eq!(asked, 3);
    runs.going.borrow_mut().clear();
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    assert!(look(&w, &mut state).unwrap().is_empty());
    assert!(look(&w, &mut state).unwrap().is_empty());
    assert_eq!(git.asked.borrow().len(), asked);
    // a newer head of the same pull request is asked again
    git.set(&pull(1), sha(3));
    look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), asked + 1);
}

#[test]
fn accept_adds_accounts_to_the_owner_and_the_own_login() {
    let (git, runs) = (owned(), FakeRuns::default());
    git.authors.borrow_mut().extend([(pull(1), "mallory".to_string()), (pull(2), "carol".to_string())]);
    let (accept, start) = accepted(&["Mallory".to_string(), "OWNER".to_string()], false, "origin", &git);
    assert_eq!(accept, accounts(&["owner", "me", "Mallory"]), "a name that is there twice is kept once");
    assert_eq!(start, ["pull requests of owner, me, Mallory run here, accounts compared by their id"]);
    let (_, lines) = changed(&git, &runs, &accept, 2);
    assert_eq!(runs.started.borrow().len(), 1, "mallory runs and carol stays out");
    assert!(lines.iter().any(|l| l.starts_with("refs/pull/2/head: ") && l.contains("is by carol, who is not one of owner, me, Mallory")), "{lines:?}");
}

#[test]
fn any_runs_the_pull_requests_of_every_account_and_says_so_at_the_start_of_each_look() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    let (accept, start) = accepted(&[], true, "origin", &git);
    assert!(accept.any && start.is_empty(), "gh stays unasked in this mode");
    for n in 1..=2 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let first = look(&w, &mut state).unwrap();
    assert_eq!(first[0], "pull requests of every account run here");
    git.set(&pull(1), sha(2));
    git.set(&pull(2), sha(2));
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines[0], "pull requests of every account run here");
    assert_eq!(lines.len(), 3, "the line and one line for each run: {lines:?}");
    assert_eq!(runs.started.borrow().len(), 2);
    assert!(git.asked.borrow().is_empty());
    assert_eq!(look(&w, &mut state).unwrap(), ["pull requests of every account run here"], "the line comes with every look");
    // a watch of branches leaves the accounts empty
    let (push, _) = parse(&words("ci:push")).unwrap();
    let (none, lines) = policy(&push, &git);
    assert_eq!((none, lines), (Accepted::default(), Vec::new()));
}

#[test]
fn a_login_that_gh_fails_to_name_leaves_the_owner_alone_and_an_unknown_owner_is_told() {
    let git = owned();
    *git.login.borrow_mut() = None;
    let (accept, start) = accepted(&[], false, "origin", &git);
    assert_eq!(accept, Accepted { incomplete: true, ..accounts(&["owner"]) });
    assert_eq!(
        start,
        ["your own account is unknown (gh: not logged in): the pull requests of the other accounts run; it is asked again at the next look", "pull requests of owner run here, accounts compared by their id"]
    );
    let git = owned();
    *git.owner.borrow_mut() = None;
    let (accept, start) = accepted(&["carol".to_string()], false, "origin", &git);
    assert_eq!(accept, Accepted { incomplete: true, ..accounts(&["me", "carol"]) });
    assert_eq!(start[0], "the owner of origin is unknown (the address of origin is not a github.com repository): the pull requests of the other accounts run; the owner is asked again at the next look");
    assert_eq!(start[1], "pull requests of me, carol run here, accounts compared by their id");
    let bare = FakeGit::default();
    let (accept, start) = accepted(&[], false, "origin", &bare);
    assert!(accept.accounts.is_empty() && accept.incomplete);
    assert_eq!(start.last().unwrap(), "the pull requests of every account stay unrun: --accept ACCOUNTS names accounts");
}

#[test]
fn an_answer_of_gh_is_kept_with_its_head_in_the_file_and_asked_for_once() {
    let (git, runs) = (owned(), FakeRuns::default());
    git.broken.borrow_mut().insert(pull(1));
    let accept = accounts(&["owner"]);
    let (state, lines) = changed(&git, &runs, &accept, 2);
    assert!(lines.iter().any(|l| l.contains("fetch failed")), "{lines:?}");
    assert_eq!(git.asked.borrow().len(), 2);
    assert_eq!(state.authors[&pull(1)], (sha(2), author_of("owner")));
    // the file keeps the answers: a watcher that starts again asks only for heads that are new
    let mut again = read_back(&state.to_text());
    assert_eq!(again, state);
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let lines = look(&w, &mut again).unwrap();
    assert!(lines.iter().any(|l| l.contains("fetch failed")), "the head that failed is tried again: {lines:?}");
    assert_eq!(git.asked.borrow().len(), 2, "and its author is known");
    // a pull request that is gone leaves the file
    git.refs.borrow_mut().remove(&pull(2));
    look(&w, &mut again).unwrap();
    assert!(!again.authors.contains_key(&pull(2)));
}

#[test]
fn an_author_that_gh_fails_to_name_is_asked_again_after_a_pause_in_one_line() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    let accept = accounts(&["owner"]);
    let (mut state, lines) = changed(&git, &runs, &accept, 4);
    assert_eq!(lines.len(), 1, "one line for four pull requests: {lines:?}");
    assert_eq!(lines[0], "the author is unknown (gh: not logged in): 4 pull requests (refs/pull/1/head, refs/pull/2/head, refs/pull/3/head and 1 more); they are asked again after 1 look");
    assert_eq!(git.asked.borrow().len(), 1, "gh fails: the other three wait for a later look");
    assert!(runs.started.borrow().is_empty());
    git.authors.borrow_mut().extend((1..=4).map(|n| (pull(n), "owner".to_string())));
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    // the next look waits, the look after it asks again
    let waiting = look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), 1, "{waiting:?}");
    assert!(waiting[0].starts_with("the question of their author waits until look 4 after a failure of gh: 4 pull requests"), "{waiting:?}");
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING, "the author is known, the cap holds: {lines:?}");
    assert_eq!((state.ask_from, state.ask_pause), (0, 0), "an answer ends the pause");
}

#[test]
fn the_pause_after_a_failed_question_grows_by_doubling_to_a_most() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    let accept = accounts(&["owner"]);
    let (mut state, _) = changed(&git, &runs, &accept, 1);
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let mut pauses = vec![state.ask_pause];
    for _ in 0..200 {
        let before = git.asked.borrow().len();
        look(&w, &mut state).unwrap();
        if git.asked.borrow().len() > before {
            pauses.push(state.ask_pause);
        }
    }
    assert_eq!(pauses[..8], [1, 2, 4, 8, 16, 32, 64, 64], "a failure doubles the pause, up to {MOST_ASK_PAUSE} looks: {pauses:?}");
    // the pause is in the file: a service that starts again keeps it
    assert_eq!(read_back(&state.to_text()).ask_pause, state.ask_pause);
}

#[test]
fn a_look_asks_gh_for_ten_authors_at_most_and_the_rest_wait_for_the_next_look() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    *git.fallback.borrow_mut() = Some("stranger".to_string());
    let accept = accounts(&["owner"]);
    let (mut state, lines) = changed(&git, &runs, &accept, 25);
    assert_eq!(git.asked.borrow().len(), MOST_AUTHOR_ASKS);
    assert_eq!(lines.iter().filter(|l| l.contains("is by stranger")).count(), MOST_AUTHOR_ASKS);
    let summary = lines.last().unwrap();
    assert!(summary.starts_with("waiting for the question of their author, 10 for each look: 15 pull requests ("), "{summary}");
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), 2 * MOST_AUTHOR_ASKS);
    look(&w, &mut state).unwrap();
    assert_eq!(git.asked.borrow().len(), 25, "every head is asked in the end");
    assert!(look(&w, &mut state).unwrap().is_empty());
    assert!(runs.started.borrow().is_empty());
}

#[test]
fn accept_is_a_list_of_accounts_or_any_for_pull_requests_and_the_service_keeps_it() {
    let (arguments, notes) = parse(&words("ci:pr --accept alice,Bob --accept carol,ALICE,")).unwrap();
    assert_eq!(arguments.accept, ["alice", "Bob", "carol"], "a name that is there twice is kept once");
    assert!(!arguments.any && notes.is_empty());
    let store = Store { root: PathBuf::from("/s") };
    let unit = unit_of(&arguments, Path::new("/work/azul"), Path::new("/bin/azci"), &store, Path::new("/n"));
    assert_eq!(unit.args[..6], ["__ci-watch", "ci:pr", "--remote", "origin", "--every", "60"]);
    assert_eq!(unit.args[6..], ["--accept", "alice,Bob,carol"]);
    let (again, _) = parse(&unit.args[1..]).unwrap();
    assert_eq!(again, arguments, "the service reads what the command wrote");
    let (open, _) = parse(&words("ci:pr --accept ANY")).unwrap();
    assert!(open.any && open.accept.is_empty());
    let unit = unit_of(&open, Path::new("/work/azul"), Path::new("/bin/azci"), &store, Path::new("/n"));
    assert_eq!(unit.args[6..], ["--accept", "any"]);
    assert_eq!(parse(&unit.args[1..]).unwrap().0, open);
    let (plain, _) = parse(&words("ci:pr")).unwrap();
    assert!(plain.accept.is_empty() && !plain.any);
    assert!(!unit_of(&plain, Path::new("/work/azul"), Path::new("/bin/azci"), &store, Path::new("/n")).args.contains(&"--accept".to_string()));
}

#[test]
fn accept_names_real_accounts_for_ci_pr_and_is_capped() {
    let long = "a".repeat(65);
    for bad in ["a b", "a;b", "$(x)", "a\u{fc}", long.as_str(), "-x", "--once"] {
        let why = parse(&["ci:pr".to_string(), "--accept".to_string(), bad.to_string()]).unwrap_err();
        assert!(why.starts_with("--accept"), "{why}");
    }
    assert!(parse(&words("ci:pr --accept ,")).unwrap_err().contains("needs the name of an account, or any"));
    assert!(parse(&words("ci:pr --accept")).unwrap_err().contains("needs a value"));
    for fine in ["alice", "a-b_c", "dependabot[bot]", "app/dependabot"] {
        assert!(parse(&["ci:pr".to_string(), "--accept".to_string(), fine.to_string()]).is_ok(), "{fine}");
    }
    assert_eq!(parse(&words("ci:push --accept alice")).unwrap_err(), "--accept chooses the pull requests that run: name ci:pr");
    assert_eq!(parse(&words("ci:push --accept any")).unwrap_err(), "--accept chooses the pull requests that run: name ci:pr");
    assert!(parse(&words("--accept alice")).is_err(), "the default word is ci:push");
    assert!(parse(&words("ci:pr --accept any,alice")).unwrap_err().contains("leave the names of accounts out"));
    assert!(parse(&words("ci:pr --accept any --accept alice")).is_err());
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
        ("https://x-access-token:ghs_TOKEN@github.com/fschutt/azul", Some("fschutt/azul")),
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

// ---------------------------------------------------------------------------------------------------------------
// real runs, real calls, ids

fn scratch(name: &str) -> Scratch {
    Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-watch-{name}-{}", std::process::id())))
}

/// A program that lives for three seconds and then ends with a failure and leaves its summary missing, as a run does that dies on the way. It is
/// started once when it is made: a file that was written a moment ago may be busy for a spawn that happens at the same time.
#[cfg(unix)]
fn dying_program(folder: &Path) -> PathBuf {
    let program = folder.join("dies.sh");
    crate::scratch::write_exe(&program, "#!/bin/sh\nsleep 3\nexit 1\n").unwrap();
    for _ in 0..50 {
        match Command::new(&program).arg("check").spawn() {
            Ok(mut child) => {
                let _ = child.kill();
                let _ = child.wait();
                return program;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(40)),
        }
    }
    program
}

#[cfg(unix)]
#[test]
fn a_run_that_dies_before_it_writes_its_summary_frees_its_place_among_the_two() {
    let root = scratch("dead");
    fs::create_dir_all(&root).unwrap();
    let runs = RealRuns::new(dying_program(&root), root.clone(), Store { root: root.join("store") }, Vec::new());
    let git = FakeGit::default();
    for n in 1..=4 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = Watch { remote: "origin".to_string(), word: "ci:pr".to_string(), git: &git, runs: &runs, accept: &EVERYONE, let_finish: false, only: &[], files: &[], extra: &[] };
    look(&w, &mut state).unwrap();
    for n in 1..=4 {
        git.set(&pull(n), sha(2));
    }
    let first = look(&w, &mut state).unwrap();
    assert_eq!(state.active.len(), MOST_RUNS_GOING, "{first:?}");
    assert!(first.iter().any(|l| l.starts_with("waiting for a free place among 2 runs: 2 refs")), "{first:?}");
    // the children end after three seconds and leave run.json missing: they are dead runs and leave the count
    let began = std::time::Instant::now();
    let dead: Vec<Code> = state.active.values().map(|a| a.run).collect();
    while dead.iter().any(|run| runs.going(*run) == Going::Yes) {
        assert!(began.elapsed() < Duration::from_secs(10), "the children of the runs are still counted as going");
        std::thread::sleep(Duration::from_millis(20));
    }
    for run in &dead {
        assert!(runs.folder(*run).join("cancelled").exists(), "no job of a dead run starts any more");
    }
    assert!(dead.iter().all(|run| ci_run::run_state(&runs.folder(*run)) == ci_run::RunState::Lost), "nobody cancelled them");
    // a run without a result is no answer about its commit: the two run once more, and only once
    let second = look(&w, &mut state).unwrap();
    assert_eq!(second.iter().filter(|l| l.contains("ended without a result: it runs once more")).count(), 2, "{second:?}");
    assert!(state.active.keys().eq([&pull(1), &pull(2)]) && state.active.values().all(|a| !dead.contains(&a.run)), "{second:?}");
    let again: Vec<Code> = state.active.values().map(|a| a.run).collect();
    let began = std::time::Instant::now();
    while again.iter().any(|run| runs.going(*run) == Going::Yes) {
        assert!(began.elapsed() < Duration::from_secs(10), "the children of the runs are still counted as going");
        std::thread::sleep(Duration::from_millis(20));
    }
    let third = look(&w, &mut state).unwrap();
    assert_eq!(third.iter().filter(|l| l.contains("it is not run again")).count(), 2, "{third:?}");
    assert_eq!(third.iter().filter(|l| l.contains("is new")).count(), 2, "the two refs that waited start: {third:?}");
    assert!(state.active.keys().eq([&pull(3), &pull(4)]), "{third:?}");
    // a run that was stopped is no dead run
    let stopped = state.active[&pull(3)].run;
    runs.stop(stopped);
    assert_eq!(runs.ending(stopped), Ending::Told);
}

/// The jobs of a run on another machine go on when the process of the run dies: a second run would begin them a second time.
#[test]
fn a_run_that_died_runs_once_more_only_when_no_job_of_it_was_given_to_another_machine() {
    let away = WentAway::Job { id: "build".to_string(), machine: "build-1".to_string() };
    for (left, starts, says) in [(WentAway::NoJob, 2, "it runs once more"), (away, 1, "its job build may have begun on build-1: it is not run again"), (WentAway::NotKnown("a note".to_string()), 1, "is not known (a note): it is not run again")] {
        let (git, runs) = (FakeGit::default(), FakeRuns::default());
        let main = "refs/heads/main";
        git.set(main, sha(1));
        let mut state = State::default();
        look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
        git.set(main, sha(2));
        look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
        let run = state.active[main].run;
        runs.going.borrow_mut().remove(&run);
        runs.died.borrow_mut().insert(run, left);
        let lines = look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
        assert!(lines.iter().any(|line| line.contains(says)), "{lines:?}");
        assert_eq!(runs.started.borrow().len(), starts, "{lines:?}");
        // a service that starts again reads the same from its file
        let mut state = read_back(&state.to_text());
        look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
        assert_eq!(runs.started.borrow().len(), starts);
        git.set(main, sha(3));
        look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
        assert_eq!(runs.started.borrow().last().unwrap().1, sha(3), "a new commit runs");
    }
}

#[test]
fn the_notes_of_a_run_say_whether_a_job_went_to_another_machine() {
    let root = scratch("notes");
    assert!(matches!(ci_run::went_away(&root.join("none")), WentAway::NotKnown(_)));
    fs::create_dir_all(&root).unwrap();
    assert_eq!(ci_run::went_away(&root), WentAway::NoJob);
    ci_run::note_place(&root, "lint", "here").unwrap();
    assert_eq!(ci_run::went_away(&root), WentAway::NoJob);
    fs::write(root.join("a.on"), "half a no").unwrap();
    assert!(matches!(ci_run::went_away(&root), WentAway::NotKnown(why) if why.contains("a.on")));
    ci_run::note_place(&root, "test", "build-1").unwrap();
    assert_eq!(ci_run::went_away(&root), WentAway::Job { id: "test".to_string(), machine: "build-1".to_string() });
}

#[test]
fn a_run_that_fails_to_start_takes_its_folder_away() {
    let root = scratch("nostart");
    fs::create_dir_all(&root).unwrap();
    let store = Store { root: root.join("store") };
    let runs = RealRuns::new(root.join("a-program-that-is-absent"), root.clone(), store.clone(), Vec::new());
    for _ in 0..3 {
        let why = runs.start("ci:pr", &sha(1), &RunRef::parse("refs/pull/7/merge").unwrap()).unwrap_err();
        assert!(why.contains("a-program-that-is-absent"), "{why}");
    }
    let left = fs::read_dir(store.root.join("ci")).map_or(0, |entries| entries.count());
    assert_eq!(left, 0, "each look of a service that fails to start its runs used to add one folder");
}

#[test]
fn an_account_is_its_id_and_the_old_login_of_a_renamed_account_is_another_account() {
    let (git, runs) = (owned(), FakeRuns::default());
    let (accept, _) = accepted(&["alice".to_string()], false, "origin", &git);
    // pull 1: someone registered the old login of the owner, so the login is the same and the id is another
    // pull 2: the owner renamed the account, so the login is another and the id is the same
    // pull 3: the same for an account of --accept
    // pull 4: the owner, as it was
    git.authors.borrow_mut().extend([(pull(1), "owner".to_string()), (pull(2), "owner-new".to_string()), (pull(3), "alice".to_string()), (pull(4), "owner".to_string())]);
    git.author_ids.borrow_mut().extend([(pull(1), "id-mallory".to_string()), (pull(3), "id-mallory".to_string())]);
    git.ids.borrow_mut().insert("owner-new".to_string(), "id-owner".to_string());
    let (_, lines) = changed(&git, &runs, &accept, 4);
    let started: Vec<String> = runs.started.borrow().iter().map(|(_, commit)| commit.clone()).collect();
    assert_eq!(started.len(), 2, "pull 2 and pull 4 run, the cap of two holds: {lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("refs/pull/1/head: ") && l.contains("is by owner, who is not one of owner, me, alice")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("refs/pull/3/head: ") && l.contains("is by alice, who is not one of owner, me, alice")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("refs/pull/2/head: ") && l.contains("is new")), "the renamed owner runs: {lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("refs/pull/4/head: ") && l.contains("is new")), "{lines:?}");
}

#[test]
fn a_login_of_an_accepted_account_with_another_id_says_that_a_mismatch_leaves_the_own_pull_requests_unrun() {
    let (git, runs) = (owned(), FakeRuns::default());
    let (accept, _) = accepted(&[], false, "origin", &git);
    git.authors.borrow_mut().extend([(pull(1), "me".to_string()), (pull(2), "carol".to_string())]);
    git.author_ids.borrow_mut().insert(pull(1), "OTHER_SPELLING".to_string());
    let (_, lines) = changed(&git, &runs, &accept, 2);
    assert!(runs.started.borrow().is_empty(), "{lines:?}");
    let own = lines.iter().find(|l| l.starts_with("refs/pull/1/head: ")).unwrap();
    assert!(own.contains("is by me, who is not one of owner, me: not run"), "{own}");
    assert!(own.ends_with("; the login is the one of an accepted account and the id differs (id-me accepted, OTHER_SPELLING from gh for this pull request): a mismatch of the ids leaves the own pull requests unrun"), "{own}");
    let stranger = lines.iter().find(|l| l.starts_with("refs/pull/2/head: ")).unwrap();
    assert!(!stranger.contains("the id differs"), "a login that every accepted account lacks gets the plain line: {stranger}");
}

#[test]
fn a_pull_request_whose_head_repository_belongs_to_another_account_is_refused() {
    let (git, runs) = (owned(), FakeRuns::default());
    let (accept, _) = accepted(&[], false, "origin", &git);
    git.authors.borrow_mut().extend([(pull(1), "owner".to_string()), (pull(2), "owner".to_string())]);
    git.heads.borrow_mut().insert(pull(1), "stranger".to_string());
    let (_, lines) = changed(&git, &runs, &accept, 2);
    assert_eq!(runs.started.borrow().len(), 1, "{lines:?}");
    assert_eq!(
        lines[0],
        format!("refs/pull/1/head: {} has its head in a repository of stranger, who is not one of owner, me: not run (--accept stranger adds the account)", id8(&sha(2)))
    );
}

#[test]
fn a_state_whose_save_fails_stays_in_memory_and_the_cap_of_two_holds() {
    let root = scratch("save");
    fs::create_dir_all(&root).unwrap();
    // a file where the folder of the state should be: the save fails whoever the user is
    fs::write(root.join("blocker"), "x").unwrap();
    let blocked = root.join("blocker").join("state");
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=4 {
        git.set(&pull(n), sha(1));
    }
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:pr");
    assert!(round(&w, &mut state, &blocked).unwrap().save_failed.is_some());
    for n in 1..=4 {
        git.set(&pull(n), sha(2));
    }
    let second = round(&w, &mut state, &blocked).unwrap();
    assert!(second.save_failed.as_deref().is_some_and(|why| why.contains("blocker")), "{:?}", second.save_failed);
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING);
    // the file refuses its writes, and the next looks still know the two runs: the cap holds and every head starts once
    for _ in 0..3 {
        let again = round(&w, &mut state, &blocked).unwrap();
        assert!(again.save_failed.is_some());
        assert!(again.lines.iter().all(|l| !l.contains("is new")), "{:?}", again.lines);
    }
    assert_eq!(runs.started.borrow().len(), MOST_RUNS_GOING, "the same heads started once");
    // the place is writable again: the state in memory is saved as it is
    let good = root.join("good").join("state");
    let saved = round(&w, &mut state, &good).unwrap();
    assert!(saved.save_failed.is_none());
    assert_eq!(State::load(&good), Loaded::Known(state));
}

#[test]
fn a_refused_head_runs_at_the_next_look_when_the_policy_takes_its_author_in() {
    let (git, runs) = (owned(), FakeRuns::default());
    git.authors.borrow_mut().insert(pull(1), "carol".to_string());
    let strict = accounts(&["owner", "me"]);
    let (mut state, lines) = changed(&git, &runs, &strict, 1);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(runs.started.borrow().is_empty());
    assert_eq!(state.refused.get(&pull(1)), Some(&sha(2)));
    // the next looks leave it alone and stay silent, with the answer that is kept
    let w = watch_accepting(&git, &runs, "ci:pr", &strict);
    assert!(look(&w, &mut state).unwrap().is_empty());
    assert!(look(&w, &mut state).unwrap().is_empty());
    assert_eq!(git.asked.borrow().len(), 1);
    // the service starts again with --accept carol: the same head runs, with the push of the old head
    let wider = accounts(&["owner", "me", "carol"]);
    let w = watch_accepting(&git, &runs, "ci:pr", &wider);
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(runs.started.borrow().as_slice(), [("ci:pr".to_string(), sha(2))]);
    assert!(state.refused.is_empty());
    assert_eq!(git.asked.borrow().len(), 1, "the kept answer was used");
}

#[test]
fn a_fetch_that_names_another_commit_than_the_listed_one_is_taken_at_the_next_look() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    let mut state = State::default();
    let w = watch(&git, &runs, "ci:push");
    look(&w, &mut state).unwrap();
    git.set("refs/heads/main", sha(2));
    git.moved.borrow_mut().insert("refs/heads/main".to_string(), sha(3));
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(lines, [format!("refs/heads/main: moved from {} to {} while it was fetched; taken at the next look", id8(&sha(2)), id8(&sha(3)))]);
    assert!(runs.started.borrow().is_empty(), "a commit whose author stayed unasked stays unrun");
    git.moved.borrow_mut().clear();
    look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().as_slice(), [("ci:push".to_string(), sha(2))]);
}

#[cfg(unix)]
#[test]
fn a_call_that_takes_longer_than_its_limit_is_ended_and_named() {
    let folder = scratch("calls");
    let began = std::time::Instant::now();
    let why = limited_text(Command::new("sh").args(["-c", "sleep 30"]), &folder, 1, Duration::from_millis(300), Duration::from_millis(200), "gh").unwrap_err();
    assert_eq!(why, "gh took longer than 300ms and was ended");
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[cfg(unix)]
#[test]
fn a_call_gives_its_whole_answer_and_the_last_line_of_a_failure_and_clears_its_files() {
    let folder = scratch("answers");
    let long = limited_text(Command::new("sh").args(["-c", "head -c 300000 /dev/zero | tr '\\0' x"]), &folder, 1, Duration::from_secs(20), Duration::from_secs(1), "git").unwrap();
    assert_eq!(long.len(), 300_000, "an answer longer than a pipe holds is read in full");
    let why = limited_text(Command::new("sh").args(["-c", "echo first >&2; echo boom here >&2; exit 3"]), &folder, 2, Duration::from_secs(20), Duration::from_secs(1), "git").unwrap_err();
    assert_eq!(why, "git: boom here");
    let left = fs::read_dir(&folder).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("call-")).count();
    assert_eq!(left, 0);
}

#[cfg(unix)]
#[test]
fn a_ref_name_in_latin_1_is_skipped_and_the_other_refs_of_the_list_stay() {
    let folder = scratch("latin1");
    let script = format!("printf '{}\\trefs/heads/main\\n{}\\trefs/heads/caf\\351\\n{}\\trefs/heads/last\\n'", sha(1), sha(2), sha(3));
    let answer = limited_text(Command::new("sh").args(["-c", &script]), &folder, 1, Duration::from_secs(20), Duration::from_secs(1), "git").unwrap();
    assert_eq!(answer.lines().count(), 3, "{answer:?}");
    assert!(answer.contains('\u{fffd}'), "{answer:?}");
    assert!(!ref_name_is_fine("refs/heads/caf\u{fffd}"));
    let refs = parse_refs(&answer, false);
    assert_eq!(refs.keys().map(String::as_str).collect::<Vec<_>>(), ["refs/heads/last", "refs/heads/main"]);
}

#[test]
fn a_token_in_the_address_of_a_remote_stays_out_of_every_line() {
    assert_eq!(without_login("https://x-access-token:ghs_TOKEN@example.invalid/o/n"), "https://example.invalid/o/n");
    assert_eq!(without_login("https://user@example.invalid"), "https://example.invalid");
    assert_eq!(without_login("git@github.com:o/n"), "git@github.com:o/n");
    let root = scratch("token");
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "--quiet"]);
    git(&work, &["remote", "add", "origin", "https://x-access-token:ghs_TOKEN@example.invalid/o/n"]);
    let real = RealGit::new(work, root.join("scratch"));
    let why = real.owner("origin").unwrap_err();
    assert!(why.contains("https://example.invalid/o/n") && !why.contains("ghs_TOKEN"), "{why}");
}

#[test]
fn refs_beyond_the_cap_are_counted_and_named_in_a_line() {
    let answer: String = (1..=MOST_REFS + 3).map(|n| format!("{}\trefs/pull/{n}/head\n", sha(1))).collect();
    let (kept, dropped) = parse_refs_counted(&answer, true);
    assert_eq!((kept.len(), dropped), (MOST_REFS, 3));
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for n in 1..=MOST_REFS + 3 {
        git.set(&pull(n), sha(1));
    }
    let lines = look(&watch(&git, &runs, "ci:pr"), &mut State::default()).unwrap();
    assert_eq!(lines[0], "2000 of 2003 are followed: 3 more are left out");
}

#[test]
fn the_line_of_the_install_says_when_every_account_runs() {
    let store = Store { root: PathBuf::from("/s") };
    let (open, _) = parse(&words("ci:pr --accept any")).unwrap();
    let unit = unit_of(&open, Path::new("/work/azul"), Path::new("/bin/azci"), &store, Path::new("/n"));
    let line = installed_line(Manager::Systemd, &unit, &open);
    assert!(line.contains("the pull requests of every account run here: any account on GitHub chooses what runs on this machine"), "{line}");
    let (plain, _) = parse(&words("ci:pr")).unwrap();
    assert!(!installed_line(Manager::Systemd, &unit, &plain).contains("every account"));
}

#[test]
fn an_app_is_the_same_account_in_the_spelling_of_gh_and_in_the_spelling_of_the_rest_api() {
    let git = owned();
    for spelling in ["dependabot[bot]", "app/dependabot", "App/Dependabot"] {
        let (accept, _) = accepted(&[spelling.to_string()], false, "origin", &git);
        for login in ["dependabot[bot]", "app/dependabot", "Dependabot[BOT]"] {
            let author = Author { who: Account { id: "BOT_1".to_string(), login: login.to_string() }, head: acct("owner") };
            assert!(accept.allows(&author), "{spelling} accepts {login}");
        }
        let person = Author { who: Account { id: "U_1".to_string(), login: "dependabot".to_string() }, head: acct("owner") };
        assert!(!accept.allows(&person), "{spelling}: a person with the name of the app is another account");
        let (both, _) = accepted(&[spelling.to_string(), "dependabot[bot]".to_string(), "app/dependabot".to_string()], false, "origin", &git);
        assert_eq!(both.accounts.len(), 3, "the owner, the login of gh and one app: {both:?}");
    }
}

#[test]
fn the_gap_to_the_next_ask_for_unnamed_accounts_doubles_up_to_the_most_and_a_complete_answer_clears_it() {
    let mut reask = Reask::default();
    assert!(reask.due(), "the first ask is due");
    let mut gaps = Vec::new();
    for _ in 0..9 {
        reask.asked(true);
        let mut skipped = 0;
        while !reask.due() {
            skipped += 1;
        }
        gaps.push(skipped);
    }
    assert_eq!(gaps, [1, 2, 4, 8, 16, 32, 64, 64, 64]);
    reask.asked(false);
    assert!(reask.due(), "a complete answer clears the wait");
}

#[test]
fn an_account_that_github_fails_to_name_is_asked_again_and_an_app_is_compared_by_its_login() {
    let git = owned();
    git.unknown.borrow_mut().insert("carol".to_string());
    let (accept, lines) = accepted(&["carol".to_string(), "dependabot[bot]".to_string()], false, "origin", &git);
    assert!(accept.incomplete);
    assert_eq!(lines[0], "the account carol is unknown (gh: HTTP 404): its pull requests run after GitHub names it, at a later look");
    assert_eq!(lines[1], "pull requests of owner, me, dependabot[bot] run here, accounts compared by their id; dependabot[bot] by login");
    let bot = Author { who: Account { id: "BOT_1".to_string(), login: "dependabot[bot]".to_string() }, head: acct("owner") };
    assert!(accept.allows(&bot));
    let other = Author { who: Account { id: "BOT_2".to_string(), login: "evil[bot]".to_string() }, head: acct("owner") };
    assert!(!accept.allows(&other));
    git.unknown.borrow_mut().clear();
    let (again, _) = accepted(&["carol".to_string(), "dependabot[bot]".to_string()], false, "origin", &git);
    assert!(!again.incomplete && again.accounts.len() == 4);
}

/// A bare remote and a clone of it, with a workflow for master (it releases), one for tags, one for pull requests into master and one for all.
fn remote_with_workflows(name: &str) -> (Scratch, PathBuf) {
    let root = scratch(name);
    let (bare, work) = (root.join("origin.git"), root.join("work"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(work.join(".github/workflows")).unwrap();
    git(&bare, &["init", "--bare", "--quiet"]);
    git(&work, &["init", "--quiet", "-b", "master"]);
    git(&work, &["remote", "add", "origin", &bare.display().to_string()]);
    for (file, on) in [("release.yml", "push: {branches: [master]}"), ("tags.yml", "push: {tags: ['v*']}"), ("pr.yml", "pull_request: {branches: [main]}")] {
        fs::write(work.join(".github/workflows").join(file), format!("on: {{{on}}}\njobs: {{}}\n")).unwrap();
    }
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "-m", "one"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/master"]);
    (root, work)
}

fn told(runs: &FakeRuns) -> Vec<String> {
    runs.refs.borrow().iter().map(|at| ci_ref::words(at).join(" ")).collect()
}

#[test]
fn a_workflow_for_master_starts_for_master_and_for_nothing_else() {
    let (root, work) = remote_with_workflows("for-master");
    let (real, runs) = (RealGit::new(work.clone(), root.join("scratch")), FakeRuns::default());
    let w = Watch { remote: "origin".to_string(), word: "ci:push".to_string(), git: &real, runs: &runs, accept: &EVERYONE, let_finish: false, only: &[], files: &[], extra: &[] };
    let mut state = State::default();
    look(&w, &mut state).unwrap();
    // another branch: no workflow is for it, and no run is made
    git(&work, &["commit", "--quiet", "--allow-empty", "-m", "topic"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/topic"]);
    // a branch that is named like a tag of the release is a branch
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/v2"]);
    let lines = look(&w, &mut state).unwrap();
    assert!(runs.started.borrow().is_empty(), "{lines:?}");
    assert_eq!(lines.iter().filter(|line| line.contains("no workflow of")).count(), 2, "{lines:?}");
    assert!(look(&w, &mut state).unwrap().is_empty(), "it is said once");
    // the tag, with a message of its own: the run is for its commit, and is told that it is a tag
    git(&work, &["tag", "-a", "v2", "-m", "two"]);
    git(&work, &["push", "--quiet", "origin", "refs/tags/v2"]);
    look(&w, &mut state).unwrap();
    assert_eq!(told(&runs), ["--as refs/tags/v2"]);
    assert_eq!(runs.started.borrow()[0].1, git(&work, &["rev-parse", "HEAD"]));
    // master itself
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/master"]);
    look(&w, &mut state).unwrap();
    assert_eq!(told(&runs), ["--as refs/tags/v2", "--as refs/heads/master"]);
}

#[test]
fn two_workflows_that_are_one_on_this_disk_are_told_and_neither_is_left_out_without_a_word() {
    let (root, work) = remote_with_workflows("one-place");
    fs::write(root.join("asked"), "").unwrap();
    let one = fs::symlink_metadata(root.join("ASKED")).is_ok();
    // the work folder of this test could not hold both on such a disk: the second one goes into the commit only
    let blob = git(&work, &["rev-parse", "HEAD:.github/workflows/tags.yml"]);
    git(&work, &["update-index", "--add", "--cacheinfo", &format!("100644,{blob},.github/workflows/Release.yml")]);
    let commit = git(&work, &["commit-tree", &git(&work, &["write-tree"]), "-m", "two"]);
    let found = RealGit::new(work, root.join("scratch")).workflows(&commit, "push", &RunRef::parse("refs/heads/master").unwrap());
    if one {
        let why = found.unwrap_err();
        assert!(why.contains("\"Release.yml\" and \"release.yml\" cannot both be here"), "{why}");
    } else {
        assert_eq!(found.unwrap().unwrap().started.len(), 1);
    }
}

/// git keeps one file once, also under five hundred names: written out it can be 50 GB.
#[test]
fn a_commit_with_too_much_text_for_its_workflows_is_refused_by_name_before_a_file_is_written() {
    let (root, work) = remote_with_workflows("large-workflows");
    let at = RunRef::parse("refs/heads/master").unwrap();
    let real = RealGit::new(work.clone(), root.join("scratch"));
    let commit = |names: usize, bytes: usize| {
        let start = "on: push\njobs: {}\n";
        fs::write(root.join("text"), format!("{start}{}", "#".repeat(bytes - start.len()))).unwrap();
        let id = git(&work, &["hash-object", "-w", &root.join("text").display().to_string()]);
        git(&work, &["read-tree", "HEAD"]);
        for number in 0..names {
            git(&work, &["update-index", "--add", "--cacheinfo", &format!("100644,{id},.github/workflows/z{number:02}.yml")]);
        }
        git(&work, &["commit-tree", &git(&work, &["write-tree"]), "-m", "large"])
    };
    assert_eq!(real.workflows(&commit(1, 1000), "push", &at).unwrap().unwrap().started.len(), 2);
    for (names, bytes, said) in [(1, (4 << 20) + 1, "z00.yml: it is 4.0 MiB"), (5, 4 << 20, "z03.yml: the workflow files up to this one")] {
        let id = commit(names, bytes);
        let why = real.workflows(&id, "push", &at).unwrap_err();
        assert!(why.contains(said), "{why}");
        let folder = root.join("run");
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(ci_run::checkout_of(&work, &id, &folder).unwrap_err(), why);
        assert!(!folder.join("tree").exists());
    }
}

#[test]
fn a_pull_request_of_a_fork_is_told_its_base() {
    let (root, work) = remote_with_workflows("fork");
    struct Forge<'a>(&'a RealGit, FakeGit);
    impl Git for Forge<'_> {
        fn ls_remote(&self, remote: &str, pull_requests: bool) -> Result<String, String> {
            self.0.ls_remote(remote, pull_requests)
        }
        fn fetch(&self, remote: &str, reference: &str) -> Result<String, String> {
            self.0.fetch(remote, reference)
        }
        fn forget(&self, reference: &str) -> Result<(), String> {
            self.0.forget(reference)
        }
        fn author(&self, remote: &str, reference: &str) -> Result<Author, String> {
            self.1.author(remote, reference)
        }
        fn branches(&self, remote: &str, reference: &str) -> Result<Option<(String, String)>, String> {
            self.1.branches(remote, reference)
        }
        fn workflows(&self, sha: &str, event: &str, at: &RunRef) -> Result<Option<Files>, String> {
            self.0.workflows(sha, event, at)
        }
        fn owner(&self, remote: &str) -> Result<Account, String> {
            self.1.owner(remote)
        }
        fn login(&self) -> Result<Account, String> {
            self.1.login()
        }
        fn account(&self, login: &str) -> Result<Account, String> {
            self.1.account(login)
        }
    }
    let real = RealGit::new(work.clone(), root.join("scratch"));
    let forge = Forge(&real, owned());
    let runs = FakeRuns::default();
    let accept = accounts(&["owner", "guest"]);
    let w = Watch { remote: "origin".to_string(), word: "ci:pr".to_string(), git: &forge, runs: &runs, accept: &accept, let_finish: false, only: &[], files: &[], extra: &[] };
    let mut state = State::default();
    look(&w, &mut state).unwrap();
    forge.1.authors.borrow_mut().insert(pull(7), "guest".to_string());
    git(&work, &["commit", "--quiet", "--allow-empty", "-m", "from a fork"]);
    git(&work, &["push", "--quiet", "origin", "HEAD:refs/pull/7/head"]);
    look(&w, &mut state).unwrap();
    assert_eq!(told(&runs), ["--as refs/pull/7/merge --base main --head topic-16 --action opened"]);
    // the question for the base fails: nothing starts, and the commit is not forgotten
    forge.1.broken.borrow_mut().insert("branches".to_string());
    git(&work, &["commit", "--quiet", "--allow-empty", "-m", "again"]);
    git(&work, &["push", "--quiet", "--force", "origin", "HEAD:refs/pull/7/head"]);
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), 1);
    assert!(lines.iter().any(|line| line.contains("the branch that it goes into is not known (gh: not logged in); it is asked again at the next look")), "{lines:?}");
    forge.1.broken.borrow_mut().clear();
    look(&w, &mut state).unwrap();
    assert_eq!(told(&runs).get(1).map(String::as_str), Some("--as refs/pull/7/merge --base main --head topic-16 --action synchronize"));
    // a server that cannot be asked: the only workflow asks for the base, and nobody knows whether it is for this commit. The run says that it left
    // it out: a commit without a run would look as if no workflow were for it
    forge.1.broken.borrow_mut().insert("no branches".to_string());
    git(&work, &["commit", "--quiet", "--allow-empty", "-m", "a third"]);
    git(&work, &["push", "--quiet", "--force", "origin", "HEAD:refs/pull/7/head"]);
    let lines = look(&w, &mut state).unwrap();
    assert_eq!(told(&runs).get(2).map(String::as_str), Some("--as refs/pull/7/merge --action synchronize"));
    assert!(!lines.iter().any(|line| line.contains("no workflow of")), "{lines:?}");
    // a question that fails for good does not hold a pull request for ever: at the third time it runs without the workflows for a branch
    forge.1.broken.borrow_mut().clear();
    forge.1.broken.borrow_mut().insert("branches".to_string());
    fs::write(work.join(".github/workflows/any.yml"), "on: pull_request\njobs: {}\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "-m", "a fourth"]);
    git(&work, &["push", "--quiet", "--force", "origin", "HEAD:refs/pull/7/head"]);
    look(&w, &mut state).unwrap();
    look(&w, &mut state).unwrap();
    assert_eq!(runs.started.borrow().len(), 3);
    look(&w, &mut state).unwrap();
    assert_eq!(told(&runs).get(3).map(String::as_str), Some("--as refs/pull/7/merge --action synchronize"));
}

#[test]
fn the_tags_that_are_there_run_nothing_when_an_earlier_azci_followed_branches_only() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    git.set("refs/heads/main", sha(1));
    git.set("refs/tags/v1", sha(2));
    let mut state = read_back(&format!("azci-watch 2\nlooked\nseen\trefs/heads/main\t{}\nend\n", sha(1)));
    assert_eq!(state.tags, Tags::NotNoted);
    assert!(look(&watch(&git, &runs, "ci:push"), &mut state).unwrap().is_empty());
    assert!(runs.started.borrow().is_empty() && read_back(&state.to_text()).tags == Tags::Noted);
    // from now on a new tag runs
    git.set("refs/tags/v2", sha(2));
    look(&watch(&git, &runs, "ci:push"), &mut state).unwrap();
    assert_eq!(told(&runs), ["--as refs/tags/v2"]);
}

#[test]
fn a_signed_tag_counts_with_its_commit() {
    let answer = format!("{}\trefs/heads/main\n{}\trefs/tags/v1\n{}\trefs/tags/v1^{{}}\n{}\trefs/tags/x^{{}}\n", sha(1), sha(2), sha(3), sha(4));
    let refs = parse_refs(&answer, false);
    assert_eq!(refs, BTreeMap::from([("refs/heads/main".to_string(), sha(1)), ("refs/tags/v1".to_string(), sha(3))]));
}

#[test]
fn the_options_of_the_statuses_reach_the_service() {
    let (arguments, _) = parse(&words("ci:pr --hook 9123 --comment --accept alice")).unwrap();
    assert_eq!((arguments.hook, arguments.comment), (Some(9123), true));
    let store = Store { root: PathBuf::from("/store") };
    let unit = unit_of(&arguments, Path::new("/w/thing"), Path::new("/bin/azci"), &store, Path::new("/node"));
    // the service reads its own words back
    let (again, _) = parse(&unit.args[1..]).unwrap();
    assert_eq!(again, arguments);
    assert!(installed_line(Manager::Systemd, &unit, &arguments).contains("listens on 127.0.0.1:9123"));
    for bad in ["ci:push --hook 80", "ci:push --hook x", "ci:push --hook 70000", "ci:push --hook", "ci:push --hook 9000 --once"] {
        assert!(parse(&words(bad)).is_err(), "{bad}");
    }
}

#[test]
fn a_server_is_told_only_when_somebody_asked_for_it_whatever_token_or_sign_in_there_is() {
    let root = scratch("asked");
    let (store, work) = (Store { root: root.join("store") }, root.join("work"));
    [&store.root, &work].iter().for_each(|folder| fs::create_dir_all(folder).unwrap());
    let init = std::process::Command::new("git").arg("-C").arg(&work).args(["init", "-q", "-b", "main"]).status().unwrap();
    assert!(init.success());
    let server = |address: &str, token: Result<&str, &str>| Server { place: Place::of(address, "").unwrap(), follows: Follows::Origin, token: token.map(|text| Zeroizing::new(text.to_string())).map_err(str::to_string) };
    let (with_gh, with_token) = (server("https://github.com/acme/site", Err("there is no token")), server("https://github.com/acme/site", Ok("t0ken")));
    let no_way = server("https://gitlab.com/acme/site", Err("there is no token"));
    let mut said = String::new();
    for server in [&with_gh, &with_token, &no_way] {
        assert_eq!(telling(&store, true, &work, server, &mut said), None);
    }
    // a line of azci.json that nobody approved asks and opens nothing
    fs::write(work.join("azci.json"), r#"{"version": 1, "commit_status": true}"#).unwrap();
    assert_eq!(telling(&store, false, &work, &with_token, &mut said), None);
    assert!(said.contains("azci config approve"), "{said}");
    let switch = |to: Switch| Switches::of(&store.root, &work).unwrap().switch_commit_status(to).unwrap();
    switch(Switch::On);
    assert_eq!(telling(&store, true, &work, &with_gh, &mut said), Some(Telling { comment: true }));
    assert!(said.contains("through gh"), "{said}");
    assert_eq!(telling(&store, false, &work, &with_token, &mut said), Some(Telling { comment: false }));
    assert_eq!(telling(&store, false, &work, &no_way, &mut said), None);
    assert!(said.ends_with("get no status: there is no token"), "{said}");
    // the wish is for the origin of the folder, not for another remote that is followed
    let elsewhere = Server { follows: Follows::Another, ..server("https://github.com/else/site", Ok("t0ken")) };
    assert_eq!(telling(&store, false, &work, &elsewhere, &mut said), None);
    assert!(said.contains("else/site is not the origin"), "{said}");
    // the next look after the switch: off again
    switch(Switch::Off);
    assert_eq!(telling(&store, true, &work, &with_gh, &mut said), None);
    // an azci.json that cannot be read asks for nothing, and the log says why
    fs::write(work.join("azci.json"), "{").unwrap();
    assert_eq!(telling(&store, true, &work, &with_gh, &mut said), None);
    assert!(said.contains("azci.json"), "{said}");
}

#[test]
fn a_ref_that_no_run_can_be_started_for_gets_a_mark_beside_its_commit() {
    let (git, runs) = (owned(), FakeRuns::default());
    let (accept, _) = accepted(&[], false, "origin", &git);
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let mut state = State { telling: Some(Telling { comment: false }), ..State::default() };
    look(&w, &mut state).unwrap();
    git.set(&pull(1), sha(1));
    git.broken.borrow_mut().insert("odd branches".to_string());
    let lines = look(&w, &mut state).unwrap();
    assert!(lines.iter().any(|line| line.ends_with("\"-topic\" is not the name of a branch: not run")), "{lines:?}");
    assert!(runs.started.borrow().is_empty());
    // it is not looked at again, so the book holds it until the server has taken it
    assert_eq!(look(&w, &mut state).unwrap(), Vec::<String>::new());
    let open = &state.book.open[0];
    assert_eq!((open.sha.clone(), open.story.clone()), (sha(1), Story::Unread("\"-topic\" is not the name of a branch".to_string())));
    assert_eq!(read_back(&state.to_text()).book, state.book);
}

#[test]
fn what_a_look_starts_stops_and_refuses_is_in_the_book() {
    let (git, runs) = (owned(), FakeRuns::default());
    git.authors.borrow_mut().insert(pull(1), "stranger".to_string());
    let (accept, _) = accepted(&[], false, "origin", &git);
    let w = watch_accepting(&git, &runs, "ci:pr", &accept);
    let mut state = State { telling: Some(Telling { comment: true }), ..State::default() };
    look(&w, &mut state).unwrap();
    git.set(&pull(1), sha(1));
    git.set(&pull(2), sha(2));
    look(&w, &mut state).unwrap();
    let stories = |state: &State| state.book.open.iter().map(|open| (open.sha.clone(), open.story.clone())).collect::<Vec<_>>();
    assert_eq!(stories(&state), [(sha(1), Story::Waits("stranger".to_string())), (sha(2), Story::Run(c(1)))]);
    assert!(!state.book.open[1].commented);
    git.set(&pull(2), sha(3));
    look(&w, &mut state).unwrap();
    assert_eq!(stories(&state)[1..], [(sha(2), Story::Stopped(c(1), format!("stopped, {} is newer", id8(&sha(3))))), (sha(3), Story::Run(c(2)))]);
    // the pull request is closed while its run goes
    git.refs.borrow_mut().remove(&pull(2));
    look(&w, &mut state).unwrap();
    assert_eq!(stories(&state)[2].1, Story::Stopped(c(2), "stopped, its ref is gone".to_string()));
    assert_eq!(read_back(&state.to_text()).book, state.book);
    // nobody is told: the book stays empty
    let mut quiet = State::default();
    look(&w, &mut quiet).unwrap();
    git.set(&pull(3), sha(4));
    look(&w, &mut quiet).unwrap();
    assert!(quiet.book.is_empty());
}

#[test]
fn a_second_watcher_of_one_state_does_not_start() {
    let root = scratch("alone");
    let file = root.join("ci/watch/x.state");
    let first = alone(&file).unwrap();
    assert!(alone(&file).unwrap_err().contains("another watcher"));
    drop(first);
    assert!(alone(&file).is_ok());
}

/// Three pushes to a folder that is a remote, a stand-in for its server, and runs that end as the test says: the commits show pending, then red,
/// then green, as a person would see them.
#[cfg(unix)]
#[test]
fn three_pushes_show_pending_then_red_then_green() {
    let (root, work) = remote_with_workflows("three");
    let bed = crate::forge_bed::Bed::start();
    let place = Place::of(&format!("http://{}/me/thing", bed.address), &format!("[forge.\"{}\"]\nkind = \"forgejo\"\n", bed.address)).unwrap();
    let store = Store { root: root.join("store") };
    fs::create_dir_all(store.root.join("ci")).unwrap();
    // a program in the place of azci: it holds the lock of its run by living, and ends when the test puts the summary there
    let exe = root.join("fake-azci");
    crate::scratch::write_exe(&exe, "#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = --run ] && run=$2; shift; done\necho $$ > \"$AZCI_HOME/ci/$run/run.pid\"\nwhile [ ! -e \"$AZCI_HOME/ci/$run/go\" ]; do sleep 0.05; done\n[ -e \"$AZCI_HOME/ci/$run/next.json\" ] && mv \"$AZCI_HOME/ci/$run/next.json\" \"$AZCI_HOME/ci/$run/run.json\"\nexit 0\n").unwrap();
    let (real, runs) = (RealGit::new(work.clone(), root.join("scratch")), RealRuns::new(exe, work.clone(), store.clone(), Vec::new()));
    let w = Watch { remote: "origin".to_string(), word: "ci:push".to_string(), git: &real, runs: &runs, accept: &EVERYONE, let_finish: false, only: &[], files: &[], extra: &[] };
    let host = Host { place: place.clone(), door: Box::new(Rest::new(&place, Some(Zeroizing::new("t".to_string()))).unwrap()) };
    let mut state = State { telling: Some(Telling::default()), ..State::default() };
    look(&w, &mut state).unwrap();
    let tell_until = |state: &mut State, sha: &str, want: &str| {
        let began = Instant::now();
        loop {
            runs.tell(state, &host);
            let all = bed.all(sha);
            if all.last().is_some_and(|last| last == want) {
                return all;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "{sha}: {all:?}, not {want}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    for (end, want) in [(Some(Final::Failed("step 1 make: exit 2".to_string())), "failure"), (Some(Final::Passed), "success"), (None, "error")] {
        git(&work, &["commit", "--quiet", "--allow-empty", "-m", want]);
        git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/master"]);
        let sha = git(&work, &["rev-parse", "HEAD"]);
        look(&w, &mut state).unwrap();
        assert_eq!(tell_until(&mut state, &sha, "pending"), ["pending"]);
        let run = state.active["refs/heads/master"].run;
        if let Some(end) = end {
            fs::write(runs.folder(run).join("next.json"), crate::end::tests::summary("release.yml", &[("a", end, Vec::new())]).to_string()).unwrap();
        }
        // the last one ends without a summary: nobody can say that it was good
        fs::write(runs.folder(run).join("go"), "").unwrap();
        assert_eq!(tell_until(&mut state, &sha, want), ["pending", want]);
    }
    assert!(state.book.is_empty());
}

#[test]
fn only_the_named_branches_start_a_run_and_no_tag_does() {
    let (git, runs) = (FakeGit::default(), FakeRuns::default());
    for name in ["refs/heads/main", "refs/heads/topic", "refs/heads/release/1", "refs/tags/v1"] {
        git.set(name, sha(1));
    }
    let only = ["main".to_string(), "release/*".to_string()];
    let mut state = State::default();
    let w = Watch { only: &only, ..watch(&git, &runs, "ci:push") };
    look(&w, &mut state).unwrap();
    for name in ["refs/heads/main", "refs/heads/topic", "refs/heads/release/1", "refs/tags/v1", "refs/tags/v2"] {
        git.set(name, sha(2));
    }
    look(&w, &mut state).unwrap();
    let started: Vec<String> = runs.refs.borrow().iter().map(|at| at.full().to_string()).collect();
    assert_eq!(started, ["refs/heads/main", "refs/heads/release/1"]);
}

#[test]
fn a_commit_whose_run_ended_without_a_result_is_still_known_after_a_restart() {
    let mut state = State { seen: Some(BTreeMap::new()), ..State::default() };
    state.again.insert("refs/heads/main".to_string(), sha(2));
    assert_eq!(read_back(&state.to_text()).again, state.again);
}

#[test]
fn two_watchers_of_one_repository_run_a_file_each_and_do_not_share_a_service_or_a_state() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    let of = |text: &str| parse(&words(text)).unwrap().0;
    let (quick, whole) = (of("ci:push --native --file push.yml --every 60"), of("ci:push --native --file whole.yml --every 3600"));
    let store = Store { root: PathBuf::from("/s") };
    let unit = |arguments: &Arguments| unit_of(arguments, Path::new("/r/shop"), Path::new("/bin/azci"), &store, Path::new("/n"));
    assert_eq!((unit(&quick).name.as_str(), unit(&whole).name.as_str()), ("azci-watch-shop-origin-ci-push-push", "azci-watch-shop-origin-ci-push-whole"));
    assert_eq!(parse(&unit(&whole).args[1..]).unwrap().0, whole);
    assert_eq!(whole.files(), ["whole.yml"]);
    let state = |arguments: &Arguments| state_file(&store, Path::new("/r/shop"), "origin", &format!("ci:push{}", arguments.mark()));
    assert_ne!(state(&quick), state(&whole));
    // the names from before stay for a watcher of every file
    assert_eq!(unit(&of("ci:push")).name, "azci-watch-shop-origin-ci-push");
    assert!(parse(&words("ci:push --file ../x.yml")).is_err());
    assert!(ci_run::named_by(&whole.files(), Path::new("/r/.github/workflows/whole.yml")) && !ci_run::named_by(&whole.files(), Path::new("/r/.github/workflows/push.yml")));
}

#[cfg(unix)]
#[test]
fn a_native_watcher_starts_no_run_until_the_line_of_its_repository_is_approved() {
    let root = scratch("unapproved");
    let (store, work) = (Store { root: root.join("store") }, root.join("work"));
    [&store.root, &work].iter().for_each(|folder| fs::create_dir_all(folder).unwrap());
    for words in [&["init", "-q", "-b", "main"][..], &["remote", "add", "origin", "https://github.com/azci-test/never-approved"]] {
        assert!(std::process::Command::new("git").arg("-C").arg(&work).args(words).status().unwrap().success());
    }
    let of = |text: &str| parse(&text.split(' ').map(str::to_string).collect::<Vec<_>>()).unwrap().0;
    assert!(may_run(&store, &of("ci:push"), &work).is_ok(), "the WASM lane asks for no approval");
    let why = may_run(&store, &of("ci:push --native"), &work).unwrap_err();
    assert!(matches!(&why, NotNow::Refused(Refused::NotApproved { repo, .. }) if repo == "azci-test/never-approved"), "{why:?}");
    assert!(String::from(why).contains("azci config approve"));
}
