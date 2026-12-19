//! The band's editing lines. Line 1 names the selection: the defined name that stands for exactly it, for one cell the label of its row (the
//! text in column A: "Rent" for B3), else its address ("B3:B12"); typing in it goes to a cell, a range or a name, and a new name given there
//! is the name of the selection (the pen renames it). Line 2 holds the content of the cell. While line 2 is edited and holds a formula, a
//! card stands under the band: the formula with each reference in its own color and, under it, one line per reference with its name or
//! address and its current value.

use azul::{dom::Dom, str::String as AzString};
use azul_appkit::l10n::{t_args, Arg};

use crate::{
    engine::{CellArea, DefinedName, SheetInfo},
    ids, name_target, range_text,
    refs::{formula_references, Reference},
    to_area,
    worker::ValueKind,
    AppState, ViewCache,
};

/// The colors of the references of a formula, in the order they first appear: they read on a light and on a dark ground.
pub(crate) static COLORS: [&str; 6] = ["#2F6FEB", "#D6336C", "#2B9A66", "#E8890C", "#8E4EC6", "#0E8E9E"];
/// The most lines of references the card has.
pub(crate) const MAX_LINES: usize = 8;
/// The longest label of a row line 1 says (a longer text is no name for a cell).
const LABEL_MAX: usize = 24;
/// The width of the card, px.
const CARD_PX: u32 = 360;

// ==== Line 1 ====

/// The defined name that stands for exactly `area` (a name of the workbook, or of the sheet the area is on).
#[must_use]
pub(crate) fn defined_name_of<'a>(names: &'a [DefinedName], sheets: &[SheetInfo], area: CellArea) -> Option<&'a DefinedName> {
    names.iter().find(|n| {
        n.scope.is_none_or(|sheet| sheet == area.sheet)
            && name_target(&n.formula, sheets, area.sheet).is_some_and(|(sheet, range)| to_area(sheet, range) == area)
    })
}

/// Where the defined name `text` points (a name of the workbook, or of the sheet `current`), as the sheet and the 0-based range.
#[must_use]
pub(crate) fn named_target(names: &[DefinedName], sheets: &[SheetInfo], current: u32, text: &str) -> Option<(u32, azul::widgets::CellGridRange)> {
    let name = names.iter().find(|n| n.name.eq_ignore_ascii_case(text.trim()) && n.scope.is_none_or(|sheet| sheet == current))?;
    name_target(&name.formula, sheets, current)
}

/// The label of the row of a single cell: the text in column A of its row (none for a cell in column A itself, for a range, and for a
/// row that has no text there).
#[must_use]
pub(crate) fn row_label(cache: &ViewCache, area: CellArea) -> Option<String> {
    if area.column <= 1 || area.width > 1 || area.height > 1 {
        return None;
    }
    let cell = cache.cell(area.row, 1).filter(|c| c.kind == ValueKind::Text)?;
    let label = cell.formatted.trim();
    (!label.is_empty() && label.chars().count() <= LABEL_MAX).then(|| label.to_string())
}

/// What line 1 says of the selection `area`: its defined name, the label of the row of a single cell, else its address.
#[must_use]
pub(crate) fn selection_name(area: CellArea, names: &[DefinedName], sheets: &[SheetInfo], label: Option<String>) -> String {
    if let Some(name) = defined_name_of(names, sheets, area) {
        return name.name.clone();
    }
    label.unwrap_or_else(|| range_text(area))
}

/// What line 1 says of the selection of `s`.
#[must_use]
pub(crate) fn name_of(s: &AppState) -> String {
    let area = s.current_area();
    selection_name(area, &s.cache.snapshot.names, &s.cache.snapshot.sheets, row_label(&s.cache, area))
}

// ==== The card ====

/// A run of the formula: plain text, or a reference in the color at this place of [`COLORS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Segment {
    pub text: String,
    pub color: Option<usize>,
}

/// A line of the card: a reference (its name or address), its current value, its color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardLine {
    pub name: String,
    pub value: String,
    pub color: usize,
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub segments: Vec<Segment>,
    pub lines: Vec<CardLine>,
    /// References past [`MAX_LINES`] that have no line.
    pub more: usize,
}

/// The current value of a reference: the text the cell shows, for a range how many of its cells hold something; empty for a cell that is
/// not among the fetched ones and for a cell of another sheet.
fn value_of(cache: &ViewCache, r: &Reference) -> String {
    if r.other_sheet {
        return String::new();
    }
    if r.first == r.last {
        return cache.shown(r.first.0, r.first.1);
    }
    let count = cache
        .snapshot
        .cells
        .iter()
        .filter(|c| {
            (r.first.0..=r.last.0).contains(&c.row) && (r.first.1..=r.last.1).contains(&c.column) && !c.formatted.is_empty()
        })
        .count();
    t_args("azsheets-stats-count", &[("count", Arg::from(count))])
}

/// The card of the formula `formula` written on `sheet`; `None` for a text that is no formula or holds no reference.
#[must_use]
pub(crate) fn card_of(formula: &str, sheet: u32, cache: &ViewCache, names: &[DefinedName], sheets: &[SheetInfo]) -> Option<Card> {
    let refs = formula_references(formula);
    if refs.is_empty() {
        return None;
    }
    let chars: Vec<char> = formula.chars().collect();
    // the same reference twice is one line and one color
    let mut unique: Vec<&Reference> = Vec::new();
    let mut segments = Vec::new();
    let mut at = 0;
    for r in &refs {
        if r.start > at {
            segments.push(Segment { text: chars[at..r.start].iter().collect(), color: None });
        }
        let found = unique.iter().position(|u| u.address == r.address && u.other_sheet == r.other_sheet);
        let place = match found {
            Some(place) => place,
            None => {
                unique.push(r);
                unique.len() - 1
            }
        };
        segments.push(Segment { text: chars[r.start..r.end].iter().collect(), color: Some(place % COLORS.len()) });
        at = r.end;
    }
    if at < chars.len() {
        segments.push(Segment { text: chars[at..].iter().collect(), color: None });
    }
    let lines = unique
        .iter()
        .take(MAX_LINES)
        .enumerate()
        .map(|(place, r)| {
            let area = CellArea::spanning(sheet, r.first.0, r.first.1, r.last.0, r.last.1);
            let name = if r.other_sheet { None } else { defined_name_of(names, sheets, area) };
            CardLine { name: name.map_or_else(|| r.address.clone(), |n| n.name.clone()), value: value_of(cache, r), color: place % COLORS.len() }
        })
        .collect();
    Some(Card { segments, lines, more: unique.len().saturating_sub(MAX_LINES) })
}

/// The card as DOM, `top` px under the top of the workbook's body (below the autocomplete row, when there is one).
#[must_use]
pub(crate) fn card_dom(card: &Card, top: u32) -> Dom {
    let ink = |color: Option<usize>| color.map_or("system:text", |i| COLORS[i % COLORS.len()]);
    let mut formula = Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; font-family: monospace; font-size: 13px;");
    for segment in &card.segments {
        formula.add_child(
            Dom::create_span_with_text(AzString::from(segment.text.as_str())).with_css(format!("white-space: pre; color: {};", ink(segment.color))),
        );
    }
    let mut body = Dom::create_div()
        .with_id(ids::FORMULA_CARD)
        .with_css(format!(
            "position: absolute; top: {top}px; left: 12px; z-index: 20; display: flex; flex-direction: column; box-sizing: border-box; \
             width: {CARD_PX}px; padding: 12px; background: system:window-background; border: 1px solid system:separator; \
             border-radius: 6px; box-shadow: 0px 6px 22px rgba(0, 0, 0, 0.18);"
        ))
        .with_child(formula);
    for line in &card.lines {
        body.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; min-height: 24px; margin-top: 4px;")
                .with_child(Dom::create_div().with_css(format!(
                    "width: 8px; height: 8px; min-width: 8px; border-radius: 4px; flex-shrink: 0; background: {};",
                    ink(Some(line.color))
                )))
                .with_child(
                    Dom::create_span_with_text(AzString::from(line.name.as_str()))
                        .with_css(format!("margin-left: 8px; font-size: 13px; flex-shrink: 0; color: {};", ink(Some(line.color)))),
                )
                .with_child(
                    Dom::create_div().with_css("display: flex; flex-direction: row; justify-content: flex-end; flex-grow: 1; min-width: 0px;").with_child(
                        Dom::create_span_with_text(AzString::from(line.value.as_str()))
                            .with_css("margin-left: 12px; font-size: 13px; color: system:secondary-text; white-space: pre;"),
                    ),
                ),
        );
    }
    if card.more > 0 {
        body.add_child(Dom::create_span_with_text(AzString::from("\u{2026}")).with_css("margin-top: 4px; font-size: 13px; color: system:secondary-text;"));
    }
    body
}

/// The card under the band while a cell is edited and holds a formula; `None` otherwise. `top` is as for [`card_dom`].
#[must_use]
pub(crate) fn card(s: &AppState, top: u32) -> Option<Dom> {
    if s.view.edit_mode == azul::widgets::CellGridEditMode::None {
        return None;
    }
    let formula = s.view.edit_text.as_str();
    if !formula.starts_with('=') {
        return None;
    }
    let card = card_of(formula, s.sheet, &s.cache, &s.cache.snapshot.names, &s.cache.snapshot.sheets)?;
    Some(card_dom(&card, top))
}

#[cfg(test)]
#[path = "ui_band_test.rs"]
mod ui_band_test;
