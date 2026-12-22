//! The machine that started a run, with a fake network: nodes that are folders with rings in them, and a
//! transport that answers from them, or does not.

use std::{fs, path::Path, sync::Arc};

use super::*;
use crate::scratch::Scratch;
use crate::metrics::{Ring, Sample, DEFAULT_RING_BYTES};

const BASE: u64 = 1_700_000_000_000;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-flow-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn sample(t: u64) -> Sample {
    Sample { t_ms: BASE + t * 1000, wall_ms: t * 1000, cpu_user_ms: t * 500, rss_kb: 100_000 + t, rss_peak_kb: 100_000 + t, threads: 8, procs: 1, ..Sample::default() }
}

fn ring(root: &Path, job: u64) -> Ring {
    let dir = root.join("jobs").join(crate::job::label_of(job));
    fs::create_dir_all(&dir).unwrap();
    Ring::open(&dir.join("metrics"), DEFAULT_RING_BYTES, Vec::new())
}

fn push_samples(ring: &mut Ring, from: u64, count: u64) {
    for t in from..from + count {
        ring.push(&Record::Sample(sample(t))).unwrap();
    }
}

fn event(kind: Kind, t: u64) -> Record {
    Record::Event(Event { t_ms: BASE + t * 1000, kind, value: 0, program: String::new() })
}

/// Nodes that are folders. A node can be unplugged.
struct Fake {
    nodes: BTreeMap<String, PathBuf>,
    unplugged: Mutex<BTreeSet<String>>,
    calls: Mutex<Vec<(String, usize)>>,
}

impl Fake {
    fn new(nodes: &[(&str, &Path)]) -> Fake {
        Fake {
            nodes: nodes.iter().map(|(name, path)| (name.to_string(), path.to_path_buf())).collect(),
            unplugged: Mutex::new(BTreeSet::new()),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn unplug(&self, node: &str, yes: bool) {
        let mut set = self.unplugged.lock().unwrap();
        if yes {
            set.insert(node.to_string());
        } else {
            set.remove(node);
        }
    }
}

impl Transport for Fake {
    fn pull(&self, node: &str, asks: &[Ask]) -> Result<String, String> {
        if self.unplugged.lock().unwrap().contains(node) {
            return Err("no answer".to_string());
        }
        let text = metrics::serve(self.nodes.get(node).ok_or("no such node")?, asks);
        self.calls.lock().unwrap().push((node.to_string(), text.len()));
        Ok(text)
    }
}

fn memory() -> (Box<dyn Sink>, Arc<Mutex<MemoryData>>) {
    let held = Arc::new(Mutex::new(MemoryData::default()));
    (Box::new(Memory(held.clone())), held)
}

fn recorder(hidden: Vec<String>) -> (Recorder, Arc<Mutex<MemoryData>>) {
    let (sink, held) = memory();
    (Recorder::new("test-run", vec![sink], hidden, 5), held)
}

fn numbers(held: &Arc<Mutex<MemoryData>>, node: &str, job: u64) -> Vec<u64> {
    let held = held.lock().unwrap();
    held.data.samples.iter().filter(|r| r.node == node && r.job == job).map(|r| r.n).collect()
}

#[test]
fn a_run_gets_every_record_of_every_step_of_every_node_once() {
    let (a, b) = (folder("all-a"), folder("all-b"));
    let net = Fake::new(&[("n1", &a), ("n2", &b)]);
    let (recorder, held) = recorder(Vec::new());
    for (node, root, jobs) in [("n1", &a, [1u64, 2]), ("n2", &b, [1, 2])] {
        for job in jobs {
            let mut ring = ring(root, job);
            ring.push(&event(Kind::Start, 0)).unwrap();
            push_samples(&mut ring, 1, 12);
            ring.push(&event(Kind::End, 13)).unwrap();
            recorder.bind(node, job, job as usize);
            recorder.ended(node, job);
        }
    }
    recorder.drain(&net, &|_| {});
    for node in ["n1", "n2"] {
        for job in [1, 2] {
            assert_eq!(numbers(&held, node, job), (2..=13).collect::<Vec<u64>>(), "{node} {job}");
        }
    }
    assert_eq!(held.lock().unwrap().data.events.len(), 8);
    // asking again changes nothing: the numbers it has are the ones it asks from
    recorder.round(&net);
    assert_eq!(held.lock().unwrap().data.samples.len(), 48);
}

#[test]
fn a_node_that_does_not_answer_loses_nothing() {
    let a = folder("away");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    let mut ring = ring(&a, 3);
    recorder.bind("n1", 3, 1);
    push_samples(&mut ring, 1, 5);
    assert_eq!(recorder.round(&net), 5);
    net.unplug("n1", true);
    push_samples(&mut ring, 6, 20);
    assert_eq!(recorder.round(&net), 0);
    assert_eq!(recorder.round(&net), 0);
    push_samples(&mut ring, 26, 5);
    net.unplug("n1", false);
    recorder.ended("n1", 3);
    recorder.drain(&net, &|_| {});
    assert_eq!(numbers(&held, "n1", 3), (1..=30).collect::<Vec<u64>>());
}

#[test]
fn a_node_that_never_answers_ends_the_drain_and_the_run_goes_on() {
    let a = folder("never");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    recorder.bind("n1", 3, 1);
    recorder.ended("n1", 3);
    net.unplug("n1", true);
    let slept = Mutex::new(Duration::ZERO);
    recorder.drain(&net, &|d| *slept.lock().unwrap() += d);
    assert!(held.lock().unwrap().data.samples.is_empty());
    // A run whose steps have all passed waits for this, and with a machine that is gone each round costs the time of an ssh connection.
    assert_eq!(*slept.lock().unwrap(), Duration::from_secs(MOST_SILENT_ROUNDS as u64), "asked a few times, a second apart");
}

#[test]
fn a_node_that_is_silent_for_a_moment_while_the_rest_is_read_loses_nothing() {
    let a = folder("moment");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    let mut ring = ring(&a, 3);
    recorder.bind("n1", 3, 1);
    push_samples(&mut ring, 1, 30);
    recorder.ended("n1", 3);
    net.unplug("n1", true);
    let rounds = Mutex::new(0);
    recorder.drain(&net, &|_| {
        let mut rounds = rounds.lock().unwrap();
        *rounds += 1;
        if *rounds == MOST_SILENT_ROUNDS - 1 {
            net.unplug("n1", false);
        }
    });
    assert_eq!(numbers(&held, "n1", 3), (1..=30).collect::<Vec<u64>>());
}

#[test]
fn no_node_sends_more_than_two_kb_a_second_however_many_steps_run_on_it() {
    let a = folder("budget");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    let jobs: Vec<u64> = (1..=16).collect();
    let mut rings: Vec<Ring> = jobs.iter().map(|job| ring(&a, *job)).collect();
    for job in &jobs {
        recorder.bind("n1", *job, *job as usize);
    }
    let mut produced = 0;
    for round in 0..20u64 {
        // five seconds pass: every step writes five samples
        for ring in &mut rings {
            push_samples(ring, round * 5 + 1, 5);
            produced += 5;
        }
        let before = recorder.bytes_from("n1");
        recorder.round(&net);
        let sent = recorder.bytes_from("n1") - before;
        // 2 KB a second for 5 seconds
        assert!(sent <= (BUDGET_BYTES_PER_S as u64) * 5, "round {round}: {sent} bytes");
    }
    let kept = held.lock().unwrap().data.samples.len();
    // many were left out, none of the totals: the newest sample of every step is always there
    assert!(kept > 0 && kept < produced, "{kept} of {produced}");
    for job in &jobs {
        let newest = numbers(&held, "n1", *job).into_iter().max().unwrap();
        assert!(newest >= 96, "job {job}: newest number {newest}");
    }
    let rate = recorder.bytes_from("n1") as f64 / (20.0 * 5.0);
    assert!(rate <= BUDGET_BYTES_PER_S as f64, "{rate} bytes a second");
}

#[test]
fn what_piled_up_on_a_node_is_caught_up_in_a_few_calls_no_faster_than_the_budget() {
    let a = folder("catchup");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    for job in 1..=4u64 {
        let mut ring = ring(&a, job);
        push_samples(&mut ring, 1, 600);
        recorder.bind("n1", job, job as usize);
        recorder.ended("n1", job);
    }
    let slept = Mutex::new(Duration::ZERO);
    recorder.drain(&net, &|d| *slept.lock().unwrap() += d);
    let calls = net.calls.lock().unwrap().len();
    assert!(calls <= 30, "{calls} calls");
    // paced: the time it took is at least the bytes over the budget
    let bytes = recorder.bytes_from("n1");
    assert!(*slept.lock().unwrap() >= Duration::from_millis(bytes * 1000 / BUDGET_BYTES_PER_S as u64 / 2), "{:?} for {bytes} bytes", slept.lock().unwrap());
    for job in 1..=4 {
        assert_eq!(numbers(&held, "n1", job).into_iter().max(), Some(600));
    }
}

#[test]
fn a_record_that_holds_a_secret_is_dropped_here_too() {
    let a = folder("secret");
    let net = Fake::new(&[("n1", &a)]);
    // the node had no list of secrets; this machine has one
    let (recorder, held) = recorder(vec!["100003".to_string()]);
    let mut ring = ring(&a, 1);
    push_samples(&mut ring, 1, 5);
    recorder.bind("n1", 1, 1);
    recorder.ended("n1", 1);
    recorder.drain(&net, &|_| {});
    assert_eq!(recorder.dropped(), 1);
    assert!(!numbers(&held, "n1", 1).contains(&3));
    assert_eq!(numbers(&held, "n1", 1).len(), 4);
}

#[test]
fn an_answer_that_is_cut_off_is_not_taken_and_is_asked_again() {
    let a = folder("cut");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    let mut ring = ring(&a, 1);
    push_samples(&mut ring, 1, 6);
    recorder.bind("n1", 1, 1);
    let full = net.pull("n1", &[Ask { job: 1, since: 0, every: 1, max_bytes: 1 << 20 }]).unwrap();
    // the connection dropped before the last line
    let cut: String = full.lines().take(4).map(|l| format!("{l}\n")).collect();
    assert_eq!(recorder.ingest("n1", &cut), 0);
    assert!(numbers(&held, "n1", 1).is_empty());
    assert_eq!(recorder.ingest("n1", &full), 6);
    assert_eq!(numbers(&held, "n1", 1), (1..=6).collect::<Vec<u64>>());
    // damaged lines, lines of nothing and lines that are too long are left out
    let junk = format!("x\ty\n1\t{}\nnot a line\n1\t{{\"end\":6,\"more\":false,\"head\":6}}\n", "z".repeat(MOST_LINE_BYTES + 1));
    assert_eq!(recorder.ingest("n1", &junk), 0);
}

#[test]
fn the_events_of_this_machine_come_with_the_steps_and_give_the_queue_wait() {
    let a = folder("origin");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    recorder.queued(2);
    std::thread::sleep(Duration::from_millis(30));
    recorder.event("n1", 1, Kind::Chosen, 0);
    let mut ring = ring(&a, 5);
    ring.push(&Record::Event(Event { t_ms: now_ms(), kind: Kind::Start, value: 0, program: "cargo".to_string() })).unwrap();
    push_samples(&mut ring, 1, 3);
    ring.push(&Record::Event(Event { t_ms: now_ms() + 50, kind: Kind::End, value: 0, program: String::new() })).unwrap();
    recorder.bind("n1", 5, 1);
    recorder.ended("n1", 5);
    recorder.drain(&net, &|_| {});
    let report = recorder.finish().unwrap();
    let step = report.steps.iter().find(|s| s.job == 5).unwrap();
    assert_eq!((step.step, step.program.as_str()), (Some(1), "cargo"));
    assert!(step.wait(metrics_report::Class::Queue) >= 25, "{:?}", step.wait_ms);
    // the table of the steps was handed to the place too
    assert_eq!(held.lock().unwrap().steps.len(), 1);
    assert_eq!(held.lock().unwrap().data.events.iter().filter(|e| e.job == 0).count(), 3);
}

#[test]
fn the_pump_asks_until_it_is_stopped_and_then_reads_what_is_left() {
    let a = folder("pump");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    let mut ring = ring(&a, 1);
    push_samples(&mut ring, 1, 10);
    recorder.bind("n1", 1, 1);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| recorder.pump(&net, &stop, &|d| std::thread::sleep(d / 50)));
        std::thread::sleep(Duration::from_millis(100));
        push_samples(&mut ring, 11, 10);
        recorder.ended("n1", 1);
        stop.store(true, Ordering::SeqCst);
    });
    assert_eq!(numbers(&held, "n1", 1), (1..=20).collect::<Vec<u64>>());
}

#[test]
fn a_step_that_ends_while_its_answer_is_on_the_way_is_not_done_with_that_answer() {
    let a = folder("ends-on-the-way");
    let net = Fake::new(&[("n1", &a)]);
    let (recorder, held) = recorder(Vec::new());
    let mut ring = ring(&a, 1);
    push_samples(&mut ring, 1, 10);
    recorder.bind("n1", 1, 1);
    let (plan, ended_then) = recorder.open_nodes();
    let text = net.pull("n1", &plan[0].1).unwrap();
    // the step ends after the question was asked, and its last samples are written after the node answered
    recorder.ended("n1", 1);
    recorder.ingest_asked("n1", &text, Some(&ended_then));
    assert!(!recorder.all_done());
    push_samples(&mut ring, 11, 10);
    recorder.round(&net);
    assert!(recorder.all_done());
    assert_eq!(numbers(&held, "n1", 1), (1..=20).collect::<Vec<u64>>());
}

#[test]
fn this_machines_own_jobs_are_read_from_their_folders() {
    let root = folder("local");
    let store = Store { root: root.clone() };
    let mut ring = ring(&root, 4);
    push_samples(&mut ring, 1, 3);
    let text = Mesh { store: &store }.pull(LOCAL, &[Ask { job: 4, since: 1, every: 1, max_bytes: 4096 }]).unwrap();
    assert_eq!(text.lines().count(), 3);
    // a node that is not known is an error, not an empty answer
    assert!(Mesh { store: &store }.pull("nobody", &[]).is_err());
}

#[test]
fn run_names_are_plain() {
    assert!(valid_run_id("r1781234567-4321") && valid_run_id("nightly.2026-12-12"));
    for bad in ["", ".hidden", "-x", "a/b", "a b", &"x".repeat(65)] {
        assert!(!valid_run_id(bad), "{bad}");
    }
    assert!(new_run_id().is_ok() || std::env::var("AZCI_RUN").is_ok());
}

#[test]
fn places_that_are_not_built_are_errors_and_so_is_none() {
    for place in ["mesh", "github", "pages", "drive:ci-logs", "https://example.org/x", "mesh,here", ""] {
        assert!(open_places(place, "r").is_err(), "{place}");
    }
}

#[cfg(feature = "metrics-db")]
#[test]
fn a_folder_is_a_place_with_a_database_in_it() {
    let dir = folder("place");
    let sinks = open_places(&dir.display().to_string(), "run-7").unwrap();
    assert_eq!(sinks.len(), 1);
    assert!(dir.join("run-7/metrics.sqlite").is_file());
}
