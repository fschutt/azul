use azul_storage::testing::TempDir;

use super::*;

fn event(seq: u64) -> Event {
    Event { seq, at: 100 + seq, by: "anna@example.org".into(), person: "ben@example.org".into(), act: Act::TakenAway, place: Some(Place::Mesh), items: vec![], why: None }
}

#[test]
fn entries_are_appended_once_and_the_chain_holds() {
    let dir = TempDir::new("access-log");
    assert_eq!(append(dir.path(), &[event(1), event(2)]).unwrap(), 2);
    // a crash after the write and before the save: the same entries come again
    assert_eq!(append(dir.path(), &[event(1), event(2), event(3)]).unwrap(), 3);
    let checked = check(dir.path()).unwrap();
    assert_eq!(checked.events, [event(1), event(2), event(3)]);
    assert_eq!(checked.broken_at, None);
}

#[test]
fn a_changed_line_and_a_line_taken_out_show() {
    let dir = TempDir::new("access-log-edit");
    append(dir.path(), &[event(1), event(2), event(3)]).unwrap();
    let path = dir.path().join(FILE);
    let whole = fs::read_to_string(&path).unwrap();
    fs::write(&path, whole.replacen("ben@", "dora@", 1)).unwrap();
    assert_eq!(check(dir.path()).unwrap().broken_at, Some(1));
    let without: String = whole.lines().enumerate().filter(|(i, _)| *i != 1).map(|(_, l)| format!("{l}\n")).collect();
    fs::write(&path, &without).unwrap();
    assert_eq!(check(dir.path()).unwrap().broken_at, Some(2));
    // a log that does not fit is put aside, never overwritten
    assert_eq!(append(dir.path(), &[event(4)]).unwrap(), 4);
    assert_eq!(fs::read_to_string(dir.path().join(format!("{FILE}.broken-1"))).unwrap(), without);
    assert_eq!(check(dir.path()).unwrap().events, [event(4)]);
}

#[test]
fn half_a_line_of_a_crash_is_cut_off() {
    let dir = TempDir::new("access-log-torn");
    append(dir.path(), &[event(1)]).unwrap();
    let path = dir.path().join(FILE);
    let mut text = fs::read(&path).unwrap();
    text.extend_from_slice(b"{\"event\":{\"seq\":2");
    fs::write(&path, text).unwrap();
    assert_eq!(append(dir.path(), &[event(2)]).unwrap(), 2);
    let checked = check(dir.path()).unwrap();
    assert_eq!((checked.events.len(), checked.broken_at), (2, None));
}

#[cfg(unix)]
#[test]
fn the_log_is_for_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("access-log-mode");
    append(dir.path(), &[event(1)]).unwrap();
    assert_eq!(fs::metadata(dir.path().join(FILE)).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn numbers_that_start_over_lose_no_entry() {
    let dir = TempDir::new("access-log-numbers");
    append(dir.path(), &[event(1), event(2), event(3)]).unwrap();
    // the workspace came from a backup: its next entry has a number the file has already
    let new = Event { seq: 2, at: 900, ..event(2) };
    assert_eq!(append(dir.path(), &[new.clone()]).unwrap(), 2, "the caller may forget it");
    assert_eq!(append(dir.path(), &[new.clone()]).unwrap(), 2);
    let checked = check(dir.path()).unwrap();
    assert_eq!((checked.events.len(), checked.broken_at), (4, None));
    assert_eq!(checked.events[3], Event { seq: 4, ..new });
}
