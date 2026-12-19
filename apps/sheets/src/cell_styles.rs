//! The named cell styles of the Home tab: Text, Number, Money, Percent, Date, Heading and Total are the chips of the Styles group, Good
//! and Bad stand in the list of all styles beside them. A style is what it sets on a cell: the number format, the alignment, the weight
//! and the slant, the text color, the fill (and, for Heading and Total, the size and a line). Applying one sets those on the selected
//! cells with the same `Command::Styles` the buttons of the ribbon use; a cell keeps no name of its style, the chip of a cell is the
//! style whose properties the cell has.

use crate::engine::{BorderPreset, CellStyle, HAlign, StylePatch};

/// The names of the styles, in the order of the chips and then of the list: keys of AzSheets' resources.
pub(crate) static NAMES: [&str; 9] = [
    "azsheets-text",
    "azsheets-number",
    "azsheets-style-money",
    "azsheets-percent",
    "azsheets-date",
    "azsheets-heading",
    "azsheets-total",
    "azsheets-good",
    "azsheets-bad",
];

/// The styles that have a chip in the ribbon: the first [`CHIPS`] of [`NAMES`]. The others are in the list of all styles only.
pub(crate) const CHIPS: usize = 7;

/// The index of the Text style, the plain cell (the tests name it; the code finds it as the style of a plain cell).
#[cfg(test)]
pub(crate) const TEXT: usize = 0;
/// The index of the Money style.
pub(crate) const MONEY: usize = 2;
/// The index of the Percent style.
pub(crate) const PERCENT: usize = 3;

/// The number format code of the Number style.
const NUMBER_FORMAT: &str = "#,##0.00";
/// The number format code of the Money style.
const MONEY_FORMAT: &str = "\"$\"#,##0.00";
/// The number format code of the Percent style.
const PERCENT_FORMAT: &str = "0.00%";
/// The number format code of the Date style.
const DATE_FORMAT: &str = "yyyy-mm-dd";

/// A sample of what the number format of a style makes of a value, for the list of all styles; empty for a style with no format.
pub(crate) static SAMPLES: [&str; 9] = ["", "1,234.50", "$1,234.50", "12.50%", "2027-01-31", "", "", "", ""];

/// What the style at `index` sets on a cell: empty for an index that names no style.
#[must_use]
pub(crate) fn patches(index: usize) -> Vec<StylePatch> {
    let format = |code: &str| StylePatch::NumberFormat(String::from(code));
    let ink = |hex: &str| StylePatch::FontColor(Some(String::from(hex)));
    let fill = |hex: &str| StylePatch::Fill(Some(String::from(hex)));
    match index {
        0 => vec![
            format("general"),
            StylePatch::HAlign(HAlign::General),
            StylePatch::Bold(false),
            StylePatch::Italic(false),
            StylePatch::FontColor(None),
            StylePatch::Fill(None),
        ],
        1 => vec![format(NUMBER_FORMAT)],
        2 => vec![format(MONEY_FORMAT)],
        3 => vec![format(PERCENT_FORMAT)],
        4 => vec![format(DATE_FORMAT)],
        5 => vec![
            StylePatch::Bold(true),
            StylePatch::FontSize(15),
            StylePatch::Borders { preset: BorderPreset::Bottom, color: String::from("#4472C4") },
        ],
        6 => vec![StylePatch::Bold(true), StylePatch::Borders { preset: BorderPreset::Top, color: String::from("#000000") }],
        7 => vec![fill("#C6EFCE"), ink("#006100")],
        8 => vec![fill("#FFC7CE"), ink("#9C0006")],
        _ => Vec::new(),
    }
}

/// Whether a cell of style `style` already has what `patch` sets.
fn holds(patch: &StylePatch, style: &CellStyle) -> bool {
    let same = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (None, None) => true,
        _ => false,
    };
    match patch {
        StylePatch::Bold(on) => style.bold == *on,
        StylePatch::Italic(on) => style.italic == *on,
        StylePatch::NumberFormat(code) => style.num_fmt == *code,
        StylePatch::HAlign(align) => style.h_align == *align,
        StylePatch::FontSize(size) => style.font_size == *size,
        StylePatch::FontColor(color) => same(&style.font_color, color),
        StylePatch::Fill(color) => same(&style.fill, color),
        StylePatch::Borders { preset: BorderPreset::Top, color } => same(&style.borders.top, &Some(color.clone())),
        StylePatch::Borders { preset: BorderPreset::Bottom, color } => same(&style.borders.bottom, &Some(color.clone())),
        _ => false,
    }
}

/// The style a cell of style `style` has: the one of which the cell has every property, the one that sets the most of them when
/// several qualify; `None` for a cell that is none of them (a bold figure that is no Total).
#[must_use]
pub(crate) fn lit(style: &CellStyle) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for index in 0..NAMES.len() {
        let patches = patches(index);
        if patches.iter().all(|patch| holds(patch, style)) && best.map_or(true, |(_, size)| patches.len() > size) {
            best = Some((index, patches.len()));
        }
    }
    best.map(|(index, _)| index)
}

#[cfg(test)]
#[path = "cell_styles_test.rs"]
mod cell_styles_test;
