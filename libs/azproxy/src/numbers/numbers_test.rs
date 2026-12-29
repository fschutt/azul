use azlin_metrics::tally::{count, view::{Ask, View}};
use azul_crypto::rng::OsRng;

use super::{key::Seed, *};

/// 2026-12-22 23:59:50 UTC, ten seconds before midnight.
const NOW: u64 = 1_797_983_990;
const SERVER: ServerId = ServerId([7; 8]);

fn done(address: &str, path: &'static str) -> Done<'static> {
    Done { address: Some(address.parse().unwrap()), agent: "Mozilla/5.0 Firefox/146.0", referrer: "", host: "blog.example", path, get: true, status: 200, kind: Some("text/html"), bytes: 10, micros: 100, made: Made::Before }
}

fn fresh(now: u64) -> Seed {
    Seed::fresh(now, key::day_number(now), &mut OsRng).unwrap()
}

fn key(seed: &Seed) -> SiteKey {
    seed.site_key("blog.example").unwrap()
}

fn cell<'a>(book: &'a Book, span: Span, start: u32) -> &'a Cell {
    &book.cells[&Key { start, span, server: SERVER, subject: String::new() }].cell
}

fn people(cell: &Cell) -> Vec<u64> {
    cell.sketches.iter().filter(|((kind, _), _)| *kind == crowds::PEOPLE).map(|(_, sketch)| sketch.estimate()).collect()
}

#[test]
fn an_hour_and_a_day_end_at_midnight_and_the_visitor_is_a_new_one() {
    let (seed, tomorrow) = (fresh(NOW), fresh(NOW + 10));
    let meter = Meter::default();
    let hour = hour_of(NOW);
    meter.fold(NOW, 1, Some(&key(&seed)));
    for _ in 0..3 {
        meter.count(0, &done("192.0.2.1", "/a"));
    }
    meter.count(1, &done("192.0.2.2", "/a"));
    // The first second of the next day: what was counted until now belongs to the day before.
    let after = NOW + 10;
    meter.fold(after, 10, Some(&key(&tomorrow)));
    meter.count(0, &done("192.0.2.1", "/a"));
    meter.fold(after + 1, 1, Some(&key(&tomorrow)));
    let book = meter.book(SERVER);
    assert_eq!(book.cells.len(), 4);
    let (old_hour, old_day) = (cell(&book, Span::Hour, hour), cell(&book, Span::Day, day_of(hour)));
    assert_eq!((old_hour.get(count::REQUESTS), old_day.get(count::REQUESTS), old_day.get(count::UP_SECONDS)), (4, 4, 11));
    assert_eq!((people(old_day), old_hour.sketches.len()), (vec![2], 0));
    let (new_hour, new_day) = (cell(&book, Span::Hour, hour + 1), cell(&book, Span::Day, day_of(hour) + 24));
    assert_eq!((new_hour.get(count::REQUESTS), new_day.get(count::REQUESTS), people(new_day)), (1, 1, vec![1]));
    // Nothing links the two days.
    assert_ne!(old_day.sketches.keys().next(), new_day.sketches.keys().next());
    let one_day = meter.state();
    assert_eq!(one_day, (1, true));
    meter.written(hour + 1);
    assert_eq!(meter.state(), (1, false));
    assert_eq!(meter.book(SERVER).cells.len(), 2);
}

#[test]
fn a_restart_goes_on_and_counts_nobody_twice() {
    let now = NOW - 7_200;
    let first = Meter::default();
    let today = key(&fresh(now));
    first.fold(now, 1, Some(&today));
    for last in 1..=20 {
        first.count(last, &done(&format!("192.0.2.{last}"), "/a"));
    }
    first.fold(now + 1, 1, Some(&today));
    let book = first.book(SERVER);
    let second = Meter::default();
    second.resume(&book, SERVER, now + 2);
    second.fold(now + 2, 1, Some(&today));
    for last in 11..=25 {
        second.count(last, &done(&format!("192.0.2.{last}"), "/a"));
    }
    second.fold(now + 3, 1, Some(&today));
    let day = day_of(hour_of(now));
    let after = second.book(SERVER);
    // The number of visitors is an estimate that depends on the key: now and then two of the 25 share a place, and it says 24. So it is compared with
    // the one of a meter that saw the same 25 without a restart.
    let whole = Meter::default();
    whole.fold(now, 1, Some(&today));
    for last in 1..=25 {
        whole.count(last, &done(&format!("192.0.2.{last}"), "/a"));
    }
    whole.fold(now + 1, 1, Some(&today));
    let everybody = people(cell(&whole.book(SERVER), Span::Day, day));
    assert!((20..=25).contains(&everybody[0]), "{everybody:?}");
    assert_eq!(cell(&after, Span::Day, day).get(count::REQUESTS), 35);
    assert_eq!(cell(&after, Span::Hour, hour_of(now)).get(count::REQUESTS), 35);
    assert_eq!(people(cell(&after, Span::Day, day)), everybody);
    assert_eq!(cell(&after, Span::Day, day).tops[&names::PATHS].items[0].count, 35);
    // A copy that was written before is no more than the one after it.
    let mut joined = after.clone();
    book.cells.iter().for_each(|(key, entry)| { joined.join(key, &entry.cell, 0); });
    assert_eq!(joined, after);
    // A machine that started again has lost the key: the visitors who come back count again, and only they.
    let third = Meter::default();
    let other = fresh(now);
    third.resume(&after, SERVER, now + 4);
    third.fold(now + 4, 1, Some(&key(&other)));
    third.count(0, &done("192.0.2.1", "/a"));
    third.fold(now + 5, 1, Some(&key(&other)));
    let mut found = people(cell(&third.book(SERVER), Span::Day, day));
    found.sort_unstable();
    assert_eq!(found, [1, everybody[0]]);
}

#[test]
fn a_clock_that_is_set_back_opens_no_hour_twice() {
    let meter = Meter::default();
    let now = NOW - 7_200;
    meter.fold(now, 1, None);
    meter.count(0, &done("192.0.2.1", "/a"));
    meter.fold(now - 3_600, 1, None);
    meter.count(0, &done("192.0.2.1", "/a"));
    meter.fold(now + 1, 1, None);
    let book = meter.book(SERVER);
    assert_eq!((book.cells.len(), cell(&book, Span::Hour, hour_of(now)).get(count::REQUESTS)), (2, 2));
    assert!(!meter.is_ahead(now - 3_600));
    meter.fold(now + 90 * 86_400, 1, None);
    assert!(meter.is_ahead(now + 5));
    meter.resume(&book, SERVER, now + 5);
    meter.fold(now + 6, 1, None);
    assert!(!meter.is_ahead(now + 6));
    assert_eq!(cell(&meter.book(SERVER), Span::Hour, hour_of(now)).get(count::REQUESTS), 2);
}

#[test]
fn a_disk_that_takes_nothing_for_days_costs_no_more_memory() {
    let meter = Meter::default();
    for hour in 0..400 {
        meter.count(0, &done("192.0.2.1", "/a"));
        meter.fold(NOW + hour * 3_600, 1, None);
    }
    assert!(meter.book(SERVER).cells.len() <= MOST_WAITING + 2);
}

#[test]
fn sockets_are_counted_and_the_most_that_were_open() {
    let meter = Meter::default();
    meter.fold(NOW, 1, None);
    let held: Vec<Socket<'_>> = (0..5).map(|at| meter.socket(at)).collect();
    drop(held);
    let one = meter.socket(0);
    meter.fold(NOW + 1, 1, None);
    meter.fold(NOW + 2, 1, None);
    let book = meter.book(SERVER);
    let hour = cell(&book, Span::Hour, hour_of(NOW));
    assert_eq!((hour.get(count::SOCKETS), hour.get(count::MOST_SOCKETS)), (6, 5));
    drop(one);
}

#[test]
fn a_page_that_one_person_opened_has_no_name_in_the_book() {
    let meter = Meter::default();
    let now = NOW - 7_200;
    let today = key(&fresh(now));
    meter.fold(now, 1, Some(&today));
    for _ in 0..50 {
        meter.count(0, &done("192.0.2.1", "/for/one-person"));
    }
    for last in 1..=3 {
        meter.count(last, &done(&format!("192.0.2.{last}"), "/a"));
    }
    meter.fold(now + 1, 1, Some(&today));
    let bytes = meter.book(SERVER).to_bytes();
    assert!(!bytes.windows(10).any(|part| part == b"one-person"));
    let view = View::of(&Book::of_bytes(&bytes).unwrap(), &Ask::last(1, hour_of(now)));
    let paths = &view.names[&names::PATHS];
    assert_eq!((paths.seen, paths.best.len(), paths.best[0].name.as_str(), paths.best[0].count), (53, 1, "/a", 3));
}

/// The file is written every minute, and a backup may keep each state of it.
#[test]
fn two_states_of_a_day_do_not_tell_what_one_visitor_did_in_between() {
    let meter = Meter::default();
    let now = NOW - 7_200;
    let today = key(&fresh(now));
    let state = |after: u64| {
        meter.fold(now + after, 1, Some(&today));
        let book = meter.book(SERVER);
        let day = cell(&book, Span::Day, day_of(hour_of(now))).clone();
        (day.tops.get(&names::PATHS).map(|list| list.items.iter().map(|item| (item.name.clone(), item.count)).collect::<Vec<_>>()).unwrap_or_default(), day.get(count::BYTES))
    };
    state(0);
    // One computer with as many browsers as it likes is one, and does not learn that somebody else was there.
    for agent in ["Mozilla/5.0 one", "Mozilla/5.0 two", "Mozilla/5.0 three"] {
        meter.count(0, &Done { agent, ..done("203.0.113.9", "/for/one-person") });
    }
    meter.count(0, &done("192.0.2.1", "/for/one-person"));
    assert_eq!(state(1), (vec![], 0), "nor by the size of the page");
    for last in 1..=3 {
        meter.count(0, &done(&format!("192.0.2.{last}"), "/a"));
    }
    let before = state(2);
    assert_eq!(before.0, [("/a".to_string(), 3)]);
    for last in [77, 77, 78] {
        meter.count(0, &done(&format!("192.0.2.{last}"), "/a"));
        assert_eq!(state(3), before);
    }
    meter.count(0, &done("192.0.2.79", "/a"));
    assert_eq!(state(4).0, [("/a".to_string(), 7)], "with the third one more all of them are counted");
    meter.count(0, &Done { bytes: 3 * BYTES_STEP, ..done("192.0.2.80", "/b") });
    assert_eq!(state(5).1, 3 * BYTES_STEP);
}
