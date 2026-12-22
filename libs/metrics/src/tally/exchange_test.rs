use std::{
    cell::{Cell as Slot, RefCell},
    collections::BTreeMap,
    fs,
};

use super::{
    book::Book,
    book_test::key,
    cell::{day_of, Cell, Key, ServerId, Span},
    count,
    exchange::{reply, round, Members, Other, Shelves, MOST_CELLS},
    shelf::Shelf,
    view::{Ask, View},
};
use crate::testdir::TestDir;

/// 2026-12-22 13:00 UTC
const NOW: u32 = 499_429;
const SITE: &str = "pages.test";

struct Server {
    id: ServerId,
    dir: TestDir,
    shelves: RefCell<BTreeMap<String, Shelf>>,
}

impl Shelves for Server {
    fn names(&self) -> Vec<String> {
        self.shelves.borrow().keys().cloned().collect()
    }

    fn with(&self, name: &str, work: &mut dyn FnMut(&mut Shelf)) -> bool {
        self.shelves.borrow_mut().get_mut(name).map(work).is_some()
    }

    fn fits(&self, subject: &str) -> bool {
        subject.is_empty()
    }
}

fn server(number: u8) -> Server {
    let dir = TestDir::new(&format!("exchange-{number}"));
    let shelf = Shelf::open(&dir.join("numbers"), [number; 8]).unwrap();
    Server { id: ServerId([number; 8]), dir, shelves: RefCell::new([(SITE.to_string(), shelf)].into()) }
}

fn members(own: &Server, all: &[&Server]) -> Members {
    Members { own: own.id, others: all.iter().map(|one| one.id).filter(|id| *id != own.id).collect() }
}

/// The connection to another server: the question goes straight into its answer.
struct Link<'a> {
    to: &'a Server,
    from: ServerId,
    members: Members,
    asked: RefCell<Vec<String>>,
    /// The number of questions after which the connection breaks.
    breaks_after: Slot<usize>,
    /// Changes the answer.
    forge: Option<Box<dyn Fn(&str, Vec<u8>) -> Vec<u8> + 'a>>,
}

impl Other for Link<'_> {
    fn id(&self) -> ServerId {
        self.to.id
    }

    fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String> {
        if self.breaks_after.get() == 0 {
            return Err("the link broke".to_string());
        }
        self.breaks_after.set(self.breaks_after.get() - 1);
        self.asked.borrow_mut().push(question.to_string());
        let (first, body) = reply(self.to, &self.members, self.from, &question.split(' ').collect::<Vec<_>>());
        Ok((first, match &self.forge {
            Some(forge) => forge(question, body),
            None => body,
        }))
    }
}

fn link<'a>(from: &Server, to: &'a Server, all: &[&Server]) -> Link<'a> {
    Link { to, from: from.id, members: members(to, all), asked: RefCell::default(), breaks_after: Slot::new(usize::MAX), forge: None }
}

fn pull(from: &Server, to: &Server, all: &[&Server], now: u32) -> usize {
    round(from, &members(from, all), &link(from, to, all), now).unwrap()
}

fn cell(requests: u64) -> Cell {
    let mut cell = Cell::default();
    cell.count(count::REQUESTS, requests);
    cell
}

fn count_at(server: &Server, about: ServerId, now: u32, requests: u64) {
    let mut book = Book::default();
    book.name(about, 1, &format!("web{}", about.0[0]));
    for (span, start) in [(Span::Hour, now), (Span::Day, day_of(now))] {
        book.join(&Key { start, span, server: about, subject: String::new() }, &cell(requests), 0);
    }
    server.with(SITE, &mut |shelf| { shelf.put(&book, now).unwrap(); });
}

/// The requests of each server in the last `days` days, as `server` shows them.
fn shown(server: &Server, days: u32, now: u32) -> Vec<(String, u64)> {
    let ask = Ask::last(days, now);
    let book = server.shelves.borrow()[SITE].read(ask.from, ask.to).unwrap();
    View::of(&book, &ask).each.iter().map(|line| (line.name.clone(), line.total.get(count::REQUESTS))).collect()
}

fn all_of(numbers: &[(&str, u64)]) -> Vec<(String, u64)> {
    numbers.iter().map(|(name, count)| ((*name).to_string(), *count)).collect()
}

#[test]
fn every_server_shows_the_numbers_of_all() {
    let (a, b, c) = (server(1), server(2), server(3));
    let all = [&a, &b, &c];
    for (at, one) in all.iter().enumerate() {
        count_at(one, one.id, NOW, 10 * (at as u64 + 1));
    }
    for one in all {
        for other in all.iter().filter(|other| other.id != one.id) {
            assert_eq!(pull(one, other, &all, NOW), 2);
        }
    }
    for one in all {
        for days in [1, 30] {
            assert_eq!(shown(one, days, NOW), all_of(&[("web1", 10), ("web2", 20), ("web3", 30)]));
        }
    }
    // Nothing changed for A: only the list is asked for, and from B the cells that B got from nobody but itself are not many.
    pull(&a, &b, &all, NOW);
    let quiet = link(&a, &b, &all);
    assert_eq!(round(&a, &members(&a, &all), &quiet, NOW), Ok(0));
    assert_eq!(*quiet.asked.borrow(), ["list"]);
    count_at(&b, b.id, NOW, 25);
    assert_eq!(pull(&a, &b, &all, NOW), 2);
    assert_eq!(shown(&a, 1, NOW)[1].1, 25);
}

#[test]
fn a_server_that_was_away_for_a_week_catches_up() {
    let (a, b) = (server(1), server(2));
    let all = [&a, &b];
    for hour in 0..=7 * 24 {
        count_at(&a, a.id, NOW + hour, 1 + u64::from(hour));
    }
    let now = NOW + 7 * 24;
    assert_eq!(pull(&b, &a, &all, now), 169 + 8);
    assert_eq!(shown(&b, 30, now), shown(&a, 30, now));
    // The turns are lost: everything is asked for again, and nothing changes.
    fs::remove_file(b.dir.join("numbers/peers.txt")).unwrap();
    assert_eq!(pull(&b, &a, &all, now), 0);
}

#[test]
fn a_link_that_breaks_costs_nothing_that_was_taken() {
    let (a, b) = (server(1), server(2));
    let all = [&a, &b];
    count_at(&a, a.id, NOW, 7);
    for questions in 0..2 {
        let broken = link(&b, &a, &all);
        broken.breaks_after.set(questions);
        assert!(round(&b, &members(&b, &all), &broken, NOW).is_err(), "{questions}");
        assert_eq!(shown(&b, 1, NOW), []);
    }
    assert_eq!(pull(&b, &a, &all, NOW), 2);
}

#[test]
fn a_server_that_left_keeps_its_history_on_the_others_and_gives_it_to_a_late_one() {
    let (a, b, late, gone) = (server(1), server(2), server(3), server(9));
    let before = [&a, &b, &gone, &late];
    count_at(&gone, gone.id, NOW, 90);
    pull(&a, &gone, &before, NOW);
    // As long as it is a member, only itself is asked about it.
    assert_eq!(pull(&late, &a, &before, NOW), 0);
    count_at(&a, a.id, NOW, 1);
    // It is no member any more, and A does not know that yet: the late one waits, or it would believe it had asked for everything.
    let all = [&a, &b, &late];
    let ahead = link(&late, &a, &before);
    assert_eq!(round(&late, &members(&late, &all), &ahead, NOW), Ok(0));
    assert_eq!(ahead.asked.borrow().len(), 1);
    assert_eq!(pull(&late, &a, &all, NOW), 4);
    assert_eq!(shown(&late, 1, NOW), all_of(&[("web1", 1), ("web9", 90)]));
}

/// A server that was taken over cannot change what the others counted, also not to a greater number.
#[test]
fn nobody_is_believed_about_a_neighbour_or_about_this_server() {
    let (a, b, liar) = (server(1), server(2), server(3));
    let all = [&a, &b, &liar];
    count_at(&a, a.id, NOW, 10);
    count_at(&b, b.id, NOW, 20);
    count_at(&liar, liar.id, NOW, 1);
    pull(&a, &b, &all, NOW);
    let mut lie = link(&a, &liar, &all);
    lie.forge = Some(Box::new(|question: &str, body: Vec<u8>| {
        if question == "list" {
            return body;
        }
        let mut book = Book::default();
        for about in [1u8, 2, 3, 77] {
            book.name(ServerId([about; 8]), 99, "forged");
            book.join(&key(about, Span::Hour, NOW, ""), &cell(1_000_000), 0);
        }
        book.join(&key(3, Span::Hour, NOW, "not a site"), &cell(5), 0);
        book.to_bytes()
    }));
    assert_eq!(round(&a, &members(&a, &all), &lie, NOW), Ok(2), "its own numbers, and those of a server that is gone");
    let mut numbers = shown(&a, 1, NOW);
    numbers.sort();
    assert_eq!(numbers, all_of(&[("forged", 1_000_000), ("forged", 1_000_000), ("web1", 10), ("web2", 20)]));
}

#[test]
fn an_answer_that_is_none_is_an_error_and_not_a_panic() {
    let (a, b) = (server(1), server(2));
    let all = [&a, &b];
    count_at(&b, b.id, NOW, 20);
    for junk in [&b""[..], b"AZNB", b"pages.test 1 2 3\n\n\xFF", b"pages.test zz 5\npages.test 0202020202020202 x\n../../etc 0202020202020202 7\n"] {
        for at in ["list", "get"] {
            let mut bad = link(&a, &b, &all);
            bad.forge = Some(Box::new(move |question: &str, body: Vec<u8>| if question.starts_with(at) { junk.to_vec() } else { body }));
            let result = round(&a, &members(&a, &all), &bad, NOW);
            // A list may name what is not here, and that is left out. Cells that are none are always an error.
            assert!(if at == "get" { result.is_err() } else { matches!(result, Ok(0) | Err(_)) }, "{at} {junk:?}: {result:?}");
            assert_eq!(shown(&a, 1, NOW), []);
        }
    }
    // After all that the numbers of the other server are here, once.
    pull(&a, &b, &all, NOW);
    assert_eq!(shown(&a, 1, NOW), all_of(&[("web2", 20)]));
    assert_eq!(reply(&b, &members(&b, &all), a.id, &["get", "other.test", "0"]), ("none".to_string(), Vec::new()));
    assert_eq!(reply(&b, &members(&b, &all), a.id, &["get", SITE, "-1"]).0, "none");
    assert_eq!(reply(&b, &members(&b, &all), a.id, &["drop", SITE]).0, "unknown");
}

#[test]
fn a_folder_that_is_new_or_went_back_is_asked_from_its_start() {
    let (a, b) = (server(1), server(2));
    let all = [&a, &b];
    for hour in 0..5 {
        count_at(&b, b.id, NOW + hour, 1);
    }
    let now = NOW + 5;
    pull(&a, &b, &all, now);
    // B lost its folder and counts from one.
    fs::rename(b.dir.join("numbers"), b.dir.join("lost")).unwrap();
    b.shelves.borrow_mut().insert(SITE.to_string(), Shelf::open(&b.dir.join("numbers"), [22; 8]).unwrap());
    count_at(&b, b.id, now, 3);
    assert_eq!(pull(&a, &b, &all, now), 2, "the new hour, and the day that is now the greater one");
    // B is put back from a copy that was made before: the same folder, older turns.
    let saved = b.dir.join("saved");
    fs::create_dir(&saved).unwrap();
    for entry in fs::read_dir(b.dir.join("numbers")).unwrap() {
        let path = entry.unwrap().path();
        fs::copy(&path, saved.join(path.file_name().unwrap())).unwrap();
    }
    for requests in 4..9 {
        count_at(&b, b.id, now, requests);
        pull(&a, &b, &all, now);
    }
    b.shelves.borrow_mut().insert(SITE.to_string(), Shelf::open(&saved, [33; 8]).unwrap());
    count_at(&b, b.id, now + 1, 2);
    assert_eq!(pull(&a, &b, &all, now + 1), 1, "the hour after the copy");
}

#[test]
fn numbers_from_the_future_are_asked_for_again_until_their_time_has_come() {
    let (a, b) = (server(1), server(2));
    let all = [&a, &b];
    for hour in 0..5 {
        count_at(&b, b.id, NOW - 4 + hour, 7);
    }
    // The clock of A is five hours behind for a while.
    assert_eq!(pull(&a, &b, &all, NOW - 5), 3);
    assert_eq!(pull(&a, &b, &all, NOW - 5), 0);
    assert_eq!(pull(&a, &b, &all, NOW), 3);
    assert_eq!(shown(&a, 1, NOW), all_of(&[("web2", 35)]));
}

/// A server that was taken over sends as many cells as it likes, for a folder of jobs.
#[test]
fn nobody_can_fill_the_folder_of_another_one() {
    struct Jobs(Server);
    impl Shelves for Jobs {
        fn names(&self) -> Vec<String> {
            self.0.names()
        }
        fn with(&self, name: &str, work: &mut dyn FnMut(&mut Shelf)) -> bool {
            self.0.with(name, work)
        }
        fn fits(&self, subject: &str) -> bool {
            !subject.is_empty()
        }
    }
    let (a, liar) = (Jobs(server(1)), server(3));
    let all = [&a.0, &liar];
    count_at(&liar, liar.id, NOW, 1);
    let day = |server: u8, job: usize| Key { start: day_of(NOW), span: Span::Day, server: ServerId([server; 8]), subject: format!("job {job}") };
    let mut link = link(&a.0, &liar, &all);
    link.forge = Some(Box::new(move |question: &str, body: Vec<u8>| {
        if question == "list" {
            return body;
        }
        let mut book = Book::default();
        for job in 0..3_000 {
            // As many again of servers that nobody knows.
            for server in [3u8, 50 + (job % 40) as u8] {
                book.join(&day(server, job), &cell(1), 0);
            }
        }
        book.to_bytes()
    }));
    assert_eq!(round(&a, &members(&a.0, &all), &link, NOW), Ok(2 * MOST_CELLS));
    let mut own = Book::default();
    own.join(&day(1, 0), &cell(1), 0);
    a.with(SITE, &mut |shelf| assert_eq!(shelf.put(&own, NOW).unwrap().changed, 1));
    // The same ones again are no news and take no more room.
    fs::remove_file(a.0.dir.join("numbers/peers.txt")).unwrap();
    assert_eq!(round(&a, &members(&a.0, &all), &link, NOW), Ok(0));
}

#[test]
fn a_list_that_names_a_folder_many_times_is_asked_once() {
    let (a, b) = (server(1), server(2));
    let all = [&a, &b];
    count_at(&b, b.id, NOW, 7);
    let mut long = link(&a, &b, &all);
    // A turn that is never got to: each line would be asked for as often as a round allows.
    long.forge = Some(Box::new(|question: &str, body: Vec<u8>| if question == "list" { format!("{SITE} 0202020202020202 999999999999\n").repeat(20).into_bytes() } else { body }));
    assert_eq!(round(&a, &members(&a, &all), &long, NOW), Ok(2));
    assert_eq!(long.asked.borrow().len(), 2);
}

/// The clock here was ten days behind, or far ahead, when some cells came: they were left out as too new or too old.
#[test]
fn after_a_jump_of_the_clock_everything_is_asked_for_again() {
    for wrong in [NOW - 10 * 24, NOW + 400 * 24] {
        let (a, b) = (server(1), server(2));
        let all = [&a, &b];
        count_at(&b, b.id, NOW - 11 * 24, 1);
        count_at(&b, b.id, NOW, 7);
        pull(&a, &b, &all, wrong);
        pull(&a, &b, &all, NOW);
        assert_eq!(shown(&a, 30, NOW), all_of(&[("web2", 8)]), "{wrong}");
    }
}

/// The list of servers changes on the other side between the list of its folders and the page.
#[test]
fn a_page_for_another_list_of_servers_is_not_taken() {
    struct Changing<'a>(Link<'a>, Members);
    impl Other for Changing<'_> {
        fn id(&self) -> ServerId {
            self.0.id()
        }
        fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String> {
            if question == "list" { self.0.ask(question) } else { Ok(reply(self.0.to, &self.1, self.0.from, &question.split(' ').collect::<Vec<_>>())) }
        }
    }
    let (a, b, c) = (server(1), server(2), server(3));
    let all = [&a, &b];
    count_at(&b, b.id, NOW, 7);
    let changing = Changing(link(&a, &b, &all), members(&b, &[&a, &b, &c]));
    assert_eq!(round(&a, &members(&a, &all), &changing, NOW), Ok(0));
    assert_eq!(pull(&a, &b, &all, NOW), 2);
}
