use std::thread;

use super::*;

const SOON: Duration = Duration::from_secs(20);

/// RED when a job of the site can begin after the copy did, or when the copy begins while one still writes.
#[test]
fn whoever_copies_the_folders_ends_the_jobs_and_waits_for_the_last_one() {
    let works = Arc::new(Works::default());
    let (backup, cron) = (works.begin("backup", Kind::MayBeCut).unwrap(), works.begin("cron", Kind::MayBeCut).unwrap());
    assert!(!backup.is_to_end() && !works.close_at_rest());
    assert!(works.begin("cron", Kind::MayBeCut).is_some(), "a look that found one running closes nothing");
    works.close().unwrap();
    assert!(backup.is_to_end() && cron.is_to_end());
    assert!(works.begin("cron", Kind::MayBeCut).is_none() && works.begin("tables", Kind::RunsThrough).is_none());
    drop(cron);
    assert!(!works.wait_ended(Duration::ZERO), "the backup still writes");
    let ends = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        drop(backup);
    });
    assert!(works.wait_ended(SOON));
    ends.join().unwrap();
    works.open();
    assert!(works.begin("cron", Kind::MayBeCut).is_some(), "the copy failed, and the site goes on");
}

/// RED when a job that changes the tables is cut in the middle, or when the refusal keeps the next job from its work.
#[test]
fn a_change_of_the_tables_runs_through_and_the_copy_waits_for_another_call() {
    let works = Arc::new(Works::default());
    let (cron, tables) = (works.begin("cron", Kind::MayBeCut).unwrap(), works.begin("tables", Kind::RunsThrough).unwrap());
    assert_eq!(works.close(), Err("tables".to_string()));
    assert!(!cron.is_to_end() && !tables.is_to_end());
    assert!(works.begin("snapshot", Kind::RunsThrough).is_some());
    drop((cron, tables));
    assert!(works.wait_ended(Duration::ZERO) && works.close_at_rest());
    assert!(works.begin("cron", Kind::MayBeCut).is_none());
}
