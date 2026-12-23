//! Data table widget - rows of records under a header of column titles: a
//! sortable, filterable, editable table over as many rows as the app has
//! (500,000 x 25 is the yardstick), with a cell cursor, row selection,
//! resizable columns and a filter row. The table of a records app, a
//! dashboard, a log viewer, a system monitor.
//!
//! GENERIC OVER ITS DATA: the table holds no rows. It asks the app for the
//! cells it shows through a DATA callback ([`DataTable::with_data_source`]:
//! the shown text and the number a Number / Date column sorts by), given the
//! APP'S row index and the column. Only the rows in view are ever asked for
//! and built.
//!
//! VIRTUALISED IN WHOLE ROWS (the scroll window of [`super::cell_grid`]):
//! the table shows the rows from [`DataTableView::top`] until its box is
//! full, and the columns from the frozen ones, then
//! [`DataTableView::left_column`]. The wheel, the keyboard and the table's
//! own scroll bars move `top` / `left_column`, never a pixel offset, so the
//! header (and the filter row under it) stay put by construction and
//! 500,000 rows need no 12-million-pixel scroll extent.
//!
//! THE BOX IS THE LAYOUT'S: the table node holds ONE `VirtualView` (a flex
//! item of the table's column) that renders the rows into the box the layout
//! gives it - the room the chrome around the table leaves, at any text size,
//! with the keyboard up or not - so the rows built, the scroll bars and the
//! last page always fit it and an app computes no height.
//! [`DataTable::with_viewport`] is only a hint for the builds that have no
//! layout. The table follows the system's text size by what the app passes
//! ([`DataTable::with_text_scale`]).
//!
//! SORT AND FILTER, BUILT IN: a click on a header sorts by its column
//! (ascending, descending, unsorted - stable), Shift+click adds the column
//! as one more key; the filter row under the header filters (Text:
//! contains, `=x` equals; Number: `5`, `=5`, `>5`, `<=5`, `5..10`; Date:
//! `2024`, `2024-03`, `2024-03-05`, `>2024-01`, `2024-01..2024-03`). The
//! rows shown are [`DataTableView::order`] - the app's row indices, top to
//! bottom - which the table computes itself, OFF THE UI THREAD for a big
//! table: the keys are read through the data callback in slices on a timer
//! (the callback is the app's, and a managed-language host must be called
//! on the UI thread), then sorted and filtered on an azul `Thread`; the
//! table says "Sorting..." meanwhile and stays usable, and an
//! [`DataTableEventKind::OrderReady`] event brings the order. A table of up
//! to [`DATA_TABLE_SYNC_ROWS`] rows is ordered at once, in the handler.
//!
//! ROWS THAT CHANGE: the order is made of the rows the app had when the
//! query ran. When the app's rows change (a refresh, a log line appended,
//! values edited) it calls [`DataTableView::invalidate_order`] on its view:
//! a table of up to [`DATA_TABLE_SYNC_ROWS`] rows shows the new rows in the
//! order of its sort and filters at its next build, a bigger one once the
//! app calls [`DataTable::start_query`] (with the new rows). The table
//! cannot tell by itself - it holds no rows and reads only the rows in view.
//!
//! THE APP OWNS THE STATE: the sort, the filters, the order, the selection,
//! the scroll position, an edit and a drag in progress are the
//! [`DataTableView`] the app hands in; every action reports a
//! [`DataTableEvent`] whose `view` is the NEXT view. The app stores
//! `event.view` and rebuilds; the kinds say what else happened (an edit was
//! committed, a column resized ...).
//!
//! EDITING: F2, Enter or a double-click edits the cursor's cell of an
//! editable column (a typed character starts an edit that replaces it);
//! Enter keeps the edit, Tab keeps it and moves right, Escape cancels. The
//! app VALIDATES through [`DataTable::with_on_edit`]: it stores the value
//! and accepts, or refuses with a reason - the edit then stays open and the
//! table reports [`DataTableEventKind::EditRefused`] with the reason.
//!
//! KEYBOARD (the table is ONE Tab stop): the arrows move the cell cursor
//! (Shift+Up / Down extend the row selection, Ctrl / Cmd+Up / Down move the
//! cursor alone), Page Up / Down by a screen, Home / End to the first / last
//! column, Ctrl+Home / Ctrl+End to the first / last row, Ctrl+A selects
//! every row shown, Ctrl+Space toggles the cursor's row (Space alone does in
//! a table with boxes), Ctrl+F edits the filter of the cursor's column,
//! Ctrl+C copies the selected rows (tab-separated text and an HTML table).
//! The chord of Space is the Control key itself, on a Mac too. Space with
//! Cmd or the Win key held does nothing in the table: Cmd+Space is
//! Spotlight, Win+Space the input switch of Windows.
//!
//! A COLUMN OF BOXES ([`DataTable::with_row_checkboxes`]): the table makes
//! a column of its own at the left, 44 px wide and never scrolled away. The
//! box of a row toggles the row and keeps the others; Shift adds the rows
//! from the anchor to it. The box in the header selects every row shown, or
//! none when every one is selected, and is half-filled while some are. A
//! click on a box is a `Select` event like a click on the row, and starts no
//! drag. The column is no data column: the cursor never rests on it, and
//! the data columns' indices in [`DataTableCellRef`] are the same with and
//! without it.
//!
//! A RIGHT CLICK ACTS ON THE SELECTION: the row under the pointer joins the selection first, as a left click with the same keys
//! would select it (a row that is selected keeps the whole selection). The `ContextMenu` event then holds the pointer in the table's
//! pixels (`x`, `y`) and in the window's (`window_x`, `window_y`: what `CallbackInfo::open_menu_at` takes), and
//! [`DataTableView::selected_rows_shown`] lists the selected rows in the order they show. `examples/rust/src/data_table_menu.rs` opens a
//! menu from the event that deletes every selected row.
//!
//! WORDS: every word the table writes (the filter placeholder, the notices, the hint of a cut copy, and the names and values a screen
//! reader reads) is a row of the engine's words (`crate::engine_words`), English and German. The window says it in its language: German
//! for a German window, English for every other. An app that wants other words, or another language, defines a message of the same id
//! (`azul-table-filter`, `azul-table-no-rows`, ...) in its Fluent resources, and its message wins.
//!
//! ACCESSIBILITY: the table is a `Grid` (its value says where the cursor
//! is, and that it takes several rows), the header a `Row` of
//! `ColumnHeader`s carrying the sort state (`aria-sort`:
//! [`azul_core::a11y::AccessibilityState::SortedAscending`] /
//! `SortedDescending`), every row a `Row` with its index in the WHOLE table
//! that says whether it is selected (`aria-selected` true or false), every
//! cell a `GridCell` named by its column title, its text its value. A box is
//! a `CheckButton` named "Select row N" (the header's "Select all rows"),
//! ticked, unticked or mixed; a screen reader's default action on it is a
//! click.
//!
//! Key types: [`DataTable`], [`DataTableColumn`], [`DataTableView`],
//! [`DataTableEvent`], [`DataTableCell`], [`DataTableFilter`].

use alloc::{string::String, vec::Vec};

use azul_core::{
    callbacks::{CoreCallbackData, Update, VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClass::Class, IdOrClassVec},
    events::FocusEventFilter,
    geom::{LogicalPosition, LogicalRect},
    refany::RefAny,
    window::{KeyboardState, VirtualKeyCode},
};
use azul_css::{
    corety::{OptionU32, U32Vec, U64Vec},
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut, impl_vec_partialeq,
    AzString,
};

use crate::callbacks::CallbackInfo;
use crate::widgets::{
    cell_grid::{CellGridHorizontalAlign, CellGridSize, CellGridSizeVec},
    list_selection::ListSelection,
    themes::decl::{px_height, px_left, px_top, px_width, simple},
};

#[cfg(test)]
#[path = "data_table_tests.rs"]
mod data_table_tests;

#[cfg(test)]
#[path = "data_table_mouse_test.rs"]
mod data_table_mouse_test;

#[cfg(test)]
#[path = "data_table_check_test.rs"]
mod data_table_check_test;

#[cfg(test)]
#[path = "data_table_a11y_test.rs"]
mod data_table_a11y_test;

#[cfg(test)]
#[path = "data_table_copy_test.rs"]
mod data_table_copy_test;

#[cfg(test)]
#[path = "data_table_drag_test.rs"]
mod data_table_drag_test;

#[cfg(test)]
#[path = "data_table_menu_test.rs"]
mod data_table_menu_test;

#[cfg(test)]
#[path = "data_table_words_test.rs"]
mod data_table_words_test;

// ---- the types the app sees ----

/// What a column holds: how it sorts and how its filter reads.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DataTableSortKind {
    /// Text: sorted by the shown text (case folded); the filter finds the
    /// typed text in it, `=x` asks for the whole text.
    #[default]
    Text,
    /// A number: sorted by `DataTableCell::value`; the filter takes `5`
    /// (what shows as 5), `>5`, `>=5`, `<5`, `<=5` and `5..10`.
    Number,
    /// Date column: `DataTableCell::value` stores days since 1970-01-01 (fractional part for time of day); filters accept `YYYY`, `YYYY-MM`, `YYYY-MM-DD`, comparisons, and ranges.
    Date,
}

/// One column of the table.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct DataTableColumn {
    /// The header's title (also what a screen reader names its cells by).
    pub title: AzString,
    /// The width in px at a text scale of 1.0 (the user's resizing is kept in the view, in px as drawn).
    pub width: f32,
    /// The cells' alignment: `General` puts numbers and dates right, text
    /// left.
    pub align: CellGridHorizontalAlign,
    /// How the column sorts and filters.
    pub sort_kind: DataTableSortKind,
    /// A header click sorts by it (default on).
    pub sortable: bool,
    /// It has a filter in the filter row (default on).
    pub filterable: bool,
    /// Its cells can be edited (default off; the app validates every edit).
    pub editable: bool,
}

impl DataTableColumn {
    /// A sortable, filterable, read-only column `width` px wide.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `width` - Horizontal size in logical pixels (for example `320.0`).
    /// * `sort_kind` - Sort kind parameter (`DataTableSortKind`, passed as `DataTableSortKind`).
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTableColumn` instance ready for configuration or use.
    #[must_use]
    pub const fn create(title: AzString, width: f32, sort_kind: DataTableSortKind) -> Self {
        Self {
            title,
            width,
            align: CellGridHorizontalAlign::General,
            sort_kind,
            sortable: true,
            filterable: true,
            editable: false,
        }
    }

    /// The cells' alignment.
    pub const fn set_align(&mut self, align: CellGridHorizontalAlign) {
        self.align = align;
    }

    /// Builder method for `set_align`.
    #[must_use]
    pub const fn with_align(mut self, align: CellGridHorizontalAlign) -> Self {
        self.set_align(align);
        self
    }

    /// Whether a header click sorts by the column.
    pub const fn set_sortable(&mut self, sortable: bool) {
        self.sortable = sortable;
    }

    /// Builder method for `set_sortable`.
    #[must_use]
    pub const fn with_sortable(mut self, sortable: bool) -> Self {
        self.set_sortable(sortable);
        self
    }

    /// Whether the column has a filter.
    pub const fn set_filterable(&mut self, filterable: bool) {
        self.filterable = filterable;
    }

    /// Builder method for `set_filterable`.
    #[must_use]
    pub const fn with_filterable(mut self, filterable: bool) -> Self {
        self.set_filterable(filterable);
        self
    }

    /// Whether the column's cells can be edited.
    pub const fn set_editable(&mut self, editable: bool) {
        self.editable = editable;
    }

    /// Builder method for `set_editable`.
    #[must_use]
    pub const fn with_editable(mut self, editable: bool) -> Self {
        self.set_editable(editable);
        self
    }
}

impl_option!(
    DataTableColumn,
    OptionDataTableColumn,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    DataTableColumn,
    DataTableColumnVec,
    DataTableColumnVecDestructor,
    DataTableColumnVecDestructorType,
    DataTableColumnVecSlice,
    OptionDataTableColumn
);
impl_vec_clone!(DataTableColumn, DataTableColumnVec, DataTableColumnVecDestructor);
impl_vec_debug!(DataTableColumn, DataTableColumnVec);
impl_vec_mut!(DataTableColumn, DataTableColumnVec);
impl_vec_partialeq!(DataTableColumn, DataTableColumnVec);

/// Cell coordinates referencing the application's underlying row index (not visual display order) and column index.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DataTableCellRef {
    /// The app's row index, 0-based.
    pub row: u32,
    /// The column, 0-based.
    pub column: u32,
}

impl DataTableCellRef {
    /// Row `row` (the app's index), column `column`.
    ///
    /// # Arguments
    ///
    /// * `row` - Row value as `u32` (for example `0` for the first item).
    /// * `column` - Column value as `u32` (for example `0` for the first item).
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTableCellRef` instance ready for configuration or use.
    #[must_use]
    pub const fn create(row: u32, column: u32) -> Self {
        Self { row, column }
    }
}

impl_option!(
    DataTableCellRef,
    OptionDataTableCellRef,
    [Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Formatted cell content returned by the data callback, carrying display text (for example `"1,250.00"`, `"2024-03-05"`) and numeric sort/filter value for `Number`/`Date` columns (`NaN` = blank, sorted last).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct DataTableCell {
    /// The text shown.
    pub text: AzString,
    /// A Number / Date column's sort key; NaN for none.
    pub value: f64,
    /// A Material icon shown before the text (a file's type in a file
    /// list); empty for none.
    pub icon: AzString,
}

impl DataTableCell {
    /// A cell showing `text` that sorts by `value`.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `value` - Value value as `f64` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTableCell` instance ready for configuration or use.
    #[must_use]
    pub const fn create(text: AzString, value: f64) -> Self {
        Self {
            text,
            value,
            icon: AzString::from_const_str(""),
        }
    }

    /// A text cell (no number).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `DataTableCell` instance initialized via `create_text` (for example `DataTableCell::create_text(...)`).
    #[must_use]
    pub const fn create_text(text: AzString) -> Self {
        Self {
            text,
            value: f64::NAN,
            icon: AzString::from_const_str(""),
        }
    }

    /// An empty cell.
    ///
    /// # Returns
    ///
    /// A new `DataTableCell` instance initialized via `empty` (for example `DataTableCell::empty(...)`).
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            text: AzString::from_const_str(""),
            value: f64::NAN,
            icon: AzString::from_const_str(""),
        }
    }

    /// The icon before the text (a Material icon name; empty: none).
    pub fn set_icon(&mut self, icon: AzString) {
        self.icon = icon;
    }

    /// Builder method for `set_icon`.
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.set_icon(icon);
        self
    }
}

impl Default for DataTableCell {
    fn default() -> Self {
        Self::empty()
    }
}

/// A blank cell (the number is NaN: [`Self::empty`], [`Self::create_text`]) is equal to another
/// blank cell, and so to its own clone. The derived `==` compared the number as a float, and a NaN
/// is unequal to itself, so a blank cell was never equal to anything - not even to its clone, which
/// the C API's `partialEq` (and the conformance program that clones every type it can make) reads.
/// Every NaN is the same blank here, as it is for the sort order; every other number compares as
/// `==` does. The cell has no `Eq` or `Hash`.
impl PartialEq for DataTableCell {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.icon == other.icon
            && (self.value == other.value || (self.value.is_nan() && other.value.is_nan()))
    }
}

impl azul_core::host_invoker::HostOut for DataTableCell {
    fn unwritten() -> Self {
        Self::empty()
    }
}

/// Which way a sort key runs.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DataTableSortDirection {
    /// A to Z, small to big, old to new.
    #[default]
    Ascending,
    /// Z to A, big to small, new to old.
    Descending,
}

/// One sort key: a column and its direction.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DataTableSortKey {
    /// The column.
    pub column: u32,
    /// Which way.
    pub direction: DataTableSortDirection,
}

impl DataTableSortKey {
    /// Sort by `column`, `direction`.
    ///
    /// # Arguments
    ///
    /// * `column` - Column value as `u32` (for example `0` for the first item).
    /// * `direction` - Direction parameter (`DataTableSortDirection`, passed as `DataTableSortDirection`).
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTableSortKey` instance ready for configuration or use.
    #[must_use]
    pub const fn create(column: u32, direction: DataTableSortDirection) -> Self {
        Self { column, direction }
    }
}

impl_option!(
    DataTableSortKey,
    OptionDataTableSortKey,
    [Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash]
);
impl_vec!(
    DataTableSortKey,
    DataTableSortKeyVec,
    DataTableSortKeyVecDestructor,
    DataTableSortKeyVecDestructorType,
    DataTableSortKeyVecSlice,
    OptionDataTableSortKey
);
impl_vec_clone!(DataTableSortKey, DataTableSortKeyVec, DataTableSortKeyVecDestructor);
impl_vec_debug!(DataTableSortKey, DataTableSortKeyVec);
impl_vec_mut!(DataTableSortKey, DataTableSortKeyVec);
impl_vec_partialeq!(DataTableSortKey, DataTableSortKeyVec);

/// What a filter asks of its column.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DataTableFilterOp {
    /// The shown text contains the typed text (case folded).
    #[default]
    Contains,
    /// The shown text is the typed text (Text), or the value is what the
    /// typed number / date names (Number, Date: within `min` .. `max`).
    Equals,
    /// The value lies within `min` .. `max`.
    Range,
}

/// One column's filter: what was typed and what it means.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct DataTableFilter {
    /// The text typed into the filter row (shown there).
    pub text: AzString,
    /// Equals / Range: the lower bound (`-inf` = none).
    pub min: f64,
    /// Equals / Range: the upper bound (`+inf` = none).
    pub max: f64,
    /// The column.
    pub column: u32,
    /// What the filter asks.
    pub op: DataTableFilterOp,
    /// `min` itself passes.
    pub min_inclusive: bool,
    /// `max` itself passes.
    pub max_inclusive: bool,
}

impl_option!(
    DataTableFilter,
    OptionDataTableFilter,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    DataTableFilter,
    DataTableFilterVec,
    DataTableFilterVecDestructor,
    DataTableFilterVecDestructorType,
    DataTableFilterVecSlice,
    OptionDataTableFilter
);
impl_vec_clone!(DataTableFilter, DataTableFilterVec, DataTableFilterVecDestructor);
impl_vec_debug!(DataTableFilter, DataTableFilterVec);
impl_vec_mut!(DataTableFilter, DataTableFilterVec);
impl_vec_partialeq!(DataTableFilter, DataTableFilterVec);

/// What a pointer drag over the table is doing.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DataTableDragKind {
    /// No drag.
    #[default]
    None,
    /// Selecting the rows from the one the drag started on to the one under the pointer. The pointer held past the body's top or
    /// bottom edge scrolls the rows on a timer until the release or Escape, faster the farther it is.
    Select,
    /// Dragging the right edge of column `column`'s header.
    ResizeColumn,
    /// Dragging the vertical scroll bar's thumb.
    ScrollRows,
    /// Dragging the horizontal scroll bar's thumb.
    ScrollColumns,
    /// A press on a selected row of a table whose rows drag out: the
    /// release (without a drag out) makes that row the selection.
    Pending,
}

/// A pointer drag in progress (kept in the view between rebuilds).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct DataTableDrag {
    /// The pointer's position along the drag axis when it was pressed, in
    /// window px.
    pub start_px: f32,
    /// Resize: the column's width when it was pressed; a thumb drag: `top`
    /// / `left_column` when it was pressed.
    pub start_size: f32,
    /// Resize: the width the drag has reached (drawn until the release).
    pub size: f32,
    /// Resize: the column. Select: the app's ROW the range grows from (not a position among the rows shown: the order may change
    /// while the pointer is down). Pending: the app's row that was pressed.
    pub column: u32,
    /// What the drag does.
    pub kind: DataTableDragKind,
}

/// What is being edited.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DataTableEditTarget {
    /// No active cell editor; keyboard navigation moves the focus cursor.
    #[default]
    None,
    /// The cell `edit_row` x `edit_column`.
    Cell,
    /// The filter of `edit_column`.
    Filter,
}

/// Application-managed view state of a `DataTable`; store the updated `DataTableView` carried by each `DataTableEvent` and rebuild.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct DataTableView {
    /// The sort keys, the first the primary one; empty = the app's order.
    pub sort: DataTableSortKeyVec,
    /// The filters, at most one per column.
    pub filters: DataTableFilterVec,
    /// The rows shown, top to bottom, as the app's row indices - what the
    /// sort and the filters made (only read when `ordered`).
    pub order: U32Vec,
    /// The selected rows (the app's row indices; the selection's `focus` is
    /// the cursor's row).
    pub selection: ListSelection,
    /// The columns the user resized (px), over the columns' own widths.
    pub widths: CellGridSizeVec,
    /// The edit's text (a cell's or a filter's).
    pub edit_text: AzString,
    /// Index of the first visible row in display/filtered order (not the underlying application row index).
    pub top: u32,
    /// The first scrolled column right of the frozen ones.
    pub left_column: u32,
    /// The cursor's column.
    pub active_column: u32,
    /// The caret in `edit_text`, in characters.
    pub edit_cursor: u32,
    /// The edited cell's app row (`edit` = Cell).
    pub edit_row: u32,
    /// The edited column (a cell's or a filter's).
    pub edit_column: u32,
    /// Bumped by every change of the sort or the filters.
    pub query_serial: u32,
    /// The `query_serial` the `order` belongs to: while the two differ the
    /// table is sorting (and shows the previous order).
    pub order_serial: u32,
    /// How many rows the last copy put on the clipboard when it was cut at the table's copy limit
    /// ([`DataTable::set_copy_rows`]); 0 when it was not. The table shows "50,000 of 500,000 rows copied" until the next action.
    pub copied_rows: u32,
    /// How many rows were selected when the last copy was cut (see `copied_rows`).
    pub copied_of: u32,
    /// A pointer drag in progress.
    pub drag: DataTableDrag,
    /// A Select drag that started with Ctrl / Cmd held: the rows that were selected before the press, which the dragged range is
    /// added to. Empty for any other drag.
    pub drag_base: U64Vec,
    /// What is being edited.
    pub edit: DataTableEditTarget,
    /// `order` holds the rows shown; `false` = every row in the app's order.
    pub ordered: bool,
}

impl DataTableView {
    /// Creates a default `DataTableView` with no sort, no filters, empty selection, no active edit, and top-left scroll offset.
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTableView` instance ready for configuration or use.
    #[must_use]
    pub const fn create() -> Self {
        Self {
            sort: DataTableSortKeyVec::from_const_slice(&[]),
            filters: DataTableFilterVec::from_const_slice(&[]),
            order: U32Vec::from_const_slice(&[]),
            selection: ListSelection::create(),
            widths: CellGridSizeVec::from_const_slice(&[]),
            edit_text: AzString::from_const_str(""),
            top: 0,
            left_column: 0,
            active_column: 0,
            edit_cursor: 0,
            edit_row: 0,
            edit_column: 0,
            query_serial: 0,
            order_serial: 0,
            copied_rows: 0,
            copied_of: 0,
            drag: DataTableDrag {
                start_px: 0.0,
                start_size: 0.0,
                size: 0.0,
                column: 0,
                kind: DataTableDragKind::None,
            },
            drag_base: U64Vec::from_const_slice(&[]),
            edit: DataTableEditTarget::None,
            ordered: false,
        }
    }

    /// Whether the rows are being sorted / filtered (the order shown is
    /// still the previous one).
    #[must_use]
    pub const fn is_sorting(&self) -> bool {
        self.query_serial != self.order_serial
    }

    /// Whether a sort key or a filter is set.
    #[must_use]
    pub const fn has_query(&self) -> bool {
        !self.sort.is_empty() || !self.filters.is_empty()
    }

    /// Ends the pointer drag in the view: no drag, and no rows kept for a Ctrl / Cmd drag.
    pub(crate) fn end_drag(&mut self) {
        self.drag = DataTableDrag::default();
        self.drag_base = U64Vec::from_const_slice(&[]);
    }

    /// Forgets the note of a cut copy: the next action of the table does.
    pub(crate) const fn forget_cut_copy(&mut self) {
        self.copied_rows = 0;
        self.copied_of = 0;
    }

    /// Whether a cell or a filter is being edited.
    #[must_use]
    pub const fn is_editing(&self) -> bool {
        !matches!(self.edit, DataTableEditTarget::None)
    }

    /// How many rows are shown, of the app's `row_count`.
    #[must_use]
    pub fn shown_count(&self, row_count: u32) -> u32 {
        if self.ordered {
            u32::try_from(self.order.len()).unwrap_or(u32::MAX)
        } else {
            row_count
        }
    }

    /// The app's row shown at `position` (0 = the first row shown).
    #[must_use]
    pub fn row_at(&self, position: u32, row_count: u32) -> OptionU32 {
        if self.ordered {
            self.order
                .get(position as usize)
                .copied()
                .filter(|r| *r < row_count)
                .into()
        } else if position < row_count {
            OptionU32::Some(position)
        } else {
            OptionU32::None
        }
    }

    /// Where the app's row `row` is shown (`None`: filtered out).
    #[must_use]
    pub fn position_of(&self, row: u32, row_count: u32) -> OptionU32 {
        if self.ordered {
            self.order
                .as_slice()
                .iter()
                .position(|r| *r == row)
                .and_then(|p| u32::try_from(p).ok())
                .into()
        } else if row < row_count {
            OptionU32::Some(row)
        } else {
            OptionU32::None
        }
    }

    /// The selected rows in the order they are shown (the app's row indices), top to bottom: what a menu or a drag acts on. A row the
    /// filters hide is not in it, and neither is a row at or past `row_count`. The selection itself keeps its keys ascending.
    #[must_use]
    pub fn selected_rows_shown(&self, row_count: u32) -> U32Vec {
        let selection = &self.selection;
        let rows: Vec<u32> = if self.ordered {
            self.order
                .as_slice()
                .iter()
                .copied()
                .filter(|r| *r < row_count && selection.contains(u64::from(*r)))
                .collect()
        } else {
            selection
                .keys
                .as_slice()
                .iter()
                .filter_map(|k| u32::try_from(*k).ok())
                .filter(|r| *r < row_count)
                .collect()
        };
        U32Vec::from_vec(rows)
    }

    /// The cursor's row (the app's index): the selection's focus.
    #[must_use]
    pub fn cursor_row(&self) -> OptionU32 {
        self.selection
            .focus
            .into_option()
            .and_then(|k| u32::try_from(k).ok())
            .into()
    }

    /// Cycles sort order on `column` (ascending -> descending -> unsorted); when `add` is `true`, appends or updates `column` in a multi-column sort.
    pub fn click_sort(&mut self, column: u32, add: bool) {
        use DataTableSortDirection::{Ascending, Descending};
        let mut keys = self.sort.as_slice().to_vec();
        let at = keys.iter().position(|k| k.column == column);
        if add {
            match at {
                Some(i) => match keys[i].direction {
                    Ascending => keys[i].direction = Descending,
                    Descending => {
                        keys.remove(i);
                    }
                },
                None => keys.push(DataTableSortKey::create(column, Ascending)),
            }
        } else {
            keys = match (at, keys.len()) {
                (Some(0), 1) => match keys[0].direction {
                    Ascending => alloc::vec![DataTableSortKey::create(column, Descending)],
                    Descending => Vec::new(),
                },
                (Some(0), _) => {
                    let flipped = match keys[0].direction {
                        Ascending => Descending,
                        Descending => Ascending,
                    };
                    alloc::vec![DataTableSortKey::create(column, flipped)]
                }
                _ => alloc::vec![DataTableSortKey::create(column, Ascending)],
            };
        }
        self.set_sort(DataTableSortKeyVec::from_vec(keys));
    }

    /// Sorts by `keys` (the first the primary one; empty = the app's
    /// order). The order follows (see the module).
    pub fn set_sort(&mut self, keys: DataTableSortKeyVec) {
        if keys != self.sort {
            self.sort = keys;
            self.bump_query();
        }
    }

    /// No sort: the app's order (the filters stay).
    pub fn clear_sort(&mut self) {
        self.set_sort(DataTableSortKeyVec::from_const_slice(&[]));
    }

    /// The number filters as a user whose decimal mark is `mark` typed them: a filter edit does not
    /// know the window's language, its delivery does.
    pub(crate) fn read_number_filters_with(&mut self, columns: &[DataTableColumn], mark: char) {
        let filters: Vec<DataTableFilter> = self
            .filters
            .as_slice()
            .iter()
            .map(|f| {
                let kind = columns.get(f.column as usize).map(|c| c.sort_kind);
                if kind == Some(DataTableSortKind::Number) {
                    DataTableFilter::parse_with_mark(
                        f.column,
                        DataTableSortKind::Number,
                        f.text.clone(),
                        mark,
                    )
                } else {
                    f.clone()
                }
            })
            .collect();
        self.filters = DataTableFilterVec::from_vec(filters);
    }

    /// The filter of `column` (a column of kind `kind`) is `text`; an empty
    /// text removes it. The order follows (see the module).
    pub fn set_filter(&mut self, column: u32, kind: DataTableSortKind, text: AzString) {
        let mut filters: Vec<DataTableFilter> = self
            .filters
            .as_slice()
            .iter()
            .filter(|f| f.column != column)
            .cloned()
            .collect();
        if !text.as_str().trim().is_empty() {
            filters.push(DataTableFilter::parse(column, kind, text));
            filters.sort_by_key(|f| f.column);
        }
        let filters = DataTableFilterVec::from_vec(filters);
        if filters != self.filters {
            self.filters = filters;
            self.bump_query();
        }
    }

    /// No filters (the sort stays).
    pub fn clear_filters(&mut self) {
        if !self.filters.is_empty() {
            self.filters = DataTableFilterVec::from_const_slice(&[]);
            self.bump_query();
        }
    }

    /// The text of `column`'s filter ("" = none).
    #[must_use]
    pub fn filter_text(&self, column: u32) -> AzString {
        self.filters
            .as_slice()
            .iter()
            .find(|f| f.column == column)
            .map_or_else(|| AzString::from_const_str(""), |f| f.text.clone())
    }

    /// `column`'s place among the sort keys and its direction.
    #[must_use]
    pub(crate) fn sort_of(&self, column: u32) -> Option<(usize, DataTableSortDirection)> {
        self.sort
            .as_slice()
            .iter()
            .position(|k| k.column == column)
            .map(|i| (i, self.sort.as_slice()[i].direction))
    }

    /// Marks cached sort/filter row indices stale after underlying rows change so they are recomputed on the next build or `DataTable::start_query`.
    pub fn invalidate_order(&mut self) {
        self.query_serial = self.query_serial.wrapping_add(1);
        if !self.has_query() {
            self.order = U32Vec::from_const_slice(&[]);
            self.ordered = false;
            self.order_serial = self.query_serial;
        }
    }

    /// A new query: the order no longer fits it (unless there is no query
    /// left, which needs no work), and the rows show from the top.
    fn bump_query(&mut self) {
        self.top = 0;
        self.invalidate_order();
    }

    /// The view with `order` (the rows `serial`'s query shows) in place;
    /// the selection keeps only the rows still shown.
    #[must_use]
    pub(crate) fn with_order(mut self, serial: u32, order: Vec<u32>) -> Self {
        if serial != self.query_serial {
            return self; // a newer query is on its way
        }
        let shown = u32::try_from(order.len()).unwrap_or(u32::MAX);
        if !self.selection.keys.is_empty() || self.selection.focus.is_some() {
            let keys: Vec<u64> = order.iter().map(|r| u64::from(*r)).collect();
            self.selection.retain_in(U64Vec::from_vec(keys));
        }
        if !self.drag_base.is_empty() {
            let mut listed = order.clone();
            listed.sort_unstable();
            let kept: Vec<u64> = self
                .drag_base
                .as_slice()
                .iter()
                .copied()
                .filter(|k| u32::try_from(*k).is_ok_and(|r| listed.binary_search(&r).is_ok()))
                .collect();
            self.drag_base = U64Vec::from_vec(kept);
        }
        self.order = U32Vec::from_vec(order);
        self.ordered = true;
        self.order_serial = serial;
        self.top = self.top.min(shown.saturating_sub(1));
        self
    }
}

impl Default for DataTableView {
    fn default() -> Self {
        Self::create()
    }
}

// ---- filters: what a typed filter means ----

impl DataTableFilter {
    /// Parses filter `text` for `column` according to `DataTableSortKind`, falling back to substring matching for invalid numeric or date syntax.
    ///
    /// # Arguments
    ///
    /// * `column` - Column value as `u32` (for example `0` for the first item).
    /// * `kind` - Kind parameter (`DataTableSortKind`, passed as `DataTableSortKind`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    ///
    /// # Returns
    ///
    /// A new `DataTableFilter` instance initialized via `parse` (for example `DataTableFilter::parse(...)`).
    #[must_use]
    pub fn parse(column: u32, kind: DataTableSortKind, text: AzString) -> Self {
        Self::parse_with_mark(column, kind, text, '.')
    }

    /// [`Self::parse`] for a user whose decimal mark is `mark` (`.` or `,`).
    pub(crate) fn parse_with_mark(
        column: u32,
        kind: DataTableSortKind,
        text: AzString,
        mark: char,
    ) -> Self {
        let typed = String::from(text.as_str().trim());
        let mut filter = Self {
            text,
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
            column,
            op: DataTableFilterOp::Contains,
            min_inclusive: true,
            max_inclusive: true,
        };
        let bounds = match kind {
            DataTableSortKind::Text => {
                if typed.starts_with('=') {
                    filter.op = DataTableFilterOp::Equals;
                }
                None
            }
            DataTableSortKind::Number => number_bounds(&typed, mark),
            DataTableSortKind::Date => date_bounds(&typed),
        };
        if let Some(b) = bounds {
            filter.op = b.op;
            filter.min = b.min;
            filter.max = b.max;
            filter.min_inclusive = b.min_inclusive;
            filter.max_inclusive = b.max_inclusive;
        }
        filter
    }

    /// Returns `true` if no filter query text has been entered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.as_str().trim().is_empty()
    }

    /// Whether `value` lies within the bounds.
    #[must_use]
    pub fn admits(&self, value: f64) -> bool {
        if value.is_nan() {
            return false;
        }
        let above = if self.min_inclusive {
            value >= self.min
        } else {
            value > self.min
        };
        let below = if self.max_inclusive {
            value <= self.max
        } else {
            value < self.max
        };
        above && below
    }

    /// Whether the filter reads the shown text (Contains, or a Text
    /// column's Equals) rather than the value.
    pub(crate) fn reads_text(&self, kind: DataTableSortKind) -> bool {
        self.op == DataTableFilterOp::Contains
            || (kind == DataTableSortKind::Text && self.op == DataTableFilterOp::Equals)
    }

    /// The folded text a text filter looks for (the `=` of Equals off).
    pub(crate) fn needle(&self) -> String {
        let t = self.text.as_str().trim();
        let t = if self.op == DataTableFilterOp::Equals {
            t.strip_prefix('=').unwrap_or(t).trim()
        } else {
            t
        };
        fold(t)
    }
}

/// The bounds a typed number or date filter names.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    min: f64,
    max: f64,
    min_inclusive: bool,
    max_inclusive: bool,
    op: DataTableFilterOp,
}

impl Bounds {
    const fn open(op: DataTableFilterOp) -> Self {
        Self {
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
            min_inclusive: true,
            max_inclusive: true,
            op,
        }
    }
}

/// Case folded, for comparing texts.
pub(crate) fn fold(text: &str) -> String {
    text.to_lowercase()
}

/// A typed number (`1,234.5`, `-3`, `12 %`) of a user whose decimal mark is `mark`, `.` or `,`; the
/// other of the two groups thousands. Returns the number and how many decimals were typed.
///
/// A mark that cannot group where it stands (`2.50` typed by a German) is the decimal mark after
/// all: the reading as two hundred and fifty has no reader.
fn typed_number(text: &str, mark: char) -> Option<(f64, i32)> {
    let typed: String = text
        .trim()
        .trim_end_matches('%')
        .chars()
        // Swiss and French thousands
        .filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '\u{2019}'))
        .collect();
    let group = if mark == ',' { '.' } else { ',' };
    let groups = !typed.contains(group) || {
        let whole = typed.split_once(mark).map_or(typed.as_str(), |(whole, _)| whole);
        whole.split(group).skip(1).all(|part| part.len() == 3)
            && whole.matches(group).count() == typed.matches(group).count()
    };
    let (mark, group) = if groups || typed.contains(mark) || typed.matches(group).count() > 1 {
        (mark, group)
    } else {
        (group, mark)
    };
    let cleaned = typed.replace(group, "").replace(mark, ".");
    if cleaned.is_empty() {
        return None;
    }
    let value: f64 = cleaned.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let decimals = cleaned
        .split_once('.')
        .map_or(0, |(_, f)| i32::try_from(f.len()).unwrap_or(0));
    Some((value, decimals))
}

/// A Number column's filter: `a..b` (either end may be left out), `>a`,
/// `>=a`, `<a`, `<=a`, `=a` or `a` (what shows as `a`: within half a unit
/// of its last typed decimal).
fn number_bounds(typed: &str, mark: char) -> Option<Bounds> {
    let t = typed.trim();
    if let Some((lo, hi)) = t.split_once("..") {
        let mut b = Bounds::open(DataTableFilterOp::Range);
        if !lo.trim().is_empty() {
            b.min = typed_number(lo, mark)?.0;
        }
        if !hi.trim().is_empty() {
            b.max = typed_number(hi, mark)?.0;
        }
        return Some(b);
    }
    let mut b = Bounds::open(DataTableFilterOp::Range);
    if let Some(rest) = t.strip_prefix(">=") {
        b.min = typed_number(rest, mark)?.0;
    } else if let Some(rest) = t.strip_prefix("<=") {
        b.max = typed_number(rest, mark)?.0;
    } else if let Some(rest) = t.strip_prefix('>') {
        b.min = typed_number(rest, mark)?.0;
        b.min_inclusive = false;
    } else if let Some(rest) = t.strip_prefix('<') {
        b.max = typed_number(rest, mark)?.0;
        b.max_inclusive = false;
    } else {
        let rest = t.strip_prefix('=').unwrap_or(t);
        let (value, decimals) = typed_number(rest, mark)?;
        let half = 0.5 * 10f64.powi(-decimals);
        b = Bounds {
            min: value - half,
            max: value + half,
            min_inclusive: true,
            max_inclusive: false,
            op: DataTableFilterOp::Equals,
        };
    }
    Some(b)
}

/// The day number (days since 1970-01-01) of a civil date (Howard
/// Hinnant's `days_from_civil`).
pub(crate) fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The days `[start, end)` a typed date names: `YYYY`, `YYYY-MM` or
/// `YYYY-MM-DD` (a real date).
#[allow(clippy::cast_precision_loss)] // day numbers are far below 2^52
fn date_span(text: &str) -> Option<(f64, f64)> {
    let parts: Vec<&str> = text.trim().split('-').map(str::trim).collect();
    let year: u32 = parts.first()?.parse().ok()?;
    if !(1000..=9999).contains(&year) || parts.len() > 3 {
        return None;
    }
    let y = i64::from(year);
    let (start, end) = match parts.len() {
        1 => (days_from_civil(y, 1, 1), days_from_civil(y + 1, 1, 1)),
        2 => {
            let month: u32 = parts[1].parse().ok()?;
            if !(1..=12).contains(&month) {
                return None;
            }
            let next = if month == 12 {
                days_from_civil(y + 1, 1, 1)
            } else {
                days_from_civil(y, month + 1, 1)
            };
            (days_from_civil(y, month, 1), next)
        }
        _ => {
            let month: u32 = parts[1].parse().ok()?;
            let day: u32 = parts[2].parse().ok()?;
            if !(1..=12).contains(&month)
                || day == 0
                || day > crate::widgets::date_picker::days_in_month(year, month)
            {
                return None;
            }
            let d = days_from_civil(y, month, day);
            (d, d + 1)
        }
    };
    Some((start as f64, end as f64))
}

/// A Date column's filter: a period (`2024`, `2024-03`, `2024-03-05`) is
/// every day in it; `a..b` from the start of `a` to the end of `b`; `>a`
/// after the period, `>=a` from its start, `<a` before it, `<=a` to its end.
fn date_bounds(typed: &str) -> Option<Bounds> {
    let t = typed.trim();
    let mut b = Bounds::open(DataTableFilterOp::Range);
    if let Some((lo, hi)) = t.split_once("..") {
        if !lo.trim().is_empty() {
            b.min = date_span(lo)?.0;
        }
        if !hi.trim().is_empty() {
            b.max = date_span(hi)?.1;
            b.max_inclusive = false;
        }
        return Some(b);
    }
    if let Some(rest) = t.strip_prefix(">=") {
        b.min = date_span(rest)?.0;
    } else if let Some(rest) = t.strip_prefix("<=") {
        b.max = date_span(rest)?.1;
        b.max_inclusive = false;
    } else if let Some(rest) = t.strip_prefix('>') {
        b.min = date_span(rest)?.1;
    } else if let Some(rest) = t.strip_prefix('<') {
        b.max = date_span(rest)?.0;
        b.max_inclusive = false;
    } else {
        let (start, end) = date_span(t.strip_prefix('=').unwrap_or(t))?;
        b = Bounds {
            min: start,
            max: end,
            min_inclusive: true,
            max_inclusive: false,
            op: DataTableFilterOp::Equals,
        };
    }
    Some(b)
}

// ---- the order: which rows show, in which order ----

/// A table of at most this many rows is sorted and filtered at once, in the
/// handler; a bigger one off the UI thread (see the module).
pub const DATA_TABLE_SYNC_ROWS: u32 = 20_000;

/// One column a query reads, and what of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanColumn {
    /// The table's column.
    pub column: u32,
    /// Its folded texts are needed (a text sort or a text filter).
    pub texts: bool,
    /// Its values are needed (a number / date sort or range).
    pub values: bool,
}

/// One sort key of a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlanSort {
    /// The plan column (an index into [`QueryPlan::columns`]).
    pub slot: usize,
    pub descending: bool,
    /// By the folded text (a Text column), else by the value.
    pub by_text: bool,
}

/// One filter of a plan.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanFilter {
    /// The plan column.
    pub slot: usize,
    /// The filter, as typed and parsed.
    pub filter: DataTableFilter,
    /// It reads the folded text (else the value).
    pub by_text: bool,
    /// The folded text a text filter looks for.
    pub needle: String,
}

/// What a query needs: the columns it reads, its keys, its filters.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct QueryPlan {
    pub columns: Vec<PlanColumn>,
    pub sort: Vec<PlanSort>,
    pub filters: Vec<PlanFilter>,
}

impl QueryPlan {
    /// Whether the query keeps every row in the app's order.
    pub(crate) const fn is_empty(&self) -> bool {
        self.sort.is_empty() && self.filters.is_empty()
    }
}

/// The keys of one plan column, row by row (only what the plan needs).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ColumnKeys {
    pub texts: Vec<String>,
    pub values: Vec<f64>,
}

/// The plan of `view`'s query over `columns`: keys and filters on columns
/// that do not exist (or do not sort / filter) are left out.
pub(crate) fn plan_of(view: &DataTableView, columns: &[DataTableColumn]) -> QueryPlan {
    /// The slot of `column`, added (or widened) to read what is asked.
    fn slot_for(plan: &mut QueryPlan, column: u32, texts: bool, values: bool) -> usize {
        if let Some(i) = plan.columns.iter().position(|c| c.column == column) {
            plan.columns[i].texts |= texts;
            plan.columns[i].values |= values;
            return i;
        }
        plan.columns.push(PlanColumn {
            column,
            texts,
            values,
        });
        plan.columns.len() - 1
    }

    let mut plan = QueryPlan::default();
    for key in view.sort.as_slice() {
        let Some(c) = columns.get(key.column as usize) else {
            continue;
        };
        if !c.sortable {
            continue;
        }
        let by_text = c.sort_kind == DataTableSortKind::Text;
        let slot = slot_for(&mut plan, key.column, by_text, !by_text);
        plan.sort.push(PlanSort {
            slot,
            descending: key.direction == DataTableSortDirection::Descending,
            by_text,
        });
    }
    for filter in view.filters.as_slice() {
        let Some(c) = columns.get(filter.column as usize) else {
            continue;
        };
        if !c.filterable || filter.is_empty() {
            continue;
        }
        let by_text = filter.reads_text(c.sort_kind);
        let slot = slot_for(&mut plan, filter.column, by_text, !by_text);
        plan.filters.push(PlanFilter {
            slot,
            filter: filter.clone(),
            by_text,
            needle: filter.needle(),
        });
    }
    plan
}

/// Reads the keys of rows `from..to` through the data callback, appending
/// them to `keys` (one entry per plan column).
pub(crate) fn read_keys(
    source: &OptionDataTableDataSource,
    plan: &QueryPlan,
    keys: &mut Vec<ColumnKeys>,
    from: u32,
    to: u32,
) {
    if keys.len() < plan.columns.len() {
        keys.resize_with(plan.columns.len(), ColumnKeys::default);
    }
    for row in from..to {
        for (slot, pc) in plan.columns.iter().enumerate() {
            let cell = cell_content(source, DataTableCellRef::create(row, pc.column));
            let k = &mut keys[slot];
            if pc.texts {
                k.texts.push(fold(cell.text.as_str()));
            }
            if pc.values {
                k.values.push(cell.value);
            }
        }
    }
}

impl PlanFilter {
    /// Whether row `row` passes (its keys in `keys`).
    fn passes(&self, keys: &[ColumnKeys], row: usize) -> bool {
        let Some(k) = keys.get(self.slot) else {
            return true;
        };
        if self.by_text {
            let text = k.texts.get(row).map_or("", String::as_str);
            match self.filter.op {
                DataTableFilterOp::Equals => text == self.needle,
                DataTableFilterOp::Contains | DataTableFilterOp::Range => text.contains(self.needle.as_str()),
            }
        } else {
            self.filter.admits(k.values.get(row).copied().unwrap_or(f64::NAN))
        }
    }
}

/// Two values, blanks (NaN) last whichever way the key runs.
fn compare_values(a: f64, b: f64, descending: bool) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let o = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if descending {
                o.reverse()
            } else {
                o
            }
        }
    }
}

/// Two folded texts, blanks ("") last whichever way the key runs.
fn compare_texts(a: &str, b: &str, descending: bool) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let o = a.cmp(b);
            if descending {
                o.reverse()
            } else {
                o
            }
        }
    }
}

/// Rows `a` and `b` by the plan's sort keys, in turn.
fn compare_rows(plan: &QueryPlan, keys: &[ColumnKeys], a: usize, b: usize) -> core::cmp::Ordering {
    for s in &plan.sort {
        let Some(k) = keys.get(s.slot) else {
            continue;
        };
        let o = if s.by_text {
            compare_texts(
                k.texts.get(a).map_or("", String::as_str),
                k.texts.get(b).map_or("", String::as_str),
                s.descending,
            )
        } else {
            compare_values(
                k.values.get(a).copied().unwrap_or(f64::NAN),
                k.values.get(b).copied().unwrap_or(f64::NAN),
                s.descending,
            )
        };
        if o != core::cmp::Ordering::Equal {
            return o;
        }
    }
    core::cmp::Ordering::Equal
}

/// The rows `0..row_count` that pass every filter, in the order of the
/// sort keys (stable: rows with equal keys keep the app's order; blanks
/// last in either direction).
pub(crate) fn compute_order(row_count: u32, plan: &QueryPlan, keys: &[ColumnKeys]) -> Vec<u32> {
    order_rows(row_count, plan, keys, || {}, || {})
}

/// [`compute_order`], calling `on_filter_check` before each filter check of a row and `on_compare` before each comparison of the
/// sort. The tests count the work with them: a pass over the rows and `n log n` comparisons are what the order may cost.
fn order_rows(
    row_count: u32,
    plan: &QueryPlan,
    keys: &[ColumnKeys],
    mut on_filter_check: impl FnMut(),
    mut on_compare: impl FnMut(),
) -> Vec<u32> {
    let mut rows: Vec<u32> = (0..row_count)
        .filter(|r| {
            plan.filters.iter().all(|f| {
                on_filter_check();
                f.passes(keys, *r as usize)
            })
        })
        .collect();
    if !plan.sort.is_empty() {
        // `sort_by` is stable: equal keys keep the app's order.
        rows.sort_by(|a, b| {
            on_compare();
            compare_rows(plan, keys, *a as usize, *b as usize)
        });
    }
    rows
}

// ---- events ----

/// What happened in the table. Every event carries the next
/// `DataTableView`; the kinds below say what ELSE the app does.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DataTableEventKind {
    /// The selection or the cell cursor changed: store the view.
    Select,
    /// The table scrolled (`top` / `left_column` moved): store the view.
    Scroll,
    /// Sort column changed (`index` = clicked column); store the updated view while row reordering completes immediately (small tables) or via `OrderReady`.
    Sort,
    /// A filter changed (`index` = its column): as `Sort`.
    Filter,
    /// The rows' new order is in the view (`view.order`): store it.
    OrderReady,
    /// An edit started (`cell`; `view.edit_text` holds the cell's text, or
    /// the typed character that replaces it).
    EditStart,
    /// The edit's text or caret changed.
    EditText,
    /// The edit of `cell` was kept: `text` is the new text. The app's
    /// `on_edit` accepted it already (when there is one).
    EditCommit,
    /// The edit was cancelled (Escape).
    EditCancel,
    /// The app's `on_edit` refused `text` for `cell`: the edit stays open;
    /// `text` is the app's reason.
    EditRefused,
    /// Column `index` was resized to `size` px (the view keeps the width).
    ResizeColumn,
    /// Enter or a double-click on a cell that is not editable: open the
    /// record (`cell`).
    Activate,
    /// Ctrl+C: the selected rows are on the clipboard already (`text` is
    /// the tab-separated text). `index` says how many rows were copied and `total` how many were selected: a copy is cut at the
    /// table's copy limit, and the view then carries the note the table shows.
    Copy,
    /// A drag started, moved or ended without anything else to do: store
    /// the view (its `drag`).
    Drag,
    /// Context menu requested at `(x, y)` px in the table, which is `(window_x, window_y)` px in the window (what
    /// `CallbackInfo::open_menu_at` takes), via right-click on `cell` or Menu/Shift+F10 on the cursor (`cell.row == u32::MAX` clears
    /// the selection on empty space). The menu acts on the whole selection: `view.selected_rows_shown(row_count)` lists its rows in the
    /// order they show. A right click on a selected row keeps the whole selection, whatever keys are held. On a row that is not
    /// selected it selects as a left click does with the same keys: the row alone, with Ctrl / Cmd added to the selection, with Shift
    /// the rows from the anchor. `shift` and `ctrl` say which keys were held.
    ContextMenu,
    /// Row drag initiated with `cell.row` under the pointer; `DATA_TABLE_DRAG_MIME` and CSV row indices (for example `"3,4,7"`) are populated automatically, and callers may attach extra payloads via `CallbackInfo::set_drag_data`.
    DragStart,
}

/// One action in the table.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct DataTableEvent {
    /// The view after the action: store it.
    pub view: DataTableView,
    /// `EditCommit`: the kept text; `EditRefused`: the reason; `Copy`: the
    /// copied text.
    pub text: AzString,
    /// `EditStart` / `EditCommit` / `EditRefused` / `Activate`: the cell
    /// (the app's row).
    pub cell: DataTableCellRef,
    /// `ResizeColumn`: the new width in px.
    pub size: f32,
    /// `Sort` / `Filter` / `ResizeColumn`: the column; `Copy`: how many rows were copied.
    pub index: u32,
    /// `Copy`: how many rows were selected. It is more than `index` when the copy was cut at the table's copy limit
    /// ([`DataTable::set_copy_rows`]).
    pub total: u32,
    /// What happened.
    pub kind: DataTableEventKind,
    /// Shift was held.
    pub shift: bool,
    /// The primary modifier was held: Cmd on macOS, Ctrl elsewhere.
    pub ctrl: bool,
    /// `ContextMenu`: where, px in the table.
    pub x: f32,
    /// See `x`.
    pub y: f32,
    /// `ContextMenu`: where, px in the window: the pointer of a right click, the foot of the cursor's cell for the Menu key.
    pub window_x: f32,
    /// See `window_x`.
    pub window_y: f32,
}

impl DataTableEvent {
    /// Creates a `DataTableEvent` of `kind` carrying `view` with all other fields defaulted.
    ///
    /// # Arguments
    ///
    /// * `kind` - Event discriminant specifying what occurred.
    /// * `view` - Updated `DataTableView` produced by the table interaction.
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTableEvent` instance ready for configuration or use.
    #[must_use]
    pub const fn create(kind: DataTableEventKind, view: DataTableView) -> Self {
        Self {
            view,
            text: AzString::from_const_str(""),
            cell: DataTableCellRef { row: 0, column: 0 },
            size: 0.0,
            index: 0,
            total: 0,
            kind,
            shift: false,
            ctrl: false,
            x: 0.0,
            y: 0.0,
            window_x: 0.0,
            window_y: 0.0,
        }
    }
}

/// The MIME type of the rows a table's drag out carries: the app's row
/// indices, "3,4,7".
pub const DATA_TABLE_DRAG_MIME: &str = "application/x-azul-data-table";

/// What a right click at `local` px in the table (`window` px in the window) on `hit` asks for, with `shift` and `ctrl` held: a row
/// that is selected keeps the whole selection; any other row is selected as a left click with the same keys selects it (alone, added
/// with Ctrl / Cmd, the rows from the anchor with Shift); the empty space under the rows clears the selection. Then a context menu.
pub(crate) fn context_menu_at(
    t: &DataTable,
    hit: Hit,
    local: (f32, f32),
    window: (f32, f32),
    shift: bool,
    ctrl: bool,
) -> Option<DataTableEvent> {
    let view = &t.view;
    let mut next = view.clone();
    next.end_drag();
    // A box is its row; the cursor's column stays where it is.
    let on_row = match hit {
        Hit::Cell(position, column) => Some((position, column)),
        Hit::Check(position) => Some((position, view.active_column)),
        _ => None,
    };
    let cell = if let Some((position, column)) = on_row {
        let row = view.row_at(position, t.row_count).into_option()?;
        if !view.selection.contains(u64::from(row)) {
            next = click_select(t, &next, position, shift, ctrl);
        }
        next.active_column = column;
        DataTableCellRef::create(row, column)
    } else if hit == Hit::Nothing {
        // Empty space under the rows: a menu for the table itself.
        next.selection.clear();
        DataTableCellRef { row: u32::MAX, column: 0 }
    } else {
        return None;
    };
    let mut e = DataTableEvent::create(DataTableEventKind::ContextMenu, next);
    e.cell = cell;
    (e.x, e.y) = local;
    (e.window_x, e.window_y) = window;
    e.shift = shift;
    e.ctrl = ctrl;
    Some(e)
}

/// What a drag out from the row shown at `position` carries: the selected
/// rows (that row alone when it is not selected), in the order they show,
/// as the app's row indices "3,4,7" in `text`.
pub(crate) fn drag_out(t: &DataTable, position: u32) -> Option<DataTableEvent> {
    let view = &t.view;
    let row = view.row_at(position, t.row_count).into_option()?;
    let mut next = view.clone();
    next.end_drag();
    if !next.selection.contains(u64::from(row)) {
        next = click_select(t, &next, position, false, false);
    }
    let rows = next.selected_rows_shown(t.row_count);
    let text: Vec<String> = rows.as_slice().iter().map(|r| alloc::format!("{r}")).collect();
    let column = next.active_column;
    let mut e = DataTableEvent::create(DataTableEventKind::DragStart, next);
    e.cell = DataTableCellRef::create(row, column);
    e.text = AzString::from(text.join(","));
    Some(e)
}

/// An edit the app is asked to accept: the typed `text` for `cell`.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataTableEdit {
    /// What the user typed.
    pub text: AzString,
    /// The cell (the app's row).
    pub cell: DataTableCellRef,
}

/// The app's answer to an edit.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataTableEditResult {
    /// Why the edit is refused (shown to the user; empty when accepted).
    pub message: AzString,
    /// The app stored the value.
    pub accepted: bool,
}

impl DataTableEditResult {
    /// The edit is taken.
    ///
    /// # Returns
    ///
    /// A new `DataTableEditResult` instance initialized via `create_accepted` (for example `DataTableEditResult::create_accepted(...)`).
    #[must_use]
    pub const fn create_accepted() -> Self {
        Self {
            message: AzString::from_const_str(""),
            accepted: true,
        }
    }

    /// The edit is refused, for `message`.
    ///
    /// # Arguments
    ///
    /// * `message` - Message string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `DataTableEditResult` instance initialized via `create_refused` (for example `DataTableEditResult::create_refused(...)`).
    #[must_use]
    pub const fn create_refused(message: AzString) -> Self {
        Self {
            message,
            accepted: false,
        }
    }
}

impl azul_core::host_invoker::HostOut for DataTableEditResult {
    fn unwritten() -> Self {
        Self::create_refused(AzString::from_const_str(""))
    }
}

// ---- callbacks ----

/// Callback invoked for an action in the table.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Event payload `DataTableEvent` describing the user action or widget state transition.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type DataTableOnEventCallbackType =
    extern "C" fn(RefAny, CallbackInfo, DataTableEvent) -> Update;
impl_widget_callback!(
    DataTableOnEvent,
    OptionDataTableOnEvent,
    DataTableOnEventCallback,
    DataTableOnEventCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        DataTableOnEventCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: DATA_TABLE_ON_EVENT_INVOKER,
    invoker_ty:     AzDataTableOnEventCallbackInvoker,
    thunk_fn:       az_data_table_on_event_callback_thunk,
    setter_fn:      AzApp_setDataTableOnEventCallbackInvoker,
    from_handle_fn: AzDataTableOnEventCallback_createFromHostHandle,
    from_handle_byref_fn: AzDataTableOnEventCallback_createFromHostHandleByref,
    extra_args:     [ event: DataTableEvent ],
}

/// The edit callback: the app validates (and stores) an edit.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Callback input argument of type `DataTableEdit` (passed as `DataTableEdit`).
///
/// # Returns
///
/// `DataTableEditResult` indicating whether the edited cell value was accepted or rejected.
pub type DataTableOnEditCallbackType =
    extern "C" fn(RefAny, CallbackInfo, DataTableEdit) -> DataTableEditResult;
impl_widget_callback!(
    DataTableOnEdit,
    OptionDataTableOnEdit,
    DataTableOnEditCallback,
    DataTableOnEditCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        DataTableOnEditCallback,
    info_ty:        CallbackInfo,
    return_ty:      DataTableEditResult,
    default_ret:    DataTableEditResult::create_refused(AzString::tr("azul-data-table-unchecked")),
    invoker_static: DATA_TABLE_ON_EDIT_INVOKER,
    invoker_ty:     AzDataTableOnEditCallbackInvoker,
    thunk_fn:       az_data_table_on_edit_callback_thunk,
    setter_fn:      AzApp_setDataTableOnEditCallbackInvoker,
    from_handle_fn: AzDataTableOnEditCallback_createFromHostHandle,
    from_handle_byref_fn: AzDataTableOnEditCallback_createFromHostHandleByref,
    extra_args:     [ edit: DataTableEdit ],
}

/// The data callback: the content of one cell (the app's row).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Cell coordinate `DataTableCellRef` identifying the row and column currently requested for rendering.
///
/// # Returns
///
/// `DataTableCell` containing the cell text, alignment, or widget content for the requested row and column.
pub type DataTableDataSourceCallbackType = extern "C" fn(RefAny, DataTableCellRef) -> DataTableCell;
impl_widget_callback!(
    DataTableDataSource,
    OptionDataTableDataSource,
    DataTableDataSourceCallback,
    DataTableDataSourceCallbackType
);

// Host-invoker plumbing: the cell carries no context, so the thunk reads it
// from the invocation slot.
azul_core::impl_managed_callback! {
    wrapper:        DataTableDataSourceCallback,
    ctx_field:      ctx,
    data:           data: RefAny,
    args:           [cell: DataTableCellRef],
    return_ty:      DataTableCell,
    default_ret:    DataTableCell::empty(),
    invoker_static: DATA_TABLE_DATA_SOURCE_INVOKER,
    invoker_ty:     AzDataTableDataSourceCallbackInvoker,
    thunk_fn:       az_data_table_data_source_callback_thunk,
    setter_fn:      AzApp_setDataTableDataSourceCallbackInvoker,
    from_handle_fn: AzDataTableDataSourceCallback_createFromHostHandle,
    from_handle_byref_fn: AzDataTableDataSourceCallback_createFromHostHandleByref,
}

/// The content of `at`, from the data callback.
pub(crate) fn cell_content(source: &OptionDataTableDataSource, at: DataTableCellRef) -> DataTableCell {
    match source.as_ref() {
        Some(DataTableDataSource { refany, callback }) => callback.invoke(refany.clone(), at),
        None => DataTableCell::empty(),
    }
}

// ---- the widget ----

/// The data table. See the module documentation.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct DataTable {
    /// The app-owned state: sort, filters, order, selection, scroll, edit.
    pub view: DataTableView,
    /// The columns.
    pub columns: DataTableColumnVec,
    /// The `id` of the table's node (default "data-table"): what an app or
    /// a script focuses it by, and how the table finds itself again when a
    /// sort finishes - two tables in one window need two ids.
    pub id: AzString,
    /// What a screen reader calls the table ("Orders").
    pub accessibility_name: AzString,
    /// Where the cells come from; none = an empty table.
    pub data_source: OptionDataTableDataSource,
    /// Hears every action.
    pub on_event: OptionDataTableOnEvent,
    /// Validates every edit; none = every edit is kept (the app still hears
    /// `EditCommit`).
    pub on_edit: OptionDataTableOnEdit,
    /// The px the table fills (header, filter row and scroll bars
    /// included): a HINT for the builds that have no layout (a headless
    /// test, the handlers before the first render). The table's
    /// `VirtualView` renders the rows into the box the layout really gives
    /// it, so an app has no number to compute.
    pub viewport_width: f32,
    /// See `viewport_width`.
    pub viewport_height: f32,
    /// A row's least height in px (the text size may make it taller: `text_scale`).
    pub row_height: f32,
    /// The header's least height in px (0: no header).
    pub header_height: f32,
    /// The cells' font size in px.
    pub font_size: f32,
    /// The system's text size as the factor the user set (1.0: the sizes as
    /// they are written). The engine makes the TEXT that much bigger (the
    /// font size above is a px size) but never a box written in px, so the
    /// table's own boxes that hold text follow it: a row, the header and
    /// the filter row are at least as high as one line of the text (the
    /// heights above are their MINIMUM), the columns are this many times as
    /// wide, the editor's caret as high as the text. The table has no
    /// window to ask: the app passes what its layout callback reads
    /// (`LayoutCallbackInfo::get_accessibility_preferences`).
    pub text_scale: f32,
    /// How many rows the app has.
    pub row_count: u32,
    /// The columns frozen at the left (always shown, never scrolled).
    pub frozen_columns: u32,
    /// Widget theme pinned via `with_theme`, or `None` to follow the application theme.
    pub theme: crate::widgets::themes::OptionUiTheme,
    /// Show the filter row under the header (default on).
    pub show_filter_row: bool,
    /// A table that is looked at, not edited: no edits (sorting, filtering,
    /// selecting, resizing and copying still work).
    pub read_only: bool,
    /// Enables dragging selected rows out of the table (`DragStart`): pressing a selected row preserves the selection until release, and dragging starts a row drag instead of extending selection.
    /// With it, a drag from a row always carries rows out (the pressed row, or the whole selection when the pressed row is in it) and
    /// never selects a range; without it, a drag over rows selects the range.
    pub rows_draggable: bool,
    /// A column of boxes at the left that the table makes itself (not one of `columns`, and no data callback for it): a box in
    /// a row toggles that row, the box in the header selects every row shown or none.
    pub row_checkboxes: bool,
    /// The most rows Ctrl+C puts on the clipboard (default 50,000; 0 is the default, and a value over 1,000,000 is 1,000,000). A copy
    /// of more selected rows is cut, the `Copy` event says how many were copied of how many, and the table shows it.
    pub copy_rows: u32,
}

impl Default for DataTable {
    fn default() -> Self {
        Self::create(DataTableColumnVec::from_const_slice(&[]), 0)
    }
}

impl DataTable {
    /// A table of `columns` over `row_count` rows: 26 px rows, a filter row,
    /// no data until `with_data_source`.
    ///
    /// # Arguments
    ///
    /// * `columns` - Columns parameter (`DataTableColumnVec`, passed as `DataTableColumnVec`).
    /// * `row_count` - Row count value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A newly constructed `DataTable` instance ready for configuration or use.
    #[must_use]
    pub fn create(columns: DataTableColumnVec, row_count: u32) -> Self {
        Self {
            view: DataTableView::create(),
            columns,
            id: AzString::from_const_str("data-table"),
            accessibility_name: AzString::tr("azul-data-table-label"),
            data_source: None.into(),
            on_event: None.into(),
            on_edit: None.into(),
            viewport_width: 1200.0,
            viewport_height: 800.0,
            row_height: 26.0,
            header_height: 30.0,
            font_size: DEFAULT_FONT_PX,
            text_scale: 1.0,
            row_count,
            frozen_columns: 0,
            theme: None.into(),
            show_filter_row: true,
            read_only: false,
            rows_draggable: false,
            row_checkboxes: false,
            copy_rows: DATA_TABLE_COPY_ROWS,
        }
    }

    /// Whether the rows drag out of the table.
    pub const fn set_rows_draggable(&mut self, draggable: bool) {
        self.rows_draggable = draggable;
    }

    /// Builder method for `set_rows_draggable`.
    #[must_use]
    pub const fn with_rows_draggable(mut self, draggable: bool) -> Self {
        self.set_rows_draggable(draggable);
        self
    }

    /// Whether the table makes a column of boxes at its left: the row's box toggles the row, the header's box selects every row
    /// shown or none. A box click is a `Select` event like a click on the row. The column is never scrolled away.
    pub const fn set_row_checkboxes(&mut self, checkboxes: bool) {
        self.row_checkboxes = checkboxes;
    }

    /// Builder method for `set_row_checkboxes`.
    #[must_use]
    pub const fn with_row_checkboxes(mut self, checkboxes: bool) -> Self {
        self.set_row_checkboxes(checkboxes);
        self
    }

    /// The most rows Ctrl+C puts on the clipboard. 0 is the default of 50,000. A value over 1,000,000 is capped to it and says so
    /// once in the diagnostics: a copy of every row of a bigger table is a job for the app's own export.
    pub fn set_copy_rows(&mut self, rows: u32) {
        if rows > DATA_TABLE_COPY_ROWS_MAX {
            azul_core::diagnostics::emit_once(0xda7a_7ab1, || {
                alloc::format!(
                    "DataTable: a copy of {rows} rows is more than the limit of {DATA_TABLE_COPY_ROWS_MAX}; the table copies at most that many"
                )
            });
        }
        self.copy_rows = rows;
    }

    /// Builder method for `set_copy_rows`.
    #[must_use]
    pub fn with_copy_rows(mut self, rows: u32) -> Self {
        self.set_copy_rows(rows);
        self
    }

    /// The state the app keeps (store every event's `view`).
    pub fn set_view(&mut self, view: DataTableView) {
        self.view = view;
    }

    /// Builder method for `set_view`.
    #[must_use]
    pub fn with_view(mut self, view: DataTableView) -> Self {
        self.set_view(view);
        self
    }

    /// The node's `id` (unique in the window).
    pub fn set_id(&mut self, id: AzString) {
        self.id = id;
    }

    /// Builder method for `set_id`.
    #[must_use]
    pub fn with_id(mut self, id: AzString) -> Self {
        self.set_id(id);
        self
    }

    /// What a screen reader calls the table.
    pub fn set_accessibility_name(&mut self, name: AzString) {
        self.accessibility_name = name;
    }

    /// Builder method for `set_accessibility_name`.
    #[must_use]
    pub fn with_accessibility_name(mut self, name: AzString) -> Self {
        self.set_accessibility_name(name);
        self
    }

    /// How many rows the app has.
    pub const fn set_row_count(&mut self, row_count: u32) {
        self.row_count = row_count;
    }

    /// Builder method for `set_row_count`.
    #[must_use]
    pub const fn with_row_count(mut self, row_count: u32) -> Self {
        self.set_row_count(row_count);
        self
    }

    /// Where the cells come from: `callback(data, cell)` for every cell in
    /// view, and for the keys of a sort or a filter.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `DataTableDataSourceCallback` invoked by `DataTable::set_data_source` (`DataTableDataSourceCallback` callback wrapper).
    pub fn set_data_source<C: Into<DataTableDataSourceCallback>>(&mut self, data: RefAny, callback: C) {
        self.data_source = Some(DataTableDataSource {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder method for `set_data_source`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `DataTableDataSourceCallback` invoked by `DataTable::with_data_source` (`DataTableDataSourceCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `DataTable` with `data source` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_data_source<C: Into<DataTableDataSourceCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_data_source(data, callback);
        self
    }

    /// The callback that hears every action.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `DataTableOnEventCallback` invoked by `DataTable::set_on_event` (`DataTableOnEventCallback` callback wrapper).
    pub fn set_on_event<C: Into<DataTableOnEventCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_event = Some(DataTableOnEvent {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder method for `set_on_event`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `DataTableOnEventCallback` invoked by `DataTable::with_on_event` (`DataTableOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `DataTable` with `on event` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_event<C: Into<DataTableOnEventCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_event(data, callback);
        self
    }

    /// The callback that validates (and stores) every edit.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `DataTableOnEditCallback` invoked by `DataTable::set_on_edit` (`DataTableOnEditCallback` callback wrapper).
    pub fn set_on_edit<C: Into<DataTableOnEditCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_edit = Some(DataTableOnEdit {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder method for `set_on_edit`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `DataTableOnEditCallback` invoked by `DataTable::with_on_edit` (`DataTableOnEditCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `DataTable` with `on edit` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_edit<C: Into<DataTableOnEditCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_edit(data, callback);
        self
    }

    /// The px the table fills until its `VirtualView` knows the box the layout gives it (a hint:
    /// see `viewport_width`).
    pub const fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport_width = width;
        self.viewport_height = height;
    }

    /// Builder method for `set_viewport`.
    #[must_use]
    pub const fn with_viewport(mut self, width: f32, height: f32) -> Self {
        self.set_viewport(width, height);
        self
    }

    /// A row's least height in px (the filter row is as high; a larger text
    /// size - `set_text_scale` - makes a row as high as its line needs).
    pub const fn set_row_height(&mut self, px: f32) {
        self.row_height = px;
    }

    /// Builder method for `set_row_height`.
    #[must_use]
    pub const fn with_row_height(mut self, px: f32) -> Self {
        self.set_row_height(px);
        self
    }

    /// The cells' font size in px.
    pub const fn set_font_size(&mut self, px: f32) {
        self.font_size = px;
    }

    /// Builder method for `set_font_size`.
    #[must_use]
    pub const fn with_font_size(mut self, px: f32) -> Self {
        self.set_font_size(px);
        self
    }

    /// The system's text size factor the table's boxes follow (1.0: the
    /// sizes as set). A factor outside the engine's range is capped, one
    /// that is not a number is 1.0.
    pub const fn set_text_scale(&mut self, scale: f32) {
        self.text_scale = scale;
    }

    /// Builder method for `set_text_scale`.
    #[must_use]
    pub const fn with_text_scale(mut self, scale: f32) -> Self {
        self.set_text_scale(scale);
        self
    }

    /// The columns frozen at the left.
    pub const fn set_frozen_columns(&mut self, columns: u32) {
        self.frozen_columns = columns;
    }

    /// Builder method for `set_frozen_columns`.
    #[must_use]
    pub const fn with_frozen_columns(mut self, columns: u32) -> Self {
        self.set_frozen_columns(columns);
        self
    }

    /// Shows or hides the filter row.
    pub const fn set_show_filter_row(&mut self, show: bool) {
        self.show_filter_row = show;
    }

    /// Builder method for `set_show_filter_row`.
    #[must_use]
    pub const fn with_show_filter_row(mut self, show: bool) -> Self {
        self.set_show_filter_row(show);
        self
    }

    /// Makes the table read-only (or editable again).
    pub const fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Builder method for `set_read_only`.
    #[must_use]
    pub const fn with_read_only(mut self, read_only: bool) -> Self {
        self.set_read_only(read_only);
        self
    }

    /// Pins the widget theme; unset, the table follows the app theme.
    pub fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = Some(theme).into();
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Replaces `self` with an empty table and returns the original.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::default();
        core::mem::swap(&mut s, self);
        s
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! A small table with data, for the widget's own tests and the lint
    //! manifest (`widgets::label_convention::every_widget_dom`).
    use super::*;

    /// The names column: case variants and a blank, so the sort shows its
    /// folding and its blanks.
    pub(crate) const NAMES: [&str; 7] = ["Delta", "alpha", "Charlie", "bravo", "Echo", "", "Alpha"];
    /// The cities column.
    pub(crate) const CITIES: [&str; 3] = ["Berlin", "Paris", "Rome"];
    /// 2024-01-01, days since 1970-01-01.
    pub(crate) const NEW_YEAR_2024: i64 = 19_723;

    /// Row `row`'s amount: a quarter step from 0 to 25, blank on every
    /// eleventh row from the fifth.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn amount(row: u32) -> f64 {
        if row % 11 == 5 {
            f64::NAN
        } else {
            f64::from((row * 37) % 101) / 4.0
        }
    }

    /// Row `row`'s day (days since 1970-01-01): somewhere in 2024.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn day(row: u32) -> f64 {
        (NEW_YEAR_2024 + i64::from((row * 13) % 366)) as f64
    }

    /// Name, Amount, Date, City, Code.
    pub(crate) extern "C" fn cells(_: RefAny, at: DataTableCellRef) -> DataTableCell {
        let row = at.row;
        match at.column {
            0 => DataTableCell::create_text(AzString::from(NAMES[(row % 7) as usize])),
            1 => {
                let v = amount(row);
                if v.is_nan() {
                    DataTableCell::empty()
                } else {
                    DataTableCell::create(AzString::from(alloc::format!("{v:.2}")), v)
                }
            }
            2 => DataTableCell::create(AzString::from(alloc::format!("{}", day(row))), day(row)),
            3 => DataTableCell::create_text(AzString::from(CITIES[(row % 3) as usize])),
            4 => DataTableCell::create_text(AzString::from(alloc::format!("C{row:04}"))),
            _ => DataTableCell::empty(),
        }
    }

    /// The five columns (Amount and Date editable).
    pub(crate) fn columns() -> DataTableColumnVec {
        DataTableColumnVec::from_vec(alloc::vec![
            DataTableColumn::create(AzString::from_const_str("Name"), 120.0, DataTableSortKind::Text),
            DataTableColumn::create(AzString::from_const_str("Amount"), 90.0, DataTableSortKind::Number)
                .with_editable(true),
            DataTableColumn::create(AzString::from_const_str("Date"), 100.0, DataTableSortKind::Date)
                .with_editable(true),
            DataTableColumn::create(AzString::from_const_str("City"), 100.0, DataTableSortKind::Text),
            DataTableColumn::create(AzString::from_const_str("Code"), 80.0, DataTableSortKind::Text),
        ])
    }

    /// A 1000-row table, 400 x 300 px, the columns above.
    pub(crate) fn small() -> DataTable {
        DataTable::create(columns(), 1000)
            .with_viewport(400.0, 300.0)
            .with_data_source(RefAny::new(()), cells as DataTableDataSourceCallbackType)
            .with_accessibility_name(AzString::from_const_str("Orders"))
    }
}

// ---- geometry: which rows and columns are in view, and where ----

use crate::widgets::cell_grid::{axis_bands, band_at, size_at, Band, FREEZE_LINE_PX, RESIZE_GRIP_PX};

/// The vertical scroll bar's width and the horizontal one's height, px.
pub(crate) const SCROLLBAR_PX: f32 = 12.0;
/// The shortest thumb a scroll bar draws, px.
pub(crate) const MIN_THUMB_PX: f32 = 24.0;
/// A column's width when nothing says otherwise, px.
pub(crate) const DEFAULT_COLUMN_PX: f32 = 100.0;
/// The narrowest a drag leaves a column, px.
pub(crate) const MIN_COLUMN_PX: f32 = 24.0;

/// The factor the table's own boxes that hold text are scaled by: the app's
/// `text_scale` as the engine takes a text scale (finite, within its range;
/// a value that is not a number is no scale).
pub(crate) fn scale_of(t: &DataTable) -> f32 {
    azul_css::accessibility::clamp_text_scale(t.text_scale).map_or(1.0, |(scale, _)| scale)
}

/// A column's width when nothing says otherwise: [`DEFAULT_COLUMN_PX`] of the text size.
pub(crate) fn default_column_px(t: &DataTable) -> f32 {
    DEFAULT_COLUMN_PX * scale_of(t)
}

/// A line of text in a row is at most this many times the font size high.
pub(crate) const TEXT_LINE_EM: f32 = 1.4;
/// What a row keeps above and below its line of text together, px.
pub(crate) const TEXT_BOX_PAD_PX: f32 = 4.0;

/// The cells' font size in px, as the table is built with it.
pub(crate) const fn font_px(t: &DataTable) -> f32 {
    if t.font_size.is_finite() && t.font_size > 0.0 {
        t.font_size
    } else {
        DEFAULT_FONT_PX
    }
}

/// The least a box that holds ONE line of the table's text is high under the text size: the line (the
/// font size the engine lays the text out in - the px size times the scale - and its line height) and
/// a little air above and below, whole px.
pub(crate) fn text_box_px(t: &DataTable) -> f32 {
    (font_px(t) * scale_of(t) * TEXT_LINE_EM + TEXT_BOX_PAD_PX).ceil()
}

/// A row's height under the text size: what the setter says, and never less than its text needs
/// (a MINIMUM height: a phone's 48 px touch row stays 48 px until the text outgrows it).
pub(crate) fn row_px(t: &DataTable) -> f32 {
    t.row_height.max(1.0).max(text_box_px(t))
}

/// The header's height under the text size, by the same rule (a header of height 0 is no header).
pub(crate) fn header_px(t: &DataTable) -> f32 {
    if t.header_height <= 0.0 {
        0.0
    } else {
        t.header_height.max(text_box_px(t))
    }
}

/// The width of the column of boxes ([`DataTable::row_checkboxes`]) at the text size 1, px: a finger-sized hit (a phone's rows are 48 px
/// high). A smaller text size does not make it narrower.
pub(crate) const CHECK_COLUMN_PX: f32 = 44.0;

/// The width of the column of boxes under the text size: [`CHECK_COLUMN_PX`], wider with a larger text, 0 when the table has none.
pub(crate) fn check_px(t: &DataTable) -> f32 {
    if t.row_checkboxes {
        CHECK_COLUMN_PX * scale_of(t).max(1.0)
    } else {
        0.0
    }
}

/// One scroll bar: its track (px from the table's top-left) and its thumb
/// along it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScrollBar {
    /// x, y, width, height.
    pub track: (f32, f32, f32, f32),
    /// The thumb's start, px from the track's start.
    pub thumb_start: f32,
    /// The thumb's length, px.
    pub thumb_len: f32,
}

impl ScrollBar {
    /// Whether `(x, y)` lies on the track.
    pub(crate) fn contains(&self, x: f32, y: f32) -> bool {
        let (tx, ty, tw, th) = self.track;
        x >= tx && x < tx + tw && y >= ty && y < ty + th
    }
}

/// Where everything the table shows sits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Geometry {
    /// The frozen columns, then the scrolled columns in view; `index` is
    /// the column, `start` its x.
    pub columns: Vec<Band>,
    /// How many of `columns` are frozen (the freeze line follows them).
    pub frozen_columns: usize,
    /// The rows in view; `index` is the POSITION among the rows shown,
    /// `start` its y.
    pub rows: Vec<Band>,
    /// The width of the column of boxes at the left (0 without it): it comes before every column, is frozen by construction and its
    /// width is part of `frozen_width`.
    pub check_width: f32,
    /// The header row's height.
    pub header_height: f32,
    /// The filter row's height (0 without it).
    pub filter_height: f32,
    /// Where the rows start (under the header and the filter row).
    pub body_top: f32,
    /// Where the rows end (over the horizontal scroll bar, if any).
    pub body_bottom: f32,
    /// The width the columns get (left of the vertical scroll bar, if any).
    pub body_width: f32,
    /// The frozen part's width: the column of boxes, the frozen columns and the freeze line after them.
    pub frozen_width: f32,
    /// The rows that fit wholly (Page Up / Down move by that many).
    pub page_rows: u32,
    /// The scrolled columns that fit wholly.
    pub page_columns: u32,
    /// How many rows are shown (all of them, not just the ones in view).
    pub shown: u32,
    /// The first row in view (`view.top`, kept in range).
    pub top: u32,
    /// The last `top` there is (the last page).
    pub max_top: u32,
    /// The first scrolled column (`view.left_column`, kept in range).
    pub left: u32,
    /// The last `left` there is.
    pub max_left: u32,
    /// The vertical scroll bar, when not every row fits.
    pub vbar: Option<ScrollBar>,
    /// The horizontal scroll bar, when not every column fits.
    pub hbar: Option<ScrollBar>,
}

/// Every column's width (px): its own, the user's resizing over it, a
/// resize drag in progress over that.
pub(crate) fn column_sizes(t: &DataTable) -> Vec<CellGridSize> {
    let mut sizes: Vec<CellGridSize> = t
        .columns
        .as_slice()
        .iter()
        .enumerate()
        .map(|(i, c)| CellGridSize::create(u32::try_from(i).unwrap_or(u32::MAX), c.width * scale_of(t)))
        .collect();
    sizes.extend(t.view.widths.as_slice().iter().copied());
    if t.view.drag.kind == DataTableDragKind::ResizeColumn {
        sizes.push(CellGridSize::create(t.view.drag.column, t.view.drag.size));
    }
    sizes
}

/// A scroll bar's thumb over a track of `len` px: `page` of `total`
/// items shown from `at` (of `max` + 1 starting places). The terminal
/// view's scroll bar is this one too.
#[allow(clippy::cast_precision_loss)] // positions are far below 2^24 per px
pub(crate) fn thumb(len: f32, page: f32, total: f32, at: u32, max: u32) -> (f32, f32) {
    let size = if total > 0.0 {
        (len * (page / total).min(1.0)).max(MIN_THUMB_PX.min(len))
    } else {
        len
    };
    let start = if max == 0 {
        0.0
    } else {
        (len - size) * (at.min(max) as f32 / max as f32)
    };
    (start, size)
}

/// The geometry of `t` as it is built now.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
pub(crate) fn geometry(t: &DataTable) -> Geometry {
    let width = t.viewport_width.max(0.0);
    let height = t.viewport_height.max(0.0);
    let header_height = header_px(t);
    let row_h = row_px(t);
    let default_column = default_column_px(t);
    let filter_height = if t.show_filter_row { row_h } else { 0.0 };
    let body_top = header_height + filter_height;
    let shown = t.view.shown_count(t.row_count);
    let sizes = column_sizes(t);
    let ncols = u32::try_from(t.columns.len()).unwrap_or(u32::MAX);
    let check_width = check_px(t);
    let total_width: f32 = check_width + (0..ncols).map(|i| size_at(&sizes, i, default_column)).sum::<f32>();

    // The bars take room from each other: decide the vertical one, then the
    // horizontal one, then the vertical one again in what is left.
    let fits = |bottom: f32| ((bottom - body_top).max(0.0) / row_h).floor() as u32;
    let mut has_vbar = shown > fits(height);
    let has_hbar = total_width > width - if has_vbar { SCROLLBAR_PX } else { 0.0 };
    if has_hbar && !has_vbar {
        has_vbar = shown > fits(height - SCROLLBAR_PX);
    }
    let body_width = (width - if has_vbar { SCROLLBAR_PX } else { 0.0 }).max(0.0);
    let body_bottom = (height - if has_hbar { SCROLLBAR_PX } else { 0.0 }).max(body_top);

    // Rows: whole rows from `top`, the last page never scrolled past.
    let page_rows = fits(body_bottom).max(1);
    let max_top = shown.saturating_sub(page_rows);
    let top = t.view.top.min(max_top);
    let (rows, _, _) = axis_bands(shown, 0, top, &[], row_h, 1.0, body_top, body_bottom);

    // Columns: the frozen ones, then whole columns from `left`; the last
    // `left` is the first column of the widest tail that still fits.
    let frozen = t.frozen_columns.min(ncols);
    let frozen_width: f32 = check_width
        + (0..frozen).map(|i| size_at(&sizes, i, default_column)).sum::<f32>()
        + if frozen > 0 { FREEZE_LINE_PX } else { 0.0 };
    let room = (body_width - frozen_width).max(0.0);
    let mut first_of_tail = ncols;
    let mut tail = 0.0;
    while first_of_tail > frozen {
        let w = size_at(&sizes, first_of_tail - 1, default_column);
        if tail + w > room {
            break;
        }
        tail += w;
        first_of_tail -= 1;
    }
    let max_left = first_of_tail.max(frozen).min(ncols.saturating_sub(1).max(frozen));
    let left = t.view.left_column.max(frozen).min(max_left);
    let (columns, frozen_columns, page_columns) =
        axis_bands(ncols, frozen, left, &sizes, default_column, 1.0, check_width, body_width);

    let vbar = has_vbar.then(|| {
        let len = body_bottom - body_top;
        let (thumb_start, thumb_len) = thumb(len, page_rows as f32, shown as f32, top, max_top);
        ScrollBar {
            track: (body_width, body_top, SCROLLBAR_PX, len),
            thumb_start,
            thumb_len,
        }
    });
    let hbar = has_hbar.then(|| {
        let len = (body_width - frozen_width).max(0.0);
        let scrolled = (total_width - frozen_width).max(1.0);
        let (thumb_start, thumb_len) = thumb(len, room, scrolled, left - frozen, max_left - frozen);
        ScrollBar {
            track: (frozen_width, body_bottom, len, SCROLLBAR_PX),
            thumb_start,
            thumb_len,
        }
    });

    Geometry {
        columns,
        frozen_columns,
        rows,
        check_width,
        header_height,
        filter_height,
        body_top,
        body_bottom,
        body_width,
        frozen_width,
        page_rows,
        page_columns,
        shown,
        top,
        max_top,
        left,
        max_left,
        vbar,
        hbar,
    }
}

/// What a point of the table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    /// A column's header: sort by it.
    Header(u32),
    /// The right edge of a column's header: resize it.
    HeaderEdge(u32),
    /// A column's filter.
    Filter(u32),
    /// A cell: its POSITION among the rows shown, its column.
    Cell(u32, u32),
    /// The box of the row at this POSITION among the rows shown.
    Check(u32),
    /// The box in the header: all rows shown, or none.
    HeaderCheck,
    /// The vertical track, before (`false`) or after (`true`) the thumb.
    RowsTrack(bool),
    /// The vertical thumb.
    RowsThumb,
    /// The horizontal track, before or after the thumb.
    ColumnsTrack(bool),
    /// The horizontal thumb.
    ColumnsThumb,
    /// Nothing (past the last row or column, the corner of the bars).
    Nothing,
}

/// What is at `(x, y)` - px relative to the table's top-left corner.
pub(crate) fn hit_test(geo: &Geometry, x: f32, y: f32) -> Hit {
    if let Some(v) = geo.vbar.filter(|v| v.contains(x, y)) {
        let along = y - v.track.1;
        return if along < v.thumb_start {
            Hit::RowsTrack(false)
        } else if along > v.thumb_start + v.thumb_len {
            Hit::RowsTrack(true)
        } else {
            Hit::RowsThumb
        };
    }
    if let Some(h) = geo.hbar.filter(|h| h.contains(x, y)) {
        let along = x - h.track.0;
        return if along < h.thumb_start {
            Hit::ColumnsTrack(false)
        } else if along > h.thumb_start + h.thumb_len {
            Hit::ColumnsTrack(true)
        } else {
            Hit::ColumnsThumb
        };
    }
    if x < 0.0 || y < 0.0 || x >= geo.body_width || y >= geo.body_bottom {
        return Hit::Nothing;
    }
    // The column of boxes: before every column, never scrolled.
    if x < geo.check_width {
        return if y < geo.header_height {
            Hit::HeaderCheck
        } else if y < geo.body_top {
            Hit::Nothing
        } else {
            band_at(&geo.rows, y).map_or(Hit::Nothing, |r| Hit::Check(r.index))
        };
    }
    if y < geo.header_height {
        return match band_at(&geo.columns, x) {
            Some(b) if b.end() - x <= RESIZE_GRIP_PX && x <= b.end() => Hit::HeaderEdge(b.index),
            // The grip reaches a little into the NEXT column too.
            Some(b) if x - b.start <= RESIZE_GRIP_PX / 2.0 => {
                match geo.columns.iter().rev().find(|c| c.end() <= b.start + 0.5) {
                    Some(prev) => Hit::HeaderEdge(prev.index),
                    None => Hit::Header(b.index),
                }
            }
            Some(b) => Hit::Header(b.index),
            None => Hit::Nothing,
        };
    }
    if y < geo.body_top {
        return band_at(&geo.columns, x).map_or(Hit::Nothing, |b| Hit::Filter(b.index));
    }
    match (band_at(&geo.rows, y), band_at(&geo.columns, x)) {
        (Some(r), Some(c)) => Hit::Cell(r.index, c.index),
        _ => Hit::Nothing,
    }
}

/// The rectangle `(x, y, w, h)` of the cell at `position` x `column` in
/// view; `None` when it is not.
pub(crate) fn cell_rect(geo: &Geometry, position: u32, column: u32) -> Option<(f32, f32, f32, f32)> {
    let r = geo.rows.iter().find(|b| b.index == position)?;
    let c = geo.columns.iter().find(|b| b.index == column)?;
    Some((c.start, r.start, c.size, r.size))
}

/// The rectangle of `column`'s filter in view.
pub(crate) fn filter_rect(geo: &Geometry, column: u32) -> Option<(f32, f32, f32, f32)> {
    let c = geo.columns.iter().find(|b| b.index == column)?;
    Some((c.start, geo.header_height, c.size, geo.filter_height))
}

// ---- the build: the rows in view, the header, the filter row, the overlays ----

use azul_css::{
    css::CssPropertyValue,
    props::{
        basic::{length::FloatValue, pixel::PixelValue, StyleFontSize},
        layout::{
            LayoutAlignItems, LayoutBoxSizing, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutFlexShrink, LayoutJustifyContent, LayoutMinHeight, LayoutMinWidth, LayoutOverflow,
            LayoutPaddingLeft, LayoutPaddingRight, LayoutPosition, LayoutWidth,
        },
        property::CssProperty,
        style::{StyleCursor, StyleUserSelect, StyleWhiteSpace},
    },
};

/// The table's class; the table node also carries the app's `id`.
pub(crate) const TABLE_CLASS_NAME: &str = "__azul-native-data-table";
/// A row (the header row and the filter row too).
pub(crate) const ROW_CLASS_NAME: &str = "__azul-native-data-table-row";
/// A column's header.
pub(crate) const HEADER_CLASS_NAME: &str = "__azul-native-data-table-header";
/// A column's filter.
pub(crate) const FILTER_CLASS_NAME: &str = "__azul-native-data-table-filter";
/// A cell.
pub(crate) const CELL_CLASS_NAME: &str = "__azul-native-data-table-cell";
/// The line after the frozen columns.
pub(crate) const FREEZE_CLASS_NAME: &str = "__azul-native-data-table-freeze";
/// The outline of the cursor's cell.
pub(crate) const CURSOR_CLASS_NAME: &str = "__azul-native-data-table-cursor";
/// The in-cell (or in-filter) editor.
pub(crate) const EDITOR_CLASS_NAME: &str = "__azul-native-data-table-editor";
/// The editor's caret.
pub(crate) const CARET_CLASS_NAME: &str = "__azul-native-data-table-caret";
/// A scroll bar's track.
pub(crate) const TRACK_CLASS_NAME: &str = "__azul-native-data-table-track";
/// A scroll bar's thumb.
pub(crate) const THUMB_CLASS_NAME: &str = "__azul-native-data-table-thumb";
/// "Sorting ..." / "No rows ..." over the rows.
pub(crate) const NOTICE_CLASS_NAME: &str = "__azul-native-data-table-notice";
/// The root of the rows the table's `VirtualView` renders.
pub(crate) const ROWS_CLASS_NAME: &str = "__azul-native-data-table-rows";
/// The cell of the column of boxes (in the header row, the filter row and every row).
pub(crate) const CHECK_CLASS_NAME: &str = "__azul-native-data-table-check";
/// A box: the node a screen reader and a click reach.
pub(crate) const CHECK_BOX_CLASS_NAME: &str = "__azul-native-data-table-checkbox";

static TABLE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(TABLE_CLASS_NAME))];
static ROW_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(ROW_CLASS_NAME))];
static HEADER_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(HEADER_CLASS_NAME))];
static FILTER_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(FILTER_CLASS_NAME))];
static CELL_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(CELL_CLASS_NAME))];
static FREEZE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(FREEZE_CLASS_NAME))];
static CURSOR_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(CURSOR_CLASS_NAME))];
static EDITOR_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(EDITOR_CLASS_NAME))];
static CARET_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(CARET_CLASS_NAME))];
static TRACK_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(TRACK_CLASS_NAME))];
static THUMB_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(THUMB_CLASS_NAME))];
static NOTICE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(NOTICE_CLASS_NAME))];
static ROWS_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(ROWS_CLASS_NAME))];
static CHECK_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(CHECK_CLASS_NAME))];
static CHECK_BOX_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(CHECK_BOX_CLASS_NAME))];

/// What a theme decides about a table: the SKIN of each part, laid over
/// the part's base (the structure, the same in every theme) by [`build`].
pub(crate) struct DataTableLook {
    /// The table: the face, the ink, the paper.
    pub table: Vec<CssPropertyWithConditions>,
    /// A column header: the strip, the strong ink, the hairlines.
    pub header: Vec<CssPropertyWithConditions>,
    /// Added to the header of a column the rows are sorted by.
    pub header_sorted: Vec<CssPropertyWithConditions>,
    /// A filter: a field's face, the hairlines.
    pub filter: Vec<CssPropertyWithConditions>,
    /// Added to an empty filter (its "Filter" placeholder's ink).
    pub filter_empty: Vec<CssPropertyWithConditions>,
    /// A cell's right hairline.
    pub cell: Vec<CssPropertyWithConditions>,
    /// A row's bottom hairline.
    pub row: Vec<CssPropertyWithConditions>,
    /// Added to every other row (the zebra band).
    pub row_alternate: Vec<CssPropertyWithConditions>,
    /// Added to a selected row.
    pub row_selected: Vec<CssPropertyWithConditions>,
    /// The outline of the cursor's cell.
    pub cursor: Vec<CssPropertyWithConditions>,
    /// The editor.
    pub editor: Vec<CssPropertyWithConditions>,
    /// The editor's caret.
    pub caret: Vec<CssPropertyWithConditions>,
    /// The line after the frozen columns.
    pub freeze_line: Vec<CssPropertyWithConditions>,
    /// A scroll bar's track.
    pub track: Vec<CssPropertyWithConditions>,
    /// A scroll bar's thumb.
    pub thumb: Vec<CssPropertyWithConditions>,
    /// "Sorting ..." / "No rows ...".
    pub notice: Vec<CssPropertyWithConditions>,
    /// The ink of a box that is not ticked.
    pub check: Vec<CssPropertyWithConditions>,
    /// The ink of a box that is ticked (or mixed): the theme's accent.
    pub check_on: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the table, if it has one.
    pub marker: Option<&'static str>,
}

/// The table: a column of rows that takes its pane, clips what does not
/// fit, is the containing block of the overlays, and is ONE focus stop
/// whose text a drag never selects.
pub(crate) static DATA_TABLE_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Column)),
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    simple(CssProperty::const_position(LayoutPosition::Relative)),
    simple(CssProperty::const_cursor(StyleCursor::Default)),
    simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The table node's `VirtualView`, the box the rows are rendered into: all of the table, a flex
/// item of the table's column. The LAYOUT decides how large it is - the room the chrome around
/// the table leaves, at any text size - and the rows built are the ones that fit it.
pub(crate) static DATA_TABLE_VIEW_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    simple(CssProperty::const_width(LayoutWidth::Px(PixelValue::const_percent(100)))),
];

/// The root of the rows, the `VirtualView`'s DOM: a column of the header, the filter row and the
/// rows at the box's own size (set per render), clipped, the containing block of the overlays
/// (the cursor, the editor, the notice, the scroll bars).
pub(crate) static DATA_TABLE_ROWS_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Column)),
    simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    simple(CssProperty::const_position(LayoutPosition::Relative)),
];

/// A row: the cells side by side, never shrinking, its hairline inside its
/// height.
pub(crate) static DATA_TABLE_ROW_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
];

/// A cell (a header, a filter): its width, its content centred on the
/// row's line and set by its alignment, clipped.
/// A cell's icon before its text: its own size, never shrinking, a gap
/// before the text.
pub(crate) static DATA_TABLE_ICON_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    simple(CssProperty::const_font_size(StyleFontSize::const_px(16))),
    simple(CssProperty::const_margin_right(azul_css::props::layout::LayoutMarginRight::const_px(6))),
];

/// The arrow of a sorted column after its title: its own size, never shrinking, a small gap
/// before it.
pub(crate) static DATA_TABLE_SORT_ARROW_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    simple(CssProperty::const_font_size(StyleFontSize::const_px(16))),
    simple(CssProperty::const_margin_left(azul_css::props::layout::LayoutMarginLeft::const_px(2))),
];

pub(crate) static DATA_TABLE_CELL_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    simple(CssProperty::const_padding_left(LayoutPaddingLeft::const_px(CELL_PADDING_X))),
    simple(CssProperty::const_padding_right(LayoutPaddingRight::const_px(CELL_PADDING_X))),
];

/// The cell of the column of boxes: the width and the height are set per cell; the box inside fills it and sits in its middle, so
/// the whole cell is the hit (no padding, nothing to miss with a finger).
pub(crate) static DATA_TABLE_CHECK_CELL_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
];

/// A box: fills its cell, its glyph in the middle, clicked.
pub(crate) static DATA_TABLE_CHECK_BOX_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    simple(CssProperty::const_justify_content(LayoutJustifyContent::Center)),
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    simple(CssProperty::const_cursor(StyleCursor::Pointer)),
];

/// The glyph of a box that is ticked, of one that is not and of the header's when some rows are ticked (the icon font's names).
pub(crate) const CHECK_ON_ICON: &str = "check_box";
/// See [`CHECK_ON_ICON`].
pub(crate) const CHECK_OFF_ICON: &str = "check_box_outline_blank";
/// See [`CHECK_ON_ICON`].
pub(crate) const CHECK_PART_ICON: &str = "indeterminate_check_box";
/// A box's glyph, px at the text size 1.
pub(crate) const CHECK_ICON_PX: f32 = 20.0;

/// The words the table writes, in ONE place: each is a key of the engine's words (`crate::engine_words`, English and German by the
/// language the window runs in; an app's own message of the same id wins) and the places it fills, which the node declares
/// (`Dom::with_fluent_args`). The visible text (the filter placeholder, the notices, the hint of a cut copy) and the names a screen
/// reader reads (the boxes, the headers, the scroll bars) come from here, so a window says them in one language.
pub(crate) mod words {
    use alloc::vec::Vec;

    use azul_core::dom::{Dom, FluentArg, FluentArgKV, FluentArgKVVec};
    use azul_css::corety::AzString;

    // The keys: rows of `ENGINE_WORDS`, which holds the English and the German of every one.
    const SELECT_COLUMN: &str = "azul-table-select";
    const SELECT_ALL_ROWS: &str = "azul-table-select-all";
    const SELECT_ROW: &str = "azul-table-select-row";
    const FILTER: &str = "azul-table-filter";
    const FILTER_OF: &str = "azul-table-filter-of";
    const SORTING: &str = "azul-table-sorting";
    const NO_ROWS: &str = "azul-table-no-rows";
    const NO_MATCH: &str = "azul-table-no-match";
    const COPY_CUT: &str = "azul-table-copy-cut";
    const ROW_OF: &str = "azul-table-row-of";
    const COLUMN_OF: &str = "azul-table-column-of";
    const CURSOR: &str = "azul-table-cursor";
    const CURSOR_NONE: &str = "azul-table-cursor-none";
    const ROWS: &str = "azul-table-rows";
    const COLUMNS: &str = "azul-table-columns";

    /// A word of the table: its key, as a string the window translates, and the places it fills.
    #[derive(Debug, Clone)]
    pub(crate) struct Word {
        /// The key (`AzString::tr`).
        pub text: AzString,
        /// What the `{name}` places of the word stand for.
        pub args: FluentArgKVVec,
    }

    impl Word {
        fn plain(key: &'static str) -> Self {
            Self::with(key, Vec::new())
        }

        fn with(key: &'static str, args: Vec<FluentArgKV>) -> Self {
            Self {
                text: AzString::tr(key),
                args: FluentArgKVVec::from_vec(args),
            }
        }

        /// `node` with the places of this word: the text of a node, or the strings it declares for a screen reader, are filled from them.
        pub(crate) fn on(&self, node: Dom) -> Dom {
            if self.args.as_slice().is_empty() {
                node
            } else {
                node.with_fluent_args(self.args.clone())
            }
        }

        /// The word in `language`, as the window says it (the engine's own table: a test reads what a screen reader or the screen
        /// shows without a window).
        #[cfg(test)]
        pub(crate) fn said(&self, language: &str) -> alloc::string::String {
            spoken(&self.text, Some(&self.args), language)
        }
    }

    /// The text of `text` (a key of the table) in `language`, with the places `args` fill.
    #[cfg(test)]
    pub(crate) fn spoken(text: &AzString, args: Option<&FluentArgKVVec>, language: &str) -> alloc::string::String {
        if !text.is_localizable() {
            return alloc::string::String::from(text.as_str());
        }
        crate::engine_words::engine_text(text.as_str(), language, &crate::engine_words::word_args(args))
            .unwrap_or_else(|| alloc::string::String::from(text.as_str()))
    }

    /// A count as the place of a word: the window's language groups its digits.
    fn count(name: &'static str, n: u32) -> FluentArgKV {
        FluentArgKV {
            key: AzString::from_const_str(name),
            value: FluentArg::I32(i32::try_from(n).unwrap_or(i32::MAX)),
        }
    }

    fn text(name: &'static str, value: &str) -> FluentArgKV {
        FluentArgKV {
            key: AzString::from_const_str(name),
            value: FluentArg::String(AzString::from(value)),
        }
    }

    /// Where a row is among the rows shown, as the grid's value and the scroll bar of the rows say it: "Row 3 of 1,000"
    /// (`position` 0 = the first row shown).
    pub(crate) fn row_of(position: u32, shown: u32) -> Word {
        Word::with(ROW_OF, alloc::vec![count("row", position.saturating_add(1)), count("rows", shown)])
    }
    /// Where a column is among the columns, as the scroll bar of the columns says it: "Column 2 of 5" (`index` 0 = the first).
    pub(crate) fn column_of(index: u32, columns: u32) -> Word {
        Word::with(COLUMN_OF, alloc::vec![count("column", index.saturating_add(1)), count("columns", columns)])
    }
    /// What the grid says where the cursor is: the row among the rows shown, and the title of the column.
    pub(crate) fn cursor(position: u32, shown: u32, title: &str) -> Word {
        Word::with(
            CURSOR,
            alloc::vec![count("row", position.saturating_add(1)), count("rows", shown), text("title", title)],
        )
    }
    /// What the grid says where the cursor is on no row: how many rows there are.
    pub(crate) fn cursor_none(shown: u32) -> Word {
        Word::with(CURSOR_NONE, alloc::vec![count("rows", shown)])
    }
    /// What the table says when a copy was cut at its limit: "50,000 of 500,000 rows copied".
    pub(crate) fn copy_cut(copied: u32, total: u32) -> Word {
        Word::with(COPY_CUT, alloc::vec![count("copied", copied), count("total", total)])
    }
    /// What a screen reader calls the box of the row shown at `position` (0 = the first row shown).
    pub(crate) fn select_row(position: u32) -> Word {
        Word::with(SELECT_ROW, alloc::vec![count("row", position.saturating_add(1))])
    }
    /// What a screen reader calls the box of the header.
    pub(crate) fn select_all_rows() -> Word {
        Word::plain(SELECT_ALL_ROWS)
    }
    /// The title of the column of boxes: the name of its header cell and of its cell in every row (a cell is named by its column).
    pub(crate) fn select_column() -> Word {
        Word::plain(SELECT_COLUMN)
    }
    /// What an empty filter cell shows, and what a screen reader calls the filter of the column `title`.
    pub(crate) fn filter_placeholder() -> Word {
        Word::plain(FILTER)
    }
    pub(crate) fn filter_of(title: &str) -> Word {
        Word::with(FILTER_OF, alloc::vec![text("title", title)])
    }
    /// The notice over the rows while an order is computed.
    pub(crate) fn sorting(rows: u32) -> Word {
        Word::with(SORTING, alloc::vec![count("rows", rows)])
    }
    /// The notice of a table that shows no row: nothing is there, or the filters leave nothing.
    pub(crate) fn no_rows(filtered: bool) -> Word {
        Word::plain(if filtered { NO_MATCH } else { NO_ROWS })
    }
    /// The name of the scroll bar of the rows.
    pub(crate) fn rows_bar() -> Word {
        Word::plain(ROWS)
    }
    /// The name of the scroll bar of the columns.
    pub(crate) fn columns_bar() -> Word {
        Word::plain(COLUMNS)
    }
}

/// A cell's left (and right) padding, px: what a fitted column adds to its
/// text on each side.
pub(crate) const CELL_PADDING_X: isize = 6;

/// The cells' font size unless the app sets one, px.
pub(crate) const DEFAULT_FONT_PX: f32 = 13.0;

/// A header: a cell that is clicked.
pub(crate) static DATA_TABLE_HEADER_BASE: &[CssPropertyWithConditions] =
    &[simple(CssProperty::const_cursor(StyleCursor::Pointer))];

/// A filter: a cell that is typed into.
pub(crate) static DATA_TABLE_FILTER_BASE: &[CssPropertyWithConditions] =
    &[simple(CssProperty::const_cursor(StyleCursor::Text))];

/// The freeze line between the frozen and the scrolled columns.
pub(crate) static DATA_TABLE_FREEZE_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// An overlay (the cursor, a track, a notice): placed by px.
pub(crate) static DATA_TABLE_OVERLAY_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_position(LayoutPosition::Absolute)),
    simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
];

/// The editor: the text and the caret on one line.
pub(crate) static DATA_TABLE_EDITOR_BASE: &[CssPropertyWithConditions] = &[
    simple(CssProperty::const_position(LayoutPosition::Absolute)),
    simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    simple(CssProperty::const_display(LayoutDisplay::Flex)),
    simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    simple(CssProperty::const_cursor(StyleCursor::Text)),
];

/// A cell's text: one line.
pub(crate) static DATA_TABLE_TEXT_BASE: &[CssPropertyWithConditions] = &[simple(
    CssProperty::WhiteSpace(CssPropertyValue::Exact(StyleWhiteSpace::Pre)),
)];

/// One row in view: the app's row (none past the end of a stale order)
/// and the cells of the columns in view.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedRow {
    pub row: Option<u32>,
    pub cells: Vec<DataTableCell>,
}

/// The table with its window laid out and the cells in view asked for
/// ONCE (both looks are built from it when the table follows the app
/// theme).
#[derive(Debug, Clone)]
pub(crate) struct DataTableResolved {
    /// The table, its view's `top` / `left_column` kept in range.
    pub table: DataTable,
    /// Where the rows and columns in view sit.
    pub geo: Geometry,
    /// `rows[i]` for `geo.rows[i]`.
    pub rows: Vec<ResolvedRow>,
    /// The table node's shared data ([`TableShared`]), which the handlers of a ROW read: the rows are the DOM of the table's
    /// `VirtualView`, so the table node is no parent of a row, and a row that drags out carries the table's state itself. `None` for
    /// rows built outside a `VirtualView` (the handlers of the table node need none).
    pub shared: Option<RefAny>,
}

/// The table as it is laid out now, and where its rows and columns sit: a table of at most
/// [`DATA_TABLE_SYNC_ROWS`] rows whose order waits -
/// the app changed the sort, the filters or its rows itself
/// ([`DataTableView::invalidate_order`]) - is ordered first, as its handlers
/// order it: it never shows an order made of other rows. (The next event
/// hands the app that view.) The view's `top` and `left_column` are kept in range.
pub(crate) fn shaped(mut table: DataTable) -> (DataTable, Geometry) {
    if table.view.is_sorting() && table.row_count <= DATA_TABLE_SYNC_ROWS {
        let view = core::mem::take(&mut table.view);
        table.view = order_at_once(&table, view);
    }
    let geo = geometry(&table);
    table.view.top = geo.top;
    table.view.left_column = geo.left;
    (table, geo)
}

/// Lays the table out ([`shaped`]) and asks the data callback for the cells in view.
pub(crate) fn resolve(table: DataTable) -> DataTableResolved {
    let (table, geo) = shaped(table);
    let rows = geo
        .rows
        .iter()
        .map(|b| {
            let row = table.view.row_at(b.index, table.row_count).into_option();
            let cells = geo
                .columns
                .iter()
                .map(|c| match row {
                    Some(r) => cell_content(&table.data_source, DataTableCellRef::create(r, c.index)),
                    None => DataTableCell::empty(),
                })
                .collect();
            ResolvedRow { row, cells }
        })
        .collect();
    DataTableResolved {
        table,
        geo,
        rows,
        shared: None,
    }
}

impl DataTable {
    /// Builds the table's node: one focus stop with the keys, the pointer and the accessibility
    /// of a grid, holding a `VirtualView` that renders the rows in view - the header, the filter
    /// row and the rows, queried once per visible row - into the box the LAYOUT gives the node
    /// (the room the chrome around it leaves, at any text size). `with_viewport` is a hint for
    /// the builds that have no layout (a headless test), not a size the app has to know.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `DataTable::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        // The rows are built when the VirtualView renders them, under the app theme this node is
        // built under (a render after a scroll runs outside of a window pass).
        let theme = azul_core::app_theme::current_theme();
        let look = look_of(self.theme);
        let (table, geo) = shaped(self);
        shell(table, geo, &look, theme)
    }
}

/// The look of the theme the table is built for: the pinned one, or the app theme's.
fn look_of(theme: crate::widgets::themes::OptionUiTheme) -> DataTableLook {
    use crate::widgets::themes::{flat, flora, UiTheme};
    match theme.into_option().unwrap_or_else(UiTheme::current) {
        UiTheme::Flora => flora::data_table_look(),
        UiTheme::Flat => flat::data_table_look(),
    }
}

/// The rows of `resolved` in the table's look: the theme it is pinned to, or the app theme's, as
/// the table node is built ([`DataTable::dom`]). The DOM of the table's `VirtualView`.
pub(crate) fn content_dom(resolved: DataTableResolved) -> Dom {
    use crate::widgets::themes::UiTheme;
    match resolved.table.theme.into_option() {
        Some(UiTheme::Flora) => crate::widgets::themes::flora::data_table(resolved),
        Some(UiTheme::Flat) => crate::widgets::themes::flat::data_table(resolved),
        None => crate::widgets::themes::theme_blocks::follow_app_theme(
            resolved,
            crate::widgets::themes::flat::data_table,
            crate::widgets::themes::flora::data_table,
        ),
    }
}

/// The table node: ONE focus stop (its value says where the cursor is) that hears the keys and
/// the pointer, and holds the `VirtualView` the rows are rendered into.
fn shell(table: DataTable, geo: Geometry, look: &DataTableLook, theme: AzString) -> Dom {
    use azul_core::a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec};

    let part = |base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]| {
        super::themes::decl::on_base(base, skin)
    };
    let mut classes: Vec<IdOrClass> = TABLE_CLASS.to_vec();
    if let Some(marker) = look.marker {
        classes.push(Class(AzString::from_const_str(marker)));
    }
    let mut table_props = part(DATA_TABLE_BASE, &look.table);
    table_props.push(simple(CssProperty::const_font_size(StyleFontSize::px(table.font_size))));
    let mut states = alloc::vec![AccessibilityState::Multiselectable];
    if table.view.is_sorting() {
        states.push(AccessibilityState::Busy);
    }
    let value = cursor_value(&table, geo.shown);
    let a11y = AccessibilityInfo {
        accessibility_value: Some(value.text.clone()).into(),
        states: AccessibilityStateVec::from_vec(states),
        ..AccessibilityInfo::named(table.accessibility_name.clone(), AccessibilityRole::Grid)
    };
    let id = table.id.clone();
    let shared = RefAny::new(TableShared { table, geo, theme });
    value.on(Dom::create_div())
        .with_ids_and_classes(IdOrClassVec::from_vec(classes))
        .with_id(id.clone())
        .with_marker(azul_css::OptionString::Some(id))
        .with_dataset(azul_core::refany::OptionRefAny::Some(shared.clone()))
        .with_css_props(CssPropertyWithConditionsVec::from_vec(table_props))
        .with_tab_index(azul_core::dom::TabIndex::Auto)
        .with_accessibility_info(a11y)
        .with_callbacks(table_callbacks(&shared).into())
        .with_child(
            Dom::create_virtual_view(shared, VirtualViewCallback::create(render_rows)).with_css_props(
                CssPropertyWithConditionsVec::from_const_slice(DATA_TABLE_VIEW_BASE),
            ),
        )
}

/// The table's `VirtualView`: the header, the filter row and the rows that fit the box it really
/// has, from the view the handlers keep in the shared data - rendered with every build of the
/// window. The box is the LAYOUT's: the app's `with_viewport` is only the hint the handlers
/// start from; the rows built, the scroll bars and the last page follow what the chrome around
/// the table leaves.
extern "C" fn render_rows(mut data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let size = info.get_bounds().get_logical_size();
    let Some((mut table, theme)) = data
        .downcast_ref::<TableShared>()
        .map(|s| (s.table.clone(), s.theme.clone()))
    else {
        let rect = LogicalRect::new(LogicalPosition::zero(), size);
        return VirtualViewReturn::keep_current(rect, rect);
    };
    if size.width.is_finite() && size.width > 0.0 {
        table.viewport_width = size.width;
    }
    if size.height.is_finite() && size.height > 0.0 {
        table.viewport_height = size.height;
    }
    // What the view reports is the box the rows were built for: where the layout leaves an axis to
    // the content (a table in a container with no height of its own) the box is the report of the
    // pass before, so an unmeasured box reports the hint and the table keeps the size it was given.
    let used = azul_core::geom::LogicalSize::new(table.viewport_width, table.viewport_height);
    let rect = LogicalRect::new(LogicalPosition::zero(), used);
    // The data callback runs with no borrow of the shared data held.
    let mut resolved = resolve(table);
    // A row that drags out reads the table's state from its own payload: the table node is no parent of a row.
    resolved.shared = Some(data.clone());
    let (geo, view) = (resolved.geo.clone(), resolved.table.view.clone());
    let (width, height) = (resolved.table.viewport_width, resolved.table.viewport_height);
    let dom = {
        let _theme = azul_core::app_theme::ThemeScope::enter(theme);
        content_dom(resolved)
    };
    // The handlers hit-test against the rows as they are drawn.
    if let Some(mut s) = data.downcast_mut::<TableShared>() {
        s.geo = geo;
        s.table.view = view;
        s.table.viewport_width = width;
        s.table.viewport_height = height;
    }
    VirtualViewReturn::with_dom(dom, rect, rect)
}

impl From<DataTable> for Dom {
    fn from(t: DataTable) -> Self {
        t.dom()
    }
}

/// How a cell of `column` lines up its content.
const fn justify(column: Option<&DataTableColumn>) -> LayoutJustifyContent {
    let Some(c) = column else {
        return LayoutJustifyContent::Start;
    };
    match c.align {
        CellGridHorizontalAlign::Left => LayoutJustifyContent::Start,
        CellGridHorizontalAlign::Center => LayoutJustifyContent::Center,
        CellGridHorizontalAlign::Right => LayoutJustifyContent::End,
        CellGridHorizontalAlign::General => match c.sort_kind {
            DataTableSortKind::Text => LayoutJustifyContent::Start,
            DataTableSortKind::Number | DataTableSortKind::Date => LayoutJustifyContent::End,
        },
    }
}

/// `left` / `top` / `width` / `height` of an overlay.
fn place(x: f32, y: f32, w: f32, h: f32) -> [CssPropertyWithConditions; 4] {
    [px_left(x), px_top(y), px_width(w.max(0.0)), px_height(h.max(0.0))]
}

/// A line of text the table wrote (one line, never selected).
fn text_line(text: AzString) -> Dom {
    crate::widgets::widget_p_with_text(text)
        .with_css_props(CssPropertyWithConditionsVec::from_const_slice(DATA_TABLE_TEXT_BASE))
}

/// "12,345" - a count with thousands separators.
pub(crate) fn grouped(n: u32) -> String {
    crate::widgets::money_input::group_digits(&alloc::format!("{n}"), Some(','))
}

/// The Material icon of a sort arrow: the triangle points up for an ascending order.
const fn sort_icon(direction: DataTableSortDirection) -> &'static str {
    match direction {
        DataTableSortDirection::Ascending => "arrow_drop_up",
        DataTableSortDirection::Descending => "arrow_drop_down",
    }
}

/// The characters a sorted column's header takes beside its title, for the width that fits it: a
/// space and the arrow, and a digit for the place of the column among several keys. The arrow
/// is an icon, not a character of the title: no face the app bundles draws a triangle as text.
const fn header_extra_chars(sort: Option<(usize, DataTableSortDirection)>, keys: usize) -> usize {
    match sort {
        None => 0,
        Some(_) if keys > 1 => 3,
        Some(_) => 2,
    }
}

/// What a screen reader hears the table say where the cursor is.
fn cursor_value(t: &DataTable, shown: u32) -> words::Word {
    let column = t
        .columns
        .get(t.view.active_column as usize)
        .map_or("", |c| c.title.as_str());
    let position = t
        .view
        .cursor_row()
        .into_option()
        .and_then(|r| t.view.position_of(r, t.row_count).into_option());
    match position {
        Some(p) => words::cursor(p, shown, column),
        None => words::cursor_none(shown),
    }
}

/// The rows' DOM in `look`, what the table's `VirtualView` renders: rows [header row, filter row?,
/// rows .., cursor?, editor?, notice?, scroll bars?].
#[allow(clippy::too_many_lines, clippy::cast_possible_truncation)]
pub(crate) fn build(resolved: DataTableResolved, look: &DataTableLook) -> Dom {
    use azul_core::a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec};

    let part = |base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]| {
        super::themes::decl::on_base(base, skin)
    };
    let DataTableResolved {
        table,
        geo,
        rows,
        shared,
    } = resolved;
    let rows_draggable = table.rows_draggable;
    // The column of boxes is the first place of every row: the data columns' places move up by one.
    let place_of_columns = usize::from(geo.check_width > 0.0);
    let scale = scale_of(&table);
    let view = &table.view;
    let columns = table.columns.as_slice();
    let keys = view.sort.len();
    let any_frozen = geo.frozen_columns > 0;
    let cursor = view.cursor_row().into_option();

    let freeze = |height: f32| -> Dom {
        let mut p = part(DATA_TABLE_FREEZE_BASE, &look.freeze_line);
        p.push(px_width(FREEZE_LINE_PX));
        p.push(px_height(height));
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(FREEZE_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
    };
    let row_node = |height: f32, skin: Vec<CssPropertyWithConditions>, a11y: AccessibilityInfo, cells: Vec<Dom>| {
        let mut p = part(DATA_TABLE_ROW_BASE, &skin);
        p.push(px_height(height));
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(ROW_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
            .with_accessibility_info(a11y)
            .with_children(DomVec::from_vec(cells))
    };

    // The cell of the column of boxes, `height` high: it holds `inside` (a box, or nothing in the filter row).
    let check_cell = |height: f32, skin: &[CssPropertyWithConditions], a11y: Option<AccessibilityInfo>, inside: Option<Dom>| -> Dom {
        let mut p = part(DATA_TABLE_CHECK_CELL_BASE, skin);
        p.push(px_width(geo.check_width));
        p.push(px_height(height));
        let mut cell = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(CHECK_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(p));
        if let Some(a11y) = a11y {
            cell = cell.with_accessibility_info(a11y);
        }
        match inside {
            Some(inside) => cell.with_child(inside),
            None => cell,
        }
    };
    // A box in a cell: the glyph of its state, named for a screen reader and ticked, mixed or not; the click of its node is what toggles.
    let check_box = |state: CheckState, name: words::Word, hit: Hit, height: f32| -> Dom {
        let (glyph, said) = match state {
            CheckState::Ticked => (CHECK_ON_ICON, AccessibilityState::CheckedTrue),
            CheckState::Partly => (CHECK_PART_ICON, AccessibilityState::CheckedMixed),
            CheckState::Unticked => (CHECK_OFF_ICON, AccessibilityState::CheckedFalse),
        };
        // a ticked box wears the accent: on the header's strip it is the sorted header's, in a selected row the row's own
        let ink = match (state, hit) {
            (CheckState::Unticked, _) => &look.check,
            (_, Hit::HeaderCheck) => &look.header_sorted,
            _ => &look.check_on,
        };
        let mut p = part(DATA_TABLE_CHECK_BOX_BASE, ink);
        p.push(px_height(height));
        let mut node = name
            .on(Dom::create_div())
            .with_ids_and_classes(IdOrClassVec::from_const_slice(CHECK_BOX_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
            .with_accessibility_info(AccessibilityInfo {
                states: AccessibilityStateVec::from_vec(alloc::vec![said]),
                ..AccessibilityInfo::named(name.text, AccessibilityRole::CheckButton)
            })
            .with_child(
                Dom::create_icon(AzString::from_const_str(glyph)).with_css_props(CssPropertyWithConditionsVec::from_vec(alloc::vec![
                    simple(CssProperty::const_font_size(StyleFontSize::px(CHECK_ICON_PX * scale.max(1.0)))),
                ])),
            );
        if let Some(shared) = &shared {
            node = node.with_callback(
                EventFilter::Hover(HoverEventFilter::Click),
                RefAny::new(CheckClick {
                    hit,
                    shared: shared.clone(),
                }),
                on_check_click as usize,
            );
        }
        node
    };

    let mut children: Vec<Dom> = Vec::with_capacity(geo.rows.len() + 8);

    // The header row: the box column's cell with the box of the select-all, the titles, the sort state.
    let mut header_cells: Vec<Dom> = Vec::with_capacity(geo.columns.len() + 2);
    if place_of_columns > 0 {
        header_cells.push(check_cell(
            geo.header_height,
            &look.header,
            Some(AccessibilityInfo {
                column_index: azul_css::corety::OptionUsize::Some(1),
                ..AccessibilityInfo::named(words::select_column().text, AccessibilityRole::ColumnHeader)
            }),
            Some(check_box(
                header_check_state(&table),
                words::select_all_rows(),
                Hit::HeaderCheck,
                geo.header_height,
            )),
        ));
    }
    for (i, c) in geo.columns.iter().enumerate() {
        if i == geo.frozen_columns && any_frozen {
            header_cells.push(freeze(geo.header_height));
        }
        let column = columns.get(c.index as usize);
        let title = column.map_or("", |x| x.title.as_str());
        let sort = view.sort_of(c.index);
        let mut p = part(DATA_TABLE_CELL_BASE, DATA_TABLE_HEADER_BASE);
        p.extend(look.header.iter().cloned());
        if sort.is_some() {
            p.extend(look.header_sorted.iter().cloned());
        }
        p.push(px_width(c.size));
        p.push(simple(CssProperty::const_justify_content(justify(column))));
        let states = match sort {
            Some((_, DataTableSortDirection::Ascending)) => alloc::vec![AccessibilityState::SortedAscending],
            Some((_, DataTableSortDirection::Descending)) => alloc::vec![AccessibilityState::SortedDescending],
            None => Vec::new(),
        };
        let mut header = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(HEADER_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
            .with_accessibility_info(AccessibilityInfo {
                column_index: azul_css::corety::OptionUsize::Some(c.index as usize + 1 + place_of_columns),
                states: AccessibilityStateVec::from_vec(states),
                ..AccessibilityInfo::named(AzString::from(title), AccessibilityRole::ColumnHeader)
            })
            .with_child(text_line(AzString::from(title)));
        // The arrow of a sorted column is an icon, and its place among several keys a digit.
        if let Some((place, direction)) = sort {
            header = header.with_child(
                Dom::create_icon(AzString::from_const_str(sort_icon(direction))).with_css_props(
                    CssPropertyWithConditionsVec::from_const_slice(DATA_TABLE_SORT_ARROW_BASE),
                ),
            );
            if keys > 1 {
                header = header.with_child(text_line(AzString::from(alloc::format!("{}", place + 1))));
            }
        }
        header_cells.push(header);
    }
    if geo.frozen_columns == geo.columns.len() && any_frozen {
        header_cells.push(freeze(geo.header_height));
    }
    children.push(row_node(
        geo.header_height,
        Vec::new(),
        AccessibilityInfo {
            role: AccessibilityRole::Row,
            ..Default::default()
        },
        header_cells,
    ));

    // The filter row: what each column is filtered by, or a placeholder.
    if table.show_filter_row {
        let mut filter_cells: Vec<Dom> = Vec::with_capacity(geo.columns.len() + 2);
        if place_of_columns > 0 {
            filter_cells.push(check_cell(geo.filter_height, &look.filter, None, None));
        }
        for (i, c) in geo.columns.iter().enumerate() {
            if i == geo.frozen_columns && any_frozen {
                filter_cells.push(freeze(geo.filter_height));
            }
            let column = columns.get(c.index as usize);
            let title = column.map_or("", |x| x.title.as_str());
            let filterable = column.is_some_and(|x| x.filterable);
            let editing_here = view.edit == DataTableEditTarget::Filter && view.edit_column == c.index;
            let text = view.filter_text(c.index);
            let empty = text.as_str().is_empty();
            let mut p = part(DATA_TABLE_CELL_BASE, DATA_TABLE_FILTER_BASE);
            p.extend(look.filter.iter().cloned());
            if empty {
                p.extend(look.filter_empty.iter().cloned());
            }
            p.push(px_width(c.size));
            // the placeholder of an empty filter is a word of the table (a key the window says in its language)
            let shown_text = if editing_here || !filterable {
                AzString::from_const_str("")
            } else if empty {
                words::filter_placeholder().text
            } else {
                text.clone()
            };
            let value = if empty { None } else { Some(text) };
            let name = words::filter_of(title);
            let mut node = name
                .on(Dom::create_div())
                .with_ids_and_classes(IdOrClassVec::from_const_slice(FILTER_CLASS))
                .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
                .with_accessibility_info(AccessibilityInfo {
                    column_index: azul_css::corety::OptionUsize::Some(c.index as usize + 1 + place_of_columns),
                    accessibility_value: value.into(),
                    ..AccessibilityInfo::named(name.text, AccessibilityRole::Text)
                });
            if !shown_text.as_str().is_empty() {
                node = node.with_child(text_line(shown_text));
            }
            filter_cells.push(node);
        }
        if geo.frozen_columns == geo.columns.len() && any_frozen {
            filter_cells.push(freeze(geo.filter_height));
        }
        children.push(row_node(
            geo.filter_height,
            Vec::new(),
            AccessibilityInfo {
                role: AccessibilityRole::Row,
                ..Default::default()
            },
            filter_cells,
        ));
    }

    // The rows in view.
    let mut cursor_rect = None;
    for (band, resolved_row) in geo.rows.iter().zip(rows) {
        let ResolvedRow { row, cells } = resolved_row;
        let selected = row.is_some_and(|r| view.selection.contains(u64::from(r)));
        let mut skin = look.row.clone();
        if band.index % 2 == 1 {
            skin.extend(look.row_alternate.iter().cloned());
        }
        if selected {
            skin.extend(look.row_selected.iter().cloned());
            skin.extend(crate::widgets::themes::decl::selected_mark());
        }
        let mut row_cells: Vec<Dom> = Vec::with_capacity(geo.columns.len() + 2);
        if place_of_columns > 0 {
            let state = if selected { CheckState::Ticked } else { CheckState::Unticked };
            let inside = row.map(|_| check_box(state, words::select_row(band.index), Hit::Check(band.index), band.size));
            row_cells.push(check_cell(
                band.size,
                &look.cell,
                Some(AccessibilityInfo {
                    row_index: azul_css::corety::OptionUsize::Some(band.index as usize + 1),
                    column_index: azul_css::corety::OptionUsize::Some(1),
                    ..AccessibilityInfo::named(words::select_column().text, AccessibilityRole::GridCell)
                }),
                inside,
            ));
        }
        for (i, (c, cell)) in geo.columns.iter().zip(cells).enumerate() {
            if i == geo.frozen_columns && any_frozen {
                row_cells.push(freeze(band.size));
            }
            let column = columns.get(c.index as usize);
            let title = column.map_or("", |x| x.title.as_str());
            let editing_here = view.edit == DataTableEditTarget::Cell
                && row == Some(view.edit_row)
                && view.edit_column == c.index;
            if row.is_some() && row == cursor && c.index == view.active_column {
                cursor_rect = Some((c.start, band.start, c.size, band.size));
            }
            let mut p = part(DATA_TABLE_CELL_BASE, &look.cell);
            p.push(px_width(c.size));
            p.push(simple(CssProperty::const_justify_content(justify(column))));
            let text = if editing_here {
                AzString::from_const_str("")
            } else {
                cell.text
            };
            let value = if text.as_str().is_empty() {
                None
            } else {
                Some(text.clone())
            };
            let mut node = Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(CELL_CLASS))
                .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
                .with_accessibility_info(AccessibilityInfo {
                    row_index: azul_css::corety::OptionUsize::Some(band.index as usize + 1),
                    column_index: azul_css::corety::OptionUsize::Some(c.index as usize + 1 + place_of_columns),
                    accessibility_value: value.into(),
                    ..AccessibilityInfo::named(AzString::from(title), AccessibilityRole::GridCell)
                });
            if !cell.icon.as_str().is_empty() && !editing_here {
                node = node.with_child(
                    Dom::create_icon(cell.icon)
                        .with_css_props(CssPropertyWithConditionsVec::from_const_slice(DATA_TABLE_ICON_BASE)),
                );
            }
            if !text.as_str().is_empty() {
                node = node.with_child(text_line(text));
            }
            row_cells.push(node);
        }
        if geo.frozen_columns == geo.columns.len() && any_frozen {
            row_cells.push(freeze(band.size));
        }
        // A row of the app can be selected: it says it is, or that it is not (`aria-selected` true or false). A position with no row
        // (past the end of a stale order) is nothing to select.
        let states = match (row.is_some(), selected) {
            (_, true) => alloc::vec![AccessibilityState::Selected],
            (true, false) => alloc::vec![AccessibilityState::Unselected],
            (false, false) => Vec::new(),
        };
        let mut row_dom = row_node(
            band.size,
            skin,
            AccessibilityInfo {
                role: AccessibilityRole::Row,
                row_index: azul_css::corety::OptionUsize::Some(band.index as usize + 1),
                states: AccessibilityStateVec::from_vec(states),
                ..Default::default()
            },
            row_cells,
        );
        if rows_draggable && row.is_some() {
            row_dom = row_dom.with_attribute(azul_core::dom::AttributeType::Draggable(true));
            if let Some(shared) = &shared {
                row_dom = row_dom.with_callback(
                    EventFilter::Hover(HoverEventFilter::DragStart),
                    RefAny::new(RowDrag {
                        position: band.index,
                        shared: shared.clone(),
                    }),
                    on_row_drag_start as usize,
                );
            }
        }
        children.push(row_dom);
    }

    // The overlays: the cursor's outline, the editor, the notice, the bars.
    if let (Some((x, y, w, h)), false) = (cursor_rect, view.is_editing()) {
        let mut p = part(DATA_TABLE_OVERLAY_BASE, &look.cursor);
        p.extend(place(x, y, w, h));
        children.push(
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(CURSOR_CLASS))
                .with_css_props(CssPropertyWithConditionsVec::from_vec(p)),
        );
    }
    let editor_rect = match view.edit {
        DataTableEditTarget::None => None,
        DataTableEditTarget::Filter => filter_rect(&geo, view.edit_column),
        DataTableEditTarget::Cell => view
            .position_of(view.edit_row, table.row_count)
            .into_option()
            .and_then(|pos| cell_rect(&geo, pos, view.edit_column)),
    };
    if let Some((x, y, w, h)) = editor_rect {
        let chars: Vec<char> = view.edit_text.as_str().chars().collect();
        let caret = (view.edit_cursor as usize).min(chars.len());
        let before: String = chars[..caret].iter().collect();
        let after: String = chars[caret..].iter().collect();
        let mut p = part(DATA_TABLE_EDITOR_BASE, &look.editor);
        p.extend(place(x, y, w, h));
        let mut caret_props = look.caret.clone();
        caret_props.push(px_width(1.0));
        caret_props.push(px_height((table.font_size * scale_of(&table) + 2.0).max(8.0)));
        children.push(
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(EDITOR_CLASS))
                .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
                .with_children(DomVec::from_vec(alloc::vec![
                    text_line(AzString::from(before)),
                    Dom::create_div()
                        .with_ids_and_classes(IdOrClassVec::from_const_slice(CARET_CLASS))
                        .with_css_props(CssPropertyWithConditionsVec::from_vec(caret_props)),
                    text_line(AzString::from(after)),
                ])),
        );
    }
    // The notice over the rows, and the hint of a copy that was cut at the table's limit (at the foot of the rows, until the next action).
    let notice = if view.is_sorting() {
        Some(words::sorting(table.row_count))
    } else if geo.shown == 0 {
        Some(words::no_rows(!view.filters.is_empty()))
    } else {
        None
    };
    let hint = (view.copied_of > view.copied_rows).then(|| words::copy_cut(view.copied_rows, view.copied_of));
    let notice_dom = |word: &words::Word, top: f32| -> Dom {
        let mut p = part(DATA_TABLE_OVERLAY_BASE, &look.notice);
        p.push(px_left(8.0));
        p.push(px_top(top));
        word.on(Dom::create_div())
            .with_ids_and_classes(IdOrClassVec::from_const_slice(NOTICE_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(p))
            .with_accessibility_info(AccessibilityInfo {
                is_live_region: true,
                ..AccessibilityInfo::named(word.text.clone(), AccessibilityRole::StaticText)
            })
            .with_child(word.on(text_line(word.text.clone())))
    };
    if let Some(word) = &notice {
        children.push(notice_dom(word, geo.body_top + 6.0));
    }
    if let Some(word) = &hint {
        children.push(notice_dom(word, (geo.body_bottom - row_px(&table) - 4.0).max(geo.body_top)));
    }
    // A scroll bar says where the view is, as a screen reader needs it: the first row (or column) in view among all of them.
    let bar = |b: &ScrollBar, vertical: bool, name: words::Word, value: words::Word| -> Dom {
        let (x, y, w, h) = b.track;
        let mut track = part(DATA_TABLE_OVERLAY_BASE, &look.track);
        track.extend(place(x, y, w, h));
        let mut thumb = part(DATA_TABLE_OVERLAY_BASE, &look.thumb);
        if vertical {
            thumb.extend(place(2.0, b.thumb_start, (w - 4.0).max(1.0), b.thumb_len));
        } else {
            thumb.extend(place(b.thumb_start, 2.0, b.thumb_len, (h - 4.0).max(1.0)));
        }
        value
            .on(Dom::create_div())
            .with_ids_and_classes(IdOrClassVec::from_const_slice(TRACK_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(track))
            .with_accessibility_info(AccessibilityInfo {
                accessibility_value: Some(value.text).into(),
                ..AccessibilityInfo::named(name.text, AccessibilityRole::ScrollBar)
            })
            .with_child(
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(THUMB_CLASS))
                    .with_css_props(CssPropertyWithConditionsVec::from_vec(thumb)),
            )
    };
    if let Some(v) = &geo.vbar {
        children.push(bar(v, true, words::rows_bar(), words::row_of(geo.top, geo.shown)));
    }
    if let Some(h) = &geo.hbar {
        let columns = u32::try_from(columns.len()).unwrap_or(u32::MAX);
        children.push(bar(h, false, words::columns_bar(), words::column_of(geo.left, columns)));
    }

    // The rows' root, the DOM of the table's VirtualView: a column at the box the view really has
    // (set per render), clipped, the containing block of the overlays.
    let mut root = DATA_TABLE_ROWS_BASE.to_vec();
    root.push(px_width(table.viewport_width));
    root.push(px_height(table.viewport_height));
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(ROWS_CLASS))
        .with_css_props(CssPropertyWithConditionsVec::from_vec(root))
        .with_children(DomVec::from_vec(children))
}

// ---- navigation, selection and editing: keys and clicks to the next view ----

/// What every handler of one table build shares: the table (its view,
/// columns and callbacks) and where its rows and columns sit. A drag in
/// progress updates the view here too, so the next move compares against
/// it before the app's rebuild arrives. It is also the table node's
/// dataset: the order job finds the latest view through it.
#[derive(Debug)]
pub(crate) struct TableShared {
    pub table: DataTable,
    pub geo: Geometry,
    /// The app theme the table node was built under: its `VirtualView` renders the rows under it.
    pub theme: AzString,
}

/// A copy of the table and its geometry from a handler's payload.
pub(crate) fn shared_of(data: &mut RefAny) -> Option<(DataTable, Geometry)> {
    let s = data.downcast_ref::<TableShared>()?;
    Some((s.table.clone(), s.geo.clone()))
}

/// Records `view` as the table's view in the payload.
fn store_view(data: &mut RefAny, view: &DataTableView) {
    if let Some(mut s) = data.downcast_mut::<TableShared>() {
        s.table.view = view.clone();
    }
}

/// Hands `event` to the app.
fn fire(table: &DataTable, info: CallbackInfo, event: DataTableEvent) -> Update {
    match table.on_event.as_ref() {
        Some(DataTableOnEvent { refany, callback }) => callback.invoke(refany.clone(), info, event),
        None => Update::DoNothing,
    }
}

/// The rows shown as selection keys, in their order - `None` when every
/// row shows in the app's order (the keys are then the positions).
fn order_keys(view: &DataTableView) -> Option<U64Vec> {
    view.ordered.then(|| {
        U64Vec::from_vec(view.order.as_slice().iter().map(|r| u64::from(*r)).collect())
    })
}

/// The cursor's position among the rows shown.
fn cursor_position(t: &DataTable) -> Option<u32> {
    let row = t.view.cursor_row().into_option()?;
    t.view.position_of(row, t.row_count).into_option()
}

/// The view after a CLICK on the row at `position`: alone, `ctrl` toggles
/// it, `shift` takes the rows from the anchor (both: adds them).
pub(crate) fn click_select(t: &DataTable, view: &DataTableView, position: u32, shift: bool, ctrl: bool) -> DataTableView {
    let mut next = view.clone();
    let Some(row) = view.row_at(position, t.row_count).into_option() else {
        return next;
    };
    match order_keys(view) {
        Some(order) => next.selection.select_in(order, u64::from(row), shift, ctrl),
        None => next.selection.select(u64::from(row), shift, ctrl),
    }
    next
}

/// The view after a KEY moved the cursor to `position`: the row alone,
/// `shift` from the anchor to it, `keep` (Ctrl / Cmd) the cursor alone.
pub(crate) fn key_select(t: &DataTable, view: &DataTableView, position: u32, shift: bool, keep: bool) -> DataTableView {
    let mut next = view.clone();
    let Some(row) = view.row_at(position, t.row_count).into_option() else {
        return next;
    };
    let key = u64::from(row);
    if keep {
        next.selection.focus = azul_css::corety::OptionU64::Some(key);
    } else if shift {
        match order_keys(view) {
            Some(order) => next.selection.extend_in(order, key),
            None => next.selection.extend(key),
        }
    } else {
        next.selection.click(key);
    }
    next
}

/// `view` scrolled so the row at `position` is in view.
pub(crate) fn reveal_row(view: &mut DataTableView, geo: &Geometry, position: u32) {
    let page = geo.page_rows.max(1);
    if position < view.top {
        view.top = position;
    } else if position >= view.top + page {
        view.top = position + 1 - page;
    }
    view.top = view.top.min(geo.max_top);
}

/// `view` scrolled so `column` is wholly in view (a frozen one always is).
pub(crate) fn reveal_column(t: &DataTable, view: &mut DataTableView, geo: &Geometry, column: u32) {
    let frozen = t.frozen_columns;
    if column < frozen {
        return;
    }
    if column < view.left_column.max(frozen) {
        view.left_column = column;
        return;
    }
    let sizes = column_sizes(t);
    let room = (geo.body_width - geo.frozen_width).max(0.0);
    let default_column = default_column_px(t);
    let span = |from: u32| -> f32 { (from..=column).map(|i| size_at(&sizes, i, default_column)).sum() };
    let mut left = view.left_column.max(frozen);
    while left < column && span(left) > room {
        left += 1;
    }
    view.left_column = left.min(geo.max_left.max(frozen));
}

/// The one-line editor's keys: the caret and the deletions. `None` for any
/// other key.
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn line_edit(text: &str, caret: usize, key: VirtualKeyCode) -> Option<(String, usize)> {
    use VirtualKeyCode as K;
    let mut chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let done = |chars: &[char], caret: usize| Some((chars.iter().collect::<String>(), caret));
    match key {
        K::Left => done(&chars, caret.saturating_sub(1)),
        K::Right => done(&chars, (caret + 1).min(chars.len())),
        K::Home => done(&chars, 0),
        K::End => done(&chars, chars.len()),
        K::Back => {
            if caret > 0 {
                chars.remove(caret - 1);
                done(&chars, caret - 1)
            } else {
                done(&chars, 0)
            }
        }
        K::Delete => {
            if caret < chars.len() {
                chars.remove(caret);
            }
            done(&chars, caret)
        }
        _ => None,
    }
}

/// `text` with `inserted` typed at `caret`, and the caret after it (the cell
/// grid's editor types through it too).
pub(crate) fn insert_at(text: &str, caret: usize, inserted: &str) -> (String, usize) {
    let mut chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let new: Vec<char> = inserted.chars().collect();
    let n = new.len();
    for (i, ch) in new.into_iter().enumerate() {
        chars.insert(caret + i, ch);
    }
    (chars.into_iter().collect(), caret + n)
}

/// The view with no edit.
fn without_edit(view: &DataTableView) -> DataTableView {
    let mut v = view.clone();
    v.edit = DataTableEditTarget::None;
    v.edit_text = AzString::from_const_str("");
    v.edit_cursor = 0;
    v
}

/// Whether the cell of app row `row`, `column` may be edited.
fn editable(t: &DataTable, column: u32) -> bool {
    !t.read_only && t.columns.get(column as usize).is_some_and(|c| c.editable)
}

/// An edit of the cell `row` x `column` starting with `text` (the cell's
/// own text, or what was typed over it).
pub(crate) fn start_cell_edit(view: &DataTableView, row: u32, column: u32, text: &str) -> DataTableEvent {
    let mut next = without_edit(view);
    next.edit = DataTableEditTarget::Cell;
    next.edit_row = row;
    next.edit_column = column;
    next.active_column = column;
    next.edit_text = AzString::from(String::from(text));
    next.edit_cursor = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let mut e = DataTableEvent::create(DataTableEventKind::EditStart, next);
    e.cell = DataTableCellRef::create(row, column);
    e
}

/// An edit of `column`'s filter (its text as it is).
pub(crate) fn start_filter_edit(view: &DataTableView, column: u32) -> DataTableEvent {
    let text = view.filter_text(column);
    let mut next = without_edit(view);
    next.edit = DataTableEditTarget::Filter;
    next.edit_column = column;
    next.edit_cursor = u32::try_from(text.as_str().chars().count()).unwrap_or(u32::MAX);
    next.edit_text = text;
    let mut e = DataTableEvent::create(DataTableEventKind::EditStart, next);
    e.index = column;
    e
}

/// A filter edit's text is now `text` (caret at `caret`): the filter
/// follows at once (the order is the caller's to request).
pub(crate) fn filter_typed(t: &DataTable, view: &DataTableView, text: String, caret: usize) -> DataTableEvent {
    let column = view.edit_column;
    let kind = t
        .columns
        .get(column as usize)
        .map_or(DataTableSortKind::Text, |c| c.sort_kind);
    let mut next = view.clone();
    next.edit_cursor = u32::try_from(caret).unwrap_or(u32::MAX);
    next.edit_text = AzString::from(text.clone());
    next.set_filter(column, kind, AzString::from(text));
    let mut e = DataTableEvent::create(DataTableEventKind::Filter, next);
    e.index = column;
    e
}

/// What a key does while nothing is edited. `None`: not the table's key.
#[allow(clippy::too_many_lines)]
pub(crate) fn table_key(
    t: &DataTable,
    geo: &Geometry,
    key: VirtualKeyCode,
    shift: bool,
    ctrl: bool,
) -> Option<DataTableEvent> {
    use VirtualKeyCode as K;
    let view = &t.view;
    let shown = geo.shown;
    let ncols = u32::try_from(t.columns.len()).unwrap_or(0);
    let last = shown.saturating_sub(1);
    let here = cursor_position(t);
    let column = view.active_column.min(ncols.saturating_sub(1));
    let page = geo.page_rows.max(1);

    // A move of the cursor to `position` (and `col`), selecting as the
    // modifiers say (`keep`: the cursor alone), scrolled into view.
    let move_with = |position: u32, col: u32, keep: bool| -> Option<DataTableEvent> {
        if shown == 0 {
            return None;
        }
        let position = position.min(last);
        let mut next = key_select(t, view, position, shift, keep);
        next.active_column = col;
        reveal_row(&mut next, geo, position);
        reveal_column(t, &mut next, geo, col);
        let mut e = DataTableEvent::create(DataTableEventKind::Select, next);
        e.shift = shift;
        e.ctrl = ctrl;
        Some(e)
    };
    let row_move = |delta: i64| -> Option<DataTableEvent> {
        let target = match here {
            Some(p) => (i64::from(p) + delta).clamp(0, i64::from(last)),
            None if delta < 0 => i64::from(last),
            None => 0,
        };
        // Ctrl / Cmd + an arrow moves the cursor alone (the selection stays).
        move_with(u32::try_from(target).unwrap_or(0), column, ctrl && !shift)
    };
    // A move along the row keeps the row selection as it is.
    let column_move = |col: u32| move_with(here.unwrap_or(0), col, true);
    let cursor_cell = || -> Option<DataTableCellRef> {
        let row = view.cursor_row().into_option()?;
        Some(DataTableCellRef::create(row, column))
    };
    // The Menu key / Shift+F10: a context menu for the cursor's cell, at
    // its foot when it is in view.
    let menu_key = || -> Option<DataTableEvent> {
        let cell = cursor_cell()?;
        let mut e = DataTableEvent::create(DataTableEventKind::ContextMenu, view.clone());
        e.cell = cell;
        let band = here.and_then(|p| geo.rows.iter().find(|b| b.index == p));
        let col = geo.columns.iter().find(|c| c.index == column);
        if let (Some(band), Some(col)) = (band, col) {
            e.x = col.start;
            e.y = band.start + band.size;
        }
        Some(e)
    };

    match key {
        K::Up => row_move(-1),
        K::Down => row_move(1),
        K::PageUp => row_move(-i64::from(page)),
        K::PageDown => row_move(i64::from(page)),
        K::Home if ctrl => move_with(0, column, false),
        K::End if ctrl => move_with(last, column, false),
        K::Home => column_move(0),
        K::End => column_move(ncols.saturating_sub(1)),
        K::Left => column_move(column.saturating_sub(1)),
        K::Right => column_move((column + 1).min(ncols.saturating_sub(1))),
        K::A if ctrl => {
            let mut next = view.clone();
            match order_keys(view) {
                Some(order) => next.selection.select_all_in(order),
                None => next.selection.select_all(u64::from(t.row_count)),
            }
            Some(DataTableEvent::create(DataTableEventKind::Select, next))
        }
        // Control+Space (`ctrl` is the Control key itself for this key, see `on_table_key`); and Space alone in a table with
        // boxes (the key of a box).
        K::Space if ctrl || (t.row_checkboxes && !shift) => {
            let mut next = view.clone();
            next.selection.toggle_focused();
            Some(DataTableEvent::create(DataTableEventKind::Select, next))
        }
        K::F if ctrl => {
            let filterable = t.columns.get(column as usize).is_some_and(|c| c.filterable);
            (t.show_filter_row && filterable).then(|| start_filter_edit(view, column))
        }
        K::F2 | K::Return | K::NumpadEnter => {
            let cell = cursor_cell()?;
            if editable(t, cell.column) {
                let text = cell_content(&t.data_source, cell).text;
                Some(start_cell_edit(view, cell.row, cell.column, text.as_str()))
            } else if key == K::F2 {
                None
            } else {
                let mut e = DataTableEvent::create(DataTableEventKind::Activate, view.clone());
                e.cell = cell;
                Some(e)
            }
        }
        K::Apps => menu_key(),
        K::F10 if shift => menu_key(),
        K::Escape if view.drag.kind != DataTableDragKind::None => {
            let mut next = view.clone();
            next.end_drag();
            Some(DataTableEvent::create(DataTableEventKind::Drag, next))
        }
        _ => None,
    }
}

/// What a key does while a filter is edited (the order is the caller's to
/// request after a `Filter` event).
pub(crate) fn filter_edit_key(t: &DataTable, key: VirtualKeyCode) -> Option<DataTableEvent> {
    use VirtualKeyCode as K;
    let view = &t.view;
    match key {
        K::Escape | K::Return | K::NumpadEnter | K::Tab | K::Down => {
            let mut e = DataTableEvent::create(DataTableEventKind::EditCancel, without_edit(view));
            e.index = view.edit_column;
            Some(e)
        }
        _ => {
            let (text, caret) = line_edit(view.edit_text.as_str(), view.edit_cursor as usize, key)?;
            if text == view.edit_text.as_str() {
                let mut next = view.clone();
                next.edit_cursor = u32::try_from(caret).unwrap_or(u32::MAX);
                return Some(DataTableEvent::create(DataTableEventKind::EditText, next));
            }
            Some(filter_typed(t, view, text, caret))
        }
    }
}

/// What a key does while a cell is edited: `Ok(event)` for the caret and
/// the text, `Err(move)` when the edit is to be kept (Enter: 0, Tab: +1,
/// Shift+Tab: -1 columns after it); `None` for other keys.
pub(crate) fn cell_edit_key(
    t: &DataTable,
    key: VirtualKeyCode,
    shift: bool,
) -> Option<Result<DataTableEvent, i32>> {
    use VirtualKeyCode as K;
    let view = &t.view;
    match key {
        K::Escape => {
            let mut e = DataTableEvent::create(DataTableEventKind::EditCancel, without_edit(view));
            e.cell = DataTableCellRef::create(view.edit_row, view.edit_column);
            Some(Ok(e))
        }
        K::Return | K::NumpadEnter => Some(Err(0)),
        K::Tab => Some(Err(if shift { -1 } else { 1 })),
        _ => {
            let (text, caret) = line_edit(view.edit_text.as_str(), view.edit_cursor as usize, key)?;
            let mut next = view.clone();
            next.edit_text = AzString::from(text);
            next.edit_cursor = u32::try_from(caret).unwrap_or(u32::MAX);
            Some(Ok(DataTableEvent::create(DataTableEventKind::EditText, next)))
        }
    }
}

// ---- the order job: the keys in slices on a timer, the sort on a Thread ----

use azul_core::{
    callbacks::TimerCallbackReturn,
    task::{Duration, SystemTimeDiff, TerminateTimer, ThreadId, ThreadReceiver, TimerId},
};

use crate::{
    thread::{Thread, ThreadCallback, ThreadReceiveMsg, ThreadSender, ThreadWriteBackMsg, WriteBackCallback},
    timer::{Timer, TimerCallback, TimerCallbackInfo},
};

/// The rows one timer tick reads the keys of (a few milliseconds of the
/// app's data callback per column).
pub(crate) const JOB_SLICE_ROWS: u32 = 25_000;

/// The view with every row in the app's order for its query (a query
/// that needs no keys: a sort on an unsortable column).
fn in_app_order(mut view: DataTableView) -> DataTableView {
    view.order = U32Vec::from_const_slice(&[]);
    view.ordered = false;
    view.order_serial = view.query_serial;
    view
}

/// Brings `view`'s order up to its query: at once for a table of at most
/// [`DATA_TABLE_SYNC_ROWS`] rows, else by starting the job (the view then
/// stays "sorting" until `OrderReady`). A view that waits for nothing is
/// returned as it is.
pub(crate) fn requery(t: &DataTable, view: DataTableView, info: &mut CallbackInfo) -> DataTableView {
    if !view.is_sorting() {
        return view;
    }
    if t.row_count <= DATA_TABLE_SYNC_ROWS {
        return order_at_once(t, view);
    }
    let plan = plan_of(&view, t.columns.as_slice());
    if plan.is_empty() {
        return in_app_order(view);
    }
    start_order_job(t, &view, plan, info);
    view
}

/// `view` with the order of its query over `t`'s rows, made here and now
/// (a query that needs no keys - a sort on an unsortable column - keeps
/// every row in the app's order): what a small table's handlers and its
/// build do.
pub(crate) fn order_at_once(t: &DataTable, view: DataTableView) -> DataTableView {
    let plan = plan_of(&view, t.columns.as_slice());
    if plan.is_empty() {
        in_app_order(view)
    } else {
        order_now(t, view, &plan)
    }
}

/// The order of `view`'s query, computed here and now.
pub(crate) fn order_now(t: &DataTable, view: DataTableView, plan: &QueryPlan) -> DataTableView {
    let mut keys = Vec::new();
    read_keys(&t.data_source, plan, &mut keys, 0, t.row_count);
    let order = compute_order(t.row_count, plan, &keys);
    let serial = view.query_serial;
    view.with_order(serial, order)
}

impl DataTable {
    /// Starts asynchronous sorting and filtering against `self.view` and delivers the result as an `OrderReady` event.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    pub fn start_query(&self, info: &mut CallbackInfo) {
        if !self.view.is_sorting() {
            return;
        }
        let plan = plan_of(&self.view, self.columns.as_slice());
        start_order_job(self, &self.view, plan, info);
    }
}

/// The job's state on the UI thread: the keys read so far.
struct OrderJob {
    /// The table as the query found it (columns, data source, row count,
    /// id); its view is not used - the latest one is looked up.
    table: DataTable,
    /// The query the job orders for.
    serial: u32,
    plan: QueryPlan,
    keys: Vec<ColumnKeys>,
    /// The next row to read.
    next_row: u32,
}

/// What the sorting Thread is handed: plain keys, no callbacks.
struct SortInit {
    row_count: u32,
    plan: QueryPlan,
    keys: Vec<ColumnKeys>,
}

/// What the Thread hands back.
struct SortDone {
    order: Option<Vec<u32>>,
}

/// Which table the write-back is for.
struct OrderReply {
    id: AzString,
    serial: u32,
}

/// Starts the job for `view`'s query: a timer reads the keys in slices,
/// then a Thread sorts them.
fn start_order_job(t: &DataTable, view: &DataTableView, plan: QueryPlan, info: &mut CallbackInfo) {
    let mut table = t.clone();
    table.view = DataTableView::create();
    let job = OrderJob {
        table,
        serial: view.query_serial,
        plan,
        keys: Vec::new(),
        next_row: 0,
    };
    let timer = Timer::create(
        RefAny::new(job),
        TimerCallback::create(order_job_tick),
        info.get_system_time_fn(),
    );
    info.add_timer(TimerId::unique(), timer);
}

/// The table node named `id` in the window: its handler payload (the
/// latest table and geometry).
fn latest_shared(info: &mut CallbackInfo, id: &AzString) -> Option<RefAny> {
    let node = info.get_node_id_by_marker(id.clone())?;
    info.get_dataset(node)
}

/// One tick: give up when a newer query took over, else read one slice of
/// keys; with every key read, hand them to the sorting Thread.
extern "C" fn order_job_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((id, serial)) = data.downcast_ref::<OrderJob>().map(|j| (j.table.id.clone(), j.serial)) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    if let Some(mut latest) = latest_shared(info.get_callback_info_mut(), &id) {
        let superseded = latest
            .downcast_ref::<TableShared>()
            .is_some_and(|s| s.table.view.query_serial != serial);
        if superseded {
            return TimerCallbackReturn::terminate_unchanged();
        }
    }
    let init = {
        let Some(mut job) = data.downcast_mut::<OrderJob>() else {
            return TimerCallbackReturn::terminate_unchanged();
        };
        let job = &mut *job;
        let rows = job.table.row_count;
        let to = job.next_row.saturating_add(JOB_SLICE_ROWS).min(rows);
        read_keys(&job.table.data_source, &job.plan, &mut job.keys, job.next_row, to);
        job.next_row = to;
        if to < rows {
            return TimerCallbackReturn::continue_unchanged();
        }
        SortInit {
            row_count: rows,
            plan: core::mem::take(&mut job.plan),
            keys: core::mem::take(&mut job.keys),
        }
    };
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(init),
            RefAny::new(OrderReply { id, serial }),
            ThreadCallback::new(sort_worker),
        ),
    );
    TimerCallbackReturn::terminate_unchanged()
}

/// The Thread: filters and sorts the keys, sends the order back.
extern "C" fn sort_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(order) = init
        .downcast_ref::<SortInit>()
        .map(|i| compute_order(i.row_count, &i.plan, &i.keys))
    else {
        return;
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::new(
        WriteBackCallback::new(order_ready),
        RefAny::new(SortDone { order: Some(order) }),
    )));
}

/// Back on the UI thread: the order goes into the LATEST view (a scroll or
/// a selection made while sorting stays), unless a newer query took over.
extern "C" fn order_ready(mut reply: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(order) = msg.downcast_mut::<SortDone>().and_then(|mut d| d.order.take()) else {
        return Update::DoNothing;
    };
    let Some((id, serial)) = reply.downcast_ref::<OrderReply>().map(|r| (r.id.clone(), r.serial)) else {
        return Update::DoNothing;
    };
    let Some(mut latest) = latest_shared(&mut info, &id) else {
        return Update::DoNothing;
    };
    let Some((table, _)) = shared_of(&mut latest) else {
        return Update::DoNothing;
    };
    if table.view.query_serial != serial {
        return Update::DoNothing;
    }
    let view = table.view.clone().with_order(serial, order);
    store_view(&mut latest, &view);
    fire(&table, info, DataTableEvent::create(DataTableEventKind::OrderReady, view))
}

// ---- the pointer: presses, drags, the wheel (the pure halves) ----

/// The row position nearest to `y` in view (a drag that left the table
/// keeps a target). Only the rows that lie wholly in view count: a drag never targets the part of a row that is cut off, it scrolls
/// to it instead ([`autoscroll_step`]).
pub(crate) fn nearest_row(geo: &Geometry, y: f32) -> Option<u32> {
    let whole = geo.rows.get(..geo.rows.len().min(geo.page_rows.max(1) as usize))?;
    let first = whole.first()?;
    if y < first.start {
        return Some(first.index);
    }
    Some(
        whole
            .iter()
            .rev()
            .find(|b| y >= b.start)
            .map_or(first.index, |b| b.index),
    )
}

/// The view scrolled by `rows` rows and `columns` columns (kept in range).
pub(crate) fn scroll_by(t: &DataTable, geo: &Geometry, rows: i64, columns: i64) -> DataTableView {
    let mut next = t.view.clone();
    let top = (i64::from(geo.top) + rows).clamp(0, i64::from(geo.max_top));
    next.top = u32::try_from(top).unwrap_or(0);
    let frozen = i64::from(t.frozen_columns.min(geo.max_left));
    let left = (i64::from(geo.left) + columns).clamp(frozen, i64::from(geo.max_left).max(frozen));
    next.left_column = u32::try_from(left).unwrap_or(0);
    next
}

/// What a press on `hit` does (the pure half of the handler); `window_px`
/// is the pointer's window position (a drag measures from it).
#[allow(clippy::cast_precision_loss)]
pub(crate) fn press(
    t: &DataTable,
    geo: &Geometry,
    hit: Hit,
    shift: bool,
    ctrl: bool,
    window_px: (f32, f32),
) -> Option<DataTableEvent> {
    let view = &t.view;
    let column_of = |c: u32| t.columns.get(c as usize);
    match hit {
        Hit::Header(c) => {
            if !column_of(c).is_some_and(|x| x.sortable) {
                return None;
            }
            let mut next = view.clone();
            next.click_sort(c, shift);
            let mut e = DataTableEvent::create(DataTableEventKind::Sort, next);
            e.index = c;
            e.shift = shift;
            Some(e)
        }
        Hit::HeaderEdge(c) => {
            let width = size_at(&column_sizes(t), c, default_column_px(t));
            let mut next = view.clone();
            next.drag = DataTableDrag {
                start_px: window_px.0,
                start_size: width,
                size: width,
                column: c,
                kind: DataTableDragKind::ResizeColumn,
            };
            Some(DataTableEvent::create(DataTableEventKind::Drag, next))
        }
        Hit::Filter(c) => {
            if !(t.show_filter_row && column_of(c).is_some_and(|x| x.filterable)) {
                return None;
            }
            Some(start_filter_edit(view, c))
        }
        Hit::Cell(position, c) => {
            // Rows that drag out: a press on a selected row keeps the
            // selection (the whole of it may be dragged out), and a drag
            // never extends the selection.
            let row = view.row_at(position, t.row_count).into_option();
            let on_selected = t.rows_draggable
                && !shift
                && !ctrl
                && row.is_some_and(|r| view.selection.contains(u64::from(r)));
            let mut next = if on_selected {
                let mut kept = view.clone();
                kept.selection.focus = azul_css::corety::OptionU64::Some(u64::from(row.unwrap_or(0)));
                kept
            } else {
                click_select(t, view, position, shift, ctrl)
            };
            next.active_column = c;
            reveal_column(t, &mut next, geo, c);
            next.end_drag();
            if let Some(row) = row {
                if on_selected {
                    next.drag = DataTableDrag {
                        column: row,
                        kind: DataTableDragKind::Pending,
                        ..DataTableDrag::default()
                    };
                } else if !t.rows_draggable {
                    // The range grows from the press's anchor (a Shift press keeps the anchor of the rows before it), as an app ROW:
                    // the order may change while the pointer is down. Ctrl / Cmd keeps the rows selected before the press.
                    let origin = next.selection.anchor.into_option().and_then(|a| u32::try_from(a).ok()).unwrap_or(row);
                    next.drag = DataTableDrag {
                        column: origin,
                        kind: DataTableDragKind::Select,
                        ..DataTableDrag::default()
                    };
                    if ctrl {
                        next.drag_base = view.selection.keys.clone();
                    }
                }
            }
            let mut e = DataTableEvent::create(DataTableEventKind::Select, next);
            e.shift = shift;
            e.ctrl = ctrl;
            Some(e)
        }
        Hit::Check(position) => check_press(t, position, shift, ctrl),
        Hit::RowsTrack(after) => {
            let page = i64::from(geo.page_rows.max(1));
            let next = scroll_by(t, geo, if after { page } else { -page }, 0);
            Some(DataTableEvent::create(DataTableEventKind::Scroll, next))
        }
        Hit::ColumnsTrack(after) => {
            let page = i64::from(geo.page_columns.max(1));
            let next = scroll_by(t, geo, 0, if after { page } else { -page });
            Some(DataTableEvent::create(DataTableEventKind::Scroll, next))
        }
        Hit::RowsThumb | Hit::ColumnsThumb => {
            let rows = hit == Hit::RowsThumb;
            let mut next = view.clone();
            next.drag = DataTableDrag {
                start_px: if rows { window_px.1 } else { window_px.0 },
                start_size: if rows { geo.top as f32 } else { geo.left as f32 },
                size: 0.0,
                column: 0,
                kind: if rows {
                    DataTableDragKind::ScrollRows
                } else {
                    DataTableDragKind::ScrollColumns
                },
            };
            Some(DataTableEvent::create(DataTableEventKind::Drag, next))
        }
        Hit::HeaderCheck => header_check_press(t),
        Hit::Nothing => None,
    }
}

/// What a click on the box of the row shown at `position` does (the pure half): the row goes in or out of the selection, the others
/// stay, and the row is the anchor and the cursor. Shift adds the rows from the anchor to it. Ctrl / Cmd does what a plain click does.
/// No drag starts, and the cursor's column stays where it is: the column of boxes is no cell of the cursor.
pub(crate) fn check_press(t: &DataTable, position: u32, shift: bool, ctrl: bool) -> Option<DataTableEvent> {
    let view = &t.view;
    let key = u64::from(view.row_at(position, t.row_count).into_option()?);
    let mut next = view.clone();
    next.end_drag();
    if shift {
        match order_keys(view) {
            Some(order) => next.selection.add_range_in(order, key),
            None => next.selection.add_range(key),
        }
    } else {
        next.selection.toggle(key);
    }
    let mut e = DataTableEvent::create(DataTableEventKind::Select, next);
    e.shift = shift;
    e.ctrl = ctrl;
    Some(e)
}

/// What the box of the header says of the rows shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckState {
    /// None of the rows shown is selected.
    Unticked,
    /// Some of them are.
    Partly,
    /// Every one is.
    Ticked,
}

/// The state of the header's box over the rows SHOWN (a filter's rows, not the app's). The selection is inside the rows shown (`with_order`
/// keeps only those), so the count is the length of the selection; with no order (every row shown) it is the keys below `row_count`, found by
/// a binary search because the keys are ascending. No row is touched: this is as cheap at 500,000 rows as at 5. While the rows are sorted the
/// order shown is the previous one, and so is the state.
pub(crate) fn header_check_state(t: &DataTable) -> CheckState {
    let view = &t.view;
    let shown = view.shown_count(t.row_count);
    let keys = view.selection.keys.as_slice();
    let selected = if view.ordered {
        keys.len()
    } else {
        keys.partition_point(|k| *k < u64::from(t.row_count))
    };
    if selected == 0 || shown == 0 {
        CheckState::Unticked
    } else if selected >= shown as usize {
        CheckState::Ticked
    } else {
        CheckState::Partly
    }
}

/// What a click on the box of the header does (the pure half): none or some of the rows shown ticked, every row shown becomes the
/// selection; every row ticked, the selection is empty. The anchor and the cursor stay where they are (`clear` and `select_all` leave
/// them). A table that shows no row does nothing.
pub(crate) fn header_check_press(t: &DataTable) -> Option<DataTableEvent> {
    let view = &t.view;
    if view.shown_count(t.row_count) == 0 {
        return None;
    }
    let mut next = view.clone();
    next.end_drag();
    match header_check_state(t) {
        CheckState::Ticked => next.selection.clear(),
        CheckState::Unticked | CheckState::Partly => match order_keys(view) {
            Some(order) => next.selection.select_all_in(order),
            None => next.selection.select_all(u64::from(t.row_count)),
        },
    }
    Some(DataTableEvent::create(DataTableEventKind::Select, next))
}

/// What a pointer move during a drag does (the pure half): `row` is the
/// row position under the pointer, `window_px` its window position.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
pub(crate) fn drag_move(
    t: &DataTable,
    geo: &Geometry,
    row: Option<u32>,
    window_px: (f32, f32),
) -> Option<DataTableEvent> {
    let view = &t.view;
    let drag = view.drag;
    match drag.kind {
        // A pending press that moves is the engine's drag out (DragStart).
        DataTableDragKind::None | DataTableDragKind::Pending => None,
        DataTableDragKind::ResizeColumn => {
            let size = (drag.start_size + (window_px.0 - drag.start_px)).max(MIN_COLUMN_PX);
            if !size.is_finite() || (size - drag.size).abs() < 0.5 {
                return None;
            }
            let mut next = view.clone();
            next.drag.size = size;
            Some(DataTableEvent::create(DataTableEventKind::Drag, next))
        }
        DataTableDragKind::ScrollRows => {
            let bar = geo.vbar?;
            let travel = bar.track.3 - bar.thumb_len;
            if travel <= 0.0 || geo.max_top == 0 {
                return None;
            }
            let moved = (window_px.1 - drag.start_px) * geo.max_top as f32 / travel;
            let top = (drag.start_size + moved).round().clamp(0.0, geo.max_top as f32) as u32;
            if top == view.top {
                return None;
            }
            let mut next = view.clone();
            next.top = top;
            Some(DataTableEvent::create(DataTableEventKind::Scroll, next))
        }
        DataTableDragKind::ScrollColumns => {
            let bar = geo.hbar?;
            let travel = bar.track.2 - bar.thumb_len;
            let frozen = t.frozen_columns.min(geo.max_left);
            let span = geo.max_left.saturating_sub(frozen);
            if travel <= 0.0 || span == 0 {
                return None;
            }
            let moved = (window_px.0 - drag.start_px) * span as f32 / travel;
            let left = (drag.start_size + moved)
                .round()
                .clamp(frozen as f32, geo.max_left as f32) as u32;
            if left == view.left_column {
                return None;
            }
            let mut next = view.clone();
            next.left_column = left;
            Some(DataTableEvent::create(DataTableEventKind::Scroll, next))
        }
        DataTableDragKind::Select => {
            let position = row?;
            let target = view.row_at(position, t.row_count).into_option()?;
            if view.cursor_row().into_option() == Some(target) {
                return None;
            }
            Some(DataTableEvent::create(DataTableEventKind::Select, drag_select_to(t, position)?))
        }
    }
}

/// What the release of a drag does (the pure half): a resize keeps the
/// width in the view.
pub(crate) fn drag_end(t: &DataTable) -> Option<DataTableEvent> {
    let view = &t.view;
    let drag = view.drag;
    let mut next = view.clone();
    next.end_drag();
    match drag.kind {
        DataTableDragKind::None => None,
        DataTableDragKind::ResizeColumn => Some(resized(next, drag.column, drag.size)),
        DataTableDragKind::Pending => {
            // The pressed row alone: `column` is its app row, whatever the order is by now.
            next.selection.click(u64::from(drag.column));
            let mut e = DataTableEvent::create(DataTableEventKind::Select, next);
            e.index = drag.column;
            Some(e)
        }
        _ => Some(DataTableEvent::create(DataTableEventKind::Drag, next)),
    }
}

/// The view with the rows from the drag's origin to the row shown at `position` selected: that range alone, or added to the rows that
/// were selected before the press when Ctrl / Cmd was held at it. The origin is an app row, so a sort or a filter that arrived while
/// the pointer was down moves the range with the rows, not with the positions. An origin the filters hide leaves the row at `position`
/// alone. `None` when no row is shown at `position`.
pub(crate) fn drag_select_to(t: &DataTable, position: u32) -> Option<DataTableView> {
    let view = &t.view;
    let target = u64::from(view.row_at(position, t.row_count).into_option()?);
    let origin = view.drag.column;
    let origin_shown = view.position_of(origin, t.row_count).is_some();
    let mut next = view.clone();
    next.selection.anchor = azul_css::corety::OptionU64::Some(if origin_shown { u64::from(origin) } else { target });
    let order = order_keys(view);
    if view.drag_base.is_empty() {
        match order {
            Some(order) => next.selection.extend_in(order, target),
            None => next.selection.extend(target),
        }
    } else {
        next.selection.keys = view.drag_base.clone();
        match order {
            Some(order) => next.selection.add_range_in(order, target),
            None => next.selection.add_range(target),
        }
    }
    Some(next)
}

/// The most rows one tick of the drag's autoscroll moves.
pub(crate) const DRAG_SCROLL_MAX_ROWS: u32 = 64;

/// How many rows a tick scrolls when the pointer is `past` px beyond the body's edge: one, and one more for each whole row the pointer
/// is away from it, at most [`DRAG_SCROLL_MAX_ROWS`].
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
pub(crate) fn drag_scroll_rows(past: f32, row_height: f32) -> u32 {
    if !past.is_finite() || !row_height.is_finite() || row_height <= 0.0 {
        return 1;
    }
    let more = (past / row_height).floor().clamp(0.0, DRAG_SCROLL_MAX_ROWS as f32) as u32;
    (1 + more).min(DRAG_SCROLL_MAX_ROWS)
}

/// What one tick of the autoscroll does while a Select drag has the pointer at `y` px under the table's top edge (it may be above or
/// below the table): outside the rows' body the view scrolls by [`drag_scroll_rows`] rows and the selection reaches the first (above) or
/// the last whole (below) row in view, though the pointer stands still. `None` while the pointer is over the body, or when nothing
/// changes any more (the view is at the first or the last row and the selection already reaches it).
#[allow(clippy::cast_precision_loss)]
pub(crate) fn autoscroll_step(t: &DataTable, y: f32) -> Option<DataTableEvent> {
    let view = &t.view;
    if view.drag.kind != DataTableDragKind::Select || !y.is_finite() {
        return None;
    }
    let geo = geometry(t);
    if geo.shown == 0 {
        return None;
    }
    let row_h = row_px(t);
    // The body ends under the last row that lies wholly in it: the part of a row that is cut off counts as outside.
    let last_whole_end = geo.body_top + geo.page_rows as f32 * row_h;
    let (down, past) = if y > last_whole_end {
        (true, y - last_whole_end)
    } else if y < geo.body_top {
        (false, geo.body_top - y)
    } else {
        return None;
    };
    let rows = i64::from(drag_scroll_rows(past, row_h));
    let top = (i64::from(geo.top) + if down { rows } else { -rows }).clamp(0, i64::from(geo.max_top));
    let top = u32::try_from(top).unwrap_or(0);
    let target = if down {
        (top + geo.page_rows.max(1) - 1).min(geo.shown - 1)
    } else {
        top
    };
    let mut next = drag_select_to(t, target)?;
    next.top = top;
    (next != *view).then(|| DataTableEvent::create(DataTableEventKind::Select, next))
}

/// The `ResizeColumn` event that leaves column `column` `size` px wide in
/// `next` (the view kept the width; a resize drag's release and an edge's
/// double-click).
fn resized(mut next: DataTableView, column: u32, size: f32) -> DataTableEvent {
    let mut widths: Vec<CellGridSize> = next
        .widths
        .as_slice()
        .iter()
        .copied()
        .filter(|w| w.index != column)
        .collect();
    widths.push(CellGridSize::create(column, size));
    next.widths = CellGridSizeVec::from_vec(widths);
    let mut e = DataTableEvent::create(DataTableEventKind::ResizeColumn, next);
    e.index = column;
    e.size = size;
    e
}

/// The width that fits column `column` to its widest text IN VIEW - its
/// header (with a sorted column's arrow) and its cells in the rows shown -
/// reckoned as the cell grid's auto-fit is ([`crate::widgets::cell_grid::SPILL_EM`]
/// of the font size per character: the table is built before its text is
/// measured), plus the cell's padding; never under [`MIN_COLUMN_PX`].
#[allow(clippy::cast_precision_loss)] // a text's length in characters
pub(crate) fn fit_width(t: &DataTable, geo: &Geometry, column: u32) -> f32 {
    let title = t.columns.get(column as usize).map_or("", |c| c.title.as_str());
    let header_chars = title.chars().count()
        + header_extra_chars(t.view.sort_of(column), t.view.sort.len());
    let widest = geo
        .rows
        .iter()
        .filter_map(|b| t.view.row_at(b.index, t.row_count).into_option())
        .map(|row| {
            cell_content(&t.data_source, DataTableCellRef::create(row, column))
                .text
                .as_str()
                .chars()
                .count()
        })
        .chain(core::iter::once(header_chars))
        .max()
        .unwrap_or(0);
    // the text is drawn `scale_of(t)` times as big, its padding is not
    (widest as f32 * font_px(t) * scale_of(t) * crate::widgets::cell_grid::SPILL_EM + 2.0 * CELL_PADDING_X as f32)
        .max(MIN_COLUMN_PX)
}

/// What a double-click on `hit` does: on a column's edge fit the column to
/// its widest text in view (Excel, Explorer); edit an editable cell, open
/// the row of any other.
pub(crate) fn double_click(t: &DataTable, hit: Hit) -> Option<DataTableEvent> {
    if let Hit::HeaderEdge(column) = hit {
        let size = fit_width(t, &geometry(t), column);
        let mut next = t.view.clone();
        // The first click of the two grabbed the edge: no drag stays.
        next.end_drag();
        return Some(resized(next, column, size));
    }
    let Hit::Cell(position, column) = hit else {
        return None;
    };
    let row = t.view.row_at(position, t.row_count).into_option()?;
    let cell = DataTableCellRef::create(row, column);
    if editable(t, column) {
        let text = cell_content(&t.data_source, cell).text;
        return Some(start_cell_edit(&without_edit(&t.view), row, column, text.as_str()));
    }
    let mut e = DataTableEvent::create(DataTableEventKind::Activate, t.view.clone());
    e.cell = cell;
    Some(e)
}

/// The most rows a copy puts on the clipboard unless the app says otherwise ([`DataTable::set_copy_rows`]).
pub(crate) const DATA_TABLE_COPY_ROWS: u32 = 50_000;
/// The most rows [`DataTable::set_copy_rows`] takes: twice the table's yardstick of 500,000 rows. A bigger copy is the app's own export.
pub(crate) const DATA_TABLE_COPY_ROWS_MAX: u32 = 1_000_000;

/// How many rows a copy of `t` takes at most: the table's own limit, in range.
pub(crate) const fn copy_limit(t: &DataTable) -> usize {
    let rows = if t.copy_rows == 0 {
        DATA_TABLE_COPY_ROWS
    } else if t.copy_rows > DATA_TABLE_COPY_ROWS_MAX {
        DATA_TABLE_COPY_ROWS_MAX
    } else {
        t.copy_rows
    };
    rows as usize
}

/// What a copy puts on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Copied {
    /// The titles, then the rows copied in the order they show. Empty when there is no row to copy.
    pub rows: Vec<Vec<String>>,
    /// How many rows were selected: the cursor's row when nothing is, else every selected row that is shown.
    pub selected: usize,
}

impl Copied {
    /// How many rows were copied (the titles are no row).
    pub(crate) const fn copied(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }
}

/// What a copy puts on the clipboard: the titles, then the selected rows in the order they show (the cursor's row when nothing is
/// selected), at most [`copy_limit`] of them; `selected` counts them all.
pub(crate) fn copied_rows(t: &DataTable) -> Copied {
    let view = &t.view;
    let limit = copy_limit(t);
    let (picked, selected): (Vec<u32>, usize) = if view.selection.is_empty() {
        let row: Vec<u32> = view.cursor_row().into_option().into_iter().collect();
        let count = row.len();
        (row, count)
    } else {
        let shown = view.selected_rows_shown(t.row_count);
        let picked: Vec<u32> = shown.as_slice().iter().copied().take(limit).collect();
        (picked, shown.len())
    };
    if picked.is_empty() {
        return Copied { rows: Vec::new(), selected };
    }
    let ncols = u32::try_from(t.columns.len()).unwrap_or(0);
    let mut rows = Vec::with_capacity(picked.len() + 1);
    rows.push(
        t.columns
            .as_slice()
            .iter()
            .map(|c| String::from(c.title.as_str()))
            .collect(),
    );
    for r in picked {
        rows.push(
            (0..ncols)
                .map(|c| String::from(cell_content(&t.data_source, DataTableCellRef::create(r, c)).text.as_str()))
                .collect(),
        );
    }
    Copied { rows, selected }
}

/// The `Copy` event of a copy that put `copied` on the clipboard as the text `tsv`: how many rows went and how many were selected.
/// A copy that was cut leaves the note the table shows in the view.
pub(crate) fn copy_event(t: &DataTable, copied: &Copied, tsv: String) -> DataTableEvent {
    let done = copied.copied();
    let mut next = t.view.clone();
    next.forget_cut_copy();
    if copied.selected > done {
        next.copied_rows = u32::try_from(done).unwrap_or(u32::MAX);
        next.copied_of = u32::try_from(copied.selected).unwrap_or(u32::MAX);
    }
    let mut e = DataTableEvent::create(DataTableEventKind::Copy, next);
    e.text = AzString::from(tsv);
    e.index = u32::try_from(done).unwrap_or(u32::MAX);
    e.total = u32::try_from(copied.selected).unwrap_or(u32::MAX);
    e
}

// ---- the handlers: one set on the table node, the table hit-tests itself ----

/// The table node's handlers.
pub(crate) fn table_callbacks(shared: &RefAny) -> Vec<CoreCallbackData> {
    alloc::vec![
        CoreCallbackData::create(
            EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
            shared.clone(),
            on_table_key as usize
        ),
        CoreCallbackData::create(
            EventFilter::Focus(FocusEventFilter::TextInput),
            shared.clone(),
            on_table_text as usize
        ),
        CoreCallbackData::create(EventFilter::Focus(FocusEventFilter::Copy), shared.clone(), on_table_copy as usize),
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::LeftMouseDown),
            shared.clone(),
            on_table_mouse_down as usize
        ),
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::MouseMove),
            shared.clone(),
            on_table_mouse_move as usize
        ),
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::MouseUp),
            shared.clone(),
            on_table_mouse_up as usize
        ),
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::DoubleClick),
            shared.clone(),
            on_table_double_click as usize
        ),
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::Scroll),
            shared.clone(),
            on_table_wheel as usize
        ),
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::RightMouseUp),
            shared.clone(),
            on_table_right_up as usize
        ),
        // a finger has no right button: a touch held on a row asks for the same menu
        CoreCallbackData::create(
            EventFilter::Hover(HoverEventFilter::LongPress),
            shared.clone(),
            on_table_long_press as usize
        ),
    ]
}

/// Gives a `ContextMenu` event of the keyboard its place in the window: where the table's corner is in it, and the cell's foot in the
/// table. A table that is not found in the window leaves the place the table's own.
fn place_in_window(info: &mut CallbackInfo, id: &AzString, event: &mut DataTableEvent) {
    let node = info.get_node_id_by_marker(id.clone());
    let origin = node.and_then(|n| info.get_node_position(n));
    let (ox, oy) = origin.map_or((0.0, 0.0), |p| (p.x, p.y));
    event.window_x = ox + event.x;
    event.window_y = oy + event.y;
}

/// A right click: the row under the pointer joins the selection as a left click with the same keys would (a row that is selected
/// keeps the whole selection), then the app shows its menu at the pointer.
extern "C" fn on_table_right_up(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((t, geo)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some((x, y)) = crate::widgets::cell_grid::cursor_in(&info) else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let (shift, ctrl) = (ks.shift_down(), ks.primary_down());
    let window = info.get_cursor_position().map_or((x, y), |p| (p.x, p.y));
    let Some(event) = context_menu_at(&t, hit_test(&geo, x, y), (x, y), window, shift, ctrl) else {
        return Update::DoNothing;
    };
    deliver(&mut data, &t, info, event)
}

/// A long press (a finger held on a row): the same as a right click - the row under the finger
/// joins the selection, then the app shows its menu (a phone's quick-action sheet).
extern "C" fn on_table_long_press(data: RefAny, info: CallbackInfo) -> Update {
    on_table_right_up(data, info)
}

/// A row's drag payload: where it is shown, and the table's shared data ([`TableShared`]) - the rows are the DOM of the table's
/// `VirtualView`, so the table node is no parent of a row to read it from.
struct RowDrag {
    position: u32,
    shared: RefAny,
}

/// What the node of a box carries: which box, and the table's shared data ([`TableShared`]) - the rows are the DOM of the table's
/// `VirtualView`, so the table node is no parent of a box to read it from.
struct CheckClick {
    hit: Hit,
    shared: RefAny,
}

/// A click on a box (`Hit::Check` or `Hit::HeaderCheck`): what a click of the pointer, a tap and a screen reader's default action
/// all end in. The pure half ([`press`]) decides; Shift and Ctrl / Cmd are the keys the window holds.
extern "C" fn on_check_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((hit, mut shared)) = data
        .downcast_ref::<CheckClick>()
        .map(|d| (d.hit, d.shared.clone()))
    else {
        return Update::DoNothing;
    };
    let Some((t, geo)) = shared_of(&mut shared) else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let (shift, ctrl) = (ks.shift_down(), ks.primary_down());
    let Some(event) = press(&t, &geo, hit, shift, ctrl, (0.0, 0.0)) else {
        return Update::DoNothing;
    };
    deliver(&mut shared, &t, info, event)
}

/// Whether a drag now at `x` (px from the table's left edge) that has travelled `dx` sideways since the press began in the column of
/// boxes: the pointer was pressed where it is now, less the way it went.
pub(crate) fn drag_began_in_boxes(geo: &Geometry, x: f32, dx: f32) -> bool {
    geo.check_width > 0.0 && x - dx < geo.check_width
}

/// A drag out of a row: the selected rows go on the drag
/// ([`DATA_TABLE_DRAG_MIME`]) and the app hears `DragStart` to add its own
/// payload. The table's state is the shared data the row carries.
extern "C" fn on_row_drag_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((position, mut shared)) = data
        .downcast_ref::<RowDrag>()
        .map(|d| (d.position, d.shared.clone()))
    else {
        return Update::DoNothing;
    };
    let Some((t, geo)) = shared_of(&mut shared) else {
        return Update::DoNothing;
    };
    // A drag that began on a box takes no row out: the box is a click, not a handle.
    if geo.check_width > 0.0 {
        let now = crate::widgets::cell_grid::cursor_in(&info).map(|(x, _)| x);
        let travelled = info.get_drag_delta().into_option().map_or(0.0, |d| d.dx);
        if now.is_some_and(|x| drag_began_in_boxes(&geo, x, travelled)) {
            info.prevent_default();
            return Update::DoNothing;
        }
    }
    let Some(event) = drag_out(&t, position) else {
        return Update::DoNothing;
    };
    info.set_drag_data(
        AzString::from_const_str(DATA_TABLE_DRAG_MIME),
        event.text.as_str().as_bytes().to_vec(),
    );
    deliver(&mut shared, &t, info, event)
}

/// Hands `event` to the app; a new sort or filter first brings its order
/// along (at once, or by starting the job).
fn deliver(data: &mut RefAny, t: &DataTable, mut info: CallbackInfo, mut event: DataTableEvent) -> Update {
    // The note of a cut copy lasts until the next action of the table.
    if event.kind != DataTableEventKind::Copy {
        event.view.forget_cut_copy();
    }
    if event.kind == DataTableEventKind::Filter {
        let language = info.get_layout_window().active_language();
        let locale = crate::widgets::money_input::MoneyLocale::from_tag(language.id);
        let mark = if locale.decimal_separator == ',' as u32 { ',' } else { '.' };
        event.view.read_number_filters_with(t.columns.as_slice(), mark);
    }
    if event.view.is_sorting()
        && matches!(event.kind, DataTableEventKind::Sort | DataTableEventKind::Filter)
    {
        let view = core::mem::take(&mut event.view);
        event.view = requery(t, view, &mut info);
    }
    store_view(data, &event.view);
    fire(t, info, event)
}

/// Keeps the cell edit (the app's `on_edit` decides), then moves `step`
/// columns (Tab); a refused edit stays open and the app hears why.
fn commit_edit(data: &mut RefAny, t: &DataTable, geo: &Geometry, info: CallbackInfo, step: i32) -> Update {
    let view = &t.view;
    let cell = DataTableCellRef::create(view.edit_row, view.edit_column);
    let text = view.edit_text.clone();
    let verdict = match t.on_edit.as_ref() {
        Some(DataTableOnEdit { refany, callback }) => callback.invoke(
            refany.clone(),
            info,
            DataTableEdit {
                text: text.clone(),
                cell,
            },
        ),
        None => DataTableEditResult::create_accepted(),
    };
    if !verdict.accepted {
        let mut e = DataTableEvent::create(DataTableEventKind::EditRefused, view.clone());
        e.text = verdict.message;
        e.cell = cell;
        store_view(data, &e.view);
        return fire(t, info, e);
    }
    let mut next = without_edit(view);
    next.forget_cut_copy();
    if step != 0 {
        let last = i64::try_from(t.columns.len()).unwrap_or(1).saturating_sub(1).max(0);
        let column = (i64::from(view.edit_column) + i64::from(step)).clamp(0, last);
        next.active_column = u32::try_from(column).unwrap_or(0);
        let active = next.active_column;
        reveal_column(t, &mut next, geo, active);
    }
    let mut e = DataTableEvent::create(DataTableEventKind::EditCommit, next);
    e.text = text;
    e.cell = cell;
    store_view(data, &e.view);
    fire(t, info, e)
}

/// Whether the modifier of the chord of `key` is held: the primary key (Cmd when `mac`, Ctrl elsewhere) for every key but Space,
/// whose chord is the Control key itself on every platform. Cmd+Space is Spotlight on a Mac and never reaches the table.
fn key_chord_ctrl(keys: &KeyboardState, key: VirtualKeyCode, mac: bool) -> bool {
    if key == VirtualKeyCode::Space {
        keys.ctrl_down()
    } else {
        keys.derived_modifiers().primary_down_for(mac)
    }
}

/// The keys (see the module's KEYBOARD).
extern "C" fn on_table_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // The system's BACK is no Escape of the table's: a swipe from the edge must not drop what was typed in a cell.
    if info.is_system_back() {
        return Update::DoNothing;
    }
    let Some((t, geo)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let Some(key) = ks.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    if ks.alt_down() {
        return Update::DoNothing;
    }
    let shift = ks.shift_down();
    let ctrl = key_chord_ctrl(&ks, key, azul_core::window::mac_shortcut_conventions());
    match t.view.edit {
        DataTableEditTarget::Cell => match cell_edit_key(&t, key, shift) {
            Some(Ok(event)) => {
                info.prevent_default();
                deliver(&mut data, &t, info, event)
            }
            Some(Err(step)) => {
                info.prevent_default();
                commit_edit(&mut data, &t, &geo, info, step)
            }
            None => Update::DoNothing,
        },
        DataTableEditTarget::Filter => match filter_edit_key(&t, key) {
            Some(event) => {
                info.prevent_default();
                deliver(&mut data, &t, info, event)
            }
            None => Update::DoNothing,
        },
        DataTableEditTarget::None => {
            if key == VirtualKeyCode::Space && ks.super_down() {
                // Cmd+Space (Spotlight) and Win+Space (the input switch) are the system's, in a table with boxes too.
                return Update::DoNothing;
            }
            if key == VirtualKeyCode::C && ctrl {
                info.prevent_default();
                return copy_rows(&mut data, &t, info);
            }
            match table_key(&t, &geo, key, shift, ctrl) {
                Some(mut event) => {
                    // The key is the table's: no spatial navigation, no scrolling.
                    info.prevent_default();
                    if event.kind == DataTableEventKind::ContextMenu {
                        place_in_window(&mut info, &t.id, &mut event);
                    }
                    deliver(&mut data, &t, info, event)
                }
                None => Update::DoNothing,
            }
        }
    }
}

/// A character typed on the table: into the edit at its caret, or the
/// start of an edit that replaces the cursor's cell. The table node holds
/// no text of its own, so the engine's own insertion is cancelled.
extern "C" fn on_table_text(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((t, _)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some(inserted) = info
        .get_text_changeset()
        .map(|c| String::from(c.inserted_text.as_str()))
    else {
        return Update::DoNothing;
    };
    info.prevent_default();
    let typed: String = inserted.chars().filter(|c| !c.is_control()).collect();
    if typed.is_empty() {
        return Update::DoNothing;
    }
    let view = &t.view;
    let event = match view.edit {
        DataTableEditTarget::Cell => {
            let (text, caret) = insert_at(view.edit_text.as_str(), view.edit_cursor as usize, &typed);
            let mut next = view.clone();
            next.edit_text = AzString::from(text);
            next.edit_cursor = u32::try_from(caret).unwrap_or(u32::MAX);
            DataTableEvent::create(DataTableEventKind::EditText, next)
        }
        DataTableEditTarget::Filter => {
            let (text, caret) = insert_at(view.edit_text.as_str(), view.edit_cursor as usize, &typed);
            filter_typed(&t, view, text, caret)
        }
        DataTableEditTarget::None => {
            // A lone space is the key of the boxes (`table_key` took it): in a table with boxes it starts no edit, F2, Enter or a
            // double-click does.
            if t.row_checkboxes && typed == " " {
                return Update::DoNothing;
            }
            let Some(row) = view.cursor_row().into_option() else {
                return Update::DoNothing;
            };
            if !editable(&t, view.active_column) {
                return Update::DoNothing;
            }
            start_cell_edit(view, row, view.active_column, &typed)
        }
    };
    deliver(&mut data, &t, info, event)
}

/// The selected rows onto the clipboard (tab-separated text and an HTML
/// table), then the app hears it: how many rows went, of how many selected.
fn copy_rows(data: &mut RefAny, t: &DataTable, mut info: CallbackInfo) -> Update {
    let copied = copied_rows(t);
    if copied.rows.len() < 2 {
        return Update::DoNothing;
    }
    let tsv = crate::widgets::cell_grid::cells_to_tsv(&copied.rows);
    let html = crate::widgets::cell_grid::cells_to_html(&copied.rows);
    info.set_clipboard_content(crate::managers::selection::ClipboardContent {
        plain_text: AzString::from(tsv.clone()),
        styled_runs: crate::managers::selection::StyledTextRunVec::from_const_slice(&[]),
        html: Some(AzString::from(html)).into(),
        ..Default::default()
    });
    deliver(data, t, info, copy_event(t, &copied, tsv))
}

/// The engine's Copy (a menu's, or Ctrl+C while it claims the shortcut).
extern "C" fn on_table_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((t, _)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    if t.view.is_editing() {
        return Update::DoNothing;
    }
    info.prevent_default();
    copy_rows(&mut data, &t, info)
}

/// A press: sort, resize, filter, select, page or grab a thumb. A cell
/// edit in progress is kept first (a click elsewhere commits it).
extern "C" fn on_table_mouse_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut t, geo)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some((x, y)) = crate::widgets::cell_grid::cursor_in(&info) else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let (shift, ctrl) = (ks.shift_down(), ks.primary_down());
    let window_px = info.get_cursor_position().map_or((x, y), |p| (p.x, p.y));
    let hit = hit_test(&geo, x, y);
    match t.view.edit {
        DataTableEditTarget::Cell => {
            let inside = matches!(hit, Hit::Cell(position, column)
                if column == t.view.edit_column
                    && t.view.row_at(position, t.row_count).into_option() == Some(t.view.edit_row));
            if inside {
                return Update::DoNothing;
            }
            return commit_edit(&mut data, &t, &geo, info, 0);
        }
        DataTableEditTarget::Filter => {
            if matches!(hit, Hit::Filter(c) if c == t.view.edit_column) {
                return Update::DoNothing;
            }
        }
        DataTableEditTarget::None => {}
    }
    let closed_filter = t.view.edit == DataTableEditTarget::Filter;
    if closed_filter {
        t.view = without_edit(&t.view);
    }
    // A box is pressed by the click of its own node (`on_check_click`): the click of a pointer, a finger and a screen reader's
    // default action reach it the same way, and a press of the table would toggle the row twice.
    let pressed = if matches!(hit, Hit::Check(_) | Hit::HeaderCheck) { Hit::Nothing } else { hit };
    let event = match press(&t, &geo, pressed, shift, ctrl, window_px) {
        Some(e) => e,
        None if closed_filter => DataTableEvent::create(DataTableEventKind::EditCancel, t.view.clone()),
        None => return Update::DoNothing,
    };
    // A pending press stays uncaptured: its move is the engine's drag out.
    if !matches!(event.view.drag.kind, DataTableDragKind::None | DataTableDragKind::Pending) {
        let node = info.get_hit_node();
        info.capture_pointer(node);
    }
    if event.view.drag.kind == DataTableDragKind::Select {
        start_drag_scroll(&t.id, &mut info);
    }
    deliver(&mut data, &t, info, event)
}

/// A move while a drag is in progress.
extern "C" fn on_table_mouse_move(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((t, _)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    if t.view.drag.kind == DataTableDragKind::None {
        return Update::DoNothing;
    }
    // The rows in view as the view says now: the autoscroll moved them since the last build.
    let geo = geometry(&t);
    let pos = crate::widgets::cell_grid::cursor_in(&info);
    let row = pos.and_then(|(_, y)| nearest_row(&geo, y));
    let window_px = info
        .get_cursor_position()
        .map(|p| (p.x, p.y))
        .or(pos)
        .unwrap_or((0.0, 0.0));
    let Some(event) = drag_move(&t, &geo, row, window_px) else {
        return Update::DoNothing;
    };
    deliver(&mut data, &t, info, event)
}

/// The timer of a Select drag: it scrolls while the pointer is held past the rows' top or bottom edge.
struct DragScroll {
    /// The table node's marker: the table's latest state is found through it on every tick.
    id: AzString,
}

/// One tick of the drag's autoscroll, in nanoseconds: about 30 a second.
const DRAG_SCROLL_TICK_NANOS: u32 = 33_000_000;

/// The timer of the table named `id`. One per table: a new press replaces the timer of an earlier one.
fn drag_scroll_timer_id(id: &AzString) -> TimerId {
    // FNV-1a over the marker, kept in the range above the counter of `TimerId::unique`.
    let mut hash: u32 = 0x811c_9dc5;
    for byte in id.as_str().bytes() {
        hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    TimerId {
        id: (hash | 0x8000_0000) as usize,
    }
}

/// Starts the autoscroll timer of the Select drag that begins now.
fn start_drag_scroll(id: &AzString, info: &mut CallbackInfo) {
    let timer = Timer::create(
        RefAny::new(DragScroll { id: id.clone() }),
        TimerCallback::create(drag_scroll_tick),
        info.get_system_time_fn(),
    )
    .with_interval(Duration::System(SystemTimeDiff {
        secs: 0,
        nanos: DRAG_SCROLL_TICK_NANOS,
    }));
    info.add_timer(drag_scroll_timer_id(id), timer);
}

/// One tick: the drag is over (released, Escape, another press took the table) and the timer ends, or the pointer that is held outside
/// the rows' body scrolls them by [`autoscroll_step`] and the app hears the new selection.
extern "C" fn drag_scroll_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(id) = data.downcast_ref::<DragScroll>().map(|d| d.id.clone()) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(node) = info.get_callback_info_mut().get_node_id_by_marker(id) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(mut latest) = info.get_callback_info_mut().get_dataset(node) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some((t, _)) = shared_of(&mut latest) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let pointer = {
        let window = info.callback_info.get_current_window_state();
        if t.view.drag.kind != DataTableDragKind::Select || !window.mouse_state.left_down {
            return TimerCallbackReturn::terminate_unchanged();
        }
        window.mouse_state.cursor_position.get_position()
    };
    let Some(pointer) = pointer else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let Some(origin) = info.callback_info.get_node_position(node) else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let Some(event) = autoscroll_step(&t, pointer.y - origin.y) else {
        return TimerCallbackReturn::continue_unchanged();
    };
    TimerCallbackReturn::create(deliver(&mut latest, &t, info.callback_info, event), TerminateTimer::Continue)
}

/// The release ends a drag: a resize keeps the width.
extern "C" fn on_table_mouse_up(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((t, _)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some(event) = drag_end(&t) else {
        return Update::DoNothing;
    };
    deliver(&mut data, &t, info, event)
}

/// A double-click edits an editable cell or opens the row.
extern "C" fn on_table_double_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((t, geo)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some((x, y)) = crate::widgets::cell_grid::cursor_in(&info) else {
        return Update::DoNothing;
    };
    let Some(event) = double_click(&t, hit_test(&geo, x, y)) else {
        return Update::DoNothing;
    };
    deliver(&mut data, &t, info, event)
}

/// The wheel scrolls by whole rows (Shift: columns). The table IS the
/// scroll surface, so the page under it does not scroll as well.
extern "C" fn on_table_wheel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((t, geo)) = shared_of(&mut data) else {
        return Update::DoNothing;
    };
    // The offset change the wheel asks for (+y = down: rows forward), not
    // the raw delta (+y = the wheel turned up), which scrolled backwards.
    let Some(delta) = info.get_wheel_scroll_by() else {
        return Update::DoNothing;
    };
    // THE WHEEL HAS ONE CONSUMER (see the cell grid).
    info.prevent_default();
    info.stop_propagation();
    let shift = info.get_current_keyboard_state().shift_down();
    let (dx, dy) = if shift && delta.x.abs() < f32::EPSILON {
        (delta.y, 0.0)
    } else {
        (delta.x, delta.y)
    };
    let (rows, columns) =
        crate::widgets::cell_grid::take_wheel(dx, dy, row_px(&t), default_column_px(&t));
    if rows == 0 && columns == 0 {
        return Update::DoNothing;
    }
    let next = scroll_by(&t, &geo, rows, columns);
    if next == t.view {
        return Update::DoNothing;
    }
    deliver(
        &mut data,
        &t,
        info,
        DataTableEvent::create(DataTableEventKind::Scroll, next),
    )
}

/// A double-click on a column's edge fits the column (FIX9-WIDGETS 4.11);
/// inline here, the widget's other tests live in `data_table_tests.rs`.
#[cfg(test)]
mod fit_tests {
    use super::{fixtures::small, *};

    #[test]
    fn double_clicking_a_header_edge_fits_the_column_to_its_widest_text_in_view() {
        let t = small();
        assert!(geometry(&t).rows.len() >= 7, "a week of names is in view");
        // Column 0 (Name): "Charlie" (7 characters) is its widest text in
        // view; the title "Name" is shorter. The cell grid's estimate of a
        // glyph, plus the cell's padding on both sides.
        let expected = 7.0 * t.font_size * crate::widgets::cell_grid::SPILL_EM + 12.0;
        let e = double_click(&t, Hit::HeaderEdge(0)).expect("an edge's double-click fits its column");
        assert_eq!((e.kind, e.index), (DataTableEventKind::ResizeColumn, 0));
        assert!((e.size - expected).abs() < 0.01, "{} px, expected {expected} px", e.size);
        assert_eq!(e.view.drag.kind, DataTableDragKind::None, "no drag is left in flight");
        let kept = t.clone().with_view(e.view.clone());
        assert!(
            (size_at(&column_sizes(&kept), 0, DEFAULT_COLUMN_PX) - e.size).abs() < 0.01,
            "the view keeps the width"
        );
        // A column whose title is its widest text fits the title (and a
        // sorted column's arrow): "Code" and two characters for the arrow (6) against "C0000" (5).
        let mut view = t.view.clone();
        view.click_sort(4, false);
        let sorted = t.clone().with_view(view);
        let e = double_click(&sorted, Hit::HeaderEdge(4)).expect("the Code column fits");
        let expected = 6.0 * t.font_size * crate::widgets::cell_grid::SPILL_EM + 12.0;
        assert!((e.size - expected).abs() < 0.01, "{} px, expected {expected} px", e.size);
    }
}
