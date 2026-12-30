use std::cell::RefCell;

use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, Cell, Key, Span},
    count,
    view::{Ask, View},
};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::server::Shared;

/// 2026-12-22 13:05 UTC
const NOW: u64 = 1_797_944_700;
const HOST: &str = "pages.test";

struct Server {
    id: ServerId,
    _dir: TempDir,
    sites: Sites,
    keys: Keys,
    is_shared: fn(&str) -> bool,
}

fn server(number: u8) -> Server {
    let dir = TempDir::new("azproxy-number-sync");
    let shared = Shared::new(None);
    *shared.numbers.shelf() = Some(Shelf::open(&dir.path().join("numbers"), [number; 8]).unwrap());
    let sites = Sites::new();
    sites.add(HOST, Arc::new(shared));
    Server { id: ServerId([number; 8]), _dir: dir, sites, keys: Keys::default(), is_shared: |_| true }
}

/// The link to another server: the question goes straight into its answer.
struct Link<'a> {
    from: ServerId,
    to: &'a Server,
    now: u64,
    asked: RefCell<Vec<String>>,
}

impl Other for Link<'_> {
    fn id(&self) -> ServerId {
        self.to.id
    }

    fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String> {
        self.asked.borrow_mut().push(question.to_string());
        let members = Members { own: self.to.id, others: vec![self.from] };
        Ok(reply(&self.to.sites, &self.to.is_shared, &self.to.keys, &members, self.from, &question.split(' ').collect::<Vec<_>>(), self.now))
    }
}

fn pull(from: &Server, to: &Server, now: u64) -> (usize, Vec<String>) {
    let link = Link { from: from.id, to, now, asked: RefCell::default() };
    let fresh = round(&from.sites, &from.is_shared, &from.keys, &Members { own: from.id, others: vec![to.id] }, &link, now).unwrap();
    (fresh, link.asked.into_inner())
}

fn count_at(server: &Server, requests: u64) {
    let (mut book, mut cell, hour) = (Book::default(), Cell::default(), hour_of(NOW));
    cell.count(count::REQUESTS, requests);
    for (span, start) in [(Span::Hour, hour), (Span::Day, day_of(hour))] {
        book.join(&Key { start, span, server: server.id, subject: String::new() }, &cell, 0);
    }
    server.sites.get(HOST).unwrap().numbers.shelf().as_mut().unwrap().put(&book, hour).unwrap();
}

fn requests(server: &Server) -> u64 {
    let ask = Ask::last(1, hour_of(NOW));
    let book = server.sites.get(HOST).unwrap().numbers.shelf().as_ref().unwrap().read(ask.from, ask.to).unwrap();
    View::of(&book, &ask).all.total.get(count::REQUESTS)
}

#[test]
fn both_servers_show_the_sum_and_count_with_one_key() {
    let (a, b) = (server(1), server(2));
    count_at(&a, 10);
    count_at(&b, 20);
    // The second one started a minute later and has no key yet.
    let first = a.keys.today(NOW, true, &mut OsRng).unwrap();
    assert!(b.keys.today(NOW + 60, false, &mut OsRng).is_none());
    assert_eq!(pull(&b, &a, NOW + 60).0, 2);
    assert_eq!(b.keys.today(NOW + 60, false, &mut OsRng), Some(first));
    assert_eq!(pull(&a, &b, NOW + 60).0, 2);
    assert_eq!((requests(&a), requests(&b)), (30, 30));
    // Nothing changed: the keys and the list, and no numbers.
    assert_eq!(pull(&a, &b, NOW + 360), (0, vec!["key".to_string(), "key next".to_string(), "list".to_string()]));
    // In the evening they agree on the next day.
    let evening = NOW + 9 * 3_600;
    let (mine, theirs) = (a.keys.today(evening, true, &mut OsRng), b.keys.today(evening, true, &mut OsRng));
    assert_eq!(mine, theirs);
    assert_ne!(a.keys.told(evening, true), b.keys.told(evening, true));
    pull(&a, &b, evening);
    pull(&b, &a, evening);
    assert!(a.keys.told(evening, true).is_some() && a.keys.told(evening, true) == b.keys.told(evening, true));
}

#[test]
fn a_site_that_is_not_here_is_left_out() {
    let (a, b) = (server(1), server(2));
    count_at(&a, 10);
    count_at(&b, 20);
    a.sites.remove(HOST);
    assert_eq!(pull(&a, &b, NOW).0, 0);
    for server in [&a, &b] {
        assert!(!Folders { sites: &server.sites, is_shared: &|_| true }.with("../etc", &mut |_| ()));
    }
}

/// b has the site from another network. Neither its numbers nor its name go to a, and what a says about a site of that name is not added to it.
#[test]
fn the_numbers_of_a_site_that_is_not_of_the_network_stay_where_they_are() {
    let (a, mut b) = (server(1), server(2));
    count_at(&a, 10);
    count_at(&b, 20);
    b.is_shared = |_| false;
    let (fresh, asked) = pull(&a, &b, NOW);
    assert_eq!((fresh, requests(&a)), (0, 10), "{asked:?}");
    let members = Members { own: b.id, others: vec![a.id] };
    let (_, list) = reply(&b.sites, &b.is_shared, &b.keys, &members, a.id, &["list"], NOW);
    assert!(list.is_empty());
    assert_eq!(reply(&b.sites, &b.is_shared, &b.keys, &members, a.id, &["get", HOST, "0"], NOW), none());
    assert_eq!((pull(&b, &a, NOW).0, requests(&b)), (0, 20));
}
