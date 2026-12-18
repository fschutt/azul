//! The ids a band gives its parts: a scenario finds the lines and the grid by them.

use super::*;

#[test]
fn the_lines_of_a_band_have_the_id_of_the_band_and_their_row() {
    assert_eq!(band_line_id("__azwriter_band", "context"), "__azwriter_band_context");
    assert_eq!(band_line_id("__azwriter_band", "thing"), "__azwriter_band_thing");
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.get_ids_and_classes().as_ref().iter().any(|c| c.as_id() == Some(id)) || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

fn band(phone: bool) -> Dom {
    HomeBand::create("b", Row::Hidden, Row::Text("T".to_string()), Dom::create_div())
        .with_buttons(vec![Dom::create_div()])
        .with_phone(phone)
        .dom()
}

#[test]
fn the_quadrant_is_a_phones_and_a_desktop_band_has_none() {
    assert!(!has_id(&band(false), "b_buttons"), "a desktop has no grid of four buttons");
    assert!(has_id(&band(true), "b_buttons"), "a phone has the quadrant");
}
