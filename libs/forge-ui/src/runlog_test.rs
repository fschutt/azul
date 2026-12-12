use super::*;

#[test]
fn colour_codes_go_and_the_words_stay() {
    assert_eq!(strip_ansi("\u{1b}[31mFAIL\u{1b}[0m: TestX"), "FAIL: TestX");
    assert_eq!(strip_ansi("\u{1b}[1;32;40mok\u{1b}[m done"), "ok done");
    assert_eq!(strip_ansi("plain"), "plain");
    assert_eq!(strip_ansi("a\u{1b}[2Kb"), "ab");
}

#[test]
fn an_escape_without_its_end_does_not_hang_or_panic() {
    assert_eq!(strip_ansi("x\u{1b}[31"), "x");
    assert_eq!(strip_ansi("x\u{1b}"), "x");
    assert_eq!(strip_ansi("\u{1b}\u{1b}["), "");
}

#[test]
fn the_timestamp_becomes_a_column() {
    assert_eq!(split_time("2026-12-09T12:04:11.1234567Z === RUN   TestA"), (Some(String::from("12:04:11")), "=== RUN   TestA"));
    assert_eq!(split_time("2026-12-09T12:04:11Z text"), (Some(String::from("12:04:11")), "text"));
    assert_eq!(split_time("2026-12-09T12:04:11.5Z"), (Some(String::from("12:04:11")), ""));
}

#[test]
fn a_line_that_only_looks_like_a_timestamp_is_left_alone() {
    for line in [
        "no time here",
        "",
        "2026-12-09 12:04:11 text",
        "2026-12-09T12:04:11.12x45Z text",
        "2026-12-09T12:04:11",
        "abcd-ef-ghTij:kl:mn.0Z text",
    ] {
        assert_eq!(split_time(line), (None, line), "{line:?}");
    }
}

#[test]
fn non_ascii_text_after_the_timestamp_does_not_break_the_cut() {
    assert_eq!(split_time("2026-12-09T12:04:11.0Z \u{e4}\u{f6}\u{fc} \u{1f600}").1, "\u{e4}\u{f6}\u{fc} \u{1f600}");
    assert_eq!(split_time("2026-12-09T12:04:1\u{e4}.0Z x").0, None);
}

const SAMPLE: &str = "\
2026-12-09T12:04:08.1Z ##[group]Set up job
2026-12-09T12:04:08.2Z Current runner version: '2.321.0'
2026-12-09T12:04:09.0Z ##[endgroup]
2026-12-09T12:04:11.0Z ##[group]Run go test ./...
2026-12-09T12:04:11.1Z === RUN   TestClientRetry
2026-12-09T12:04:12.0Z client_test.go:88: delay 41s exceeds cap 30s
2026-12-09T12:04:14.0Z --- FAIL: TestClientBackoffCap (1.92s)
2026-12-09T12:04:14.1Z FAIL
2026-12-09T12:04:15.0Z ##[error]Process completed with exit code 1.
2026-12-09T12:04:15.1Z ##[endgroup]
2026-12-09T12:04:16.0Z ##[warning]Node.js 16 is deprecated
2026-12-09T12:04:16.1Z ##[command]/usr/bin/git version
";

#[test]
fn groups_become_folds_and_the_fold_with_an_error_starts_open() {
    let log = parse(SAMPLE, false);
    assert_eq!(log.groups.len(), 2);
    assert_eq!(log.groups[0], Group { title: String::from("Set up job"), has_error: false, lines: 1 });
    assert_eq!(log.groups[1].title, "Run go test ./...");
    assert!(log.groups[1].has_error);
    assert_eq!(log.groups[1].lines, 5);
    assert!(!log.is_open(0, &[]));
    assert!(log.is_open(1, &[]));
    assert!(log.has_error());
}

#[test]
fn a_flipped_fold_shows_the_other_way() {
    let log = parse(SAMPLE, false);
    assert!(log.is_open(0, &[0]));
    assert!(!log.is_open(1, &[1]));
    assert!(!log.is_open(7, &[]), "no such fold: closed");
}

#[test]
fn kinds_follow_the_hosts_marks_and_the_go_test_failures() {
    let log = parse(SAMPLE, false);
    let kinds: Vec<Kind> = log.lines.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        vec![
            Kind::Group, Kind::Plain, Kind::Group, Kind::Plain, Kind::Plain, Kind::Error, Kind::Error,
            Kind::Error, Kind::Warning, Kind::Command,
        ]
    );
    let error = &log.lines[7];
    assert_eq!(error.text, "Process completed with exit code 1.", "the mark is dropped, the words stay");
    assert_eq!(error.time.as_deref(), Some("12:04:15"));
}

#[test]
fn lines_outside_a_fold_have_no_group() {
    let log = parse(SAMPLE, false);
    assert_eq!(log.lines[8].group, None);
    assert_eq!(log.lines[9].group, None);
    assert_eq!(log.lines[1].group, Some(0));
    assert_eq!(log.lines[0].group, Some(0), "a header is in its own fold");
}

#[test]
fn a_log_with_no_marks_is_plain_lines() {
    let log = parse("one\ntwo\r\nthree", false);
    let texts: Vec<&str> = log.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, vec!["one", "two", "three"]);
    assert!(log.groups.is_empty() && !log.has_error());
}

#[test]
fn an_empty_log_is_no_lines() {
    assert_eq!(parse("", false), Log::default());
    assert!(parse("", true).bytes_cut);
}

#[test]
fn a_log_past_the_cap_is_cut_and_says_so() {
    let text: String = (0..MAX_LINES + 10).map(|i| format!("line {i}\n")).collect();
    let log = parse(&text, false);
    assert_eq!(log.lines.len(), MAX_LINES);
    assert!(log.lines_cut);
    assert_eq!(log.lines.last().map(|l| l.text.as_str()), Some("line 4999"));
    let exact: String = (0..MAX_LINES).map(|i| format!("line {i}\n")).collect();
    assert!(!parse(&exact, false).lines_cut, "exactly the cap is no cut");
}

#[test]
fn a_very_long_line_is_cut_with_an_ellipsis() {
    let long = "x".repeat(MAX_LINE_CHARS + 50);
    let log = parse(&long, false);
    assert_eq!(log.lines[0].text.chars().count(), MAX_LINE_CHARS + 1);
    assert!(log.lines[0].text.ends_with('\u{2026}'));
    let multi = "\u{e4}".repeat(MAX_LINE_CHARS + 5);
    assert_eq!(parse(&multi, false).lines[0].text.chars().count(), MAX_LINE_CHARS + 1, "counted in characters, not bytes");
}

#[test]
fn an_endgroup_without_a_group_does_nothing_and_an_unclosed_group_holds_the_rest() {
    let log = parse("##[endgroup]\nplain\n##[group]Open\nin\nstill in", false);
    assert_eq!(log.lines.len(), 4);
    assert_eq!(log.lines[0].group, None);
    assert_eq!(log.groups[0].lines, 2);
}
