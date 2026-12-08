//! The room of a phone's rail: the table of heights, the drop from the top, the note that is said once.

use super::*;

/// What the budget of the rule in the module's words gives for a height in whole dp rounded up (the rule is for a window a whole dp high).
fn rule(height: f32) -> usize {
    let slots = ((0.42 * height.ceil() - 144.0) / 48.0).floor();
    (slots.max(0.0) as usize).min(6)
}

#[test]
fn the_budget_is_a_fixed_table_of_heights() {
    let table: [(f32, usize); 20] = [
        (300.0, 0),
        (432.0, 0),
        (456.9, 0),
        (457.0, 1),
        (480.0, 1),
        (540.0, 1),
        (571.0, 2),
        (600.0, 2),
        (640.0, 2),
        (685.0, 3),
        (700.0, 3),
        (740.0, 3),
        (800.0, 4),
        (850.0, 4),
        (891.0, 4),
        (914.3, 5),
        (915.0, 5),
        (1028.0, 6),
        (1200.0, 6),
        (2000.0, 6),
    ];
    for (height, slots) in table {
        assert_eq!(quick_budget(height), slots, "{height} dp");
    }
}

#[test]
fn a_pixel_8_holds_five_and_a_short_phone_holds_fewer() {
    // 2400 px at 2.625 px per dp
    let pixel_8 = 2400.0 / 2.625;
    assert_eq!(quick_budget(pixel_8), 5, "at most five on a Pixel 8");
    assert_eq!(quick_budget(412.0), 0, "a phone on its side is 412 dp high and has no room for any");
}

#[test]
fn the_table_follows_the_rule_in_the_words_of_the_module() {
    // the table rounds each step of the rule down to a whole dp, so at the height of a step itself the rule is still one slot behind
    for height in (300..1300).map(|h| h as f32) {
        let step = QUICK_STEPS_DP.iter().any(|from| (height - from).abs() < 0.5);
        if !step {
            assert_eq!(quick_budget(height), rule(height), "{height} dp");
        }
    }
}

#[test]
fn the_steps_rise_and_the_budget_never_falls_as_the_window_grows() {
    assert!(QUICK_STEPS_DP.windows(2).all(|pair| pair[0] < pair[1]));
    let mut last = 0;
    for height in (0..2000).map(|h| h as f32) {
        let slots = quick_budget(height);
        assert!(slots >= last, "{height} dp");
        last = slots;
    }
    assert_eq!(last, QUICK_MOST);
}

#[test]
fn the_recorded_queries_give_the_same_answer_as_the_height() {
    for height in (0..1400).map(|h| h as f32 + 0.5) {
        let shorter = QUICK_STEPS_DP.map(|from| height < from);
        assert_eq!(quick_budget_from_queries(shorter), quick_budget(height), "{height} dp");
    }
}

#[test]
fn a_button_the_budget_has_no_room_for_is_dropped_from_the_top() {
    let items = ["fill", "percent", "undo", "function", "chart"];
    assert_eq!(fit(&items, 0, 6), &items[..], "all of them fit");
    assert_eq!(fit(&items, 0, 5), &items[..]);
    assert_eq!(fit(&items, 0, 3), &["undo", "function", "chart"], "the last, nearest the thumb, stay");
    assert_eq!(fit(&items, 0, 1), &["chart"]);
    assert!(fit(&items, 0, 0).is_empty());
}

#[test]
fn the_buttons_of_the_app_itself_count_in_the_budget_and_are_never_dropped() {
    let items = ["size", "highlight", "colour"];
    // one of the app's own (the view switch) stands above them
    assert_eq!(fit(&items, 1, 5), &items[..]);
    assert_eq!(fit(&items, 1, 3), &["highlight", "colour"]);
    assert_eq!(fit(&items, 1, 2), &["colour"]);
    assert!(fit(&items, 1, 1).is_empty(), "the app's own button fills the budget");
    assert!(fit(&items, 1, 0).is_empty(), "and stays even when the window holds none (the app puts it in)");
}

#[test]
fn the_number_left_out_is_what_fit_drops() {
    let items = ["a", "b", "c", "d", "e"];
    for fixed in 0..3 {
        for budget in 0..8 {
            assert_eq!(left_out(items.len() + fixed, fixed, budget), items.len() - fit(&items, fixed, budget).len(), "{fixed} of its own, {budget} slots");
        }
    }
}

#[test]
fn the_note_speaks_once_per_change_and_never_for_nothing() {
    let note = RailNote::default();
    assert!(!note.changed(0), "nothing left out: nothing to say");
    assert!(note.changed(2), "two are left out now");
    assert!(!note.changed(2), "the same again: said already");
    assert!(note.changed(1));
    assert!(!note.changed(0), "all fit again: nothing to say");
    assert!(note.changed(2), "left out again after fitting: said again");
}
