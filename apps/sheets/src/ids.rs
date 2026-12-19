//! Every id AzSheets puts on a node, with the app's prefix (`__azsheets_`,
//! as the widgets carry `__azul_`; user ruling 2026-10-02), each spelled
//! ONCE here. Scripts find the nodes by them (`#__azsheets_grid`).

use azul::str::String as AzString;

/// The cell grid (scripts focus it).
pub const GRID: AzString = AzString::from_const_str("__azsheets_grid");
/// The formula bar's field.
pub const FORMULA: AzString = AzString::from_const_str("__azsheets_formula");
/// The ✓ in front of the formula bar of a desktop while a cell is edited: the edit goes in (R-095).
pub const FORMULA_COMMIT: AzString = AzString::from_const_str("__azsheets_formula-commit");
/// The ✗ beside it: the edit is dropped.
pub const FORMULA_CANCEL: AzString = AzString::from_const_str("__azsheets_formula-cancel");
/// The name box.
pub const NAME_BOX: AzString = AzString::from_const_str("__azsheets_name-box");
/// The band: the range, the formula and the search line.
pub const FORMULA_ROW: AzString = AzString::from_const_str("__azsheets_formula-row");
/// The formula autocomplete's row.
pub const SUGGESTIONS: AzString = AzString::from_const_str("__azsheets_suggestions");
/// The field a sheet is renamed in.
pub const SHEET_RENAME: AzString = AzString::from_const_str("__azsheets_sheet-rename");
/// The side panel (Insert Function, Name Manager, Find, Charts).
pub const SIDE_PANEL: AzString = AzString::from_const_str("__azsheets_side-panel");
/// The chips of the Styles group on the Home tab.
pub const STYLE_CHIPS: AzString = AzString::from_const_str("__azsheets_style-chips");
/// The code field of the rule drawer.
pub const RULE_CODE: AzString = AzString::from_const_str("__azsheets_rule-code");
/// The card under the band while a formula is edited.
pub const FORMULA_CARD: AzString = AzString::from_const_str("__azsheets_formula-card");
/// The Find field.
pub const FIND: AzString = AzString::from_const_str("__azsheets_find");
/// One page of the File pages (`backstage_page`): `__azsheets_backstage-info`, `__azsheets_backstage-save-as`, ...
#[must_use]
pub fn backstage_page(name: &str) -> AzString {
    AzString::from(format!("__azsheets_backstage-{}", name.to_lowercase().replace(' ', "-")))
}
/// The row of the File page `name` in a desktop's list of the pages ("New" -> `__azsheets_backstage-new-row`).
#[must_use]
pub fn backstage_row(name: &str) -> String {
    format!("{}-row", backstage_page(name).as_str())
}
/// Backstage > New > Blank workbook.
pub const NEW_BLANK: AzString = AzString::from_const_str("__azsheets_new-blank");
/// Backstage > New > the sample.
pub const NEW_SAMPLE: AzString = AzString::from_const_str("__azsheets_new-sample");
/// The workbook screen (formula bar, grid).
pub const WORKBOOK: AzString = AzString::from_const_str("__azsheets_workbook");

/// The strip of pages of the page view.
pub const PAGES: AzString = AzString::from_const_str("__azsheets_pages");

/// The prefix of the Open list's rows: `__azsheets_open-<index>`.
pub const OPEN_ROW_PREFIX: &str = "__azsheets_open-";

/// The id of the Open list's row `index`.
#[must_use]
pub fn open_row(index: usize) -> AzString {
    AzString::from(format!("{OPEN_ROW_PREFIX}{index}"))
}

/// The frame of the window (azul's `AppFrame`): the sidebar, the ribbon, the grid.
pub const FRAME: AzString = AzString::from_const_str("__azsheets_frame");
/// The sidebar: the open workbooks, the sheets, the names; collapsed, the rail.
pub const SIDEBAR: AzString = AzString::from_const_str("__azsheets_sidebar");
/// The ribbon: the tab row and the active tab's band (File shows the range and the formula).
pub const RIBBON: AzString = AzString::from_const_str("__azsheets_ribbon");
/// The pane that opens on demand (functions, names, find, chart, conditional formatting).
pub const PREVIEW: AzString = AzString::from_const_str("__azsheets_pane");

/// The chart types in the header of the chart view.
pub const CHART_TYPES: AzString = AzString::from_const_str("__azsheets_chart-types");
/// The title line of the chart view.
pub const CHART_TITLE: AzString = AzString::from_const_str("__azsheets_chart-title");

