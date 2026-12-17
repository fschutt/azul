use std::{path::Path, sync::mpsc, thread};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::job::{Spec, State, Status};

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("logs-{name}-{}-{}", std::process::id(), now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A job whose log is `text`, ended or not.
fn job_with(store: &Store, text: &str, status: Status) -> Job {
    let job = store.create(&Spec::default()).unwrap();
    fs::write(job.log_path(), text).unwrap();
    job.write_state(&State::new(status)).unwrap();
    job
}

fn shown(job: &Job, options: &Options) -> String {
    let mut out = Vec::new();
    show(job, options, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn the_flags_of_logs_are_the_ones_of_kubectl() {
    let (code, options) = parse(&words(&["abc-defg-hjk"])).unwrap();
    assert_eq!((code.as_str(), &options), ("abc-defg-hjk", &Options::default()));
    assert!(options.plain());
    let (_, options) = parse(&words(&["-f", "abc-defg-hjk", "--tail", "5", "--since", "10m", "--timestamps"])).unwrap();
    assert_eq!(options, Options { follow: true, tail: Some(5), since_ms: Some(600_000), timestamps: true });
    let (_, options) = parse(&words(&["abc-defg-hjk", "--follow", "--tail=3", "--since=90s"])).unwrap();
    assert_eq!((options.follow, options.tail, options.since_ms), (true, Some(3), Some(90_000)));
    assert!(!options.plain());
}

#[test]
fn a_wrong_flag_says_what_to_type() {
    assert!(parse(&[]).unwrap_err().contains("which job"));
    assert!(parse(&words(&["-f"])).unwrap_err().contains("which job"));
    assert!(parse(&words(&["abc-defg-hjk", "-n", "5"])).unwrap_err().contains("-n is not an option of azci logs. Use --tail N"));
    assert!(parse(&words(&["abc-defg-hjk", "--tail"])).unwrap_err().contains("--tail needs a value"));
    assert!(parse(&words(&["abc-defg-hjk", "--tail", "many"])).unwrap_err().contains("not a number of lines"));
    assert!(parse(&words(&["abc-defg-hjk", "--since", "soon"])).unwrap_err().contains("is not a time"));
    assert!(parse(&words(&["abc-defg-hjk", "--color"])).unwrap_err().contains("unknown option --color"));
    assert!(parse(&words(&["abc-defg-hjk", "bcd-efgh-jkm"])).unwrap_err().contains("one job at a time"));
    assert!(parse(&words(&["abc-defg-hjk", "--tail"])).unwrap_err().contains(USAGE));
}

#[test]
fn a_time_is_seconds_minutes_hours_or_days() {
    assert_eq!(parse_since("90s"), Ok(90_000));
    assert_eq!(parse_since("30m"), Ok(1_800_000));
    assert_eq!(parse_since("2h"), Ok(7_200_000));
    assert_eq!(parse_since("1d"), Ok(86_400_000));
    assert_eq!(parse_since("45"), Ok(45_000));
    for bad in ["", "m", "1.5h", "-5s", "ten", "3w"] {
        assert!(parse_since(bad).unwrap_err().contains("is not a time"), "{bad}");
    }
    // a huge number does not overflow
    assert_eq!(parse_since("18446744073709551615d"), Ok(u64::MAX));
}

#[test]
fn a_line_is_as_old_as_the_first_note_that_saw_it() {
    let log = b"one\ntwo\nthree\npart";
    let marks = [(4, 1_000), (8, 2_000), (14, 3_000)];
    let lines = lines_of(log, 0, &marks, 9_000);
    let seen: Vec<(String, u64)> = lines.iter().map(|l| (String::from_utf8(l.text.clone()).unwrap(), l.at_ms)).collect();
    assert_eq!(seen, [("one".to_string(), 1_000), ("two".to_string(), 2_000), ("three".to_string(), 3_000), ("part".to_string(), 9_000)]);
    // the end of a log that was cut at 4 bytes: the offsets are those of the file
    let lines = lines_of(&log[4..], 4, &marks, 9_000);
    assert_eq!(lines.iter().map(|l| l.at_ms).collect::<Vec<_>>(), [2_000, 3_000, 9_000]);
    // a carriage return is not part of a line
    assert_eq!(lines_of(b"a\r\n", 0, &[], 1)[0].text, b"a");
    assert!(lines_of(b"", 0, &[], 1).is_empty());
}

#[test]
fn since_and_tail_pick_the_lines_and_a_timestamp_goes_before_each() {
    let lines = lines_of(b"a\nb\nc\nd\n", 0, &[(2, 1_000), (4, 50_000), (8, 99_000)], 0);
    let only = |options: &Options, now: u64| -> Vec<String> { pick(lines.clone(), options, now).iter().map(|l| String::from_utf8(l.text.clone()).unwrap()).collect() };
    assert_eq!(only(&Options::default(), 100_000), ["a", "b", "c", "d"]);
    assert_eq!(only(&Options { tail: Some(2), ..Options::default() }, 100_000), ["c", "d"]);
    assert_eq!(only(&Options { tail: Some(0), ..Options::default() }, 100_000), Vec::<String>::new());
    assert_eq!(only(&Options { tail: Some(99), ..Options::default() }, 100_000), ["a", "b", "c", "d"]);
    // the last 60 seconds of a log whose lines are 99, 50 and 1 seconds old
    assert_eq!(only(&Options { since_ms: Some(60_000), ..Options::default() }, 100_000), ["b", "c", "d"]);
    assert_eq!(only(&Options { since_ms: Some(60_000), tail: Some(1), ..Options::default() }, 100_000), ["d"]);
    assert_eq!(render(&lines[0], false), b"a\n");
    assert_eq!(render(&lines[0], true), b"1970-01-01T00:00:01Z a\n");
}

#[test]
fn the_log_of_a_job_is_shown_whole_by_last_lines_or_since_a_time() {
    let store = store("show");
    let job = job_with(&store, "one\ntwo\nthree\n", Status::Passed);
    assert_eq!(shown(&job, &Options::default()), "one\ntwo\nthree\n");
    assert_eq!(shown(&job, &Options { tail: Some(2), ..Options::default() }), "two\nthree\n");
    // the supervisor saw the first two lines a minute ago and the last now
    let now = now_ms();
    fs::write(job.dir.join("log.times"), format!("8 {}\n14 {now}\n", now - 60_000)).unwrap();
    assert_eq!(shown(&job, &Options { since_ms: Some(30_000), ..Options::default() }), "three\n");
    let text = shown(&job, &Options { timestamps: true, tail: Some(1), ..Options::default() });
    assert!(text.ends_with(" three\n") && text.len() == "1970-01-01T00:00:00Z three\n".len(), "{text}");
    let empty = job_with(&store, "", Status::Passed);
    assert_eq!(shown(&empty, &Options::default()), "");
}

#[test]
fn a_followed_log_ends_when_the_job_has_ended_and_shows_what_came_meanwhile() {
    let store = store("follow");
    let job = job_with(&store, "first\npart", Status::Running);
    let (tx, rx) = mpsc::channel();
    let writer = job.clone();
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        fs::OpenOptions::new().append(true).open(writer.log_path()).unwrap().write_all(b"ial\nsecond\nlast without a newline").unwrap();
        thread::sleep(Duration::from_millis(500));
        writer.write_state(&State::new(Status::Passed)).unwrap();
        tx.send(()).unwrap();
    });
    let text = shown(&job, &Options { follow: true, ..Options::default() });
    rx.recv().unwrap();
    handle.join().unwrap();
    // a line that was half written when the follow began is shown whole, once
    assert_eq!(text, "first\npartial\nsecond\nlast without a newline\n");
}

#[test]
fn follow_with_tail_starts_with_the_end_of_the_log() {
    let store = store("follow-tail");
    let job = job_with(&store, "a\nb\nc\n", Status::Passed);
    assert_eq!(shown(&job, &Options { follow: true, tail: Some(1), ..Options::default() }), "c\n");
}

#[test]
fn logs_takes_a_code_and_refuses_what_is_not_one() {
    let store = store("command");
    let job = job_with(&store, "x\ny\n", Status::Passed);
    assert_eq!(command(&store, &words(&[&job.code.to_string(), "--tail", "1"])), Ok(0));
    assert!(command(&store, &words(&["7"])).unwrap_err().contains("is not a job code. A job code looks like abc-defg-hij"));
    assert!(command(&store, &words(&["zzz-zzzz-zzz"])).unwrap_err().contains("there is no job"));
}
