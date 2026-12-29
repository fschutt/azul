use super::*;
use crate::scratch::Scratch;
use std::{cell::RefCell, collections::VecDeque};

fn scratch(name: &str) -> Scratch {
    let nanos = crate::clock::now_ns();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-forge-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn node() -> ForgeNode {
    ForgeNode {
        name: "gh".to_string(),
        repo: "fschutt/azul".to_string(),
        workflow: "remote.yml".to_string(),
        branch: "master".to_string(),
        calls_per_hour: 1000,
        parallel: 4,
    }
}

fn fixed_clock() -> u64 {
    1_000_000
}

fn reply(status: u16, etag: Option<&str>, body: &str) -> Result<Reply, String> {
    Ok(Reply { status, etag: etag.map(str::to_string), reset: None, remaining: None, body: body.to_string() })
}

/// A `gh` that answers what it was told, in order; the last answer of an endpoint stays. It writes down what it was asked.
#[derive(Default)]
struct FakeGh {
    answers: RefCell<Vec<(String, VecDeque<Result<Reply, String>>)>>,
    asked: RefCell<Vec<(String, Option<String>)>>,
    dispatched: RefCell<Vec<(String, String, String, Vec<(String, String)>)>>,
    deleted: RefCell<Vec<String>>,
    downloaded: RefCell<Vec<(String, u64)>>,
    logs: String,
    /// The reason that a dispatch fails with, when it fails.
    dispatch_fails: RefCell<Option<String>>,
}

impl FakeGh {
    fn says(self, part: &str, answers: Vec<Result<Reply, String>>) -> FakeGh {
        self.answers.borrow_mut().push((part.to_string(), answers.into()));
        self
    }
}

impl Gh for FakeGh {
    fn get(&self, endpoint: &str, etag: Option<&str>) -> Result<Reply, String> {
        self.asked.borrow_mut().push((endpoint.to_string(), etag.map(str::to_string)));
        let mut answers = self.answers.borrow_mut();
        // the answers of the longest part of the endpoint that fits
        let found = answers.iter_mut().filter(|(part, _)| endpoint.contains(part.as_str())).max_by_key(|(part, _)| part.len());
        let Some((_, queue)) = found else {
            return Err(format!("nothing is scripted for {endpoint}"));
        };
        if queue.len() > 1 {
            queue.pop_front().unwrap()
        } else {
            queue.front().cloned().unwrap_or_else(|| Err("no answer".to_string()))
        }
    }

    fn dispatch(&self, repo: &str, workflow: &str, branch: &str, inputs: &[(String, String)]) -> Result<(), String> {
        self.dispatched.borrow_mut().push((repo.to_string(), workflow.to_string(), branch.to_string(), inputs.to_vec()));
        match self.dispatch_fails.borrow().clone() {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    fn download(&self, repo: &str, run: u64, _dir: &Path) -> Result<(), String> {
        self.downloaded.borrow_mut().push((repo.to_string(), run));
        Ok(())
    }

    fn delete(&self, endpoint: &str) -> Result<(), String> {
        self.deleted.borrow_mut().push(endpoint.to_string());
        Ok(())
    }

    fn logs(&self, endpoint: &str) -> Result<String, String> {
        self.asked.borrow_mut().push((endpoint.to_string(), None));
        Ok(self.logs.clone())
    }
}

fn github<'a>(dir: &Path, node: &'a ForgeNode, gh: &'a FakeGh) -> Github<'a> {
    let store = Store { root: dir.to_path_buf() };
    Github {
        gh,
        node,
        budget: Budget::of(&store, node),
        running: Running::of(&store, node),
        cache: dir.join("cache"),
        poll: Duration::ZERO,
        pause: Duration::ZERO,
        clock: fixed_clock,
    }
}

fn tag() -> String {
    format!("r{}{}", fixed_clock(), std::process::id())
}

fn request() -> Request {
    Request {
        reference: "ci-wip/azci-forge-x".to_string(),
        runner: "ubuntu-22.04".to_string(),
        command: "echo hello".to_string(),
        artifacts: "out/*".to_string(),
        ..Request::default()
    }
}

const QUEUED: &str = r#"{"total_count":0,"jobs":[]}"#;
const RUNNING: &str = r#"{"jobs":[{"id":99,"status":"in_progress","conclusion":null,"steps":[{"name":"Run the command","status":"in_progress","conclusion":null}]}]}"#;
const UPLOADED: &str = r#"{"jobs":[{"id":99,"status":"in_progress","conclusion":null,"steps":[{"name":"Run the command","status":"completed","conclusion":"success"},{"name":"Upload the log and the files asked for","status":"completed","conclusion":"success"}]}]}"#;
const FAILED: &str = r#"{"jobs":[{"id":99,"status":"in_progress","conclusion":null,"steps":[{"name":"Run the command","status":"completed","conclusion":"failure"},{"name":"Upload the log and the files asked for","status":"completed","conclusion":"success"}]}]}"#;
const CANCELLED: &str = r#"{"jobs":[{"id":99,"status":"completed","conclusion":"cancelled","steps":[]}]}"#;

#[test]
fn a_target_is_github_owner_name() {
    assert_eq!(parse_repo("github:fschutt/azul"), Ok("fschutt/azul".to_string()));
    for bad in ["fschutt/azul", "github:", "github:fschutt", "github:a/b/c", "github:-a/b", "github:a/.b", "github:a b/c", "gitlab:a/b"] {
        assert!(parse_repo(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_forge_node_survives_its_text() {
    let node = node();
    assert_eq!(ForgeNode::parse("gh", &node.to_text()), Some(node));
    assert_eq!(ForgeNode::parse("gh", "kind=github\nrepo=a/b\n"), None);
    assert_eq!(ForgeNode::parse("gh", "kind=gitlab\nrepo=a/b\nworkflow=w\nbranch=b\ncalls_per_hour=1\nparallel=1\n"), None);
}

#[test]
fn a_forge_node_is_found_by_its_name_and_a_name_cannot_leave_the_folder() {
    let dir = scratch("load");
    let store = Store { root: dir.clone() };
    assert!(names(&store).is_empty());
    let node = node();
    fs::create_dir_all(dir.join("forges/gh")).unwrap();
    fs::write(dir.join("forges/gh/node"), node.to_text()).unwrap();
    assert_eq!(names(&store), vec!["gh".to_string()]);
    assert_eq!(ForgeNode::load(&store, "gh"), Ok(node));
    assert!(ForgeNode::load(&store, "other").unwrap_err().contains("no forge node"));
    assert!(ForgeNode::load(&store, "../gh").unwrap_err().contains("no forge node"));
}

#[test]
fn calls_are_counted_for_an_hour_and_the_limit_refuses_the_next() {
    let dir = scratch("budget");
    let store = Store { root: dir.to_path_buf() };
    let mut node = node();
    node.calls_per_hour = 3;
    let budget = Budget::of(&store, &node);
    assert_eq!(budget.used(1000), Ok(0));
    budget.room(1000).unwrap();
    budget.spend_if_room(1000, 2).unwrap();
    budget.spend_if_room(1100, 1).unwrap();
    assert_eq!(budget.used(1200), Ok(3));
    let why = budget.room(1200).unwrap_err();
    assert!(why.contains("3 calls") && why.contains("limit is 3") && why.contains("calls_per_hour"), "{why}");
    // the two calls of second 1000 leave the hour at 4600
    assert!(why.contains("in 3400 s"), "{why}");
    assert_eq!(budget.used(4601), Ok(1));
    budget.room(4601).unwrap();
}

#[test]
fn two_threads_that_spend_calls_and_add_runs_at_once_lose_none_of_them() {
    let dir = scratch("budget-threads");
    let store = Store { root: dir.to_path_buf() };
    let mut node = node();
    node.calls_per_hour = 100_000;
    node.parallel = 1000;
    std::thread::scope(|scope| {
        for turn in 0..2u64 {
            let (store, node) = (&store, &node);
            scope.spawn(move || {
                let budget = Budget::of(store, node);
                let running = Running::of(store, node);
                for call in 0..150u64 {
                    budget.spend_if_room(1000, 1).unwrap();
                    running.add(turn * 1000 + call, 1000).unwrap();
                }
            });
        }
    });
    assert_eq!(Budget::of(&store, &node).used(1001), Ok(300), "every call is counted once");
    assert_eq!(Running::of(&store, &node).count(1001), Ok(300), "every run is in the list");
    let folder = dir_of(&store, &node.name);
    let names: Vec<String> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
}

#[test]
fn two_threads_that_look_at_the_last_calls_at_once_take_each_call_once() {
    let dir = scratch("budget-last");
    let store = Store { root: dir.to_path_buf() };
    let mut node = node();
    node.calls_per_hour = 5;
    node.parallel = 3;
    let taken = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4u64)
            .map(|turn| {
                let (store, node) = (&store, &node);
                scope.spawn(move || {
                    let (budget, running) = (Budget::of(store, node), Running::of(store, node));
                    let calls = (0..10).filter(|_| budget.spend_if_room(1000, 1).is_ok()).count();
                    let places = (0..10u64).filter(|n| running.hold(turn * 100 + n, 1000).is_ok()).count();
                    (calls, places)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1))
    });
    assert_eq!(taken, (5, 3), "the hour holds five calls and the node three runs, whoever asks");
    assert_eq!(Budget::of(&store, &node).used(1001), Ok(5));
    assert_eq!(Running::of(&store, &node).count(1001), Ok(3));
}

#[test]
fn a_held_place_becomes_the_run_and_a_dispatch_that_fails_gives_it_back() {
    let dir = scratch("held-place");
    let mut node = node();
    node.parallel = 1;
    let gh = FakeGh::default();
    let github = github(&dir, &node, &gh);
    github.running.hold(9, fixed_clock()).unwrap();
    assert!(github.running.hold(10, fixed_clock()).unwrap_err().contains("`parallel` is 1"));
    github.running.settle(Some(9), 77, fixed_clock()).unwrap();
    assert_eq!(github.running.count(fixed_clock()), Ok(1));
    github.running.remove(77, fixed_clock());
    *gh.dispatch_fails.borrow_mut() = Some("GitHub answered 422".to_string());
    assert_eq!(github.dispatch(&request()).unwrap_err(), "GitHub answered 422");
    assert_eq!(github.running.count(fixed_clock()), Ok(0), "the place of the failed dispatch is free");
    assert_eq!(github.budget.used(fixed_clock()), Ok(1), "the call that GitHub answered counts");
}

#[test]
fn runs_in_flight_are_counted_and_an_old_one_is_forgotten() {
    let dir = scratch("running");
    let store = Store { root: dir.to_path_buf() };
    let mut node = node();
    node.parallel = 2;
    let running = Running::of(&store, &node);
    running.room(100).unwrap();
    running.add(11, 100).unwrap();
    running.add(12, 100).unwrap();
    let why = running.room(101).unwrap_err();
    assert!(why.contains("2 runs") && why.contains("`parallel` is 2"), "{why}");
    running.remove(11, 101);
    assert_eq!(running.count(101), Ok(1));
    running.room(101).unwrap();
    // a run nobody asked about for four hours is over or its wait is gone
    assert_eq!(running.count(100 + MOST_WAIT_S + 1), Ok(0));
}

#[test]
fn the_calls_that_are_left_are_read_from_the_header_of_an_answer_and_from_a_304_too() {
    let raw = "HTTP/2.0 200 OK\r\nX-Ratelimit-Remaining: 4812\r\nX-Ratelimit-Reset: 1700000000\r\n\r\n{}";
    assert_eq!(parse_reply(raw).unwrap().remaining, Some(4812));
    let not_modified = parse_reply("HTTP/2.0 304 Not Modified\nx-ratelimit-remaining: 17\n\n").unwrap();
    assert_eq!((not_modified.status, not_modified.remaining), (304, Some(17)));
    assert_eq!(parse_reply("HTTP/2.0 200 OK\nX-Ratelimit-Remaining: many\n\n{}").unwrap().remaining, None);
    assert_eq!(parse_reply("HTTP/2.0 200 OK\n\n{}").unwrap().remaining, None);
}

#[test]
fn an_answer_of_gh_is_read_with_its_status_etag_and_reset() {
    let raw = "HTTP/2.0 200 OK\r\nContent-Type: application/json\r\nEtag: W/\"abc\"\r\nX-Ratelimit-Reset: 1700000000\r\n\r\n{\"a\":1}";
    let reply = parse_reply(raw).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.etag.as_deref(), Some("W/\"abc\""));
    assert_eq!(reply.reset, Some(1_700_000_000));
    assert_eq!(reply.body, "{\"a\":1}");
    let not_modified = parse_reply("HTTP/2.0 304 Not Modified\nEtag: \"x\"\n\n").unwrap();
    assert_eq!((not_modified.status, not_modified.body.as_str()), (304, ""));
    assert_eq!(parse_reply("gh: not logged in"), None);
    assert_eq!(parse_reply(""), None);
}

#[test]
fn the_run_of_a_tag_is_the_one_whose_title_ends_with_it() {
    let list = r#"{"workflow_runs":[{"id":5,"display_title":"remote ubuntu-22.04 main r1"},{"id":7,"display_title":"remote ubuntu-22.04 ci-wip/x r123"}]}"#;
    assert_eq!(find_by_tag(list, "r123"), Some(7));
    // r23 is the end of the text of r123 but not a word of its own
    assert_eq!(find_by_tag(list, "r23"), None);
    assert_eq!(find_by_tag("{}", "r123"), None);
    assert_eq!(find_by_tag("not json", "r123"), None);
}

#[test]
fn the_state_of_a_run_is_the_state_of_its_command() {
    assert_eq!(command_state(QUEUED), Ok(State::Queued));
    assert_eq!(command_state(RUNNING), Ok(State::Running));
    // the command and its upload are done, the job is not (the runner saves its cache for a minute): done
    assert_eq!(command_state(UPLOADED), Ok(State::Done("success".to_string())));
    assert_eq!(command_state(FAILED), Ok(State::Done("failure".to_string())));
    assert_eq!(command_state(CANCELLED), Ok(State::Done("cancelled".to_string())));
    assert_eq!(command_state(r#"{"jobs":[{"id":1,"status":"queued","steps":[]}]}"#), Ok(State::Queued));
    assert!(command_state("not json").is_err());
    assert_eq!(State::Done("failure".to_string()).word(), "failure");
    assert_eq!(State::Running.word(), "in_progress");
}

#[test]
fn a_log_loses_its_colours_and_times_and_shows_the_command() {
    let raw = "2026-12-14T20:00:00.0000000Z Set up job\n\
               2026-12-14T20:00:01.0000000Z a line of the runner\n\
               2026-12-14T20:01:00.0000000Z === remote: begins ===\n\
               2026-12-14T20:01:01.0000000Z \u{1b}[32mhello\u{1b}[0m\n\
               2026-12-14T20:01:02.0000000Z === remote: finished with exit 0 ===\n\
               2026-12-14T20:01:03.0000000Z Post job cleanup.\n";
    assert_eq!(clean_log(raw, 100), "=== remote: begins ===\nhello\n=== remote: finished with exit 0 ===");
    assert_eq!(clean_log(raw, 2), "hello\n=== remote: finished with exit 0 ===");
    // a command that has not begun: the log of the runner so far
    let early = "2026-12-14T20:00:00.0000000Z Set up job\n2026-12-14T20:00:01.0000000Z Run actions/checkout\n2026-12-14T20:00:09.0000000Z Post job cleanup.\n2026-12-14T20:00:10.0000000Z later\n";
    assert_eq!(clean_log(early, 100), "Set up job\nRun actions/checkout");
}

#[test]
fn a_request_that_github_would_take_and_fail_on_is_refused_here() {
    check_request(&request()).unwrap();
    let mut bad = request();
    bad.command = String::new();
    assert!(check_request(&bad).unwrap_err().contains("empty"));
    let mut bad = request();
    bad.reference = "a\nb".to_string();
    assert!(check_request(&bad).unwrap_err().contains("the ref"));
    let mut bad = request();
    bad.runner = String::new();
    assert!(check_request(&bad).unwrap_err().contains("the runner"));
    let mut bad = request();
    bad.command = "x".repeat(MOST_COMMAND_BYTES + 1);
    assert!(check_request(&bad).unwrap_err().contains("put the work in a script"));
}

#[test]
fn a_read_that_nothing_changed_costs_no_call() {
    let dir = scratch("conditional");
    let node = node();
    let gh = FakeGh::default().says("runs/7/jobs", vec![reply(200, Some("\"e1\""), RUNNING), reply(304, None, "")]);
    let github = github(&dir, &node, &gh);
    let handle = Handle { id: 7, url: String::new() };
    assert_eq!(github.state(&handle), Ok(State::Running));
    assert_eq!(github.state(&handle), Ok(State::Running));
    let asked = gh.asked.borrow();
    assert_eq!(asked[0].1, None);
    assert_eq!(asked[1].1.as_deref(), Some("\"e1\""), "the second read says what it has");
    assert_eq!(github.budget.used(fixed_clock()), Ok(1), "only the first answer counts");
}

#[test]
fn a_dispatch_sends_its_inputs_and_finds_the_run_by_its_tag() {
    let dir = scratch("dispatch");
    let node = node();
    let before = r#"{"workflow_runs":[{"id":5,"display_title":"remote ubuntu-22.04 main r1"}]}"#;
    let after = format!(r#"{{"workflow_runs":[{{"id":7,"display_title":"remote ubuntu-22.04 ci-wip/azci-forge-x {}"}}]}}"#, tag());
    let gh = FakeGh::default().says("workflows/remote.yml/runs", vec![reply(200, None, before), reply(200, None, &after)]);
    let github = github(&dir, &node, &gh);
    let handle = github.dispatch(&request()).unwrap();
    assert_eq!(handle, Handle { id: 7, url: "https://github.com/fschutt/azul/actions/runs/7".to_string() });
    let sent = gh.dispatched.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0.as_str(), sent[0].1.as_str(), sent[0].2.as_str()), ("fschutt/azul", "remote.yml", "master"));
    let inputs = &sent[0].3;
    let input = |name: &str| inputs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    assert_eq!(input("ref"), Some("ci-wip/azci-forge-x"));
    assert_eq!(input("os"), Some("ubuntu-22.04"));
    assert_eq!(input("command"), Some("echo hello"));
    assert_eq!(input("artifacts"), Some("out/*"));
    assert_eq!(input("codegen"), Some("false"));
    assert_eq!(input("tag"), Some(tag().as_str()));
    assert_eq!(input("lineage"), None, "an input that is not asked for is not sent");
    assert_eq!(github.budget.used(fixed_clock()), Ok(3), "the dispatch and two looks at the list");
    assert_eq!(github.running.count(fixed_clock()), Ok(1));
}

#[test]
fn a_dispatch_over_the_hourly_limit_makes_no_call() {
    let dir = scratch("over-the-limit");
    let mut node = node();
    node.calls_per_hour = 2;
    let gh = FakeGh::default();
    let github = github(&dir, &node, &gh);
    github.budget.spend_if_room(fixed_clock() - 10, 2).unwrap();
    let why = github.dispatch(&request()).unwrap_err();
    assert!(why.contains("calls_per_hour"), "{why}");
    assert!(gh.dispatched.borrow().is_empty());
    assert!(gh.asked.borrow().is_empty());
}

#[test]
fn a_dispatch_with_all_its_runs_in_flight_makes_no_call() {
    let dir = scratch("parallel");
    let mut node = node();
    node.parallel = 1;
    let gh = FakeGh::default();
    let github = github(&dir, &node, &gh);
    github.running.add(3, fixed_clock()).unwrap();
    let why = github.dispatch(&request()).unwrap_err();
    assert!(why.contains("in flight"), "{why}");
    assert!(gh.dispatched.borrow().is_empty());
}

#[test]
fn a_run_that_does_not_appear_says_its_tag() {
    let dir = scratch("no-run");
    let node = node();
    let gh = FakeGh::default().says("workflows/remote.yml/runs", vec![reply(200, None, r#"{"workflow_runs":[]}"#)]);
    let github = github(&dir, &node, &gh);
    let why = github.dispatch(&request()).unwrap_err();
    assert!(why.contains(&tag()) && why.contains("did not appear"), "{why}");
    assert_eq!(github.running.count(fixed_clock()), Ok(0), "the place that was held for the run is free again");
}

#[test]
fn a_run_that_could_not_be_looked_for_says_its_tag_and_gives_its_place_back() {
    let dir = scratch("no-look");
    let node = node();
    let gh = FakeGh::default().says("workflows/remote.yml/runs", vec![Err("gh timed out".to_string())]);
    let github = github(&dir, &node, &gh);
    let why = github.dispatch(&request()).unwrap_err();
    assert!(why.contains(&tag()) && why.contains("could not be looked for") && why.contains("gh timed out"), "{why}");
    assert_eq!(github.running.count(fixed_clock()), Ok(0));
    // the next dispatch finds the place free
    let again = github.dispatch(&request()).unwrap_err();
    assert!(again.contains("could not be looked for"), "{again}");
}

#[test]
fn a_wait_ends_when_the_command_and_its_upload_are_done() {
    let dir = scratch("wait");
    let node = node();
    let gh = FakeGh::default().says("runs/7/jobs", vec![reply(200, None, QUEUED), reply(200, None, RUNNING), reply(200, None, UPLOADED)]);
    let github = github(&dir, &node, &gh);
    github.running.add(7, fixed_clock()).unwrap();
    let outcome = github.wait(&Handle { id: 7, url: String::new() }).unwrap();
    assert!(outcome.passed);
    assert_eq!(outcome.conclusion, "success");
    assert_eq!(gh.asked.borrow().len(), 3);
    assert_eq!(github.running.count(fixed_clock()), Ok(0), "a run that ended is not in flight");
}

#[test]
fn a_command_that_failed_is_a_wait_that_did_not_pass() {
    let dir = scratch("wait-failed");
    let node = node();
    let gh = FakeGh::default().says("runs/7/jobs", vec![reply(200, None, FAILED)]);
    let outcome = github(&dir, &node, &gh).wait(&Handle { id: 7, url: String::new() }).unwrap();
    assert!(!outcome.passed);
    assert_eq!(outcome.conclusion, "failure");
}

#[test]
fn a_wait_gives_up_when_github_does_not_answer() {
    let dir = scratch("wait-down");
    let node = node();
    let gh = FakeGh::default();
    let why = github(&dir, &node, &gh).wait(&Handle { id: 7, url: String::new() }).unwrap_err();
    assert!(why.contains("does not answer"), "{why}");
    assert_eq!(gh.asked.borrow().len(), MOST_FAILED_POLLS as usize);
}

#[test]
fn a_wait_stops_when_the_limit_of_calls_is_reached() {
    let dir = scratch("wait-budget");
    let mut node = node();
    node.calls_per_hour = 2;
    let gh = FakeGh::default().says("runs/7/jobs", vec![reply(200, None, RUNNING)]);
    let why = github(&dir, &node, &gh).wait(&Handle { id: 7, url: String::new() }).unwrap_err();
    assert!(why.contains("calls_per_hour"), "{why}");
    assert_eq!(gh.asked.borrow().len(), 2, "no call over the limit");
}

#[test]
fn an_answer_that_is_not_200_is_an_error_that_says_what_to_do() {
    let dir = scratch("errors");
    let node = node();
    let limited = Reply { status: 403, etag: None, reset: Some(fixed_clock() + 90), remaining: Some(0), body: String::new() };
    let gh = FakeGh::default().says("runs/1/jobs", vec![Ok(limited)]).says("runs/2/jobs", vec![reply(404, None, "")]);
    let github = github(&dir, &node, &gh);
    let why = github.state(&Handle { id: 1, url: String::new() }).unwrap_err();
    assert!(why.contains("403") && why.contains("renewed in 90 s") && why.contains("rate_limit"), "{why}");
    let why = github.state(&Handle { id: 2, url: String::new() }).unwrap_err();
    assert!(why.contains("404") && why.contains("cannot see it"), "{why}");
    assert_eq!(github.budget.used(fixed_clock()), Ok(2), "an answer that is an error counts too");
}

#[test]
fn a_log_costs_the_list_of_the_jobs_and_two_calls() {
    let dir = scratch("log");
    let node = node();
    let mut gh = FakeGh::default().says("runs/7/jobs", vec![reply(200, Some("\"e\""), UPLOADED)]);
    gh.logs = "2026-12-14T20:01:00.0000000Z === remote: begins ===\n2026-12-14T20:01:01.0000000Z hello\n".to_string();
    let github = github(&dir, &node, &gh);
    let text = github.log(&Handle { id: 7, url: String::new() }, 10).unwrap();
    assert_eq!(text, "=== remote: begins ===\nhello");
    assert!(gh.asked.borrow().iter().any(|(endpoint, _)| endpoint == "repos/fschutt/azul/actions/jobs/99/logs"));
    assert_eq!(github.budget.used(fixed_clock()), Ok(3));
}

#[test]
fn a_download_counts_its_calls_and_goes_to_the_folder() {
    let dir = scratch("download");
    let node = node();
    let gh = FakeGh::default();
    let github = github(&dir, &node, &gh);
    let to = dir.join("files");
    github.fetch(&Handle { id: 7, url: String::new() }, &to).unwrap();
    assert!(to.is_dir());
    assert_eq!(gh.downloaded.borrow().as_slice(), &[("fschutt/azul".to_string(), 7)]);
    assert_eq!(github.budget.used(fixed_clock()), Ok(3));
}

#[test]
fn only_a_branch_or_a_run_can_be_deleted_and_a_branch_name_cannot_leave_its_path() {
    let dir = scratch("delete");
    let node = node();
    let gh = FakeGh::default();
    let github = github(&dir, &node, &gh);
    github.running.add(7, fixed_clock()).unwrap();
    github.delete(&Target::Ref("ci-wip/azci-forge-x-1".to_string())).unwrap();
    github.delete(&Target::Run(7)).unwrap();
    assert_eq!(
        gh.deleted.borrow().as_slice(),
        &["repos/fschutt/azul/git/refs/heads/ci-wip/azci-forge-x-1".to_string(), "repos/fschutt/azul/actions/runs/7".to_string()]
    );
    assert_eq!(github.running.count(fixed_clock()), Ok(0));
    for bad in ["", "../x", "a//b", "-x", "a b", "x?y=1", "/x", "x/"] {
        assert!(github.delete(&Target::Ref(bad.to_string())).is_err(), "{bad:?}");
    }
    assert_eq!(gh.deleted.borrow().len(), 2);
}

#[test]
fn the_branches_of_a_prefix_are_listed_by_name() {
    let dir = scratch("refs");
    let node = node();
    let list = r#"[{"ref":"refs/heads/ci-wip/azci-forge-a-100"},{"ref":"refs/heads/ci-wip/azci-forge-b-200"}]"#;
    let gh = FakeGh::default().says("matching-refs/heads/ci-wip/azci-forge-", vec![reply(200, None, list)]);
    let github = github(&dir, &node, &gh);
    assert_eq!(github.refs("ci-wip/azci-forge-"), Ok(vec!["ci-wip/azci-forge-a-100".to_string(), "ci-wip/azci-forge-b-200".to_string()]));
    assert!(github.refs("../").is_err());
}

#[test]
fn the_repository_of_a_node_is_public_when_github_gives_private_false() {
    let node = node();
    for (answer, public) in [(r#"{"private":false}"#, true), (r#"{"private":true,"permissions":{"push":true}}"#, false)] {
        let dir = scratch("visibility");
        let gh = FakeGh::default().says("repos/fschutt/azul", vec![reply(200, None, answer)]);
        assert_eq!(github(&dir, &node, &gh).is_public(), Ok(public), "{answer}");
    }
    // an answer that leaves the field out and an answer that fails are errors, so the files stay here
    let dir = scratch("visibility-field");
    let gh = FakeGh::default().says("repos/fschutt/azul", vec![reply(200, None, r#"{"permissions":{"push":true}}"#)]);
    assert!(github(&dir, &node, &gh).is_public().unwrap_err().contains("`private`"));
    let dir = scratch("visibility-404");
    let gh = FakeGh::default().says("repos/fschutt/azul", vec![reply(404, None, "{}")]);
    assert!(github(&dir, &node, &gh).is_public().unwrap_err().contains("404"));
}

#[test]
fn the_check_of_a_node_needs_write_access_and_the_workflow() {
    let dir = scratch("check");
    let node = node();
    let gh = FakeGh::default()
        .says("repos/fschutt/azul", vec![reply(200, None, r#"{"permissions":{"push":true}}"#)])
        .says("workflows/remote.yml", vec![reply(200, None, "{}")]);
    let said = github(&dir, &node, &gh).check().unwrap();
    assert!(said.contains("write access yes") && said.contains("remote.yml"), "{said}");

    let dir = scratch("check-read-only");
    let gh = FakeGh::default().says("repos/fschutt/azul", vec![reply(200, None, r#"{"permissions":{"push":false}}"#)]);
    assert!(github(&dir, &node, &gh).check().unwrap_err().contains("cannot push"));

    let dir = scratch("check-no-workflow");
    let gh = FakeGh::default()
        .says("repos/fschutt/azul", vec![reply(200, None, r#"{"permissions":{"push":true}}"#)])
        .says("workflows/remote.yml", vec![reply(404, None, "")]);
    assert!(github(&dir, &node, &gh).check().unwrap_err().contains("is not in fschutt/azul"));
}

#[test]
fn the_limits_are_the_ones_of_the_node() {
    let dir = scratch("limits");
    let node = node();
    let gh = FakeGh::default();
    assert_eq!(github(&dir, &node, &gh).limits(), Limits { calls_per_hour: 1000, parallel: 4 });
}

#[test]
fn a_poll_is_never_faster_than_a_minute() {
    let dir = scratch("poll");
    let node = node();
    let gh = FakeGh::default();
    assert_eq!(github(&dir, &node, &gh).polling_every(5).poll, Duration::from_secs(LEAST_POLL_S));
    assert_eq!(github(&dir, &node, &gh).polling_every(300).poll, Duration::from_secs(300));
}

#[test]
fn a_list_of_runs_that_cannot_be_read_lets_no_run_start() {
    let dir = scratch("running-unread");
    let store = Store { root: dir.to_path_buf() };
    let running = Running::of(&store, &node());
    running.hold(1, 100).unwrap();
    let list = running.file.clone();
    fs::write(&list, [0xff, 0xfe]).unwrap();
    assert!(running.count(100).is_err() && running.room(100).is_err());
    assert!(running.hold(2, 100).is_err());
    running.remove(1, 100);
    assert_eq!(fs::read(&list).unwrap(), [0xff, 0xfe], "the list is not written over");
}
