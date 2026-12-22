use super::{
    book::Book,
    cell::{day_of, Cell, Key, ServerId, Span},
    dice::Dice,
    jobs::{self, date_text, slower, End, Ended, Jobs, Name, Which},
};

/// 2026-12-22 13:00 UTC, a Tuesday.
const NOW: u32 = 499_429;
const TO: u32 = NOW - 13 + 24;

fn name(job: &str) -> Name {
    Name { repository: "acme/shop".to_string(), file: "ci.yml".to_string(), job: job.to_string() }
}

fn passed(run_ms: u64) -> Ended {
    Ended { end: End::Passed, run_ms, wait_ms: None, cpu_ms: None, peak_bytes: None, cache_hits: 0, cache_asks: 0 }
}

/// Adds runs of a job on a machine, `back` days ago.
fn ran(book: &mut Book, job: &str, machine: u8, back: u32, runs: &[Ended]) {
    let mut cell = Cell::default();
    for one in runs {
        jobs::begin(&mut cell);
        jobs::end(&mut cell, one);
    }
    book.name(ServerId([machine; 8]), 1, &format!("box{machine}"));
    let key = Key { start: day_of(NOW) - back * 24, span: Span::Day, server: ServerId([machine; 8]), subject: name(job).subject() };
    book.join(&key, &cell, 0);
}

#[test]
fn a_name_comes_back_from_its_subject() {
    for name in [name("build"), name("test (linux, 1.100)"), Name { repository: String::new(), file: "a b.yml".to_string(), job: "x\ny".to_string() }] {
        let back = Name::of(&name.subject());
        assert_eq!(back.subject(), name.subject());
        assert!(!back.job.is_empty());
    }
    assert_eq!(Name::of(&name("test (linux, 1.100)").subject()), name("test (linux, 1.100)"));
    assert!(name(&"ä".repeat(400)).subject().len() <= 300);
}

#[test]
fn a_run_that_never_ended_is_the_difference() {
    let mut book = Book::default();
    ran(&mut book, "build", 1, 0, &[passed(60_000), Ended { end: End::Failed, ..passed(10_000) }]);
    let mut cell = Cell::default();
    jobs::begin(&mut cell);
    let key = Key { start: day_of(NOW) - 24, span: Span::Day, server: ServerId([1; 8]), subject: name("build").subject() };
    book.join(&key, &cell, 0);
    let found = Jobs::of(&book, &Which::default(), 30, NOW);
    let (which, sum) = &found.jobs[0];
    assert_eq!((which, sum.runs, sum.passed, sum.failed, sum.unfinished()), (&name("build"), 3, 1, 1, 1));
    assert_eq!((sum.run_ms, sum.mean_ms(), sum.cpu_ms, sum.wait_ms, sum.peak_bytes), (70_000, Some(35_000), None, None, None));
    assert_eq!(found.days.len(), 30);
    assert_eq!(found.days.iter().map(|day| day.map(|sum| sum.runs)).collect::<Vec<_>>()[27..], [None, Some(1), Some(2)]);
}

#[test]
fn the_dearest_job_repository_machine_and_week_are_told() {
    let mut book = Book::default();
    let full = Ended { wait_ms: Some(4_000), cpu_ms: Some(90_000), peak_bytes: Some(3 << 30), cache_hits: 3, cache_asks: 4, ..passed(60_000) };
    ran(&mut book, "build", 1, 0, &[full; 2]);
    ran(&mut book, "build", 2, 2, &[Ended { peak_bytes: Some(5 << 30), ..full }]);
    ran(&mut book, "lint", 1, 0, &[passed(500_000)]);
    let found = Jobs::of(&book, &Which::default(), 30, NOW);
    assert_eq!(found.jobs.iter().map(|(name, sum)| (name.job.as_str(), sum.run_ms)).collect::<Vec<_>>(), [("lint", 500_000), ("build", 180_000)]);
    let build = found.jobs[1].1;
    assert_eq!((build.cpu_ms, build.peak_bytes, build.cache_hits, build.cache_asks), (Some(270_000), Some(5 << 30), 9, 12));
    assert!(build.wait_ms.unwrap().abs_diff(4_000) < 1_700);
    assert_eq!(found.machines.iter().map(|(name, sum)| (name.as_str(), sum.runs)).collect::<Vec<_>>(), [("box1", 3), ("box2", 1)]);
    // 22 December 2026 is a Tuesday: two days before is the Sunday of the week before.
    assert_eq!(found.weeks.iter().map(|(week, _, sum)| (date_text(*week), sum.runs)).collect::<Vec<_>>(), [("2026-12-14".to_string(), 1), ("2026-12-21".to_string(), 3)]);
    let only = |which: Which| Jobs::of(&book, &which, 30, NOW).all.runs;
    assert_eq!(only(Which { job: Some("uil".to_string()), ..Which::default() }), 3);
    assert_eq!(only(Which { machine: Some("box2".to_string()), ..Which::default() }), 1);
    assert_eq!(only(Which { repository: Some("acme/shop".to_string()), job: Some("lint".to_string()), machine: Some("box2".to_string()) }), 0);
    assert_eq!(only(Which { repository: Some("acme".to_string()), ..Which::default() }), 0);
}

/// Runs around `mean`, a part `part` apart.
fn around(dice: &mut Dice, mean: f64, part: f64, count: usize) -> Vec<Ended> {
    (0..count).map(|_| passed((mean * (1.0 + part * (dice.below(2_001) as f64 / 1_000.0 - 1.0))) as u64)).collect()
}

#[test]
fn a_job_that_got_slower_is_told_and_one_that_only_varies_is_not() {
    let mut dice = Dice(77);
    let mut book = Book::default();
    for back in 0..35 {
        let is_new = back < 7;
        ran(&mut book, "slower", 1, back, &around(&mut dice, if is_new { 300_000.0 } else { 240_000.0 }, 0.1, 3));
        ran(&mut book, "same", 1, back, &around(&mut dice, 240_000.0, 0.3, 3));
        ran(&mut book, "faster", 1, back, &around(&mut dice, if is_new { 100_000.0 } else { 240_000.0 }, 0.1, 3));
        // Slower by a twentieth, and so steady that it is no chance: not worth a word.
        ran(&mut book, "little", 1, back, &around(&mut dice, if is_new { 252_000.0 } else { 240_000.0 }, 0.001, 3));
    }
    let found = slower(&book, &Which::default(), TO);
    assert_eq!(found.iter().map(|one| one.name.job.as_str()).collect::<Vec<_>>(), ["slower"]);
    let one = &found[0];
    assert_eq!((one.before_runs, one.now_runs, one.machine.as_str()), (84, 21, "box1"));
    assert!(one.before_ms.abs_diff(240_000) < 6_000 && one.now_ms.abs_diff(300_000) < 12_000 && one.noise_ms < 25_000, "{one:?}");
}

/// The promise behind "no chance": jobs that never change must hardly ever be told.
#[test]
fn chance_alone_is_hardly_ever_told() {
    let mut dice = Dice(4_242);
    let mut told = 0;
    for round in 0..40 {
        let mut book = Book::default();
        for job in 0..25 {
            // Every second time a job that runs on four days of a week only.
            for back in (0..35).filter(|back| round % 2 == 0 || back % 7 < 4) {
                // Some fast runs from the cache among slow ones: far from a bell curve, as builds are.
                let runs: Vec<Ended> = (0..2 - round % 2).map(|_| passed(if dice.below(3) == 0 { 30_000 + dice.below(5_000) } else { 200_000 + dice.below(60_000) })).collect();
                ran(&mut book, &format!("job{job}"), 1, back, &runs);
            }
        }
        told += slower(&book, &Which::default(), TO).len();
    }
    assert!(told <= 10, "{told} of 1000 jobs that did not change were told");
}

#[test]
fn what_says_nothing_about_the_speed_is_left_out() {
    let mut book = Book::default();
    let quick_failure = Ended { end: End::Failed, ..passed(900_000) };
    for back in 0..35 {
        let is_new = back < 7;
        // It fails after a long time now: that is not slower.
        ran(&mut book, "failing", 1, back, &if is_new { vec![passed(60_000), quick_failure] } else { vec![passed(60_000)] });
        // It moved from a fast machine to a slow one.
        ran(&mut book, "moved", if is_new { 2 } else { 1 }, back, &[passed(if is_new { 200_000 } else { 60_000 })]);
    }
    // Two runs on one side are too few to say anything.
    ran(&mut book, "rare", 1, 20, &[passed(60_000); 9]);
    ran(&mut book, "rare", 1, 1, &[passed(600_000); 2]);
    assert_eq!(slower(&book, &Which::default(), TO), []);
    ran(&mut book, "rare", 1, 2, &[passed(600_000)]);
    let found = slower(&book, &Which::default(), TO);
    assert_eq!(found.len(), 1, "three runs of the same time are enough: {found:?}");
    assert_eq!((found[0].before_ms, found[0].now_ms), (60_000, 600_000));
}

#[test]
fn the_jobs_come_back_from_json_and_the_csv_has_no_formula() {
    let mut book = Book::default();
    ran(&mut book, "=cmd()", 1, 0, &[passed(60_000); 3]);
    ran(&mut book, "a, b", 1, 9, &[Ended { cpu_ms: Some(5), ..passed(1_000) }]);
    for back in 7..13 {
        ran(&mut book, "=cmd()", 1, back, &[passed(20_000)]);
    }
    let found = Jobs::of(&book, &Which::default(), 30, NOW);
    assert_eq!(found.slower.len(), 1);
    let text = found.to_json().to_string();
    assert_eq!(Jobs::of_json(&serde_json::from_str(&text).unwrap()), Some(found.clone()));
    assert_eq!(Jobs::of_json(&serde_json::json!({ "format": 1 })), None);
    let csv = found.csv();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines[1], "acme/shop,ci.yml,'=cmd(),9,9,0,0,300000,33333,".to_string() + lines[1].rsplit_once("33333,").unwrap().1);
    assert!(lines[2].starts_with("acme/shop,ci.yml,\"a, b\",1,1,0,0,1000,1000,") && lines[2].ends_with(",,5,,0,0"), "{}", lines[2]);
}

#[test]
fn a_book_is_read_as_far_back_as_the_comparison_needs() {
    assert_eq!((TO - Jobs::reach(1, NOW)) / 24, 35);
    assert_eq!((TO - Jobs::reach(90, NOW)) / 24, 90);
}

#[test]
fn two_machines_of_one_name_are_two_rows() {
    let mut book = Book::default();
    for machine in [1u8, 2] {
        ran(&mut book, "build", machine, 0, &[passed(1_000 * u64::from(machine))]);
        book.name(ServerId([machine; 8]), 9, "ubuntu");
    }
    let of = |which: &Which| Jobs::of(&book, which, 7, NOW).machines.iter().map(|(name, sum)| (name.clone(), sum.runs)).collect::<Vec<_>>();
    assert_eq!(of(&Which::default()), [("ubuntu 0202".to_string(), 1), ("ubuntu 0101".to_string(), 1)]);
    assert_eq!(of(&Which { machine: Some("ubuntu".to_string()), ..Which::default() }).len(), 2);
    assert_eq!(of(&Which { machine: Some("ubuntu 0101".to_string()), ..Which::default() }).len(), 1);
}

#[test]
fn a_list_of_weeks_that_is_too_long_loses_repositories_and_no_weeks() {
    let mut book = Book::default();
    for back in (0..364).step_by(7) {
        for repository in 0..12u64 {
            let mut cell = Cell::default();
            jobs::begin(&mut cell);
            jobs::end(&mut cell, &passed(1_000 * (repository + 1)));
            let subject = Name { repository: format!("acme/r{repository:02}"), ..name("build") }.subject();
            book.join(&Key { start: day_of(NOW) - back * 24, span: Span::Day, server: ServerId([1; 8]), subject }, &cell, 0);
        }
    }
    let found = Jobs::of(&book, &Which::default(), 365, NOW);
    let of = |repository: &str| found.weeks.iter().filter(|(_, name, _)| name == repository).count();
    assert_eq!((of("acme/r11"), of("acme/r03"), of("acme/r00")), (52, 52, 0), "the ones that ran longest, each with all of its weeks");
    assert_eq!(found.weeks.iter().map(|(week, ..)| *week).max(), Some(day_of(NOW) - 24), "the Monday of this week");
}
