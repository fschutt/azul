//! The count the band's search line shows: how many places hold the word and which one is shown.

use super::*;
use crate::model::{sample_deck, Theme};

fn deck() -> Deck {
    let mut d = sample_deck("tally", Theme::office());
    d.slides[0].notes = String::from("A zebra on the first slide.");
    d.slides[1].notes = String::from("Another zebra.");
    d
}

#[test]
fn the_count_is_every_place_that_holds_the_word_and_the_position_of_the_shown_one() {
    let d = deck();
    let any = TextMatch::default();
    assert_eq!(tally(&d, Some(Place { slide: 0, element: None }), "zebra", any), (2, 1));
    assert_eq!(tally(&d, Some(Place { slide: 1, element: None }), "zebra", any), (2, 2));
    assert_eq!(tally(&d, None, "zebra", any), (2, 0), "no place shown yet");
}

#[test]
fn an_empty_or_unknown_word_counts_nothing() {
    let d = deck();
    let any = TextMatch::default();
    assert_eq!(tally(&d, None, "", any), (0, 0));
    assert_eq!(tally(&d, None, "quagga", any), (0, 0));
}
