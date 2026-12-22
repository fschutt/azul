//! The spreadsheet engine behind a trait.
//!
//! The UI never talks to IronCalc directly: it sends commands to the engine
//! thread (`crate::worker`), which drives a [`SheetEngine`]. The real one is
//! `crate::ironcalc_engine::IronCalcEngine`; the tests drive
//! `crate::fake_engine::FakeEngine`. Everything here is plain Rust (no azul); its words are
//! keys of AzSheets' resources (`azul_appkit::l10n`), which the UI thread says: the engine
//! thread has no language.
//!
//! Addresses follow IronCalc: the sheet is 0-based, rows and columns are
//! 1-based (rows up to 1,048,576, columns up to 16,384).

use azul_appkit::l10n::{is_key, Phrase, Text};

/// What an engine call answers when it fails: a sentence for the user - IronCalc's own words,
/// or one of AzSheets' as a key with its detail ([`keyed_error`]); [`error_text`] reads it.
pub type EngineError = String;

/// AzSheets' own sentence `key` as an [`EngineError`]; `why`, the detail (IronCalc's words),
/// is its `$why` (none for a sentence without one).
#[must_use]
pub fn keyed_error(key: &str, why: &str) -> EngineError {
    if why.is_empty() {
        key.to_string()
    } else {
        format!("{key}\u{1f}{why}")
    }
}

/// An [`EngineError`] as words to show: AzSheets' sentence (a key, with its detail) or
/// IronCalc's own words as they are.
#[must_use]
pub fn error_text(error: &str) -> Text {
    match error.split_once('\u{1f}') {
        Some((key, why)) if is_key(key) => Text::from(Phrase::new(key).arg("why", why)),
        _ if is_key(error) => Text::key(error),
        _ => Text::plain(error),
    }
}

/// The last row of a sheet (Excel's and IronCalc's limit).
pub const LAST_ROW: i32 = 1_048_576;
/// The last column of a sheet (`XFD`).
pub const LAST_COLUMN: i32 = 16_384;
/// How many px of the engine make one unit of the width of an `.xlsx` column (the width of a digit of the default font).
pub const COLUMN_PX_PER_UNIT: f64 = 9.0;
/// How many px of the engine make one point of the height of an `.xlsx` row.
pub const ROW_PX_PER_POINT: f64 = 1.5625;

/// One cell: sheet 0-based, row and column 1-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct CellAddr {
    pub sheet: u32,
    pub row: i32,
    pub column: i32,
}

impl CellAddr {
    #[must_use]
    pub const fn new(sheet: u32, row: i32, column: i32) -> Self {
        Self { sheet, row, column }
    }
}

/// An inclusive rectangle of cells; `width` and `height` are at least 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct CellArea {
    pub sheet: u32,
    pub row: i32,
    pub column: i32,
    pub width: i32,
    pub height: i32,
}

impl CellArea {
    /// The one cell `at`.
    #[must_use]
    pub const fn cell(at: CellAddr) -> Self {
        Self {
            sheet: at.sheet,
            row: at.row,
            column: at.column,
            width: 1,
            height: 1,
        }
    }

    /// The area between two corners, given in any order.
    #[must_use]
    pub fn spanning(sheet: u32, r0: i32, c0: i32, r1: i32, c1: i32) -> Self {
        let (top, bottom) = (r0.min(r1), r0.max(r1));
        let (left, right) = (c0.min(c1), c0.max(c1));
        Self {
            sheet,
            row: top,
            column: left,
            width: right - left + 1,
            height: bottom - top + 1,
        }
    }

    /// The bottom row, inclusive.
    #[must_use]
    pub const fn last_row(&self) -> i32 {
        self.row + self.height - 1
    }

    /// The right column, inclusive.
    #[must_use]
    pub const fn last_column(&self) -> i32 {
        self.column + self.width - 1
    }

    /// Whether (`row`, `column`) lies inside (the sheet is not compared).
    #[must_use]
    pub const fn contains(&self, row: i32, column: i32) -> bool {
        row >= self.row
            && row <= self.last_row()
            && column >= self.column
            && column <= self.last_column()
    }

    /// The part inside rows `1..=max_row` and columns `1..=max_column`;
    /// `None` when nothing is left (an empty sheet, an area past the data).
    #[must_use]
    pub fn clip(&self, max_row: i32, max_column: i32) -> Option<CellArea> {
        let top = self.row.max(1);
        let left = self.column.max(1);
        let bottom = self.last_row().min(max_row);
        let right = self.last_column().min(max_column);
        if top > bottom || left > right {
            return None;
        }
        Some(Self {
            sheet: self.sheet,
            row: top,
            column: left,
            width: right - left + 1,
            height: bottom - top + 1,
        })
    }
}

/// A cell's evaluated value.
#[derive(Clone, Debug, PartialEq)]
pub enum CellValue {
    Empty,
    Number(f64),
    Text(String),
    Boolean(bool),
    /// An error value, as displayed (`#DIV/0!`, `#NAME?`).
    Error(String),
}

/// Horizontal alignment; `General` puts numbers right and text left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum HAlign {
    #[default]
    General,
    Left,
    Center,
    Right,
}

/// Vertical alignment inside the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum VAlign {
    #[default]
    Bottom,
    Center,
    Top,
}

/// A cell's border, edge by edge: the `#RRGGBB` colour of a thin line, or
/// `None` for no line.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct CellBorders {
    pub top: Option<String>,
    pub right: Option<String>,
    pub bottom: Option<String>,
    pub left: Option<String>,
}

/// IronCalc's default font size (`Font::default().sz`); rendered as px.
pub const DEFAULT_FONT_SIZE: i32 = 12;

/// How a cell looks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// IronCalc's `font.sz`.
    pub font_size: i32,
    /// `#RRGGBB`; `None` = automatic.
    pub font_color: Option<String>,
    /// `#RRGGBB`; `None` = no fill.
    pub fill: Option<String>,
    pub h_align: HAlign,
    pub v_align: VAlign,
    pub wrap: bool,
    /// The number format code (`general`, `#,##0.00`, `0%`).
    pub num_fmt: String,
    pub borders: CellBorders,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            font_size: DEFAULT_FONT_SIZE,
            font_color: None,
            fill: None,
            h_align: HAlign::General,
            v_align: VAlign::Bottom,
            wrap: false,
            num_fmt: String::from("general"),
            borders: CellBorders::default(),
        }
    }
}

/// Which edges a border command draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderPreset {
    /// Every edge of every cell.
    All,
    /// The outline of the area.
    Outer,
    Top,
    Right,
    Bottom,
    Left,
    /// Remove the borders.
    None,
}

/// One change to the style of an area.
#[derive(Clone, Debug, PartialEq)]
pub enum StylePatch {
    Bold(bool),
    Italic(bool),
    Underline(bool),
    Strike(bool),
    FontSize(i32),
    FontSizeDelta(i32),
    FontColor(Option<String>),
    Fill(Option<String>),
    HAlign(HAlign),
    VAlign(VAlign),
    Wrap(bool),
    NumberFormat(String),
    Borders { preset: BorderPreset, color: String },
}

/// A conditional-format rule: Excel's "Highlight Cells Rules" and the
/// average rules - the basic set.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CondRule {
    GreaterThan(String),
    GreaterOrEqual(String),
    LessThan(String),
    LessOrEqual(String),
    Between(String, String),
    EqualTo(String),
    TextContains(String),
    Duplicates,
    AboveAverage,
    BelowAverage,
}

impl CondRule {
    /// What the rule says ("Cell value > 5"), in words the window says.
    #[must_use]
    pub fn describe(&self) -> Text {
        match self {
            Self::GreaterThan(v) => Phrase::new("azsheets-rule-greater").arg("value", v.as_str()).into(),
            Self::GreaterOrEqual(v) => Phrase::new("azsheets-rule-greater-equal").arg("value", v.as_str()).into(),
            Self::LessThan(v) => Phrase::new("azsheets-rule-less").arg("value", v.as_str()).into(),
            Self::LessOrEqual(v) => Phrase::new("azsheets-rule-less-equal").arg("value", v.as_str()).into(),
            Self::Between(a, b) => Phrase::new("azsheets-rule-between")
                .arg("low", a.as_str())
                .arg("high", b.as_str())
                .into(),
            Self::EqualTo(v) => Phrase::new("azsheets-rule-equal").arg("value", v.as_str()).into(),
            Self::TextContains(t) => Phrase::new("azsheets-rule-contains").arg("text", t.as_str()).into(),
            Self::Duplicates => Text::key("azsheets-cond-duplicates"),
            Self::AboveAverage => Text::key("azsheets-cond-above-average"),
            Self::BelowAverage => Text::key("azsheets-cond-below-average"),
        }
    }
}

/// How a matching cell looks: a fill and a text color, `#RRGGBB`, each one of the short palettes the drawer of a rule offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CondLook {
    pub fill: &'static str,
    pub ink: &'static str,
}

impl CondLook {
    /// The fills a rule offers: light red, yellow, green, blue, gray (Excel's light red, yellow and green come first).
    pub const FILLS: [&'static str; 5] = ["#FFC7CE", "#FFEB9C", "#C6EFCE", "#DDEBF7", "#E7E6E6"];
    /// The text colors, in the order of the fills: the dark partner of each fill.
    pub const INKS: [&'static str; 5] = ["#9C0006", "#9C5700", "#006100", "#1F4E79", "#404040"];
    /// The names of the colors of both palettes, in their order (keys of AzSheets' resources).
    pub const NAMES: [&'static str; 5] = [
        "azsheets-color-red",
        "azsheets-color-yellow",
        "azsheets-color-green",
        "azsheets-color-blue",
        "azsheets-color-gray",
    ];

    /// The look with the fill and the text color at these places of the palettes (a place past the end is the last one).
    #[must_use]
    pub const fn of(fill: usize, ink: usize) -> Self {
        let last = Self::FILLS.len() - 1;
        Self {
            fill: Self::FILLS[if fill < last { fill } else { last }],
            ink: Self::INKS[if ink < last { ink } else { last }],
        }
    }

    /// (`#RRGGBB` fill, `#RRGGBB` text).
    #[must_use]
    pub const fn colors(self) -> (&'static str, &'static str) {
        (self.fill, self.ink)
    }
}

impl Default for CondLook {
    /// Light red fill with dark red text.
    fn default() -> Self {
        Self::of(0, 0)
    }
}

/// A conditional format of a sheet, as the rules list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConditionalFormat {
    /// Its place in the sheet's list (what deleting it names).
    pub index: usize,
    pub area: CellArea,
    /// What the rule says ([`CondRule::describe`]).
    pub description: Text,
}

/// A sheet tab.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetInfo {
    pub name: String,
    /// The tab colour, `#RRGGBB`.
    pub color: Option<String>,
    pub hidden: bool,
}

/// A defined name (`GrowthRate` = `Assumptions!$C$2`).
#[derive(Clone, Debug, PartialEq)]
pub struct DefinedName {
    pub name: String,
    /// `None` = the workbook, `Some(sheet)` = local to that sheet.
    pub scope: Option<u32>,
    pub formula: String,
}

/// Where the fill handle was dragged to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillTo {
    /// Extend the source down (or up) to this row.
    Row(i32),
    /// Extend the source right (or left) to this column.
    Column(i32),
}

/// A workbook the UI can drive. Every mutating call is one undo step unless
/// it says otherwise, and recalculates what it must before it returns.
pub trait SheetEngine: Send {
    // ---- the workbook ----

    /// Replaces the workbook with an empty one (one sheet, "Sheet1").
    fn new_workbook(&mut self, name: &str) -> Result<(), EngineError>;
    /// Replaces the workbook with an `.xlsx` file's (evaluated after loading).
    fn load_xlsx(&mut self, bytes: &[u8], name: &str) -> Result<(), EngineError>;
    /// The workbook as an `.xlsx` file.
    fn save_xlsx(&self) -> Result<Vec<u8>, EngineError>;
    fn workbook_name(&self) -> String;
    /// Recalculates every formula.
    fn evaluate(&mut self);
    fn undo(&mut self) -> Result<(), EngineError>;
    fn redo(&mut self) -> Result<(), EngineError>;
    fn can_undo(&self) -> bool;
    fn can_redo(&self) -> bool;
    /// The last `steps` undo steps were made by one command (a filter hides its rows in runs, one call for each): Undo takes them back
    /// together, and Redo does them together (`crate::undo_groups`).
    fn group_undo(&mut self, steps: usize);
    /// A change that is no group was made, or the workbook was replaced: the groups are forgotten, and Undo is one step at a time again.
    fn end_undo_groups(&mut self);
    /// The undo steps the workbook has made so far, as Undo takes them back: a group counts once, Undo and Redo leave the number as it
    /// is, and a new or loaded workbook starts it over. A command made as many steps as the number grew by.
    fn undo_steps_made(&self) -> u64;

    // ---- sheets ----

    fn sheets(&self) -> Vec<SheetInfo>;
    fn add_sheet(&mut self) -> Result<(), EngineError>;
    fn rename_sheet(&mut self, sheet: u32, name: &str) -> Result<(), EngineError>;
    fn delete_sheet(&mut self, sheet: u32) -> Result<(), EngineError>;
    fn move_sheet(&mut self, sheet: u32, to: u32) -> Result<(), EngineError>;
    fn set_sheet_color(&mut self, sheet: u32, color: Option<&str>) -> Result<(), EngineError>;

    // ---- cells ----

    fn set_cell_input(&mut self, at: CellAddr, input: &str) -> Result<(), EngineError>;
    /// Many inputs as ONE undo step (sort, remove duplicates): `rows[i][j]`
    /// goes to (`top_left.row + i`, `top_left.column + j`).
    fn set_inputs(&mut self, top_left: CellAddr, rows: &[Vec<String>]) -> Result<(), EngineError>;
    /// Tab-separated text (a clipboard paste) as ONE undo step.
    fn paste_tsv(&mut self, top_left: CellAddr, tsv: &str) -> Result<(), EngineError>;
    /// Copies the cells of `source` to the area whose top left cell is `to`, as ONE undo step: what a cell holds and how it looks, the
    /// references of a formula moved with it (`=A1` one row further down is `=A2`). With `cut` the cells move: the source is empty
    /// afterwards, also where the two areas overlap.
    ///
    /// # Errors
    /// The copy would stand over the edge of the sheet, or a sheet is not there. Nothing is changed then.
    fn copy_cells(&mut self, source: CellArea, to: CellAddr, cut: bool) -> Result<(), EngineError> {
        // an engine that cannot move references copies the inputs as they are
        let held = source.held_by(self.extent(source.sheet));
        held.fits_at(to)?;
        let rows: Vec<Vec<String>> = (held.row..=held.last_row())
            .map(|row| (held.column..=held.last_column()).map(|column| self.cell_input(CellAddr::new(held.sheet, row, column))).collect())
            .collect();
        if cut {
            self.clear_contents(held)?;
        }
        self.set_inputs(to, &rows)
    }
    /// Takes the cells of `source` for a paste: until other cells are taken, [`Self::copy_cells`] of the same area (a copy, not a move) puts
    /// down what they hold NOW, whatever is typed over them, cleared or sorted meanwhile. An engine that cannot keep them copies the cells
    /// as they are when they are pasted.
    ///
    /// # Errors
    /// The sheet is not there.
    fn take_cells(&mut self, _source: CellArea) -> Result<(), EngineError> {
        Ok(())
    }
    /// Whether the engine reads and shows numbers with a decimal comma (`1.234,50`), its formulas with `;` between the arguments.
    fn decimal_comma(&self) -> bool {
        false
    }
    /// The formula (`=SUM(A1:A3)`) or the typed text; empty for an empty cell.
    fn cell_input(&self, at: CellAddr) -> String;
    /// The text that puts what the cell holds into another cell ([`Self::set_cell_input`], [`Self::set_inputs`]): the number itself where
    /// [`Self::cell_input`] has the date a person reads, and a text that looks like a number marked as a text. For moving cells, never for
    /// showing them.
    fn cell_held(&self, at: CellAddr) -> String {
        self.cell_input(at)
    }
    fn cell_value(&self, at: CellAddr) -> CellValue;
    /// The displayed text: the value with its number format applied.
    fn cell_formatted(&self, at: CellAddr) -> String;
    fn cell_style(&self, at: CellAddr) -> CellStyle;
    /// The (row, column) of every cell the sheet holds something for (a value, a formula or a style), in any order; `None` when the engine
    /// cannot say (the caller looks at every cell up to the extent).
    fn occupied(&self, _sheet: u32) -> Option<Vec<(i32, i32)>> {
        None
    }
    /// The cell's own style, without the conditional formats that match it now. What a file keeps for the cell.
    fn cell_own_style(&self, at: CellAddr) -> CellStyle {
        self.cell_style(at)
    }
    fn update_style(&mut self, area: CellArea, patch: &StylePatch) -> Result<(), EngineError>;
    /// Several style changes of one area as ONE undo step (Format Cells'
    /// OK): undo takes them all back at once.
    fn update_styles(&mut self, area: CellArea, patches: &[StylePatch]) -> Result<(), EngineError>;
    fn clear_contents(&mut self, area: CellArea) -> Result<(), EngineError>;
    fn clear_formats(&mut self, area: CellArea) -> Result<(), EngineError>;
    fn auto_fill(&mut self, source: CellArea, to: FillTo) -> Result<(), EngineError>;

    // ---- rows and columns ----

    fn insert_rows(&mut self, sheet: u32, row: i32, count: i32) -> Result<(), EngineError>;
    fn delete_rows(&mut self, sheet: u32, row: i32, count: i32) -> Result<(), EngineError>;
    fn insert_columns(&mut self, sheet: u32, column: i32, count: i32) -> Result<(), EngineError>;
    fn delete_columns(&mut self, sheet: u32, column: i32, count: i32) -> Result<(), EngineError>;
    /// In px; 0 for a hidden column.
    fn column_width(&self, sheet: u32, column: i32) -> f64;
    fn set_column_width(
        &mut self,
        sheet: u32,
        first: i32,
        last: i32,
        px: f64,
    ) -> Result<(), EngineError>;
    /// In px; 0 for a hidden row.
    fn row_height(&self, sheet: u32, row: i32) -> f64;
    fn set_row_height(
        &mut self,
        sheet: u32,
        first: i32,
        last: i32,
        px: f64,
    ) -> Result<(), EngineError>;
    fn set_rows_hidden(
        &mut self,
        sheet: u32,
        first: i32,
        last: i32,
        hidden: bool,
    ) -> Result<(), EngineError>;
    /// Whether the row is hidden (by a filter or by the person); a row of height 0 that is not hidden is not.
    fn row_hidden(&self, sheet: u32, row: i32) -> bool;
    /// The frozen panes: (rows, columns).
    fn frozen(&self, sheet: u32) -> (i32, i32);
    fn set_frozen(&mut self, sheet: u32, rows: i32, columns: i32) -> Result<(), EngineError>;
    fn show_grid_lines(&self, sheet: u32) -> bool;
    fn set_show_grid_lines(&mut self, sheet: u32, show: bool) -> Result<(), EngineError>;
    /// (max_row, max_column) of the stored cells; (0, 0) for an empty sheet.
    fn extent(&self, sheet: u32) -> (i32, i32);

    // ---- defined names ----

    fn defined_names(&self) -> Vec<DefinedName>;
    fn add_defined_name(
        &mut self,
        name: &str,
        scope: Option<u32>,
        formula: &str,
    ) -> Result<(), EngineError>;
    fn delete_defined_name(&mut self, name: &str, scope: Option<u32>) -> Result<(), EngineError>;

    // ---- merged cells ----

    /// The merged areas of `sheet`, top to bottom, left to right.
    fn merges(&self, sheet: u32) -> Vec<CellArea>;
    /// Merges `area` (one cell is no merge); a merge it overlaps is
    /// replaced. Refused, changing nothing, when more than one of its cells
    /// holds input: a merged cell keeps one value (`ops::merge_and_center`
    /// clears the others first). The workbook keeps it and writes it into the
    /// `.xlsx`.
    fn merge(&mut self, area: CellArea) -> Result<(), EngineError>;
    /// Removes every merge of `area`'s sheet that overlaps `area`.
    fn unmerge(&mut self, area: CellArea) -> Result<(), EngineError>;

    // ---- conditional formats ----

    /// The conditional formats of `sheet`, in the sheet's order. A cell's
    /// [`Self::cell_style`] shows the ones that match it.
    fn conditional_formats(&self, sheet: u32) -> Vec<ConditionalFormat>;
    /// Adds `rule` over `area`, matching cells drawn in `look`.
    fn add_conditional_format(&mut self, area: CellArea, rule: &CondRule, look: CondLook) -> Result<(), EngineError>;
    /// Removes the conditional formats overlapping `area` (Excel's "Clear
    /// Rules from Selected Cells").
    fn clear_conditional_formats(&mut self, area: CellArea) -> Result<(), EngineError>;
}

impl CellArea {
    /// The part of the area a copy takes: a whole column ends at the last row of the sheet's data (`extent`), and an area past the data
    /// is its first cell.
    #[must_use]
    pub fn held_by(&self, extent: (i32, i32)) -> CellArea {
        CellArea::spanning(
            self.sheet,
            self.row,
            self.column,
            self.last_row().min(extent.0).max(self.row),
            self.last_column().min(extent.1).max(self.column),
        )
    }

    /// Whether the area, put down at `to`, stays on the sheet.
    ///
    /// # Errors
    /// The sentence that says it does not.
    pub fn fits_at(&self, to: CellAddr) -> Result<(), EngineError> {
        if to.row < 1 || to.column < 1 || to.row > LAST_ROW - (self.height - 1) || to.column > LAST_COLUMN - (self.width - 1) {
            return Err(keyed_error("azsheets-paste-past-edge", ""));
        }
        Ok(())
    }

    /// Whether the two areas share a cell (on the same sheet).
    #[must_use]
    pub const fn overlaps(&self, other: &CellArea) -> bool {
        self.sheet == other.sheet
            && self.row <= other.last_row()
            && other.row <= self.last_row()
            && self.column <= other.last_column()
            && other.column <= self.last_column()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_spanning_two_corners_in_any_order_is_the_same_rectangle() {
        let a = CellArea::spanning(0, 5, 4, 2, 1);
        let b = CellArea::spanning(0, 2, 1, 5, 4);
        assert_eq!(a, b);
        assert_eq!((a.row, a.column, a.width, a.height), (2, 1, 4, 4));
        assert_eq!((a.last_row(), a.last_column()), (5, 4));
    }

    #[test]
    fn an_area_contains_its_corners_and_nothing_outside() {
        let a = CellArea::spanning(0, 2, 2, 4, 3);
        assert!(a.contains(2, 2) && a.contains(4, 3) && a.contains(3, 2));
        assert!(!a.contains(1, 2) && !a.contains(5, 3) && !a.contains(3, 4) && !a.contains(3, 1));
    }

    #[test]
    fn clipping_keeps_the_part_inside_the_data_and_drops_an_area_past_it() {
        let whole_column = CellArea::spanning(0, 1, 2, LAST_ROW, 2);
        assert_eq!(
            whole_column.clip(10, 5),
            Some(CellArea::spanning(0, 1, 2, 10, 2))
        );
        let past = CellArea::spanning(0, 20, 1, 30, 1);
        assert_eq!(past.clip(10, 5), None);
        assert_eq!(
            CellArea::cell(CellAddr::new(0, 1, 1)).clip(0, 0),
            None,
            "an empty sheet"
        );
    }
}
