//! The sizes and the CSS of the edit line.

use super::*;

#[test]
fn a_bigger_form_has_a_bigger_text_a_taller_line_and_a_bigger_pencil() {
    for phone in [false, true] {
        let [small, medium, big] = [EditLineSize::Small, EditLineSize::Medium, EditLineSize::Big].map(|s| metrics(s, phone));
        assert!(small.font_px < medium.font_px && medium.font_px < big.font_px, "phone: {phone}");
        assert!(small.min_height_px < medium.min_height_px && medium.min_height_px < big.min_height_px);
        assert!(small.pencil_px < medium.pencil_px && medium.pencil_px < big.pencil_px);
    }
}

#[test]
fn a_phones_line_is_larger_than_a_desktops_in_every_form() {
    for size in [EditLineSize::Small, EditLineSize::Medium, EditLineSize::Big] {
        let (phone, desktop) = (metrics(size, true), metrics(size, false));
        assert!(phone.font_px > desktop.font_px && phone.min_height_px > desktop.min_height_px, "{size:?}");
    }
}

#[test]
fn the_text_of_a_line_is_at_least_as_tall_as_its_font() {
    for phone in [false, true] {
        for size in [EditLineSize::Small, EditLineSize::Medium, EditLineSize::Big] {
            let m = metrics(size, phone);
            assert!(m.min_height_px > m.font_px, "{size:?} on a phone: {phone}");
        }
    }
}

#[test]
fn the_container_keeps_what_a_field_needs_and_leaves_out_its_face() {
    let css = container_css(metrics(EditLineSize::Big, true), false, false, 700);
    for kept in ["position: relative", "cursor: text", "box-sizing: border-box", "flex-grow: 1", "min-height: 38px", "font-size: 30px"] {
        assert!(css.contains(kept), "{kept}: {css}");
    }
    assert!(css.contains("background: transparent") && css.contains("border: none"), "no face: {css}");
    assert!(css.contains("font-weight: 700") && css.contains("color: system:text"), "{css}");
    assert!(!css.contains("monospace"));
}

#[test]
fn the_form_asked_for_changes_the_ink_and_the_family() {
    let css = container_css(metrics(EditLineSize::Small, false), true, true, 600);
    assert!(css.contains("font-family: monospace") && css.contains("color: system:accent"), "{css}");
}

#[test]
fn the_text_of_a_line_scrolls_sideways_on_one_line() {
    for needed in ["overflow-x: auto", "white-space: pre", "scrollbar-width: none", "display: block"] {
        assert!(LABEL_CSS.contains(needed), "{needed}");
    }
}

#[test]
fn the_grid_of_a_band_holds_four_buttons_and_leaves_out_the_rest() {
    assert_eq!(GRID_BUTTONS, 4);
    for (handed_in, shown) in [(0, 0), (1, 1), (3, 3), (4, 4), (5, 4), (400, 4)] {
        assert_eq!(grid_cells(handed_in), shown, "{handed_in} buttons");
    }
}

#[test]
fn a_phone_and_a_touch_platform_have_the_compact_band_and_a_pointer_on_a_desktop_does_not() {
    assert!(band_is_compact(true, false), "a phone's form");
    assert!(band_is_compact(false, true), "a tablet on Android or iOS");
    assert!(band_is_compact(true, true));
    assert!(!band_is_compact(false, false), "a desktop window");
}

#[test]
fn every_band_has_pencils_in_front_of_the_lines_that_can_be_changed() {
    for (phone, touch) in [(false, false), (true, false), (false, true), (true, true)] {
        assert!(band_has_pencils(phone, touch), "phone {phone}, touch {touch}");
    }
}

#[test]
fn the_search_line_is_a_line_of_italic_calmet_with_no_box() {
    let css = search_css(metrics(EditLineSize::Small, false));
    assert!(css.contains("font-style: italic") && css.contains("\"Calmet UI\""), "{css}");
    assert!(css.contains("border: none") && css.contains("background: transparent"), "no box: {css}");
    assert_eq!(SEARCH_FONT_CSS.matches("italic").count(), 1);
}

#[test]
fn the_search_line_is_as_tall_as_the_third_row_of_the_band_and_a_phones_is_a_finger_tall() {
    assert_eq!(search_metrics(false).min_height_px, 30);
    assert_eq!(search_metrics(true).min_height_px, 40);
    assert!(search_metrics(true).font_px > search_metrics(false).font_px);
    let rows = metrics(EditLineSize::Small, false).min_height_px + metrics(EditLineSize::Big, false).min_height_px
        + search_metrics(false).min_height_px;
    assert!(rows <= BAND_PX, "the three lines of a desktop's band ({rows} dp) fit its {BAND_PX} dp");
}

#[test]
fn the_quick_actions_at_the_end_of_the_search_line_are_at_most_six() {
    assert_eq!(quick_cells(3), 3);
    assert_eq!(quick_cells(QUICK_MAX), QUICK_MAX);
    assert_eq!(quick_cells(40), QUICK_MAX, "the rest is left out");
    assert!(QUICK_CELL_PX >= QUICK_GLYPH_PX);
}

const _: () = assert!(BAND_QUADRANT_HEIGHT_PX <= BAND_PX, "the two rows of cells fit the band");
const _: () = assert!(BAND_FACE_PX < BAND_CELL_PX, "the four faces stand apart");

#[test]
fn the_quadrant_is_four_cells_of_48_dp_with_a_face_of_40_dp_in_a_band_of_106_dp() {
    assert_eq!(BAND_CELL_PX, 48, "Material asks 48 dp, Apple 44 pt");
    assert_eq!(BAND_FACE_PX, 40);
    assert_eq!(BAND_PX, 106);
    assert_eq!(BAND_QUADRANT_HEIGHT_PX, 96);
    assert_eq!(BAND_QUADRANT_PX, 2 * 48 + 8);
}

#[test]
fn a_412_dp_phone_leaves_the_title_248_dp_the_rail_takes_36() {
    assert_eq!(band_text_room(412), 284, "a band as wide as the window, which a phone's is not");
    assert_eq!(PHONE_RAIL_PX, 36);
    assert_eq!(phone_text_room(412), 248);
    assert_eq!(phone_text_room(360), 196, "a narrow phone");
    assert_eq!(band_text_room(100), 0, "a band narrower than the quadrant leaves nothing, and does not wrap around");
    assert_eq!(phone_text_room(0), 0);
}

#[test]
fn the_text_column_of_a_compact_band_fits_the_band_with_a_title_of_two_lines() {
    // no small line: the title has two lines, then the search bar
    assert_eq!(title_lines(false), 2);
    assert_eq!(title_height_px(26, 2), 60);
    assert_eq!(text_column_px(false), 60 + 40);
    // a small line over the title: the title keeps one line
    assert_eq!(title_lines(true), 1);
    assert_eq!(text_column_px(true), 20 + 30 + 40);
    for has_context in [false, true] {
        assert!(text_column_px(has_context) <= BAND_PX, "has a small line: {has_context}");
    }
}

#[test]
fn a_small_line_and_a_title_of_two_lines_would_not_fit_which_is_why_the_title_keeps_one() {
    let both = metrics(EditLineSize::Small, false).min_height_px + title_height_px(metrics(EditLineSize::Big, false).font_px, 2) + BAND_SEARCH_PX;
    assert!(both > BAND_PX, "{both}");
}

#[test]
fn up_to_four_commands_have_a_slot_each_and_more_than_four_put_the_rest_in_the_fourth_slot() {
    for n in 0..=4 {
        assert_eq!(band_slots(n), BandSlots { direct: n, in_menu: 0 }, "{n} commands");
    }
    assert_eq!(band_slots(5), BandSlots { direct: 3, in_menu: 2 }, "three slots and a menu of the other two");
    assert_eq!(band_slots(9), BandSlots { direct: 3, in_menu: 6 });
    for n in 0..=40 {
        let slots = band_slots(n);
        assert_eq!(slots.direct + slots.in_menu, n, "no command is lost");
        assert!(slots.direct + usize::from(slots.in_menu > 0) <= GRID_BUTTONS, "the menu takes a slot: {n} commands");
    }
    assert_eq!(MENU_SLOT, 3, "the bottom right");
}

#[test]
fn the_headings_of_a_band_are_calmet_uis_regular_weight() {
    assert_eq!(HEADING_WEIGHT, 400);
}
