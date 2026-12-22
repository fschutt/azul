use super::{
    cell::Cell,
    cell_test::copies,
    count::{self, crowds, names, times},
    dice::Dice,
    fold::Total,
    sketch::mark,
};

fn sum<'a>(cells: impl IntoIterator<Item = &'a Cell>) -> Total {
    let mut out = Total::default();
    cells.into_iter().for_each(|cell| out.add(cell));
    out
}

#[test]
fn adding_servers_is_the_same_in_any_order_and_any_grouping() {
    let mut dice = Dice(34);
    let cells: Vec<Cell> = (0..12).filter_map(|_| copies(&mut dice, 3).pop()).collect();
    let whole = sum(&cells);
    assert_eq!(whole, sum(cells.iter().rev()));
    let mut halves = sum(&cells[..5]);
    halves.add_total(&sum(&cells[5..]));
    assert_eq!(whole, halves);
    assert_eq!(whole.get(count::REQUESTS), cells.iter().map(|cell| cell.get(count::REQUESTS)).sum::<u64>());
    assert_eq!(whole.get(count::MOST_SOCKETS), cells.iter().map(|cell| cell.get(count::MOST_SOCKETS)).max().unwrap());
    assert_eq!(whole.tops[&names::PATHS].seen(), cells.iter().map(|cell| cell.tops[&names::PATHS].seen).sum::<u64>());
    let times: u64 = cells.iter().filter_map(|cell| cell.hists.get(&times::ANSWER)).map(super::hist::Hist::total).sum();
    assert_eq!(whole.hists[&times::ANSWER].total(), times);
    assert!(whole.time(times::ANSWER, 50) <= whole.time(times::ANSWER, 95));
}

#[test]
fn visitors_of_one_day_are_a_union_and_visitors_of_two_days_a_sum() {
    let day = |key: u8, visitors: std::ops::Range<u64>| {
        let mut cell = Cell::default();
        // The key of the day changes the hash of the same visitor.
        visitors.for_each(|one| { cell.sketches.entry((crowds::PEOPLE, [key; 8])).or_default().raise(mark(Dice(one ^ u64::from(key) << 32).next())); });
        cell
    };
    let near = |value: Option<u64>, want: u64| assert!(value.unwrap().abs_diff(want) <= want / 20, "{value:?} for {want}");
    near(sum(&[day(1, 0..800), day(1, 400..1_200)]).crowd(crowds::PEOPLE), 1_200);
    near(sum(&[day(1, 0..800), day(2, 0..800)]).crowd(crowds::PEOPLE), 1_600);
    let one = sum(&[day(1, 0..10)]);
    assert_eq!(one.crowd(crowds::ROBOTS), None, "nobody looked for robots: that is not zero robots");
    assert_eq!(one.crowds().collect::<Vec<_>>(), [crowds::PEOPLE]);
}
