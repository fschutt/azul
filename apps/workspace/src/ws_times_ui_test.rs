use super::*;

#[test]
fn times_are_written_in_two_units() {
    assert_eq!([0, 4_250, 185_000, 45_600_000].map(long_text), ["0.0 s", "4.2 s", "3 min 05 s", "12 h 40 min"]);
}

#[test]
fn a_week_without_a_run_is_a_week_with_no_hours() {
    let jobs = crate::ws_times::sample(90, 1_797_944_700);
    let lines = week_lines(&jobs);
    assert_eq!(lines.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["acme/shop", "acme/site"]);
    let steps: Vec<u64> = lines[0].1.windows(2).map(|two| two[1].0 - two[0].0).collect();
    assert!(steps.iter().all(|step| *step == 7 * 86_400) && steps.len() >= 12, "{steps:?}");
    assert_eq!(day_line(&jobs).len(), 90);
    assert_eq!(week_lines(&Jobs::default()), []);
}

#[test]
fn a_bar_is_a_part_of_the_first() {
    let _words = crate::l10n::in_english();
    let jobs = crate::ws_times::sample(30, 1_797_944_700);
    let rows = longest(jobs.jobs.iter().map(|(name, sum)| (name_text(name), sum)));
    assert!((rows[0].part - 1.0).abs() < 1e-9 && rows.windows(2).all(|two| two[0].part >= two[1].part));
    assert!(rows[0].name.starts_with("acme/shop \u{b7} "));
}
