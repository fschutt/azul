use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, Cell, Key, ServerId, Span},
    jobs::{self, End, Ended, Name},
};

use super::*;

/// 2026-12-22 13:00 UTC
const NOW: u32 = 499_429;

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn the_flags_are_read_and_a_wrong_one_is_told() {
    let options = parse(&args("--days 90 --repo acme/shop --job build --machine box --by week")).unwrap();
    assert_eq!((options.days, options.by, options.json), (90, By::Week, false));
    assert_eq!(options.which, Which { repository: Some("acme/shop".to_string()), job: Some("build".to_string()), machine: Some("box".to_string()) });
    assert_eq!(parse(&[]).unwrap().days, 30);
    for wrong in ["--days 0", "--days 9999", "--days", "--by year", "--json --csv", "build"] {
        assert!(parse(&args(wrong)).is_err(), "{wrong}");
    }
}

#[test]
fn times_are_written_as_a_person_reads_them() {
    assert_eq!([time(950), time(59_900), time(60_000), time(185_000), time(3_600_000), time(45_600_000)], ["0.9 s", "59.9 s", "1 min 00 s", "3 min 05 s", "1 h 00 min", "12 h 40 min"]);
}

fn sample() -> Jobs {
    let mut book = Book::default();
    let machine = ServerId([1; 8]);
    book.name(machine, 1, "box");
    for back in 0..30u32 {
        for (job, minutes) in [("build", if back < 7 { 6 } else { 4 }), ("lint", 1)] {
            let mut cell = Cell::default();
            for _ in 0..2 {
                jobs::begin(&mut cell);
                jobs::end(&mut cell, &Ended { end: End::Passed, run_ms: minutes * 60_000, wait_ms: Some(2_000), cpu_ms: Some(minutes * 200_000), peak_bytes: Some(2 << 30), cache_hits: 1, cache_asks: 2 });
            }
            let name = Name { repository: "acme/shop".to_string(), file: "ci.yml".to_string(), job: job.to_string() };
            book.join(&Key { start: day_of(NOW) - back * 24, span: Span::Day, server: machine, subject: name.subject() }, &cell, 0);
        }
    }
    Jobs::of(&book, &Which::default(), 30, NOW)
}

#[test]
fn the_table_has_the_dearest_job_first_and_names_the_one_that_got_slower() {
    let found = sample();
    let text = text(&found, By::Job);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "jobs from 2026-11-23 to 2026-12-22 (UTC): 120 runs, 5 h 28 min");
    assert!(lines[1].trim_start().starts_with("JOB") && lines[1].contains("NOT ENDED"));
    assert!(lines[2].contains("acme/shop ci.yml build") && lines[2].contains("4 h 28 min") && lines[2].contains("60/120"), "{}", lines[2]);
    assert!(lines[3].contains("acme/shop ci.yml lint"));
    assert_eq!(lines[4], "slower in the last 7 days than in the 28 before:");
    assert!(lines[5].starts_with("  acme/shop ci.yml build on box: 4 min 00 s -> 6 min 00 s (+50 %, chance makes 0."), "{}", lines[5]);
    assert!(lines[1..4].iter().all(|line| line.chars().count() == lines[1].chars().count()), "the columns stand under each other");
}

#[test]
fn the_other_rows_are_repositories_machines_and_weeks() {
    let found = sample();
    assert!(text(&found, By::Machine).lines().nth(2).unwrap().starts_with("  box "));
    assert!(text(&found, By::Repository).lines().nth(2).unwrap().starts_with("  acme/shop "));
    let weeks = text(&found, By::Week);
    assert!(weeks.contains("  2026-11-23 acme/shop") && weeks.contains("  2026-12-21 acme/shop"), "{weeks}");
    let none = Jobs::of(&Book::default(), &Which::default(), 30, NOW);
    assert_eq!(text(&none, By::Job), "jobs from 2026-11-23 to 2026-12-22 (UTC): 0 runs, 0.0 s");
}
