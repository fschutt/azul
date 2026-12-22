//! [`SheetEngine`] on IronCalc 0.9.1 (`ironcalc_base::UserModel` plus the
//! `ironcalc` xlsx import / export).
//!
//! Embedding rules: the model is a
//! `UserModel<'static>` (built from string literals, `Send`), every mutating
//! call recalculates the workbook, rows and columns are 1-based. The pure
//! mapping functions between IronCalc's types and the engine trait's are
//! `pub(crate)` and tested on their own.
//!
//! Traps handled here (ironcalc.md §2.5): `BorderArea` has crate-private
//! fields, so it is built through serde; `save_to_xlsx` refuses to overwrite,
//! so saving goes through `save_xlsx_to_writer`; the xlsx import does not
//! evaluate, so a load evaluates once; `paste_csv_string` reads TAB-separated
//! text with a csv reader that drops a row of another length, so
//! `set_inputs` writes a padded rectangle with the same `csv` crate
//! (`model::tsv_of`). Merged cells are IronCalc's own: it reads and writes a
//! sheet's `<mergeCells>`, keeps the covered cells empty and refuses input
//! into them, so the engine keeps no list of its own beside it.

use std::io::Cursor;

use ironcalc::base::{
    cell::CellValue as IcCellValue,
    cf_types::{CfRule, CfRuleInput, TextOperator, ValueOperator},
    expressions::types::Area,
    types::{BorderItem, CellType, Color, Dxf, DxfFont, Fill, HorizontalAlignment, Style, VerticalAlignment},
    expressions::utils::{column_to_number, number_to_column},
    formatter::lexer::is_likely_date_number_format,
    number_format::format_number,
    BorderArea, ClipboardData, Model, UserModel,
};

use azul_appkit::{
    job::{Stop, Token},
    l10n::{Phrase, Text},
};

use crate::engine::{
    keyed_error, BorderPreset, CellAddr, CellArea, CellBorders, CellStyle, CellValue, CondLook, CondRule,
    ConditionalFormat, DefinedName, EngineError,
    FillTo, HAlign, SheetEngine, SheetInfo, StylePatch, VAlign, LAST_COLUMN, LAST_ROW,
};
use crate::undo_groups::UndoGroups;

/// IronCalc's default column width, px (its constant is crate-private).
const DEFAULT_COLUMN_WIDTH: f64 = 90.0;
/// IronCalc's default row height, px.
const DEFAULT_ROW_HEIGHT: f64 = 25.0;
/// The locale of a workbook where numbers have a decimal point, and of one where they have a decimal comma. It says how a typed number, a
/// typed date (`31.12.2026`) and the arguments of a formula are read and shown; a file has the same content in both.
const LOCALE: &str = "en";
const LOCALE_COMMA: &str = "de";
/// The time zone and formula language of new workbooks.
const TIMEZONE: &str = "UTC";
const LANGUAGE: &str = "en";

/// The real engine.
pub struct IronCalcEngine {
    model: UserModel<'static>,
    /// The undo steps that Undo and Redo take together, and the steps made so far.
    groups: UndoGroups,
    /// The length of the model's send queue when it holds no step. The model queues every step it pushes (and every Undo and Redo)
    /// for a second model to take over, and that is how the steps are counted: after each call the queue is read and emptied.
    idle: usize,
    /// How numbers, dates and formulas are read and shown ([`LOCALE`] or [`LOCALE_COMMA`]).
    locale: &'static str,
    /// The cells of the last copy ([`SheetEngine::take_cells`]).
    taken: Option<Taken>,
}

/// Cells taken for a paste.
struct Taken {
    /// The area as it was asked for, and the part of it that had something in it.
    asked: CellArea,
    held: CellArea,
    range: (i32, i32, i32, i32),
    cells: ClipboardData,
    /// Where the formulas with rows in an array stand, from the first cell ([`with_readable_arrays`]).
    arrays: Vec<(i32, i32)>,
}

/// The most cells a copy keeps for its pastes: each has its look with it. A copy of more is pasted as the cells are then.
const TAKE_MAX_CELLS: i64 = 100_000;

/// The locale of an engine with a decimal comma, or without.
const fn locale_of(comma: bool) -> &'static str {
    if comma {
        LOCALE_COMMA
    } else {
        LOCALE
    }
}

impl Default for IronCalcEngine {
    fn default() -> Self {
        Self::new_empty()
    }
}

impl IronCalcEngine {
    /// An empty workbook "Book1" with one sheet.
    ///
    /// # Panics
    /// Never in practice: the locale, time zone and language are IronCalc's
    /// own built-ins.
    #[must_use]
    pub fn new_empty() -> Self {
        Self::new_empty_in(false)
    }

    /// [`Self::new_empty`] that reads and shows numbers with a decimal comma when `comma` is set (a German window).
    ///
    /// # Panics
    /// As [`Self::new_empty`].
    #[must_use]
    pub fn new_empty_in(comma: bool) -> Self {
        let locale = locale_of(comma);
        Self::with_model(empty_model("Book1", locale).expect("the built-in locale, time zone and language"), locale)
    }

    /// An engine for `model`, which has no step in its send queue.
    fn with_model(mut model: UserModel<'static>, locale: &'static str) -> Self {
        let idle = model.flush_send_queue().len();
        Self { model, groups: UndoGroups::default(), idle, locale, taken: None }
    }

    /// Runs `call` on the model and counts the undo steps it pushed (none when the model refuses before it changes anything, one for
    /// a change; one change is one step). Every call that can push a step goes through here.
    fn tracked<T>(&mut self, call: impl FnOnce(&mut UserModel<'static>) -> Result<T, EngineError>) -> Result<T, EngineError> {
        let result = call(&mut self.model);
        let queued = self.model.flush_send_queue().len();
        self.groups.pushed(u64::from(queued > self.idle));
        result
    }

    /// The cells of `source` as they are now.
    fn take(&mut self, source: CellArea) -> Result<Taken, EngineError> {
        self.check_sheet(source.sheet)?;
        let held = source.held_by(self.extent(source.sheet));
        let unread = |e: serde_json::Error| e.to_string();
        // the clipboard's fields are private to IronCalc, which hands them to its web app as JSON: they are read the same way
        let mut clipboard = self.tracked(|m| {
            m.set_selected_sheet(held.sheet)?;
            m.set_selected_cell(held.row, held.column)?;
            m.set_selected_range(held.row, held.column, held.last_row(), held.last_column())?;
            serde_json::to_value(m.copy_to_clipboard()?).map_err(unread)
        })?;
        // IronCalc's text of a date is the date as it is shown, and is read again as somebody types it: 04-03-26 is another day in a
        // German window
        let mut arrays = Vec::new();
        for (row, cells) in clipboard["data"].as_object_mut().into_iter().flatten() {
            for (column, cell) in cells.as_object_mut().into_iter().flatten() {
                if let (Ok(row), Ok(column)) = (row.parse::<i32>(), column.parse::<i32>()) {
                    let text = self.cell_held(CellAddr::new(held.sheet, row, column));
                    if self.decimal_comma() && text.starts_with('=') && text.contains('{') && text.contains('\\') {
                        arrays.push((row - held.row, column - held.column));
                    }
                    cell["text"] = text.into();
                }
            }
        }
        let range = serde_json::from_value(clipboard["range"].take()).map_err(unread)?;
        let cells = serde_json::from_value(clipboard["data"].take()).map_err(unread)?;
        Ok(Taken { asked: source, held, range, cells, arrays })
    }

    /// The number of a cell, typed or calculated, and the code of its number format.
    fn number_of(&self, at: CellAddr) -> Option<(f64, String)> {
        let CellValue::Number(number) = self.cell_value(at) else {
            return None;
        };
        let style = self.model.get_cell_style(at.sheet, at.row, at.column).ok()?;
        Some((number, style.num_fmt))
    }

    /// [`Self::number_of`] for a cell that holds the number itself and no formula.
    fn plain_number(&self, at: CellAddr) -> Option<(f64, String)> {
        let number = self.number_of(at)?;
        let content = self.model.get_cell_content(at.sheet, at.row, at.column).ok()?;
        (!content.starts_with('=')).then_some(number)
    }

    /// Takes back the step this command pushed last, before the command ends (its own work was refused).
    fn take_back(&mut self) -> Result<(), EngineError> {
        let result = self.model.undo();
        self.model.flush_send_queue();
        self.groups.retracted(1);
        result
    }

    /// The model of an `.xlsx` file, evaluated.
    ///
    /// # Errors
    /// The importer's own error, in the app's words.
    pub fn from_xlsx_bytes(bytes: &[u8], name: &str) -> Result<Self, EngineError> {
        Self::from_xlsx_bytes_with(bytes, name, &Token::free(), false)
    }

    /// [`IronCalcEngine::from_xlsx_bytes`] for a job: `token` is asked between the steps, and says how far the load is. The last step,
    /// IronCalc's evaluation of the whole workbook, is one call that cannot be interrupted: a cancel during it is seen when it ends.
    /// `comma`: see [`IronCalcEngine::new_empty_in`].
    ///
    /// # Errors
    /// The importer's own error, or the stop (cancelled, over the time budget) as a sentence.
    pub fn from_xlsx_bytes_with(bytes: &[u8], name: &str, token: &Token, comma: bool) -> Result<Self, EngineError> {
        let locale = locale_of(comma);
        let stopped = |stop: Stop| keyed_error(stop.key(), "");
        token.progress(0.05, "kit-job-word-checking");
        token.check().map_err(stopped)?;
        // IronCalc's importer panics on a style sheet that leaves out an optional collection: those are added first (`azoffice::xlsx`)
        let repaired = azoffice::xlsx::repair(bytes);
        let bytes = repaired.as_deref().unwrap_or(bytes);
        token.progress(0.15, "kit-job-word-parsing");
        token.check().map_err(stopped)?;
        let workbook = ironcalc::import::load_from_xlsx_bytes(bytes, name, locale, TIMEZONE)
            .map_err(|e| keyed_error("azsheets-read-workbook-failed", &e.to_string()))?;
        token.progress(0.45, "kit-job-word-parsing");
        token.check().map_err(stopped)?;
        let model = Model::from_workbook(workbook, LANGUAGE)
            .map_err(|e| keyed_error("azsheets-open-failed", &e.to_string()))?;
        let mut model = UserModel::from_model(model);
        token.check().map_err(stopped)?;
        // The import keeps the cached values; recalculate once so every formula shows what IronCalc computes.
        token.working("kit-job-word-calculating");
        model.evaluate();
        token.check().map_err(stopped)?;
        Ok(Self::with_model(model, locale))
    }

    /// `Ok` when the workbook has a sheet at index `sheet`.
    fn check_sheet(&self, sheet: u32) -> Result<(), EngineError> {
        self.model
            .get_model()
            .workbook
            .worksheet(sheet)
            .map(|_| ())
            .map_err(|_| keyed_error("azsheets-no-such-sheet", ""))
    }

    /// The `#RRGGBB` of `color` (theme colours resolved), `None` for no colour.
    fn color(&self, color: &Color) -> Option<String> {
        non_empty(self.model.resolve_color(color))
    }
}

/// An empty `UserModel<'static>` named `name` (set on the `Model`, so the
/// new workbook has no undo history).
fn empty_model(name: &str, locale: &'static str) -> Result<UserModel<'static>, EngineError> {
    let mut model = Model::new_empty("Book1", locale, TIMEZONE, LANGUAGE)?;
    model.workbook.name = name.to_string();
    Ok(UserModel::from_model(model))
}

/// `A1:C3` (`$` allowed) as an area on `sheet`.
fn area_of_ref(sheet: u32, text: &str) -> Option<CellArea> {
    let cell = |t: &str| -> Option<(i32, i32)> {
        let t = t.trim().replace('$', "").to_ascii_uppercase();
        let split = t.find(|c: char| c.is_ascii_digit())?;
        let (letters, digits) = t.split_at(split);
        let column = column_to_number(letters).ok()?;
        let row: i32 = digits.parse().ok()?;
        (row >= 1).then_some((row, column))
    };
    let (a, b) = match text.split_once(':') {
        Some((a, b)) => (cell(a)?, cell(b)?),
        None => {
            let c = cell(text)?;
            (c, c)
        }
    };
    Some(CellArea::spanning(sheet, a.0, a.1, b.0, b.1))
}

/// An area as the file writes a merge (`A1:C3`).
fn ref_of_area(a: &CellArea) -> Option<String> {
    Some(format!(
        "{}{}:{}{}",
        number_to_column(a.column)?,
        a.row,
        number_to_column(a.last_column())?,
        a.last_row()
    ))
}

/// Excel's short date (number format 14) as IronCalc names it, and what Excel shows for it where dates are written with points.
pub(crate) const SHORT_DATE: &str = "mm-dd-yy";
pub(crate) const SHORT_DATE_COMMA: &str = "dd.mm.yyyy";

/// Whether a number format shows a day: a time of day alone is none.
pub(crate) fn is_day_format(format: &str) -> bool {
    is_likely_date_number_format(format) && format.to_ascii_lowercase().contains(['d', 'y'])
}

/// A whole number in a cell that shows a day, as a person types that day where numbers have a decimal comma (`comma`), and elsewhere.
pub(crate) fn typed_day(number: f64, format: &str, comma: bool) -> Option<String> {
    if number.fract() != 0.0 || !is_day_format(format) {
        return None;
    }
    let day = format_number(number, if comma { SHORT_DATE_COMMA } else { "yyyy-mm-dd" }, locale_of(comma));
    day.error.is_none().then_some(day.text)
}

/// A formula with a decimal comma as the engine reads it back: it writes the rows of an array with `/` between them and reads `\`.
fn with_readable_arrays(formula: &str) -> String {
    let mut quote: Option<char> = None;
    let mut in_array = false;
    formula
        .chars()
        .map(|c| {
            match (quote, c) {
                (Some(q), _) if c == q => quote = None,
                (None, '"' | '\'') => quote = Some(c),
                (None, '{') => in_array = true,
                (None, '}') => in_array = false,
                _ => {}
            }
            if c == '/' && in_array && quote.is_none() {
                '\\'
            } else {
                c
            }
        })
        .collect()
}

/// Whether a text, typed into a cell, would become a number, a date or a truth value ("00123", "1.2.", "TRUE").
fn reads_as_another(text: &str) -> bool {
    let text = text.trim();
    let starts = text.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | ',' | '$' | '\u{20ac}' | '#'));
    let plain = text.chars().filter(|c| c.is_alphabetic()).all(|c| matches!(c, 'e' | 'E')) || text.contains(['-', '/', '.']);
    text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false") || (starts && plain)
}

/// The rule with its numbers written for an engine with a decimal comma (the rules are written with a point: `value > 2.5`). A text or a
/// formula stays as it is.
fn with_comma(rule: &CondRule) -> CondRule {
    let number = |text: &String| if text.trim().parse::<f64>().is_ok() { text.replace('.', ",") } else { text.clone() };
    match rule {
        CondRule::GreaterThan(v) => CondRule::GreaterThan(number(v)),
        CondRule::GreaterOrEqual(v) => CondRule::GreaterOrEqual(number(v)),
        CondRule::LessThan(v) => CondRule::LessThan(number(v)),
        CondRule::LessOrEqual(v) => CondRule::LessOrEqual(number(v)),
        CondRule::EqualTo(v) => CondRule::EqualTo(number(v)),
        CondRule::Between(a, b) => CondRule::Between(number(a), number(b)),
        other => other.clone(),
    }
}

/// A rule in IronCalc's terms, matching cells drawn in `look`.
fn rule_input(rule: &CondRule, look: CondLook) -> CfRuleInput {
    let (fill, ink) = look.colors();
    let format = Dxf {
        font: Some(DxfFont {
            color: Color::Rgb(ink.to_string()),
            ..DxfFont::default()
        }),
        fill: Some(Fill {
            color: Color::Rgb(fill.to_string()),
        }),
        ..Dxf::default()
    };
    let cell_is = |operator, formula: &str, formula2: Option<&str>| CfRuleInput::CellIs {
        operator,
        formula: formula.to_string(),
        formula2: formula2.map(str::to_string),
        format: format.clone(),
        stop_if_true: false,
    };
    match rule {
        CondRule::GreaterThan(v) => cell_is(ValueOperator::GreaterThan, v, None),
        CondRule::GreaterOrEqual(v) => cell_is(ValueOperator::GreaterThanOrEqual, v, None),
        CondRule::LessThan(v) => cell_is(ValueOperator::LessThan, v, None),
        CondRule::LessOrEqual(v) => cell_is(ValueOperator::LessThanOrEqual, v, None),
        CondRule::Between(a, b) => cell_is(ValueOperator::Between, a, Some(b)),
        CondRule::EqualTo(v) => cell_is(ValueOperator::Equal, v, None),
        CondRule::TextContains(t) => CfRuleInput::Text {
            operator: TextOperator::Contains,
            value: t.clone(),
            format,
            stop_if_true: false,
        },
        CondRule::Duplicates => CfRuleInput::DuplicateValues {
            format,
            stop_if_true: false,
        },
        CondRule::AboveAverage => CfRuleInput::AboveAverage {
            format,
            stop_if_true: false,
        },
        CondRule::BelowAverage => CfRuleInput::BelowAverage {
            format,
            stop_if_true: false,
        },
    }
}

/// What a stored rule says, in the words of [`CondRule::describe`] where it
/// is one of ours.
fn describe_rule(rule: &CfRule) -> Text {
    match rule {
        CfRule::CellIs {
            operator,
            formula,
            formula2,
            ..
        } => {
            let ours = match operator {
                ValueOperator::GreaterThan => Some(CondRule::GreaterThan(formula.clone())),
                ValueOperator::GreaterThanOrEqual => Some(CondRule::GreaterOrEqual(formula.clone())),
                ValueOperator::LessThan => Some(CondRule::LessThan(formula.clone())),
                ValueOperator::LessThanOrEqual => Some(CondRule::LessOrEqual(formula.clone())),
                ValueOperator::Equal => Some(CondRule::EqualTo(formula.clone())),
                ValueOperator::Between => {
                    Some(CondRule::Between(formula.clone(), formula2.clone().unwrap_or_default()))
                }
                _ => None,
            };
            ours.map_or_else(
                || {
                    Text::from(
                        Phrase::new("azsheets-rule-cell-value")
                            .arg("operator", format!("{operator:?}"))
                            .arg("formula", formula.as_str()),
                    )
                },
                |r| r.describe(),
            )
        }
        CfRule::Text {
            operator: TextOperator::Contains,
            value,
            ..
        } => CondRule::TextContains(value.clone()).describe(),
        CfRule::DuplicateValues { .. } => CondRule::Duplicates.describe(),
        CfRule::AboveAverage { .. } => CondRule::AboveAverage.describe(),
        CfRule::BelowAverage { .. } => CondRule::BelowAverage.describe(),
        CfRule::ColorScale { .. } => Text::key("azsheets-rule-color-scale"),
        _ => Text::key("azsheets-cond-rule"),
    }
}

/// The file of `model`.
fn export(model: &Model<'_>) -> Result<Vec<u8>, EngineError> {
    ironcalc::export::save_xlsx_to_writer(model, Cursor::new(Vec::new()))
        .map(Cursor::into_inner)
        .map_err(|e| keyed_error("azsheets-write-workbook-failed", &e.to_string()))
}

/// `Some(s)` unless `s` is empty.
fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// The engine area as IronCalc's.
pub(crate) const fn area(a: CellArea) -> Area {
    Area {
        sheet: a.sheet,
        row: a.row,
        column: a.column,
        width: a.width,
        height: a.height,
    }
}

/// IronCalc's horizontal alignment as the engine's (the justified and
/// distributed kinds read as left, centre-across as centre).
pub(crate) fn h_align_from(h: &HorizontalAlignment) -> HAlign {
    match h {
        HorizontalAlignment::General => HAlign::General,
        HorizontalAlignment::Center | HorizontalAlignment::CenterContinuous => HAlign::Center,
        HorizontalAlignment::Right => HAlign::Right,
        HorizontalAlignment::Left
        | HorizontalAlignment::Fill
        | HorizontalAlignment::Justify
        | HorizontalAlignment::Distributed => HAlign::Left,
    }
}

/// IronCalc's vertical alignment as the engine's.
pub(crate) fn v_align_from(v: &VerticalAlignment) -> VAlign {
    match v {
        VerticalAlignment::Bottom => VAlign::Bottom,
        VerticalAlignment::Top => VAlign::Top,
        VerticalAlignment::Center | VerticalAlignment::Distributed | VerticalAlignment::Justify => {
            VAlign::Center
        }
    }
}

/// An IronCalc `Style` as the engine's, colours through `resolve` (the
/// model's `resolve_color`: `""` for no colour).
pub(crate) fn style_from(style: &Style, resolve: &dyn Fn(&Color) -> String) -> CellStyle {
    let color = |c: &Color| non_empty(resolve(c));
    // A border line without a colour is drawn in black (Excel's automatic).
    let edge = |item: &Option<BorderItem>| {
        item.as_ref()
            .map(|i| color(&i.color).unwrap_or_else(|| String::from("#000000")))
    };
    let alignment = style.alignment.as_ref();
    CellStyle {
        bold: style.font.b,
        italic: style.font.i,
        underline: style.font.u,
        strike: style.font.strike,
        font_size: style.font.sz,
        font_color: color(&style.font.color),
        fill: color(&style.fill.color),
        h_align: alignment.map_or(HAlign::General, |a| h_align_from(&a.horizontal)),
        v_align: alignment.map_or(VAlign::Bottom, |a| v_align_from(&a.vertical)),
        wrap: alignment.is_some_and(|a| a.wrap_text),
        num_fmt: style.num_fmt.clone(),
        borders: CellBorders {
            top: edge(&style.border.top),
            right: edge(&style.border.right),
            bottom: edge(&style.border.bottom),
            left: edge(&style.border.left),
        },
    }
}

fn flag(b: bool) -> String {
    String::from(if b { "true" } else { "false" })
}

/// The `update_range_style` path and value of `patch`; `None` for the
/// borders, which go through `set_area_with_border`.
pub(crate) fn style_path(patch: &StylePatch) -> Option<(&'static str, String)> {
    Some(match patch {
        StylePatch::Bold(b) => ("font.b", flag(*b)),
        StylePatch::Italic(b) => ("font.i", flag(*b)),
        StylePatch::Underline(b) => ("font.u", flag(*b)),
        StylePatch::Strike(b) => ("font.strike", flag(*b)),
        StylePatch::FontSize(s) => ("font.size", s.to_string()),
        StylePatch::FontSizeDelta(d) => ("font.size_delta", d.to_string()),
        StylePatch::FontColor(c) => ("font.color", c.clone().unwrap_or_default()),
        StylePatch::Fill(c) => ("fill.color", c.clone().unwrap_or_default()),
        StylePatch::HAlign(h) => (
            "alignment.horizontal",
            String::from(match h {
                HAlign::General => "general",
                HAlign::Left => "left",
                HAlign::Center => "center",
                HAlign::Right => "right",
            }),
        ),
        StylePatch::VAlign(v) => (
            "alignment.vertical",
            String::from(match v {
                VAlign::Bottom => "bottom",
                VAlign::Center => "center",
                VAlign::Top => "top",
            }),
        ),
        StylePatch::Wrap(b) => ("alignment.wrap_text", flag(*b)),
        StylePatch::NumberFormat(f) => ("num_fmt", f.clone()),
        StylePatch::Borders { .. } => return None,
    })
}

/// The serde form of IronCalc's `BorderArea` (its fields are crate-private):
/// a thin line in `color` on the edges `preset` names.
pub(crate) fn border_area_json(preset: BorderPreset, color: &str) -> serde_json::Value {
    let kind = match preset {
        BorderPreset::All => "All",
        BorderPreset::Outer => "Outer",
        BorderPreset::Top => "Top",
        BorderPreset::Right => "Right",
        BorderPreset::Bottom => "Bottom",
        BorderPreset::Left => "Left",
        BorderPreset::None => "None",
    };
    let color = if color.is_empty() { "#000000" } else { color };
    serde_json::json!({
        "item": { "style": "thin", "color": color },
        "type": kind,
    })
}

/// [`border_area_json`] as IronCalc's type.
pub(crate) fn border_area(preset: BorderPreset, color: &str) -> Result<BorderArea, EngineError> {
    serde_json::from_value(border_area_json(preset, color))
        .map_err(|e| keyed_error("azsheets-border-failed", &e.to_string()))
}

/// An IronCalc value as the engine's; an error value arrives as text, which
/// `is_error` (the cell's type) tells apart.
pub(crate) fn value_from(value: IcCellValue, is_error: bool) -> CellValue {
    match value {
        IcCellValue::None => CellValue::Empty,
        IcCellValue::Number(n) => CellValue::Number(n),
        IcCellValue::Boolean(b) => CellValue::Boolean(b),
        IcCellValue::String(s) if is_error => CellValue::Error(s),
        IcCellValue::String(s) => CellValue::Text(s),
    }
}

impl IronCalcEngine {
    /// The styles of `a`'s cells (their own and their row / column style,
    /// no conditional format), row by row.
    fn styles_of(&self, a: CellArea) -> Result<Vec<Vec<Style>>, EngineError> {
        let model = self.model.get_model();
        (a.row..a.row + a.height)
            .map(|row| {
                (a.column..a.column + a.width)
                    .map(|column| model.get_style_for_cell(a.sheet, row, column))
                    .collect::<Result<Vec<Style>, EngineError>>()
            })
            .collect()
    }
}

impl SheetEngine for IronCalcEngine {
    fn new_workbook(&mut self, name: &str) -> Result<(), EngineError> {
        *self = Self::with_model(empty_model(name, self.locale)?, self.locale);
        Ok(())
    }

    fn load_xlsx(&mut self, bytes: &[u8], name: &str) -> Result<(), EngineError> {
        *self = Self::from_xlsx_bytes_with(bytes, name, &Token::free(), self.decimal_comma())?;
        Ok(())
    }

    fn save_xlsx(&self) -> Result<Vec<u8>, EngineError> {
        export(self.model.get_model())
    }

    fn workbook_name(&self) -> String {
        self.model.get_name()
    }

    fn evaluate(&mut self) {
        self.model.evaluate();
    }

    fn undo(&mut self) -> Result<(), EngineError> {
        let mut result = Ok(());
        for _ in 0..self.groups.undo_steps(self.model.can_undo()) {
            result = self.model.undo();
            if result.is_err() {
                break;
            }
        }
        self.model.flush_send_queue();
        result
    }

    fn redo(&mut self) -> Result<(), EngineError> {
        let mut result = Ok(());
        for _ in 0..self.groups.redo_steps(self.model.can_redo()) {
            result = self.model.redo();
            if result.is_err() {
                break;
            }
        }
        self.model.flush_send_queue();
        result
    }

    fn group_undo(&mut self, steps: usize) {
        self.groups.group(steps);
    }

    fn end_undo_groups(&mut self) {
        self.groups.clear();
    }

    fn undo_steps_made(&self) -> u64 {
        self.groups.made()
    }

    fn can_undo(&self) -> bool {
        self.model.can_undo()
    }

    fn can_redo(&self) -> bool {
        self.model.can_redo()
    }

    fn sheets(&self) -> Vec<SheetInfo> {
        self.model
            .get_worksheets_properties()
            .into_iter()
            .map(|p| SheetInfo {
                color: self.color(&p.color),
                hidden: p.state != "visible",
                name: p.name,
            })
            .collect()
    }

    fn add_sheet(&mut self) -> Result<(), EngineError> {
        self.tracked(|m| m.new_sheet())
    }

    fn rename_sheet(&mut self, sheet: u32, name: &str) -> Result<(), EngineError> {
        self.tracked(|m| m.rename_sheet(sheet, name))
    }

    fn delete_sheet(&mut self, sheet: u32) -> Result<(), EngineError> {
        self.tracked(|m| m.delete_sheet(sheet))
    }

    fn move_sheet(&mut self, sheet: u32, to: u32) -> Result<(), EngineError> {
        self.tracked(|m| m.move_sheet(sheet, to))
    }

    fn set_sheet_color(&mut self, sheet: u32, color: Option<&str>) -> Result<(), EngineError> {
        let color = Color::from_param(color.unwrap_or(""))?;
        self.tracked(|m| m.set_sheet_color(sheet, &color))
    }

    fn set_cell_input(&mut self, at: CellAddr, input: &str) -> Result<(), EngineError> {
        self.tracked(|m| m.set_user_input(at.sheet, at.row, at.column, input))
    }

    fn set_inputs(&mut self, top_left: CellAddr, rows: &[Vec<String>]) -> Result<(), EngineError> {
        if rows.is_empty() {
            return Ok(());
        }
        // Rectangular: IronCalc's paste drops a row of another length.
        let tsv = crate::model::tsv_of(rows);
        self.paste_tsv(top_left, &tsv)
    }

    fn paste_tsv(&mut self, top_left: CellAddr, tsv: &str) -> Result<(), EngineError> {
        // IronCalc leaves out a row of another length and an empty line: the rows below an empty one would move up
        let tsv = crate::model::rectangular(tsv);
        self.tracked(|m| {
            // IronCalc selects what it pasted, and when its own cursor is not in there it ends with an error after the paste: the formulas
            // are not calculated then
            m.set_selected_sheet(top_left.sheet)?;
            m.set_selected_cell(top_left.row, top_left.column)?;
            m.paste_csv_string(&area(CellArea::cell(top_left)), &tsv)
        })
    }

    fn take_cells(&mut self, source: CellArea) -> Result<(), EngineError> {
        self.check_sheet(source.sheet)?;
        self.taken = None;
        let held = source.held_by(self.extent(source.sheet));
        if i64::from(held.width) * i64::from(held.height) <= TAKE_MAX_CELLS {
            self.taken = Some(self.take(source)?);
        }
        Ok(())
    }

    fn copy_cells(&mut self, source: CellArea, to: CellAddr, cut: bool) -> Result<(), EngineError> {
        self.check_sheet(to.sheet)?;
        // cells that move are taken as they are now; a copy puts down what was copied, as often as it is pasted
        let kept = if cut { None } else { self.taken.take_if(|taken| taken.asked == source) };
        let again = kept.is_some();
        let taken = match kept {
            Some(taken) => taken,
            None => self.take(source)?,
        };
        let result = taken.held.fits_at(to).and_then(|()| {
            self.tracked(|m| {
                m.set_selected_sheet(to.sheet)?;
                m.set_selected_cell(to.row, to.column)?;
                m.paste_from_clipboard(taken.held.sheet, taken.range, &taken.cells, cut)
            })
        });
        // IronCalc moves the references of a formula and writes the rows of its arrays with `/`, which it does not read
        let result = result.and_then(|()| {
            taken.arrays.iter().try_for_each(|(rows, columns)| {
                let at = CellAddr::new(to.sheet, to.row + rows, to.column + columns);
                let formula = self.cell_input(at);
                self.set_cell_input(at, &formula)
            })
        });
        if result.is_err() {
            self.end_undo_groups();
        } else if !taken.arrays.is_empty() {
            // one paste, one Undo
            self.group_undo(1 + taken.arrays.len());
        }
        if again {
            self.taken = Some(taken);
        }
        result
    }

    fn decimal_comma(&self) -> bool {
        self.locale == LOCALE_COMMA
    }

    fn cell_input(&self, at: CellAddr) -> String {
        // a date as a person types it here, whatever format shows it: IronCalc hands out the shown text (04-03-26), and reads the day first
        // in a German window and the month first in an English one
        if let Some((number, format)) = self.plain_number(at) {
            if let Some(day) = typed_day(number, &format, self.decimal_comma()) {
                return day;
            }
        }
        let content = self.model.get_cell_content(at.sheet, at.row, at.column).unwrap_or_default();
        if self.decimal_comma() && content.starts_with('=') {
            return with_readable_arrays(&content);
        }
        content
    }

    fn cell_held(&self, at: CellAddr) -> String {
        if let Some((number, format)) = self.plain_number(at) {
            // a date is entered as one: the cell it comes to may have no format of a date yet
            if let Some(day) = typed_day(number, &format, self.decimal_comma()) {
                return day;
            }
            let number = number.to_string();
            return if self.decimal_comma() { number.replace('.', ",") } else { number };
        }
        let input = self.cell_input(at);
        if matches!(self.cell_value(at), CellValue::Text(_)) && !input.starts_with(['=', '\'']) && reads_as_another(&input) {
            return format!("'{input}");
        }
        input
    }

    fn cell_value(&self, at: CellAddr) -> CellValue {
        let value = self
            .model
            .get_model()
            .get_cell_value_by_index(at.sheet, at.row, at.column)
            .unwrap_or(IcCellValue::None);
        let is_error = matches!(
            self.model.get_cell_type(at.sheet, at.row, at.column),
            Ok(CellType::ErrorValue)
        );
        value_from(value, is_error)
    }

    fn cell_formatted(&self, at: CellAddr) -> String {
        if self.decimal_comma() {
            if let Some((number, format)) = self.number_of(at) {
                if format.eq_ignore_ascii_case(SHORT_DATE) {
                    return format_number(number, SHORT_DATE_COMMA, self.locale).text;
                }
            }
        }
        self.model
            .get_formatted_cell_value(at.sheet, at.row, at.column)
            .unwrap_or_default()
    }

    fn cell_style(&self, at: CellAddr) -> CellStyle {
        // The extended style: the cell's own with the conditional formats
        // that match it laid over (IronCalc evaluates them).
        match self.model.get_extended_cell_style(at.sheet, at.row, at.column) {
            Ok(extended) => style_from(&extended.style, &|c: &Color| self.model.resolve_color(c)),
            Err(_) => CellStyle::default(),
        }
    }

    fn occupied(&self, sheet: u32) -> Option<Vec<(i32, i32)>> {
        let worksheet = self.model.get_model().workbook.worksheet(sheet).ok()?;
        Some(worksheet.sheet_data.cells().map(|(row, column, _)| (row, column)).collect())
    }

    fn cell_own_style(&self, at: CellAddr) -> CellStyle {
        match self.model.get_cell_style(at.sheet, at.row, at.column) {
            Ok(style) => style_from(&style, &|c: &Color| self.model.resolve_color(c)),
            Err(_) => CellStyle::default(),
        }
    }

    fn update_style(&mut self, a: CellArea, patch: &StylePatch) -> Result<(), EngineError> {
        if let StylePatch::Borders { preset, color } = patch {
            let border = border_area(*preset, color)?;
            return self.tracked(|m| m.set_area_with_border(&area(a), &border));
        }
        match style_path(patch) {
            Some((path, value)) => self.tracked(|m| m.update_range_style(&area(a), path, &value)),
            None => Ok(()),
        }
    }

    fn update_styles(&mut self, a: CellArea, patches: &[StylePatch]) -> Result<(), EngineError> {
        let whole = (a.row <= 1 && a.height >= LAST_ROW) || (a.column <= 1 && a.width >= LAST_COLUMN);
        if patches.len() <= 1 || whole {
            // One change is one step already; whole rows / columns keep
            // IronCalc's row / column styles (a step per change).
            return patches.iter().try_for_each(|p| self.update_style(a, p));
        }
        // IronCalc's UserModel makes every call a step and cannot group
        // them. So: every change through IronCalc's own paths (its style
        // paths, its borders, which reach the cells around the area), the
        // resulting styles of the area and its ring read, the changes undone,
        // and the result written back as ONE paste of styles - one step.
        let ring = CellArea::spanning(
            a.sheet,
            (a.row - 1).max(1),
            (a.column - 1).max(1),
            (a.row + a.height).min(LAST_ROW),
            (a.column + a.width).min(LAST_COLUMN),
        );
        let before = self.styles_of(ring)?;
        let first = self.groups.made();
        let mut failed = None;
        for patch in patches {
            if let Err(e) = self.update_style(a, patch) {
                failed = Some(e);
                break;
            }
        }
        // the steps the calls really pushed: a call can leave none
        let applied = self.groups.made().saturating_sub(first);
        let after = self.styles_of(ring);
        for _ in 0..applied {
            self.take_back()?;
        }
        if let Some(e) = failed {
            return Err(e);
        }
        let after = after?;
        if after == before {
            return Ok(());
        }
        self.model.set_selected_sheet(ring.sheet)?;
        self.model.set_selected_cell(ring.row, ring.column)?;
        self.model.set_selected_range(
            ring.row,
            ring.column,
            ring.row + ring.height - 1,
            ring.column + ring.width - 1,
        )?;
        self.tracked(|m| m.on_paste_styles(&after))
    }

    fn clear_contents(&mut self, a: CellArea) -> Result<(), EngineError> {
        self.tracked(|m| m.range_clear_contents(&area(a)))
    }

    fn clear_formats(&mut self, a: CellArea) -> Result<(), EngineError> {
        self.tracked(|m| m.range_clear_formatting(&area(a)))
    }

    fn auto_fill(&mut self, source: CellArea, to: FillTo) -> Result<(), EngineError> {
        match to {
            FillTo::Row(row) => self.tracked(|m| m.auto_fill_rows(&area(source), row)),
            FillTo::Column(column) => self.tracked(|m| m.auto_fill_columns(&area(source), column)),
        }
    }

    fn insert_rows(&mut self, sheet: u32, row: i32, count: i32) -> Result<(), EngineError> {
        self.tracked(|m| m.insert_rows(sheet, row, count))
    }

    fn delete_rows(&mut self, sheet: u32, row: i32, count: i32) -> Result<(), EngineError> {
        self.tracked(|m| m.delete_rows(sheet, row, count))
    }

    fn insert_columns(&mut self, sheet: u32, column: i32, count: i32) -> Result<(), EngineError> {
        self.tracked(|m| m.insert_columns(sheet, column, count))
    }

    fn delete_columns(&mut self, sheet: u32, column: i32, count: i32) -> Result<(), EngineError> {
        self.tracked(|m| m.delete_columns(sheet, column, count))
    }

    fn column_width(&self, sheet: u32, column: i32) -> f64 {
        self.model
            .get_column_width(sheet, column)
            .unwrap_or(DEFAULT_COLUMN_WIDTH)
    }

    fn set_column_width(
        &mut self,
        sheet: u32,
        first: i32,
        last: i32,
        px: f64,
    ) -> Result<(), EngineError> {
        self.tracked(|m| m.set_columns_width(sheet, first, last, px))
    }

    fn row_height(&self, sheet: u32, row: i32) -> f64 {
        self.model
            .get_row_height(sheet, row)
            .unwrap_or(DEFAULT_ROW_HEIGHT)
    }

    fn set_row_height(
        &mut self,
        sheet: u32,
        first: i32,
        last: i32,
        px: f64,
    ) -> Result<(), EngineError> {
        self.tracked(|m| m.set_rows_height(sheet, first, last, px))
    }

    fn set_rows_hidden(
        &mut self,
        sheet: u32,
        first: i32,
        last: i32,
        hidden: bool,
    ) -> Result<(), EngineError> {
        self.tracked(|m| m.set_rows_hidden(sheet, first, last, hidden))
    }

    fn row_hidden(&self, sheet: u32, row: i32) -> bool {
        self.model.get_model().is_row_hidden(sheet, row).unwrap_or(false)
    }

    fn frozen(&self, sheet: u32) -> (i32, i32) {
        (
            self.model.get_frozen_rows_count(sheet).unwrap_or(0),
            self.model.get_frozen_columns_count(sheet).unwrap_or(0),
        )
    }

    fn set_frozen(&mut self, sheet: u32, rows: i32, columns: i32) -> Result<(), EngineError> {
        let (old_rows, old_columns) = self.frozen(sheet);
        if rows != old_rows {
            self.tracked(|m| m.set_frozen_rows_count(sheet, rows))?;
        }
        if columns != old_columns {
            self.tracked(|m| m.set_frozen_columns_count(sheet, columns))?;
        }
        Ok(())
    }

    fn show_grid_lines(&self, sheet: u32) -> bool {
        self.model.get_show_grid_lines(sheet).unwrap_or(true)
    }

    fn set_show_grid_lines(&mut self, sheet: u32, show: bool) -> Result<(), EngineError> {
        self.tracked(|m| m.set_show_grid_lines(sheet, show))
    }

    fn extent(&self, sheet: u32) -> (i32, i32) {
        let Ok(worksheet) = self.model.get_model().workbook.worksheet(sheet) else {
            return (0, 0);
        };
        if worksheet.sheet_data.is_empty() {
            return (0, 0);
        }
        let dimension = worksheet.dimension();
        (dimension.max_row, dimension.max_column)
    }

    fn defined_names(&self) -> Vec<DefinedName> {
        self.model
            .get_defined_name_list()
            .into_iter()
            .map(|(name, scope, formula)| DefinedName {
                name,
                scope,
                formula,
            })
            .collect()
    }

    fn add_defined_name(
        &mut self,
        name: &str,
        scope: Option<u32>,
        formula: &str,
    ) -> Result<(), EngineError> {
        self.tracked(|m| m.new_defined_name(name, scope, formula))
    }

    fn delete_defined_name(&mut self, name: &str, scope: Option<u32>) -> Result<(), EngineError> {
        self.tracked(|m| m.delete_defined_name(name, scope))
    }

    fn merges(&self, sheet: u32) -> Vec<CellArea> {
        let mut out: Vec<CellArea> = self
            .model
            .get_merged_cells(sheet)
            .unwrap_or_default()
            .iter()
            .map(|m| CellArea {
                sheet,
                row: m.row,
                column: m.column,
                width: m.width,
                height: m.height,
            })
            .collect();
        out.sort_by_key(|m| (m.row, m.column));
        out
    }

    fn merge(&mut self, a: CellArea) -> Result<(), EngineError> {
        self.check_sheet(a.sheet)?;
        if a.width * a.height <= 1 {
            return Ok(());
        }
        // IronCalc refuses a merge over another one, so the merges `a` overlaps go
        // first. When IronCalc then refuses the merge itself (more than one of its
        // cells holds input, or it cuts an array formula), undoing the unmerge
        // puts them back.
        let replaces = self.merges(a.sheet).iter().any(|m| m.overlaps(&a));
        if replaces {
            self.tracked(|m| m.unmerge_cells(&area(a)))?;
        }
        if let Err(e) = self.tracked(|m| m.merge_cells(&area(a))) {
            if replaces {
                self.take_back()?;
            }
            return Err(e);
        }
        Ok(())
    }

    fn unmerge(&mut self, a: CellArea) -> Result<(), EngineError> {
        self.check_sheet(a.sheet)?;
        self.tracked(|m| m.unmerge_cells(&area(a)))
    }

    fn conditional_formats(&self, sheet: u32) -> Vec<ConditionalFormat> {
        let mut list = self.model.get_conditional_formatting_list(sheet).unwrap_or_default();
        list.sort_by_key(|v| v.index);
        list.into_iter()
            .filter_map(|v| {
                // A rule over several ranges ("A1:A3 C1:C3") is listed by its first.
                let first = v.range.split_whitespace().next()?;
                Some(ConditionalFormat {
                    index: v.index,
                    area: area_of_ref(sheet, first)?,
                    description: describe_rule(&v.cf_rule),
                })
            })
            .collect()
    }

    fn add_conditional_format(&mut self, area: CellArea, rule: &CondRule, look: CondLook) -> Result<(), EngineError> {
        let rule = if self.decimal_comma() { with_comma(rule) } else { rule.clone() };
        let range = ref_of_area(&area).ok_or_else(|| keyed_error("azsheets-range-outside", ""))?;
        self.tracked(|m| m.add_conditional_formatting(area.sheet, &range, rule_input(&rule, look)))
    }

    fn clear_conditional_formats(&mut self, area: CellArea) -> Result<(), EngineError> {
        let mut doomed: Vec<usize> = self
            .conditional_formats(area.sheet)
            .into_iter()
            .filter(|c| c.area.overlaps(&area))
            .map(|c| c.index)
            .collect();
        // The later ones first: a deletion moves the indices after it.
        doomed.sort_unstable_by(|a, b| b.cmp(a));
        for index in doomed {
            let index = u32::try_from(index).map_err(|_| keyed_error("azsheets-too-many-rules", ""))?;
            self.tracked(|m| m.delete_conditional_formatting(area.sheet, index))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ironcalc::base::types::{Alignment, BorderStyle};

    use super::*;
    use crate::worker::{spawn_engine, Command, EngineMsg, ViewRequest};

    fn at(row: i32, column: i32) -> CellAddr {
        CellAddr::new(0, row, column)
    }

    /// Format Cells' OK: bold, italic, a fill and an outline.
    fn format_cells_patches() -> Vec<StylePatch> {
        vec![
            StylePatch::Bold(true),
            StylePatch::Italic(true),
            StylePatch::Fill(Some(String::from("#FF0000"))),
            StylePatch::Borders {
                preset: crate::engine::BorderPreset::Outer,
                color: String::from("#000000"),
            },
        ]
    }

    #[test]
    fn format_cells_ok_is_one_undo_step() {
        let mut e = IronCalcEngine::new_empty();
        e.set_cell_input(at(2, 2), "x").unwrap();
        let a = CellArea::spanning(0, 2, 2, 3, 3);
        e.update_styles(a, &format_cells_patches()).unwrap();
        let s = e.cell_style(at(2, 2));
        assert!(s.bold && s.italic, "{s:?}");
        assert_eq!(s.fill.as_deref(), Some("#FF0000"));
        assert!(s.borders.top.is_some() && s.borders.left.is_some(), "the outline: {s:?}");
        assert!(e.cell_style(at(3, 3)).borders.bottom.is_some());
        e.undo().unwrap();
        let s = e.cell_style(at(2, 2));
        assert!(!s.bold && !s.italic && s.fill.is_none() && s.borders.top.is_none(), "one undo takes all of it back: {s:?}");
        assert_eq!(e.cell_input(at(2, 2)), "x", "and only it");
        e.redo().unwrap();
        let s = e.cell_style(at(2, 2));
        assert!(s.bold && s.italic && s.fill.is_some(), "one redo brings all of it: {s:?}");
    }

    // ---- the mapping functions ----

    #[test]
    fn an_ironcalc_style_maps_with_its_theme_colours_resolved() {
        let mut style = Style::default();
        style.font.b = true;
        style.font.sz = 16;
        style.font.color = Color::Theme(1, 0.0);
        style.fill.color = Color::Rgb(String::from("#FF0000"));
        style.alignment = Some(Alignment {
            horizontal: HorizontalAlignment::Right,
            vertical: VerticalAlignment::Top,
            wrap_text: true,
        });
        style.border.top = Some(BorderItem {
            style: BorderStyle::Thin,
            color: Color::None,
        });
        style.num_fmt = String::from("#,##0.00");
        let resolve = |c: &Color| match c {
            Color::Theme(1, _) => String::from("#123456"),
            Color::Rgb(s) => s.clone(),
            _ => String::new(),
        };
        let mapped = style_from(&style, &resolve);
        assert!(mapped.bold && !mapped.italic);
        assert_eq!(mapped.font_size, 16);
        assert_eq!(mapped.font_color.as_deref(), Some("#123456"));
        assert_eq!(mapped.fill.as_deref(), Some("#FF0000"));
        assert_eq!(
            (mapped.h_align, mapped.v_align, mapped.wrap),
            (HAlign::Right, VAlign::Top, true)
        );
        assert_eq!(
            mapped.borders.top.as_deref(),
            Some("#000000"),
            "an automatic line is black"
        );
        assert_eq!(mapped.borders.left, None);
        assert_eq!(mapped.num_fmt, "#,##0.00");
        assert_eq!(
            style_from(&Style::default(), &resolve),
            CellStyle::default()
        );
    }

    #[test]
    fn a_style_patch_names_its_ironcalc_style_path() {
        assert_eq!(
            style_path(&StylePatch::Bold(true)),
            Some(("font.b", String::from("true")))
        );
        assert_eq!(
            style_path(&StylePatch::FontColor(None)),
            Some(("font.color", String::new()))
        );
        assert_eq!(
            style_path(&StylePatch::Fill(Some(String::from("#DDEBF7")))),
            Some(("fill.color", String::from("#DDEBF7")))
        );
        assert_eq!(
            style_path(&StylePatch::HAlign(HAlign::Center)),
            Some(("alignment.horizontal", String::from("center")))
        );
        assert_eq!(
            style_path(&StylePatch::NumberFormat(String::from("0%"))),
            Some(("num_fmt", String::from("0%")))
        );
        assert_eq!(
            style_path(&StylePatch::FontSizeDelta(-1)),
            Some(("font.size_delta", String::from("-1")))
        );
        assert_eq!(
            style_path(&StylePatch::Borders {
                preset: BorderPreset::All,
                color: String::new()
            }),
            None
        );
    }

    #[test]
    fn a_border_area_is_built_through_serde_for_every_preset() {
        for preset in [
            BorderPreset::All,
            BorderPreset::Outer,
            BorderPreset::Top,
            BorderPreset::Right,
            BorderPreset::Bottom,
            BorderPreset::Left,
            BorderPreset::None,
        ] {
            assert!(border_area(preset, "#5B7DB1").is_ok(), "{preset:?}");
        }
        assert_eq!(
            border_area_json(BorderPreset::Top, "")["item"]["color"],
            "#000000"
        );
    }

    #[test]
    fn an_error_value_is_told_apart_from_text_by_the_cell_type() {
        assert_eq!(value_from(IcCellValue::None, false), CellValue::Empty);
        assert_eq!(
            value_from(IcCellValue::Number(2.5), false),
            CellValue::Number(2.5)
        );
        assert_eq!(
            value_from(IcCellValue::Boolean(true), false),
            CellValue::Boolean(true)
        );
        assert_eq!(
            value_from(IcCellValue::String(String::from("#DIV/0!")), true),
            CellValue::Error(String::from("#DIV/0!"))
        );
        assert_eq!(
            value_from(IcCellValue::String(String::from("Rent")), false),
            CellValue::Text(String::from("Rent"))
        );
    }

    #[test]
    fn rows_become_tab_separated_text_with_quoting_where_needed() {
        let rows = vec![
            vec![String::from("a"), String::from("b\tc")],
            vec![String::from("=IF(A1=\"x\",1,2)"), String::new()],
        ];
        assert_eq!(
            crate::model::tsv_of(&rows),
            "a\t\"b\tc\"\n\"=IF(A1=\"\"x\"\",1,2)\"\t\n"
        );
    }

    // ---- the real engine ----

    #[test]
    fn a_formula_evaluates_as_soon_as_it_is_typed() {
        let mut e = IronCalcEngine::new_empty();
        e.set_cell_input(at(1, 1), "=1+2").unwrap();
        assert_eq!(e.cell_formatted(at(1, 1)), "3");
        assert_eq!(e.cell_input(at(1, 1)), "=1+2");
        assert_eq!(e.cell_value(at(1, 1)), CellValue::Number(3.0));
        e.set_cell_input(at(2, 1), "=1/0").unwrap();
        assert!(matches!(e.cell_value(at(2, 1)), CellValue::Error(_)));
        assert_eq!(e.extent(0), (2, 1));
    }

    /// Seen in the sample (wave 6): only the title "Household budget 2027"
    /// arrived, the rows under it were blank. IronCalc's paste reader is not
    /// flexible: a record whose length differs from the first is dropped
    /// whole. Every row of a ragged block reaches the sheet.
    #[test]
    fn ragged_rows_all_reach_the_sheet() {
        let mut e = IronCalcEngine::new_empty();
        e.set_inputs(
            at(1, 1),
            &[
                vec![String::from("Title")],
                vec![String::from("a"), String::from("b"), String::from("c")],
                vec![String::from("1"), String::from("2")],
            ],
        )
        .unwrap();
        assert_eq!(e.cell_input(at(1, 1)), "Title");
        assert_eq!(e.cell_input(at(2, 1)), "a");
        assert_eq!(e.cell_input(at(2, 3)), "c");
        assert_eq!(e.cell_input(at(3, 2)), "2");
        assert_eq!(e.extent(0), (3, 3));
    }

    #[test]
    fn many_inputs_are_one_undo_step() {
        let mut e = IronCalcEngine::new_empty();
        assert!(!e.can_undo(), "a new workbook has no history");
        e.set_inputs(
            at(1, 1),
            &[
                vec![String::from("1"), String::from("2")],
                vec![String::from("x\ty"), String::from("=A1+B1")],
            ],
        )
        .unwrap();
        assert_eq!(e.cell_formatted(at(2, 2)), "3");
        assert_eq!(e.cell_input(at(2, 1)), "x\ty", "a quoted tab survives");
        e.undo().unwrap();
        assert_eq!(e.cell_input(at(1, 1)), "");
        assert_eq!(e.cell_input(at(2, 2)), "");
        assert!(!e.can_undo());
    }

    #[test]
    fn styles_and_borders_reach_the_cells() {
        let mut e = IronCalcEngine::new_empty();
        let a1 = CellArea::cell(at(1, 1));
        e.update_style(a1, &StylePatch::Bold(true)).unwrap();
        e.update_style(a1, &StylePatch::Fill(Some(String::from("#DDEBF7"))))
            .unwrap();
        e.update_style(
            a1,
            &StylePatch::Borders {
                preset: BorderPreset::All,
                color: String::from("#5B7DB1"),
            },
        )
        .unwrap();
        let style = e.cell_style(at(1, 1));
        assert!(style.bold);
        assert_eq!(
            style.fill.as_deref().map(str::to_uppercase).as_deref(),
            Some("#DDEBF7")
        );
        assert!(style.borders.top.is_some() && style.borders.left.is_some());
    }

    #[test]
    fn a_saved_workbook_loads_back_with_its_values_and_column_widths() {
        let mut e = IronCalcEngine::new_empty();
        e.set_cell_input(at(1, 1), "42").unwrap();
        e.set_cell_input(at(1, 2), "=A1*2").unwrap();
        e.set_column_width(0, 2, 2, 150.0).unwrap();
        e.set_frozen(0, 1, 0).unwrap();
        let bytes = e.save_xlsx().unwrap();
        assert!(bytes.starts_with(b"PK"), "an xlsx is a zip");
        let mut back = IronCalcEngine::new_empty();
        back.load_xlsx(&bytes, "copy").unwrap();
        assert_eq!(back.cell_formatted(at(1, 1)), "42");
        assert_eq!(back.cell_formatted(at(1, 2)), "84");
        assert!(
            (back.column_width(0, 2) - 150.0).abs() < 0.5,
            "{}",
            back.column_width(0, 2)
        );
        assert_eq!(back.frozen(0), (1, 0));
    }

    /// IronCalc keeps a sheet's merges (`<mergeCells>`) on the sheet: they
    /// follow it when it moves and come back from the saved file.
    #[test]
    fn merges_are_saved_into_the_xlsx_and_follow_their_sheet() {
        let mut e = IronCalcEngine::new_empty();
        e.add_sheet().unwrap();
        e.merge(CellArea::spanning(1, 2, 2, 3, 3)).unwrap(); // Sheet2!B2:C3
        e.merge(CellArea::spanning(0, 1, 1, 1, 4)).unwrap(); // Sheet1!A1:D1
        e.merge(CellArea::spanning(0, 1, 2, 1, 2)).unwrap(); // one cell: no merge
        assert_eq!(e.merges(0), vec![CellArea::spanning(0, 1, 1, 1, 4)]);
        e.move_sheet(1, 0).unwrap();
        assert_eq!(e.merges(0), vec![CellArea::spanning(0, 2, 2, 3, 3)], "the merge moved with its sheet");

        let bytes = e.save_xlsx().unwrap();
        let mut back = IronCalcEngine::new_empty();
        back.load_xlsx(&bytes, "copy").unwrap();
        assert_eq!(back.merges(0), vec![CellArea::spanning(0, 2, 2, 3, 3)]);
        assert_eq!(back.merges(1), vec![CellArea::spanning(1, 1, 1, 1, 4)]);

        back.merge(CellArea::spanning(1, 1, 3, 2, 5)).unwrap(); // overlaps A1:D1: replaces it
        assert_eq!(back.merges(1), vec![CellArea::spanning(1, 1, 3, 2, 5)]);
        back.unmerge(CellArea::cell(CellAddr::new(1, 2, 4))).unwrap();
        assert!(back.merges(1).is_empty());
    }

    /// IronCalc refuses input into a cell a merge covers. A merge the file
    /// brought is IronCalc's own like any other, so once it is unmerged its
    /// cells take input again.
    #[test]
    fn an_unmerged_area_from_the_file_takes_input_in_every_cell() {
        let mut e = IronCalcEngine::new_empty();
        let area = CellArea::spanning(0, 1, 1, 2, 2); // A1:B2
        e.merge(area).unwrap();
        assert!(e.set_cell_input(at(2, 2), "covered").is_err(), "B2 is covered by A1:B2");

        let mut back = IronCalcEngine::new_empty();
        back.load_xlsx(&e.save_xlsx().unwrap(), "copy").unwrap();
        assert_eq!(back.merges(0), vec![area]);
        back.unmerge(area).unwrap();
        assert!(back.merges(0).is_empty());
        back.set_cell_input(at(2, 2), "free").unwrap();
        assert_eq!(back.cell_input(at(2, 2)), "free");
    }

    /// A merge is an undo step like any other edit, and a merge IronCalc
    /// refuses (two of its cells hold input) leaves the merge it would have
    /// replaced where it was.
    #[test]
    fn a_merge_undoes_and_a_refused_merge_keeps_the_merge_it_overlaps() {
        let mut e = IronCalcEngine::new_empty();
        let first = CellArea::spanning(0, 1, 1, 2, 2); // A1:B2
        e.set_cell_input(at(1, 1), "kept").unwrap();
        e.merge(first).unwrap();
        e.undo().unwrap();
        assert!(e.merges(0).is_empty(), "undo takes the merge back");
        e.redo().unwrap();
        assert_eq!(e.merges(0), vec![first]);

        e.set_cell_input(at(1, 3), "second").unwrap(); // C1, beside the merge
        assert!(
            e.merge(CellArea::spanning(0, 1, 1, 2, 3)).is_err(),
            "A1 and C1 both hold input"
        );
        assert_eq!(e.merges(0), vec![first], "the refused merge did not replace A1:B2");
        assert_eq!(e.cell_input(at(1, 1)), "kept");
        assert_eq!(e.cell_input(at(1, 3)), "second");
    }

    /// The brief's conditional formatting, IronCalc evaluating it: a cell
    /// that matches a rule shows the rule's look, the others their own.
    #[test]
    fn a_conditional_format_colours_the_matching_cells_and_clearing_it_restores_them() {
        let mut e = IronCalcEngine::new_empty();
        for (row, v) in [(1, "1"), (2, "6"), (3, "9")] {
            e.set_cell_input(at(row, 1), v).unwrap();
        }
        let area = CellArea::spanning(0, 1, 1, 3, 1);
        e.add_conditional_format(area, &CondRule::GreaterThan(String::from("5")), CondLook::default())
            .unwrap();
        let list = e.conditional_formats(0);
        assert_eq!(list.len(), 1);
        let _words = crate::l10n::in_english();
        let said = azul_appkit::l10n::t_text(&list[0].description);
        assert_eq!((list[0].area, said.as_str()), (area, "Cell value > 5"));
        assert_eq!(e.cell_style(at(1, 1)).fill, None, "1 is not > 5");
        let six = e.cell_style(at(2, 1));
        assert_eq!(six.fill.as_deref().map(str::to_ascii_uppercase).as_deref(), Some("#FFC7CE"));
        assert_eq!(six.font_color.as_deref().map(str::to_ascii_uppercase).as_deref(), Some("#9C0006"));

        e.clear_conditional_formats(CellArea::cell(at(2, 1))).unwrap();
        assert!(e.conditional_formats(0).is_empty());
        assert_eq!(e.cell_style(at(2, 1)).fill, None);
    }

    /// A rule of "at least" and "at most" takes the cell that equals the limit as well.
    #[test]
    fn a_rule_of_at_least_and_at_most_takes_the_cell_that_equals_the_limit() {
        let mut e = IronCalcEngine::new_empty();
        for (row, v) in [(1, "1"), (2, "6"), (3, "9")] {
            e.set_cell_input(at(row, 1), v).unwrap();
        }
        let area = CellArea::spanning(0, 1, 1, 3, 1);
        e.add_conditional_format(area, &CondRule::GreaterOrEqual(String::from("6")), CondLook::default())
            .unwrap();
        let has_fill = |e: &IronCalcEngine, row| e.cell_style(at(row, 1)).fill.is_some();
        assert_eq!((has_fill(&e, 1), has_fill(&e, 2), has_fill(&e, 3)), (false, true, true));
        e.clear_conditional_formats(area).unwrap();
        e.add_conditional_format(area, &CondRule::LessOrEqual(String::from("6")), CondLook::default())
            .unwrap();
        assert_eq!((has_fill(&e, 1), has_fill(&e, 2), has_fill(&e, 3)), (true, true, false));
    }

    #[test]
    fn sheets_can_be_added_renamed_and_listed() {
        let mut e = IronCalcEngine::new_empty();
        e.add_sheet().unwrap();
        e.rename_sheet(1, "Data").unwrap();
        let names: Vec<String> = e.sheets().into_iter().map(|s| s.name).collect();
        assert_eq!(names.len(), 2);
        assert_eq!(names[1], "Data");
        assert!(e.sheets().iter().all(|s| !s.hidden));
    }

    #[test]
    fn the_budget_sample_builds_and_evaluates_on_ironcalc() {
        let mut e = IronCalcEngine::new_empty();
        crate::sample::budget(&mut e).unwrap();
        // Rent Q1 = 3 x 1250; the Q2 projection reads GrowthRate (3%).
        assert_eq!(
            e.cell_value(CellAddr::new(0, 3, 5)),
            CellValue::Number(3750.0)
        );
        match e.cell_value(CellAddr::new(0, 3, 6)) {
            CellValue::Number(n) => assert!((n - 3862.5).abs() < 1e-6, "{n}"),
            other => panic!("the projection is {other:?}"),
        }
        assert_eq!(e.frozen(0), (2, 0));
    }

    /// The crash the engine study found: a chain of 5,000 cells evaluated
    /// from its far end (A1 reads the last link) needs ~15 MB of stack -
    /// more than a main thread has. On the engine thread's 256 MB it
    /// evaluates.
    #[test]
    fn a_five_thousand_cell_chain_evaluates_on_the_engine_thread() {
        let engine = spawn_engine(|| Box::new(IronCalcEngine::new_empty())).expect("engine thread");
        let mut tsv = String::from("=A5001\n1\n");
        for row in 3..=5001 {
            tsv.push_str(&format!("=A{}+1\n", row - 1));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        engine
            .send(EngineMsg {
                seq: 1,
                command: Command::Paste { at: at(1, 1), tsv },
                view: ViewRequest {
                    sheet: 0,
                    rows: vec![(1, 1)],
                    columns: vec![(1, 1)],
                    selection: Vec::new(),
                },
                reply: tx,
            })
            .unwrap();
        let reply = rx.recv().expect("the engine thread survived");
        assert_eq!(reply.result, Ok(()));
        assert_eq!(reply.snapshot.cells[0].formatted, "5000");
    }
}
