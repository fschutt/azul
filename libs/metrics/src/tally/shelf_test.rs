use std::fs;

use super::{
    book::Book,
    book_test::key,
    cell::{day_of, Cell, Key, ServerId, Span},
    count::{self, crowds},
    dice::Dice,
    shelf::{date_of, files_of, hour_of_date, read, read_by, Shelf},
    sketch::mark,
};
use crate::testdir::TestDir;

/// 2026-12-22 13:00 UTC
const NOW: u32 = 499_429;

fn cell(requests: u64) -> Cell {
    let mut cell = Cell::default();
    cell.count(count::REQUESTS, requests);
    cell
}

fn one(key: Key, cell: &Cell) -> Book {
    let mut book = Book::default();
    book.name(key.server, 1, &format!("server-{}", key.server.0[0]));
    book.join(&key, cell, 0);
    book
}

fn requests(book: &Book, key: &Key) -> Option<u64> {
    book.cells.get(key).map(|entry| entry.cell.get(count::REQUESTS))
}

/// How many cells changed.
fn put(shelf: &mut Shelf, book: &Book, now: u32) -> usize {
    shelf.put(book, now).unwrap().changed
}

/// The turn before the first change in the hour `now`.
fn before(now: u32) -> u64 {
    u64::from(now) << 32
}

/// The same cells, whatever the turns are.
fn cells(shelf: &Shelf) -> Vec<(Key, Cell)> {
    shelf.read(0, u32::MAX).unwrap().cells.into_iter().map(|(key, entry)| (key, entry.cell)).collect()
}

#[test]
fn dates_and_hours_go_both_ways() {
    assert_eq!(date_of(NOW), (2026, 12, 22));
    assert_eq!(hour_of_date(1970, 1, 1), Some(0));
    assert_eq!(hour_of_date(2026, 12, 22), Some(day_of(NOW)));
    for (year, month, day) in [(2026, 2, 29), (2026, 13, 1), (2026, 0, 1), (2026, 4, 31), (1969, 12, 31), (2026, 1, 0)] {
        assert_eq!(hour_of_date(year, month, day), None, "{year}-{month}-{day}");
    }
    for day in (0..60_000).step_by(17) {
        let (year, month, of_month) = date_of(day * 24);
        assert_eq!(hour_of_date(year, month, of_month), Some(day * 24));
    }
    assert_eq!(date_of(hour_of_date(2028, 2, 29).unwrap()), (2028, 2, 29));
}

#[test]
fn what_is_put_is_there_after_a_start_and_the_same_again_changes_nothing() {
    let dir = TestDir::new("put");
    let place = dir.join("numbers");
    let hour = key(1, Span::Hour, NOW, "");
    let mut shelf = Shelf::open(&place, [1; 8]).unwrap();
    assert_eq!(put(&mut shelf, &one(hour.clone(), &cell(5)), NOW), 1);
    assert_eq!(put(&mut shelf, &one(hour.clone(), &cell(5)), NOW), 0);
    assert_eq!(put(&mut shelf, &one(hour.clone(), &cell(3)), NOW), 0, "an older copy that comes late");
    assert_eq!(put(&mut shelf, &one(hour.clone(), &cell(8)), NOW), 1);
    let (id, turn) = (shelf.id(), shelf.turn());
    assert_eq!((id, turn), ([1; 8], before(NOW) + 2));
    drop(shelf);
    let shelf = Shelf::open(&place, [9; 8]).unwrap();
    assert_eq!((shelf.id(), shelf.turn()), (id, turn));
    let book = shelf.read(NOW, NOW + 1).unwrap();
    assert_eq!(requests(&book, &hour), Some(8));
    assert_eq!(book.servers[&hour.server].name, "server-1");
    assert_eq!(read(&place, NOW + 1, NOW + 9).unwrap().0.cells.len(), 0);
    assert_eq!(read(&dir.join("nothing"), 0, NOW).unwrap(), (Book::default(), Vec::new()));
}

#[test]
fn hours_go_after_90_days_and_days_after_five_years() {
    let dir = TestDir::new("tidy");
    let mut shelf = Shelf::open(&dir.join("numbers"), [1; 8]).unwrap();
    let day = day_of(NOW);
    let (hours, days) = (key(1, Span::Hour, day + 3, ""), key(1, Span::Day, day, ""));
    shelf.put(&one(hours.clone(), &cell(4)), NOW).unwrap();
    shelf.put(&one(days.clone(), &cell(40)), NOW).unwrap();
    let turn = shelf.turn();
    shelf.tidy(NOW + 90 * 24).unwrap();
    assert_eq!(cells(&shelf).len(), 2, "90 days are kept");
    shelf.tidy(NOW + 91 * 24).unwrap();
    assert_eq!(cells(&shelf), [(days.clone(), cell(40))]);
    assert!(fs::exists(dir.join("numbers/2026-12.azn")).unwrap() && !fs::exists(dir.join("numbers/2026-12-22.azn")).unwrap());
    // A copy that another server hands over later: the hour is not taken again, the day joins the file of the month.
    let later = NOW + 91 * 24;
    assert_eq!(put(&mut shelf, &one(hours, &cell(9)), later), 0);
    assert_eq!(put(&mut shelf, &one(days.clone(), &cell(41)), later), 1);
    assert!(shelf.turn() > turn);
    assert!(!fs::exists(dir.join("numbers/2026-12-22.azn")).unwrap());
    shelf.tidy(NOW + 5 * 366 * 24 + 40 * 24).unwrap();
    assert_eq!(cells(&shelf), []);
    // The files with the greatest turns are gone; the next change still has a greater one.
    let last = shelf.turn();
    drop(shelf);
    assert_eq!(Shelf::open(&dir.join("numbers"), [2; 8]).unwrap().turn(), last);
}

#[test]
fn a_cell_from_the_future_is_not_taken() {
    let dir = TestDir::new("future");
    let mut shelf = Shelf::open(&dir.join("numbers"), [1; 8]).unwrap();
    for (span, start, want) in [(Span::Hour, NOW + 2, 1), (Span::Hour, NOW + 3, 0), (Span::Day, day_of(NOW) + 24, 0), (Span::Day, day_of(NOW) + 1, 0), (Span::Day, u32::MAX - u32::MAX % 24, 0)] {
        assert_eq!(put(&mut shelf, &one(key(1, span, start, ""), &cell(1)), NOW), want, "{start}");
    }
}

#[test]
fn a_damaged_file_is_put_aside_and_the_folder_has_a_new_id() {
    let dir = TestDir::new("damaged");
    let place = dir.join("numbers");
    let mut shelf = Shelf::open(&place, [1; 8]).unwrap();
    shelf.put(&one(key(1, Span::Hour, NOW, ""), &cell(5)), NOW).unwrap();
    let file = place.join("2026-12-22.azn");
    let mut bytes = fs::read(&file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&file, &bytes).unwrap();
    // The other servers have to ask for everything again, and this one asks them.
    assert_eq!(put(&mut shelf, &one(key(1, Span::Hour, NOW, ""), &cell(6)), NOW), 1);
    assert_ne!(shelf.id(), [1; 8]);
    assert_eq!(shelf.take_notes().len(), 1);
    assert_eq!(shelf.take_notes().len(), 0);
    assert_eq!(cells(&shelf), [(key(1, Span::Hour, NOW, ""), cell(6))]);
    assert!(fs::exists(place.join("2026-12-22.broken-0")).unwrap());
    // Damage that a start sees.
    let id = shelf.id();
    drop(shelf);
    fs::write(&file, b"nothing").unwrap();
    let mut shelf = Shelf::open(&place, [7; 8]).unwrap();
    assert_eq!((shelf.id(), shelf.take_notes().len()), ([7; 8], 1));
    assert_ne!(id, shelf.id());
    // A reader without a right to write says it and shows the rest.
    fs::write(&file, b"nothing").unwrap();
    assert_eq!(read(&place, 0, u32::MAX).unwrap().1.len(), 1);
}

#[test]
fn a_page_holds_what_changed_after_a_turn_and_all_pages_hold_everything() {
    let dir = TestDir::new("since");
    let mut shelf = Shelf::open(&dir.join("numbers"), [1; 8]).unwrap();
    for hour in 0..48 {
        shelf.put(&one(key(1, Span::Hour, NOW - 47 + hour, ""), &cell(u64::from(hour) + 1)), NOW).unwrap();
    }
    let whole = shelf.since(0, 1 << 20).unwrap();
    assert_eq!((whole.book.cells.len(), whole.turn, whole.more), (48, before(NOW) + 48, false));
    assert_eq!(shelf.since(whole.turn, 1 << 20).unwrap().book.cells.len(), 0);
    let (mut turn, mut found, mut pages) = (0, Book::default(), 0);
    loop {
        let page = shelf.since(turn, 200).unwrap();
        assert!(!page.book.cells.is_empty() && page.turn > turn);
        page.book.cells.iter().for_each(|(key, entry)| { found.join(key, &entry.cell, 0); });
        (turn, pages) = (page.turn, pages + 1);
        if !page.more {
            break;
        }
    }
    assert_eq!((found.cells.len(), turn), (48, whole.turn));
    assert!(pages > 4, "{pages}");
    assert_eq!(shelf.since(0, 0).unwrap().book.cells.len(), 1, "a page always gets further");
    // A change of an old hour is news again.
    shelf.put(&one(key(1, Span::Hour, NOW - 40, ""), &cell(99)), NOW).unwrap();
    let news = shelf.since(whole.turn, 1 << 20).unwrap();
    assert_eq!((news.book.cells.len(), news.turn), (1, whole.turn + 1));
}

/// A page that is cut leaves nothing out in the middle: here the cells are of different sizes and lie in two files, the small ones last.
#[test]
fn a_page_that_is_cut_has_no_hole() {
    let dir = TestDir::new("hole");
    let mut shelf = Shelf::open(&dir.join("numbers"), [1; 8]).unwrap();
    let mut large = cell(1);
    let sketch = large.sketches.entry((crowds::PEOPLE, [1; 8])).or_default();
    (0..100).for_each(|one| { sketch.raise(mark(Dice(one).next())); });
    for (server, start, cell) in [(1, NOW - 30, &cell(1)), (2, NOW - 30, &large), (1, NOW, &cell(1)), (2, NOW, &cell(1))] {
        shelf.put(&one(key(server, Span::Hour, start, ""), cell), NOW).unwrap();
    }
    for most in (0..700).step_by(7) {
        let (mut turn, mut turns) = (0, Vec::new());
        loop {
            let page = shelf.since(turn, most).unwrap();
            let mut here: Vec<u64> = page.book.cells.values().map(|entry| entry.turn - before(NOW)).collect();
            here.sort_unstable();
            turns.extend(here);
            turn = page.turn;
            if !page.more {
                break;
            }
        }
        assert_eq!(turns, [1, 2, 3, 4], "pages of {most} bytes");
    }
}

/// Four servers that count, hand their cells round in pages, late, twice and in any order, with one that is away for a while and one that
/// leaves for good. In the end all of them hold the same.
#[test]
fn servers_that_hand_their_cells_round_end_with_the_same() {
    const SERVERS: usize = 4;
    let mut dice = Dice(1_234);
    for round in 0..6u64 {
        let dir = TestDir::new(&format!("round-{round}"));
        let open = |at: usize| Shelf::open(&dir.join(&format!("{at}")), [u8::try_from(at).unwrap() + 1; 8]).unwrap();
        let mut shelves: Vec<Shelf> = (0..SERVERS).map(open).collect();
        let mut turns = [[0u64; SERVERS]; SERVERS];
        let mut held: Vec<Book> = Vec::new();
        let mut own: Vec<Cell> = vec![Cell::default(); SERVERS];
        let start = NOW - 59;
        for step in 0..60u32 {
            let now = start + step;
            for (at, shelf) in shelves.iter_mut().enumerate() {
                // The last one leaves after a third of the time.
                if at == SERVERS - 1 && step > 20 {
                    continue;
                }
                if now % 24 == 0 {
                    own[at] = Cell::default();
                }
                let server = u8::try_from(at).unwrap() + 1;
                let mut hour = cell(1 + dice.below(9));
                let sketch = (crowds::PEOPLE, [u8::try_from(day_of(now) / 24 % 251).unwrap(); 8]);
                hour.sketches.entry(sketch).or_default().raise(mark(dice.next()));
                own[at].count(count::REQUESTS, hour.get(count::REQUESTS));
                own[at].sketches.entry(sketch).or_default().join(&hour.sketches[&sketch]);
                hour.sketches.clear();
                shelf.put(&one(key(server, Span::Hour, now, ""), &hour), now).unwrap();
                shelf.put(&one(key(server, Span::Day, day_of(now), ""), &own[at]), now).unwrap();
            }
            for _ in 0..dice.below(5) {
                let (from, to) = (usize::try_from(dice.below(SERVERS as u64)).unwrap(), usize::try_from(dice.below(SERVERS as u64)).unwrap());
                // The second one is away in the middle.
                if from == to || (20..45).contains(&step) && (from == 1 || to == 1) || step > 20 && (from == SERVERS - 1 || to == SERVERS - 1) {
                    continue;
                }
                let page = shelves[from].since(turns[to][from], 300).unwrap();
                if dice.below(3) == 0 {
                    held.push(page.book.clone());
                }
                // Now and then the answer is lost after it was taken: it is asked for again.
                shelves[to].put(&page.book, now).unwrap();
                if dice.below(4) > 0 {
                    turns[to][from] = page.turn;
                }
            }
            if dice.below(4) == 0 && !held.is_empty() {
                let old = held.swap_remove(usize::try_from(dice.below(held.len() as u64)).unwrap());
                let to = usize::try_from(dice.below(SERVERS as u64 - 1)).unwrap();
                shelves[to].put(&old, now).unwrap();
            }
        }
        // The ones that are left ask each other until nobody has news: this must end.
        let mut quiet = 0;
        let mut asked = 0;
        while quiet < SERVERS * SERVERS {
            for to in 0..SERVERS - 1 {
                for from in (0..SERVERS - 1).filter(|from| *from != to) {
                    let page = shelves[from].since(turns[to][from], 400).unwrap();
                    let changed = put(&mut shelves[to], &page.book, NOW);
                    quiet = if changed == 0 && !page.more { quiet + 1 } else { 0 };
                    turns[to][from] = page.turn;
                }
            }
            asked += 1;
            assert!(asked < 2_000, "the servers never come to rest");
        }
        let want = cells(&shelves[0]);
        assert_eq!(cells(&shelves[1]), want);
        assert_eq!(cells(&shelves[2]), want);
        for at in 0..SERVERS {
            let server = ServerId([u8::try_from(at).unwrap() + 1; 8]);
            let sum = |span: Span| {
                let found: Vec<u64> = want.iter().filter(|(key, _)| key.server == server && key.span == span).map(|(_, cell)| cell.get(count::REQUESTS)).collect();
                (found.len(), found.iter().sum::<u64>())
            };
            let (hours, days) = (sum(Span::Hour), sum(Span::Day));
            if at < SERVERS - 1 {
                assert_eq!((hours.0, days.0), (60, 3), "server {at}");
                assert_eq!(hours.1, days.1, "no request is lost and none counts twice");
            } else {
                // What the server that left had handed over by then is still there.
                assert!(hours.0 <= 21 && days.0 <= 1, "{hours:?} {days:?}");
            }
        }
        assert!(shelves.iter_mut().all(|shelf| shelf.take_notes().is_empty()), "no file was damaged");
    }
}

/// A viewer has the list of the files, then the day moves into its month: the viewer has to list anew.
#[test]
fn a_reader_with_a_list_from_before_the_move_still_finds_the_day() {
    let dir = TestDir::new("tally-old-list");
    let place = dir.join("a");
    let mut shelf = Shelf::open(&place, [1; 8]).unwrap();
    put(&mut shelf, &one(key(1, Span::Day, day_of(NOW), ""), &cell(7)), NOW);
    let mut before = Some(files_of(&place).unwrap());
    shelf.tidy(NOW + 91 * 24).unwrap();
    assert_ne!(before.as_ref(), Some(&files_of(&place).unwrap()));
    let mut lists = 0;
    let (book, notes) = read_by(&place, 0, u32::MAX, &mut || {
        lists += 1;
        before.take().map_or_else(|| files_of(&place), Ok)
    })
    .unwrap();
    assert_eq!((book.cells.len(), notes.len(), lists), (1, 0, 2));
}
