//! What a deck file must be to be read: a stranger's file never reaches the editor with no slide,
//! or with more than the cap.

use super::*;

fn json_of(deck: &Deck) -> String {
    deck.to_json()
}

#[test]
fn a_deck_with_slides_reads_back() {
    let deck = sample_deck("d", Theme::office());
    let back = Deck::from_json(&json_of(&deck)).expect("a deck");
    assert_eq!(back, deck);
}

#[test]
fn a_deck_with_no_slide_is_refused_because_the_editor_indexes_the_current_slide() {
    let mut deck = sample_deck("d", Theme::office());
    deck.slides.clear();
    let said = Deck::from_json(&json_of(&deck)).expect_err("no slide");
    assert!(said.contains("at least one slide"), "{said}");
}

#[test]
fn a_deck_with_more_slides_than_the_cap_is_refused_with_both_numbers() {
    let mut deck = sample_deck("d", Theme::office());
    let first = deck.slides[0].clone();
    while deck.slides.len() <= crate::limits::MAX_SLIDES {
        deck.slides.push(first.clone());
    }
    let said = Deck::from_json(&json_of(&deck)).expect_err("too many");
    assert!(said.contains(&crate::limits::MAX_SLIDES.to_string()), "{said}");
    assert!(said.contains(&deck.slides.len().to_string()), "{said}");
}

#[test]
fn a_deck_of_exactly_the_cap_is_read() {
    let mut deck = sample_deck("d", Theme::office());
    let first = deck.slides[0].clone();
    deck.slides.truncate(1);
    while deck.slides.len() < crate::limits::MAX_SLIDES {
        deck.slides.push(first.clone());
    }
    assert!(Deck::from_json(&json_of(&deck)).is_ok());
}

#[test]
fn a_file_of_another_format_or_a_newer_version_is_still_refused() {
    let mut deck = sample_deck("d", Theme::office());
    deck.format = String::from("something.else");
    assert!(Deck::from_json(&json_of(&deck)).is_err());
    let mut newer = sample_deck("d", Theme::office());
    newer.version = DECK_VERSION + 1;
    assert!(Deck::from_json(&json_of(&newer)).is_err());
}

#[test]
fn the_showcase_deck_reads_as_a_show_file_and_is_the_festival_plan_of_four_slides() {
    let deck = showcase_deck("showcase-1");
    assert_eq!(deck.id, "showcase-1", "it is a deck of its own, not the id of the file");
    assert_eq!(deck.title, "Harbor Lights Festival");
    let titles: Vec<String> = deck.slides.iter().map(Slide::title).collect();
    assert_eq!(
        titles,
        ["Harbor Lights Festival", "Three days on the waterfront", "The weekend schedule", "Thank you"]
    );
    assert!(Deck::from_json(SHOWCASE).is_ok(), "the file reads as any other .show file; the stand-in is for nothing");
}
