//! The first picture of a workbook, while its engine loads.
//!
//! `azoffice::xlsx_peek` reads the cells, saved values and styles of the sheet that is shown, without an engine. This module turns
//! a window of it into the [`Snapshot`] the grid draws: the numbers are formatted with IronCalc's formatter, the styles become
//! [`CellStyle`]s. The worker answers `Fetch` messages with it while the engine builds the whole workbook in the background; the
//! saved values are Excel's, and a formula that has none shows empty until the engine is ready.

use std::collections::HashMap;

use azoffice::xlsx_peek::{Peek, PeekAlign, PeekCell, PeekStyle, PeekValue};
use ironcalc::base::number_format::{format_number, get_num_fmt};

use crate::{
    engine::{CellArea, CellStyle, HAlign, SheetInfo, DEFAULT_FONT_SIZE, LAST_COLUMN, LAST_ROW},
    ironcalc_engine::{typed_day, SHORT_DATE, SHORT_DATE_COMMA},
    lossless::in_the_window,
    worker::{clamp_spans, lines, CellView, Snapshot, ValueKind, ViewRequest},
};

/// The locale numbers are formatted in: the one of the engine that is loading (`SheetEngine::decimal_comma`), so that nothing changes its
/// look when the engine is ready.
const fn locale(comma: bool) -> &'static str {
    if comma {
        "de"
    } else {
        "en"
    }
}

/// The format code of a style: the workbook's own, else the built-in one of its id.
fn format_code(style: &PeekStyle) -> String {
    style
        .num_fmt
        .clone()
        .unwrap_or_else(|| get_num_fmt(i32::try_from(style.num_fmt_id).unwrap_or(0), &[]))
}

/// What a cell shows.
fn shown(value: &PeekValue, style: &PeekStyle, comma: bool) -> String {
    match value {
        PeekValue::Empty => String::new(),
        PeekValue::Text(text) => text.clone(),
        PeekValue::Boolean(on) => String::from(if *on { "TRUE" } else { "FALSE" }),
        PeekValue::Error(text) => text.clone(),
        PeekValue::Number(n) => {
            let code = format_code(style);
            let code = if comma && code.eq_ignore_ascii_case(SHORT_DATE) { SHORT_DATE_COMMA } else { code.as_str() };
            format_number(*n, code, locale(comma)).text
        }
    }
}

/// What the formula bar shows: the formula, else the value as typed (the same text the engine has when it is ready).
fn typed(cell: &PeekCell, style: &PeekStyle, comma: bool) -> String {
    if let Some(formula) = &cell.formula {
        return format!("={}", in_the_window(formula, comma));
    }
    if let PeekValue::Number(n) = &cell.value {
        if let Some(day) = typed_day(*n, &format_code(style), comma) {
            return day;
        }
    }
    match &cell.value {
        PeekValue::Empty => String::new(),
        PeekValue::Number(n) if comma => n.to_string().replace('.', ","),
        PeekValue::Number(n) => n.to_string(),
        PeekValue::Text(text) | PeekValue::Error(text) => text.clone(),
        PeekValue::Boolean(on) => String::from(if *on { "TRUE" } else { "FALSE" }),
    }
}

const fn kind_of(value: &PeekValue) -> ValueKind {
    match value {
        PeekValue::Empty => ValueKind::Empty,
        PeekValue::Number(_) => ValueKind::Number,
        PeekValue::Text(_) => ValueKind::Text,
        PeekValue::Boolean(_) => ValueKind::Boolean,
        PeekValue::Error(_) => ValueKind::Error,
    }
}

/// How the grid draws a cell of that style.
#[must_use]
pub fn cell_style(style: &PeekStyle) -> CellStyle {
    CellStyle {
        bold: style.bold,
        italic: style.italic,
        underline: style.underline,
        strike: style.strike,
        font_size: style.font_size.map_or(DEFAULT_FONT_SIZE, |size| {
            // a font size is a few points: the rounding cannot leave the range of an i32
            #[allow(clippy::cast_possible_truncation)]
            let rounded = size.round() as i32;
            rounded.clamp(1, 400)
        }),
        font_color: style.font_color.clone(),
        fill: style.fill.clone(),
        h_align: match style.align {
            PeekAlign::General | PeekAlign::Justify => HAlign::General,
            PeekAlign::Left => HAlign::Left,
            PeekAlign::Center => HAlign::Center,
            PeekAlign::Right => HAlign::Right,
        },
        wrap: style.wrap,
        num_fmt: format_code(style),
        ..CellStyle::default()
    }
}

/// The view `view` of the workbook, from its saved values. `name` is the workbook's name, `comma` says that numbers have a decimal comma.
#[must_use]
pub fn snapshot(peek: &Peek, name: &str, view: &ViewRequest, comma: bool) -> Snapshot {
    let sheets: Vec<SheetInfo> = peek
        .info
        .sheets
        .iter()
        .map(|s| SheetInfo { name: s.name.clone(), color: None, hidden: s.hidden })
        .collect();
    let sheet = view.sheet.min(u32::try_from(sheets.len().saturating_sub(1)).unwrap_or(0));
    let rows = clamp_spans(&view.rows, LAST_ROW);
    let columns = clamp_spans(&view.columns, LAST_COLUMN);
    let shows_this_sheet = sheet as usize == peek.shown;

    let default_style = CellStyle::default();
    let mut styles = vec![default_style.clone()];
    let mut style_index: HashMap<CellStyle, u32> = HashMap::from([(default_style, 0)]);
    let mut cells: Vec<CellView> = Vec::new();
    let mut row_heights: HashMap<i32, f64> = HashMap::new();
    if shows_this_sheet {
        let mut seen: Vec<(u32, u32)> = Vec::new();
        for &(r0, r1) in &rows {
            for &(c0, c1) in &columns {
                let window = peek.window(
                    (u32::try_from(r0).unwrap_or(1), u32::try_from(r1).unwrap_or(1)),
                    (u32::try_from(c0).unwrap_or(1), u32::try_from(c1).unwrap_or(1)),
                );
                for (row, height) in window.row_heights {
                    row_heights.insert(i32::try_from(row).unwrap_or(i32::MAX), height);
                }
                for cell in window.cells {
                    if seen.contains(&(cell.row, cell.column)) {
                        continue;
                    }
                    seen.push((cell.row, cell.column));
                    let peek_style = peek.styles.get(cell.style as usize).cloned().unwrap_or_default();
                    let style = cell_style(&peek_style);
                    let index = match style_index.get(&style) {
                        Some(i) => *i,
                        None => {
                            let i = u32::try_from(styles.len()).unwrap_or(0);
                            style_index.insert(style.clone(), i);
                            styles.push(style);
                            i
                        }
                    };
                    cells.push(CellView {
                        row: i32::try_from(cell.row).unwrap_or(i32::MAX),
                        column: i32::try_from(cell.column).unwrap_or(i32::MAX),
                        formatted: shown(&cell.value, &peek_style, comma),
                        input: typed(&cell, &peek_style, comma),
                        kind: kind_of(&cell.value),
                        style: index,
                    });
                }
            }
        }
    }
    let row_lines = lines(&rows);
    let column_lines = lines(&columns);
    let merges = if shows_this_sheet {
        peek.merges
            .iter()
            .map(|&(r1, c1, r2, c2)| {
                let at = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
                CellArea::spanning(sheet, at(r1), at(c1), at(r2), at(c2))
            })
            .collect()
    } else {
        Vec::new()
    };
    Snapshot {
        sheet,
        column_widths: column_lines.iter().map(|&c| (c, peek.column_px(u32::try_from(c).unwrap_or(1)))).collect(),
        row_heights: row_lines
            .iter()
            .map(|&r| (r, row_heights.get(&r).copied().unwrap_or_else(|| peek.default_row_px())))
            .collect(),
        sheets,
        rows,
        columns,
        cells,
        styles,
        frozen: if shows_this_sheet { (i32::try_from(peek.frozen.0).unwrap_or(0), i32::try_from(peek.frozen.1).unwrap_or(0)) } else { (0, 0) },
        merges,
        conditional: Vec::new(),
        grid_lines: peek.grid_lines,
        extent: if shows_this_sheet { (i32::try_from(peek.extent.0).unwrap_or(0), i32::try_from(peek.extent.1).unwrap_or(0)) } else { (0, 0) },
        stats: crate::ops::SelectionStats::default(),
        names: Vec::new(),
        can_undo: false,
        can_redo: false,
        workbook_name: name.to_string(),
        decimal_comma: comma,
    }
}

#[cfg(test)]
#[path = "easy_test.rs"]
mod easy_test;
