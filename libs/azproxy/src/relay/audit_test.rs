use azul_storage::testing::TempDir;

use super::*;

fn event(n: u64) -> AuditEvent {
    AuditEvent { site: "a.test".into(), alias: "main".into(), stmt: format!("s{n}"), kind: "read".into(), decision: Decision::Allow, reason: "AZ_OK".into(), count: 1, rows: n }
}

fn filled(dir: &TempDir, count: u64) -> PathBuf {
    let path = dir.path().join("audit.jsonl");
    let log = AuditLog::open(&path, 2_000, 2).unwrap();
    for n in 1..=count {
        log.append(&event(n), n).unwrap();
    }
    log.flush().unwrap();
    path
}

/// Damages the line `at` of a file (from 0, or from the end when it is negative).
fn damage(path: &Path, at: isize) {
    let text = fs::read_to_string(path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let at = if at < 0 { lines.len() - at.unsigned_abs() } else { at.unsigned_abs() };
    lines[at] = "{\"seq\":".to_string() + &"\u{1}".repeat(5);
    fs::write(path, lines.iter().map(|line| format!("{line}\n")).collect::<String>()).unwrap();
}

/// Review of 5b4944d2ad, row 11: one damaged line stopped the log for good, and with it the writes of all visitors.
#[test]
fn a_damaged_line_in_an_old_segment_stops_nothing_and_is_named_until_its_segment_goes() {
    for at in [0, 1, -1] {
        let dir = TempDir::new("audit");
        let path = filled(&dir, 24);
        damage(&segment(&path, 2), at);
        assert!(verify_all(&path).is_err());
        let log = AuditLog::open(&path, 2_000, 2).unwrap();
        for n in 25..=60 {
            log.append(&event(n), n).unwrap();
        }
        log.flush().unwrap();
        assert_eq!((log.failures(), log.is_down()), (0, false));
        let report = verify_all(&path).unwrap_or_else(|tamper| panic!("line {at}: {tamper:?}"));
        assert_eq!(report.last_seq, 60, "the damaged segment went with the others of its age");
    }
    let dir = TempDir::new("audit");
    let path = filled(&dir, 24);
    damage(&segment(&path, 1), 1);
    let shown = newest(&path, 100).unwrap();
    assert_eq!(shown.first().map(|record| record.seq), Some(24), "the other entries can still be read");
}

/// Review of 5b4944d2ad, row 18: the machine stops after the anchor moved and before the oldest segment went.
#[test]
fn a_rotation_that_was_cut_short_leaves_a_chain_that_verifies() {
    let dir = TempDir::new("audit");
    let path = filled(&dir, 24);
    let oldest = readable(&segment(&path, 2)).unwrap();
    let last = oldest.last().unwrap();
    let anchor = Anchor { first_seq: last.seq + 1, first_prev: last.hash.clone(), ..Anchor::load(&path).unwrap() };
    anchor.save(&path).unwrap();
    let report = verify_all(&path).unwrap_or_else(|tamper| panic!("{tamper:?}"));
    assert_eq!((report.first_seq, report.last_seq), (last.seq + 1, 24));
}

/// Review of 5b4944d2ad, row 15: lines of a format that this version does not know were cut, all of them.
#[test]
fn a_log_with_lines_that_nobody_knows_loses_one_at_most_and_that_one_is_kept_beside_it() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let before: String = (0..50).map(|n| format!("{{\"v\":9,\"entry\":{n}}}\n")).collect();
    fs::write(&path, &before).unwrap();
    let log = AuditLog::open(&path, 0, 2).unwrap();
    log.append(&event(1), 1).unwrap();
    let after = fs::read_to_string(&path).unwrap();
    let kept = &before[..before.trim_end().rfind('\n').unwrap() + 1];
    assert!(after.starts_with(kept), "{after}");
    assert_eq!(fs::read_to_string(dir.path().join("audit.jsonl.cut")).unwrap().trim_end(), "{\"v\":9,\"entry\":49}");
}

/// A file on a disk that is full after a few bytes.
struct Full {
    bytes: Vec<u8>,
    most: usize,
}

impl Write for Full {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let fits = buf.len().min(self.most - self.bytes.len());
        if fits == 0 {
            return Err(std::io::Error::other("full"));
        }
        self.bytes.extend_from_slice(&buf[..fits]);
        Ok(fits)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Cut for Full {
    fn cut_to(&mut self, bytes: u64) -> std::io::Result<()> {
        self.bytes.truncate(bytes as usize);
        Ok(())
    }
}

#[test]
fn a_line_that_does_not_fit_leaves_no_half() {
    let mut file = Full { bytes: Vec::new(), most: 12 };
    write_whole(&mut file, b"one line\n", 0).unwrap();
    assert!(write_whole(&mut file, b"another line\n", 9).is_err());
    assert_eq!(file.bytes, b"one line\n");
}

/// Lifecycle review of f1aafbdd26, row 14: the next anchor would have forgotten that the end was cut off.
#[test]
fn an_end_that_was_cut_off_is_an_entry_of_its_own_after_the_next_start() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let log = AuditLog::open(&path, 0, 2).unwrap();
    for n in 1..=20 {
        log.append(&event(n), n).unwrap();
    }
    log.flush().unwrap();
    drop(log);
    let kept: String = fs::read_to_string(&path).unwrap().lines().take(10).map(|line| format!("{line}\n")).collect();
    fs::write(&path, kept).unwrap();
    assert!(verify_all(&path).is_err());
    let log = AuditLog::open(&path, 0, 2).unwrap();
    log.append(&event(21), 21).unwrap();
    log.flush().unwrap();
    assert!(verify_all(&path).is_ok());
    let cut: Vec<(String, u64)> = read_records(&path).unwrap().into_iter().filter(|record| record.stmt == "audit").map(|record| (record.reason, record.count)).collect();
    assert_eq!(cut, [("AZ_AUDIT_CUT".to_string(), 10)]);
    drop(log);
    let again = AuditLog::open(&path, 0, 2).unwrap();
    assert_eq!(again.append(&event(22), 22).unwrap().seq, 13, "said once");
}

#[test]
fn the_log_of_a_site_that_was_removed_makes_no_folder() {
    let dir = TempDir::new("audit");
    let folder = dir.path().join("sites/a.test/relay");
    let log = AuditLog::open(folder.join("audit.jsonl"), 0, 2).unwrap();
    log.append(&event(1), 1).unwrap();
    fs::remove_dir_all(dir.path().join("sites/a.test")).unwrap();
    let _ = log.append(&event(2), 2);
    assert!(log.flush().is_err() && !dir.path().join("sites/a.test").exists());
}

#[test]
fn a_log_whose_file_was_taken_away_goes_on_in_a_new_one() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let log = AuditLog::open(&path, 0, 2).unwrap();
    log.append(&event(1), 1).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(log.append(&event(2), 2).unwrap().seq, 2);
    assert_eq!(newest(&path, 5).unwrap().iter().map(|record| record.seq).collect::<Vec<_>>(), [2]);
    assert!(verify_all(&path).is_err(), "and the log says that something is missing");
}
