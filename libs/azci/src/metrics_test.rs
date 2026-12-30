//! The records of a step: the lines, the ring, the answers to a request, the sampler.

use super::*;
use crate::scratch::{Held, Scratch};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-metrics-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn sample(t: u64) -> Sample {
    Sample {
        t_ms: 1_000_000 + t,
        wall_ms: t,
        cpu_user_ms: t / 2,
        cpu_sys_ms: t / 10,
        procs: 2,
        threads: 13,
        runnable: 3,
        rss_kb: 250_000,
        rss_peak_kb: 360_000,
        wasm_kb: Some(123_456),
        inodes_free: Some(1_800_000),
        disk_free_kb: Some(17_000_000),
        ..Sample::default()
    }
}

fn event(kind: Kind, t: u64, value: i64) -> Event {
    Event { t_ms: t, kind, value, program: String::new() }
}

#[test]
fn a_sample_survives_its_numbers() {
    assert_eq!(FIELDS.len(), 23);
    let sample = sample(4000);
    let numbers = sample.to_array();
    assert_eq!(Sample::from_array(&numbers), Some(sample));
    // a number that is not there is -1, and it comes back as not there
    assert_eq!(numbers[17], -1);
    assert_eq!(Sample::from_array(&numbers[..22]), None);
}

#[test]
fn a_record_survives_its_line_and_a_damaged_line_is_none() {
    let mut start = event(Kind::Start, 5, 0);
    start.program = "cargo".to_string();
    for record in [
        Record::Sample(sample(1000)),
        Record::Event(start),
        Record::Event(event(Kind::Exit, 9, -3)),
        Record::Gap { from: 4, to: 9 },
    ] {
        let line = record_line(12, &record);
        assert_eq!(parse_line(&line), Some((12, record)), "{line}");
    }
    for bad in ["", "{", "{\"n\":1}", "{\"n\":1,\"e\":\"nothing\",\"t\":1}", "{\"n\":1,\"s\":[1,2]}", "[1]"] {
        assert_eq!(parse_line(bad), None, "{bad}");
    }
}

#[test]
fn a_sample_line_is_small_enough_for_the_budget() {
    let line = record_line(123_456, &Record::Sample(Sample { rss_kb: 4_000_000, net_in: 123_456_789, ..sample(3_600_000) }));
    assert!(line.len() < 250, "{} bytes: {line}", line.len());
    // eight steps at one sample a second stay under what a node may send
    assert!(8 * (line.len() + 1) <= BUDGET_BYTES_PER_S, "{}", line.len());
}

#[test]
fn the_numbers_of_the_records_go_on_after_a_restart() {
    let dir = folder("numbers");
    let path = dir.join("ring");
    let mut ring = Ring::open(&path, DEFAULT_RING_BYTES, Vec::new());
    assert_eq!(ring.push(&Record::Sample(sample(1))), Ok(1));
    assert_eq!(ring.push(&Record::Event(event(Kind::End, 2, 0))), Ok(2));
    let mut again = Ring::open(&path, DEFAULT_RING_BYTES, Vec::new());
    assert_eq!(again.next_number(), 3);
    assert_eq!(again.push(&Record::Sample(sample(3))), Ok(3));
}

#[test]
fn a_full_ring_keeps_the_newer_half_and_the_numbers_go_on() {
    let dir = folder("full");
    let path = dir.join("ring");
    let mut ring = Ring::open(&path, LEAST_RING_BYTES, Vec::new());
    for t in 0..400 {
        ring.push(&Record::Sample(sample(t * 1000))).unwrap();
    }
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.len() as u64 <= LEAST_RING_BYTES + 1000, "{} bytes", text.len());
    let numbers: Vec<u64> = text.lines().filter_map(|l| parse_line(l).map(|(n, _)| n)).collect();
    assert_eq!(*numbers.last().unwrap(), 400);
    assert!(numbers.len() < 400 && numbers.windows(2).all(|w| w[1] == w[0] + 1), "{} lines", numbers.len());
    assert_eq!(ring.next_number(), 401);
}

#[test]
fn a_record_that_holds_a_secret_is_dropped_and_counted() {
    let dir = folder("secret");
    let path = dir.join("ring");
    // a secret that is a number, as a clumsy password can be
    let mut ring = Ring::open(&path, DEFAULT_RING_BYTES, vec!["250000".to_string()]);
    assert!(ring.push(&Record::Sample(sample(1))).is_err());
    assert_eq!(ring.dropped, 1);
    let mut start = event(Kind::Start, 5, 0);
    start.program = "cargo".to_string();
    assert_eq!(ring.push(&Record::Event(start)), Ok(1));
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("250000") && text.lines().count() == 1, "{text}");
}

fn filled(name: &str, samples: u64) -> Held<PathBuf> {
    let held = folder(name);
    let path = held.join("ring");
    let mut ring = Ring::open(&path, DEFAULT_RING_BYTES, Vec::new());
    ring.push(&Record::Event(event(Kind::Queued, 1, 0))).unwrap();
    for t in 1..=samples {
        ring.push(&Record::Sample(sample(t * 1000))).unwrap();
        if t == 3 {
            ring.push(&Record::Event(event(Kind::CacheHit, 3500, 12))).unwrap();
        }
    }
    Held::new(path, held)
}

#[test]
fn asking_again_from_the_last_number_gets_every_record_once() {
    let path = filled("again", 40);
    let total = fs::read_to_string(&path).unwrap().lines().count();
    let (mut since, mut got) = (0, Vec::new());
    for _ in 0..100 {
        let answer = read_since(&path, since, 1, 600);
        let bytes: usize = answer.lines.iter().map(|l| l.len() + 1).sum();
        assert!(bytes <= 600 || answer.lines.len() == 1, "{} lines are {bytes} bytes", answer.lines.len());
        got.extend(answer.lines.iter().filter_map(|l| parse_line(l).map(|(n, _)| n)));
        since = answer.last;
        if !answer.more {
            break;
        }
    }
    assert_eq!(got.len(), total);
    assert_eq!(got, (1..=total as u64).collect::<Vec<_>>());
    // nothing is new after the last number
    assert_eq!(read_since(&path, since, 1, 600), Answer { lines: Vec::new(), last: since, more: false, head: total as u64 });
}

#[test]
fn under_a_tight_budget_every_nth_sample_comes_and_every_event() {
    let path = filled("thin", 30);
    let answer = read_since(&path, 0, 5, 1 << 20);
    let records: Vec<(u64, Record)> = answer.lines.iter().filter_map(|l| parse_line(l)).collect();
    let samples: Vec<u64> = records.iter().filter(|(_, r)| matches!(r, Record::Sample(_))).map(|(n, _)| *n).collect();
    // 30 samples and 2 events: numbers 1 (queued), 2 to 4 (samples), 5 (the event), 6 to 32 (samples)
    assert!(samples.iter().all(|n| n % 5 == 0 || *n == 32), "{samples:?}");
    assert!(records.iter().filter(|(_, r)| matches!(r, Record::Event(_))).count() == 2, "{records:?}");
    // the newest sample is always sent, so the numbers up to now are current
    assert_eq!(samples.last(), Some(&32));
    assert_eq!(answer.last, 32);
    assert!(!answer.more);
}

#[test]
fn a_ring_that_turned_over_tells_what_is_gone() {
    let dir = folder("gap");
    let path = dir.join("ring");
    let mut ring = Ring::open(&path, LEAST_RING_BYTES, Vec::new());
    for t in 0..400 {
        ring.push(&Record::Sample(sample(t))).unwrap();
    }
    let answer = read_since(&path, 10, 1, 1 << 20);
    let (zero, gap) = parse_line(&answer.lines[0]).unwrap();
    assert_eq!(zero, 0);
    let Record::Gap { from, to } = gap else { panic!("{:?}", answer.lines[0]) };
    assert_eq!(from, 11);
    let (first, _) = parse_line(&answer.lines[1]).unwrap();
    assert_eq!(to + 1, first);
    assert_eq!(answer.last, 400);
}

#[test]
fn a_request_has_one_text_and_refuses_the_rest() {
    let ask = Ask { job: 7, since: 120, every: 3, max_bytes: 4096 };
    assert_eq!(Ask::parse(&ask.to_text()), Some(ask));
    for bad in ["", "7", "7:1:1", "7:1:1:100:5", "x:1:1:1000", "7:-1:1:1000"] {
        assert_eq!(Ask::parse(bad), None, "{bad}");
    }
    // a size that is too small or too large is brought into range
    assert_eq!(Ask::parse("7:0:0:1").unwrap().max_bytes, 256);
    assert_eq!(Ask::parse("7:0:0:1").unwrap().every, 1);
}

#[test]
fn a_node_answers_for_several_jobs_in_one_call() {
    let root = folder("serve");
    for job in [3u64, 4] {
        let ring = root.join("jobs").join(crate::job::label_of(job));
        fs::create_dir_all(&ring).unwrap();
        let mut ring = Ring::open(&ring.join("metrics"), DEFAULT_RING_BYTES, Vec::new());
        for t in 0..3 {
            ring.push(&Record::Sample(sample(t))).unwrap();
        }
    }
    let text = serve(&root, &[Ask { job: 3, since: 1, every: 1, max_bytes: 4096 }, Ask { job: 4, since: 0, every: 1, max_bytes: 4096 }, Ask { job: 9, since: 0, every: 1, max_bytes: 4096 }]);
    let lines: Vec<&str> = text.lines().collect();
    // job 3: numbers 2 and 3 and the end; job 4: 1, 2, 3 and the end; job 9 is not there: only the end
    assert_eq!(lines.len(), 3 + 4 + 1);
    assert!(lines[0].starts_with("3\t") && lines[3].starts_with("4\t") && lines[7].starts_with("9\t"));
    assert_eq!(parse_end(lines[2].split_once('\t').unwrap().1), Some(End { last: 3, more: false, head: 3 }));
    assert_eq!(parse_end(lines[7].split_once('\t').unwrap().1), Some(End { last: 0, more: false, head: 0 }));
}

#[test]
fn an_answer_ends_with_the_number_to_go_on_from() {
    let text = answer_text(&Answer { lines: vec!["{\"n\":4}".to_string()], last: 4, more: true, head: 9 });
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("{\"n\":4}"));
    assert_eq!(parse_end(lines.next().unwrap()), Some(End { last: 4, more: true, head: 9 }));
    assert_eq!(parse_end("{\"n\":4}"), None);
}

#[test]
fn the_settings_come_from_the_flag_then_the_repository_then_the_machine() {
    let root = folder("config-root");
    let work = folder("config-work");
    fs::create_dir_all(work.join(".azlin")).unwrap();
    assert_eq!(Config::load(&root, Some(&work), None), Config::default());
    fs::write(root.join("ci.toml"), "[metrics]\noff = true\ninterval_ms = 2000\n").unwrap();
    let config = Config::load(&root, Some(&work), None);
    assert!(config.off && config.interval_ms == 2000);
    // the repository's file is stronger than the machine's
    fs::write(work.join(".azlin/ci.toml"), "[metrics]\noff = false\nring_bytes = 100000\n").unwrap();
    let config = Config::load(&root, Some(&work), None);
    assert!(!config.off && config.interval_ms == 2000 && config.ring_bytes == 100_000);
    // and the flag is stronger than both
    assert!(Config::load(&root, Some(&work), Some("off")).off);
    fs::write(root.join("ci.toml"), "[metrics]\noff = true\n").unwrap();
    assert!(!Config::load(&root, None, Some("on")).off);
}

#[test]
fn a_setting_out_of_range_is_brought_in_and_a_broken_file_is_left_alone() {
    let mut config = Config::default();
    config.apply("[metrics]\ninterval_ms = 5\nring_bytes = 99999999999\npull_s = 0\n", "test");
    assert_eq!((config.interval_ms, config.ring_bytes, config.pull_s), (LEAST_INTERVAL_MS, MOST_RING_BYTES, 1));
    let before = config.clone();
    config.apply("[metrics\noff = ", "test");
    config.apply("[other]\noff = true\n", "test");
    assert_eq!(config, before);
}

#[test]
fn the_program_of_a_step_is_a_plain_name_and_nothing_else_of_the_command() {
    assert_eq!(program_name("cargo build --release -p azul-dll", &[]), "cargo");
    assert_eq!(program_name("\n# build\nFOO=bar /usr/local/bin/node x.js", &[]), "node");
    assert_eq!(program_name("exec env A=1 python3 -c 'print(1)'", &[]), "python3");
    assert_eq!(program_name("$HOME/run.sh", &[]), "");
    assert_eq!(program_name("--oops", &[]), "");
    assert_eq!(program_name("", &[]), "");
    assert_eq!(program_name("averyveryveryveryveryveryveryveryverylongname", &[]), "");
    // a secret that looks like a program name is not a program name
    assert_eq!(program_name("hunter2 now", &["hunter2".to_string()]), "");
}

#[cfg(unix)]
#[test]
fn the_sampler_writes_the_samples_of_a_running_process_into_the_ring() {
    let dir = folder("sampler");
    let mut child = std::process::Command::new(azul_testroom::child()).args(["wait", "30000"]).spawn().unwrap();
    let channel = Channel::new(Ring::open(&dir.join("ring"), DEFAULT_RING_BYTES, Vec::new()));
    let sampler = Sampler::start(child.id(), &dir, Duration::from_millis(250), channel.clone());
    // on a loaded machine the sampler gets its turns late: wait for the third sample, at most 30 s
    let count = |dir: &Path| {
        let text = fs::read_to_string(dir.join("ring")).unwrap_or_default();
        text.lines().filter_map(parse_line).filter(|(_, r)| matches!(r, Record::Sample(_))).count()
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while count(&dir) < 3 && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    sampler.finish();
    channel.event(Kind::Exit, 0);
    let _ = child.kill();
    let _ = child.wait();
    let text = fs::read_to_string(dir.join("ring")).unwrap();
    let records: Vec<(u64, Record)> = text.lines().filter_map(parse_line).collect();
    let samples: Vec<&Sample> = records.iter().filter_map(|(_, r)| if let Record::Sample(s) = r { Some(s) } else { None }).collect();
    assert!(samples.len() >= 3, "{} samples", samples.len());
    assert!(samples.windows(2).all(|w| w[1].wall_ms >= w[0].wall_ms && w[1].t_ms >= w[0].t_ms));
    #[cfg(target_os = "linux")]
    assert!(samples.iter().all(|s| s.rss_kb > 0 && s.procs == 1));
    assert!(matches!(records.last(), Some((_, Record::Event(e))) if e.kind == Kind::Exit));
    // the numbers run on without a hole
    assert!(records.windows(2).all(|w| w[1].0 == w[0].0 + 1));
}
