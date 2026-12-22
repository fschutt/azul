use std::{collections::HashSet, sync::Arc, thread};

use azlin_metrics::tally::count::{self, crowds, times};
use zeroize::Zeroizing;

use super::*;

static AGENT: &str = "Mozilla/5.0 Firefox/146.0";

fn key(byte: u8) -> Arc<SiteKey> {
    Arc::new(SiteKey { key: Zeroizing::new([byte; 32]), mark: [byte; 8] })
}

fn page(address: &str, path: &'static str) -> Done<'static> {
    Done { address: Some(address.parse().unwrap()), agent: AGENT, referrer: "https://news.example/a?b", host: "blog.example", path, get: true, status: 200, kind: Some("text/html"), bytes: 1_000, micros: 90, made: Made::Before }
}

fn count_of(drained: &Drained, id: Id) -> u64 {
    drained.counts.iter().find(|(have, _)| *have == id).map_or(0, |(_, count)| *count)
}

#[test]
fn workers_that_count_at_the_same_time_lose_nothing() {
    let counting = Counting::new(8);
    counting.set_key(Some(&key(1)));
    let mut sum = 0;
    thread::scope(|scope| {
        let workers: Vec<_> = (0..12usize).map(|worker| {
            let counting = &counting;
            scope.spawn(move || {
                for at in 0..2_000usize {
                    counting.count(worker, &page(&format!("10.0.{}.{}", worker % 4, at % 250), if at % 2 == 0 { "/" } else { "/b" }));
                }
            })
        }).collect();
        // The sets are emptied while the workers add to them.
        while workers.iter().any(|worker| !worker.is_finished()) {
            sum += count_of(&counting.drain(), count::REQUESTS);
        }
    });
    sum += count_of(&counting.drain(), count::REQUESTS);
    assert_eq!(sum, 24_000);
    let people = counting.crowds().next().unwrap().1.sketch().estimate();
    assert!((950..=1_050).contains(&people), "{people} for 1000 visitors on 12 workers");
    assert!(counting.drain().counts.is_empty());
}

#[test]
fn a_request_goes_into_every_number_it_belongs_to() {
    let counting = Counting::new(1);
    counting.set_key(Some(&key(1)));
    counting.count(0, &page("192.0.2.1", "/a"));
    counting.count(5, &Done { status: 404, ..page("192.0.2.1", "/b") });
    counting.count(0, &Done { status: 503, made: Made::Server, micros: 2_000_000, ..page("192.0.2.2", "/a") });
    counting.count(0, &Done { agent: "curl/8", ..page("192.0.2.3", "/a") });
    counting.count(0, &Done { status: 304, kind: None, bytes: 0, ..page("192.0.2.1", "/a") });
    counting.count(0, &Done { kind: Some("image/png"), address: None, ..page("192.0.2.1", "/a.png") });
    counting.lane(0).add(count::SIGN_INS, 2);
    counting.lane(0).add(9_999, 2);
    counting.lane(0).time(times::SQL, 300);
    let drained = counting.drain();
    let want = [(count::REQUESTS, 6), (count::BYTES, 5_000), (count::ANSWERED, 3), (count::REDIRECTED, 1), (count::REFUSED, 1), (count::ERRORS, 1), (count::FROM_MEMORY, 5), (count::RENDERED, 1), (count::PAGES, 2), (count::ROBOT_REQUESTS, 1), (count::SIGN_INS, 2)];
    for (id, count) in want {
        assert_eq!(count_of(&drained, id), count, "{id}");
    }
    assert_eq!(drained.counts.len(), want.len());
    assert_eq!(drained.times.iter().map(|(id, hist)| (*id, hist.total())).collect::<Vec<_>>(), [(times::ANSWER, 6), (times::SQL, 1)]);
    assert_eq!(drained.paths.iter().map(|(name, seen)| (name.as_str(), seen.count, seen.faces.len())).collect::<Vec<_>>(), [("/a", 2, 1)]);
    assert_eq!(drained.referrers.iter().map(|(name, seen)| (name.as_str(), seen.count)).collect::<Vec<_>>(), [("news.example", 2)]);
    let crowd: Vec<(u8, u64)> = counting.crowds().map(|(kind, registers)| (kind, registers.sketch().estimate())).collect();
    assert_eq!(crowd, [(crowds::PEOPLE, 2), (crowds::ROBOTS, 1)]);
}

#[test]
fn without_a_key_requests_are_counted_and_visitors_are_not() {
    let counting = Counting::new(2);
    counting.count(0, &page("192.0.2.1", "/a"));
    assert!(counting.crowds().all(|(_, registers)| registers.sketch().is_empty()));
    let drained = counting.drain();
    assert_eq!((count_of(&drained, count::REQUESTS), count_of(&drained, count::PAGES)), (1, 1));
    assert_eq!(drained.paths[0].1.faces.len(), 0);
}

#[test]
fn a_new_key_gives_the_same_visitor_another_mark_at_once() {
    let counting = Counting::new(1);
    let marks = |byte: u8| {
        counting.set_key(Some(&key(byte)));
        counting.clear();
        counting.count(0, &page("192.0.2.1", "/a"));
        counting.crowds().next().unwrap().1.sketch()
    };
    let (one, two) = (marks(1), marks(2));
    assert_ne!(one, two, "the hash of the old key was not remembered");
    assert_eq!(one, marks(1));
}

#[test]
fn a_flood_of_names_takes_no_more_room() {
    let counting = Counting::new(1);
    for at in 0..5_000 {
        let path = format!("/{at}");
        let done = page("192.0.2.1", "/");
        counting.count(0, &Done { path: &path, ..done });
    }
    let drained = counting.drain();
    assert_eq!((drained.paths.len(), count_of(&drained, count::PAGES)), (256, 5_000));
}

#[test]
fn threads_get_different_numbers() {
    let numbers: HashSet<usize> = (0..64).map(|_| thread::spawn(|| (lane_here(), lane_here())).join().unwrap()).map(|(one, two)| { assert_eq!(one, two); one % 16 }).collect();
    assert!(numbers.len() >= 10, "{}", numbers.len());
}
