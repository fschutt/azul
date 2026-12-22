use super::{
    book::Book,
    book_test::key,
    cell::{day_of, Cell, Span},
    count::{self, crowds, names, times},
    sketch::mark,
    top::Counter,
    view::{Ask, View, What, ROWS},
    ServerId,
};

const NOW: u32 = 499_429;

fn hour(requests: u64, micros: u64) -> Cell {
    let mut cell = Cell::default();
    cell.count(count::UP_SECONDS, 3_600);
    cell.count(count::REQUESTS, requests);
    if requests > 0 {
        cell.hists.entry(times::ANSWER).or_default().0[super::hist::band(micros)] = requests;
    }
    cell
}

fn sample() -> Book {
    let mut book = Book::default();
    let today = day_of(NOW);
    for (server, name) in [(1u8, "pages-2"), (2, "pages-1")] {
        book.name(ServerId([server; 8]), 1, name);
        // The second server was off from 3 to 5.
        for at in (0..=13u32).filter(|at| server == 1 || !(3..5).contains(at)) {
            if server == 1 && at == 4 {
                continue;
            }
            book.join(&key(server, Span::Hour, today + at, ""), &hour(if at == 7 { 0 } else { 10 * u64::from(server) }, 1_000 * u64::from(server)), 0);
        }
        let mut day = hour(200, 3_000);
        let sketch = day.sketches.entry((crowds::PEOPLE, [7; 8])).or_default();
        (0..50u64 * u64::from(server)).for_each(|one| { sketch.raise(mark(super::dice::Dice(one).next())); });
        let mut paths = Counter::default();
        paths.note("/", 30, &[1, 2, 3]);
        paths.note(if server == 1 { "/a" } else { "=cmd()" }, 7, &[1, 2, 3]);
        day.tops.insert(names::PATHS, paths.list(3));
        book.join(&key(server, Span::Day, today, ""), &day, 0);
    }
    book
}

#[test]
fn an_hour_that_nobody_counted_is_a_gap_and_an_hour_without_visitors_is_a_zero() {
    let view = View::of(&sample(), &Ask::last(1, NOW));
    assert_eq!((view.from, view.to, view.step, view.all.rows.len()), (day_of(NOW), NOW + 1, Span::Hour, 14));
    let requests = |row: &Option<super::view::Row>| row.as_ref().map(|row| (row.servers, row.get(count::REQUESTS)));
    assert_eq!(requests(&view.all.rows[2]), Some((2, 30)));
    assert_eq!(requests(&view.all.rows[3]), Some((1, 10)), "one of two servers: the row says so");
    assert_eq!(requests(&view.all.rows[4]), None);
    assert_eq!(requests(&view.all.rows[7]), Some((2, 0)));
    assert_eq!(view.each.iter().map(|line| line.name.as_str()).collect::<Vec<_>>(), ["pages-1", "pages-2"]);
    assert_eq!(requests(&view.each[0].rows[3]), None);
    assert_eq!(view.all.rows[7].as_ref().unwrap().times.get(&times::ANSWER), None, "no answer has no speed");
}

#[test]
fn visitors_and_names_of_a_view_of_hours_come_from_the_day() {
    let view = View::of(&sample(), &Ask::last(1, NOW));
    let people = view.all.total.crowds[&crowds::PEOPLE];
    assert!((97..=103).contains(&people), "{people}: 50 of the 100 were on both servers");
    assert_eq!(view.each[1].total.crowds[&crowds::PEOPLE], 50);
    assert_eq!(view.all.total.get(count::REQUESTS), 12 * 10 + 11 * 20, "the sum is the one of the rows that are shown");
    let paths = &view.names[&names::PATHS];
    assert_eq!((paths.seen, paths.best[0].name.as_str(), paths.best[0].count), (74, "/", 60));
}

#[test]
fn the_speed_of_two_servers_is_read_from_all_answers() {
    let view = View::of(&sample(), &Ask::last(1, NOW));
    let [half, most] = view.all.rows[0].as_ref().unwrap().times[&times::ANSWER];
    assert!((1_400..2_100).contains(&half) && (1_900..2_100).contains(&most), "{half} {most}");
    let days = View::of(&sample(), &Ask::last(7, NOW));
    assert_eq!((days.step, days.all.rows.len()), (Span::Day, 7));
    assert!(days.all.rows[..6].iter().all(Option::is_none));
    assert_eq!(days.all.rows[6].as_ref().unwrap().get(count::REQUESTS), 400);
}

#[test]
fn a_view_comes_back_from_json() {
    for days in [1, 30] {
        let view = View::of(&sample(), &Ask::last(days, NOW));
        let text = view.to_json().to_string();
        assert_eq!(View::of_json(&serde_json::from_str(&text).unwrap()), Some(view));
    }
    for text in ["{}", "[]", "{\"format\":1,\"from\":0,\"to\":1,\"step\":1,\"all\":{\"name\":\"\",\"rows\":[{\"s\":1,\"c\":{},\"h\":{\"1\":[64,1]},\"v\":{}}]}}", "{\"format\":2}", "{\"format\":1,\"from\":0,\"to\":1,\"step\":5}"] {
        assert_eq!(View::of_json(&serde_json::from_str(text).unwrap()), None, "{text}");
    }
}

#[test]
fn a_csv_has_empty_fields_for_a_gap_and_no_formula() {
    let view = View::of(&sample(), &Ask::last(1, NOW));
    let text = view.csv(&[("requests", What::Count(count::REQUESTS)), ("median_ms", What::Time(times::ANSWER, 0)), ("visitors", What::Crowd(crowds::PEOPLE))]);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "start_utc,server,requests,median_ms,visitors");
    assert!(lines[1].starts_with("2026-12-22T00:00Z,,30,"), "{}", lines[1]);
    assert_eq!(lines[5], "2026-12-22T04:00Z,,,,");
    assert_eq!(lines[8], "2026-12-22T07:00Z,,0,,");
    assert!(lines[15].starts_with("2026-12-22T00:00Z,pages-1,20,"), "{}", lines[15]);
    assert_eq!(lines.len(), 1 + 3 * 14);
    assert_eq!(view.names_csv(names::PATHS, "page"), "page,count,at_most_too_many,at_most_missed\r\n/,60,0,0\r\n/a,7,0,0\r\n'=cmd(),7,0,0\r\n");
}

#[test]
fn a_view_of_one_subject_leaves_the_others_out_and_no_view_is_too_long() {
    let mut book = Book::default();
    for subject in ["shop build", "shop test"] {
        book.join(&key(1, Span::Day, day_of(NOW), subject), &hour(5, 1), 0);
    }
    let ask = |subject: Option<&str>| Ask { subject: subject.map(str::to_string), ..Ask::last(30, NOW) };
    assert_eq!(View::of(&book, &ask(Some("shop test"))).all.total.get(count::REQUESTS), 5);
    assert_eq!(View::of(&book, &ask(None)).all.total.get(count::REQUESTS), 10);
    let view = View::of(&book, &Ask { from: 0, to: u32::MAX, step: Span::Hour, subject: None });
    assert_eq!(view.all.rows.len(), ROWS);
}

/// The view of one server that has only its own numbers.
fn alone(server: u8, now: u32) -> View {
    let mut book = sample();
    book.cells.retain(|key, _| key.server == ServerId([server; 8]));
    View::of(&book, &Ask::last(1, now))
}

#[test]
fn servers_that_do_not_know_each_other_make_one_view() {
    let both = View::joined(&[alone(1, NOW), alone(2, NOW)]).unwrap();
    let known = View::of(&sample(), &Ask::last(1, NOW));
    // The same rows as if one server had the numbers of both, the times too.
    assert_eq!(both.all.rows, known.all.rows);
    assert_eq!(both.each, known.each);
    let without_people = |mut line: super::view::Line| {
        line.total.crowds.clear();
        line
    };
    assert_eq!(without_people(both.all.clone()), without_people(known.all.clone()));
    // Only the visitors are the sum of the servers: 50 and 100, of whom 50 were on both.
    assert_eq!(both.all.total.crowds[&crowds::PEOPLE], both.each.iter().map(|line| line.total.crowds[&crowds::PEOPLE]).sum::<u64>());
    let paths = |view: &View| view.names[&names::PATHS].best.iter().map(|best| (best.name.clone(), best.count)).collect::<Vec<_>>();
    assert_eq!((paths(&both), both.names[&names::PATHS].seen), (paths(&known), 74));
}

#[test]
fn a_server_that_is_in_two_views_counts_once() {
    let known = View::of(&sample(), &Ask::last(1, NOW));
    assert_eq!(View::joined(&[alone(1, NOW), known.clone(), alone(2, NOW)]), Some(known.clone()), "one that knows all is all");
    let mut third = known.clone();
    third.each[0].server = Some(ServerId([3; 8]));
    third.each.truncate(1);
    let joined = View::joined(&[known.clone(), third]).unwrap();
    assert_eq!(joined.each.len(), 3);
    assert_eq!(joined.all.total.get(count::REQUESTS), known.all.total.get(count::REQUESTS) + known.each[0].total.get(count::REQUESTS));
    assert_eq!(View::joined(&[]), None);
}

#[test]
fn a_clock_that_is_an_hour_ahead_moves_no_row() {
    let both = View::joined(&[alone(2, NOW), alone(1, NOW + 1)]).unwrap();
    assert_eq!((both.from, both.to, both.all.rows.len()), (day_of(NOW), NOW + 2, 15));
    assert_eq!(both.all.rows[..14], View::of(&sample(), &Ask::last(1, NOW)).all.rows[..]);
    assert_eq!(both.all.rows[14], None);
}

#[test]
fn a_short_view_says_whose_rows_it_does_not_have() {
    let known = View::of(&sample(), &Ask::last(1, NOW));
    let short = known.shorter();
    assert_eq!((short.each.len(), short.each[0].rows.len(), &short.all, &short.names), (2, 0, &known.all, &known.names));
    assert_eq!(View::of_json(&serde_json::from_str(&short.to_json().to_string()).unwrap()).as_ref(), Some(&short));
    // It knows all servers: it is taken whole.
    assert_eq!(View::joined(&[alone(1, NOW), short.clone(), alone(2, NOW)]), Some(short.clone()));
    // Beside a server it does not know nothing can be put together, and that is said.
    let mut other = alone(1, NOW);
    (other.each[0].server, other.each[0].name) = (Some(ServerId([9; 8])), "pages-9".to_string());
    let joined = View::joined(&[short, other]).unwrap();
    assert_eq!(joined.each.iter().map(|line| line.name.as_str()).collect::<Vec<_>>(), ["pages-9"]);
    assert_eq!(joined.missed, ["pages-1", "pages-2"]);
    let empty = View::of(&Book::default(), &Ask::last(1, NOW));
    assert_eq!(View::joined(&[empty.clone(), empty.clone()]), Some(empty));
}

/// The numbers of the others are always a few minutes old: that is no reason to give up what only a whole view knows.
#[test]
fn a_view_of_all_that_is_some_minutes_behind_is_taken_whole() {
    let known = View::of(&sample(), &Ask::last(1, NOW));
    let mut fresh = alone(1, NOW);
    let up = fresh.each[0].total.get(count::UP_SECONDS);
    fresh.each[0].total.counts.insert(count::UP_SECONDS, up + 600);
    assert_eq!(View::joined(&[fresh.clone(), known.clone()]), Some(known.clone()));
    fresh.each[0].total.counts.insert(count::UP_SECONDS, up + 3_600);
    assert_ne!(View::joined(&[fresh, known.clone()]), Some(known));
}
