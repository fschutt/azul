use azul_storage::testing::TempDir;

use super::*;

fn job(name: &str, last: &str, since: u64, note: &str) -> JobState {
    JobState { name: name.to_string(), end: End::of_word(last), since, note: note.to_string() }
}

#[test]
fn the_rows_are_read_back_as_they_were_written_and_no_rows_are_no_file() {
    let dir = TempDir::new("jobs");
    let file = dir.path().join("jobs.txt");
    let rows = vec![job("backup", "failed", 100, "exit code 1 (of the engine)"), job("odd", "a-new-word", 7, ""), job("cron", "done", 200, "")];
    note_in(&rows, &file).unwrap();
    assert_eq!(load(&file).unwrap(), rows);
    assert_eq!(rows_of(Some(&Value::Array(rows.iter().map(JobState::to_json).collect()))), rows);
    note_in(&[], &file).unwrap();
    assert!(!file.exists());
    note_in(&[], &file).unwrap();
    assert_eq!(load(&file).unwrap(), Vec::new());
    for damaged in ["something else\n", "", "azproxy-jobs 1\njob backup\n", "azproxy-jobs 1\njob backup failed soon -\n"] {
        fs::write(&file, damaged).unwrap();
        assert!(load(&file).is_err(), "{damaged:?} is not a file without jobs");
    }
}

#[test]
fn a_row_of_the_runner_becomes_a_time_and_a_word_nobody_knows_is_a_trouble() {
    let row = JobState::of_runner(&json!({ "name": "backup", "last": "over-time", "note": "over its time\n(ended)", "seconds": 30 }), 1_000).unwrap();
    assert_eq!(row, job("backup", "over-time", 970, "over its time (ended)"));
    assert_eq!(row.end.weight(), Weight::Trouble);
    let odd = JobState::of_runner(&json!({ "name": "backup", "last": "splendid", "note": "", "seconds": 0 }), 1_000).unwrap();
    assert_eq!((odd.end.weight(), odd.sentence().contains("splendid")), (Weight::Trouble, true));
    assert_eq!(JobState::of_runner(&json!({ "name": "two words", "last": "done" }), 1), None);
}

/// A deploy or a restart of the runner begins with jobs that did not run yet: the backup that failed stays named until it ended well.
#[test]
fn a_failure_stays_until_the_job_ran_again_and_ended_well() {
    let failed = vec![job("backup", "failed", 100, "exit code 1"), job("cron", "done", 100, ""), job("gone", "failed", 100, "exit code 2")];
    let anew = after_look(&failed, vec![job("backup", "not-yet", 500, ""), job("cron", "not-yet", 500, "")]);
    assert_eq!(anew, vec![job("backup", "failed", 100, "exit code 1"), job("cron", "not-yet", 500, "")], "a job that the version has no more is gone");
    let again = after_look(&anew, vec![job("backup", "failed", 900, "exit code 7")]);
    assert_eq!(again, vec![job("backup", "failed", 100, "exit code 7")], "it fails since the first time, for the newest reason");
    assert_eq!(after_look(&again, vec![job("backup", "done", 950, "")]), vec![job("backup", "done", 950, "")]);
    assert_eq!(after_look(&again, vec![job("backup", "elsewhere", 950, "")]), vec![job("backup", "elsewhere", 950, "")], "the other server says how it ends");
}

#[test]
fn a_file_with_too_many_jobs_keeps_the_ones_in_trouble() {
    let mut rows: Vec<JobState> = (0..MOST_ROWS).map(|at| job(&format!("job-{at}"), "done", 1, &"x".repeat(MOST_NOTE))).collect();
    rows.push(job("last", "failed", 1, "exit code 1"));
    let text = to_text(&rows);
    assert!(text.len() <= MAX_BYTES);
    assert_eq!(parse(&text).unwrap()[0].name, "last");
}
