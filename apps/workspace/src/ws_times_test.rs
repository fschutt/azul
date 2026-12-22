use azworkspace_core::site_numbers::tally::cell::Span as Step;

use super::*;

const NOW: u64 = 1_797_944_700;

#[test]
fn the_sample_has_a_job_that_got_slower_and_every_list() {
    let jobs = sample(30, NOW);
    assert_eq!(jobs.days.len(), 30);
    assert_eq!(jobs.machines.len(), 3);
    assert_eq!(jobs.repositories.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["acme/shop", "acme/site"]);
    assert_eq!(jobs.slower.iter().map(|one| one.name.job.as_str()).collect::<Vec<_>>(), ["test"], "{:?}", jobs.slower);
    assert!(jobs.all.failed > 0 && jobs.all.cache_asks > jobs.all.cache_hits);
}

#[test]
fn a_failure_leaves_the_last_numbers_and_another_time_is_another_question() {
    let mut st = TimesUi::default();
    assert!(st.is_due(NOW) && st.shown().is_none() && st.export().is_none());
    st.asked.insert(30, NOW);
    apply(&mut st, Answer { days: 30, result: Ok(sample(30, NOW)) });
    apply(&mut st, Answer { days: 30, result: Err(Words::new("azworkspace-times-failed")) });
    assert!(st.shown().is_some() && st.problem.is_some());
    assert!(!st.is_due(NOW + 59) && st.is_due(NOW + 60));
    let file = st.export().unwrap();
    assert_eq!(file.file, "jobs-30d.csv");
    assert_eq!(file.text.lines().count(), 1 + 7);
    st.days = 7;
    assert!(st.is_due(NOW) && st.shown().is_none());
}

/// The real thing: what azci wrote into its store is what the screen gets, and nothing is made in an empty one.
#[test]
fn the_store_of_azci_is_read_and_not_made() {
    let dir = std::env::temp_dir().join(format!("azws-times-{}-{NOW}", std::process::id()));
    let now = azul_appkit::update::unix_now();
    assert_eq!(AzciTimes(Some(dir.clone())).jobs(7).unwrap().all.runs, 0);
    assert!(!dir.exists(), "a look makes no folder");
    let mut cell = Cell::default();
    jobs::begin(&mut cell);
    let mut book = Book::default();
    book.join(&Key { start: day_of(hour_of(now)), span: Step::Day, server: ServerId([7; 8]), subject: "acme/shop ci.yml test".to_string() }, &cell, 1);
    std::fs::create_dir_all(dir.join("stats")).unwrap();
    azworkspace_core::site_numbers::tally::shelf::Shelf::open(&dir.join("stats"), [7; 8]).unwrap().put(&book, hour_of(now)).unwrap();
    assert_eq!(AzciTimes(Some(dir.clone())).jobs(7).unwrap().all.runs, 1);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(AzciTimes(None).jobs(7).is_err());
}
