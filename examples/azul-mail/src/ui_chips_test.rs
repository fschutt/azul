//! The category chips and the corrections: which one runs, which waits, and what a chip is called.

use super::*;

fn correction(n: u32) -> Correction {
    Correction {
        account: String::from("ada@example.org"),
        folder: String::from("inbox"),
        uids: vec![n],
        category: Category::Updates,
    }
}

#[test]
fn one_correction_runs_at_a_time_and_the_others_wait_in_the_order_they_came() {
    let mut corrections = Corrections::default();
    assert_eq!(corrections.offer(correction(1)), Offered::Start(correction(1)));
    assert_eq!(corrections.offer(correction(2)), Offered::Waits);
    assert_eq!(corrections.offer(correction(3)), Offered::Waits);
    assert_eq!(corrections.done(), Some(correction(2)));
    assert_eq!(corrections.done(), Some(correction(3)));
    assert_eq!(corrections.done(), None);
    // Nothing runs now: the next one starts at once.
    assert_eq!(corrections.offer(correction(4)), Offered::Start(correction(4)));
}

#[test]
fn too_many_waiting_corrections_are_not_taken_and_the_ones_that_wait_are_kept() {
    let mut corrections = Corrections::default();
    assert!(matches!(corrections.offer(correction(0)), Offered::Start(_)));
    for n in 1..=MOST_WAITING as u32 {
        assert_eq!(corrections.offer(correction(n)), Offered::Waits, "{n}");
    }
    assert_eq!(corrections.offer(correction(999)), Offered::Full);
    assert_eq!(corrections.done(), Some(correction(1)));
    assert_eq!(corrections.offer(correction(1000)), Offered::Waits, "a place is free again");
}

#[test]
fn every_category_has_an_icon_and_an_id_of_its_own() {
    let icons: std::collections::BTreeSet<&str> = Category::ALL.iter().map(|c| icon_of(*c)).collect();
    assert_eq!(icons.len(), Category::ALL.len());
    let ids: std::collections::BTreeSet<String> = Category::ALL.iter().map(|c| ids::chip(*c).as_str().to_string()).collect();
    assert_eq!(ids.len(), Category::ALL.len());
    assert!(ids.iter().all(|id| id.starts_with("__azmail_chip_")));
}

#[test]
fn a_category_is_called_by_its_word_in_the_language_of_the_window() {
    let _words = crate::l10n::in_english();
    let names: Vec<String> = Category::ALL.iter().map(|c| name_of(*c)).collect();
    assert_eq!(names, vec!["Primary", "Social", "Promotions", "Updates", "Forums"]);
}
