//! The named styles: six chips with their short names in the order of the styles, the lit chip in the accent, a row of the drawer
//! held to 20 px, and the drawer only while it is open.

use std::path::PathBuf;

use super::*;

#[test]
fn there_is_one_chip_per_style_in_the_order_of_the_styles() {
    assert_eq!(CHIPS.len(), STYLES.len());
    assert!(CHIPS.iter().all(|key| key.starts_with("azwriter-chip-")));
}

#[test]
fn a_lit_chip_is_the_accent_with_its_line_and_the_others_have_no_tile() {
    let lit = chip_css(true);
    assert!(lit.contains("color: system:accent;") && lit.contains("border-bottom: 2px solid system:accent;"), "{lit}");
    let other = chip_css(false);
    assert!(other.contains("background: transparent;") && other.contains("border-bottom: 2px solid transparent;"), "{other}");
    assert!(other.contains(&format!("width: {CHIP_W}px; height: {CHIP_H}px;")), "{other}");
}

#[test]
fn a_rows_sample_keeps_its_style_and_never_grows_past_20_px() {
    assert_eq!(sample_css("font-size: 17px; font-weight: bold;"), "font-size: 17px; font-weight: bold; ");
    assert_eq!(sample_css("font-size: 32px;"), "font-size: 20px; ");
    assert_eq!(sample_css("font-family: monospace;"), "font-family: monospace; ");
}

#[test]
fn the_drawer_of_all_styles_is_there_only_while_it_is_open() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(RefAny::new(()), PathBuf::from("data"), false);
    let app = RefAny::new(());
    assert!(pane(&st, &app).is_none());
    st.styles_open = true;
    assert!(pane(&st, &app).is_some());
}
