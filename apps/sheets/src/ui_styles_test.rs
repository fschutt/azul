//! The cell styles in the window: a chip in the accent with its line when it is lit, the rows 40 px tall, every style with a look, and
//! the drawer with one row per style.

use std::path::PathBuf;

use super::*;

#[test]
fn a_lit_chip_is_the_accent_with_its_line_and_the_others_have_no_tile() {
    let lit = chip_css(true);
    assert!(lit.contains("color: system:accent;") && lit.contains("border-bottom: 2px solid system:accent;"), "{lit}");
    let other = chip_css(false);
    assert!(other.contains("background: transparent;") && other.contains("border-bottom: 2px solid transparent;"), "{other}");
    assert!(other.contains(&format!("height: {CHIP_H}px; min-width: {CHIP_W}px;")), "{other}");
    assert!(other.contains("font-size: 13px;"), "{other}");
}

#[test]
fn a_row_is_forty_pixels_tall_on_a_desktop_and_the_cursors_style_stands_on_the_selection() {
    assert!(row_css(40, false).contains("height: 40px;") && row_css(40, false).contains("background: transparent;"));
    assert!(row_css(40, true).contains("background: system:selection-background-inactive;"));
    assert_eq!(azul_appkit::drawer::row_px(false), 40);
}

#[test]
fn no_name_is_set_larger_than_twenty_pixels() {
    for index in 0..NAMES.len() {
        let look = look_css(index);
        let size = look
            .split(';')
            .find_map(|decl| decl.trim().strip_prefix("font-size:")?.trim().strip_suffix("px")?.trim().parse::<f32>().ok());
        assert!(size.map_or(true, |px| px <= 20.0), "{look}");
    }
    assert!(look_css(5).contains("font-weight: bold;"));
}

#[test]
fn the_drawer_has_a_row_for_every_style() {
    let _words = crate::l10n::in_english();
    let s = AppState::new(PathBuf::from("data"));
    let app = RefAny::new(());
    let dom = drawer(&s, &app);
    assert_eq!(dom.children.as_ref().len(), NAMES.len());
}

#[test]
fn the_chips_stand_in_four_columns_of_two_cells() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let dom = chips(&app, Some(1));
    assert_eq!(dom.children.as_ref().len(), 4);
    assert!(dom.children.as_ref().iter().all(|column| column.children.as_ref().len() == 2));
}
