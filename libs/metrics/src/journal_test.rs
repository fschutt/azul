use std::fs;

use crate::{
    journal::{crc32, read_file, Journal, COMPACT_EVERY, VERSION},
    model::{Kind, Refusal, Sample},
    query::{run, Query, Range},
    testdir::TestDir,
    Limits, Retention, Store,
};

const T0: u64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 86_400;

fn sample(name: &str, labels: &[(&str, &str)], kind: Kind, value: f64) -> Sample {
    Sample::new(name, labels, kind, value, &Limits::default()).unwrap()
}

fn open(dir: &TestDir) -> Journal {
    Journal::open(&dir.join("metrics.azm"), &Limits::default(), Retention::default()).unwrap().0
}

fn values(store: &Store, name: &str, now: u64) -> Vec<f64> {
    let q = Query { step: Some(60), ..Query::of(name, Range::H6) };
    run(store, &q, now).lines.iter().flat_map(|l| l.points.iter().map(|p| p.v)).collect()
}

#[test]
fn the_crc_is_the_standard_one() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
}

#[test]
fn no_file_is_an_empty_store() {
    let dir = TestDir::new("empty");
    let (journal, notes) = Journal::open(&dir.join("metrics.azm"), &Limits::default(), Retention::default()).unwrap();
    assert!(journal.store.is_empty());
    assert!(notes.is_empty());
}

#[test]
fn samples_added_every_minute_come_back_after_a_restart() {
    let dir = TestDir::new("round");
    let mut journal = open(&dir);
    for m in 0..30u64 {
        let notes = journal.record(T0 + m * 60, &[sample("server.cpu.pct", &[("server", "a")], Kind::Gauge, m as f64), sample("server.net.rx.bytes", &[("iface", "eth0")], Kind::Counter, 1000.0 * m as f64)]);
        assert!(notes.is_empty(), "{notes:?}");
    }
    let now = T0 + 30 * 60;
    let before = values(&journal.store, "server.cpu.pct", now);
    drop(journal);
    let again = open(&dir);
    assert_eq!(again.store.len(), 2);
    assert_eq!(values(&again.store, "server.cpu.pct", now), before);
    assert_eq!(before.len(), 30);
}

#[test]
fn a_record_costs_a_few_bytes_per_series() {
    let dir = TestDir::new("size");
    let mut journal = open(&dir);
    let set: Vec<Sample> = (0..20).map(|i| sample("server.cpu.pct", &[("server", &format!("s{i}"))], Kind::Gauge, 1.0)).collect();
    journal.record(T0, &set);
    let first = fs::metadata(dir.join("metrics.azm")).unwrap().len();
    journal.record(T0 + 60, &set);
    let second = fs::metadata(dir.join("metrics.azm")).unwrap().len() - first;
    // the second look has no definitions: 12 bytes per series and the frame of the record
    assert!(second <= 20 * 12 + 32, "{second}");
}

#[test]
fn a_snapshot_keeps_every_tier() {
    let dir = TestDir::new("snapshot");
    let mut journal = open(&dir);
    let mut now = T0;
    for hour in 0..(5 * 24u64) {
        now = T0 + hour * 3600;
        journal.record(now, &[sample("a", &[], Kind::Gauge, hour as f64)]);
    }
    journal.compact(now).unwrap();
    let series_before: Vec<(usize, usize, usize)> = journal.store.iter().map(|(_, s)| (s.raw.len(), s.mid.len(), s.long.len())).collect();
    let (store, notes) = read_file(&dir.join("metrics.azm"), &Limits::default(), Retention::default()).unwrap();
    assert!(notes.is_empty());
    let series_after: Vec<(usize, usize, usize)> = store.iter().map(|(_, s)| (s.raw.len(), s.mid.len(), s.long.len())).collect();
    assert_eq!(series_before, series_after);
    assert!(series_after[0].1 > 0, "the middle tier holds the older hours");
    assert!(!dir.join("metrics.azm.new").exists());
}

#[test]
fn a_snapshot_is_due_after_six_hours_when_something_is_old() {
    let dir = TestDir::new("due");
    let mut journal = open(&dir);
    journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0)]);
    assert!(!journal.compaction_due(T0 + 60));
    // three days later: the first point is older than the raw tier
    let later = T0 + 3 * 86_400;
    journal.record(later, &[sample("a", &[], Kind::Gauge, 2.0)]);
    assert!(journal.compaction_due(later + COMPACT_EVERY));
    journal.compact(later).unwrap();
    assert!(!journal.compaction_due(later + 60));
}

#[test]
fn a_cut_off_tail_is_dropped_and_said_and_the_rest_is_read() {
    let dir = TestDir::new("tail");
    let path = dir.join("metrics.azm");
    let mut journal = open(&dir);
    for m in 0..10u64 {
        journal.record(T0 + m * 60, &[sample("a", &[], Kind::Gauge, m as f64)]);
    }
    drop(journal);
    let mut data = fs::read(&path).unwrap();
    // the machine lost power in the middle of the last record
    data.truncate(data.len() - 7);
    fs::write(&path, &data).unwrap();
    let (mut journal, notes) = Journal::open(&path, &Limits::default(), Retention::default()).unwrap();
    assert!(notes.contains(&Refusal::FileTail), "{notes:?}");
    let now = T0 + 10 * 60;
    assert_eq!(values(&journal.store, "a", now).len(), 9);
    // the next write makes the file whole again
    let notes = journal.record(now, &[sample("a", &[], Kind::Gauge, 10.0)]);
    assert!(notes.is_empty(), "{notes:?}");
    let (_, again) = Journal::open(&path, &Limits::default(), Retention::default()).unwrap();
    assert!(again.is_empty(), "{again:?}");
}

#[test]
fn a_flipped_byte_ends_the_valid_part() {
    let dir = TestDir::new("flip");
    let path = dir.join("metrics.azm");
    let mut journal = open(&dir);
    for m in 0..6u64 {
        journal.record(T0 + m * 60, &[sample("a", &[], Kind::Gauge, m as f64)]);
    }
    drop(journal);
    let mut data = fs::read(&path).unwrap();
    let at = data.len() - 20;
    data[at] ^= 0xFF;
    fs::write(&path, &data).unwrap();
    let (journal, notes) = Journal::open(&path, &Limits::default(), Retention::default()).unwrap();
    assert!(notes.contains(&Refusal::FileTail));
    assert_eq!(values(&journal.store, "a", T0 + 6 * 60).len(), 5);
}

#[test]
fn a_file_that_is_not_ours_is_put_aside_never_deleted() {
    let dir = TestDir::new("aside");
    let path = dir.join("metrics.azm");
    fs::write(&path, b"this is not a ring file at all").unwrap();
    let (mut journal, notes) = Journal::open(&path, &Limits::default(), Retention::default()).unwrap();
    assert_eq!(notes, vec![Refusal::FileBroken("magic")]);
    assert!(journal.store.is_empty());
    assert_eq!(fs::read(dir.join("metrics.azm.broken")).unwrap(), b"this is not a ring file at all");
    assert!(journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0)]).is_empty());
    assert_eq!(open(&dir).store.len(), 1);
}

#[test]
fn a_file_over_the_cap_is_put_aside() {
    let dir = TestDir::new("big");
    let path = dir.join("metrics.azm");
    let mut journal = open(&dir);
    journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0)]);
    drop(journal);
    let small = Limits { file_bytes: 16, ..Limits::default() };
    let (journal, notes) = Journal::open(&path, &small, Retention::default()).unwrap();
    assert_eq!(notes, vec![Refusal::FileTooBig { max: 16 }]);
    assert!(journal.store.is_empty());
    assert!(dir.join("metrics.azm.broken").exists());
}

#[test]
fn a_file_of_a_newer_version_is_left_alone() {
    let dir = TestDir::new("newer");
    let path = dir.join("metrics.azm");
    let mut data = b"AZMR".to_vec();
    data.push(VERSION + 1);
    data.extend_from_slice(&[0, 0, 0]);
    data.extend_from_slice(b"later");
    fs::write(&path, &data).unwrap();
    let error = Journal::open(&path, &Limits::default(), Retention::default()).unwrap_err();
    assert_eq!(error, Refusal::FileNewer(VERSION + 1));
    assert_eq!(fs::read(&path).unwrap(), data);
}

#[test]
fn a_record_of_an_unknown_type_is_skipped() {
    let dir = TestDir::new("unknown");
    let path = dir.join("metrics.azm");
    let mut journal = open(&dir);
    journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0)]);
    drop(journal);
    let mut data = fs::read(&path).unwrap();
    // a record of type 9 with a good checksum
    let body = [9u8, 1, 2, 3];
    data.extend_from_slice(&3u32.to_le_bytes());
    data.extend_from_slice(&body);
    data.extend_from_slice(&crc32(&body).to_le_bytes());
    fs::write(&path, &data).unwrap();
    let (journal, notes) = Journal::open(&path, &Limits::default(), Retention::default()).unwrap();
    assert!(notes.is_empty());
    assert_eq!(journal.store.len(), 1);
}

#[test]
fn a_refused_sample_is_left_out_and_the_others_are_kept() {
    let dir = TestDir::new("refused");
    let limits = Limits { series: 2, ..Limits::default() };
    let (mut journal, _) = Journal::open(&dir.join("metrics.azm"), &limits, Retention::default()).unwrap();
    let notes = journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0), sample("b", &[], Kind::Gauge, 2.0), sample("c", &[], Kind::Gauge, 3.0)]);
    assert_eq!(notes, vec![Refusal::TooManySeries { max: 2 }]);
    let (again, _) = Journal::open(&dir.join("metrics.azm"), &limits, Retention::default()).unwrap();
    assert_eq!(again.store.len(), 2);
}

#[test]
fn the_snapshot_is_atomic_the_old_file_stays_until_the_rename() {
    let dir = TestDir::new("atomic");
    let mut journal = open(&dir);
    journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0)]);
    journal.compact(T0).unwrap();
    // only the file itself is left in the folder, no half written copy
    let names: Vec<String> = fs::read_dir(&dir.join("")).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(names, vec!["metrics.azm".to_string()]);
}

#[cfg(unix)]
#[test]
fn the_file_is_private_to_its_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("mode");
    let mut journal = open(&dir);
    journal.record(T0, &[sample("a", &[], Kind::Gauge, 1.0)]);
    let mode = fs::metadata(dir.join("metrics.azm")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    journal.compact(T0).unwrap();
    let mode = fs::metadata(dir.join("metrics.azm")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

/// A file of an older version can hold a point of the year 2100, which a server with a wrong clock had sent.
#[test]
fn a_file_that_holds_a_time_in_the_future_loses_no_history() {
    let dir = TestDir::new("future");
    let look = |v: f64| [sample("server.cpu.pct", &[("server", "web-1")], Kind::Gauge, v), sample("server.cpu.pct", &[("server", "web-2")], Kind::Gauge, v)];
    let wrong = look(1.0)[0].key.clone();
    let mut journal = open(&dir);
    for m in 0..30u64 {
        assert!(journal.record(T0 + m * 60, &look(m as f64)).is_empty());
    }
    journal.store.push(&wrong, Kind::Gauge, 4_102_444_800, 1.0).unwrap();
    journal.compact(T0 + 30 * 60).unwrap();
    // it is opened again before and after more looks, and once after the points have become old
    let mut journal = open(&dir);
    for m in 30..60u64 {
        assert!(journal.record(T0 + m * 60, &look(m as f64)).is_empty());
    }
    let mut journal = open(&dir);
    let now = T0 + 60 * 60;
    assert_eq!(values(&journal.store, "server.cpu.pct", now).len(), 120);
    assert_eq!(journal.store.newest(now), now - 60);
    let later = T0 + 3 * 86_400;
    assert!(journal.compaction_due(later));
    journal.compact(later).unwrap();
    let journal = open(&dir);
    for (key, series) in journal.store.iter() {
        let count: u32 = series.cells().iter().filter(|c| c.last_t < later).map(|c| c.count).sum();
        assert_eq!(count, 60, "{}", key.text());
    }
}
