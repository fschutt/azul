//! The database of a run: what goes in comes out the same.

use std::fs;

use super::*;
use crate::scratch::Scratch;
use crate::metrics::{Ask, Record, Ring, DEFAULT_RING_BYTES};
use crate::metrics_flow::Recorder;
use crate::metrics_report::Spread;
use crate::{metrics, metrics_report};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-db-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn sample(t: u64) -> Sample {
    Sample {
        t_ms: 1_700_000_000_000 + t * 1000,
        wall_ms: t * 1000,
        cpu_user_ms: t * 400,
        cpu_sys_ms: t * 100,
        procs: 2,
        threads: 13,
        runnable: 3,
        rss_kb: 250_000 + t,
        rss_peak_kb: 360_000,
        wasm_kb: if t % 2 == 0 { Some(123_456) } else { None },
        minflt: t,
        rd_bytes: t * 4096,
        inodes_free: Some(1_800_000),
        disk_free_kb: None,
        net_in: t * 10,
        ..Sample::default()
    }
}

fn rows() -> (Vec<SampleRow>, Vec<EventRow>) {
    let samples = (1..=5)
        .map(|n| SampleRow { node: "n1".to_string(), job: 7, step: Some(3), n, sample: sample(n) })
        .chain((1..=2).map(|n| SampleRow { node: "n2".to_string(), job: 1, step: None, n, sample: sample(n) }))
        .collect();
    let events = vec![
        EventRow { node: "-".to_string(), job: 0, step: Some(3), n: 1, event: Event { t_ms: 5, kind: Kind::Queued, value: 0, program: String::new() } },
        EventRow { node: "n1".to_string(), job: 7, step: Some(3), n: 1, event: Event { t_ms: 9, kind: Kind::Start, value: 0, program: "cargo".to_string() } },
        EventRow { node: "n1".to_string(), job: 7, step: Some(3), n: 2, event: Event { t_ms: 99, kind: Kind::Exit, value: -3, program: String::new() } },
    ];
    (samples, events)
}

#[test]
fn what_goes_into_the_tables_comes_out_the_same() {
    let held = folder("rows");
    let path = held.join("metrics.sqlite");
    let mut db = Db::open(&path).unwrap();
    let (samples, events) = rows();
    db.add(&samples, &events).unwrap();
    // nothing to add is no error
    db.add(&[], &[]).unwrap();
    let data = db.load().unwrap();
    let mut want = samples.clone();
    want.sort_by(|a, b| (&a.node, a.job, a.n).cmp(&(&b.node, b.job, b.n)));
    assert_eq!(data.samples, want);
    assert_eq!(data.events.len(), 3);
    assert!(data.events.iter().any(|e| e.event.kind == Kind::Exit && e.event.value == -3));
    assert!(data.events.iter().any(|e| e.event.program == "cargo" && e.step == Some(3)));
    assert!(data.events.iter().any(|e| e.job == 0 && e.node == "-"));
}

#[test]
fn the_steps_table_is_written_whole_and_read_back() {
    let held = folder("steps");
    let path = held.join("metrics.sqlite");
    let mut db = Db::open(&path).unwrap();
    let step = StepSummary {
        node: "n1".to_string(),
        job: 7,
        step: Some(3),
        program: "cargo".to_string(),
        queued_ms: Some(10),
        chosen_ms: None,
        start_ms: 100,
        end_ms: 61_000,
        exit: Some(-1),
        wall_ms: 60_900,
        cpu_ms: 40_200,
        cpu_pct: Spread { min: 1.0, mean: 66.5, max: 100.25 },
        rss_kb: Spread { min: 100_000.0, mean: 250_000.5, max: 400_000.0 },
        rss_peak_kb: 400_000,
        wasm_kb_max: Some(123_456),
        procs_max: 2,
        threads_max: 13,
        runnable_max: 4,
        minflt: 5,
        majflt: 1,
        rd_bytes: 4096,
        wr_bytes: 8192,
        rchar: 1,
        wchar: 2,
        inodes_free_min: Some(1_800_000),
        disk_free_kb_min: None,
        net_in: 3,
        net_out: 4,
        sampler_cpu_ms: 17,
        samples: 61,
        wait_ms: [500, 2000, 18_000, 0, 0],
        workarounds: vec![("apt-from-store".to_string(), "same".to_string()), ("x-approx".to_string(), "approximate".to_string())],
    };
    let second = StepSummary { node: "n2".to_string(), job: 1, step: None, exit: None, ..StepSummary::default() };
    db.write_steps(&[step.clone(), second.clone()]).unwrap();
    assert_eq!(db.steps().unwrap(), vec![step.clone(), second.clone()]);
    // written again, the table holds the new rows only
    db.write_steps(&[step.clone()]).unwrap();
    assert_eq!(db.steps().unwrap(), vec![step]);
}

#[test]
fn a_database_has_a_format_and_a_file_that_is_not_there_is_not_made_by_reading() {
    let dir = folder("format");
    let path = dir.join("metrics.sqlite");
    let db = Db::open(&path).unwrap();
    assert_eq!(db.meta("format").unwrap(), Some(FORMAT.to_string()));
    db.set_meta("run", "r1").unwrap();
    db.set_meta("run", "r2").unwrap();
    assert_eq!(db.meta("run").unwrap(), Some("r2".to_string()));
    assert_eq!(db.meta("nothing").unwrap(), None);
    drop(db);
    let db = Db::open_existing(&path).unwrap();
    assert_eq!(db.meta("run").unwrap(), Some("r2".to_string()));
    assert!(Db::open_existing(&dir.join("not-there.sqlite")).is_err());
    assert!(!dir.join("not-there.sqlite").exists());
}

#[test]
fn a_run_goes_from_the_ring_of_a_node_into_the_database_and_out_into_a_report() {
    let dir = folder("run");
    // the node: a ring of a job
    let ring_dir = dir.join("node/jobs").join(crate::job::label_of(9));
    fs::create_dir_all(&ring_dir).unwrap();
    let mut ring = Ring::open(&ring_dir.join("metrics"), DEFAULT_RING_BYTES, Vec::new());
    ring.push(&Record::Event(Event { t_ms: 1_700_000_000_000, kind: Kind::Start, value: 0, program: "node".to_string() })).unwrap();
    for t in 1..=30 {
        ring.push(&Record::Sample(sample(t))).unwrap();
    }
    ring.push(&Record::Event(Event { t_ms: 1_700_000_030_000, kind: Kind::End, value: 0, program: String::new() })).unwrap();
    // this machine: the recorder and the database
    let path = dir.join("here/metrics.sqlite");
    let db = Db::open(&path).unwrap();
    db.set_meta("run", "r-test").unwrap();
    let recorder = Recorder::new("r-test", vec![Box::new(db) as Box<dyn Sink>], Vec::new(), 5);
    recorder.bind("n1", 9, 1);
    recorder.ended("n1", 9);
    let text = metrics::serve(&dir.join("node"), &[Ask { job: 9, since: 0, every: 1, max_bytes: 1 << 20 }]);
    assert_eq!(recorder.ingest("n1", &text), 32);
    let report = recorder.finish().unwrap();
    assert_eq!(report.run, "r-test");
    assert_eq!(report.steps.len(), 1);
    drop(recorder);
    // the file is read again, as `azci report` does
    let mut read = Db::open_existing(&path).unwrap();
    let data = read.load().unwrap();
    assert_eq!((data.run.as_str(), data.samples.len(), data.events.len()), ("r-test", 30, 2));
    let steps = read.steps().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!((steps[0].node.as_str(), steps[0].job, steps[0].program.as_str(), steps[0].samples), ("n1", 9, "node", 30));
    assert_eq!(metrics_report::build(&data).steps[0].wall_ms, steps[0].wall_ms);
}
