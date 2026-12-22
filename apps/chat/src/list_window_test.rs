use super::*;

fn ids(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("m{i}")).collect()
}

/// The true height of a row; the guess is always 50.
fn tall(i: usize) -> f32 {
    20.0 + (i % 7) as f32 * 9.0
}

fn sum(from: usize, to: usize) -> f32 {
    (from..to).map(tall).sum()
}

#[test]
fn a_list_opens_at_its_end_with_some_dozen_rows() {
    let ids = ids(10_000);
    let mut w = ListWindow::at_end();
    w.fit(ids.len(), |i| ids[i].as_str(), |_| 50.0);
    assert_eq!((w.first, w.end), (10_000 - BUILT, 10_000));
    assert!((w.top - (10_000 - BUILT) as f32 * 50.0).abs() < 1.0);
    let mut short = ListWindow::at_end();
    short.fit(3, |i| ids[i].as_str(), |_| 50.0);
    assert_eq!((short.first, short.end, short.top), (0, 3, 0.0));
    let mut empty = ListWindow::at_end();
    empty.fit(0, |_| "", |_| 50.0);
    assert_eq!((empty.first, empty.end), (0, 0));
}

#[test]
fn a_scroll_through_the_whole_list_never_moves_what_is_on_the_screen() {
    let ids = ids(10_000);
    let id = |i: usize| ids[i].as_str();
    let mut w = ListWindow::at_end();
    w.fit(ids.len(), id, |_| 50.0);
    let view = 700.0;
    let mut offset = w.top + sum(w.first, w.end) - view;
    // the row at the top of the screen and how far it is scrolled past, by the true heights
    let seen = |w: &ListWindow, offset: f32| {
        let mut y = w.top;
        for i in w.first..w.end {
            if y + tall(i) > offset {
                return (i, y - offset);
            }
            y += tall(i);
        }
        panic!("the screen shows no row at {offset}");
    };
    let mut steps = 0;
    while offset > 0.0 {
        offset = (offset - 300.0).max(0.0);
        let before = if w.top <= offset { Some(seen(&w, offset)) } else { None };
        while let Some(Want::Above(first)) = w.want(offset, view, sum(w.first, w.end)) {
            offset += w.extend_above(first, sum(first, w.first), id);
        }
        assert!(w.end - w.first <= MOST);
        assert!(w.top >= 0.0 && w.top <= offset, "the screen never shows the empty room: {} {offset}", w.top);
        if let Some((row, y)) = before {
            let (now, there) = seen(&w, offset);
            assert_eq!(now, row);
            assert!((there - y).abs() < 1.5, "row {row} moved from {y} to {there}");
        }
        steps += 1;
        assert!(steps < 5_000);
    }
    assert_eq!((w.first, w.top), (0, 0.0), "the first message is the top of the list");
    // and down again
    while w.end < ids.len() {
        offset += 300.0;
        let before = seen(&w, offset);
        while let Some(Want::Below(end)) = w.want(offset, view, sum(w.first, w.end)) {
            let from = w.first;
            w.extend_below(end, id, |to| sum(from, to));
        }
        let now = seen(&w, offset);
        assert_eq!(now.0, before.0);
        assert!((now.1 - before.1).abs() < 1.5);
    }
}

#[test]
fn a_list_that_follows_goes_along_and_one_that_was_scrolled_up_stays() {
    let ids = ids(400);
    let id = |i: usize| ids[i].as_str();
    let mut w = ListWindow::at_end();
    w.fit(300, id, |_| 50.0);
    let top = w.top;
    w.fit(301, id, |_| 50.0);
    assert_eq!((w.first, w.end, w.top), (300 - BUILT, 301, top), "one more row, nothing let go");
    w.fit(300 - BUILT + MOST + 1, id, |_| 50.0);
    assert_eq!(w.end - w.first, BUILT, "many more: the old ones go");
    w.go_to(20, 400, id, |_| 50.0);
    assert!(w.first <= 20 && w.end > 20 && !w.follows);
    let was = w.clone();
    w.fit(400, id, |_| 50.0);
    assert_eq!((w.first, w.end), (was.first, was.end));
}

#[test]
fn older_messages_that_arrive_late_do_not_change_what_is_shown() {
    let new = ids(200);
    let mut w = ListWindow::at_end();
    w.fit(200, |i| new[i].as_str(), |_| 50.0);
    let mut all: Vec<String> = (0..30).map(|i| format!("old{i}")).collect();
    all.extend(new.iter().cloned());
    w.fit(all.len(), |i| all[i].as_str(), |_| 50.0);
    assert_eq!(all[w.first], new[200 - BUILT]);
    assert_eq!(w.end, all.len());
}

#[test]
fn a_list_that_is_thrown_far_shows_the_rows_that_belong_there() {
    let ids = ids(10_000);
    let id = |i: usize| ids[i].as_str();
    let mut w = ListWindow::at_end();
    w.fit(ids.len(), id, |_| 50.0);
    let view = 700.0;
    let built = sum(w.first, w.end);
    assert!(!w.catch_up(w.top + 10.0, view, built, id, |_| 50.0), "near the rows nothing is thrown away");
    assert!(w.catch_up(250_000.0, view, built, id, |_| 50.0));
    let row = 250_000 / 50;
    assert!(w.first < row && w.end > row, "{} {}", w.first, w.end);
    assert!(w.top <= 250_000.0 && w.top + sum(w.first, w.end) > 250_000.0 + view, "the screen is filled: {}", w.top);
    assert!(w.catch_up(400_000.0, view, sum(w.first, w.end), id, |_| 50.0));
    assert!((w.first..w.end).contains(&8_000));
    assert!(w.catch_up(0.0, view, sum(w.first, w.end), id, |_| 50.0));
    assert_eq!((w.first, w.top), (0, 0.0));
    assert!(!w.follows);
}

#[test]
fn a_jump_of_a_screen_or_two_builds_as_many_rows_as_it_needs() {
    let ids = ids(1_000);
    let id = |i: usize| ids[i].as_str();
    let mut w = ListWindow::at_end();
    w.fit(ids.len(), id, |_| 50.0);
    let view = 700.0;
    let offset = w.top - 1_000.0;
    let Some(Want::Above(first)) = w.want(offset, view, sum(w.first, w.end)) else { panic!("rows are wanted above") };
    let reach = w.reach_above(first, offset - view, |_| 50.0);
    assert!(reach <= first, "never fewer than a step");
    assert_eq!(reach, w.first - 34, "1700 px at 50 a row");
    assert_eq!(w.reach_above(first, w.top + 1.0, |_| 50.0), first, "near: a step");
    let mut top = ListWindow::default();
    top.go_to(0, 1_000, id, |_| 50.0);
    let built = sum(0, top.end);
    assert_eq!(top.reach_below(top.end + STEP, built, built + 2_000.0, |_| 50.0), top.end + 40);
    assert_eq!(top.reach_below(top.end + STEP, built, 0.0, |_| 50.0), top.end + STEP);
    assert_eq!(top.reach_below(5_000, built, 0.0, |_| 50.0), 1_000, "the list ends");
}
