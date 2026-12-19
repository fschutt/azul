use super::*;
use crate::engine::{CellBorders, DEFAULT_FONT_SIZE};

/// A cell style that has everything the patches of the style at `index` set.
fn with(index: usize) -> CellStyle {
    let mut style = CellStyle::default();
    for patch in patches(index) {
        match patch {
            StylePatch::Bold(on) => style.bold = on,
            StylePatch::Italic(on) => style.italic = on,
            StylePatch::NumberFormat(code) => style.num_fmt = code,
            StylePatch::HAlign(align) => style.h_align = align,
            StylePatch::FontSize(size) => style.font_size = size,
            StylePatch::FontColor(color) => style.font_color = color,
            StylePatch::Fill(color) => style.fill = color,
            StylePatch::Borders { preset: BorderPreset::Top, color } => {
                style.borders = CellBorders { top: Some(color), ..style.borders.clone() };
            }
            StylePatch::Borders { preset: BorderPreset::Bottom, color } => {
                style.borders = CellBorders { bottom: Some(color), ..style.borders.clone() };
            }
            _ => {}
        }
    }
    style
}

#[test]
fn every_name_has_a_style_and_the_seven_chips_come_first() {
    assert_eq!(NAMES.len(), SAMPLES.len());
    for index in 0..NAMES.len() {
        assert!(!patches(index).is_empty(), "{}", NAMES[index]);
    }
    assert!(patches(NAMES.len()).is_empty());
    assert_eq!(&NAMES[..CHIPS], ["azsheets-text", "azsheets-number", "azsheets-style-money", "azsheets-percent", "azsheets-date", "azsheets-heading", "azsheets-total"]);
}

#[test]
fn a_cell_that_has_the_properties_of_a_style_is_lit_with_that_style() {
    for index in 0..NAMES.len() {
        assert_eq!(lit(&with(index)), Some(index), "{}", NAMES[index]);
    }
}

#[test]
fn a_plain_cell_is_text_and_a_bold_figure_that_is_no_total_has_no_style() {
    assert_eq!(lit(&CellStyle::default()), Some(TEXT));
    let bold = CellStyle { bold: true, ..CellStyle::default() };
    assert_eq!(lit(&bold), None);
}

#[test]
fn the_text_style_takes_weight_slant_color_and_fill_away_and_the_formats_leave_them() {
    let patches_of_text = patches(TEXT);
    assert!(patches_of_text.contains(&StylePatch::Bold(false)));
    assert!(patches_of_text.contains(&StylePatch::Fill(None)));
    assert_eq!(patches(MONEY), vec![StylePatch::NumberFormat(String::from("\"$\"#,##0.00"))]);
    assert_eq!(patches(PERCENT), vec![StylePatch::NumberFormat(String::from("0.00%"))]);
}

#[test]
fn heading_and_total_are_told_apart_by_their_line_and_a_font_size_of_the_default_is_text() {
    let heading = with(5);
    assert_ne!(heading.font_size, DEFAULT_FONT_SIZE);
    assert_eq!(lit(&heading), Some(5));
    assert_eq!(lit(&with(6)), Some(6));
}
