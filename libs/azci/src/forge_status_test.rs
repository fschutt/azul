use std::{cell::RefCell, collections::BTreeMap};

use azlin_secrets::Zeroizing;

use super::*;
use crate::{forge_bed::Bed, forge_source::{Place, Rest}, scratch::Scratch};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

fn job(file: &str, id: &str, state: &str, reason: &str) -> Value {
    json!({"file": format!("/tmp/tree/.github/workflows/{file}"), "id": id, "state": state, "reason": reason})
}

fn run(exit: u8, jobs: &[Value]) -> Value {
    json!({"v": 1, "exit": exit, "jobs": jobs})
}

/// The runs of this machine and the clock, as a test sets them.
struct World {
    bed: Bed,
    place: Place,
    seen: RefCell<BTreeMap<Code, Seen>>,
    now: RefCell<u64>,
    machine: &'static str,
}

impl World {
    fn new(bed: &Bed, machine: &'static str) -> World {
        let place = Place::of(&format!("http://{}/me/thing", bed.address), &format!("[forge.\"{}\"]\nkind = \"forgejo\"\n", bed.address)).unwrap();
        World { bed: bed.clone(), place, seen: RefCell::new(BTreeMap::new()), now: RefCell::new(1_000), machine }
    }

    fn set(&self, run: Code, seen: Seen) {
        self.seen.borrow_mut().insert(run, seen);
    }

    fn settle(&self, book: &mut Book) -> Vec<String> {
        *self.now.borrow_mut() += 10;
        let host = Host { place: self.place.clone(), door: Box::new(Rest::new(&self.place, Some(Zeroizing::new("t".to_string()))).unwrap()) };
        let around = Around {
            seen: &|run| self.seen.borrow().get(&run).cloned().unwrap_or(Seen::Gone),
            ours: &|run| self.seen.borrow().contains_key(&run),
            link: &|_| None,
            machine: self.machine.to_string(),
            now: *self.now.borrow(),
        };
        book.settle(&host, &around)
    }
}

fn open(sha: &str, story: Story, files: &[&str]) -> Open {
    let files: Vec<(String, String)> = files.iter().map(|file| (file.to_string(), file.trim_end_matches(".yml").to_string())).collect();
    Open::new(sha, "refs/heads/main", story, &files, "push", false, 1_000)
}

#[test]
fn only_jobs_that_passed_make_a_success() {
    let of = |document: &Value| verdict(document, "ci.yml");
    let passed = job("ci.yml", "a", "passed", "");
    assert_eq!(of(&run(0, &[passed.clone(), job("ci.yml", "b", "unchanged", "")])), (Mark::Success, "2 passed (1 unchanged since an earlier run)".to_string()));
    assert_eq!(of(&run(0, &[passed.clone(), job("ci.yml", "r", "skipped", "step 2 publishes, and a run here never publishes")])), (Mark::Success, "1 passed, 1 left out".to_string()));
    // the other workflow is red, this one is not
    assert_eq!(of(&run(1, &[passed.clone(), job("other.yml", "b", "failed", "exit 1")])).0, Mark::Success);
    assert_eq!(of(&run(1, &[passed.clone(), job("ci.yml", "b", "failed", "exit 1")])), (Mark::Failure, "1 of 2 jobs failed: b: exit 1".to_string()));
    for (document, says) in [
        // no job of the file: nothing ran, whatever the exit code says
        (run(0, &[]), "no job of this workflow"),
        (run(0, &[job("other.yml", "a", "passed", "")]), "no job of this workflow"),
        (run(0, &[job("xci.yml", "a", "passed", "")]), "no job of this workflow"),
        // done in part
        (run(3, &[passed.clone(), job("ci.yml", "b", "blocked", "needs docker")]), "not run completely: b: needs docker"),
        (run(0, &[passed.clone(), job("ci.yml", "b", "a-new-word", "")]), "not run completely: b"),
        (run(0, &[passed.clone(), json!({"file": "ci.yml", "id": "b"})]), "not run completely: b"),
        // every job stayed out, and not for the event
        (run(0, &[job("ci.yml", "r", "skipped", "step 2 publishes, and a run here never publishes")]), "no job ran"),
        // the jobs passed and the run did not
        (json!({"exit": 1, "jobs": [passed.clone()], "missing": ["the logs did not arrive"]}), "the logs did not arrive"),
        (json!({"exit": 0}), "cannot be read"),
        (Value::Null, "cannot be read"),
    ] {
        let (mark, text) = of(&document);
        assert_eq!(mark, Mark::Error, "{document}: {text}");
        assert!(text.contains(says), "{text}");
    }
    let not_for_it = run(0, &[job("ci.yml", "a", "skipped", "its `if:` is false for this event"), job("ci.yml", "b", "skipped", "it needs a, which was left out")]);
    assert_eq!(of(&not_for_it), (Mark::Success, "no job is for this event".to_string()));
}

#[test]
fn a_run_is_told_as_pending_and_then_with_its_verdict_for_each_workflow() {
    let bed = Bed::start();
    let world = World::new(&bed, "one");
    let mut book = Book::default();
    world.set(c(1), Seen::Going);
    book.note(open(SHA, Story::Run(c(1)), &["ci.yml", "docs.yml"]));
    assert!(world.settle(&mut book).is_empty());
    assert_eq!(bed.last(SHA), [("azci / ci (push)".to_string(), "pending".to_string()), ("azci / docs (push)".to_string(), "pending".to_string())]);
    // while it goes on nothing more is asked of the server
    let asked = bed.with(|inside| inside.asked.len());
    world.settle(&mut book);
    assert_eq!(bed.with(|inside| inside.asked.len()), asked);
    world.set(c(1), Seen::Done(run(1, &[job("ci.yml", "a", "failed", "exit 2"), job("docs.yml", "b", "passed", "")])));
    let said = world.settle(&mut book);
    assert_eq!(bed.last(SHA), [("azci / ci (push)".to_string(), "failure".to_string()), ("azci / docs (push)".to_string(), "success".to_string())]);
    assert!(said[0].contains("Forgejo is told of") && book.is_empty(), "{said:?}");
    let text = bed.with(|inside| inside.statuses.iter().find(|(_, _, state, ..)| state == "failure").unwrap().3.clone());
    assert_eq!(text, format!("run {}: 1 of 1 jobs failed: a: exit 2", c(1)));
}

#[test]
fn a_run_that_nobody_can_answer_for_is_an_error_and_never_stays_pending() {
    for (seen, says) in [(Seen::Lost, "lost"), (Seen::Cancelled, "cancelled"), (Seen::Gone, "gone"), (Seen::Done(Value::Null), "cannot be read")] {
        let bed = Bed::start();
        let world = World::new(&bed, "one");
        let mut book = Book::default();
        world.set(c(1), Seen::Going);
        book.note(open(SHA, Story::Run(c(1)), &["ci.yml"]));
        world.settle(&mut book);
        // the machine went down here: the book comes back from its file
        let mut after = Book::default();
        for line in book.to_lines().lines() {
            after.read_line(line.strip_prefix("open\t").unwrap());
        }
        assert_eq!(after.open, book.open);
        world.set(c(1), seen);
        world.settle(&mut after);
        assert_eq!(bed.all(SHA), ["pending", "error"], "{says}");
        assert!(bed.with(|inside| inside.statuses[1].3.contains(says)), "{says}");
        assert!(after.is_empty());
    }
}

#[test]
fn the_verdict_is_sent_until_the_server_takes_it() {
    let bed = Bed::start();
    let world = World::new(&bed, "one");
    let mut book = Book::default();
    world.set(c(1), Seen::Done(run(0, &[job("ci.yml", "a", "passed", "")])));
    book.note(open(SHA, Story::Run(c(1)), &["ci.yml"]));
    // the list of what stands there cannot be had, then the status is not taken, then the server asks for a pause
    bed.with(|inside| inside.next = vec![(500, vec![], String::new()), (200, vec![], "[]".to_string()), (500, vec![], String::new())]);
    let first = world.settle(&mut book);
    assert!(first[0].contains("is not told yet"), "{first:?}");
    assert!(world.settle(&mut book).is_empty(), "the same failure is said once");
    assert!(!book.is_empty());
    bed.with(|inside| inside.next = vec![(200, vec![], "[]".to_string()), (429, vec![("Retry-After", "1000")], String::new())]);
    *world.now.borrow_mut() += 60;
    world.settle(&mut book);
    let asked = bed.with(|inside| inside.asked.len());
    world.settle(&mut book);
    assert_eq!(bed.with(|inside| inside.asked.len()), asked, "the pause is kept");
    *world.now.borrow_mut() += 1_000;
    world.settle(&mut book);
    assert_eq!(bed.all(SHA), ["success"]);
    assert!(book.is_empty());
    // a server that never answers is given up after a week
    world.set(c(2), Seen::Going);
    book.note(open(SHA, Story::Run(c(2)), &["ci.yml"]));
    *world.now.borrow_mut() += GIVE_UP_S + 10;
    bed.with(|inside| inside.next = vec![(500, vec![], String::new())]);
    assert!(world.settle(&mut book).iter().any(|line| line.contains("given up")));
    assert!(book.is_empty());
}

#[test]
fn a_run_that_was_stopped_for_a_newer_commit_ends_its_commit() {
    let bed = Bed::start();
    let world = World::new(&bed, "one");
    let newer = "b".repeat(40);
    let mut book = Book::default();
    world.set(c(1), Seen::Going);
    world.set(c(2), Seen::Going);
    book.note(open(SHA, Story::Run(c(1)), &["ci.yml"]));
    world.settle(&mut book);
    book.stopped(c(1), "stopped, bbbbbbbb is newer");
    book.note(open(&newer, Story::Run(c(2)), &["ci.yml"]));
    world.settle(&mut book);
    assert_eq!((bed.all(SHA), bed.all(&newer)), (vec!["pending".to_string(), "error".to_string()], vec!["pending".to_string()]));
    assert_eq!(book.open.len(), 1);
}

#[test]
fn two_machines_do_not_cover_each_others_verdict() {
    let bed = Bed::start();
    let (one, two) = (World::new(&bed, "one"), World::new(&bed, "two"));
    let (mut a, mut b) = (Book::default(), Book::default());
    one.set(c(1), Seen::Going);
    two.set(c(2), Seen::Going);
    a.note(open(SHA, Story::Run(c(1)), &["ci.yml"]));
    b.note(open(SHA, Story::Run(c(2)), &["ci.yml"]));
    one.settle(&mut a);
    two.settle(&mut b);
    one.set(c(1), Seen::Done(run(1, &[job("ci.yml", "a", "failed", "exit 1")])));
    two.set(c(2), Seen::Done(run(0, &[job("ci.yml", "a", "passed", "")])));
    one.settle(&mut a);
    two.settle(&mut b);
    assert_eq!(bed.last(SHA), [("azci / ci (push)".to_string(), "failure".to_string()), ("azci / ci (push) on two".to_string(), "success".to_string())]);
    // a second run of the same machine takes the name of its first one
    one.set(c(3), Seen::Done(run(0, &[job("ci.yml", "a", "passed", "")])));
    a.note(open(SHA, Story::Run(c(3)), &["ci.yml"]));
    one.settle(&mut a);
    assert_eq!(bed.last(SHA)[0], ("azci / ci (push)".to_string(), "success".to_string()));
}

#[test]
fn a_pull_request_that_waits_says_so_until_it_is_accepted() {
    let bed = Bed::start();
    let world = World::new(&bed, "one");
    let mut book = Book::default();
    let files = [("ci.yml".to_string(), "CI".to_string()), ("old.yml".to_string(), "Old".to_string())];
    let of = |story: Story, files: &[(String, String)]| Open::new(SHA, "refs/pull/7/head", story, files, "pull_request", false, 1_000);
    book.note(of(Story::Waits("guest".to_string()), &files));
    // the server is down at first; the accept comes before it is told
    bed.with(|inside| inside.next = vec![(201, vec![], "{}".to_string()), (500, vec![], String::new())]);
    world.settle(&mut book);
    assert_eq!(book.open[0].lines.iter().filter(|line| line.sent.is_some()).count(), 1);
    world.set(c(1), Seen::Going);
    book.note(of(Story::Run(c(1)), &files[1..]));
    world.set(c(1), Seen::Done(run(0, &[job("old.yml", "a", "passed", "")])));
    world.settle(&mut book);
    // the line of the workflow that this commit does not have is ended too
    assert_eq!(bed.last(SHA), [("azci / CI (pull request)".to_string(), "error".to_string()), ("azci / Old (pull request)".to_string(), "success".to_string())]);
    let mut waits = Book::default();
    waits.note(of(Story::Waits("guest".to_string()), &files[..1]));
    world.settle(&mut waits);
    assert!(waits.is_empty());
    assert!(bed.with(|inside| inside.statuses.last().unwrap().3.starts_with("waits for approval")));
}

#[test]
fn a_red_pull_request_gets_one_comment_when_it_is_wanted() {
    let bed = Bed::start();
    let world = World::new(&bed, "one");
    let files = [("ci.yml".to_string(), "CI".to_string())];
    let mut book = Book::default();
    let red = run(1, &[job("ci.yml", "a", "failed", "the step said ``` @someone\nsecond line")]);
    world.set(c(1), Seen::Done(red.clone()));
    book.note(Open::new(SHA, "refs/pull/7/head", Story::Run(c(1)), &files, "pull_request", true, 1_000));
    // the comment fails once: it is written later, and the status is not sent again
    bed.with(|inside| inside.next = vec![(200, vec![], "[]".to_string()), (201, vec![], "{}".to_string()), (500, vec![], String::new())]);
    world.settle(&mut book);
    *world.now.borrow_mut() += 100;
    world.settle(&mut book);
    let comments = bed.with(|inside| inside.comments.clone());
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].matches("```").count(), 2, "nothing of the text ends the block: {}", comments[0]);
    assert!(comments[0].contains("a: the step said ''' @someone second line"), "{}", comments[0]);
    // a green one, and a push, get none
    for (reference, summary) in [("refs/pull/7/head", run(0, &[job("ci.yml", "a", "passed", "")])), ("refs/heads/main", red)] {
        world.set(c(2), Seen::Done(summary));
        book.note(Open::new(SHA, reference, Story::Run(c(2)), &files, "push", true, 1_000));
        world.settle(&mut book);
    }
    assert_eq!(bed.with(|inside| inside.comments.len()), 1);
}

#[test]
fn a_run_is_seen_by_its_files() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-seen-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    let old = |file: &str| std::fs::OpenOptions::new().append(true).open(root.join(file)).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
    assert_eq!(seen_in(&root.join("none"), true), Seen::Gone);
    assert_eq!((seen_in(&root, true), seen_in(&root, false)), (Seen::Going, Seen::Lost));
    // half a summary is one that is being written, until nobody writes it any more
    std::fs::write(root.join("run.json"), "{\"jobs\": [").unwrap();
    assert_eq!(seen_in(&root, false), Seen::Going);
    old("run.json");
    assert_eq!(seen_in(&root, false), Seen::Lost);
    let whole = run(0, &[]);
    std::fs::write(root.join("run.json"), whole.to_string()).unwrap();
    assert_eq!(seen_in(&root, false), Seen::Done(whole));
    std::fs::write(root.join("cancelled"), "").unwrap();
    assert_eq!(seen_in(&root, true), Seen::Cancelled);
}

#[test]
fn a_link_leads_to_logs_that_arrived_or_there_is_none() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-link-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    let pattern = Some("https://ci.example.org/{run}/");
    assert_eq!(link_of(pattern, c(1), &root), None);
    std::fs::write(root.join("run.json"), "{\"jobs\": []}").unwrap();
    assert_eq!(link_of(pattern, c(1), &root), Some(format!("https://ci.example.org/{}/", c(1))));
    for none in [None, Some("http://ci.example.org/{run}"), Some("https://ci.example.org/"), Some("https://a b/{run}")] {
        assert_eq!(link_of(none, c(1), &root), None);
    }
    std::fs::write(root.join("run.json"), "{\"jobs\": [], \"missing\": [\"x\"]}").unwrap();
    assert_eq!(link_of(pattern, c(1), &root), None);
}

#[test]
fn a_line_of_the_book_that_is_damaged_is_left_out() {
    let mut book = Book::default();
    for text in ["", "{}", "[]", "{\"sha\": 1}", "{\"story\": \"run\", \"run\": \"zzz\"}"] {
        book.read_line(text);
    }
    assert!(book.is_empty());
    assert_eq!(context_of(&"x".repeat(200), "push").chars().count(), 100);
    let twice = Open::new(SHA, "refs/heads/x", Story::Run(c(1)), &[("a.yml".to_string(), "CI".to_string()), ("b.yml".to_string(), "CI".to_string())], "push", false, 0);
    assert_ne!(twice.lines[0].context, twice.lines[1].context);
}
