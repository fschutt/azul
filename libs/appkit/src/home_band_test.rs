//! The ids a band gives its parts: a scenario finds the lines and the grid by them.

use super::*;

#[test]
fn the_lines_of_a_band_have_the_id_of_the_band_and_their_row() {
    assert_eq!(band_line_id("__azwriter_band", "context"), "__azwriter_band_context");
    assert_eq!(band_line_id("__azwriter_band", "thing"), "__azwriter_band_thing");
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.get_ids_and_classes().as_ref().iter().any(|c| matches!(c, azul::dom::IdOrClass::Id(name) if name.as_str() == id)) || dom.children.as_ref().iter().any(|c| has_id(c, id))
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

#[test]
fn a_band_holds_its_lines_and_its_search_beside_the_quadrant_on_every_form() {
    // The children of the band are its text column and, on a phone, the quadrant: setting the quadrant as the only child left a desktop band
    // empty and a phone's band without its lines and its search.
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    for phone in [false, true] {
        let dom = HomeBand::create(
            "b",
            Row::Edit(Binding::create("b_name", "A1", "name")),
            Row::Edit(Binding::create("b_formula", "=1+2", "formula")),
            Dom::create_div().with_id(AzString::from("b_search")),
        )
        .with_buttons(vec![Dom::create_div()])
        .with_phone(phone)
        .dom();
        for id in ["b_name", "b_formula", "b_search"] {
            assert!(has_id(&dom, id), "phone {phone}: the band has {id}");
        }
        assert_eq!(has_id(&dom, "b_buttons"), phone, "phone {phone}: the quadrant is a phone's");
    }
}
