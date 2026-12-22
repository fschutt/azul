use super::*;

#[test]
fn a_name_of_a_backup_is_its_time_and_nothing_else() {
    assert!(valid_backup("2026-12-22T023000Z.sql.gz") && valid_backup("2026-12-22T023000Z-before.sql.gz"));
    assert_eq!((time_of("2026-12-22T023000Z-before.sql.gz").as_str(), time_of("../x")), ("2026-12-22 02:30 UTC", "../x".to_string()));
    for bad in ["", "index", "2026-12-22T023000Z.sql", "2026-12-22T023000Z.sql.gz.part", "../26-12-22T023000Z.sql.gz", "untested-2026-12-22T023000Z.sql.gz", "2026-12-22T02300$Z.sql.gz", "2026-12-22T023000Z.sql.gz ", "2026-12-22T023000Z-after.sql.gz", "2026-12-22T023000\u{e4}.sql.gz"] {
        assert!(!valid_backup(bad), "{bad:?}");
    }
}

#[test]
fn a_list_of_backups_is_read_newest_first_and_a_bad_line_is_left_out() {
    let sha = "ab".repeat(32);
    let text = format!("2026-12-20T023000Z.sql.gz 10 {sha}\n2026-12-22T023000Z.sql.gz 30 {sha}\n2026-12-21T023000Z.sql.gz x {sha}\n../x 1 {sha}\n2026-12-21T023000Z.sql.gz 20 {}\n2026-12-21T023000Z.sql.gz 20 {sha} more\n", "AB".repeat(32));
    let list = Backup::list(&text);
    assert_eq!(list.iter().map(|one| (one.name.as_str(), one.bytes)).collect::<Vec<_>>(), [("2026-12-22T023000Z.sql.gz", 30), ("2026-12-20T023000Z.sql.gz", 10)]);
    assert_eq!(Backup::parse(&list[0].line()).as_ref(), Some(&list[0]));
}
