use super::*;

fn small() -> Limits {
    Limits { log_file_bytes: 400, log_files: 3, log_ring_lines: 5, log_line_bytes: 60, ..Limits::default() }
}

#[test]
fn a_time_is_written_as_a_utc_date() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(iso(1_797_400_000), "2026-12-16T05:46:40Z");
}

#[test]
fn a_secret_is_replaced_and_a_short_one_only_where_it_stands_alone() {
    let secrets = vec!["s3cr3t-value".to_string(), "ab".to_string()];
    assert_eq!(redact("key=s3cr3t-value and ab", &secrets), "key=*** and ab");
    assert_eq!(redact("no secret here", &secrets), "no secret here");
    let pin = ["4711".to_string()];
    assert_eq!(redact("pin=4711, again \"4711\" at 1647112 for x4711", &pin), "pin=***, again \"***\" at 1647112 for x4711");
    assert_eq!(redact("4711 4711", &pin), "*** ***");
}

/// The secrets of an app come in the order of their names: the user first, then the address with the user and the password in it.
#[test]
fn a_secret_that_is_a_part_of_another_one_leaves_nothing_of_it_in_the_line() {
    let (user, address) = ("app".to_string(), "mysql://app:long-password@db/app".to_string());
    for secrets in [[user.clone(), address.clone()], [address.clone(), user.clone()]] {
        assert_eq!(redact("cannot open mysql://app:long-password@db/app as app", &secrets), "cannot open *** as ***", "{secrets:?}");
    }
    // Two that share their middle, and two with the same beginning.
    let across = ["abcdefgh".to_string(), "efghijkl".to_string()];
    assert_eq!(redact("x abcdefghijkl y", &across), "x *** y");
    let longer = ["password".to_string(), "password-2026".to_string()];
    assert_eq!(redact("password-2026 password", &longer), "*** ***");
}

#[test]
fn an_app_cannot_change_the_terminal_of_who_reads_its_log() {
    let logs = Logs::open(None, &Limits::default());
    logs.line("app", "\u{1b}[2J\u{1b}]0;root\u{7}ok\tyes \u{202e}gnp.exe\rover it");
    let line = logs.tail(1).pop().unwrap();
    assert!(line.ends_with("app \\u{1b}[2J\\u{1b}]0;root\\u{7}ok\tyes \\u{202e}gnp.exe\\u{d}over it"), "{line}");
}

#[test]
fn the_ring_keeps_the_last_lines_and_a_long_line_is_cut() {
    let logs = Logs::open(None, &small());
    for number in 0..8 {
        logs.line("app", &format!("line {number}"));
    }
    let tail = logs.tail(100);
    assert_eq!(tail.len(), 5);
    assert!(tail[0].ends_with("app line 3") && tail[4].ends_with("app line 7"), "{tail:?}");
    logs.line("app", &"x".repeat(200));
    let last = logs.tail(1).pop().unwrap();
    assert!(last.ends_with("[line cut]") && last.len() < 120, "{last}");
    assert_eq!(logs.tail(2).len(), 2);
}

#[test]
fn a_newline_in_the_text_ends_the_line_so_one_call_is_one_line() {
    let logs = Logs::open(None, &small());
    logs.line("app", "first\nforged 2026-01-01T00:00:00Z app second");
    let tail = logs.tail(5);
    assert_eq!(tail.len(), 1);
    assert!(tail[0].ends_with("app first"), "{tail:?}");
}

#[test]
fn the_file_rotates_by_size_and_keeps_the_files_it_is_told_to() {
    let scratch = crate::testkit::Scratch::new("logs");
    let dir = scratch.path().join("site");
    let logs = Logs::open(Some(dir.clone()), &small());
    for number in 0..30 {
        logs.line("app", &format!("a line of text number {number}"));
    }
    assert!(dir.join("app.log").is_file());
    assert!(dir.join("app.log.1").is_file());
    assert!(dir.join("app.log.2").is_file());
    assert!(!dir.join("app.log.3").exists());
    assert!(fs::metadata(dir.join("app.log")).unwrap().len() <= 400);
}
