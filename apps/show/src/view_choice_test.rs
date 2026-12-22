use super::*;

#[test]
fn a_deck_opens_in_the_flow_and_one_from_powerpoint_on_its_slides_but_on_a_phone() {
    assert_eq!(start_view(Origin::Own, None, false), View::Flow);
    assert_eq!(start_view(Origin::Own, None, true), View::Flow);
    assert_eq!(start_view(Origin::PowerPoint, None, false), View::Slides);
    assert_eq!(start_view(Origin::PowerPoint, None, true), View::Flow, "a phone shows the text first");
    for phone in [false, true] {
        assert_eq!(start_view(Origin::Own, Some(View::Slides), phone), View::Slides, "the choice wins");
        assert_eq!(start_view(Origin::PowerPoint, Some(View::Slides), phone), View::Slides, "the choice wins");
        assert_eq!(start_view(Origin::PowerPoint, Some(View::Flow), phone), View::Flow);
    }
}

#[test]
fn the_choice_is_kept_per_deck_and_the_last_one_counts() {
    let one = keep(None, "a-1", View::Slides).expect("kept");
    let two = keep(Some(&one), "b-2", View::Flow).expect("kept");
    assert_eq!(chosen(Some(&two), "a-1"), Some(View::Slides));
    assert_eq!(chosen(Some(&two), "b-2"), Some(View::Flow));
    assert_eq!(chosen(Some(&two), "c-3"), None);
    let three = keep(Some(&two), "a-1", View::Flow).expect("kept");
    assert_eq!(chosen(Some(&three), "a-1"), Some(View::Flow));
    assert_eq!(three.matches("a-1").count(), 1, "one choice per deck: {three}");
    assert_eq!(chosen(None, "a-1"), None);
}

#[test]
fn a_look_at_the_sorter_or_the_notes_page_is_no_choice() {
    assert_eq!(keep(Some("a=flow"), "a", View::Sorter), None);
    assert_eq!(keep(Some("a=flow"), "a", View::NotesPage), None);
}

#[test]
fn the_list_has_a_cap_and_forgets_the_oldest() {
    let mut value = String::new();
    for n in 0..MAX_KEPT + 5 {
        value = keep(Some(&value), &format!("deck-{n}"), View::Slides).expect("kept");
    }
    assert_eq!(value.split(' ').count(), MAX_KEPT);
    assert_eq!(chosen(Some(&value), "deck-4"), None);
    assert_eq!(chosen(Some(&value), "deck-5"), Some(View::Slides));
    assert_eq!(chosen(Some(&value), &format!("deck-{}", MAX_KEPT + 4)), Some(View::Slides));
}

#[test]
fn a_damaged_value_and_an_id_that_is_no_word_do_no_harm() {
    let kept = Some("=flow a=nonsense  b =slides c=flow=slides d=slides");
    assert_eq!(chosen(kept, "a"), None);
    assert_eq!(chosen(kept, "d"), Some(View::Slides));
    assert_eq!(keep(kept, "two words", View::Flow), None);
    assert_eq!(keep(kept, "a=b", View::Flow), None);
    assert_eq!(keep(kept, "", View::Flow), None);
    assert_eq!(keep(kept, &"x".repeat(101), View::Flow), None);
    let next = keep(kept, "e", View::Flow).expect("kept");
    assert_eq!(chosen(Some(&next), "d"), Some(View::Slides), "{next}");
    assert_eq!(chosen(Some(&next), "e"), Some(View::Flow));
}
