use super::{
    cell::{day_of, hour_of, Cell, ServerId, COUNTS, SKETCHES},
    count::{self, crowds, names, times, MOST},
    dice::Dice,
    sketch::mark,
    top::Counter,
};

/// The copies a server hands out while it counts: each one holds everything of the one before.
pub(super) fn copies(dice: &mut Dice, many: usize) -> Vec<Cell> {
    let mut cell = Cell::default();
    let mut paths = Counter::default();
    let key = dice.next().to_be_bytes();
    (0..many)
        .map(|_| {
            for _ in 0..dice.below(6) {
                cell.count(count::REQUESTS, 1 + dice.below(50));
                cell.count(count::BYTES, dice.below(1 << 20));
                cell.count(count::MOST_SOCKETS, dice.below(90));
                cell.hists.entry(times::ANSWER).or_default().count(dice.below(5_000_000));
                paths.note(&format!("/{}", dice.below(70)), 1, &[1, 2, 3]);
                cell.sketches.entry((crowds::PEOPLE, key)).or_default().raise(mark(dice.next()));
            }
            cell.tops.insert(names::PATHS, paths.list(3));
            cell.clone()
        })
        .collect()
}

fn joined(cells: &[&Cell]) -> Cell {
    let mut out = Cell::default();
    cells.iter().for_each(|cell| { out.join(cell); });
    out
}

/// What makes "late, twice and out of order" harmless: joining is the same in every order, in every grouping, and any number of times.
#[test]
fn joining_copies_is_the_same_in_any_order_and_any_number_of_times() {
    let mut dice = Dice(21);
    for _ in 0..60 {
        // Copies of one server, and of a second start of it that lost its file: neither holds the other.
        let (a, b) = (copies(&mut dice, 4), copies(&mut dice, 4));
        let [x, y, z] = [&a[1], &b[3], &a[3]];
        let xy_z = joined(&[&joined(&[x, y]), z]);
        assert_eq!(xy_z, joined(&[x, &joined(&[y, z])]));
        assert_eq!(xy_z, joined(&[z, y, x]));
        assert_eq!(xy_z, joined(&[y, x, z, y, x, z, z]));
        let mut again = xy_z.clone();
        assert!(!again.join(x) && !again.join(y) && !again.join(&xy_z), "nothing is new");
        assert_eq!(again, xy_z);
        assert_eq!(joined(&a.iter().rev().collect::<Vec<_>>()), a[3], "the last copy of one count is all of it");
    }
}

#[test]
fn a_count_is_added_and_a_level_is_raised() {
    let mut cell = Cell::default();
    cell.count(count::REQUESTS, 2);
    cell.count(count::REQUESTS, 3);
    cell.count(count::MOST_SOCKETS, 9);
    cell.count(count::MOST_SOCKETS, 4);
    cell.count(count::BYTES, 0);
    assert_eq!((cell.get(count::REQUESTS), cell.get(count::MOST_SOCKETS), cell.counts.len()), (5, 9, 2));
    cell.count(count::REQUESTS, u64::MAX);
    assert_eq!(cell.get(count::REQUESTS), MOST);
}

#[test]
fn a_cell_that_is_full_keeps_the_same_ids_in_any_order_and_does_not_call_the_others_news() {
    let wide = |from: u16| Cell { counts: (from..from + 200).map(|id| (id, 1)).collect(), ..Cell::default() };
    let (low, high) = (wide(0), wide(150));
    let mut one = low.clone();
    assert!(one.join(&high));
    assert!(!one.join(&high), "what found no room is no news the second time");
    let mut two = high;
    two.join(&low);
    assert_eq!(one, two);
    assert_eq!((one.counts.len(), one.counts.last_key_value()), (COUNTS, Some((&255, &1))));
    let keys = |first: u8| {
        let mut cell = Cell::default();
        (first..first + 6).for_each(|key| { cell.sketches.entry((1, [key; 8])).or_default().raise(mark(u64::from(key) << 50)); });
        cell
    };
    let (mut a, mut b) = (keys(0), keys(5));
    let (c, d) = (a.clone(), b.clone());
    a.join(&d);
    b.join(&c);
    assert_eq!(a, b);
    assert_eq!(a.sketches.len(), SKETCHES);
}

#[test]
fn the_id_of_a_server_is_the_start_of_its_key() {
    let id = ServerId([0, 1, 0xAB, 0xCD, 0xEF, 5, 6, 0xFF]);
    assert_eq!(id.text(), "0001abcdef0506ff");
    assert_eq!(ServerId::parse(&id.text()), Some(id));
    assert_eq!(ServerId::parse("0001abcdef0506ff99887766"), Some(id));
    for text in ["", "0001abcdef0506f", "0001abcdef0506fg", "+1+1+1+1+1+1+1+1", "ääääääää"] {
        assert_eq!(ServerId::parse(text), None, "{text}");
    }
}

#[test]
fn a_day_starts_at_midnight_utc() {
    // 2026-12-22 13:05 UTC
    let hour = hour_of(1_797_944_700);
    assert_eq!((hour, hour % 24), (499_429, 13));
    assert_eq!(day_of(hour), hour - 13);
}
