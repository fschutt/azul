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
fn a_phone_and_a_touch_platform_keep_the_band_in_one_row_and_a_pointer_on_a_desktop_does_not() {
    assert!(band_in_one_row(true, false), "a phone's form");
    assert!(band_in_one_row(false, true), "a tablet on Android or iOS");
    assert!(band_in_one_row(true, true));
    assert!(!band_in_one_row(false, false), "a desktop window");
}
