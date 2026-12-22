//! What the module promises, tried by somebody who did not write it (the independent review of 22 December 2026): the faults it found, and the
//! things it found right.

use std::{collections::BTreeMap, fs};

use super::{
    book::{put, Book, CELLS, SENT_MEMORY},
    cell::{day_of, Cell, Key, ServerId, Span},
    count::{self, crowds, names, MOST},
    dice::Dice,
    fold::Total,
    hist::{Hist, BANDS, BORDERS},
    shelf::{date_of, hour_of_date, Shelf},
    sketch::{mark, Mark, Sketch, HIGHEST, REGISTERS},
    top::{Counter, Item, TopList, TopSum},
    view::{Ask, View, What},
};
use crate::{journal::crc32, testdir::TestDir, Refusal};

const NOW: u32 = 499_429;

fn key(server: u8, span: Span, start: u32) -> Key {
    Key { start, span, server: ServerId([server; 8]), subject: String::new() }
}
fn counts(pairs: &[(u16, u64)]) -> Cell {
    Cell { counts: pairs.iter().copied().collect(), ..Cell::default() }
}
fn one(key: &Key, cell: &Cell) -> Book {
    let mut book = Book::default();
    book.join(key, cell, 0);
    book
}
fn cells(shelf: &Shelf) -> Vec<(Key, Cell)> {
    shelf.read(0, u32::MAX).unwrap().cells.into_iter().map(|(key, entry)| (key, entry.cell)).collect()
}
fn sealed(mut bytes: Vec<u8>) -> Vec<u8> {
    let sum = crc32(&bytes);
    bytes.extend_from_slice(&sum.to_le_bytes());
    bytes
}

/// A folder that went back to an earlier state (a snapshot, a backup, a rename that power loss took back) has its old id.
#[test]
fn r_a_folder_that_went_back_in_time_hands_out_what_changes_after() {
    let dir = TestDir::new("rev-back");
    let place = dir.join("a");
    let mut a = Shelf::open(&place, [1; 8]).unwrap();
    let mut b = Shelf::open(&dir.join("b"), [2; 8]).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW - 5), &counts(&[(2, 1)])), NOW).unwrap();
    drop(a);
    let saved: Vec<(std::path::PathBuf, Vec<u8>)> = fs::read_dir(&place).unwrap().map(|e| e.unwrap().path()).map(|p| (p.clone(), fs::read(&p).unwrap())).collect();
    let mut a = Shelf::open(&place, [3; 8]).unwrap();
    for n in 2..10 { a.put(&one(&key(1, Span::Hour, NOW - 5), &counts(&[(2, n)])), NOW).unwrap(); }
    let page = a.since(0, 1 << 20).unwrap();
    b.put(&page.book, NOW).unwrap();
    let mut asked = page.turn;
    let id = a.id();
    drop(a);
    for (path, bytes) in &saved { fs::write(path, bytes).unwrap(); }
    let mut a = Shelf::open(&place, [4; 8]).unwrap();
    assert_eq!(a.id(), id);
    for n in 0..4 {
        a.put(&one(&key(1, Span::Hour, NOW - 4 + n), &counts(&[(2, 7)])), NOW).unwrap();
        let page = a.since(asked, 1 << 20).unwrap();
        b.put(&page.book, NOW).unwrap();
        asked = page.turn;
    }
    let (ka, kb): (Vec<_>, Vec<_>) = (cells(&a).iter().map(|c| c.0.start).collect(), cells(&b).iter().map(|c| c.0.start).collect());
    assert_eq!(ka, kb, "the two hold the same hours");
}

/// The clock of B is 5 hours behind for a while.
#[test]
fn r_a_cell_that_was_refused_as_future_comes_later() {
    let dir = TestDir::new("rev-future");
    let mut a = Shelf::open(&dir.join("a"), [1; 8]).unwrap();
    let mut b = Shelf::open(&dir.join("b"), [2; 8]).unwrap();
    for at in 0..5 { a.put(&one(&key(1, Span::Hour, NOW - 4 + at), &counts(&[(2, 7)])), NOW).unwrap(); }
    let page = a.since(0, 1 << 20).unwrap();
    let taken = b.put(&page.book, NOW - 5).unwrap();
    assert_eq!((taken.changed, taken.ahead), (2, 3));
    // One who was told that cells are ahead asks from the same turn again.
    let asked = if taken.ahead > 0 { 0 } else { page.turn };
    // The clock is right again.
    let page = a.since(asked, 1 << 20).unwrap();
    b.put(&page.book, NOW + 1).unwrap();
    assert_eq!(cells(&a), cells(&b));
}

#[test]
fn r_a_file_of_a_later_version_stays_where_it_is() {
    let dir = TestDir::new("rev-newer");
    let place = dir.join("a");
    let mut a = Shelf::open(&place, [1; 8]).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW).unwrap();
    drop(a);
    let file = place.join("2026-12-22.azn");
    let mut bytes = fs::read(&file).unwrap();
    bytes.truncate(bytes.len() - 4);
    bytes[4] = 2;
    fs::write(&file, sealed(bytes)).unwrap();
    let opened = Shelf::open(&place, [5; 8]);
    let left: Vec<_> = fs::read_dir(&place).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(opened.err(), Some(Refusal::FileNewer(2)));
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(file.exists(), "a file of a later version was put aside as broken");
}

#[test]
fn r_the_bounds_of_a_sum_hold_with_the_least_faces() {
    // Two servers, each page counted with the rule of three visitors.
    let (mut one, mut two) = (Counter::default(), Counter::default());
    for face in 0..6 { one.note("/x", 1, &[face]); }
    for face in [1, 2] { for _ in 0..50 { two.note("/x", 1, &[face]); } }
    let mut sum = TopSum::default();
    sum.add(&one.list(3));
    sum.add(&two.list(3));
    let best = &sum.best(5)[0];
    assert!(best.count - best.over <= 106 && 106 <= best.count + best.missed, "{best:?}");
}

#[test]
fn r_a_count_is_never_too_small_after_a_start() {
    let mut counter = Counter::default();
    for face in [1, 2] { for _ in 0..100 { counter.note("/x", 1, &[face]); } }
    let mut next = Counter::of(&counter.list(3));
    for face in [3, 4, 5] { next.note("/x", 1, &[face]); }
    let list = next.list(3);
    assert!(list.items[0].count >= 203, "it came 203 times");
}

#[test]
fn r_the_floor_after_a_start_from_a_cut_list() {
    let mut dice = Dice(4);
    for round in 0..40u64 {
        let mut truth = std::collections::BTreeMap::<String, u64>::new();
        let mut counter = Counter::default();
        for step in 0..12_000u64 {
            let wide = 1 + dice.below(900);
            let name = format!("/{}", dice.below(wide));
            let n = 1 + dice.below(3);
            *truth.entry(name.clone()).or_default() += n;
            counter.note(&name, n, &[]);
            if dice.below(1500) == 0 { counter = Counter::of(&counter.list(0)); }
            if step % 997 == 0 {
                let list = counter.list(0);
                let listed: std::collections::BTreeMap<_, _> = list.items.iter().map(|i| (i.name.as_str(), i)).collect();
                for (name, truth) in &truth {
                    match listed.get(name.as_str()) {
                        Some(i) => assert!(i.count >= *truth && i.count - i.over <= *truth, "{round} {i:?} {truth}"),
                        None => assert!(*truth <= list.floor, "{round} {name} {truth} {}", list.floor),
                    }
                }
            }
        }
    }
}

/// A sketch with one visitor is 14 bytes in a book and 4096 in memory.
#[test]
fn r_a_small_book_that_would_fill_the_memory_is_refused() {
    let many = 5_000u64;
    let mut bytes = b"AZNB\x01\x00\x01".to_vec();
    bytes.extend_from_slice(&[1; 8]);
    bytes.extend_from_slice(&[0, 0, 1, 0]);
    put(&mut bytes, many);
    for at in 0..many {
        let mut body = vec![0, 0, 0];
        put(&mut body, at);
        body.push(1);
        for mark in 0..8u8 { body.extend_from_slice(&[4, 12, 1, mark, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]); }
        put(&mut bytes, body.len() as u64);
        bytes.extend_from_slice(&body);
    }
    let bytes = sealed(bytes);
    assert!(bytes.len() < 700_000 && many as usize <= CELLS);
    assert_eq!(Book::within(&bytes, SENT_MEMORY), Err(Refusal::FileTooBig { max: SENT_MEMORY }));
    let book = Book::of_bytes(&bytes).unwrap();
    let taken: usize = book.cells.values().map(|entry| entry.cell.memory()).sum();
    assert!(taken > 160_000_000, "{taken}");
}

/// What [`Shelf::since`] gives to another server is never refused there, however small the cells are.
#[test]
fn r_a_page_of_many_small_cells_can_be_read_by_the_other_server() {
    let dir = TestDir::new("rev-small");
    let mut a = Shelf::open(&dir.join("a"), [1; 8]).unwrap();
    let mut dice = Dice(6);
    for days in 0..36u32 {
        let mut book = Book::default();
        for at in 0..400u32 {
            let mut cell = counts(&[(1, 1)]);
            for kind in [1, 2] { cell.sketches.entry((kind, u64::from(at).to_be_bytes())).or_default().raise(mark(dice.next())); }
            let key = Key { subject: format!("job {at}"), ..key(1, Span::Day, day_of(NOW) - 24 * days) };
            book.join(&key, &cell, 0);
        }
        a.put(&book, NOW).unwrap();
    }
    let (mut turn, mut found) = (0, 0);
    loop {
        let page = a.since(turn, 512 * 1024).unwrap();
        found += Book::within(&page.book.to_bytes(), SENT_MEMORY).unwrap().cells.len();
        turn = page.turn;
        if !page.more { break; }
    }
    assert_eq!(found, 36 * 400, "all together they are far over the cap");
}

#[test]
fn r_what_is_read_can_be_written_again_also_an_empty_histogram() {
    let mut body = vec![0, 0, 0, 7, 3];
    body.extend_from_slice(&[2, 1, 1]);
    let mut bytes = b"AZNB\x01\x03\x01".to_vec();
    bytes.extend_from_slice(&[1; 8]);
    bytes.extend_from_slice(&[0, 0, 1, 0, 1, u8::try_from(body.len()).unwrap()]);
    bytes.extend_from_slice(&body);
    let book = Book::of_bytes(&sealed(bytes)).unwrap();
    assert_eq!(Book::of_bytes(&book.to_bytes()), Ok(book));
}

/// The damage is seen, the new id cannot be written, the program starts again.
#[test]
fn r_damage_is_not_forgotten_when_the_new_id_could_not_be_written() {
    let dir = TestDir::new("rev-renew");
    let place = dir.join("a");
    let mut a = Shelf::open(&place, [1; 8]).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW).unwrap();
    drop(a);
    fs::write(place.join("2026-12-22.azn"), b"nothing").unwrap();
    // The disk says no to shelf.new.
    fs::create_dir(place.join("shelf.new")).unwrap();
    assert!(Shelf::open(&place, [5; 8]).is_err());
    fs::remove_dir(place.join("shelf.new")).unwrap();
    let mut a = Shelf::open(&place, [6; 8]).unwrap();
    let (id, notes) = (a.id(), a.take_notes());
    assert!(id != [1; 8] || !notes.is_empty(), "the loss is never told");
}

#[test]
fn r_a_day_that_was_moved_half_is_moved_again() {
    let dir = TestDir::new("rev-half");
    let place = dir.join("a");
    let mut a = Shelf::open(&place, [1; 8]).unwrap();
    let day = key(1, Span::Day, day_of(NOW));
    a.put(&one(&day, &counts(&[(2, 7)])), NOW).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW).unwrap();
    let file = place.join("2026-12-22.azn");
    let bytes = fs::read(&file).unwrap();
    let later = NOW + 91 * 24;
    a.tidy(later).unwrap();
    drop(a);
    // The delete did not happen.
    fs::write(&file, &bytes).unwrap();
    let mut a = Shelf::open(&place, [2; 8]).unwrap();
    assert_eq!(a.id(), [1; 8]);
    assert_eq!(a.read(0, u32::MAX).unwrap().cells[&day].cell, counts(&[(2, 7)]));
    assert_eq!(a.since(0, 1 << 20).unwrap().book.cells[&day].cell, counts(&[(2, 7)]));
    a.put(&one(&day, &counts(&[(2, 9)])), later).unwrap();
    a.tidy(later).unwrap();
    assert_eq!(cells(&a), [(day.clone(), counts(&[(2, 9)]))]);
    let turn = a.turn();
    assert_eq!(a.since(turn - 1, 1 << 20).unwrap().book.cells.len(), 1);
}

/// A day is in the file of the month and in its own file, with copies that do not hold each other; the turn of the joined cell.
#[test]
fn r_a_join_while_tidying_keeps_the_later_turn() {
    let dir = TestDir::new("rev-turn");
    let mut a = Shelf::open(&dir.join("a"), [1; 8]).unwrap();
    let mut b = Shelf::open(&dir.join("b"), [2; 8]).unwrap();
    let day = key(1, Span::Day, day_of(NOW));
    a.put(&one(&day, &counts(&[(2, 100)])), NOW).unwrap();
    let page = a.since(0, 1 << 20).unwrap();
    b.put(&page.book, NOW).unwrap();
    // The hours are too old now, the folder is not tidied yet, and a copy of a second start comes in: into the file of the month.
    let later = NOW + 91 * 24;
    a.put(&one(&day, &counts(&[(2, 50), (13, 3)])), later).unwrap();
    a.tidy(later).unwrap();
    let news = a.since(page.turn, 1 << 20).unwrap();
    b.put(&news.book, later).unwrap();
    b.tidy(later).unwrap();
    assert_eq!(cells(&a), cells(&b));
}

#[test]
fn r_a_turn_at_the_end_of_the_numbers() {
    let dir = TestDir::new("rev-turnmax");
    let place = dir.join("a");
    drop(Shelf::open(&place, [1; 8]).unwrap());
    fs::write(place.join("shelf.txt"), format!("azlin-shelf 1\nid 0101010101010101\nturn {}\n", u64::MAX)).unwrap();
    let mut a = Shelf::open(&place, [2; 8]).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW).unwrap();
}

#[test]
fn r_the_newest_page_of_a_long_time_is_in_the_list() {
    let mut book = Book::default();
    for day in 0..500u32 {
        let mut cell = counts(&[(1, 86_400)]);
        let items = (0..50).map(|at| Item { name: format!("/{day}/{at}"), count: 10, over: 0 }).collect();
        cell.tops.insert(names::PATHS, TopList { seen: 500, floor: 0, items });
        if day == 499 { cell.tops.insert(names::PATHS, TopList { seen: 1_000_000, floor: 0, items: vec![Item { name: "/hit".into(), count: 1_000_000, over: 0 }] }); }
        book.join(&key(1, Span::Day, day_of(NOW) - 24 * (499 - day)), &cell, 1);
    }
    let view = View::of(&book, &Ask::last(500, NOW));
    assert_eq!(view.names[&names::PATHS].best[0].name, "/hit");
}

// ---- what should hold ----

#[test]
fn h_the_calendar_day_by_day() {
    let (mut y, mut m, mut d) = (1970u32, 1u32, 1u32);
    let mut hour = 0u32;
    while y <= 9999 {
        assert_eq!(date_of(hour + 23), (y, m, d));
        assert_eq!(hour_of_date(y, m, d), Some(hour));
        let leap = y % 4 == 0 && y % 100 != 0 || y % 400 == 0;
        let last = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m as usize - 1];
        if d == last { assert_eq!(hour_of_date(y, m, d + 1), None); (d, m) = (1, m + 1); } else { d += 1; }
        if m == 13 { (m, y) = (1, y + 1); }
        hour += 24;
    }
    let _ = date_of(u32::MAX);
}

fn expected(registers: &[u8]) -> f64 {
    // Ertl 2017, equation 14 with the series written out.
    let m = 4096.0f64;
    let c = |k: u8| registers.iter().filter(|r| **r == k).count() as f64;
    let x = c(0) / m;
    let sigma = if x >= 1.0 { f64::INFINITY } else { x + (1..400).map(|k| { let p = 2f64.powi(k); x.powf(p) * 2f64.powi(k - 1) }).filter(|v| v.is_finite()).sum::<f64>() };
    let t = 1.0 - c(53) / m;
    let tau = (1.0 - t - (1..200).map(|k| (1.0 - t.powf(2f64.powi(-k))).powi(2) * 2f64.powi(-k)).sum::<f64>()) / 3.0;
    let z = m * sigma + (1..=52u8).map(|k| c(k) * 2f64.powi(-i32::from(k))).sum::<f64>() + m * tau * 2f64.powi(-52);
    m * m / (2.0 * std::f64::consts::LN_2) / z
}

#[test]
fn h_the_estimate_is_the_one_of_the_paper() {
    let mut dice = Dice(77);
    for round in 0..300 {
        let mut sketch = Sketch::default();
        let top = 1 + dice.below(53);
        for register in 0..REGISTERS as u16 {
            let height = if round % 3 == 0 { 53 - dice.below(top) } else { dice.below(top + 1) };
            if dice.below(10) > round % 10 { sketch.raise(Mark { register, height: height as u8 }); }
        }
        let want = expected(sketch.registers());
        let got = sketch.estimate() as f64;
        assert!((got - want).abs() <= 0.51 + want * 1e-9, "{got} {want}");
    }
    let mut full = Sketch::default();
    (0..REGISTERS as u16).for_each(|register| { full.raise(Mark { register, height: HIGHEST }); });
    assert_eq!(full.estimate(), u64::MAX);
}

#[test]
fn h_the_error_at_many_sizes() {
    let mut dice = Dice(5);
    for (n, rounds) in [(10usize, 300), (100, 300), (2_000, 200), (8_000, 200), (12_000, 200), (30_000, 60), (300_000, 5)] {
        let (mut squares, mut sum) = (0.0, 0.0);
        for _ in 0..rounds {
            let mut s = Sketch::default();
            for _ in 0..n { s.raise(mark(dice.next())); }
            let e = s.estimate() as f64 / n as f64 - 1.0;
            squares += e * e;
            sum += e;
        }
        // One sketch is off by 1.63 % (one standard deviation), and the mean of many by that over the root of their number.
        let (error, bias) = ((squares / f64::from(rounds)).sqrt(), (sum / f64::from(rounds)).abs());
        assert!(error < 0.021 && bias < 3.5 * 0.0163 / f64::from(rounds).sqrt(), "{n}: error {error}, bias {bias}");
    }
}

#[test]
fn h_percentiles_against_a_sorted_list() {
    let mut dice = Dice(9);
    for _ in 0..3_000 {
        let n = 1 + dice.below(60) as usize;
        let wide = 1 + dice.below(36);
        let mut all: Vec<u64> = (0..n).map(|_| dice.next() >> (64 - wide)).collect();
        let mut hist = Hist::default();
        all.iter().for_each(|t| hist.count(*t));
        all.sort_unstable();
        for percent in [0u64, 1, 5, 50, 95, 99, 100, 500] {
            let rank = ((n as u64 * percent.min(100)).div_ceil(100)).max(1) as usize;
            let real = all[rank - 1];
            let got = hist.at(percent).unwrap();
            let b = super::hist::band(real);
            let from = if b == 0 { 0 } else { BORDERS[b - 1] };
            if b == BANDS - 1 { assert_eq!(got, from); } else { assert!(got >= from && got <= BORDERS[b], "{got} {real} {percent}"); }
        }
    }
}

fn random_cell(dice: &mut Dice) -> Cell {
    let mut cell = Cell::default();
    for _ in 0..dice.below(200) { let id = if dice.below(4) == 0 { 0x8000 + dice.below(80) as u16 } else { dice.below(320) as u16 }; cell.counts.insert(id, 1 + dice.below(50)); }
    for _ in 0..dice.below(10) { cell.hists.entry(dice.below(24) as u8).or_default().count(dice.next() >> 30); }
    for _ in 0..dice.below(6) {
        let mut counter = Counter::default();
        for _ in 0..1 + dice.below(4) { counter.note(&format!("/{}", dice.below(4)), 1 + dice.below(4), &[1]); }
        cell.tops.insert(dice.below(12) as u8, counter.list(1));
    }
    for _ in 0..dice.below(6) { cell.sketches.entry((dice.below(2) as u8, [dice.below(7) as u8; 8])).or_default().raise(mark(dice.next())); }
    cell
}

#[test]
fn h_join_is_a_semilattice_over_the_caps_and_grew_means_changed() {
    let mut dice = Dice(31);
    let mut capped = 0;
    for _ in 0..3_000 {
        let mut all: Vec<Cell> = (0..4).map(|_| random_cell(&mut dice)).collect();
        // Everything a file can hold is within the caps.
        for cell in &mut all { cell.join(&Cell::default()); }
        let join = |a: &Cell, b: &Cell| { let mut out = a.clone(); let grew = out.join(b); assert_eq!(grew, out != *a); assert!(!out.clone().join(b)); assert!(!out.clone().join(a)); out };
        let [a, b, c, d] = &all[..] else { unreachable!() };
        let left = join(&join(&join(a, b), c), d);
        assert_eq!(left, join(a, &join(b, &join(c, d))));
        assert_eq!(left, join(&join(d, b), &join(c, a)));
        capped += usize::from(left.counts.len() == 256) + usize::from(left.hists.len() == 16) + usize::from(left.tops.len() == 8) + usize::from(left.sketches.len() == 8);
    }
    assert!(capped > 500);
}

#[test]
fn the_names_of_the_servers_stay_when_a_day_is_moved() {
    let dir = TestDir::new("rev-names");
    let mut a = Shelf::open(&dir.join("a"), [1; 8]).unwrap();
    let mut book = one(&key(1, Span::Day, day_of(NOW)), &counts(&[(2, 7)]));
    book.name(ServerId([1; 8]), 5, "web1");
    a.put(&book, NOW).unwrap();
    a.tidy(NOW + 91 * 24).unwrap();
    assert_eq!(a.read(0, u32::MAX).unwrap().servers[&ServerId([1; 8])].name, "web1");
}

#[test]
fn a_csv_has_quotes_and_no_formula_of_any_kind() {
    let mut book = Book::default();
    let items = ["=1", "+1", "-1", "@a", "/a,b", "/a\"b", "/plain"].iter().map(|name| Item { name: (*name).to_string(), count: 1, over: 0 }).collect();
    let mut cell = counts(&[(1, 1)]);
    cell.tops.insert(names::PATHS, TopList { seen: 7, floor: 0, items });
    book.join(&key(1, Span::Day, day_of(NOW)), &cell, 1);
    let csv = View::of(&book, &Ask::last(7, NOW)).names_csv(names::PATHS, "page");
    for want in ["'=1,", "'+1,", "'-1,", "'@a,", "\"/a,b\",", "\"/a\"\"b\",", "/plain,"] {
        assert!(csv.lines().any(|line| line.starts_with(want)), "{want} in {csv}");
    }
}

/// Gossip with days that move, starts, damaged files, late copies, copies that do not hold each other. Turns belong to an id.
#[test]
fn h_random_gossip_comes_to_rest_with_the_same() {
    let mut dice = Dice(std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(900));
    let chain = std::env::var("CHAIN").is_ok();
    for round in 0..40u64 {
        let dir = TestDir::new(&format!("rev-gossip-{round}"));
        let n = 3usize;
        let mut spare = 10u8;
        let mut shelves: Vec<Shelf> = (0..n).map(|at| Shelf::open(&dir.join(&format!("{at}")), [at as u8 + 1; 8]).unwrap()).collect();
        let mut asked = vec![vec![([0u8; 8], 0u64); n]; n];
        let mut log: Vec<Book> = Vec::new();
        let mut now = NOW;
        let mut grown: std::collections::BTreeMap<Key, Cell> = Default::default();
        for _ in 0..120 {
            now += dice.below(60) as u32;
            let at = dice.below(n as u64) as usize;
            match dice.below(10) {
                0..=3 => {
                    let mut book = Book::default();
                    for _ in 0..1 + dice.below(4) {
                        let back = if dice.below(3) == 0 { dice.below(100 * 24) } else { dice.below(48) } as u32;
                        let server = 1 + dice.below(3) as u8;
                        let k = if dice.below(2) == 0 { key(server, Span::Hour, now - back) } else { key(server, Span::Day, day_of(now - back)) };
                        let mut cell = random_cell(&mut dice);
                        if chain { let g = grown.entry(k.clone()).or_default(); g.join(&cell); cell = g.clone(); }
                        book.join(&k, &cell, 0);
                        book.name(k.server, 1, "x");
                    }
                    log.push(book.clone());
                    shelves[at].put(&book, now).unwrap();
                }
                4..=6 => {
                    let from = dice.below(n as u64) as usize;
                    if from == at { continue; }
                    let id = shelves[from].id();
                    if asked[at][from].0 != id { asked[at][from] = (id, 0); }
                    let page = shelves[from].since(asked[at][from].1, 1 + dice.below(9_000) as usize).unwrap();
                    let sent = Book::of_bytes(&page.book.to_bytes()).unwrap();
                    assert_eq!(sent, page.book);
                    shelves[at].put(&sent, now).unwrap();
                    asked[at][from].1 = page.turn;
                }
                7 => { let old = &log[dice.below(log.len().max(1) as u64) as usize % log.len().max(1)..]; if let Some(old) = old.first() { shelves[at].put(old, now).unwrap(); } }
                8 => { shelves[at].tidy(now).unwrap(); }
                _ => {
                    spare += 1;
                    let (id, turn) = (shelves[at].id(), shelves[at].turn());
                    let place = dir.join(&format!("{at}"));
                    drop(shelves.remove(at));
                    let again = Shelf::open(&place, [spare; 8]).unwrap();
                    assert_eq!(again.id(), id);
                    assert!(again.turn() >= turn);
                    shelves.insert(at, again);
                }
            }
        }
        let mut rounds = 0;
        loop {
            let mut news = 0;
            for to in 0..n { for from in 0..n { if from != to {
                let id = shelves[from].id();
                if asked[to][from].0 != id { asked[to][from] = (id, 0); }
                let page = shelves[from].since(asked[to][from].1, 5_000).unwrap();
                news += shelves[to].put(&page.book, now).unwrap().changed + usize::from(page.more);
                asked[to][from].1 = page.turn;
            } } }
            rounds += 1;
            assert!(rounds < 3_000, "no rest");
            if news == 0 { break; }
        }
        for shelf in &mut shelves { shelf.tidy(now).unwrap(); }
        let keep = shelves[0].keep;
        let of = |s: &Shelf| cells(s).into_iter().filter(|(k, _)| keep.wants(k, now)).collect::<Vec<_>>();
        let want = of(&shelves[0]);
        for (at, s) in shelves.iter().enumerate() {
            let have = of(s);
            assert_eq!(have.iter().map(|c| &c.0).collect::<Vec<_>>(), want.iter().map(|c| &c.0).collect::<Vec<_>>(), "round {round}: keys of {at}");
            for (a, b) in have.iter().zip(&want) { assert!(a == b, "round {round}: server {at} holds another {:?}", a.0); }
        }
    }
}

#[test]
fn h_a_view_against_a_count_by_hand() {
    let mut dice = Dice(8);
    for _ in 0..400 {
        let mut book = Book::default();
        for _ in 0..dice.below(60) {
            let start = NOW - dice.below(24 * 8) as u32;
            let server = dice.below(3) as u8;
            let k = if dice.below(2) == 0 { key(server, Span::Hour, start) } else { key(server, Span::Day, day_of(start)) };
            let mut cell = counts(&[(1, 5)]);
            if dice.below(2) == 0 { cell.count(count::REQUESTS, dice.below(9)); }
            if k.span == Span::Day { cell.sketches.entry((crowds::PEOPLE, [1; 8])).or_default().raise(mark(dice.next())); }
            book.join(&k, &cell, 1);
        }
        let step = if dice.below(2) == 0 { Span::Hour } else { Span::Day };
        let from = NOW - dice.below(24 * 9) as u32;
        let ask = Ask { from, to: from + dice.below(100) as u32, step, subject: None };
        let view = View::of(&book, &ask);
        assert_eq!(View::of_json(&serde_json::from_str(&view.to_json().to_string()).unwrap()).as_ref(), Some(&view));
        assert_eq!(view.from % step.hours(), 0);
        assert!(view.from <= ask.from && view.to >= ask.to && view.to < ask.to.max(view.from) + step.hours());
        for (at, row) in view.all.rows.iter().enumerate() {
            let start = view.from + at as u32 * step.hours();
            assert_eq!(view.start(at), u64::from(start) * 3600);
            let here: Vec<&Cell> = book.cells.iter().filter(|(k, _)| k.span == step && k.start == start).map(|(_, e)| &e.cell).collect();
            assert_eq!(row.is_none(), here.is_empty());
            if let Some(row) = row { assert_eq!((row.servers as usize, row.get(2)), (here.len(), here.iter().map(|c| c.get(2)).sum())); }
        }
        let csv = view.csv(&[("r", What::Count(2))]);
        assert_eq!(csv.lines().count(), 1 + view.all.rows.len() * (1 + view.each.len()));
    }
}

/// Lengths and parts made of the format itself, not of flipped bytes.
#[test]
fn h_no_bytes_make_it_panic() {
    let mut dice = Dice(3);
    let mut read = 0;
    for _ in 0..60_000 {
        let mut bytes = b"AZNB\x01".to_vec();
        let any = |dice: &mut Dice| match dice.below(6) { 0 => u64::MAX - dice.below(3), 1 => 1 << dice.below(64), 2 => (1 << 53) + dice.below(2), 3 => dice.below(300), _ => dice.below(3) };
        put(&mut bytes, any(&mut dice));
        bytes.push(1);
        bytes.extend_from_slice(&[dice.below(3) as u8; 8]);
        put(&mut bytes, any(&mut dice));
        bytes.extend_from_slice(&[1, b'n', 1, 1, b's']);
        let cells = 1 + dice.below(2);
        put(&mut bytes, if dice.below(20) == 0 { any(&mut dice) } else { cells });
        for _ in 0..cells {
            let mut body = vec![0, 0, dice.below(2) as u8];
            let start = if dice.below(3) == 0 { u64::from(u32::MAX) - dice.below(48) } else { 24 * dice.below(9) };
            put(&mut body, start);
            put(&mut body, any(&mut dice));
            for _ in 0..dice.below(4) {
                let kind = 1 + dice.below(5) as u8;
                let mut part = Vec::new();
                match kind {
                    1 => { put(&mut part, dice.below(70_000)); put(&mut part, any(&mut dice)); }
                    2 => { part.push(1); for _ in 0..dice.below(4) { put(&mut part, any(&mut dice)); put(&mut part, any(&mut dice)); } }
                    3 => { part.push(1); put(&mut part, any(&mut dice)); put(&mut part, any(&mut dice)); for _ in 0..dice.below(3) { part.extend_from_slice(&[1, b'/']); put(&mut part, any(&mut dice)); put(&mut part, any(&mut dice)); } }
                    _ => { part.extend_from_slice(&[1; 9]); part.push(dice.below(3) as u8); for _ in 0..dice.below(3) { put(&mut part, any(&mut dice)); part.push(dice.below(56) as u8); } }
                }
                body.push(kind);
                put(&mut body, if dice.below(30) == 0 { any(&mut dice) } else { part.len() as u64 });
                body.extend_from_slice(&part);
            }
            put(&mut bytes, if dice.below(30) == 0 { any(&mut dice) } else { body.len() as u64 });
            bytes.extend_from_slice(&body);
        }
        if let Ok(book) = Book::of_bytes(&sealed(bytes)) {
            read += 1;
            let view = View::of(&book, &Ask { from: 0, to: u32::MAX, step: Span::Day, subject: None });
            let _ = view.csv(&[("t", What::Time(1, 1))]);
            let ask = Ask { from: u32::MAX - 30, to: u32::MAX, step: if dice.below(2) == 0 { Span::Hour } else { Span::Day }, subject: None };
            let view = View::of(&book, &ask);
            let _ = view.csv(&[("t", What::Time(1, 1))]);
            let _ = view.names_csv(1, "x");
            for (k, e) in &book.cells { let _ = (super::shelf::Keep::default().wants(k, u32::MAX), Total::default().add(&e.cell), date_of(k.start)); }
        }
    }
    assert!(read > 5_000);
}

// ---- the second look ----

fn list(floor: u64, items: &[(&str, u64)]) -> TopList {
    TopList { seen: 1_000_000, floor, items: items.iter().map(|(name, count)| Item { name: (*name).to_string(), count: *count, over: 0 }).collect() }
}

/// "A name that is not given came at most `floor` times": /x is on one server with 100, and on the other one hidden with 80.
#[test]
fn s_the_floor_of_a_sum_covers_a_name_that_was_cut_off() {
    let mut sum = TopSum::default();
    let many: Vec<String> = (0..200).map(|at| format!("/{at}")).collect();
    let mut items: Vec<(&str, u64)> = many.iter().map(|name| (name.as_str(), 1_000)).collect();
    items.push(("/x", 100));
    sum.add(&list(10, &items));
    sum.add(&list(80, &[]));
    assert!(sum.best(200).iter().all(|best| best.name != "/x"));
    assert_eq!(sum.floor(200), 180);
}

/// What a name may have missed is the floors of the lists without it, and not those of the lists that have it.
#[test]
fn s_a_name_missed_only_what_other_lists_may_hide() {
    let mut sum = TopSum::default();
    for list in [list(3, &[("/x", 10), ("/both", 7)]), list(5, &[("/y", 9), ("/both", 7)])] { sum.add(&list); }
    let missed: Vec<(String, u64)> = sum.best(9).into_iter().map(|best| (best.name, best.missed)).collect();
    assert_eq!(missed, [("/both".to_string(), 0), ("/x".to_string(), 5), ("/y".to_string(), 3)]);
}

fn site(server: u8, hours: std::ops::Range<u32>, page: &str) -> Book {
    let mut book = Book::default();
    let today = day_of(NOW);
    for at in hours.clone() { book.join(&key(server, Span::Hour, today + at), &counts(&[(1, 3_600), (2, 10)]), 1); }
    let mut day = counts(&[(1, 3_600 * u64::from(hours.end - hours.start)), (2, 10 * u64::from(hours.end - hours.start))]);
    day.tops.insert(names::PATHS, TopList { seen: 100, floor: 0, items: vec![Item { name: page.into(), count: 100, over: 0 }] });
    book.join(&key(server, Span::Day, today), &day, 1);
    book
}

fn plus(books: &[&Book]) -> Book {
    let mut out = Book::default();
    for (key, entry) in books.iter().flat_map(|book| &book.cells) { out.join(key, &entry.cell, 1); }
    out
}

/// Server 3 is gone; 1 and 2 have its numbers and do not have each other's.
#[test]
fn s_the_names_of_a_server_in_two_views_count_once() {
    let (a, b, c) = (site(1, 0..5, "/a"), site(2, 0..5, "/b"), site(3, 0..5, "/gone"));
    let ask = Ask::last(1, NOW);
    let joined = View::joined(&[View::of(&plus(&[&a, &c]), &ask), View::of(&plus(&[&b, &c]), &ask)]).unwrap();
    let truth = View::of(&plus(&[&a, &b, &c]), &ask);
    assert_eq!(joined.all.rows, truth.all.rows);
    assert_eq!(joined.names, truth.names);
    assert_eq!(joined.names[&names::PATHS].seen, 300);
}

/// The two handed each other their numbers until 3 o'clock, then their link broke. Both answer.
#[test]
fn s_what_a_server_says_of_itself_is_in_the_view() {
    let (a, b) = (site(1, 0..13, "/a"), site(2, 0..13, "/b"));
    let (old_a, old_b) = (site(1, 0..3, "/a"), site(2, 0..3, "/b"));
    let ask = Ask::last(1, NOW);
    let joined = View::joined(&[View::of(&plus(&[&a, &old_b]), &ask), View::of(&plus(&[&old_a, &b]), &ask)]).unwrap();
    let rows: Vec<Option<(u32, u64)>> = joined.all.rows.iter().map(|row| row.as_ref().map(|row| (row.servers, row.get(2)))).collect();
    assert_eq!(rows[..13], [Some((2, 20)); 13], "both counted all the time and both answered");
    assert_eq!(joined.each.iter().map(|line| line.total.get(2)).collect::<Vec<_>>(), [130, 130]);
}

/// Cells that a file may hold, and the view of them comes back from JSON.
#[test]
fn s_a_view_of_great_numbers_comes_back_from_json() {
    let back = |view: View| View::of_json(&serde_json::from_str(&view.to_json().to_string()).unwrap()) == Some(view);
    let of = |book: &Book| View::of(&Book::of_bytes(&book.to_bytes()).unwrap(), &Ask::last(7, NOW));
    let great = |server: u8| {
        let mut cell = counts(&[(1, 5), (3, MOST), (0x8000, MOST)]);
        cell.hists.entry(1).or_default().0[4] = MOST;
        let sketch = cell.sketches.entry((crowds::PEOPLE, [1; 8])).or_default();
        for register in 0..REGISTERS as u16 { sketch.raise(Mark { register, height: HIGHEST }); }
        one(&key(server, Span::Day, day_of(NOW)), &cell)
    };
    assert!(back(of(&great(1))));
    assert!(back(of(&plus(&[&great(1), &great(2)]))));
    assert!(back(View::joined(&[of(&great(1)), of(&great(2))]).unwrap()));
}

/// A megabyte of cells with one time each would take a hundred.
#[test]
fn s_the_memory_of_sent_histograms_is_what_the_cap_says() {
    let build = |many: u64| {
        let mut bytes = b"AZNB\x01\x00\x01".to_vec();
        bytes.extend_from_slice(&[1; 8]);
        bytes.extend_from_slice(&[0, 0, 1, 0]);
        put(&mut bytes, many);
        for at in 0..many {
            let mut body = vec![0, 0, 0];
            put(&mut body, at);
            body.extend_from_slice(&[1, 2, 3, 1, 20, 1]);
            put(&mut bytes, body.len() as u64);
            bytes.extend_from_slice(&body);
        }
        sealed(bytes)
    };
    assert_eq!(Book::within(&build(50_000), SENT_MEMORY).map(|book| book.cells.len()), Ok(50_000));
    assert_eq!(Book::within(&build(80_000), SENT_MEMORY), Err(Refusal::FileTooBig { max: SENT_MEMORY }));
    // The parts of a cell are counted with the nodes of their maps, which have room for eleven.
    let size = |cell: &Cell| cell.memory() - Cell::default().memory();
    let mut cell = Cell::default();
    cell.hists.entry(1).or_default().count(5);
    assert!(size(&cell) >= 11 * std::mem::size_of::<Hist>() + 8 * BANDS);
    let mut cell = Cell::default();
    cell.tops.insert(1, list(0, &[("/a", 1)]));
    assert!(size(&cell) >= 11 * std::mem::size_of::<TopList>() + std::mem::size_of::<Item>());
}

/// The file is written and renamed, then the folder cannot be opened for the sync (here a right is missing; too many open files does the same).
#[cfg(unix)]
#[test]
fn s_a_change_whose_folder_was_not_synced_is_handed_out_later() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("sec-sync");
    let place = dir.join("a");
    let mut a = Shelf::open(&place, [1; 8]).unwrap();
    fs::set_permissions(&place, fs::Permissions::from_mode(0o300)).unwrap();
    let _ = a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW);
    fs::set_permissions(&place, fs::Permissions::from_mode(0o700)).unwrap();
    let first = a.since(0, 1 << 20).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW).unwrap();
    let second = a.since(first.turn, 1 << 20).unwrap();
    assert_eq!(first.book.cells.len() + second.book.cells.len(), 1);
}

#[test]
fn s_a_clock_far_ahead_for_a_moment_does_not_stop_the_folder() {
    let dir = TestDir::new("sec-2210");
    let mut a = Shelf::open(&dir.join("a"), [1; 8]).unwrap();
    let far = 2_110_000;
    a.put(&one(&key(1, Span::Hour, far), &counts(&[(2, 7)])), far).unwrap();
    a.put(&one(&key(1, Span::Hour, NOW), &counts(&[(2, 7)])), NOW).unwrap();
    assert_eq!(a.read(NOW, NOW + 1).unwrap().cells.len(), 1);
}

/// The one who asks keeps his turn for cells that will be in time, and for all when his own clock is behind; not for one that was made with a
/// clock that was wrong for a moment, or he would get the same page for years.
#[test]
fn s_nobody_waits_for_a_cell_of_a_clock_that_was_wrong() {
    let dir = TestDir::new("sec-ahead");
    let mut b = Shelf::open(&dir.join("b"), [2; 8]).unwrap();
    let mut ahead = |starts: &[u32], now: u32| {
        let books: Vec<Book> = starts.iter().map(|start| one(&key(1, Span::Hour, *start), &counts(&[(2, 7)]))).collect();
        b.put(&plus(&books.iter().collect::<Vec<_>>()), now).unwrap().ahead
    };
    let year = 365 * 24;
    assert_eq!(ahead(&[NOW, NOW + 2], NOW), 0);
    assert_eq!(ahead(&[NOW, NOW + 40], NOW), 1);
    assert_eq!(ahead(&[NOW, NOW + 3 * year], NOW), 0);
    assert_eq!(ahead(&[NOW - 5, NOW], NOW - 2 * year), 2, "the clock here is behind");
}

/// A page that one program asks for all day is hidden; the proxy starts anew; then many new names come.
#[test]
fn s_a_frequent_page_stays_in_the_list_after_a_start() {
    let mut counter = Counter::default();
    counter.note("/health", 10_000, &[1]);
    counter.note("/a", 150, &[1, 2, 3]);
    let mut next = Counter::of(&counter.list(3));
    for at in 0..600 { next.note(&format!("/new/{at}"), 1, &[7]); }
    next.note("/a", 5, &[1, 2, 3]);
    let list = next.list(3);
    assert_eq!((list.items[0].name.as_str(), list.items[0].surely()), ("/a", 155));
}

/// Sums over the cap of names, with hidden names, in any order: every bound, and the floor for the names that are not given.
#[test]
fn t_the_bounds_of_a_sum_over_its_cap() {
    let mut dice = Dice(12);
    let mut truth: BTreeMap<String, u64> = BTreeMap::new();
    let mut parts = vec![TopSum::default(), TopSum::default(), TopSum::default()];
    for at in 0..2_400u64 {
        let mut items = Vec::new();
        let mut floor = 0;
        for place in 0..50 {
            let name = if dice.below(4) == 0 { format!("/often/{}", dice.below(300)) } else { format!("/{}/{place}", dice.below(4_000)) };
            let count = 1 + dice.below(if name.starts_with("/often") { 60 } else { 20 });
            if items.iter().any(|item: &Item| item.name == name) { continue; }
            *truth.entry(name.clone()).or_default() += count;
            if dice.below(8) == 0 { floor = floor.max(count); } else { items.push(Item { name, count, over: 0 }); }
        }
        parts[(at % 3) as usize].add(&TopList { seen: 1_000, floor, items });
    }
    let mut whole = TopSum::default();
    for part in [2, 0, 1] { whole.add_sum(&parts[part]); }
    for most in [200, usize::MAX] {
        let best = whole.best(most);
        let given: std::collections::BTreeSet<&str> = best.iter().map(|best| best.name.as_str()).collect();
        for best in &best { let real = truth[&best.name]; assert!(best.surely() <= real && real <= best.at_most(), "{best:?} {real}"); }
        let floor = whole.floor(most);
        for (name, real) in &truth { assert!(given.contains(name.as_str()) || *real <= floor, "{name} {real}"); }
    }
}

/// Views of parts of the servers, disjoint, against the view of all.
#[test]
fn t_joined_views_of_disjoint_servers_are_the_view_of_all() {
    let mut dice = Dice(5);
    for _ in 0..300 {
        let step = if dice.below(2) == 0 { Span::Hour } else { Span::Day };
        let ask = Ask { from: NOW - 100 - dice.below(24) as u32, to: NOW + 1, step, subject: None };
        let mut parts = vec![Book::default(), Book::default(), Book::default()];
        for _ in 0..80 {
            let server = 1 + dice.below(5) as u8;
            let start = NOW - dice.below(130) as u32;
            let k = if dice.below(3) > 0 { key(server, Span::Hour, start) } else { key(server, Span::Day, day_of(start)) };
            let mut cell = counts(&[(1, 1 + dice.below(3_600)), (2, 1 + dice.below(50)), (0x8000, 1 + dice.below(9))]);
            cell.hists.entry(1).or_default().count(dice.below(1 << 22));
            if k.span == Span::Day {
                cell.sketches.entry((1, [1; 8])).or_default().raise(mark(dice.next()));
                cell.tops.insert(names::PATHS, list(dice.below(4), &[(["/a", "/b", "/c"][dice.below(3) as usize], 5 + dice.below(9))]));
            }
            parts[usize::from(server % 3)].join(&k, &cell, 1);
        }
        let joined = View::joined(&parts.iter().map(|part| View::of(part, &ask)).collect::<Vec<_>>()).unwrap();
        let all = View::of(&plus(&parts.iter().collect::<Vec<_>>()), &ask);
        let rows = |view: &View| view.all.rows.iter().map(|row| row.as_ref().map(|row| (row.servers, row.counts.clone(), row.hists.clone(), row.times.clone()))).collect::<Vec<_>>();
        assert_eq!(rows(&joined), rows(&all));
        assert_eq!((&joined.each, &joined.names), (&all.each, &all.names));
        assert_eq!((&joined.all.total.counts, &joined.all.total.times, joined.all.total.servers), (&all.all.total.counts, &all.all.total.times, all.all.total.servers));
        assert_eq!(View::of_json(&serde_json::from_str(&joined.to_json().to_string()).unwrap()), Some(joined));
    }
}
