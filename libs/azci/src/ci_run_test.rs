use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::Path,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::{
    catalogue::Catalogue,
    check::check,
    ci_cache::Recalled,
    dircache::Hit,
    end::tests::{report, report_with},
    end::{Agreed, Cause, HadBegun, StepEnd},
    job::{Spec, State, Status},
    workflow::{self, Options},
};

fn sample() -> Catalogue {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample");
    Catalogue::from_manifest(&fs::read_to_string(file).unwrap(), "tools.json").unwrap()
}

fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(ToString::to_string).collect()
}

fn entry(id: &str, needs: &[&str]) -> Entry {
    Entry {
        file: PathBuf::from("w.yml"),
        key: id.to_string(),
        cell: id.to_string(),
        stays: None,
        id: id.to_string(),
        needs: needs.iter().map(ToString::to_string).collect(),
        always: false,
        fate: Fate::Run,
        tools: Vec::new(),
        tool_marks: Vec::new(),
        caches: Vec::new(),
        cacheable: true,
        reads: ci_cache::Reads::Whole,
        print: None,
        secrets: Vec::new(),
        pages: None,
        targets: Vec::new(),
    }
}

fn printed(id: &str, needs: &[&str]) -> Entry {
    Entry { print: Some(format!("print-{id}")), ..entry(id, needs) }
}

/// A memory that holds what the test puts in it.
#[derive(Default)]
struct Memo {
    known: RefCell<BTreeMap<(String, String), Recalled>>,
    adopted: RefCell<Vec<String>>,
    last: Option<String>,
    hits: BTreeMap<String, Vec<(String, Hit)>>,
}

impl Memo {
    fn knows(&self, node: &str, id: &str, run: u64) {
        let recalled = Recalled { run: c(run), job: Some(c(run + 1)), art: None, seconds: 9, basis: Basis::default() };
        self.known.borrow_mut().insert((node.to_string(), format!("print-{id}")), recalled);
    }
}

impl Memory for Memo {
    fn recall(&self, node: &str, entry: &Entry) -> Option<Recalled> {
        self.known.borrow().get(&(node.to_string(), entry.print.clone()?)).cloned()
    }

    fn adopt(&self, entry: &Entry, _: &Recalled) -> Result<(), String> {
        self.adopted.borrow_mut().push(entry.id.clone());
        Ok(())
    }

    fn remember(&self, node: &str, entry: &Entry, done: &Done) {
        if let Some(print) = &entry.print {
            let recalled = Recalled { run: c(1000), job: done.job, art: done.art.clone(), seconds: done.seconds, basis: done.basis };
            self.known.borrow_mut().insert((node.to_string(), print.clone()), recalled);
        }
    }

    fn last_node(&self, _: &Entry) -> Option<String> {
        self.last.clone()
    }

    fn dir_hits(&self, node: &str, _: &Entry) -> Vec<(String, Hit)> {
        self.hits.get(node).cloned().unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what is decided from the files

const FLOW: &str = "jobs:
  build:
    runs-on: ubuntu-22.04
    steps:
      - run: echo ok && ls
  test:
    needs: build
    runs-on: ubuntu-22.04
    steps:
      - run: ls
  publish:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo publish
  mac:
    runs-on: macos-14
    steps:
      - run: echo ok
  secret:
    runs-on: ubuntu-22.04
    steps:
      - run: echo ${{ secrets.DEPLOY_TOKEN }}
  gone:
    if: false
    runs-on: ubuntu-22.04
    steps:
      - run: ls
  needs_tool:
    runs-on: ubuntu-22.04
    steps:
      - run: gh pr list
";

fn planned(text: &str) -> Vec<Entry> {
    let workflow = workflow::read(text, "w.yml", &Options::default()).unwrap();
    let (catalogue, listing) = (sample(), Listing::new(Path::new(".")));
    let mut report = check(&workflow, &catalogue, None);
    without_what_stays_out(&workflow, &mut report, &listing);
    let verdicts = verdict::judge(&workflow, &report, &apt::Table::builtin(), &catalogue, None);
    entries_of(Path::new("w.yml"), &workflow, &report, &verdicts, &catalogue, &listing)
}

fn fate<'a>(entries: &'a [Entry], id: &str) -> &'a Fate {
    &entries.iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no job {id}")).fate
}

#[test]
fn each_job_is_run_left_out_or_blocked_and_says_why() {
    let entries = planned(FLOW);
    assert_eq!(fate(&entries, "build"), &Fate::Run);
    assert_eq!(fate(&entries, "test"), &Fate::Run);
    // a step that publishes does not take its job with it: the job runs, and its verdict says what was left out
    assert_eq!(fate(&entries, "publish"), &Fate::Run);
    let Fate::Block(why) = fate(&entries, "mac") else { panic!("{:?}", fate(&entries, "mac")) };
    assert!(why.contains("runs on macOS") && why.contains("node of that system"), "{why}");
    let Fate::LeaveOut(Cause::OnlyOnGitHub, why) = fate(&entries, "secret") else { panic!("{:?}", fate(&entries, "secret")) };
    assert!(why.starts_with("GitHub-only") && why.contains("step 1") && why.contains("DEPLOY_TOKEN"), "{why}");
    let Fate::Skip(why) = fate(&entries, "gone") else { panic!("{:?}", fate(&entries, "gone")) };
    assert!(why.contains("`if:` is false"), "{why}");
    let Fate::Block(why) = fate(&entries, "needs_tool") else { panic!("{:?}", fate(&entries, "needs_tool")) };
    assert!(why.contains("step 1") && why.contains("gh pr list"), "{why}");
}

#[test]
fn a_blocked_or_left_out_job_never_has_an_empty_reason() {
    for entry in planned(FLOW) {
        match &entry.fate {
            Fate::Skip(why) | Fate::LeaveOut(_, why) | Fate::Block(why) => assert!(why.len() > 10, "{}: {why:?}", entry.id),
            Fate::Run => {}
        }
    }
}

const READS: &str = "jobs:
  whole:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: ls
  sparse:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          sparse-checkout: |
            src
            docs/guide/
      - run: ls
  none:
    runs-on: ubuntu-22.04
    steps:
      - run: echo ok
  two:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          sparse-checkout: src
      - uses: actions/checkout@v4
        with:
          path: other
  pinned:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          repository: acme/docs
          ref: 0123456789abcdef0123456789abcdef01234567
      - run: ls
  moving:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          repository: acme/docs
          ref: main
      - run: ls
";

#[test]
fn the_files_a_job_reads_follow_its_checkout_steps() {
    let entries = planned(READS);
    let reads = |id: &str| entries.iter().find(|e| e.id == id).unwrap().reads.clone();
    assert_eq!(reads("whole"), ci_cache::Reads::Whole);
    assert_eq!(reads("sparse"), ci_cache::Reads::Paths(vec!["docs/guide/".to_string(), "src".to_string()]));
    assert_eq!(reads("none"), ci_cache::Reads::NoFile);
    assert_eq!(reads("two"), ci_cache::Reads::Whole, "one checkout that takes it all makes the whole tree");
    // a branch of another repository can move while nothing here changes, so a run of the job says nothing about the next one
    let cacheable = |id: &str| entries.iter().find(|e| e.id == id).unwrap().cacheable;
    assert_eq!((cacheable("whole"), cacheable("pinned"), cacheable("moving")), (true, true, false));
}

#[test]
fn the_needs_of_a_job_are_the_ids_of_the_jobs_it_waits_for() {
    let entries = planned(FLOW);
    assert_eq!(entries.iter().find(|e| e.id == "test").unwrap().needs, ["build"]);
}

#[test]
fn a_job_that_waits_for_one_that_is_left_out_is_left_out_in_the_dry_plan() {
    let mut entries = vec![entry("a", &[]), entry("b", &["a"]), entry("c", &["b"])];
    entries[0].fate = Fate::Skip("its `if:` is false for this event".to_string());
    let fates = effective(&entries);
    assert_eq!(fates[1], Fate::Skip("it needs a, which was skipped".to_string()));
    assert_eq!(fates[2], Fate::Skip("it needs b, which was skipped".to_string()));
    // a job that always runs is not left out
    entries[1].always = true;
    assert_eq!(effective(&entries)[1], Fate::Run);
}

// ---------------------------------------------------------------------------------------------------------------
// the driver

#[derive(Default)]
struct Log {
    started: Vec<String>,
    live: usize,
    most: usize,
    needed: BTreeMap<String, Vec<String>>,
    node_of: BTreeMap<String, String>,
}

struct Fake {
    name: &'static str,
    log: Rc<RefCell<Log>>,
    ticks: usize,
    fail: Vec<&'static str>,
}

struct FakeRun {
    log: Rc<RefCell<Log>>,
    left: usize,
    end: Final,
}

impl Running for FakeRun {
    fn poll(&mut self) -> Option<Done> {
        if self.left > 0 {
            self.left -= 1;
            return None;
        }
        self.log.borrow_mut().live -= 1;
        Some(Done { seconds: 3, job: Some(c(7)), ..Done::without_running(self.end.clone()) })
    }
}

/// A machine with nothing to do.
fn bare(name: &str) -> plan::NodeReport {
    plan::NodeReport::new(name, workflow::Os::Linux, workflow::Arch::X64, 4)
}

impl Launcher for Fake {
    fn report(&self) -> plan::NodeReport {
        bare(self.name)
    }

    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String> {
        if entry.id == "nostart" {
            return Err("no wasmer".to_string());
        }
        let mut log = self.log.borrow_mut();
        log.started.push(entry.id.clone());
        log.needed.insert(entry.id.clone(), needed.to_vec());
        log.node_of.insert(entry.id.clone(), self.name.to_string());
        log.live += 1;
        log.most = log.most.max(log.live);
        let end = if self.fail.contains(&entry.id.as_str()) { Final::Failed("step 2 cargo test".to_string()) } else { Final::Passed };
        Ok(Box::new(FakeRun { log: self.log.clone(), left: self.ticks, end }))
    }
}

/// The exit code of a run with these jobs and nothing else.
fn code_of(done: &[Done]) -> u8 {
    end::judge(done.iter().flat_map(|one| one.end.parts("a", &one.without))).exit_code()
}

/// The summary of such a run.
fn doc_of(run: Code, entries: &[Entry], done: &[Done], seconds: u64) -> Value {
    summary_json(run, "ci:push", entries, done, &verdict_of(entries, done, []), &[], &[], seconds)
}

fn go(entries: &[Entry], slots: usize, fail: &[&'static str]) -> (Vec<Done>, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake { name: "here", log: log.clone(), ticks: 2, fail: fail.to_vec() };
    let mut nodes = [Node { name: "here".to_string(), slots, launcher: &mut fake }];
    let done = drive(entries, &mut nodes, &|_, _| 0, &Memo::default(), true, &mut || {});
    (done, log)
}

#[test]
fn every_ready_job_starts_at_once_up_to_the_slots() {
    let entries: Vec<Entry> = ["a", "b", "c", "d", "e"].iter().map(|id| entry(id, &[])).collect();
    let (done, log) = go(&entries, 3, &[]);
    assert_eq!(log.borrow().most, 3, "three at the same time, no more");
    assert_eq!(log.borrow().started, ["a", "b", "c", "d", "e"]);
    assert!(done.iter().all(|d| d.end == Final::Passed));
    let (_, log) = go(&entries, 10, &[]);
    assert_eq!(log.borrow().most, 5, "all five at once when the slots allow");
    let (_, log) = go(&entries, 1, &[]);
    assert_eq!(log.borrow().most, 1);
}

#[test]
fn a_job_starts_when_everything_it_needs_has_passed() {
    let entries = vec![entry("report", &["test1", "test2"]), entry("test1", &["build"]), entry("test2", &["build"]), entry("build", &[])];
    let (done, log) = go(&entries, 4, &[]);
    assert_eq!(log.borrow().started, ["build", "test1", "test2", "report"]);
    assert_eq!(log.borrow().most, 2, "the two tests run together");
    assert_eq!(log.borrow().needed["report"], ["test1", "test2"]);
    assert_eq!(log.borrow().needed["build"], Vec::<String>::new());
    assert_eq!(done.len(), 4);
    assert_eq!(done[0].node, "here");
}

#[test]
fn a_job_that_needs_a_failed_job_is_left_out_unless_it_always_runs() {
    let mut cleanup = entry("cleanup", &["build"]);
    cleanup.always = true;
    let entries = vec![entry("build", &[]), entry("test", &["build"]), entry("deploy", &["test"]), cleanup];
    let (done, log) = go(&entries, 4, &["build"]);
    assert_eq!(done[0].end, Final::Failed("step 2 cargo test".to_string()));
    assert_eq!(done[1].end, Final::Skipped("it needs build, which failed".to_string()));
    assert_eq!(done[2].end, Final::Skipped("it needs test, which was skipped".to_string()));
    assert_eq!(done[3].end, Final::Passed);
    assert_eq!(log.borrow().started, ["build", "cleanup"]);
}

/// A job that left out its step `actions/deploy-pages`, among jobs that pass.
struct Deploys(Fake);
struct LeavesPages(Box<dyn Running>, Vec<Left>);

impl Running for LeavesPages {
    fn poll(&mut self) -> Option<Done> {
        let mut done = self.0.poll()?;
        done.judge_again(|left| left.append(&mut self.1));
        Some(done)
    }
}

impl Launcher for Deploys {
    fn report(&self) -> plan::NodeReport {
        self.0.report()
    }

    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String> {
        let started = self.0.start(entry, needed)?;
        let agreed = match entry.id.as_str() {
            "deploy" => Agreed::No,
            "agreed" => Agreed::InAzciJson,
            _ => return Ok(started),
        };
        Ok(Box::new(LeavesPages(started, vec![Left { number: Some(1), step: "Deploy".to_string(), cause: Cause::DeploysPages, what: "actions/deploy-pages".to_string(), agreed }])))
    }
}

#[test]
fn a_job_behind_the_deploy_of_the_pages_does_not_look_at_the_old_ones() {
    let mut gate = entry("gate", &["build", "deploy"]);
    gate.always = true;
    let entries = vec![entry("build", &[]), entry("deploy", &["build"]), entry("smoke", &["deploy"]), entry("after", &["smoke"]), gate, entry("agreed", &["build"]), entry("look", &["agreed"])];
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Deploys(Fake { name: "here", log: log.clone(), ticks: 1, fail: Vec::new() });
    let mut nodes = [Node { name: "here".to_string(), slots: 4, launcher: &mut fake }];
    let mut done = drive(&entries, &mut nodes, &|_, _| 0, &Memo::default(), true, &mut || {});
    let waits = |of: &str| Final::LeftOut(Cause::NeedsLeftOut, format!("it needs {of}, whose pages are not deployed while jobs run"));
    assert_eq!(log.borrow().started, ["build", "deploy", "agreed"]);
    assert_eq!((&done[2].end, &done[4].end, &done[6].end), (&waits("deploy"), &waits("deploy"), &waits("agreed")));
    assert_eq!(done[3].end, Final::LeftOut(Cause::NeedsLeftOut, "it needs smoke, which was left out".to_string()));
    // the pages go out after all: the job that deploys them passed, and the run is still no pass
    done[1].judge_again(|left| left.clear());
    assert_eq!(done[1].end, Final::Passed);
    let verdict = end::judge(entries.iter().zip(&done).flat_map(|(entry, done)| done.end.parts(&entry.id, &done.without)));
    assert_eq!(verdict.exit_code(), end::LEFT_OUT_EXIT);
}

#[test]
fn a_job_that_does_not_start_could_not_run_and_says_why() {
    let entries = vec![entry("nostart", &[]), entry("after", &["nostart"])];
    let (done, _) = go(&entries, 2, &[]);
    assert_eq!(done[0].end, Final::Blocked("it did not start: no wasmer".to_string()));
    // GitHub would have run both
    assert_eq!(done[1].end, Final::Blocked("it needs nostart, which could not run".to_string()));
}

#[test]
fn jobs_that_wait_for_each_other_end_with_a_reason() {
    let entries = vec![entry("a", &["b"]), entry("b", &["a"]), entry("c", &[])];
    let (done, _) = go(&entries, 2, &[]);
    assert_eq!(done[2].end, Final::Passed);
    for d in &done[..2] {
        assert!(matches!(&d.end, Final::Blocked(why) if why.contains("wait for each other")), "{d:?}");
    }
}

#[test]
fn a_need_that_is_not_in_the_run_is_said() {
    let (done, _) = go(&[entry("a", &["missing"])], 2, &[]);
    assert_eq!(done[0].end, Final::Blocked("it needs missing, which is not in this run".to_string()));
}

#[test]
fn left_out_and_blocked_jobs_stay_unstarted() {
    let mut skipped = entry("skipped", &[]);
    skipped.fate = Fate::Skip("it publishes".to_string());
    let mut blocked = entry("blocked", &[]);
    blocked.fate = Fate::Block("it runs on macOS".to_string());
    let entries = vec![skipped, blocked, entry("after", &[])];
    let (done, log) = go(&entries, 2, &[]);
    assert_eq!(done[0].end, Final::Skipped("it publishes".to_string()));
    assert_eq!(done[1].end, Final::Blocked("it runs on macOS".to_string()));
    assert_eq!(log.borrow().started, ["after"]);
    // the text says the same things
    let text = dry_text("ci:push", &entries, 2, &["here", "box"], &Memo::default(), true);
    assert!(text.contains("skipped  skipped: it publishes") && text.contains("blocked  blocked: it runs on macOS"), "{text}");
}

#[test]
fn a_job_that_only_github_runs_and_the_jobs_after_it_end_the_run_with_exit_3() {
    let mut lane = entry("scan", &[]);
    lane.fate = Fate::LeaveOut(Cause::OnlyOnGitHub, "GitHub-only: step 1 `uses: vendor/scan@v1`: a marketplace action".to_string());
    let entries = vec![lane, entry("deploy", &["scan"]), entry("lint", &[])];
    let (done, log) = go(&entries, 2, &[]);
    assert!(matches!(&done[0].end, Final::LeftOut(Cause::OnlyOnGitHub, why) if why.contains("marketplace action")), "{:?}", done[0].end);
    assert_eq!(done[1].end, Final::LeftOut(Cause::NeedsLeftOut, "it needs scan, which was left out".to_string()));
    assert_eq!(done[2].end, Final::Passed);
    assert_eq!(log.borrow().started, ["lint"]);
    assert_eq!(done[0].end.word(), "left out");
    assert_eq!(code_of(&done), 3);
    let fates = effective(&entries);
    assert!(matches!(&fates[1], Fate::LeaveOut(Cause::NeedsLeftOut, why) if why == "it needs scan, which was left out"), "{:?}", fates[1]);
}

#[test]
fn a_job_left_out_by_its_workflow_keeps_the_exit_code_at_0() {
    let mut off = entry("off", &[]);
    off.fate = Fate::Skip("its `if:` is false for this event".to_string());
    let entries = vec![off, entry("after_off", &["off"]), entry("lint", &[])];
    let (done, _) = go(&entries, 2, &[]);
    assert_eq!(done[0].end.word(), "skipped");
    assert_eq!(done[1].end.word(), "skipped");
    assert_eq!(code_of(&done), 0);
    let mut failed_and_lane = done.clone();
    failed_and_lane[2] = Done::without_running(Final::LeftOut(Cause::OnlyOnGitHub, "only GitHub runs it".to_string()));
    assert_eq!(code_of(&failed_and_lane), 3);
    failed_and_lane[1] = Done::without_running(Final::Failed("exit 1".to_string()));
    assert_eq!(code_of(&failed_and_lane), 1);
}

#[test]
fn the_next_ready_job_goes_to_a_node_with_a_free_slot() {
    let log = Rc::new(RefCell::new(Log::default()));
    let (mut a, mut b) = (Fake { name: "a", log: log.clone(), ticks: 3, fail: vec![] }, Fake { name: "b", log: log.clone(), ticks: 3, fail: vec![] });
    let entries: Vec<Entry> = ["x", "y", "z"].iter().map(|id| entry(id, &[])).collect();
    let mut nodes = [Node { name: "a".to_string(), slots: 1, launcher: &mut a }, Node { name: "b".to_string(), slots: 1, launcher: &mut b }];
    // b knows the jobs
    let done = drive(&entries, &mut nodes, &|_, node| u8::from(node == "b"), &Memo::default(), true, &mut || {});
    let log = log.borrow();
    assert_eq!(log.node_of["x"], "b");
    assert_eq!(log.node_of["y"], "a");
    assert_eq!(log.most, 2, "one slot on each node: two at a time");
    assert_eq!(done[0].node, "b");
    assert_eq!(done[1].node, "a");
    assert!(done.iter().all(|d| d.end == Final::Passed));
}

fn go_with(entries: &[Entry], memo: &Memo, use_memory: bool) -> (Vec<Done>, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake { name: "here", log: log.clone(), ticks: 1, fail: vec![] };
    let mut nodes = [Node { name: "here".to_string(), slots: 4, launcher: &mut fake }];
    let done = drive(entries, &mut nodes, &|_, _| 0, memo, use_memory, &mut || {});
    (done, log)
}

#[test]
fn a_job_that_passed_unchanged_is_not_started_and_the_jobs_after_it_go_on() {
    let entries = vec![printed("build", &[]), printed("test", &["build"]), printed("lint", &[])];
    let memo = Memo::default();
    memo.knows("here", "build", 50);
    let (done, log) = go_with(&entries, &memo, true);
    assert_eq!(done[0].end, Final::Unchanged(c(50)));
    assert_eq!(done[0].job, Some(c(51)));
    assert_eq!(done[0].node, "here");
    assert_eq!(done[1].end, Final::Passed, "a job that needs an unchanged job is not left out");
    assert_eq!(log.borrow().started, ["test", "lint"], "the job after the unchanged one starts in the same pass");
    assert_eq!(*memo.adopted.borrow(), ["build"]);
}

#[test]
fn a_job_that_passes_is_remembered_and_one_that_fails_is_not() {
    let entries = vec![printed("a", &[]), printed("b", &[])];
    let memo = Memo::default();
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake { name: "here", log: log.clone(), ticks: 0, fail: vec!["b"] };
    let mut nodes = [Node { name: "here".to_string(), slots: 2, launcher: &mut fake }];
    drive(&entries, &mut nodes, &|_, _| 0, &memo, true, &mut || {});
    assert!(memo.recall("here", &entries[0]).is_some());
    assert!(memo.recall("here", &entries[1]).is_none());
    // the same jobs again: a is left out, b is started
    let (done, log) = go_with(&entries, &memo, true);
    assert_eq!(done[0].end, Final::Unchanged(c(1000)));
    assert_eq!(log.borrow().started, ["b"]);
}

#[test]
fn every_job_is_started_without_the_memory_and_a_job_without_a_print_is_always_started() {
    let entries = vec![printed("a", &[]), entry("publish", &[])];
    let memo = Memo::default();
    memo.knows("here", "a", 5);
    memo.knows("here", "publish", 5);
    let (done, log) = go_with(&entries, &memo, false);
    assert!(done.iter().all(|d| d.end == Final::Passed));
    assert_eq!(log.borrow().started, ["a", "publish"]);
    let (done, log) = go_with(&entries, &memo, true);
    assert_eq!(done[0].end, Final::Unchanged(c(5)));
    assert_eq!(done[1].end, Final::Passed, "no print, no recall");
    assert_eq!(log.borrow().started, ["publish"]);
}

#[test]
fn an_unchanged_job_takes_no_slot() {
    let entries: Vec<Entry> = ["a", "b", "c"].iter().map(|id| printed(id, &[])).collect();
    let memo = Memo::default();
    memo.knows("here", "a", 5);
    memo.knows("here", "b", 5);
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake { name: "here", log: log.clone(), ticks: 1, fail: vec![] };
    let mut nodes = [Node { name: "here".to_string(), slots: 1, launcher: &mut fake }];
    let done = drive(&entries, &mut nodes, &|_, _| 0, &memo, true, &mut || {});
    assert_eq!(done.iter().filter(|d| matches!(d.end, Final::Unchanged(_))).count(), 2);
    assert_eq!(log.borrow().started, ["c"]);
}

// ---------------------------------------------------------------------------------------------------------------
// what is said

fn finished() -> (Vec<Entry>, Vec<Done>) {
    let entries = vec![entry("build", &[]), entry("test", &["build"]), entry("deploy", &[]), entry("mac", &[])];
    let done = vec![
        Done { seconds: 41, job: Some(c(214)), node: "here".to_string(), basis: Basis { approximated: true, ..Basis::default() }, cache: "tools 2, 0 fetched".to_string(), ..Done::without_running(Final::Passed) },
        Done { seconds: 140, job: Some(c(215)), node: "here".to_string(), ..Done::without_running(Final::Failed("step 3 cargo test: exit 101".to_string())) },
        Done::without_running(Final::LeftOut(Cause::OnlyOnGitHub, "GitHub-only: step 4 `echo ${{ secrets.T }}`: reads the secret T".to_string())),
        Done::without_running(Final::Blocked("it runs on macOS: that needs a node of that system".to_string())),
    ];
    (entries, done)
}

#[test]
fn the_summary_has_a_line_for_each_job_with_its_reason_and_ends_with_the_counts() {
    let (entries, done) = finished();
    let text = summary(c(7), "ci:push", &entries, &done, 4, 150);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("run {}: 4 jobs for ci:push, 4 at a time", c(7)));
    assert!(lines[1].starts_with("  build   passed ") && lines[1].contains("41 s") && lines[1].contains(&format!("job {} on here", c(214))) && lines[1].contains("(approximated)"), "{}", lines[1]);
    assert!(lines[1].ends_with("[tools 2, 0 fetched]"), "the caches of the job are on its line: {}", lines[1]);
    assert!(lines[2].contains("failed") && lines[2].contains("2 m 20 s") && lines[2].contains(&format!("step 3 cargo test: exit 101  (azci logs {})", c(215))), "{}", lines[2]);
    assert!(lines[3].contains("left out") && lines[3].contains("reads the secret T"), "{}", lines[3]);
    assert!(lines[4].contains("blocked") && lines[4].contains("node of that system"), "{}", lines[4]);
    assert_eq!(lines[5], "1 passed, 0 unchanged, 1 failed, 0 skipped, 1 blocked, 1 left out in 2 m 30 s");
    assert_eq!(lines.len(), 6, "{text}");
}

#[test]
fn the_summary_of_a_run_with_a_blocked_job_ends_with_the_counts() {
    let (entries, mut done) = finished();
    done[1] = Done { end: Final::Passed, seconds: 5, job: Some(c(216)), ..Done::without_running(Final::Passed) };
    let text = summary(c(8), "ci:pr", &entries, &done, 2, 50);
    assert!(text.ends_with("1 blocked, 1 left out in 50 s"), "{text}");
    let (entries, done) = (vec![entry("a", &[])], vec![Done { seconds: 1, job: Some(c(1)), node: "here".to_string(), ..Done::without_running(Final::Passed) }]);
    assert!(!summary(c(9), "ci:push", &entries, &done, 2, 1).contains("Next:"));
}

#[test]
fn a_step_name_with_an_escape_sequence_reaches_the_summary_as_plain_text() {
    let clip = "\u{1b}]52;c;aGVsbG8=\u{7}";
    let name = format!("deploy{clip}here");
    let outcome = outcome_of(Some(1), &report(&[(name.as_str(), StepEnd::Failed, "exit 1\u{1b}[2J")]).to_string(), "").end;
    assert_eq!(outcome, Final::Failed("step 1 deployhere: exit 1".to_string()));
    let (entries, mut done) = finished();
    done[1].end = outcome;
    let text = summary(c(7), "ci:push", &entries, &done, 4, 150);
    assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "{text:?}");
    let named = Entry { id: format!("build{clip}\u{1b}[31m"), ..entry("x", &[]) };
    let plan = dry_text("ci:push", &[named], 2, &["here"], &Memo::default(), true);
    assert!(!plan.contains('\u{1b}') && !plan.contains('\u{7}'), "{plan:?}");
}

#[test]
fn a_job_that_failed_on_a_smaller_machine_than_it_asks_for_says_so_in_the_run() {
    let less = json!([{"what": "memory", "asked": 7168, "got": 4000}]);
    for (step, passed) in [(StepEnd::OutOfMemory, false), (StepEnd::JobTimedOut, false), (StepEnd::Failed, false), (StepEnd::Passed, true)] {
        let mut doc = report(&[("Test", step, "why")]);
        let before = outcome_of(Some(i32::from(!passed)), &doc.to_string(), "").end;
        doc["less"] = less.clone();
        let end = outcome_of(Some(i32::from(!passed)), &doc.to_string(), "").end;
        assert_eq!(end.standing(), before.standing());
        if passed {
            assert_eq!(end, before);
        } else {
            assert_eq!(end.reason(), format!("{}; ran with less than asked for: memory 4000 instead of 7168 MB", before.reason()));
        }
    }
}

#[test]
fn the_last_line_of_a_log_reaches_the_reason_as_plain_text() {
    let end = outcome_of(Some(1), "", "start\n\u{1b}]0;owned\u{7}panic: it broke\u{1b}[0m\n").end;
    assert_eq!(end, Final::Failed("azci job ended with exit 1: panic: it broke".to_string()));
}

#[test]
fn the_status_of_a_run_shows_job_ids_and_reasons_as_plain_text() {
    let store = store_in("statusplain");
    let dir = store.root.join("ci").join(c(5).to_string());
    fs::create_dir_all(&dir).unwrap();
    let doc = end::tests::summary("w.yml", &[("lint\u{1b}]52;c;AAAA\u{7}", Final::Failed("step 2\u{1b}[2J".to_string()), Vec::new())]);
    fs::write(dir.join("run.json"), doc.to_string()).unwrap();
    let text = status_text(&store, Some(c(5))).unwrap();
    assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "{text:?}");
    assert!(text.contains("  lint  failed  step 2"), "{text:?}");
}

#[test]
fn an_unchanged_job_says_since_which_run_and_is_counted_apart() {
    let entries = vec![entry("build", &[]), entry("test", &[])];
    let done = vec![
        Done { seconds: 30, job: Some(c(61)), node: "here".to_string(), ..Done::without_running(Final::Unchanged(c(60))) },
        Done { seconds: 4, job: Some(c(62)), node: "here".to_string(), ..Done::without_running(Final::Passed) },
    ];
    let text = summary(c(70), "ci:push", &entries, &done, 2, 6);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[1], format!("  build  unchanged         -  unchanged since run {} on here", c(60)));
    assert_eq!(lines[3], "1 passed, 1 unchanged, 0 failed, 0 skipped, 0 blocked in 6 s");
    assert_eq!(code_of(&done), 0);
    let doc = doc_of(c(70), &entries, &done, 6);
    assert_eq!(doc["jobs"][0]["state"], "unchanged");
    assert_eq!(doc["jobs"][0]["unchanged_since"], c(60).to_string());
    assert_eq!(doc["jobs"][1]["unchanged_since"], Value::Null);
}

#[test]
fn the_exit_code_is_0_1_or_3() {
    let (_, mut done) = finished();
    assert_eq!(code_of(&done), 1, "a failed job");
    done.remove(1);
    assert_eq!(code_of(&done), 3, "a job that could not run");
    done.remove(2);
    assert_eq!(code_of(&done), 3, "azci left a job out that GitHub runs");
    done.remove(1);
    assert_eq!(code_of(&done), 0, "all that is left passed");
}

#[test]
fn the_json_has_every_job_with_its_state_and_reason() {
    let (entries, done) = finished();
    let doc = doc_of(c(7), &entries, &done, 150);
    assert_eq!((&doc["v"], &doc["state"], &doc["exit"]), (&json!(2), &json!("failed"), &json!(1)));
    assert_eq!((&doc["jobs"][0]["approximated"], &doc["jobs"][0]["assumed"]), (&json!(true), &json!(false)));
    assert_eq!((&doc["jobs"][2]["state"], &doc["jobs"][2]["cause"]), (&json!("left out"), &json!("only-on-github")));
    assert_eq!(doc["run"], c(7).to_string());
    assert_eq!(doc["jobs"][0]["cache"], "tools 2, 0 fetched");
    assert_eq!(doc["jobs"][1]["state"], "failed");
    assert_eq!(doc["jobs"][1]["job"], c(215).to_string());
    assert_eq!(doc["jobs"][3]["state"], "blocked");
    assert!(doc["jobs"][3]["reason"].as_str().unwrap().contains("macOS"));
    assert_eq!(doc["jobs"][2]["job"], Value::Null);
}

#[test]
fn a_run_says_why_a_job_stayed_out_and_only_the_workflow_makes_that_fine() {
    use crate::forge_source::Mark;
    use crate::forge_status::verdict;
    // the word and the cause of the second job in the summary, the exit code of the run, and the mark beside the commit
    let told = |end: Final| {
        let entries = vec![entry("a", &[]), entry("b", &["a"])];
        let doc = doc_of(c(7), &entries, &[Done::without_running(Final::Passed), Done::without_running(end)], 1);
        let job = &doc["jobs"][1];
        (job["state"].as_str().unwrap().to_string(), job["cause"].as_str().map(str::to_string), doc["exit"].as_u64().unwrap(), verdict(&doc, "w.yml").0)
    };
    let row = |word: &str, cause: Option<&str>, exit: u64, mark: Mark| (word.to_string(), cause.map(str::to_string), exit, mark);
    assert_eq!(told(Final::Passed), row("passed", None, 0, Mark::Success));
    assert_eq!(told(Final::Skipped(NOT_FOR_THE_EVENT.to_string())), row("skipped", None, 0, Mark::Success));
    // the words of a reason decide nothing
    let same = "step 3 its `if:` is false for this event publishes";
    assert_eq!(told(Final::LeftOut(Cause::Publishes, same.to_string())), row("left out", Some("publishes"), 3, Mark::Error));
    assert_eq!(told(Final::LeftOut(Cause::OnlyOnGitHub, same.to_string())), row("left out", Some("only-on-github"), 3, Mark::Error));
    assert_eq!(told(Final::Blocked("it needs x, which is not in this run".to_string())), row("blocked", None, 3, Mark::Error));
}

const PUBLISHES: &str = "jobs:
  release:
    runs-on: ubuntu-22.04
    steps:
      - run: ls
      - run: cargo publish
      - run: ls -l
  after:
    needs: release
    runs-on: ubuntu-22.04
    steps:
      - run: ls
";

#[test]
fn a_step_that_publishes_leaves_its_job_in_the_run_and_the_run_is_not_green_until_azci_json_names_it() {
    let entries = planned(PUBLISHES);
    assert!(entries.iter().all(|entry| entry.fate == Fate::Run), "the build and the tests of the job run: {entries:?}");
    // the job ran, and its report says what it left out
    let steps = [("Build", StepEnd::Passed, "exit 0"), ("Publish", StepEnd::LeftOut(Cause::Publishes), "it publishes"), ("List", StepEnd::Passed, "exit 0")];
    let judged = outcome_of(Some(3), &report(&steps).to_string(), "");
    let ran = |judged: Judged| Done { without: judged.without, basis: judged.basis, ..Done::without_running(judged.end) };
    let mut done = vec![ran(judged), Done::without_running(Final::Passed)];
    assert_eq!((done[0].end.word(), code_of(&done)), ("partly", 3));
    assert!(!done[0].end.may_be_remembered(), "it runs again the next time");
    let text = summary(c(7), "ci:push", &entries, &done, 2, 3);
    assert!(text.contains("partly") && text.contains("left out: step 2 Publish"), "{text}");
    // azci.json names another step, then this one
    done[0].judge_again(|left| left.iter_mut().for_each(|one| one.agree(&["Upload".to_string()])));
    assert_eq!(code_of(&done), 3);
    done[0].judge_again(|left| left.iter_mut().for_each(|one| one.agree(&["Publish".to_string()])));
    assert_eq!((done[0].end.word(), code_of(&done)), ("passed", 0));
    let text = summary(c(7), "ci:push", &entries, &done, 2, 3);
    assert!(text.contains("passed without: step 2 Publish"), "a pass says what is missing: {text}");
    assert_eq!(end::of_run(&doc_of(c(7), &entries, &done, 3)).unwrap().text(), "passed without: step 2 release, Publish: curl sends");
}

#[test]
fn a_step_with_a_condition_that_is_not_known_keeps_its_job_from_passing() {
    let steps = [("tools", StepEnd::Provided, "stands in"), ("test", StepEnd::LeftOut(Cause::IfUnknown), "its `if` is not known")];
    assert_eq!(outcome_of(Some(3), &report(&steps).to_string(), "").end.reason(), "left out: step 2 test: curl sends");
    // azci.json cannot name it: nobody knows whether GitHub runs it
    let agreed = report_with(&steps, Agreed::InAzciJson);
    assert_eq!(agreed["result"], "passed", "the sample says so, and azci never writes it: `Left::agree` takes only what sends");
}

#[test]
fn the_dry_plan_shows_the_groups_that_start_together_and_what_is_left_out() {
    let mut entries = vec![entry("a", &[]), entry("b", &[]), entry("c", &[]), entry("d", &["a", "b"]), entry("e", &["x"])];
    entries.push(Entry { fate: Fate::LeaveOut(Cause::OnlyOnGitHub, "only GitHub runs it".to_string()), ..entry("x", &[]) });
    let text = dry_text("ci:push", &entries, 2, &["here"], &Memo::default(), true);
    assert!(text.starts_with("6 jobs for ci:push; 2 at a time on here"), "{text}");
    assert!(text.contains("start 1: a (node here, slot 1, no directory cache), b (node here, slot 2, no directory cache)"), "{text}");
    assert!(text.contains("start 2: c (node here, slot 1, no directory cache)"), "{text}");
    assert!(text.contains("start 3: d (node here, slot 1, no directory cache)"), "{text}");
    assert!(text.contains("left out  x: only GitHub runs it"), "{text}");
    assert!(text.contains("left out  e: it needs x, which was left out"), "{text}");
}

#[test]
fn the_dry_plan_shows_the_node_the_cache_and_the_jobs_that_are_unchanged() {
    let entries = vec![printed("build", &[]), printed("test", &["build"]), printed("lint", &[])];
    let mut memo = Memo { last: Some("box".to_string()), ..Memo::default() };
    memo.hits.insert("here".to_string(), vec![("k1".to_string(), Hit::Exact)]);
    memo.hits.insert("box".to_string(), vec![("k1".to_string(), Hit::Prefix("k0".to_string()))]);
    memo.knows("box", "lint", 80);
    let text = dry_text("ci:push", &entries, 2, &["here", "box"], &memo, true);
    assert!(text.starts_with("3 jobs for ci:push; 2 at a time on here, box"), "{text}");
    assert!(text.contains(&format!("unchanged  lint: since run {}, not started", c(80))), "{text}");
    assert!(text.contains("start 1: build (node here, slot 1, dir cache hit)"), "an exact key beats a restore key: {text}");
    let text = dry_text("ci:push", &entries, 2, &["here", "box"], &memo, false);
    assert!(!text.contains("unchanged"), "--no-cache runs every job: {text}");
    assert!(text.contains("lint (node here, slot 2"), "{text}");
}

#[test]
fn a_job_that_always_runs_starts_when_a_job_it_needs_is_left_out_or_blocked() {
    let mut blocked = entry("mac", &[]);
    blocked.fate = Fate::Block("it runs on macOS".to_string());
    let mut gate = entry("gate", &["mac"]);
    gate.always = true;
    let text = dry_text("ci:push", &[blocked, gate], 2, &["here"], &Memo::default(), true);
    assert!(text.contains("start 1: gate (node here, slot 1"), "{text}");
    assert!(!text.contains("ring"), "{text}");
}

#[test]
fn the_dry_plan_as_json_has_the_same_lines_as_the_text() {
    let entries = vec![printed("build", &[]), printed("test", &["build"]), printed("lint", &[]), Entry { fate: Fate::Skip("it publishes".to_string()), ..entry("x", &[]) }];
    let mut memo = Memo { last: Some("box".to_string()), ..Memo::default() };
    memo.hits.insert("box".to_string(), vec![("k1".to_string(), Hit::Exact)]);
    memo.knows("here", "lint", 80);
    let doc = dry_json("ci:push", &entries, 2, &["here", "box"], &memo, true);
    assert_eq!(doc["v"], 1);
    assert_eq!(doc["dry"], true);
    assert_eq!(doc["event"], "ci:push");
    assert_eq!(doc["jobs"], 4);
    assert_eq!(doc["slots"], 2);
    assert_eq!(doc["nodes"], serde_json::json!(["here", "box"]));
    let plan = doc["plan"].as_array().unwrap();
    assert_eq!(plan[0], serde_json::json!({"kind": "unchanged", "id": "lint", "since": c(80).to_string()}));
    assert_eq!(plan[1]["kind"], "start");
    assert_eq!(plan[1]["number"], 1);
    assert_eq!(plan[1]["jobs"][0], serde_json::json!({"id": "build", "node": "box", "slot": 1, "cache": "dir cache hit", "always_runs": false}));
    assert_eq!(plan[2]["jobs"][0]["id"], "test");
    assert_eq!(plan[3], serde_json::json!({"kind": "skipped", "id": "x", "reason": "it publishes"}));
    // the text says the same things
    let text = dry_text("ci:push", &entries, 2, &["here", "box"], &memo, true);
    assert_eq!(text.lines().count(), plan.len() + 1);
}

const CALLS: &str = "jobs:
  scan:
    uses: owner/repo/.github/workflows/scan.yml@v1
  deploy:
    needs: scan
    runs-on: ubuntu-22.04
    steps:
      - run: ls
";

fn called_folder(name: &str) -> Scratch {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-run-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    Scratch::new(root)
}

/// The entries of a workflow whose calls are read from the checkout `root`.
fn planned_called(text: &str, root: &Path) -> Vec<Entry> {
    let options = Options { root: Some(root.to_path_buf()), ..Options::default() };
    let mut workflow = workflow::read(text, "w.yml", &options).unwrap();
    workflow.include_called(&options);
    let catalogue = sample();
    let report = check(&workflow, &catalogue, None);
    let verdicts = verdict::judge(&workflow, &report, &apt::Table::builtin(), &catalogue, None);
    entries_of(Path::new("w.yml"), &workflow, &report, &verdicts, &catalogue, &Listing::new(root))
}

#[test]
fn a_call_of_a_workflow_that_is_absent_from_the_checkout_is_blocked_and_the_job_after_it_is_left_out() {
    let root = called_folder("call-missing");
    let entries = planned_called(CALLS, &root);
    let Fate::Block(why) = fate(&entries, "scan") else { panic!("{:?}", fate(&entries, "scan")) };
    assert!(why.contains("owner/repo/.github/workflows/scan.yml@v1") && why.contains("whose jobs are not in this run"), "{why}");
    let fates = effective(&entries);
    assert_eq!(fates[1], Fate::Block("it needs scan, which could not run".to_string()));
    let (done, log) = go(&entries, 2, &[]);
    assert!(matches!(&done[0].end, Final::Blocked(why) if why.contains("scan.yml@v1")), "{:?}", done[0].end);
    assert!(log.borrow().started.is_empty(), "{:?}", log.borrow().started);
    assert_eq!(code_of(&done), 3);
    let text = dry_text("ci:push", &entries, 2, &["here"], &Memo::default(), true);
    assert!(text.contains("blocked  scan: it calls owner/repo/.github/workflows/scan.yml@v1"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_called_file_that_fails_to_read_blocks_the_call_with_the_cause() {
    let root = called_folder("call-broken");
    fs::write(root.join(".github/workflows/bad.yml"), "on: [workflow_call]\njobs: [this is: broken, a map\n").unwrap();
    let text = CALLS.replace("owner/repo/.github/workflows/scan.yml@v1", "./.github/workflows/bad.yml");
    let entries = planned_called(&text, &root);
    let Fate::Block(why) = fate(&entries, "scan") else { panic!("{:?}", fate(&entries, "scan")) };
    assert!(why.contains("./.github/workflows/bad.yml") && !why.contains("that file is not read"), "{why}");
    assert_eq!(code_of(&go(&entries, 2, &[]).0), 3);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_call_that_was_read_is_replaced_by_the_jobs_of_the_called_file() {
    let root = called_folder("call-read");
    fs::write(root.join(".github/workflows/part.yml"), "on: workflow_call\njobs:\n  inner:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n").unwrap();
    let text = CALLS.replace("owner/repo/.github/workflows/scan.yml@v1", "./.github/workflows/part.yml");
    let entries = planned_called(&text, &root);
    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["scan / inner", "deploy"]);
    assert_eq!(fate(&entries, "scan / inner"), &Fate::Run);
    assert_eq!(entries[1].needs, ["scan / inner"]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn clock_words_are_short() {
    assert_eq!(clock(0), "0 s");
    assert_eq!(clock(99), "99 s");
    assert_eq!(clock(100), "1 m 40 s");
    assert_eq!(clock(3725), "62 m 05 s");
}

// ---------------------------------------------------------------------------------------------------------------
// the report of one job

fn ended(exit: Option<i32>, report: &str, log: &str) -> Final {
    outcome_of(exit, report, log).end
}

fn failed(why: &str) -> Final {
    Final::Failed(why.to_string())
}

#[test]
fn a_job_that_passed_says_when_it_was_approximated() {
    let passed = [("Build", StepEnd::Passed, "exit 0")];
    let judged = outcome_of(Some(0), &report(&passed).to_string(), "");
    assert_eq!((judged.end, judged.basis.text().as_str()), (Final::Passed, ""));
    let mut approximated = report(&passed);
    approximated["approximated"] = json!(true);
    let judged = outcome_of(Some(0), &approximated.to_string(), "");
    assert_eq!((judged.end, judged.basis.text().as_str()), (Final::Passed, "(approximated)"));
}

#[test]
fn a_failed_job_names_the_step_and_a_job_that_did_not_run_completely_names_the_step_too() {
    let steps = [("checkout", StepEnd::Provided, ""), ("cargo test", StepEnd::Failed, "the program is not there: cargo"), ("after", StepEnd::Held, "")];
    assert_eq!(ended(Some(1), &report(&steps).to_string(), ""), failed("step 2 cargo test: the program is not there: cargo"));
    let steps = [("build", StepEnd::CouldNotRun, "the action x is not run here"), ("after", StepEnd::NotReached, "")];
    assert_eq!(ended(Some(3), &report(&steps).to_string(), ""), Final::Blocked("step 1 build: the action x is not run here".to_string()));
    let steps = [("build", StepEnd::JobTimedOut, "the 2 minutes of the job were over")];
    assert_eq!(ended(Some(1), &report(&steps).to_string(), ""), Final::TimedOut("step 1 build: the 2 minutes of the job were over".to_string()));
}

#[test]
fn a_job_that_ended_without_a_report_that_can_be_read_is_never_a_pass() {
    assert_eq!(ended(None, "", ""), failed("azci job ended with a signal, but it gave no report of its steps"));
    assert_eq!(ended(Some(101), "not json", ""), failed("azci job ended with exit 101, but it gave no report of its steps"));
    assert_eq!(ended(Some(1), "{}", ""), failed("azci job ended with exit 1, but it gave no report of its steps"));
    for report in ["", "{}", "{\"result\":\"pas", "{\"result\":\"failed\",\"steps\":[]}", "{\"result\":\"passed\",\"steps\":[]}"] {
        assert!(matches!(ended(Some(0), report, ""), Final::Failed(why) if why.starts_with("azci job ended with exit 0, but")), "{report}");
    }
    assert_eq!(code_of(&[]), 3, "a run without a job is not green");
}

#[test]
fn a_job_that_ended_without_a_report_says_the_last_line_of_its_log() {
    let log = "warning: a patch\nAzCI: /node/tools.sqlite.db: Locking error: the file is locked by another process\n\n";
    assert_eq!(ended(Some(2), "", log), failed("azci job ended with exit 2: /node/tools.sqlite.db: Locking error: the file is locked by another process"));
    assert_eq!(ended(None, "  ", "AzCI: stopped"), failed("azci job ended with a signal: stopped"));
    // a report that is there names the step
    let steps = [("t", StepEnd::Failed, "x")];
    assert_eq!(ended(Some(1), &report(&steps).to_string(), "AzCI: other"), failed("step 1 t: x"));
    // exit 0 without a report is no pass either
    assert_eq!(ended(Some(0), "", "AzCI: x"), failed("azci job ended with exit 0: x"));
    assert_eq!(ended(Some(i32::from(end::CANCELLED_EXIT)), "", "AzCI: x"), Final::Cancelled);
}

// ---------------------------------------------------------------------------------------------------------------
// the arguments and the folders

#[test]
fn the_arguments_name_an_event_or_files_and_the_options() {
    let a = parse(&words("ci:pr --parallel 3 --dry --ref v1 --json --manifest m.json --node here")).unwrap();
    assert_eq!(a, Arguments {
        word: Some("ci:pr".to_string()),
        files: vec![],
        reference: Some("v1".to_string()),
        at: None,
        node: Some("here".to_string()),
        parallel: Some(3),
        dry: true,
        json: true,
        manifests: vec!["m.json".to_string()],
        no_cache: false,
        bust: vec![],
        run: None,
        ..Arguments::default()
    });
    assert!(parse(&words("ci:push --no-cache")).unwrap().no_cache);
    assert_eq!(parse(&words("ci:push --bust-cache codegen,docs")).unwrap().bust, ["codegen", "docs"]);
    assert_eq!(parse(&words("ci:push --bust-cache=all")).unwrap().bust, ["all"]);
    assert!(parse(&words("ci:push --bust-cache")).is_err());
    assert!(parse(&words("ci:push")).unwrap().leaves_out_unchanged_jobs());
    assert!(!parse(&words("ci:push --no-cache")).unwrap().leaves_out_unchanged_jobs());
    assert!(!parse(&words("ci:push --bust-cache=codegen")).unwrap().leaves_out_unchanged_jobs());
    assert_eq!(parse(&words("a.yml b.yml")).unwrap().files, ["a.yml", "b.yml"]);
    assert_eq!(parse(&[]).unwrap(), Arguments::default());
    for bad in ["ci:push a.yml", "ci:push ci:pr", "--parallel 0", "--parallel x", "--parallel", "--wat"] {
        assert!(parse(&words(bad)).is_err(), "{bad}");
    }
    assert!(parse(&words("--wat")).unwrap_err().contains("usage: azci run [ci:push"));
}

#[test]
fn a_commit_id_is_not_a_branch() {
    let at = |text: &str| parse(&words(text)).map(|options| options.at.map(|at| at.variables()));
    let pull = at("ci:pr --as refs/pull/7/merge --base main --head topic").unwrap().unwrap();
    assert_eq!(pull.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>(), ["GITHUB_REF=refs/pull/7/merge", "GITHUB_REF_NAME=7/merge", "GITHUB_REF_TYPE=branch", "GITHUB_BASE_REF=main", "GITHUB_HEAD_REF=topic"]);
    for bad in ["--as main", "--as refs/heads/", "--as refs/heads/a..b", "--as refs/pull/x/merge", "--base main", "--as refs/heads/x --base main", "--as refs/pull/7/merge --base a:b", "--as refs/pull/7/merge --base --head"] {
        assert!(at(bad).is_err(), "{bad}");
    }
}

#[test]
fn each_run_has_a_code_of_its_own_and_a_folder_named_by_it() {
    let store = store_in("newrun");
    let (one, dir) = new_run(&store).unwrap();
    assert!(dir.is_dir());
    assert_eq!(dir, store.root.join("ci").join(one.to_string()));
    let (two, _) = new_run(&store).unwrap();
    assert_ne!(one, two);
    assert_eq!(Code::parse(&two.to_string()), Some(two));
}

#[test]
fn a_job_id_that_is_a_safe_file_name_keeps_it() {
    assert_eq!(slug("build"), "build");
    assert_eq!(slug("lint_2.0-x"), "lint_2.0-x");
    assert_eq!(slug(&"x".repeat(80)), "x".repeat(80));
}

/// The disks of macOS and Windows take two names that differ in capital letters only for one file.
#[test]
fn no_two_job_ids_share_a_file_on_a_disk_that_does_not_tell_capitals_apart() {
    let taken = slug("Build").to_lowercase();
    let ids = ["build", "Build", "BUILD", "bUILD", taken.as_str(), "test[a]", "test[A]", "deploy.", "deploy"];
    let names: BTreeSet<String> = ids.iter().map(|id| slug(id).to_lowercase()).collect();
    assert_eq!(names.len(), ids.len(), "{names:?}");
    assert!(slug("Build").starts_with("Build-"));
}

#[test]
fn a_job_does_not_get_the_name_of_a_file_of_the_run_or_of_a_device() {
    for id in ["run", "event", "watch", "dispatch", "about", "outputs", "inputs", "started-by", "con", "nul", "aux.x", "com1", "lpt9", "deploy."] {
        assert_ne!(slug(id), id);
    }
    assert_eq!([slug("console"), slug("com10"), slug("runs")], ["console", "com10", "runs"]);
}

#[test]
fn another_job_id_gets_a_name_with_eight_digits_of_the_whole_id() {
    for id in ["test[ubuntu, 1.80]", "demos / build", "..", ".hidden", "run", "", "a/b", "Build", "event", "build-0123abcd"] {
        let name = slug(id);
        let (head, digits) = name.rsplit_once('-').unwrap_or_else(|| panic!("{id:?} -> {name}"));
        assert!(digits.len() == 8 && digits.chars().all(|c| c.is_ascii_hexdigit()), "{id:?} -> {name}");
        assert!(!name.contains('/') && !name.starts_with('.') && head.chars().count() <= 64, "{id:?} -> {name}");
    }
    assert!(slug("test[ubuntu, 1.80]").starts_with("test_ubuntu__1.80_-"));
    assert_ne!(slug("run"), "run");
}

#[test]
fn two_job_ids_have_two_names() {
    assert_ne!(slug("Build (linux, x64)"), slug("Build (linux_x64)"));
    assert_ne!(slug("Build (linux, x64)"), slug("Build (linux; x64)"));
    let long = "y".repeat(100);
    assert_ne!(slug(&format!("{long}a")), slug(&format!("{long}b")));
    assert_ne!(slug(&"x".repeat(81)), slug(&"x".repeat(82)));
    assert_ne!(slug("a_b"), slug("a b"));
    assert!(slug(&"x".repeat(200)).chars().count() <= 73);
}

// ---------------------------------------------------------------------------------------------------------------
// the real launcher, with a program in the place of azci

#[cfg(unix)]
fn fake_azci(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let exe = dir.join("fake-azci");
    let code = c(99);
    let mut answer = report(&[("Build", StepEnd::Passed, "exit 0")]);
    answer["caches"] = json!([{"key": "k1", "what": "hit: 5 bytes restored"}]);
    crate::scratch::write_exe(
        &exe,
        &format!("#!/bin/sh\necho \"$@\" > \"$AZCI_CI_CODE_FILE.args\"\necho \"[$GITHUB_EVENT_NAME] [$GITHUB_REF] [$GITHUB_REF_NAME]\" > \"$AZCI_CI_CODE_FILE.env\"\necho {code} > \"$AZCI_CI_CODE_FILE\"\necho '{answer}'\necho 'tools: this run uses jq' >&2\necho a line of the log >&2\nexit 0\n"),
    )
    .unwrap();
    exe
}

#[cfg(unix)]
fn run_fake(name: &str, no_cache: bool) -> (Done, String, Held<PathBuf>) {
    run_fake_for(name, no_cache, None, None)
}

#[cfg(unix)]
fn run_fake_for(name: &str, no_cache: bool, event: Option<&str>, reference: Option<&str>) -> (Done, String, Held<PathBuf>) {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-{name}-{}", std::process::id())));
    let exe = fake_azci(&dir);
    let run = dir.join("run");
    fs::create_dir_all(run.join("art/build")).unwrap();
    let mut spawner = Spawner { exe, root: dir.clone(), dir: run.clone(), no_cache, event: event.map(str::to_string), reference: reference.map(|full| RunRef::parse(full).unwrap()), bust: Vec::new(), jobserver: None, store: None, secrets: ci_secrets::Held::default(), inputs: None, native_at: None, judge: Rc::default(), loaded: Rc::default(), withheld: BTreeMap::new() };
    let mut job = entry("test[linux]", &["build", "unseen"]);
    job.key = "test".to_string();
    job.file = PathBuf::from("/w/rust.yml");
    job.tools = vec!["jq".to_string(), "curl".to_string()];
    let mut running = spawner.start(&job, &job.needs.clone()).unwrap();
    let began = Instant::now();
    let done = loop {
        if let Some(done) = running.poll() {
            break done;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "the job did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    let args = fs::read_to_string(run.join(format!("{}.code.args", slug("test[linux]")))).unwrap();
    (done, args.trim().to_string(), Held::new(run, dir))
}

#[cfg(unix)]
#[test]
fn a_job_is_started_as_azci_job_with_its_cell_its_tools_and_what_it_needs() {
    let (done, args, run) = run_fake("spawn", false);
    assert_eq!(done.end, Final::Passed);
    assert_eq!(done.job, Some(c(99)), "the code of the job is what it wrote to its code file");
    let art = run.join("art").join(slug("test[linux]"));
    assert!(art.is_dir(), "the folder for what the job uploads is made before it starts");
    let want = format!("job /w/rust.yml test --cell test[linux] --json --collect {} --tool jq --tool curl --assume build={} --ran build --ran unseen --from-run", art.display(), run.join("art/build").display());
    assert_eq!(args, want, "a need that left no folder is not given");
    assert_eq!(fs::read_to_string(run.join(format!("{}.log", slug("test[linux]")))).unwrap().trim(), "tools: this run uses jq\na line of the log");
    assert!(fs::read_to_string(run.join(format!("{}.json", slug("test[linux]")))).unwrap().contains("\"passed\""));
    assert_eq!(done.art, None, "a job that uploaded no file has no folder to hand on");
}

#[cfg(unix)]
#[test]
fn the_caches_of_a_job_are_on_its_line() {
    let (done, _, _held) = run_fake("spawncache", false);
    assert_eq!(done.cache, "tools 1, 0 fetched; dir cache k1: hit: 5 bytes restored");
}

#[cfg(unix)]
#[test]
fn no_cache_is_given_on_to_the_job() {
    let (_, args, run) = run_fake("spawnnocache", true);
    let art = run.join("art").join(slug("test[linux]"));
    assert!(args.contains(&format!("--collect {} --no-cache --tool jq", art.display())), "{args}");
}

#[cfg(unix)]
#[test]
fn the_event_and_the_ref_of_the_run_reach_the_job_as_github_variables() {
    let (_, _, run) = run_fake_for("spawnref", false, Some("pull_request"), Some("refs/heads/feature/x"));
    let seen = fs::read_to_string(run.join(format!("{}.code.env", slug("test[linux]")))).unwrap();
    assert_eq!(seen.trim(), "[pull_request] [refs/heads/feature/x] [feature/x]");
    let (_, _, bare) = run_fake_for("spawnbare", false, None, None);
    let seen = fs::read_to_string(bare.join(format!("{}.code.env", slug("test[linux]")))).unwrap();
    assert_eq!(seen.trim(), "[] [] []", "a run of files gives the job empty values");
}

#[test]
fn the_ref_of_a_run_is_named_in_full_or_not_known() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-fullref-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@example.org"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "one"]);
    git(&["tag", "v1"]);
    git(&["branch", "work"]);
    git(&["branch", "both"]);
    git(&["tag", "both"]);
    git(&["update-ref", "refs/remotes/origin/far", "HEAD"]);
    git(&["branch", "abcdef1"]);
    let head = Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "HEAD"]).output().unwrap();
    let head = String::from_utf8(head.stdout).unwrap().trim().to_string();
    let nothing = |_: &str| None;
    let of = |text: &str, event: Option<&str>| ref_of(&parse(&words(text)).unwrap(), &dir, event, &nothing).map(|(at, _)| at.map(|at| at.full().to_string()));
    let known = |text: &str| of(text, Some("push")).unwrap();
    assert_eq!(known("--ref refs/heads/main").as_deref(), Some("refs/heads/main"));
    assert_eq!(known("--ref work").as_deref(), Some("refs/heads/work"));
    assert_eq!(known("--ref v1").as_deref(), Some("refs/tags/v1"));
    assert_eq!(known("--ref origin/far").as_deref(), Some("refs/heads/far"));
    // a remote may keep pull requests beside the branches, and may have a slash in its name
    git(&["remote", "add", "origin", "https://example.org/a/b"]);
    git(&["config", "--add", "remote.origin.fetch", "+refs/pull/*/head:refs/remotes/origin/pr/*"]);
    git(&["update-ref", "refs/remotes/origin/pr/7", "HEAD"]);
    git(&["remote", "add", "team/up", "https://example.org/c/b"]);
    git(&["update-ref", "refs/remotes/team/up/main", "HEAD"]);
    assert_eq!(known("--ref origin/far").as_deref(), Some("refs/heads/far"));
    assert_eq!(known("--ref origin/pr/7"), None);
    assert_eq!(known("--ref team/up/main").as_deref(), Some("refs/heads/main"));
    // a branch can look like a commit
    assert_eq!(known("--ref abcdef1").as_deref(), Some("refs/heads/abcdef1"));
    // a commit is on no branch for sure, also when a branch has it
    assert_eq!(known(&format!("--ref {head}")), None);
    // git takes a whole id for the commit, also when a branch is named like it
    git(&["update-ref", &format!("refs/heads/{head}"), "HEAD"]);
    assert_eq!(known(&format!("--ref {head}")), None);
    git(&["update-ref", "-d", &format!("refs/heads/{head}")]);
    assert_eq!(known(&format!("--ref {}", &head[..12])), None);
    assert_eq!(known("--ref HEAD~0"), None);
    assert_eq!(known(&format!("--ref {head} --as refs/heads/topic")).as_deref(), Some("refs/heads/topic"));
    let why = of("--ref both", Some("push")).unwrap_err();
    assert!(why.contains("refs/heads/both") && why.contains("refs/tags/both"), "{why}");
    // without --ref it is the branch of the checkout, and that of a second worktree too
    assert_eq!(known("").as_deref(), Some("refs/heads/main"));
    let second = dir.join("second");
    git(&["worktree", "add", "-q", &second.display().to_string(), "work"]);
    assert_eq!(ci_ref::of_checkout(&second).unwrap().full(), "refs/heads/work");
    git(&["checkout", "-q", "--detach"]);
    assert_eq!(known(""), None);
    // a pull request by hand goes into the main branch of the clone, when the clone knows it
    git(&["checkout", "-q", "main"]);
    let pull = |text: &str, variable: &dyn Fn(&str) -> Option<String>| ref_of(&parse(&words(text)).unwrap(), &dir, Some("pull_request"), variable).unwrap();
    let base = || pull("", &nothing).0.and_then(|at| at.base().map(str::to_string));
    assert_eq!(base(), None);
    assert!(pull("", &nothing).1.unwrap().contains("is not known: --as refs/pull/NUMBER/merge --base BRANCH says it"));
    git(&["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
    git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/trunk"]);
    assert_eq!(base().as_deref(), Some("trunk"));
    assert!(pull("", &nothing).1.unwrap().starts_with("taken as a pull request into trunk"));
    // the commit that --ref names comes from its own branch and not from that of the checkout
    assert_eq!(pull("--ref work", &nothing).0.unwrap().head(), Some("work"));
    assert_eq!(pull(&format!("--ref {head}"), &nothing).0.unwrap().head(), None);
    // in a job of a pull request on GitHub the variables say all of it
    let github = |of: &'static [(&'static str, &'static str)]| move |name: &str| of.iter().find(|(there, _)| *there == name).map(|(_, value)| value.to_string());
    let there = github(&[("GITHUB_ACTIONS", "true"), ("GITHUB_REF", "refs/pull/9/merge"), ("GITHUB_BASE_REF", "release"), ("GITHUB_HEAD_REF", "fix")]);
    let (at, line) = pull("", &there);
    assert_eq!((at.map(|at| ci_ref::words(&at).join(" ")), line), (Some("--as refs/pull/9/merge --base release --head fix".to_string()), None));
    let there = github(&[("GITHUB_ACTIONS", "true"), ("GITHUB_REF", "refs/tags/v9")]);
    let push = |text: &str| ref_of(&parse(&words(text)).unwrap(), &dir, Some("push"), &there).unwrap().0.map(|at| at.full().to_string());
    assert_eq!(push("").as_deref(), Some("refs/tags/v9"));
    assert_eq!(push("--ref work").as_deref(), Some("refs/heads/work"));
    // outside of GitHub the variables are those of a terminal, and say nothing
    let terminal = github(&[("GITHUB_REF", "refs/tags/v9")]);
    assert_eq!(ref_of(&Arguments::default(), &dir, Some("push"), &terminal).unwrap().0.unwrap().full(), "refs/heads/main");
}

#[test]
fn a_job_for_one_branch_runs_on_that_branch_only() {
    let text = "on: push\njobs:\n  test:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  release:\n    if: github.ref == 'refs/heads/master' && github.repository != ''\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  tag:\n    if: github.ref_type == 'tag'\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n";
    let fates = |full: Option<&str>| -> Vec<String> {
        let mut options = workflow::Options::default();
        options.facts.set("github.repository", crate::expr::Value::Text("a/b".to_string()));
        if let Some(full) = full {
            RunRef::parse(full).unwrap().put(&mut options.facts);
        }
        let flow = workflow::read(text, "t.yml", &options).unwrap();
        let listing = Listing::new(Path::new("/there-is-no-such-checkout"));
        flow.jobs
            .iter()
            .map(|job| match fate_of(&flow, job, None, &listing) {
                Fate::Run => "run".to_string(),
                Fate::Skip(_) => "skip".to_string(),
                Fate::Block(why) => format!("block: {why}"),
                other => format!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(fates(Some("refs/heads/master")), ["run", "run", "skip"]);
    assert_eq!(fates(Some("refs/heads/topic")), ["run", "skip", "skip"]);
    assert_eq!(fates(Some("refs/tags/master")), ["run", "skip", "run"]);
    let bare = fates(None);
    assert_eq!(bare[0], "run");
    assert!(bare[1].starts_with("block: its `if:` asks for github.ref,") && bare[2].starts_with("block: its `if:` asks for github.ref_type,"), "{bare:?}");
}

#[test]
fn a_script_that_reads_the_branch_runs_when_the_branch_is_known() {
    let text = "on: push\njobs:\n  test:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo \"$GITHUB_REF_NAME $GITHUB_EVENT_NAME ${GITHUB_HEAD_REF}\"\n";
    let demands = |at: Option<&str>| {
        let mut options = workflow::Options::default();
        options.facts.set("github.event_name", crate::expr::Value::Text("push".to_string()));
        if let Some(full) = at {
            RunRef::parse(full).unwrap().put(&mut options.facts);
        }
        let flow = workflow::read(text, "t.yml", &options).unwrap();
        check(&flow, &sample(), None).demands.iter().map(|demand| demand.what.clone()).filter(|what| what.starts_with('$')).collect::<Vec<_>>()
    };
    assert!(demands(Some("refs/heads/topic")).is_empty());
    assert_eq!(demands(None), ["$GITHUB_REF_NAME", "$GITHUB_HEAD_REF"]);
}

/// The fates of the jobs of a file in a checkout, called files with it.
fn fates_in(root: &Path, file: &str, at: Option<&RunRef>) -> Vec<(String, String)> {
    let event = Event::from_args(Some("push"), &[]).unwrap();
    let (flow, _) = check::read_for(&root.join(".github/workflows").join(file), event.as_ref(), at, true).unwrap();
    let listing = Listing::new(root);
    let word = |fate: Fate| match fate {
        Fate::Run => "run".to_string(),
        Fate::Skip(_) => "skip".to_string(),
        Fate::Block(why) => format!("block: {why}"),
        other => format!("{other:?}"),
    };
    flow.jobs.iter().map(|job| (job.id.clone(), word(fate_of(&flow, job, None, &listing)))).collect()
}

#[test]
fn a_job_that_asks_for_the_branch_in_another_way_starts_for_no_other_branch() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-ways-{}", std::process::id())));
    let folder = root.join(".github/workflows");
    fs::create_dir_all(&folder).unwrap();
    let job = |name: &str, more: &str| format!("  {name}:\n{more}    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n");
    let asks = |name: &str, needs: &str, condition: &str| job(name, &format!("{needs}    if: {condition}\n"));
    let mut text = "on: push\njobs:\n".to_string();
    text += &asks("event", "", "github.event.ref == 'refs/heads/master'");
    text += &asks("index", "", "github['ref'] == 'refs/heads/master'");
    text += &asks("into", "", "github.event.pull_request.base.ref == 'master'");
    text += &asks("default", "", "github.ref == format('refs/heads/{0}', github.event.repository.default_branch)");
    text += "  gate:\n    runs-on: ubuntu-22.04\n    outputs: {release: '${{ steps.a.outputs.r }}'}\n    steps:\n      - id: a\n        run: echo \"r=${GITHUB_REF##*/}\" >> \"$GITHUB_OUTPUT\"\n";
    text += &asks("gated", "    needs: gate\n", "needs.gate.outputs.release == 'master'");
    text += "  files:\n    runs-on: ubuntu-22.04\n    outputs: {rust: '${{ steps.a.outputs.r }}'}\n    steps:\n      - id: a\n        run: echo r=1 >> \"$GITHUB_OUTPUT\"\n";
    text += &asks("changed", "    needs: files\n", "needs.files.outputs.rust == '1'");
    // the usual way to find what changed: it reads the branches for git, and says nothing about them
    text += "  diff:\n    runs-on: ubuntu-22.04\n    outputs: {docs: '${{ steps.a.outputs.r }}'}\n    steps:\n      - uses: actions/checkout@v4\n        with: {ref: '${{ github.head_ref }}'}\n      - run: echo on $GITHUB_REF_NAME\n      - id: a\n        run: |\n          git fetch origin ${{ github.event.pull_request.base.sha }}\n          git diff --name-only origin/$GITHUB_BASE_REF | grep docs && echo r=1 >> \"$GITHUB_OUTPUT\"\n";
    text += &asks("docs", "    needs: diff\n", "needs.diff.outputs.docs == '1'");
    text += &asks("release", "", "github.ref == 'refs/heads/master'");
    text += &asks("after", "    needs: release\n", "always() && needs.release.result == 'success'");
    text += &asks("cleanup", "    needs: release\n", "always() && needs.release.result != 'failure'");
    text += &asks("called", "    needs: call\n", "always() && needs.call.result != 'skipped'");
    text += "  call:\n    uses: ./.github/workflows/called.yml\n    with:\n      release: ${{ github.ref == 'refs/heads/master' }}\n      open: ${{ github.ref_name == github.event.repository.default_branch }}\n      plain: ${{ github.sha }}\n";
    // it runs when some of the jobs of the called file ran
    text += &job("behind", "    needs: call\n");
    // a gate that has the ref in a variable of the job, one that gives it out, one that writes a block, one that asks grep
    for (name, env, value, script) in [
        ("var", "    env: {BRANCH: '${{ github.ref_name }}'}\n", "steps.a.outputs.r", "[ \"$BRANCH\" = main ] && echo r=1 >> \"$GITHUB_OUTPUT\""),
        ("direct", "", "github.ref_name", "echo"),
        ("block", "", "steps.a.outputs.r", "{\n            echo \"r=$GITHUB_REF_NAME\"\n          } >> \"$GITHUB_OUTPUT\""),
        ("grep", "", "steps.a.outputs.r", "if echo \"$GITHUB_REF\" | grep -q main; then\n            echo r=1 >> \"$GITHUB_OUTPUT\"\n          fi"),
    ] {
        text += &format!("  gate-{name}:\n{env}    runs-on: ubuntu-22.04\n    outputs: {{r: '${{{{ {value} }}}}'}}\n    steps:\n      - id: a\n        run: |\n          {script}\n");
        text += &asks(&format!("by-{name}"), &format!("    needs: gate-{name}\n"), &format!("needs.gate-{name}.outputs.r == 'main'"));
    }
    fs::write(folder.join("a.yml"), text).unwrap();
    let mut called = "on:\n  workflow_call:\n    inputs:\n      release: {type: boolean}\n      open: {type: boolean}\n      plain: {type: string}\njobs:\n".to_string();
    called += &asks("open", "", "inputs.open");
    called += &asks("release", "", "inputs.release");
    called += &asks("plain", "", "inputs.plain != ''");
    fs::write(folder.join("called.yml"), called).unwrap();

    let at = |full: &str| RunRef::parse(full).unwrap();
    let of = |at: Option<&RunRef>| -> std::collections::BTreeMap<String, String> { fates_in(&root, "a.yml", at).into_iter().collect() };
    let topic = of(Some(&at("refs/heads/topic")));
    for name in ["event", "index", "into"] {
        assert_eq!(topic[name], "skip", "{name}");
    }
    for name in ["release", "after", "call / release"] {
        assert_eq!(topic[name], "skip", "{name}");
    }
    for name in ["default", "gated", "by-var", "by-direct", "by-block", "by-grep", "call / open"] {
        assert!(topic[name].starts_with("block: its `if:` asks for "), "{name}: {}", topic[name]);
    }
    for name in ["gate", "files", "changed", "diff", "docs", "cleanup", "called", "behind", "call / plain"] {
        assert_eq!(topic[name], "run", "{name}");
    }
    let master = of(Some(&at("refs/heads/master")));
    for name in ["event", "index", "docs", "release", "after", "call / release", "call / plain"] {
        assert_eq!(master[name], "run", "{name}");
    }
    let bare = of(None);
    for name in ["event", "index", "into", "default", "gated", "release", "after", "call / release"] {
        assert!(bare[name].starts_with("block: its `if:` asks for "), "{name}: {}", bare[name]);
    }
}

#[cfg(unix)]
#[test]
fn a_program_that_is_not_there_is_a_job_that_did_not_start() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-nospawn-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    let mut spawner = Spawner { exe: dir.join("not-there"), root: dir.clone(), dir: dir.clone(), no_cache: false, event: None, reference: None, bust: Vec::new(), jobserver: None, store: None, secrets: ci_secrets::Held::default(), inputs: None, native_at: None, judge: Rc::default(), loaded: Rc::default(), withheld: BTreeMap::new() };
    let why = spawner.start(&entry("a", &[]), &[]).err().unwrap();
    assert!(why.contains("not-there"), "{why}");
}

// ---------------------------------------------------------------------------------------------------------------
// runs that go on, stop and are listed

fn store_in(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-store-{name}-{}", std::process::id())));
    fs::create_dir_all(&root).unwrap();
    Held::new(Store { root: root.to_path_buf() }, root)
}

#[test]
fn a_run_goes_on_until_it_has_a_summary_or_is_cancelled() {
    let store = store_in("going");
    assert!(!is_going(&store, c(5)), "no folder");
    let dir = store.root.join("ci").join(c(5).to_string());
    fs::create_dir_all(&dir).unwrap();
    assert!(is_going(&store, c(5)));
    fs::write(dir.join("cancelled"), "").unwrap();
    assert!(!is_going(&store, c(5)));
    fs::create_dir_all(store.root.join("ci").join(c(6).to_string())).unwrap();
    fs::write(store.root.join("ci").join(c(6).to_string()).join("run.json"), "{}").unwrap();
    assert!(!is_going(&store, c(6)));
}

#[test]
fn a_missing_run_is_named_and_the_status_of_an_empty_store_is_a_state_sentence() {
    let store = store_in("nocancel");
    let why = cancel_run(&store, c(3)).unwrap_err();
    assert_eq!(why, format!("there is no run {}", c(3)));
    assert_eq!(status_text(&store, Some(c(3))).unwrap_err(), why);
    assert_eq!(status_text(&store, None).unwrap(), "no runs yet");
}

/// A log of `mebibytes` MiB: a line about tools first, lines of text, and a last line.
fn big_log(path: &Path, mebibytes: usize) {
    use std::io::Write;
    let mut file = fs::File::create(path).unwrap();
    file.write_all(b"tools: this run uses jq\n").unwrap();
    let line = format!("{}\n", "x".repeat(1023));
    for _ in 0..mebibytes * 1024 {
        file.write_all(line.as_bytes()).unwrap();
    }
    file.write_all(b"AzCI: the last line\n").unwrap();
}

#[test]
fn the_end_of_a_job_reads_the_last_lines_and_the_lines_about_caches_of_a_big_log() {
    let dir = called_folder("biglog");
    let path = dir.join("job.log");
    big_log(&path, 24);
    let log = read_log(&path);
    assert_eq!(log.about_caches, "tools: this run uses jq\n");
    assert!(log.last.ends_with("AzCI: the last line\n"), "{}", &log.last[log.last.len().saturating_sub(40)..]);
    assert!(log.last.len() <= LAST_LINES * 1100, "{}", log.last.len());
    assert_eq!(ended(Some(1), "", &log.last), failed("azci job ended with exit 1: the last line"));
    assert_eq!(read_log(&dir.join("missing.log")).last, "");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_line_longer_than_the_limit_is_cut_and_the_rest_of_the_log_is_read() {
    let dir = called_folder("longline");
    let path = dir.join("job.log");
    fs::write(&path, format!("{}\ntools: copied jq\nlast\n", "y".repeat(100_000))).unwrap();
    let log = read_log(&path);
    assert_eq!(log.about_caches, "tools: copied jq\n");
    assert!(log.last.ends_with("tools: copied jq\nlast\n"));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_report_is_read_up_to_its_limit_and_a_link_is_skipped() {
    let dir = called_folder("capped");
    let report = dir.join("report.json");
    fs::write(&report, vec![b'a'; 20 * 1024 * 1024]).unwrap();
    assert_eq!(read_capped(&report, MOST_REPORT_BYTES).len() as u64, MOST_REPORT_BYTES);
    assert_eq!(read_capped(&report, 10), "aaaaaaaaaa");
    std::os::unix::fs::symlink(&report, dir.join("link.json")).unwrap();
    assert_eq!(read_capped(&dir.join("link.json"), 10), "");
    assert_eq!(read_capped(&dir, 10), "");
    assert_eq!(read_capped(&dir.join("missing"), 10), "");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn two_jobs_that_differ_in_punctuation_have_two_sets_of_files() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-twoslugs-{}", std::process::id())));
    let exe = fake_azci(&dir);
    let run = dir.join("run");
    fs::create_dir_all(&run).unwrap();
    let mut spawner = Spawner { exe, root: dir.clone(), dir: run.clone(), no_cache: false, event: None, reference: None, bust: Vec::new(), jobserver: None, store: None, secrets: ci_secrets::Held::default(), inputs: None, native_at: None, judge: Rc::default(), loaded: Rc::default(), withheld: BTreeMap::new() };
    let mut running = Vec::new();
    for id in ["Build (linux, x64)", "Build (linux_x64)"] {
        let mut job = entry(id, &[]);
        job.key = "build".to_string();
        running.push(spawner.start(&job, &[]).unwrap());
    }
    let began = Instant::now();
    let mut ended = 0;
    while ended < running.len() {
        ended = running.iter_mut().filter_map(|r| r.poll()).count().max(ended);
        assert!(began.elapsed() < Duration::from_secs(20), "the jobs are still running");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (one, two) = (slug("Build (linux, x64)"), slug("Build (linux_x64)"));
    assert_ne!(one, two);
    for name in [&one, &two] {
        assert!(run.join(format!("{name}.log")).is_file() && run.join(format!("{name}.json")).is_file() && run.join(format!("{name}.pid")).is_file(), "{name}");
        assert!(run.join("art").join(name).is_dir(), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn cancel_stops_the_processes_of_the_run_and_marks_the_jobs() {
    use std::os::unix::process::CommandExt;
    let store = store_in("cancel");
    let dir = store.root.join("ci").join(c(1).to_string());
    fs::create_dir_all(&dir).unwrap();
    let mut child = Command::new(azul_testroom::child()).args(["wait", "60000"]).process_group(0).spawn().unwrap();
    fs::write(dir.join("test.pid"), crate::process_id::line_of(child.id())).unwrap();
    // a big log and a link in the folder of the run are skipped
    big_log(&dir.join("test.log"), 24);
    std::os::unix::fs::symlink("/etc/passwd", dir.join("link.pid")).unwrap();
    // the job of the workspace is running, its guest has ended
    let workspace = store.create(&Spec::default()).unwrap();
    workspace.write_state(&State::new(Status::Running)).unwrap();
    let step = store.create(&Spec::default()).unwrap();
    step.write_state(&State::new(Status::Passed)).unwrap();
    fs::write(workspace.dir.join("current"), step.code.to_string()).unwrap();
    fs::write(dir.join("test.code"), workspace.code.to_string()).unwrap();
    assert!(is_going(&store, c(1)));
    let began_cancel = Instant::now();
    assert_eq!(cancel_run(&store, c(1)).unwrap(), 1);
    assert!(began_cancel.elapsed() < Duration::from_secs(5), "{:?}", began_cancel.elapsed());
    assert_eq!(workspace.state().status, Status::Cancelled);
    assert!(dir.join("cancelled").exists() && !is_going(&store, c(1)));
    let began = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(began.elapsed() < Duration::from_secs(10), "the process was not stopped");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_status_lists_the_runs_and_names_the_jobs_of_one() {
    let store = store_in("status");
    let (entries, done) = finished();
    let doc = doc_of(c(7), &entries, &done, 150);
    let dir_of = |n: u64| store.root.join("ci").join(c(n).to_string());
    fs::create_dir_all(dir_of(7)).unwrap();
    fs::write(dir_of(7).join("run.json"), serde_json::to_string(&doc).unwrap()).unwrap();
    // the folders are listed by the time they were made, newest first
    std::thread::sleep(Duration::from_millis(30));
    fs::create_dir_all(dir_of(8)).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    fs::create_dir_all(dir_of(9)).unwrap();
    fs::write(dir_of(9).join("cancelled"), "").unwrap();
    assert_eq!(
        status_text(&store, None).unwrap(),
        format!("run {}  cancelled\nrun {}  running\nrun {}  failed  1 passed, 0 unchanged, 1 failed, 0 skipped, 1 blocked, 1 left out", c(9), c(8), c(7))
    );
    let one = status_text(&store, Some(c(7))).unwrap();
    assert!(one.starts_with(&format!("run {}: failed (ci:push)\n  build  passed  job {}", c(7), c(214))), "{one}");
    assert!(one.contains(&format!("  test  failed  job {}  step 3 cargo test: exit 101", c(215))), "{one}");
    assert!(one.contains("  mac  blocked  it runs on macOS"), "{one}");
    assert!(status_text(&store, Some(c(8))).unwrap().starts_with(&format!("run {}: running", c(8))));
    assert!(!status_text(&store, Some(c(8))).unwrap().contains("Next:"));
}

#[test]
fn a_run_made_by_the_watcher_has_its_code_given() {
    assert_eq!(parse(&words(&format!("ci:push --ref abc1234 --run {}", c(12)))).unwrap().run, Some(c(12)));
    let why = parse(&words("--run x")).unwrap_err();
    assert!(why.contains("is not a job code"), "{why}");
}

#[test]
fn a_run_code_is_told_from_a_job_code_by_its_folder() {
    let store = store_in("runof");
    let one = vec![c(40).to_string()];
    assert_eq!(run_of(&store, &one), None, "no folder");
    fs::create_dir_all(store.root.join("ci").join(c(40).to_string())).unwrap();
    assert_eq!(run_of(&store, &one), Some(c(40)));
    assert_eq!(run_of(&store, &[]), None);
    assert_eq!(run_of(&store, &words("--json")), None);
    assert_eq!(run_of(&store, &words("abc")), None);
}

#[test]
fn the_status_names_the_runs_that_go_on_and_how_to_follow_or_stop_them() {
    let store = store_in("goinglines");
    assert!(going_lines(&store).is_empty());
    let dir_of = |n: u64| store.root.join("ci").join(c(n).to_string());
    fs::create_dir_all(dir_of(51)).unwrap();
    fs::create_dir_all(dir_of(52)).unwrap();
    fs::write(dir_of(52).join("cancelled"), "").unwrap();
    assert_eq!(going_lines(&store), [format!("run {0}  running  (azci watch {0} follows it, azci cancel {0} stops it)", c(51))]);
}

#[test]
fn watching_a_run_ends_with_the_exit_code_of_its_jobs() {
    let store = store_in("watchrun");
    let dir_of = |n: u64| store.root.join("ci").join(c(n).to_string());
    let (entries, done) = finished();
    let doc = doc_of(c(61), &entries, &done, 150);
    fs::create_dir_all(dir_of(61)).unwrap();
    fs::write(dir_of(61).join("run.json"), serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(watch_run(&store, &[c(61).to_string()]).unwrap(), 1, "a job of the sample failed");
    fs::create_dir_all(dir_of(62)).unwrap();
    fs::write(dir_of(62).join("cancelled"), "").unwrap();
    assert_eq!(watch_run(&store, &[c(62).to_string()]).unwrap(), 130);
    fs::create_dir_all(dir_of(63)).unwrap();
    fs::write(dir_of(63).join("run.json"), end::tests::summary("w.yml", &[("a", Final::Passed, Vec::new())]).to_string()).unwrap();
    assert_eq!(watch_run(&store, &[c(63).to_string()]).unwrap(), 0);
    // a run that goes on: the time is out after the first look
    fs::create_dir_all(dir_of(64)).unwrap();
    assert_eq!(watch_run(&store, &[c(64).to_string(), "--timeout".to_string(), "1s".to_string()]).unwrap(), crate::follow::STILL_RUNNING);
    assert!(watch_run(&store, &[c(61).to_string(), c(62).to_string()]).is_err());
    assert!(watch_run(&store, &[c(61).to_string(), "--hook".to_string(), "x".to_string()]).is_err());
}

#[test]
fn a_job_with_step_cache_lines_is_run_and_the_store_is_asked_for_the_tools_of_its_other_steps() {
    let entries = planned(
        "jobs:
  codegen:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - id: cg
        run: azci cache step restore codegen --deps api.json --outputs target/codegen
      - run: ls
        if: steps.cg.outputs.hit != 'true'
      - run: azci cache step save codegen
",
    );
    assert_eq!(fate(&entries, "codegen"), &Fate::Run);
    assert!(entries[0].tools.iter().all(|tool| tool != "azci"), "{:?}", entries[0].tools);
}

#[test]
fn a_job_with_a_multi_line_argument_runs() {
    let entries = planned(include_str!("../testdata/multi-line-steps.yml"));
    assert_eq!(fate(&entries, "test_lib_e2e_build"), &Fate::Run);
}

// ---------------------------------------------------------------------------------------------------------------
// several machines

/// A machine for the tests: `script` says what becomes of the tries in turn, and the last word stays.
struct Machine {
    name: &'static str,
    script: Rc<RefCell<Vec<&'static str>>>,
    log: Rc<RefCell<Vec<String>>>,
    open: bool,
    takes: bool,
    load: f64,
    secrets: ci_secrets::Held,
}

fn silent(began: HadBegun) -> Silent {
    Silent { machine: "box".to_string(), last_ms: Some(5_000), began, why: String::new() }
}

struct OneTry {
    word: &'static str,
    fault: Option<Fault>,
}

impl Running for OneTry {
    fn poll(&mut self) -> Option<Done> {
        // what a machine that is gone says is a pass here on purpose: a fault must win over every end
        let end = match self.word {
            "fails" => Final::Failed("step 1".to_string()),
            _ => Final::Passed,
        };
        self.fault = match self.word {
            "lost" => Some(Fault::Lost("no answer".to_string())),
            "silent" => Some(Fault::StoppedAnswering(silent(HadBegun::Yes))),
            "maybe" => Some(Fault::StoppedAnswering(silent(HadBegun::NotKnown))),
            "busy" => Some(Fault::TurnedAway("it runs 4 jobs already".to_string())),
            _ => None,
        };
        Some(Done { job: Some(c(7)), ..Done::without_running(end) })
    }

    fn fault(&self) -> Option<Fault> {
        self.fault.clone()
    }
}

impl Launcher for Machine {
    fn start(&mut self, entry: &Entry, _: &[String]) -> Result<Box<dyn Running>, String> {
        self.log.borrow_mut().push(format!("{} on {}", entry.id, self.name));
        let mut script = self.script.borrow_mut();
        let word = if script.len() > 1 { script.remove(0) } else { script[0] };
        Ok(Box::new(OneTry { word, fault: None }))
    }

    fn takes(&self, entry: &Entry) -> Result<(), NotHere> {
        self.secrets.serves(entry)?;
        if self.takes { Ok(()) } else { Err(NotHere::OtherAzci) }
    }

    fn open(&mut self) -> Result<(), String> {
        if self.open { Ok(()) } else { Err("it does not answer".to_string()) }
    }

    fn report(&self) -> plan::NodeReport {
        let mut report = bare(self.name);
        report.press(self.load, 0, 1);
        report
    }
}

fn machine(name: &'static str, log: &Rc<RefCell<Vec<String>>>, script: &[&'static str]) -> Machine {
    Machine { name, script: Rc::new(RefCell::new(script.to_vec())), log: log.clone(), open: true, takes: true, load: 0.0, secrets: ci_secrets::Held::default() }
}

fn spread_with(entries: &[Entry], machines: &mut [Machine], slots: usize, limits: Limits, memo: &Memo) -> Vec<Done> {
    let mut nodes: Vec<Node> = machines.iter_mut().map(|m| Node { name: m.name.to_string(), slots, launcher: m }).collect();
    let mut pauses = 0;
    drive_patient(entries, &mut nodes, &|_, _| 0, memo, true, limits, &mut |_| {
        pauses += 1;
        assert!(pauses < 10_000, "the run does not end");
        std::thread::sleep(Duration::from_millis(1));
    })
}

fn quick() -> Limits {
    Limits { patience: Duration::from_millis(40), rest: Duration::from_millis(5), at_once: usize::MAX }
}

/// A second start would do twice what the job does outside: publish, deploy, send. So a machine that is free and would pass it does not get it.
#[test]
fn a_job_that_had_begun_never_starts_a_second_time_by_itself() {
    for word in ["lost", "silent", "maybe"] {
        let log = Rc::default();
        let memo = Memo::default();
        let mut machines = [machine("box", &log, &[word, "passes"]), machine("pc", &log, &["passes"])];
        let done = spread_with(&[printed("a", &[]), entry("b", &["a"])], &mut machines, 1, quick(), &memo);
        assert_eq!(*log.borrow(), ["a on box"], "{word}: neither the job again nor the one that needs it");
        assert_eq!((done[0].end.word(), done[0].node.as_str(), done[1].end.word()), ("lost", "box", "skipped"), "{word}");
        assert_eq!(code_of(&done), 1, "{word}");
        assert!(memo.recall("box", &printed("a", &[])).is_none(), "{word}: it has not passed");
    }
}

#[test]
fn the_end_of_a_job_names_the_machine_that_stopped_answering_and_its_last_contact() {
    let log = Rc::default();
    let entries = [entry("a", &[])];
    for (word, began, text) in [("silent", HadBegun::Yes, "The job had begun there"), ("maybe", HadBegun::NotKnown, "It is not known whether the job began there")] {
        let done = spread_with(&entries, &mut [machine("box", &log, &[word])], 1, quick(), &Memo::default());
        assert_eq!(done[0].end, Final::StoppedAnswering(silent(began)));
        let verdict = verdict_of(&entries, &done, None);
        let said = summary_json(c(1), "push", &entries, &done, &verdict, &[], &[], 3);
        let row = &said["jobs"][0];
        assert_eq!(row["stopped_answering"], serde_json::json!({"machine": "box", "last_ms": 5_000, "began": began.word(), "why": ""}));
        assert_eq!((row["state"].as_str(), said["exit"].as_u64()), (Some("lost"), Some(1)));
        assert_eq!(Final::of_row(row).unwrap().0, done[0].end, "whoever reads the summary reads the same end");
        let lines = summary(c(1), "push", &entries, &done, 1, 3);
        assert!(lines.contains("box stopped answering, its last contact was at 1970-01-01T00:00:05Z") && lines.contains(text), "{lines}");
    }
}

#[test]
fn a_job_that_fails_is_not_run_again() {
    let log = Rc::default();
    let done = spread_with(&[entry("a", &[])], &mut [machine("box", &log, &["fails"]), machine("pc", &log, &["passes"])], 1, quick(), &Memo::default());
    assert_eq!(log.borrow().len(), 1);
    assert_eq!(done[0].end, Final::Failed("step 1".to_string()));
}

#[test]
fn a_job_that_is_turned_away_goes_on_and_uses_no_try() {
    let log = Rc::default();
    let mut machines = [machine("box", &log, &["busy", "busy", "passes"]), machine("pc", &log, &["passes"])];
    machines[1].load = 5.0;
    let done = spread_with(&[entry("a", &[])], &mut machines, 1, quick(), &Memo::default());
    assert_eq!(done[0].end, Final::Passed);
    // a machine that never has room ends the job, and the run is not green
    let done = spread_with(&[entry("a", &[])], &mut [machine("box", &log, &["busy"])], 1, Limits { rest: Duration::ZERO, ..quick() }, &Memo::default());
    assert!(matches!(&done[0].end, Final::Blocked(why) if why.contains("runs 4 jobs already")), "{:?}", done[0]);
    assert_eq!(code_of(&done), 3);
}

/// A job that reads a secret, and two machines beside `good`: `bad` may not see it.
fn with_a_secret() -> Entry {
    Entry { secrets: vec!["GH_TOKEN".to_string()], ..entry("a", &[]) }
}

fn that_may_not_see(mut machine: Machine) -> Machine {
    machine.secrets = ci_secrets::Held::refused("AzWorkspace: bad may not see the secret GH_TOKEN");
    machine
}

#[test]
fn a_job_that_moves_or_is_tried_again_goes_to_no_machine_that_may_not_see_its_secret() {
    // its machine is full: it moves past `bad`, which has the most room, to the one that may
    let log = Rc::default();
    let mut good = machine("good", &log, &["passes"]);
    good.load = 9.0;
    let mut machines = [machine("box", &log, &["busy"]), that_may_not_see(machine("bad", &log, &["passes"])), good];
    let done = spread_with(&[with_a_secret()], &mut machines, 1, quick(), &Memo::default());
    assert_eq!(*log.borrow(), ["a on box", "a on good"]);
    assert_eq!(done[0].end, Final::Passed);
    // it is turned away and asked again: still not there
    let log = Rc::default();
    let mut machines = [machine("box", &log, &["busy", "busy", "passes"]), that_may_not_see(machine("bad", &log, &["passes"]))];
    let done = spread_with(&[with_a_secret()], &mut machines, 1, quick(), &Memo::default());
    assert_eq!(*log.borrow(), ["a on box", "a on box", "a on box"]);
    assert_eq!(done[0].end, Final::Passed);
}

#[test]
fn a_job_that_only_a_machine_without_its_secret_could_take_does_not_start_and_names_the_secret() {
    let log = Rc::default();
    let done = spread_with(&[with_a_secret()], &mut [that_may_not_see(machine("bad", &log, &["passes"]))], 1, quick(), &Memo::default());
    assert!(matches!(&done[0].end, Final::Blocked(why) if why.contains("may not see the secret GH_TOKEN")), "{:?}", done[0]);
    assert!(log.borrow().is_empty(), "it never started");
    // the machine that could lost it, and this one is left
    let mut machines = [machine("box", &log, &["lost"]), that_may_not_see(machine("bad", &log, &["passes"]))];
    let done = spread_with(&[with_a_secret()], &mut machines, 1, quick(), &Memo::default());
    assert_eq!(*log.borrow(), ["a on box"]);
    assert!(matches!(&done[0].end, Final::Lost(why) if why.contains("not started again by itself")), "{:?}", done[0]);
    // a job that reads none runs there
    let done = spread_with(&[entry("b", &[])], &mut [that_may_not_see(machine("bad", &log, &["passes"]))], 1, quick(), &Memo::default());
    assert_eq!(done[0].end, Final::Passed);
}

#[test]
fn a_job_that_no_machine_takes_is_blocked_with_every_reason() {
    let log = Rc::default();
    let (mut a, mut b) = (machine("box", &log, &["passes"]), machine("pc", &log, &["passes"]));
    (a.takes, b.takes) = (false, false);
    let done = spread_with(&[entry("a", &[])], &mut [a, b], 1, quick(), &Memo::default());
    assert_eq!(done[0].end, Final::Blocked(format!("no machine takes it: box: {0}; pc: {0}", NotHere::OtherAzci)));
    let mut shut = machine("box", &log, &["passes"]);
    shut.open = false;
    let done = spread_with(&[entry("a", &[])], &mut [shut], 1, quick(), &Memo::default());
    assert!(matches!(&done[0].end, Final::Blocked(why) if why.contains("box: it does not answer")), "{:?}", done[0]);
    assert!(log.borrow().is_empty());
    assert_eq!(code_of(&done), 3);
}

#[test]
fn jobs_go_to_the_machine_with_the_most_room_and_the_longest_chain_goes_first() {
    let log = Rc::default();
    let mut machines = [machine("busy", &log, &["passes"]), machine("idle", &log, &["passes"])];
    machines[0].load = 0.9;
    let entries = [entry("lint", &[]), entry("build", &[]), entry("test", &["build"]), entry("pack", &["test"])];
    let done = spread_with(&entries, &mut machines, 2, quick(), &Memo::default());
    assert!(done.iter().all(|d| d.end == Final::Passed));
    assert_eq!(log.borrow()[..2], ["build on idle", "lint on idle"], "two jobs wait behind build");
    assert_eq!(chains(&entries), [0, 2, 1, 0]);
    assert_eq!(chains(&[entry("a", &["b"]), entry("b", &["a"])]).len(), 2, "a ring ends");
}

#[test]
fn the_jobs_at_one_time_are_counted_over_all_machines() {
    let log = Rc::new(RefCell::new(Log::default()));
    let (mut a, mut b) = (Fake { name: "a", log: log.clone(), ticks: 3, fail: vec![] }, Fake { name: "b", log: log.clone(), ticks: 3, fail: vec![] });
    let entries: Vec<Entry> = ["v", "w", "x", "y", "z"].iter().map(|id| entry(id, &[])).collect();
    let mut nodes = [Node { name: "a".to_string(), slots: 4, launcher: &mut a }, Node { name: "b".to_string(), slots: 4, launcher: &mut b }];
    let done = drive_patient(&entries, &mut nodes, &|_, _| 0, &Memo::default(), true, Limits { at_once: 3, ..quick() }, &mut |_| {});
    assert_eq!(log.borrow().most, 3);
    assert!(done.iter().all(|d| d.end == Final::Passed));
}

#[test]
fn a_run_whose_process_was_killed_is_lost_and_a_broken_summary_is_no_pass() {
    let store = store_in("lostrun");
    let dir = store.root.join("ci").join(c(71).to_string());
    fs::create_dir_all(&dir).unwrap();
    let held = crate::fsio::lock_file(&dir.join(LOCK)).unwrap().unwrap();
    assert_eq!(run_state(&dir), RunState::Running);
    drop(held);
    // a child of another test may hold the open file for a moment
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(run_state(&dir), RunState::Lost);
    assert!(!is_going(&store, c(71)));
    assert_eq!(watch_run(&store, &[c(71).to_string()]).unwrap(), 1);
    assert!(status_text(&store, Some(c(71))).unwrap().contains("lost"));
    let mut blocked = end::tests::summary("w.yml", &[("a", Final::Blocked("no node".to_string()), Vec::new())]);
    // a summary that says less than all, or that says something else than its jobs, is a run that nobody knows of
    let red = blocked.to_string();
    (blocked["state"], blocked["exit"]) = (json!("passed"), json!(0));
    let green = blocked.to_string();
    for (text, exit) in [("", 1), ("{\"jobs\":", 1), ("{}", 1), ("{\"exit\":0,\"jobs\":[]}", 1), ("{\"jobs\":[{\"id\":\"a\",\"state\":\"passed\"}]}", 1), (green.as_str(), 1), (red.as_str(), 3)] {
        fs::write(dir.join("run.json"), text).unwrap();
        assert_eq!(watch_run(&store, &[c(71).to_string()]).unwrap(), exit, "{text:?}");
    }
}

#[test]
fn jobs_of_one_id_in_two_files_are_two_jobs_with_their_own_needs() {
    let of = |file: &str, id: &str, needs: &[&str]| Entry { file: PathBuf::from(file), ..entry(id, needs) };
    let mut entries = [of("a.yml", "build", &[]), of("a.yml", "test", &["build"]), of("b.yml", "lint", &[]), of("b.yml", "build", &["lint"]), of("b.yml", "pack", &["test"])];
    tell_apart(&mut entries);
    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a.yml/build", "test", "lint", "b.yml/build", "pack"]);
    assert_eq!(entries[1].needs, ["a.yml/build"]);
    assert_eq!(entries[4].needs, ["b.yml/test"], "a job of another file is not the one it waits for");
    assert_eq!(entries[3].cell, "build", "azci job is asked for the job of the file");
    let folders: BTreeSet<PathBuf> = entries.iter().map(|e| art_of(Path::new("run"), &e.id)).collect();
    assert_eq!(folders.len(), entries.len());
    let (done, _) = go(&entries, 2, &[]);
    assert!(matches!(&done[4].end, Final::Blocked(why) if why.contains("not in this run")), "{:?}", done[4]);
    // one file: nothing changes
    let mut one = [of("a.yml", "build", &[]), of("a.yml", "test", &["build"])];
    tell_apart(&mut one);
    assert_eq!((one[0].id.as_str(), one[1].needs[0].as_str()), ("build", "build"));
    // two files of one name in two folders
    let mut two = [of("x/ci.yml", "build", &[]), of("y/ci.yml", "build", &[])];
    tell_apart(&mut two);
    assert_eq!((two[0].id.as_str(), two[1].id.as_str()), ("x/ci.yml/build", "y/ci.yml/build"));
}

#[test]
fn a_job_that_asks_the_repository_stays_on_the_machine_that_has_it() {
    let flow = "jobs:
  plain:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: ls
  named:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          repository: me/other
          path: other
      - run: ls
  at_ref:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.sha }}
      - run: ls
  history:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: git diff --quiet
";
    let workflow = workflow::read(flow, "w.yml", &Options::default()).unwrap();
    let listing = Listing::none();
    let stays = |key: &str, tools: &[&str]| {
        let job = workflow.jobs.iter().find(|j| j.key == key).unwrap();
        job_run::stays_with_the_repository(&workflow, job, None, &tools.iter().map(ToString::to_string).collect(), listing.scripts())
    };
    assert_eq!(stays("plain", &["jq"]), None);
    assert!(stays("history", &["git"]).is_some_and(|why| why.contains("run git")));
    assert!(stays("named", &[]).is_some() && stays("at_ref", &[]).is_some());
}

#[test]
fn a_job_with_an_action_or_with_words_of_the_event_is_never_unchanged() {
    let of = |steps: &str| {
        let text = format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n{steps}");
        let flow = workflow::read(&text, "t.yml", &workflow::Options::default()).unwrap();
        let listing = Listing::new(Path::new("/there-is-no-such-checkout"));
        let report = check(&flow, &sample(), None);
        let verdicts = verdict::judge(&flow, &report, &apt::Table::builtin(), &sample(), None);
        let entry = entries_of(Path::new("t.yml"), &flow, &report, &verdicts, &sample(), &listing).remove(0);
        (entry.cacheable, entry.reads)
    };
    assert_eq!(of("      - run: echo\n"), (true, ci_cache::Reads::NoFile));
    assert_eq!(of("      - uses: acme/lint@v4\n"), (false, ci_cache::Reads::Whole));
    assert_eq!(of("      - uses: acme/lint@0123456789012345678901234567890123456789\n"), (false, ci_cache::Reads::Whole));
    for script in ["echo \"${{ github.event.head_commit.message }}\"", "cat \"$GITHUB_EVENT_PATH\"", "echo '${{ toJSON(github) }}'"] {
        assert!(!of(&format!("      - run: {}\n", serde_json::to_string(script).unwrap())).0, "{script}");
    }
    for script in ["echo ${{ github.event_name }}", "echo ${{ github.event.inputs.x }}"] {
        assert!(of(&format!("      - run: {script}\n")).0, "{script}");
    }
}

#[cfg(unix)]
#[test]
fn a_run_that_a_job_starts_is_told_only_when_it_has_begun() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ci-start-run-{}", std::process::id())));
    fs::create_dir_all(&*dir).unwrap();
    let store = Store::open_at(dir.join("store")).unwrap();
    let exe = dir.join("azci");
    let start = |text: &str, family: Option<&str>| {
        crate::scratch::write_exe(&exe, &format!("#!/bin/sh\n{text}\n")).unwrap();
        start_with(&exe, &store, &dir, ".github/workflows/second.yml", "refs/heads/main", &[("mode".to_string(), "fast and = good".to_string())], &KeptFor::Side("refs/heads/feature".to_string()), 2, family)
    };
    let why = start("echo first; echo 'there is no plan' >&2; exit 3", None).unwrap_err();
    assert!(why.contains("did not start: there is no plan"), "{why}");
    assert!(fs::read_dir(store.root.join("ci")).unwrap().flatten().all(|entry| !entry.path().join("about.json").exists()), "a run that did not begin is in no list");
    let run = start("echo \"$@ $AZCI_CI_DEPTH $AZCI_CI_FAMILY\" > \"$AZCI_HOME/ci/$4/said\"; echo '{}' > \"$AZCI_HOME/ci/$4/about.json\"", None).unwrap();
    let folder = store.root.join("ci").join(&run);
    assert_eq!(fs::read_to_string(folder.join("said")).unwrap().trim(), format!("run .github/workflows/second.yml --run {run} --ref refs/heads/main 2 {run}"));
    assert_eq!(given_inputs(&folder).unwrap(), Some(vec!["mode=fast and = good".to_string()]), "the inputs are on no command line");
    // whatever branch it is for: with inputs of a side branch it gets no secret, and what it keeps is kept for that one
    let side = KeptFor::Side("refs/heads/feature".to_string());
    assert_eq!(held_down(Stands::Main, KeptFor::Main, starter(&folder).unwrap()), (Stands::StartedBelow, side.clone()));
    assert!(!Stands::StartedBelow.gives_secrets() && !side.is_main());
    assert_eq!(held_down(Stands::Main, KeptFor::Main, starter(&store.root).unwrap()), (Stands::Main, KeptFor::Main), "a person started it");
    assert_eq!(held_down(Stands::Main, KeptFor::Main, Some(KeptFor::Main)), (Stands::Main, KeptFor::Main));
    fs::write(folder.join(STARTER_FILE), "{").unwrap();
    assert!(starter(&folder).is_err(), "a mark that cannot be read is not the word of a person");
    // the jobs of one family start so many runs and no more, in whatever run of it they are
    let begin = "echo '{}' > \"$AZCI_HOME/ci/$4/about.json\"";
    for _ in 0..MOST_STARTS {
        start(begin, Some(&run)).unwrap();
    }
    assert!(start(begin, Some(&run)).unwrap_err().contains("at most"));
    // a person at this computer: the same words as in a terminal, and nothing of a call
    crate::scratch::write_exe(&exe, &format!("#!/bin/sh\necho \"$@ $PWD\" > '{0}/said'; echo '{{}}' > \"$AZCI_HOME/ci/$4/about.json\"\n", dir.display())).unwrap();
    let run = start_file(&exe, &store, &dir, ".github/workflows/second.yml").unwrap();
    let said = fs::read_to_string(dir.join("said")).unwrap();
    assert!(said.starts_with(&format!("run .github/workflows/second.yml --run {run} /")), "{said}");
    assert_eq!(given_inputs(&store.root.join("ci").join(&run)).unwrap(), None, "it is no dispatch");
}

#[test]
fn inputs_make_a_run_of_a_file_a_dispatch_with_a_print_of_its_own() {
    let words = |list: &[&str]| parse(&list.iter().map(|word| (*word).to_string()).collect::<Vec<_>>());
    assert_eq!(words(&["a.yml", "--input", "mode=fast"]).unwrap().inputs, ["mode=fast"]);
    assert!(words(&["ci:push", "--input", "mode=fast"]).unwrap_err().contains("goes with the workflow file"));
    let event = |inputs: &[&str]| Event::from_args(Some("workflow_dispatch"), &inputs.iter().map(|text| (*text).to_string()).collect::<Vec<_>>()).unwrap();
    let print = |inputs: &[&str]| about_event(event(inputs).as_ref(), None);
    assert_ne!(print(&["mode=fast"]), print(&["mode=slow"]));
    assert_ne!(print(&["mode=fast"]), print(&[]));
    assert_eq!(given_inputs(Path::new("")).unwrap(), None);
    let mut asked = report(&[("Ask", StepEnd::Passed, "exit 0")]);
    asked["asked"] = json!(true);
    assert!(outcome_of(Some(0), &asked.to_string(), "").basis.asked, "such a job is not given for a later one");
    let pull = RunRef::parse("refs/pull/7/merge").unwrap();
    assert!(is_pull(None, Some(&pull)) && is_pull(Some("pull_request_target"), None) && !is_pull(Some("push"), Some(&RunRef::parse("refs/heads/main").unwrap())));
}

#[test]
fn a_job_that_deploys_its_own_pages_runs_when_the_run_has_a_place_for_them() {
    let root = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-fate-pages-{}", std::process::id())));
    let write = |path: &str, text: &str| {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    };
    // the steps of the local action count among those of the job when it is planned, and not in the file
    write(".github/actions/build/action.yml", "runs:\n  using: composite\n  steps:\n    - { run: echo a, shell: bash }\n    - { run: echo b, shell: bash }\n    - { run: echo c, shell: bash }\n");
    write(".github/workflows/site.yml", "on: push\njobs:\n  site:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/checkout@v4\n      - uses: ./.github/actions/build\n      - uses: actions/upload-pages-artifact@v3\n      - uses: actions/deploy-pages@v4\n");
    let options = workflow::Options { root: Some(root.to_path_buf()), ..workflow::Options::default() };
    let flow = workflow::read_file(&root.join(".github/workflows/site.yml"), &options).unwrap();
    let fate = |pages: bool| fate_of(&flow, &flow.jobs[0], None, &Listing::new(&root).with_pages(pages));
    // without a place the job runs too: its pages stay here, and its verdict says so
    assert_eq!((fate(true), fate(false)), (Fate::Run, Fate::Run));
}

#[test]
fn a_run_says_that_an_engine_is_not_here_yet_and_never_that_it_gives_no_network() {
    assert_eq!(no_door_line(&Has::Here), None);
    let coming = no_door_line(&Has::WithTheRun).unwrap();
    assert!(coming.contains("not on this machine yet") && !coming.contains("no network"), "{coming}");
    assert!(no_door_line(&Has::No).unwrap().contains("gives a job in WASM no network"));
    assert!(no_door_line(&Has::NotKnown("it did not start".to_string())).unwrap().contains("it did not start"));
}
