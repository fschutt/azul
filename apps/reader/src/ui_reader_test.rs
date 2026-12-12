//! The reader's screen parts that need no window: the three tap zones over a phone's page.
//!
//! That the zones are named for a screen reader is not read back here (the node's accessibility
//! info has no getter in the C API): the scenario `reader_phone_taps.json` taps each zone by its
//! id, and the phones' accessibility audit lists their names.

use azul::dom::IdOrClass;

use super::*;

/// The ids of a node.
fn ids_of(dom: &Dom) -> Vec<String> {
    dom.root
        .get_ids_and_classes()
        .iter()
        .filter_map(|c| match c {
            IdOrClass::Id(id) => Some(id.as_str().to_string()),
            IdOrClass::Class(_) => None,
        })
        .collect()
}

#[test]
fn a_phones_page_has_a_left_a_middle_and_a_right_zone() {
    let _words = crate::l10n::in_english();
    let zones = tap_zones(&RefAny::new(0_u8));
    let children = zones.children.as_ref();
    assert_eq!(children.len(), 3);
    let wanted = [ids::ZONE_LEFT, ids::ZONE_MIDDLE, ids::ZONE_RIGHT];
    for (zone, id) in children.iter().zip(wanted) {
        assert_eq!(ids_of(zone), vec![id.as_str().to_string()]);
    }
}

#[test]
fn the_zones_share_the_width_so_that_the_sides_turn_and_the_middle_shows_the_controls() {
    // 30 % either side, 40 % in the middle.
    let side = (chrome::SIDE_SHARE * 100.0).round();
    assert!((side - 30.0).abs() < f32::EPSILON);
    assert!((100.0 - 2.0 * side - 40.0).abs() < f32::EPSILON);
}

/// The reading area of a window of a desktop (`phone` false) or a phone, saying `notice`.
fn area_saying(phone: bool, notice: &str) -> Dom {
    let mut st = AppState::new(
        RefAny::new(0u8),
        std::path::PathBuf::from("."),
        crate::settings::ReadingSettings::default(),
        false,
    );
    st.phone = phone;
    st.notice = notice.to_string();
    pages(&RefAny::new(0u8), &st)
}

fn notice_nodes(area: &Dom) -> Vec<&Dom> {
    area.children
        .as_ref()
        .iter()
        .filter(|c| ids_of(c) == vec![ids::NOTICE.as_str().to_string()])
        .collect()
}

#[test]
fn a_book_open_shows_what_the_app_said_over_the_foot_of_the_page_a_desktop_and_a_phone() {
    let _words = crate::l10n::in_english();
    for phone in [false, true] {
        let area = area_saying(phone, "Saved alice-sample.epub");
        let notices = notice_nodes(&area);
        assert_eq!(notices.len(), 1, "phone {phone}");
        // its words are read back by the scenario (`find_node_by_text` on the saved copy's name): the DOM has no getter for a text
        assert_eq!(notices[0].children.as_ref().len(), 1, "phone {phone}: the line holds its words in one node");
    }
}

#[test]
fn a_book_open_shows_no_line_when_the_app_has_said_nothing() {
    let _words = crate::l10n::in_english();
    for phone in [false, true] {
        assert!(notice_nodes(&area_saying(phone, "")).is_empty(), "phone {phone}");
    }
}

#[test]
fn the_line_is_the_last_child_so_that_it_is_over_the_tap_zones_of_a_phone() {
    let _words = crate::l10n::in_english();
    let area = area_saying(true, "Nothing was saved.");
    let last = area.children.as_ref().last().expect("the area has children");
    assert_eq!(ids_of(last), vec![ids::NOTICE.as_str().to_string()]);
    // and the zones are there, under it
    let zones = area
        .children
        .as_ref()
        .iter()
        .filter(|c| c.children.as_ref().len() == 3 && ids_of(c).is_empty())
        .count();
    assert_eq!(zones, 1);
}
