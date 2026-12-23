//! Native list view widget with column headers, row selection, and sorting indicators.
//!
//! THOUSANDS OF ROWS: the list is virtualised on request. The app hands the WINDOW of rows it
//! rendered ([`ListView::rows`], starting at [`ListView::first_row`] of [`ListView::total_rows`],
//! each [`ListView::row_height`] px tall); the list draws a spacer for the rows above the window
//! and one for the rows below it, so the box scrolls over the whole list and its scroll bar is the
//! whole list's. A window of 100,000 rows is as many nodes as the rows handed in (a few dozen),
//! built in a millisecond, whichever rows they are. When a scroll settles the list tells the app
//! which rows are in view ([`ListViewState::first_visible_row`]), and the app rebuilds with those
//! rows and a margin around them. A list handed all of its rows is not windowed and is built as it
//! always was.
//!
//! KEYBOARD (WAI-ARIA APG listbox): the rows are ONE Tab stop - the selected row, or the first row
//! of the window. Up and Down move to the neighbouring row and hold at the ends of the whole list,
//! Home and End jump to its first and last row. A selection follows the focus and is reported
//! through `on_row_click`. A key that aims at a row the window does not hold scrolls the box to
//! that row and reports it the same way, so the app hands the window that holds it. A screen
//! reader hears the place of a row in the whole list (`position_in_set`) and the size of the
//! list (`size_of_set`).

use alloc::vec::Vec;

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClass::Class, IdOrClassVec},
    geom::{LogicalPosition, LogicalSize},
    menu::{Menu, OptionMenu},
    refany::{OptionRefAny, RefAny},
};
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    corety::OptionUsize,
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    props::{
        basic::*,
        layout::*,
        property::{CssProperty, *},
        style::*,
    },
    *,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::themes::{decl, OptionUiTheme, UiTheme},
};

// ---- R5: the parts' BASE - the structure every theme's list shares ----
//
// A theme's part is its base below, THEN its skin (paint and metrics:
// `themes::flat::list_view_look`, `themes::flora::list_view_look`). The base
// comes first in every theme, so a list that follows the app theme declares
// it once, outside every `@theme` block, and it holds under any theme.

/// The list: it takes the room its parent gives it.
pub(crate) static LIST_BASE: &[CssPropertyWithConditions] = &[decl::grow(1)];

/// The header band: the column titles side by side.
pub(crate) static HEADER_BASE: &[CssPropertyWithConditions] = &[decl::display_flex()];

/// A column title's box: the title (and, on the sorted column, its arrow) on
/// the band's midline, at least as wide as a cell, so a title stands over its
/// column.
pub(crate) static COLUMN_BASE: &[CssPropertyWithConditions] = &[
    decl::display_flex(),
    decl::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    decl::position(LayoutPosition::Relative),
    decl::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(100))),
];

/// A column's title: the rest of its box, on one line.
pub(crate) static TITLE_BASE: &[CssPropertyWithConditions] = &[
    decl::grow(1),
    decl::nowrap(),
    decl::overflow_x_hidden(),
];

/// The sort arrow keeps its glyph's width and never competes with the title.
pub(crate) static SORT_ARROW_BASE: &[CssPropertyWithConditions] = &[decl::grow(0)];

/// The rows: a column of rows.
pub(crate) static ROWS_BASE: &[CssPropertyWithConditions] = &[
    decl::display_flex(),
    decl::flex_direction(LayoutFlexDirection::Column),
];

/// A row: its cells side by side.
pub(crate) static ROW_BASE: &[CssPropertyWithConditions] = &[
    decl::display_flex(),
    decl::flex_direction(LayoutFlexDirection::Row),
    decl::grow(1),
];

/// A cell holds one line of a record, like a table cell: it clips rather than
/// wrapping, so a row keeps the height the list gave it and a long value
/// cannot push the rows below it out of place; at least as wide as its
/// column's title box.
pub(crate) static CELL_BASE: &[CssPropertyWithConditions] = &[
    decl::nowrap(),
    decl::overflow_x_hidden(),
    decl::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(100))),
];

// ---- the look: what a theme decides about a list ----

/// What a theme decides about a list: the SKIN of each part (its paint and
/// metrics), laid over the part's base by [`ListView::dom`]; built by
/// `themes::flat::list_view_look` and `themes::flora::list_view_look`.
#[derive(Debug, Clone, Default)]
pub(crate) struct ListViewLook {
    /// The list: its ground and its ink (the caller's cells inherit the ink).
    pub list: Vec<CssPropertyWithConditions>,
    /// The header band: its face, its height, the rule under it.
    pub header: Vec<CssPropertyWithConditions>,
    /// A column title's box: its padding, the separator on its right, its
    /// faces under the pointer and while pressed.
    pub column: Vec<CssPropertyWithConditions>,
    /// A column's title: its face and size, its ink.
    pub title: Vec<CssPropertyWithConditions>,
    /// Stacked on the title of the column the rows are sorted by.
    pub title_sorted: Vec<CssPropertyWithConditions>,
    /// The sorted column's arrow.
    pub sort_arrow: Vec<CssPropertyWithConditions>,
    /// A row: its padding, the ring slot, its wash under the pointer, the
    /// focus ring.
    pub row: Vec<CssPropertyWithConditions>,
    /// Stacked on every other row: the stripe.
    pub row_alternate: Vec<CssPropertyWithConditions>,
    /// Stacked on the selected row: the selection.
    pub row_selected: Vec<CssPropertyWithConditions>,
    /// A cell: its padding, face and size, the rule on its right.
    pub cell: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the list, if it has one.
    pub marker: Option<&'static str>,
}

/// The look a list with the theme option `theme` is built with: the pinned
/// theme's own, or - following the app theme - the one of the theme the DOM
/// is built for. The DOM is built ONCE from it: the caller's cells are never
/// cloned or walked.
pub(crate) fn look_for(theme: OptionUiTheme) -> ListViewLook {
    use crate::widgets::themes::{flat, flora};
    match crate::widgets::themes::theme_blocks::live_theme(theme) {
        UiTheme::Flat => flat::list_view_look(),
        UiTheme::Flora => flora::list_view_look(),
    }
}

/// A part's declarations: its base (the structure), then the look's skin.
fn part(
    base: &[CssPropertyWithConditions],
    skin: &[CssPropertyWithConditions],
) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(decl::on_base(base, skin))
}

/// `extra` stacked onto `base` (`theme_blocks::stack_parts`): a state part (a
/// stripe, the selection, the sorted title) after the part it modifies,
/// overriding it under every app theme.
fn stacked(
    base: CssPropertyWithConditionsVec,
    extra: &[CssPropertyWithConditions],
) -> CssPropertyWithConditionsVec {
    crate::widgets::themes::theme_blocks::stack_parts(
        &base,
        &CssPropertyWithConditionsVec::from_vec(extra.to_vec()),
    )
}

/// The key of a row of a windowed list: a row is the same row, with its focus
/// and its hover, whichever window it is built in.
const ROW_KEY: u8 = 0x4c;

/// A windowed list is a column that may shrink below its content: its rows box
/// is the one that scrolls.
static WINDOWED_LIST: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
];

/// The rows box of a windowed list: it takes the room the list has left under
/// the header and scrolls the rows, the spacers included.
static WINDOWED_ROWS_BOX: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Auto)),
];

/// A row of a windowed list is exactly `row_px` tall and never grows or
/// shrinks, so the spacers stand for as many px as the rows they replace.
fn windowed_row_extra(row_px: usize) -> [CssPropertyWithConditions; 5] {
    #[allow(clippy::cast_precision_loss)]
    let px = row_px as f32;
    [
        decl::px_height(px),
        decl::no_shrink(),
        decl::grow(0),
        CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
        decl::overflow_y_hidden(),
    ]
}

/// The heights in px of the spacers above and below a window of `rows_len`
/// rows that starts at `first_row` in a list of `total_rows` rows of `row_px`
/// each: the rows they stand for, the app's `scroll_offset` on top, and - when
/// the app names the height of the whole content - whatever is left of it
/// under the window.
#[must_use]
#[allow(clippy::cast_precision_loss)]
fn spacer_heights(
    first_row: usize,
    rows_len: usize,
    total_rows: usize,
    row_px: usize,
    extra_top_px: f32,
    built_px: f32,
    content_px: Option<f32>,
) -> (f32, f32) {
    let top = first_row as f32 * row_px as f32 + extra_top_px;
    let bottom = match content_px {
        Some(content) => (content - top - built_px).max(0.0),
        None => total_rows.saturating_sub(first_row.saturating_add(rows_len)) as f32 * row_px as f32,
    };
    (top, bottom)
}

/// A spacer `px` tall: the rows above or below the window of a windowed list.
#[allow(clippy::cast_possible_truncation)] // px, from an f32 and no larger
fn window_spacer(px: f32, which: &'static str) -> Dom {
    crate::widgets::window_spacer(
        vec![decl::no_shrink(), decl::grow(0)],
        f64::from(px),
        f64::from(azul_css::props::basic::pixel::MAX_LENGTH_PX),
        |piece| decl::px_height(piece as f32),
    )
    .with_key((ROW_KEY, which))
}

/// The class every row carries: how the arrow-key handler finds the rows.
const ROW_CLASS_NAME: &str = "__azul_native-list-rows-row";
static IDS_AND_CLASSES_790316832563530605: &[IdOrClass] =
    &[Class(AzString::from_const_str(ROW_CLASS_NAME))];
const ROW_CLASS: IdOrClassVec = IdOrClassVec::from_const_slice(IDS_AND_CLASSES_790316832563530605);

static IDS_AND_CLASSES_3034181810805097699: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul_native-list-rows-row-cell",
))];
const CELL_CLASS: IdOrClassVec =
    IdOrClassVec::from_const_slice(IDS_AND_CLASSES_3034181810805097699);

static IDS_AND_CLASSES_6012478019077291002: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul_native-list-rows"))];
const ROW_CONTAINER_CLASS: IdOrClassVec =
    IdOrClassVec::from_const_slice(IDS_AND_CLASSES_6012478019077291002);

static IDS_AND_CLASSES_10742579426112804392: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul_native-list-header"))];
const HEADER_CONTAINER_CLASS: IdOrClassVec =
    IdOrClassVec::from_const_slice(IDS_AND_CLASSES_10742579426112804392);

/// The class of the list's root (the theme's marker, when it has one, goes
/// beside it).
const LIST_CLASS_NAME: &str = "__azul_native_list-container";

static IDS_AND_CLASSES_18330792117162403422: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul_native-list-header-item",
))];
const COLUMN_NAME_CLASS: IdOrClassVec =
    IdOrClassVec::from_const_slice(IDS_AND_CLASSES_18330792117162403422);

static IDS_AND_CLASSES_SORT_ARROW: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul_native-list-header-arrow-down",
))];
const SORT_ARROW_CLASS: IdOrClassVec = IdOrClassVec::from_const_slice(IDS_AND_CLASSES_SORT_ARROW);

/// The sort indicator a header shows on the column the list is sorted by.
///
/// `sorted_by` used to change nothing on screen: the three
/// `__azul_native-list-header-arrow-down*` rules had been in this widget's
/// stylesheet from the start and no element ever matched them. They describe a
/// rotated square with two shadowed edges — a CSS triangle — and rendering it
/// produced a filled grey SQUARE, because nothing clips the rotated box. The
/// indicator is a glyph instead, the same way the tree view draws its
/// disclosure chevrons, so it is a triangle at any size, in the look's ink
/// (the accent, as the sorted column's title).
fn sort_arrow(look: &ListViewLook) -> Dom {
    Dom::create_icon(AzString::from_const_str("arrow_drop_up"))
        .with_css_props(part(SORT_ARROW_BASE, &look.sort_arrow))
        .with_ids_and_classes(SORT_ARROW_CLASS)
}

/// Callback type invoked when a `ListView` scrolls near its end and requests additional lazy-loaded rows.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `ListViewState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ListViewOnLazyLoadScrollCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ListViewState) -> Update;
impl_widget_callback!(
    ListViewOnLazyLoadScroll,
    OptionListViewOnLazyLoadScroll,
    ListViewOnLazyLoadScrollCallback,
    ListViewOnLazyLoadScrollCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ListViewOnLazyLoadScrollCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: LIST_VIEW_ON_LAZY_LOAD_SCROLL_INVOKER,
    invoker_ty:     AzListViewOnLazyLoadScrollCallbackInvoker,
    thunk_fn:       az_list_view_on_lazy_load_scroll_callback_thunk,
    setter_fn:      AzApp_setListViewOnLazyLoadScrollCallbackInvoker,
    from_handle_fn: AzListViewOnLazyLoadScrollCallback_createFromHostHandle,
    from_handle_byref_fn: AzListViewOnLazyLoadScrollCallback_createFromHostHandleByref,
    extra_args:     [ state: ListViewState ],
}

/// Callback type invoked when a column header is clicked inside a `ListView` widget.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `ListViewState` reflecting the latest user interaction.
/// * `column_clicked` - Zero-based index of the clicked column (for example `0` for the first column).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ListViewOnColumnClickCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ListViewState, column_clicked: usize) -> Update;
impl_widget_callback!(
    ListViewOnColumnClick,
    OptionListViewOnColumnClick,
    ListViewOnColumnClickCallback,
    ListViewOnColumnClickCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ListViewOnColumnClickCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: LIST_VIEW_ON_COLUMN_CLICK_INVOKER,
    invoker_ty:     AzListViewOnColumnClickCallbackInvoker,
    thunk_fn:       az_list_view_on_column_click_callback_thunk,
    setter_fn:      AzApp_setListViewOnColumnClickCallbackInvoker,
    from_handle_fn: AzListViewOnColumnClickCallback_createFromHostHandle,
    from_handle_byref_fn: AzListViewOnColumnClickCallback_createFromHostHandleByref,
    extra_args:     [ state: ListViewState, column_clicked: usize ],
}

/// Callback type invoked when a row is clicked inside a `ListView` widget.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `ListViewState` reflecting the latest user interaction.
/// * `row_clicked` - Zero-based index of the clicked row (for example `0` for the first row).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ListViewOnRowClickCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ListViewState, row_clicked: usize) -> Update;
impl_widget_callback!(
    ListViewOnRowClick,
    OptionListViewOnRowClick,
    ListViewOnRowClickCallback,
    ListViewOnRowClickCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ListViewOnRowClickCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: LIST_VIEW_ON_ROW_CLICK_INVOKER,
    invoker_ty:     AzListViewOnRowClickCallbackInvoker,
    thunk_fn:       az_list_view_on_row_click_callback_thunk,
    setter_fn:      AzApp_setListViewOnRowClickCallbackInvoker,
    from_handle_fn: AzListViewOnRowClickCallback_createFromHostHandle,
    from_handle_byref_fn: AzListViewOnRowClickCallback_createFromHostHandleByref,
    extra_args:     [ state: ListViewState, row_clicked: usize ],
}

/// State of the `ListView`, but without row data
#[derive(Debug, Clone)]
#[repr(C)]
pub struct ListViewState {
    /// Copy of the current column names
    pub columns: StringVec,
    /// Which column the rows are currently sorted by
    pub sorted_by: OptionUsize,
    /// Row count of rows currently loaded in the DOM
    pub current_row_count: usize,
    /// Y-offset currently applied to the rows
    pub scroll_offset: PixelValueNoPercent,
    /// Current position where the user has scrolled the `ListView` to
    pub current_scroll_position: LogicalPosition,
    /// Current height of the row container
    pub current_content_height: LogicalSize,
    /// Index in the whole list of the first row in view: at build time the first row the list drew, after a scroll the row at the top edge of the box.
    pub first_visible_row: usize,
    /// Index in the whole list one past the last row in view: at build time one past the last row the list drew, after a scroll the first row below the box.
    pub end_visible_row: usize,
    /// The number of rows of the whole list: the rows handed in unless the list is windowed (`ListView::with_window`).
    pub total_rows: usize,
}

/// List view, optionally able to lazy-load data
#[derive(Debug, Clone)]
#[repr(C)]
pub struct ListView {
    /// Column names
    pub columns: StringVec,
    /// Currently rendered rows. Note that the `ListView` does not
    /// have to render all rows at once, usually you'd only render
    /// the top 100 rows
    pub rows: ListViewRowVec,
    /// Which column is the list view sorted by (default = None)?
    pub sorted_by: OptionUsize,
    /// Offset to add to the rows used when layouting row positions
    /// during lazy-loaded scrolling. Also affects the scroll position
    pub scroll_offset: PixelValueNoPercent,
    /// Height of the content, if not all rows are loaded
    pub content_height: OptionPixelValueNoPercent,
    /// Context menu for the columns (usually opens a context menu
    /// to select which columns to show)
    pub column_context_menu: OptionMenu,
    /// Indicates that this `ListView` is being lazily loaded, allows
    /// control over what happens when the user scrolls the `ListView`.
    pub on_lazy_load_scroll: OptionListViewOnLazyLoadScroll,
    /// What to do when the user left-clicks the column
    /// (usually used for storing which column to sort by)
    pub on_column_click: OptionListViewOnColumnClick,
    /// What to do when the user left-clicks a row
    /// (usually used for selecting the row depending on the state)
    pub on_row_click: OptionListViewOnRowClick,
    /// Currently selected row index (`None` by default), acting as the roving focus target in the tab order (WAI-ARIA `listbox`).
    ///
    /// Up, Down, Home, and End keys move selection and report the new row through `on_row_click` to be persisted on rebuild.
    pub selected_row: OptionUsize,
    /// Index in the whole list of the first row of `rows` (0 unless the list is windowed, see `with_window`).
    pub first_row: usize,
    /// The number of rows of the whole list; 0 means that `rows` are all of them. A windowed list draws spacers for the rows it was not handed, so the scroll bar and the position stay those of the whole list.
    pub total_rows: usize,
    /// The height of a row in px; the spacers of a windowed list are as many of these as the rows they stand for. A row that knows its own `height` keeps it.
    pub row_height: usize,
    /// Widget theme override (`with_theme`), or `None` to follow the application theme (`AppConfig::with_theme`, `CallbackInfo::set_theme`).
    pub theme: OptionUiTheme,
}

impl Default for ListView {
    fn default() -> Self {
        Self {
            columns: StringVec::from_const_slice(&[]),
            rows: ListViewRowVec::from_const_slice(&[]),
            sorted_by: None.into(),
            scroll_offset: PixelValueNoPercent {
                inner: PixelValue::const_px(0),
            },
            content_height: None.into(),
            column_context_menu: None.into(),
            on_lazy_load_scroll: None.into(),
            on_column_click: None.into(),
            on_row_click: None.into(),
            selected_row: None.into(),
            first_row: 0,
            total_rows: 0,
            row_height: DEFAULT_ROW_PX,
            theme: OptionUiTheme::None,
        }
    }
}

/// A row's height in px when the app names none: what the spacers of a
/// windowed list count in.
const DEFAULT_ROW_PX: usize = 24;

/// Row of the `ListView`
#[derive(Debug, Clone)]
#[repr(C)]
pub struct ListViewRow {
    /// Each cell is an opaque Dom object
    pub cells: DomVec,
    /// Height of the row, if known beforehand
    pub height: OptionPixelValueNoPercent,
}

impl_option!(ListViewRow, OptionListViewRow, copy = false, [Debug, Clone]);
impl_vec!(
    ListViewRow,
    ListViewRowVec,
    ListViewRowVecDestructor,
    ListViewRowVecDestructorType,
    ListViewRowVecSlice,
    OptionListViewRow
);
impl_vec_clone!(ListViewRow, ListViewRowVec, ListViewRowVecDestructor);
impl_vec_mut!(ListViewRow, ListViewRowVec);
impl_vec_debug!(ListViewRow, ListViewRowVec);

impl ListView {
    /// Creates a `ListView` table/list with header `columns`.
    ///
    /// # Arguments
    ///
    /// * `columns` - Columns parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ListView` instance ready for configuration or use.
    #[must_use]
    pub fn create(columns: StringVec) -> Self {
        Self {
            columns,
            ..Default::default()
        }
    }

    /// Swaps `self` with an empty `ListView` and returns the previous instance.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut m = Self::default();
        core::mem::swap(&mut m, self);
        m
    }

    /// Replaces column header titles and returns `self`.
    #[must_use]
    pub fn with_columns(mut self, columns: StringVec) -> Self {
        self.set_columns(columns);
        self
    }

    /// Replaces column header titles in-place.
    pub fn set_columns(&mut self, columns: StringVec) {
        self.columns = columns;
    }

    /// Populates the table rows and returns `self`.
    #[must_use]
    pub fn with_rows(mut self, rows: ListViewRowVec) -> Self {
        self.set_rows(rows);
        self
    }

    /// Replaces row data in-place.
    pub fn set_rows(&mut self, rows: ListViewRowVec) {
        self.rows = rows;
    }

    /// The half-open range `[first, last)` of row indices visible in a
    /// vertically-scrolled, fixed-row-height list — the windowing core for
    /// virtualizing a long `ListView` (render only these rows instead of all of
    /// them, the way the `MapWidget`'s `VirtualView` renders only visible tiles).
    /// `scroll_y` is pixels scrolled past the top, `viewport_height` the visible
    /// height; one extra row is included so a row straddling the bottom edge
    /// still renders. Returns `(0, 0)` for degenerate input (no rows, a
    /// non-positive/non-finite height, or non-finite scroll), and an empty range
    /// `(total, total)` once scrolled past the end.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded layout/render numeric cast
    #[must_use]
    pub(crate) fn visible_row_range(
        scroll_y: f32,
        viewport_height: f32,
        row_height: f32,
        total_rows: usize,
    ) -> (usize, usize) {
        if total_rows == 0
            || !row_height.is_finite()
            || row_height <= 0.0
            || !viewport_height.is_finite()
            || viewport_height <= 0.0
            || !scroll_y.is_finite()
        {
            return (0, 0);
        }
        let first = (scroll_y.max(0.0) / row_height).floor() as usize;
        if first >= total_rows {
            return (total_rows, total_rows);
        }
        // Saturating: a sub-pixel `row_height` makes `viewport_height / row_height`
        // astronomically large, whose `as usize` cast saturates to `usize::MAX`, so
        // `+ 1` (and `first + visible`) would overflow. The `.min(total_rows)` clamp
        // makes the saturated value harmless.
        let visible = ((viewport_height / row_height).ceil() as usize).saturating_add(1);
        let last = first.saturating_add(visible).min(total_rows);
        (first, last)
    }

    /// Sets the active sort column index and returns `self`.
    #[must_use]
    pub const fn with_sorted_by(mut self, sorted_by: OptionUsize) -> Self {
        self.set_sorted_by(sorted_by);
        self
    }

    /// Sets the active sort column index in-place.
    pub const fn set_sorted_by(&mut self, sorted_by: OptionUsize) {
        self.sorted_by = sorted_by;
    }

    /// Builder form of `set_selected_row`.
    #[must_use]
    pub const fn with_selected_row(mut self, selected_row: OptionUsize) -> Self {
        self.set_selected_row(selected_row);
        self
    }

    /// Sets the selected row index that holds the list's single Tab stop (defaults to the first row when `None` or out of range).
    pub const fn set_selected_row(&mut self, selected_row: OptionUsize) {
        self.selected_row = selected_row;
    }

    /// The window: `rows` are rows `first_row..` of a list of `total_rows`, each `row_height` px tall.
    ///
    /// The list draws a spacer for the rows above the window and one for the rows below it, so the scroll box has the size of the whole list whichever window is drawn. When a scroll settles, `on_lazy_load_scroll` tells the app which rows are in view (`ListViewState::first_visible_row`, `end_visible_row`); the app hands the next window and rebuilds. Hand the rows in view and a margin around them, and move the window before the selection leaves it: a key that aims at a row outside the window reports it through `on_row_click` and scrolls the box to it.
    pub const fn set_window(&mut self, first_row: usize, total_rows: usize, row_height: usize) {
        self.first_row = first_row;
        self.total_rows = total_rows;
        self.row_height = row_height;
    }

    /// Builder method for `set_window`.
    #[must_use]
    pub const fn with_window(mut self, first_row: usize, total_rows: usize, row_height: usize) -> Self {
        self.set_window(first_row, total_rows, row_height);
        self
    }

    /// Pin the widget theme: the list keeps this look whatever the app theme
    /// is. Unset (`None`), it follows the app theme.
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets the initial vertical scroll offset and returns `self`.
    #[must_use]
    pub const fn with_scroll_offset(mut self, scroll_offset: PixelValueNoPercent) -> Self {
        self.set_scroll_offset(scroll_offset);
        self
    }

    /// Sets the vertical scroll offset in-place.
    pub const fn set_scroll_offset(&mut self, scroll_offset: PixelValueNoPercent) {
        self.scroll_offset = scroll_offset;
    }

    /// Sets explicit virtual row-area height for virtualization and returns `self`.
    #[must_use]
    pub fn with_content_height(mut self, content_height: PixelValueNoPercent) -> Self {
        self.set_content_height(content_height);
        self
    }

    /// Sets explicit virtual row-area height in-place.
    pub fn set_content_height(&mut self, content_height: PixelValueNoPercent) {
        self.content_height = Some(content_height).into();
    }

    /// Attaches a right-click context menu on column headers and returns `self`.
    #[must_use]
    pub fn with_column_context_menu(mut self, context_menu: Menu) -> Self {
        self.set_column_context_menu(context_menu);
        self
    }

    /// Attaches a right-click context menu on column headers in-place.
    pub fn set_column_context_menu(&mut self, column_context_menu: Menu) {
        self.column_context_menu = Some(column_context_menu).into();
    }

    /// Attaches a column-header click callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_column_click` - Callback of type `ListViewOnColumnClickCallback` invoked by `ListView::with_on_column_click` (`ListViewOnColumnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ListView` with `on column click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_column_click<C: Into<ListViewOnColumnClickCallback>>(
        mut self,
        refany: RefAny,
        on_column_click: C,
    ) -> Self {
        self.set_on_column_click(refany, on_column_click);
        self
    }

    /// Registers a callback fired when a column header is clicked.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_column_click` - Callback of type `ListViewOnColumnClickCallback` invoked by `ListView::set_on_column_click` (`ListViewOnColumnClickCallback` callback wrapper).
    pub fn set_on_column_click<C: Into<ListViewOnColumnClickCallback>>(
        &mut self,
        refany: RefAny,
        on_column_click: C,
    ) {
        self.on_column_click = Some(ListViewOnColumnClick {
            refany,
            callback: on_column_click.into(),
        })
        .into();
    }

    /// Attaches a row click callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_row_click` - Callback of type `ListViewOnRowClickCallback` invoked by `ListView::with_on_row_click` (`ListViewOnRowClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ListView` with `on row click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_row_click<C: Into<ListViewOnRowClickCallback>>(
        mut self,
        refany: RefAny,
        on_row_click: C,
    ) -> Self {
        self.set_on_row_click(refany, on_row_click);
        self
    }

    /// Registers a callback fired when a row is clicked.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_row_click` - Callback of type `ListViewOnRowClickCallback` invoked by `ListView::set_on_row_click` (`ListViewOnRowClickCallback` callback wrapper).
    pub fn set_on_row_click<C: Into<ListViewOnRowClickCallback>>(
        &mut self,
        refany: RefAny,
        on_row_click: C,
    ) {
        self.on_row_click = Some(ListViewOnRowClick {
            refany,
            callback: on_row_click.into(),
        })
        .into();
    }

    /// Builder form of `set_on_lazy_load_scroll`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_lazy_load_scroll` - Callback of type `ListViewOnLazyLoadScrollCallback` invoked by `ListView::with_on_lazy_load_scroll` (`ListViewOnLazyLoadScrollCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ListView` with `on lazy load scroll` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_lazy_load_scroll<C: Into<ListViewOnLazyLoadScrollCallback>>(
        mut self,
        refany: RefAny,
        on_lazy_load_scroll: C,
    ) -> Self {
        self.set_on_lazy_load_scroll(refany, on_lazy_load_scroll);
        self
    }

    /// Sets a callback invoked when scrolling settles so the application can load rows entering `visible_row_range`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_lazy_load_scroll` - Callback of type `ListViewOnLazyLoadScrollCallback` invoked by `ListView::set_on_lazy_load_scroll` (`ListViewOnLazyLoadScrollCallback` callback wrapper).
    pub fn set_on_lazy_load_scroll<C: Into<ListViewOnLazyLoadScrollCallback>>(
        &mut self,
        refany: RefAny,
        on_lazy_load_scroll: C,
    ) {
        self.on_lazy_load_scroll = Some(ListViewOnLazyLoadScroll {
            refany,
            callback: on_lazy_load_scroll.into(),
        })
        .into();
    }

    /// Builds the list view DOM (`[header [column [title, arrow?]..], rows [row [cell..]..]]`) using the pinned theme or both `@theme(<name>)` rule sets when `theme` is `None`.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `ListView::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(self.dom_with_defaults())
    }

    /// [`Self::dom`] before the layout defaults of its root move below the app's css.
    #[allow(clippy::too_many_lines)]
    fn dom_with_defaults(self) -> Dom {
        let look = look_for(self.theme);
        let rows_len = self.rows.as_ref().len();
        // The window: the rows handed in are rows `first_row..` of the whole list.
        let first_row = self.first_row;
        let total_rows = self.total_rows.max(first_row.saturating_add(rows_len));
        let row_px = self.row_height.max(1);
        let extra_top_px = self.scroll_offset.to_pixels_internal(16.0, 16.0).max(0.0);
        let windowed = first_row > 0
            || total_rows > first_row.saturating_add(rows_len)
            || extra_top_px > 0.0
            || self.content_height.is_some();
        // Snapshot the state handed to row/column click callbacks. Runtime-only
        // fields (scroll position / content height) aren't known at build time,
        // so they default to zero; columns/sorted_by/row-count/scroll-offset are.
        let state = ListViewState {
            columns: self.columns.clone(),
            sorted_by: self.sorted_by,
            current_row_count: rows_len,
            scroll_offset: self.scroll_offset,
            current_scroll_position: LogicalPosition::zero(),
            current_content_height: LogicalSize::zero(),
            first_visible_row: first_row,
            end_visible_row: first_row.saturating_add(rows_len),
            total_rows,
        };
        let on_column_click = self.on_column_click.clone();
        let on_row_click = self.on_row_click.clone();
        let on_lazy_load_scroll = self.on_lazy_load_scroll.clone();
        // WAI-ARIA listbox: the rows are ONE Tab stop - the selected row, or
        // the first when none is. The arrow keys move within them. A window
        // that does not hold the selected row puts the stop on its nearest
        // row, so the list can still be tabbed into.
        let row_stop = crate::widgets::roving::stop_index(
            self.selected_row.into_option(),
            total_rows,
        )
        .clamp(first_row, first_row.saturating_add(rows_len.saturating_sub(1)));
        // The row the list announces as selected.
        let selected_row = self.selected_row.into_option();

        // Each part's declarations, once: its base, then the look's skin.
        let column_style = part(COLUMN_BASE, &look.column);
        let title_style = part(TITLE_BASE, &look.title);
        let sorted_title_style = stacked(title_style.clone(), &look.title_sorted);
        // A row is plain or a stripe (every other one), the selection over
        // either: the four styles, stacked once rather than per row.
        let mut row_style = part(ROW_BASE, &look.row);
        if windowed {
            // The spacers count in rows of one height: a row of a window keeps it.
            row_style = stacked(row_style, &windowed_row_extra(row_px));
        }
        let stripe_style = stacked(row_style.clone(), &look.row_alternate);
        let selected = [look.row_selected.as_slice(), &decl::selected_mark()].concat();
        let selected_style = stacked(row_style.clone(), &selected);
        let selected_stripe_style = stacked(stripe_style.clone(), &selected);
        let cell_style = part(CELL_BASE, &look.cell);
        // The last column closes the table: its title and its cells carry no
        // separator on their right.
        let last_column = self.columns.as_ref().len().saturating_sub(1);
        let last_column_style = stacked(column_style.clone(), &decl::border_right(0));
        let last_cell_style = stacked(cell_style.clone(), &decl::border_right(0));

        let mut list_classes = vec![Class(AzString::from_const_str(LIST_CLASS_NAME))];
        if let Some(marker) = look.marker {
            list_classes.push(Class(AzString::from_const_str(marker)));
        }

        // The spacers: the rows above and below the window, in px.
        #[allow(clippy::cast_precision_loss)]
        let (top_px, bottom_px) = {
            let built_px: f32 = self
                .rows
                .as_ref()
                .iter()
                .map(|row| match row.height.into_option() {
                    Some(h) => h.to_pixels_internal(16.0, 16.0).max(0.0),
                    None => row_px as f32,
                })
                .sum();
            spacer_heights(
                first_row,
                rows_len,
                total_rows,
                row_px,
                extra_top_px,
                built_px,
                self.content_height
                    .into_option()
                    .map(|h| h.to_pixels_internal(16.0, 16.0)),
            )
        };

        let mut rows_box = Dom::create_div()
            .with_css_props(CssPropertyWithConditionsVec::from_const_slice(ROWS_BASE))
            .with_ids_and_classes(ROW_CONTAINER_CLASS);
        if windowed {
            // The rows box is the scroll box of the whole list: the rows in
            // view and their neighbours, between two spacers. A screen reader
            // is told how many rows the list has in all.
            rows_box = rows_box
                .with_css_props(CssPropertyWithConditionsVec::from_vec(decl::on_base(
                    ROWS_BASE,
                    WINDOWED_ROWS_BOX,
                )))
                .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                    role: azul_core::a11y::AccessibilityRole::List,
                    size_of_set: Some(total_rows).into(),
                    ..Default::default()
                });
        }

        let mut children: Vec<Dom> = Vec::with_capacity(rows_len + 2);
        if windowed {
            children.push(window_spacer(top_px, "top"));
        }
        for (local_index, row) in self.rows.into_iter().enumerate() {
            let row_index = first_row + local_index;
            let style = match (row_index % 2 == 1, selected_row == Some(row_index)) {
                (false, false) => &row_style,
                (true, false) => &stripe_style,
                (false, true) => &selected_style,
                (true, true) => &selected_stripe_style,
            };
            let style = match row.height.into_option() {
                Some(h) if windowed => {
                    stacked(style.clone(), &[decl::px_height(h.to_pixels_internal(16.0, 16.0))])
                }
                _ => style.clone(),
            };
            let mut row_dom = Dom::create_div()
                .with_css_props(style)
                .with_ids_and_classes(ROW_CLASS)
                .with_tab_index(crate::widgets::roving::item_tab_index(
                    row_index, row_stop,
                ))
                // An ITEM of the list, so a reader can say
                // "3 of 12", and whether it is the selected
                // one. The NAME comes from the row's own text.
                .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                    role: azul_core::a11y::AccessibilityRole::ListItem,
                    states: crate::widgets::roving::selection_states(
                        selected_row == Some(row_index),
                    ),
                    // The place in the WHOLE list: the rows above the window are not built.
                    position_in_set: if windowed {
                        Some(row_index + 1).into()
                    } else {
                        None.into()
                    },
                    ..Default::default()
                })
                .with_children(
                    row.cells
                        .as_ref()
                        .iter()
                        .enumerate()
                        .map(|(cell_index, cell)| {
                            Dom::create_div()
                                .with_css_props(if cell_index == last_column {
                                    last_cell_style.clone()
                                } else {
                                    cell_style.clone()
                                })
                                .with_ids_and_classes(CELL_CLASS)
                                .with_child(cell.clone())
                        })
                        .collect::<Vec<_>>()
                        .into(),
                );
            if windowed {
                // A row is the same row whichever window it is built in, so the
                // focus and the hover stay with it when the window slides.
                row_dom = row_dom.with_key((ROW_KEY, row_index));
            }
            let row_data = RefAny::new(RowClickData {
                row_index,
                first_row,
                total_rows,
                row_px,
                windowed,
                state: state.clone(),
                on_row_click: on_row_click.clone(),
            });
            // The arrow keys work on every list (focus moves
            // even when nobody listens for the selection);
            // the click is wired only when the app set a hook.
            let key = CoreCallbackData {
                event: EventFilter::Focus(azul_core::events::FocusEventFilter::VirtualKeyDown),
                refany: row_data.clone(),
                callback: CoreCallback {
                    cb: on_list_view_row_key as usize,
                    ctx: OptionRefAny::None,
                },
            };
            children.push(match &on_row_click {
                OptionListViewOnRowClick::Some(_) => row_dom.with_callbacks(
                    vec![
                        CoreCallbackData {
                            event: EventFilter::Hover(HoverEventFilter::Click),
                            refany: row_data,
                            callback: CoreCallback {
                                cb: on_list_view_row_click as usize,
                                ctx: OptionRefAny::None,
                            },
                        },
                        key,
                    ]
                    .into(),
                ),
                OptionListViewOnRowClick::None => row_dom.with_callbacks(vec![key].into()),
            });
        }
        if windowed {
            children.push(window_spacer(bottom_px, "bottom"));
        }

        Dom::create_div()
            .with_css_props(if windowed {
                stacked(part(LIST_BASE, &look.list), WINDOWED_LIST)
            } else {
                part(LIST_BASE, &look.list)
            })
            .with_ids_and_classes(IdOrClassVec::from_vec(list_classes))
            .with_children(DomVec::from_vec(vec![
                // header
                Dom::create_div()
                    .with_css_props(part(HEADER_BASE, &look.header))
                    .with_ids_and_classes(HEADER_CONTAINER_CLASS)
                    .with_children(
                        self.columns
                            .iter()
                            .enumerate()
                            .map(|(col_index, col)| {
                                let sorted = self.sorted_by.into_option() == Some(col_index);
                                let mut col_dom = Dom::create_div()
                                    .with_css_props(if col_index == last_column {
                                        last_column_style.clone()
                                    } else {
                                        column_style.clone()
                                    })
                                    .with_ids_and_classes(COLUMN_NAME_CLASS)
                                    .with_child({
                                        crate::widgets::widget_p_with_text(col.clone())
                                            .with_css_props(if sorted {
                                                sorted_title_style.clone()
                                            } else {
                                                title_style.clone()
                                            })
                                    });
                                if sorted {
                                    col_dom = col_dom.with_child(sort_arrow(&look));
                                }
                                // Wire the click only when the app set a handler.
                                match &on_column_click {
                                    OptionListViewOnColumnClick::Some(_) => col_dom.with_callbacks(
                                        vec![CoreCallbackData {
                                            event: EventFilter::Hover(HoverEventFilter::Click),
                                            refany: RefAny::new(ColumnClickData {
                                                col_index,
                                                state: state.clone(),
                                                on_column_click: on_column_click.clone(),
                                            }),
                                            callback: CoreCallback {
                                                cb: on_list_view_column_click as usize,
                                                ctx: OptionRefAny::None,
                                            },
                                        }]
                                        .into(),
                                    ),
                                    OptionListViewOnColumnClick::None => col_dom,
                                }
                            })
                            .collect::<Vec<_>>()
                            .into(),
                    ),
                // rows
                lazy_rows(on_lazy_load_scroll, &state, row_px, rows_box)
                    .with_children(DomVec::from_vec(children)),
            ]))
    }
}

/// Per-row data carried to the internal `MouseUp` handler (the row index plus a
/// snapshot of the list state and the app's `on_row_click` hook).
struct RowClickData {
    /// The row's place in the whole list.
    row_index: usize,
    /// The place in the whole list of the first row that was built.
    first_row: usize,
    /// The number of rows of the whole list.
    total_rows: usize,
    /// A row's height in px (the window's unit).
    row_px: usize,
    /// Whether the list builds a window of its rows.
    windowed: bool,
    state: ListViewState,
    on_row_click: OptionListViewOnRowClick,
}

/// Per-column equivalent of [`RowClickData`].
struct ColumnClickData {
    col_index: usize,
    state: ListViewState,
    on_column_click: OptionListViewOnColumnClick,
}

/// `MouseUp` on a row → invoke the app's `on_row_click(state, row_index)`.
extern "C" fn on_list_view_row_click(mut refany: RefAny, info: CallbackInfo) -> Update {
    let Some(data) = refany.downcast_ref::<RowClickData>() else {
        return Update::DoNothing;
    };
    match data.on_row_click.as_ref() {
        Some(ListViewOnRowClick {
            refany: user_data,
            callback,
        }) => callback.invoke(user_data.clone(), info, data.state.clone(), data.row_index),
        None => Update::DoNothing,
    }
}

/// Arrow keys on the focused row (WAI-ARIA APG single-select listbox): Up and
/// Down move to the neighbouring row and hold at the ends, Home and End jump to
/// the first / last row. The target row is focused, becomes the list's one Tab
/// stop and is SELECTED - reported through `on_row_click` exactly like a click
/// on it (selection follows focus). Every handled key is `prevent_default`-ed,
/// an arrow at the end of the list included, so spatial navigation cannot walk
/// out of the list. Left/Right, every other key and any key held with Alt,
/// Ctrl, Cmd or Shift keep their default.
extern "C" fn on_list_view_row_key(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::VirtualKeyCode as K;

    use crate::widgets::roving::{self, Step};

    let step = match roving::plain_key(&info.get_current_keyboard_state()) {
        Some(K::Up) => Step::Previous,
        Some(K::Down) => Step::Next,
        Some(K::Home) => Step::First,
        Some(K::End) => Step::Last,
        _ => return Update::DoNothing,
    };

    let focused = info.get_hit_node();
    let Some(container) = info.get_parent(focused) else {
        return Update::DoNothing;
    };
    let rows = roving::items_of(&info, container, ROW_CLASS_NAME);
    let Some(current) = rows.iter().position(|n| *n == focused) else {
        return Update::DoNothing;
    };
    let (state, on_row_click, window) = {
        let Some(data) = refany.downcast_ref::<RowClickData>() else {
            return Update::DoNothing;
        };
        (
            data.state.clone(),
            data.on_row_click.clone(),
            data.windowed.then_some((data.first_row, data.total_rows, data.row_px)),
        )
    };

    // Of a window, the rows the list was not handed are rows too: the key
    // steps over the whole list, and a row it aims at that is not built is
    // asked of the app (which hands the window that holds it).
    let (first_row, total_rows, row_px) = window.unwrap_or((0, rows.len(), 0));
    let Some(target) = roving::step_target(first_row + current, total_rows, step, false) else {
        return Update::DoNothing;
    };

    info.prevent_default();
    if target == first_row + current {
        // Already at that end: the key is the list's, but nothing moves.
        return Update::DoNothing;
    }
    if (first_row..first_row + rows.len()).contains(&target) {
        let local = target - first_row;
        // Moved BEFORE the app hears the selection, so a focus it asks for wins.
        roving::move_stop(&mut info, &rows, local);
        // Selection follows focus: the target row is the selected one from now
        // on, announced live - the app's rebuild (if it rebuilds) publishes it
        // again from `selected_row`.
        roving::announce_selected(&mut info, &rows, local);
    } else {
        // The box shows the row the app is about to hand: its place in the
        // whole list is its index times the row height.
        #[allow(clippy::cast_precision_loss)]
        let y = target as f32 * row_px as f32;
        info.scroll_to(container.dom, container.node, LogicalPosition::new(0.0, y));
    }
    // The rows are the row container's children in order, so the target's
    // index IS the row index the app hears.
    match on_row_click.as_ref() {
        Some(ListViewOnRowClick {
            refany: user_data,
            callback,
        }) => callback.invoke(user_data.clone(), info, state, target),
        None => Update::DoNothing,
    }
}

/// `MouseUp` on a column header → invoke the app's `on_column_click(state, col_index)`.
extern "C" fn on_list_view_column_click(mut refany: RefAny, info: CallbackInfo) -> Update {
    let Some(data) = refany.downcast_ref::<ColumnClickData>() else {
        return Update::DoNothing;
    };
    match data.on_column_click.as_ref() {
        Some(ListViewOnColumnClick {
            refany: user_data,
            callback,
        }) => callback.invoke(user_data.clone(), info, data.state.clone(), data.col_index),
        None => Update::DoNothing,
    }
}

// ---- the scroll window of a virtualised list ----
//
// A list that shows thousands of rows renders only the ones in view and asks
// the app for the rest as the user scrolls. What it needs from the engine is
// WHERE its scroll box stands once a gesture settles - never the wheel
// itself, which stays the page's (`widgets::wheel_ownership`): the box
// listens for `ScrollEnd`, reads its offset and size, and the app maps them
// to rows (`ListView::visible_row_range`). Shared by every virtualised
// list (the `ListView`'s lazy-load hook, the mail `SummaryList`).

/// The hook a virtualised list's scroll box registers: `cb` runs with
/// `refany` when a scroll gesture over the box SETTLES.
pub(crate) fn scroll_settled_hook(
    cb: extern "C" fn(RefAny, CallbackInfo) -> Update,
    refany: RefAny,
) -> CoreCallbackData {
    CoreCallbackData {
        event: EventFilter::Hover(HoverEventFilter::ScrollEnd),
        callback: CoreCallback {
            cb: cb as usize,
            ctx: OptionRefAny::None,
        },
        refany,
    }
}

/// Where the scroll box `node` stands: its scroll offset and its size -
/// zero where the engine keeps no scroll state for it yet (a box that never
/// scrolled, a test harness), so the app still hears the settled gesture.
#[must_use]
pub(crate) fn scroll_window_of(
    info: &CallbackInfo,
    node: azul_core::dom::DomNodeId,
) -> (LogicalPosition, LogicalSize) {
    let offset = node
        .node
        .into_crate_internal()
        .and_then(|n| info.get_scroll_offset_for_node(node.dom, n))
        .unwrap_or_else(LogicalPosition::zero);
    let size = info.get_node_size(node).unwrap_or_else(LogicalSize::zero);
    (offset, size)
}

/// The row box `rows`, listening for a settled scroll when the list has a
/// lazy-load hook.
fn lazy_rows(
    hook: OptionListViewOnLazyLoadScroll,
    state: &ListViewState,
    row_px: usize,
    rows: Dom,
) -> Dom {
    match hook.into_option() {
        Some(on_lazy_load_scroll) => rows.with_callbacks(
            vec![scroll_settled_hook(
                on_list_view_scroll_settled,
                RefAny::new(LazyLoadData {
                    state: state.clone(),
                    row_px,
                    on_lazy_load_scroll,
                }),
            )]
            .into(),
        ),
        None => rows,
    }
}

/// The row box's payload: the list state at build time, a row's height in px
/// plus the app's lazy-load hook.
struct LazyLoadData {
    state: ListViewState,
    row_px: usize,
    on_lazy_load_scroll: ListViewOnLazyLoadScroll,
}

/// A scroll over the row box settled: hand the app the state with the live
/// scroll position and box size filled in, and the rows that are in view.
extern "C" fn on_list_view_scroll_settled(mut refany: RefAny, info: CallbackInfo) -> Update {
    let (mut state, hook, row_px) = {
        let Some(data) = refany.downcast_ref::<LazyLoadData>() else {
            return Update::DoNothing;
        };
        (data.state.clone(), data.on_lazy_load_scroll.clone(), data.row_px)
    };
    let (offset, size) = scroll_window_of(&info, info.get_hit_node());
    state.current_scroll_position = offset;
    state.current_content_height = size;
    #[allow(clippy::cast_precision_loss)]
    let (first, end) =
        ListView::visible_row_range(offset.y, size.height, row_px as f32, state.total_rows);
    state.first_visible_row = first;
    state.end_visible_row = end;
    let ListViewOnLazyLoadScroll {
        refany: user_data,
        callback,
    } = hook;
    callback.invoke(user_data, info, state)
}

#[cfg(test)]
mod list_view_click_tests {
    use super::*;

    /// The windowing core for `ListView` virtualization: only the visible rows
    /// (+1 straddling the bottom) are in range, the range tracks scroll, clamps
    /// to the row count, and degenerate input yields an empty range.
    #[test]
    fn visible_row_range_windows_correctly() {
        // 100 rows x 20px, 200px viewport → 10 full rows + 1 partial.
        assert_eq!(ListView::visible_row_range(0.0, 200.0, 20.0, 100), (0, 11));
        // Scrolled 50px → first row = floor(50/20) = 2.
        assert_eq!(ListView::visible_row_range(50.0, 200.0, 20.0, 100), (2, 13));
        // Near the end → clamped to the row count.
        assert_eq!(
            ListView::visible_row_range(1900.0, 200.0, 20.0, 100),
            (95, 100)
        );
        // Scrolled past the end → empty range at the tail.
        assert_eq!(
            ListView::visible_row_range(5000.0, 200.0, 20.0, 100),
            (100, 100)
        );
        // Degenerate inputs → empty.
        assert_eq!(ListView::visible_row_range(0.0, 200.0, 20.0, 0), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, 200.0, 0.0, 100), (0, 0));
        assert_eq!(
            ListView::visible_row_range(f32::NAN, 200.0, 20.0, 100),
            (0, 0)
        );
    }

    extern "C" fn noop_row(_: RefAny, _: CallbackInfo, _: ListViewState, _: usize) -> Update {
        Update::DoNothing
    }

    fn empty_row() -> ListViewRow {
        ListViewRow {
            cells: DomVec::from_const_slice(&[]),
            height: None.into(),
        }
    }

    /// Rows must carry a click callback exactly when `on_row_click` is set —
    /// previously `dom()` wired nothing, so the hook was dead.
    #[test]
    #[allow(clippy::field_reassign_with_default)] // struct built incrementally / test setup; a
                                                  // struct literal is not clearer here
    fn rows_get_a_click_callback_only_when_on_row_click_is_set() {
        let mut lv = ListView::default();
        lv.rows = ListViewRowVec::from_vec(vec![empty_row(), empty_row()]);
        let on_row_click: ListViewOnRowClickCallbackType = noop_row;
        lv.set_on_row_click(RefAny::new(()), on_row_click);
        let dom = lv.dom();
        let clicks = |row: &Dom| {
            row.root
                .callbacks
                .as_ref()
                .iter()
                .filter(|cb| cb.event == EventFilter::Hover(HoverEventFilter::Click))
                .count()
        };
        // children = [header, rows]; each row div carries the MouseUp callback.
        let rows = dom.children.as_ref()[1].children.as_ref();
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(
                clicks(row),
                1,
                "row must carry the click callback when on_row_click is set"
            );
        }

        // Without the hook → no click callback (opt-in, no wasted dispatch).
        // The arrow-key handler stays: focus still moves between the rows.
        let mut bare = ListView::default();
        bare.rows = ListViewRowVec::from_vec(vec![empty_row()]);
        let dom2 = bare.dom();
        let rows2 = dom2.children.as_ref()[1].children.as_ref();
        assert_eq!(rows2.len(), 1);
        assert_eq!(clicks(&rows2[0]), 0, "no click callback when on_row_click is unset");
        assert_eq!(rows2[0].root.callbacks.as_ref().len(), 1, "only the key handler");
    }
}

#[cfg(test)]
mod lazy_load_tests {
    //! The lazy-load hook: a list that loads rows as the user scrolls must
    //! HEAR the scroll. The hook sat on the struct but `dom()` never wired
    //! it, so no app could ever be told to load more.
    use std::sync::{Arc, Mutex};

    use azul_core::{
        dom::{DomId, DomNodeId, NodeId},
        styled_dom::{NodeHierarchyItemId, StyledDom},
    };

    use super::*;
    use crate::widgets::roving::test_support as rv;

    type Log = Arc<Mutex<Vec<usize>>>;

    extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: ListViewState) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push(state.current_row_count);
        }
        Update::RefreshDom
    }

    fn rows(n: usize) -> ListViewRowVec {
        ListViewRowVec::from_vec(
            (0..n)
                .map(|_| ListViewRow {
                    cells: DomVec::from_const_slice(&[]),
                    height: None.into(),
                })
                .collect(),
        )
    }

    #[test]
    fn a_lazily_loaded_list_hears_a_settled_scroll_and_a_plain_one_does_not() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let dom = ListView::default()
            .with_rows(rows(3))
            .with_on_lazy_load_scroll(
                RefAny::new(log.clone()),
                record as ListViewOnLazyLoadScrollCallbackType,
            )
            .dom();
        let row_box = &dom.children.as_ref()[1];
        let events: Vec<EventFilter> = row_box
            .root
            .get_callbacks()
            .as_ref()
            .iter()
            .map(|cb| cb.event)
            .collect();
        assert_eq!(
            events,
            vec![EventFilter::Hover(HoverEventFilter::ScrollEnd)],
            "the row box reports a scroll once it settles - never the wheel itself, which the \
             page keeps"
        );
        let plain = ListView::default().with_rows(rows(3)).dom();
        assert!(
            plain.children.as_ref()[1]
                .root
                .get_callbacks()
                .as_ref()
                .is_empty(),
            "no hook, no listener"
        );

        // root (0) > header (no columns: no children) > row box.
        let styled = StyledDom::create_from_dom(dom);
        let hierarchy = styled.node_hierarchy.as_ref();
        let header = hierarchy[0]
            .first_child_id(NodeId::new(0))
            .expect("the header");
        let row_box = hierarchy[header.index()]
            .next_sibling_id()
            .expect("the row box");
        let target = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(row_box)),
        };
        let (update, _) = rv::fire(&styled, target, EventFilter::Hover(HoverEventFilter::ScrollEnd))
            .expect("the hook runs");
        assert_eq!(update, Update::RefreshDom, "the app's verdict is forwarded");
        assert_eq!(
            *log.lock().expect("log"),
            vec![3],
            "the app hears how many rows are loaded"
        );
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // exact float compares are deliberate here (saturation / identity
                            // checks)
mod autotest_generated {
    use azul_core::{
        dom::NodeType,
        menu::{MenuItem, MenuItemVec},
    };
    use azul_css::{
        dynamic_selector::{DynamicSelector, PseudoStateType, ThemeCondition},
        props::property::CssPropertyType,
    };

    use super::*;
    use crate::widgets::theme_probe;

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    fn cols(names: &[&str]) -> StringVec {
        StringVec::from_vec(names.iter().map(|s| AzString::from(*s)).collect::<Vec<_>>())
    }

    /// A row with `n` text cells (`n == 0` is allowed and deliberately used).
    fn row_with(n: usize) -> ListViewRow {
        ListViewRow {
            cells: DomVec::from_vec(
                (0..n)
                    .map(|i| {
                        Dom::create_text_do_not_use_without_block_level_wrapper(format!("c{i}"))
                    })
                    .collect::<Vec<_>>(),
            ),
            height: None.into(),
        }
    }

    fn px(v: f32) -> PixelValueNoPercent {
        PixelValueNoPercent {
            inner: PixelValue::px(v),
        }
    }

    extern "C" fn noop_row_cb(_: RefAny, _: CallbackInfo, _: ListViewState, _: usize) -> Update {
        Update::DoNothing
    }

    extern "C" fn noop_col_cb(_: RefAny, _: CallbackInfo, _: ListViewState, _: usize) -> Update {
        Update::DoNothing
    }

    /// The `[header, rows]` container pair every `ListView` DOM is built from.
    fn header_and_rows(dom: &Dom) -> (&Dom, &Dom) {
        let ch = dom.children.as_ref();
        assert_eq!(ch.len(), 2, "list view DOM = [header, rows]");
        (&ch[0], &ch[1])
    }

    /// The text of a text node, looking through the `<p>` block wrapper the
    /// label convention mandates (`p > text`).
    fn text_of(dom: &Dom) -> &str {
        match &dom.root.node_type {
            NodeType::Text(s) => s.as_ref().as_str(),
            NodeType::P => match dom.children.as_ref() {
                [only] => text_of(only),
                _ => panic!("a label <p> must wrap exactly one text node"),
            },
            _ => panic!("expected a text node"),
        }
    }

    // ------------------------------------------------------------------
    // `visible_row_range` — numeric core (zero / negative / NaN / limits)
    // ------------------------------------------------------------------

    /// Every degenerate input documented as "empty" really returns `(0, 0)`,
    /// including `-0.0` (which must count as non-positive, not as a valid height).
    #[test]
    fn visible_row_range_zero_and_degenerate_inputs_are_empty() {
        assert_eq!(ListView::visible_row_range(0.0, 100.0, 10.0, 0), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, 100.0, 0.0, 5), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, 100.0, -0.0, 5), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, 100.0, -10.0, 5), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, 0.0, 10.0, 5), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, -0.0, 10.0, 5), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, -100.0, 10.0, 5), (0, 0));
        assert_eq!(ListView::visible_row_range(0.0, 0.0, 0.0, 0), (0, 0));
    }

    /// A negative scroll offset (rubber-band / over-scroll) must clamp to the
    /// top window rather than wrapping through the `as usize` cast.
    #[test]
    fn visible_row_range_negative_scroll_clamps_to_the_top_window() {
        let top = ListView::visible_row_range(0.0, 200.0, 20.0, 100);
        assert_eq!(top, (0, 11), "10 full rows + 1 straddling the bottom edge");
        for s in [-0.0_f32, -1.0, -0.5, -1e9, -f32::MAX, -f32::MIN_POSITIVE] {
            assert_eq!(
                ListView::visible_row_range(s, 200.0, 20.0, 100),
                top,
                "negative scroll {s} must clamp to the top window"
            );
        }
    }

    /// NaN / ±inf in any float argument yields the documented empty range — no
    /// panic, no garbage index out of the float→int cast.
    #[test]
    fn visible_row_range_nan_and_infinite_inputs_are_empty() {
        for b in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                ListView::visible_row_range(b, 200.0, 20.0, 100),
                (0, 0),
                "scroll_y = {b}"
            );
            assert_eq!(
                ListView::visible_row_range(0.0, b, 20.0, 100),
                (0, 0),
                "viewport_height = {b}"
            );
            assert_eq!(
                ListView::visible_row_range(0.0, 200.0, b, 100),
                (0, 0),
                "row_height = {b}"
            );
        }
        // All-NaN with the largest possible row count is still empty.
        assert_eq!(
            ListView::visible_row_range(f32::NAN, f32::NAN, f32::NAN, usize::MAX),
            (0, 0)
        );
    }

    /// Scrolling past the end returns the empty tail range, and a `scroll_y`
    /// large enough to saturate the `as usize` cast takes the same path.
    #[test]
    fn visible_row_range_past_the_end_is_an_empty_tail_range() {
        // 10 rows x 20px = 200px of content; scrolling exactly to the end.
        assert_eq!(
            ListView::visible_row_range(200.0, 100.0, 20.0, 10),
            (10, 10)
        );
        assert_eq!(
            ListView::visible_row_range(1e9, 200.0, 20.0, 100),
            (100, 100)
        );
        // f32::MAX / 20 overflows usize; the saturating cast keeps it >= total.
        assert_eq!(
            ListView::visible_row_range(f32::MAX, 200.0, 20.0, 100),
            (100, 100)
        );
        // ... one float ULP before the end is still a live window.
        let (first, last) = ListView::visible_row_range(199.0, 100.0, 20.0, 10);
        assert!(first < last, "just before the end the range is non-empty");
        assert_eq!(last, 10, "and clamps to the row count");
    }

    /// A huge `total_rows` must not make the window huge — only the viewport
    /// decides how many rows are returned.
    #[test]
    fn visible_row_range_window_size_is_bounded_by_the_viewport_not_the_row_count() {
        for total in [1_usize, 2, 1000, u32::MAX as usize, usize::MAX] {
            let (first, last) = ListView::visible_row_range(0.0, 200.0, 20.0, total);
            assert_eq!(first, 0);
            assert_eq!(
                last,
                11.min(total),
                "window stays viewport-sized for total_rows = {total}"
            );
        }
    }

    /// Property: whatever the inputs, the returned window is well-ordered,
    /// clamped to the row count, and actually covers the visible strip.
    #[test]
    fn visible_row_range_window_always_covers_the_viewport() {
        let total = 1000_usize;
        for &h in &[1.0_f32, 7.5, 20.0, 33.3] {
            for &vp in &[1.0_f32, 17.0, 200.0, 999.0] {
                for &s in &[0.0_f32, 0.1, 19.0, 123.456, 5000.0] {
                    let (first, last) = ListView::visible_row_range(s, vp, h, total);
                    assert!(first <= last, "well-ordered range for ({s}, {vp}, {h})");
                    assert!(last <= total, "range clamps to the row count");
                    if first == last {
                        continue; // empty tail range: nothing to cover
                    }
                    let top = first as f32 * h;
                    let bottom = last as f32 * h;
                    assert!(top <= s, "window starts at or above scroll {s} (top {top})");
                    let needed = (s + vp).min(total as f32 * h);
                    assert!(
                        bottom >= needed,
                        "window bottom {bottom} must reach {needed} for ({s}, {vp}, {h})"
                    );
                }
            }
        }
    }

    /// KNOWN BUG — pinned deliberately, do NOT weaken to make it pass.
    ///
    /// `visible_row_range` computes `(viewport_height / row_height).ceil() as
    /// usize + 1` and then `first + visible`. The float→int cast *saturates* to
    /// `usize::MAX`, so the `+ 1` (and the later addition) overflow and panic
    /// under the default dev/test `overflow-checks`. Both inputs below are
    /// finite, positive and pass every existing guard. Expected safe behaviour
    /// is to saturate and clamp to `total_rows`, as the doc comment promises.
    #[test]
    fn visible_row_range_does_not_overflow_on_extreme_but_finite_input() {
        // Sub-pixel row height (degenerate zoom): 1000 / 1e-30 = 1e33, which
        // saturates the cast to usize::MAX -> `+ 1` overflows.
        assert_eq!(ListView::visible_row_range(0.0, 1000.0, 1e-30, 10), (0, 10));

        // `first + visible` overflows even when neither term alone saturates:
        // ~1e19 + ~1e19 > usize::MAX (~1.84e19).
        let (first, last) = ListView::visible_row_range(1.0e19, 1.0e19, 1.0, usize::MAX);
        assert!(first > 0, "a huge scroll lands deep in the list");
        assert_eq!(last, usize::MAX, "the window must clamp to the row count");
    }

    // ------------------------------------------------------------------
    // Constructors / setters — round-trip + invariants
    // ------------------------------------------------------------------

    #[test]
    fn create_sets_columns_and_leaves_everything_else_default() {
        let lv = ListView::create(cols(&["a", "b", "c"]));
        assert_eq!(lv.columns.len(), 3);
        assert_eq!(lv.columns.as_ref()[1].as_str(), "b");
        assert!(lv.rows.is_empty());
        assert!(lv.sorted_by.is_none());
        assert!(lv.content_height.is_none());
        assert!(lv.column_context_menu.is_none());
        assert!(lv.on_lazy_load_scroll.is_none());
        assert!(lv.on_column_click.is_none());
        assert!(lv.on_row_click.is_none());
        assert!(lv.selected_row.is_none());
        assert_eq!(lv.scroll_offset, PixelValueNoPercent::zero());

        // An empty column list is accepted, not rejected or defaulted.
        let empty = ListView::create(StringVec::from_const_slice(&[]));
        assert!(empty.columns.is_empty());
    }

    #[test]
    fn with_and_set_columns_replace_rather_than_append() {
        let b = cols(&["x", "y"]);
        let lv = ListView::default()
            .with_columns(cols(&["one"]))
            .with_columns(b.clone());
        assert_eq!(lv.columns, b, "the last write wins");

        let mut m = ListView::default();
        m.set_columns(b.clone());
        assert_eq!(m.columns, b);
        m.set_columns(StringVec::from_const_slice(&[]));
        assert!(m.columns.is_empty(), "columns can be cleared again");
    }

    /// Column names are opaque payload: empty strings, interior NULs, astral /
    /// ZWJ / RTL / combining sequences and very long strings must survive the
    /// builder byte-for-byte, and the DOM build as the input rule reads them (a
    /// NUL is U+FFFD in a text node, as in every text; nothing else changes).
    #[test]
    fn columns_round_trip_unicode_and_pathological_strings() {
        let names: Vec<String> = vec![
            String::new(),
            "\u{0}".to_string(),
            "🦀👨‍👩‍👧‍👦".to_string(),
            "مرحبا بالعالم".to_string(),
            "e\u{301}\u{301}\u{301}".to_string(),
            "\u{feff}leading BOM".to_string(),
            "line\nbreak\ttab".to_string(),
            "x".repeat(10_000),
        ];
        let sv = StringVec::from_vec(
            names
                .iter()
                .map(|s| AzString::from(s.clone()))
                .collect::<Vec<_>>(),
        );
        let lv = ListView::default().with_columns(sv);
        assert_eq!(lv.columns.len(), names.len());
        for (got, want) in lv.columns.iter().zip(names.iter()) {
            assert_eq!(got.as_str(), want.as_str(), "column name must round-trip");
        }

        let dom = lv.dom();
        let (header, _) = header_and_rows(&dom);
        let hdr = header.children.as_ref();
        assert_eq!(hdr.len(), names.len());
        for (col, want) in hdr.iter().zip(names.iter()) {
            let text = col.children.as_ref();
            assert_eq!(text.len(), 1, "each header cell holds one text node");
            assert_eq!(
                text_of(&text[0]),
                &*azul_css::input_chars::normalize_input_text(want)
            );
        }
    }

    #[test]
    fn with_and_set_rows_round_trip_including_empty_and_ragged_rows() {
        let lv = ListView::default().with_rows(ListViewRowVec::from_vec(vec![
            row_with(0),
            row_with(1),
            row_with(5),
        ]));
        assert_eq!(lv.rows.len(), 3);
        assert_eq!(lv.rows.as_ref()[0].cells.len(), 0);
        assert_eq!(lv.rows.as_ref()[2].cells.len(), 5);

        let mut m = ListView::default().with_rows(ListViewRowVec::from_vec(vec![row_with(2)]));
        m.set_rows(ListViewRowVec::from_const_slice(&[]));
        assert!(m.rows.is_empty(), "rows can be cleared again");
    }

    /// `sorted_by` is a raw column index with no validation — an out-of-range
    /// value is stored verbatim and must not break the DOM build.
    #[test]
    fn sorted_by_is_stored_verbatim_even_when_out_of_range() {
        for v in [None, Some(0_usize), Some(2), Some(usize::MAX)] {
            let lv = ListView::create(cols(&["a", "b"])).with_sorted_by(v.into());
            assert_eq!(
                lv.sorted_by.as_ref().copied(),
                v,
                "sorted_by is not validated against the column count"
            );
            let dom = lv.dom();
            let (header, _) = header_and_rows(&dom);
            assert_eq!(header.children.as_ref().len(), 2);
        }

        let mut m = ListView::default();
        m.set_sorted_by(Some(7_usize).into());
        assert_eq!(m.sorted_by.as_ref().copied(), Some(7));
        m.set_sorted_by(None.into());
        assert!(m.sorted_by.is_none(), "sorted_by can be reset to None");
    }

    /// The fixed-point `PixelValue` encoding saturates (NaN -> 0, ±inf -> the
    /// isize limits) instead of trapping, and the setter stores the value bit
    /// for bit.
    #[test]
    fn scroll_offset_round_trips_extreme_and_non_finite_values() {
        for v in [
            0.0_f32,
            -0.0,
            1.0,
            -1.0,
            0.001,
            -12345.678,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let p = px(v);
            let lv = ListView::default().with_scroll_offset(p);
            assert_eq!(lv.scroll_offset, p, "scroll_offset stored verbatim ({v})");
            let got = lv.scroll_offset.inner.number.get();
            assert!(
                got.is_finite(),
                "encoded offset stays finite for {v} (got {got})"
            );
        }

        assert_eq!(px(f32::NAN).inner.number.get(), 0.0, "NaN saturates to 0");
        assert!(px(f32::INFINITY).inner.number.get() > 0.0);
        assert!(px(f32::NEG_INFINITY).inner.number.get() < 0.0);

        let mut m = ListView::default();
        m.set_scroll_offset(px(5.0));
        m.set_scroll_offset(px(-5.0));
        assert_eq!(m.scroll_offset, px(-5.0), "the last write wins");
    }

    /// `PixelValueNoPercent` does not actually reject a `%` metric — the setter
    /// takes whatever it is handed. Pinned so a future validation change is a
    /// deliberate decision, not a silent one.
    #[test]
    fn scroll_offset_accepts_a_percent_metric_despite_the_type_name() {
        let percent = PixelValueNoPercent {
            inner: PixelValue::percent(50.0),
        };
        let lv = ListView::default().with_scroll_offset(percent);
        assert_eq!(lv.scroll_offset, percent);
        assert_eq!(lv.scroll_offset.inner.metric, SizeMetric::Percent);
    }

    #[test]
    fn content_height_wraps_in_some_and_has_no_clearing_setter() {
        let mut m = ListView::default();
        assert!(m.content_height.is_none(), "unset by default");
        for v in [0.0_f32, -1.0, f32::MAX, f32::NAN, f32::NEG_INFINITY] {
            let p = px(v);
            m.set_content_height(p);
            assert_eq!(m.content_height.as_ref(), Some(&p), "stores {v} verbatim");
            assert!(m
                .content_height
                .as_ref()
                .expect("just set")
                .inner
                .number
                .get()
                .is_finite());
        }
        assert!(
            m.content_height.is_some(),
            "Some() is sticky — no unset API"
        );

        let lv = ListView::default().with_content_height(px(42.0));
        assert_eq!(lv.content_height.as_ref(), Some(&px(42.0)));
    }

    #[test]
    fn column_context_menu_is_stored_and_replaced() {
        let mut m = ListView::default();
        assert!(m.column_context_menu.is_none());

        let empty_menu = Menu::create(MenuItemVec::from_const_slice(&[]));
        m.set_column_context_menu(empty_menu.clone());
        assert_eq!(
            m.column_context_menu.as_ref(),
            Some(&empty_menu),
            "an empty menu is accepted, not silently dropped"
        );

        let full = Menu::create(MenuItemVec::from_vec(vec![MenuItem::Separator; 256]));
        m.set_column_context_menu(full.clone());
        assert_eq!(
            m.column_context_menu.as_ref(),
            Some(&full),
            "last write wins"
        );
        assert!(
            m.column_context_menu.is_some(),
            "there is no way to unset it"
        );

        let lv = ListView::default().with_column_context_menu(full.clone());
        assert_eq!(lv.column_context_menu.as_ref(), Some(&full));
        // The menu is metadata only — it must not alter the DOM shape.
        let dom = lv.dom();
        let (header, rows) = header_and_rows(&dom);
        assert!(header.children.as_ref().is_empty());
        assert!(rows.children.as_ref().is_empty());
    }

    #[test]
    fn click_hook_setters_replace_rather_than_accumulate() {
        let rcb: ListViewOnRowClickCallbackType = noop_row_cb;
        let ccb: ListViewOnColumnClickCallbackType = noop_col_cb;

        let mut m = ListView::default();
        assert!(m.on_row_click.is_none());
        assert!(m.on_column_click.is_none());
        m.set_on_row_click(RefAny::new(1_u32), rcb);
        m.set_on_row_click(RefAny::new(2_u32), rcb);
        assert!(m.on_row_click.is_some());
        let mut payload = m.on_row_click.as_ref().expect("just set").refany.clone();
        assert_eq!(
            *payload.downcast_ref::<u32>().expect("u32 payload"),
            2,
            "the second registration replaces the first"
        );

        let lv = ListView::default()
            .with_on_row_click(RefAny::new(()), rcb)
            .with_on_column_click(RefAny::new(()), ccb);
        assert!(lv.on_row_click.is_some());
        assert!(lv.on_column_click.is_some());
        assert!(
            lv.on_lazy_load_scroll.is_none(),
            "unrelated hooks stay unset"
        );
    }

    // ------------------------------------------------------------------
    // `swap_with_default`
    // ------------------------------------------------------------------

    #[test]
    fn swap_with_default_moves_state_out_and_leaves_a_pristine_default() {
        let rcb: ListViewOnRowClickCallbackType = noop_row_cb;
        let mut lv = ListView::create(cols(&["a", "b"]))
            .with_rows(ListViewRowVec::from_vec(vec![row_with(1)]))
            .with_sorted_by(Some(1_usize).into())
            .with_scroll_offset(px(9.0))
            .with_content_height(px(1000.0))
            .with_column_context_menu(Menu::create(MenuItemVec::from_const_slice(&[])))
            .with_on_row_click(RefAny::new(()), rcb);

        let taken = lv.swap_with_default();
        assert_eq!(taken.columns.len(), 2);
        assert_eq!(taken.rows.len(), 1);
        assert_eq!(taken.sorted_by.as_ref().copied(), Some(1));
        assert_eq!(taken.scroll_offset, px(9.0));
        assert!(taken.content_height.is_some());
        assert!(taken.column_context_menu.is_some());
        assert!(taken.on_row_click.is_some());

        assert!(lv.columns.is_empty());
        assert!(lv.rows.is_empty());
        assert!(lv.sorted_by.is_none());
        assert_eq!(lv.scroll_offset, PixelValueNoPercent::zero());
        assert!(lv.content_height.is_none());
        assert!(lv.column_context_menu.is_none());
        assert!(lv.on_row_click.is_none());
        assert!(lv.on_column_click.is_none());
        assert!(lv.on_lazy_load_scroll.is_none());

        // Repeated swaps of an already-default value are a no-op, not a
        // double-free of the moved-out heap buffers.
        let again = lv.swap_with_default();
        assert!(again.columns.is_empty() && again.rows.is_empty());
        let third = lv.swap_with_default();
        assert!(third.columns.is_empty() && third.rows.is_empty());
        drop(taken);
    }

    // ------------------------------------------------------------------
    // `dom()` — shape + callback wiring
    // ------------------------------------------------------------------

    #[test]
    fn dom_shape_matches_the_column_and_row_counts() {
        let empty = ListView::default().dom();
        let (h, r) = header_and_rows(&empty);
        assert!(h.children.as_ref().is_empty());
        assert!(r.children.as_ref().is_empty());

        // Columns without rows and rows without columns are both legal.
        let no_rows = ListView::create(cols(&["a", "b"])).dom();
        let (h, r) = header_and_rows(&no_rows);
        assert_eq!(h.children.as_ref().len(), 2);
        assert!(r.children.as_ref().is_empty());

        let no_cols = ListView::default()
            .with_rows(ListViewRowVec::from_vec(vec![row_with(3)]))
            .dom();
        let (h, r) = header_and_rows(&no_cols);
        assert!(h.children.as_ref().is_empty());
        assert_eq!(r.children.as_ref().len(), 1);
        assert_eq!(
            r.children.as_ref()[0].children.as_ref().len(),
            3,
            "cells are rendered even with no matching column headers"
        );

        // Ragged rows keep their own cell counts (no padding to the column count).
        let ragged = ListView::create(cols(&["a", "b", "c"]))
            .with_rows(ListViewRowVec::from_vec(vec![
                row_with(0),
                row_with(1),
                row_with(3),
                row_with(7),
            ]))
            .dom();
        let (h, r) = header_and_rows(&ragged);
        assert_eq!(h.children.as_ref().len(), 3);
        let rows = r.children.as_ref();
        assert_eq!(rows.len(), 4);
        for (row, want) in rows.iter().zip([0_usize, 1, 3, 7]) {
            assert_eq!(row.children.as_ref().len(), want);
            for cell in row.children.as_ref() {
                assert_eq!(cell.children.as_ref().len(), 1, "one child per cell");
            }
        }
    }

    /// The wired-in `MouseUp` handler must receive the *right* index and a
    /// faithful snapshot of the list state — this exercises the exact
    /// `downcast_ref` path `on_list_view_{row,column}_click` take.
    #[test]
    fn dom_wires_click_payloads_with_the_right_index_and_state_snapshot() {
        let rcb: ListViewOnRowClickCallbackType = noop_row_cb;
        let ccb: ListViewOnColumnClickCallbackType = noop_col_cb;
        let lv = ListView::create(cols(&["c0", "c1"]))
            .with_rows(ListViewRowVec::from_vec(vec![
                row_with(2),
                row_with(2),
                row_with(2),
            ]))
            .with_sorted_by(Some(1_usize).into())
            .with_scroll_offset(px(-17.5))
            .with_on_row_click(RefAny::new(()), rcb)
            .with_on_column_click(RefAny::new(()), ccb);

        let dom = lv.dom();
        let (header, rows) = header_and_rows(&dom);

        for (i, col) in header.children.as_ref().iter().enumerate() {
            let cbs = col.root.callbacks.as_ref();
            assert_eq!(cbs.len(), 1);
            assert!(matches!(
                cbs[0].event,
                EventFilter::Hover(HoverEventFilter::Click)
            ));
            assert_eq!(cbs[0].callback.cb, on_list_view_column_click as usize);
            let mut any = cbs[0].refany.clone();
            let data = any
                .downcast_ref::<ColumnClickData>()
                .expect("ColumnClickData payload");
            assert_eq!(data.col_index, i, "each header carries its own index");
            assert_eq!(data.state.current_row_count, 3);
            assert_eq!(data.state.columns.len(), 2);
            assert_eq!(data.state.sorted_by.as_ref().copied(), Some(1));
            assert_eq!(data.state.scroll_offset, px(-17.5));
            assert!(data.on_column_click.is_some());
        }

        for (i, row) in rows.children.as_ref().iter().enumerate() {
            let cbs = row.root.callbacks.as_ref();
            assert_eq!(cbs.len(), 2, "the click and the arrow-key callback");
            assert!(matches!(
                cbs[0].event,
                EventFilter::Hover(HoverEventFilter::Click)
            ));
            assert_eq!(cbs[0].callback.cb, on_list_view_row_click as usize);
            let mut any = cbs[0].refany.clone();
            let data = any
                .downcast_ref::<RowClickData>()
                .expect("RowClickData payload");
            assert_eq!(data.row_index, i, "each row carries its own index");
            assert_eq!(data.state.current_row_count, 3);
            assert!(data.on_row_click.is_some());
        }
    }

    /// Row and column hooks are wired independently — setting one must not
    /// attach a dispatcher to the other.
    #[test]
    fn click_callbacks_are_wired_per_hook_and_only_when_set() {
        let rcb: ListViewOnRowClickCallbackType = noop_row_cb;
        let ccb: ListViewOnColumnClickCallbackType = noop_col_cb;

        let bare = ListView::create(cols(&["a", "b"])).dom();
        let (h, _) = header_and_rows(&bare);
        for col in h.children.as_ref() {
            assert!(
                col.root.callbacks.as_ref().is_empty(),
                "no hook, no dispatch"
            );
        }

        let row_only = ListView::create(cols(&["a"]))
            .with_rows(ListViewRowVec::from_vec(vec![row_with(1)]))
            .with_on_row_click(RefAny::new(()), rcb)
            .dom();
        let is_click =
            |cb: &CoreCallbackData| cb.event == EventFilter::Hover(HoverEventFilter::Click);
        let (h, r) = header_and_rows(&row_only);
        assert!(h.children.as_ref()[0].root.callbacks.as_ref().is_empty());
        assert_eq!(
            r.children.as_ref()[0]
                .root
                .callbacks
                .as_ref()
                .iter()
                .filter(|&cb| is_click(cb))
                .count(),
            1
        );

        let col_only = ListView::create(cols(&["a"]))
            .with_rows(ListViewRowVec::from_vec(vec![row_with(1)]))
            .with_on_column_click(RefAny::new(()), ccb)
            .dom();
        let (h, r) = header_and_rows(&col_only);
        assert_eq!(h.children.as_ref()[0].root.callbacks.as_ref().len(), 1);
        assert!(
            !r.children.as_ref()[0]
                .root
                .callbacks
                .as_ref()
                .iter()
                .any(is_click),
            "a column hook must not attach a row click"
        );
    }

    /// A wrong-typed payload must make the internal handlers bail out rather
    /// than reinterpreting foreign memory. `CallbackInfo` cannot be built here
    /// without the full `LayoutWindow` harness, so this pins the guard that
    /// runs *before* any `CallbackInfo` use: the `downcast_ref` type check.
    #[test]
    fn click_handler_payload_downcast_rejects_foreign_types() {
        let mut wrong = RefAny::new(0_u64);
        assert!(
            wrong.downcast_ref::<RowClickData>().is_none(),
            "handler must not accept a foreign payload type"
        );
        assert!(wrong.downcast_ref::<ColumnClickData>().is_none());

        // ... and a RowClickData payload is not mistaken for a ColumnClickData.
        let mut row_payload = RefAny::new(RowClickData {
            row_index: 0,
            first_row: 0,
            total_rows: 0,
            row_px: 24,
            windowed: false,
            state: ListViewState {
                columns: StringVec::from_const_slice(&[]),
                sorted_by: None.into(),
                current_row_count: 0,
                scroll_offset: PixelValueNoPercent::zero(),
                current_scroll_position: LogicalPosition::zero(),
                current_content_height: LogicalSize::zero(),
                first_visible_row: 0,
                end_visible_row: 0,
                total_rows: 0,
            },
            on_row_click: None.into(),
        });
        assert!(row_payload.downcast_ref::<ColumnClickData>().is_none());
        assert!(row_payload.downcast_ref::<RowClickData>().is_some());
    }

    #[test]
    fn dom_builds_every_cell_of_a_64_by_64_table() {
        const N_COLS: usize = 64;
        const N_ROWS: usize = 64;
        let rcb: ListViewOnRowClickCallbackType = noop_row_cb;
        let names = (0..N_COLS)
            .map(|i| AzString::from(format!("col{i}")))
            .collect::<Vec<_>>();
        let rows = (0..N_ROWS).map(|_| row_with(N_COLS)).collect::<Vec<_>>();
        let dom = ListView::create(StringVec::from_vec(names))
            .with_rows(ListViewRowVec::from_vec(rows))
            .with_on_row_click(RefAny::new(()), rcb)
            .dom();

        let (h, r) = header_and_rows(&dom);
        assert_eq!(h.children.as_ref().len(), N_COLS);
        assert_eq!(r.children.as_ref().len(), N_ROWS);
        for row in r.children.as_ref() {
            assert_eq!(row.children.as_ref().len(), N_COLS);
            assert_eq!(row.root.callbacks.as_ref().len(), 2, "click + arrow keys");
        }
    }

    // ------------------------------------------------------------------
    // Interactive states — the theme's contribution
    // ------------------------------------------------------------------

    /// The property types of the declarations on `node` gated on `state`,
    /// split into the light half (no theme condition) and the dark twins
    /// (gated on the dark theme as well). Each entry carries its position in
    /// declaration order, and both halves are sorted by type so they line up.
    /// `(property type, count)` per declaration kind — one vec for the light
    /// state rules on a node, one for their dark twins. Named because clippy's
    /// `type_complexity` (pedantic, on in this crate) refuses the tuple inline.
    type StateCounts = Vec<(CssPropertyType, usize)>;

    fn state_halves(node: &Dom, state: PseudoStateType) -> (StateCounts, StateCounts) {
        let mut light = Vec::new();
        let mut dark = Vec::new();
        for (i, (p, conds)) in node.root.style.iter_inline_properties().enumerate() {
            let conds = conds.as_ref();
            // Keyboard focus raises `:focus` and `:focus-visible` together.
            let gated_on_state = conds.iter().any(|c| {
                matches!(c, DynamicSelector::PseudoState(s) if *s == state
                    || (state == PseudoStateType::Focus && *s == PseudoStateType::FocusVisible))
            });
            if !gated_on_state {
                continue;
            }
            let dark_gated = conds
                .iter()
                .any(|c| matches!(c, DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark)));
            if dark_gated {
                dark.push((p.get_type(), i));
            } else {
                light.push((p.get_type(), i));
            }
        }
        light.sort();
        dark.sort();
        (light, dark)
    }

    /// The hover / pressed / focus rules live in the theme modules
    /// (`themes::flat::list_view_look`, `themes::flora::list_view_look`),
    /// light AND dark - nothing else in this suite would notice if a look
    /// silently dropped a state or its dark twin. So this asks what a
    /// rendered column title and row actually carry in each theme, per state,
    /// light and dark.
    #[test]
    fn every_header_and_row_state_carries_its_dark_twin_in_both_themes() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = ListView::create(cols(&["a"]))
                .with_rows(ListViewRowVec::from_vec(vec![row_with(1)]))
                .with_theme(theme)
                .dom();
            let (header, rows) = header_and_rows(&dom);
            let header_item = &header.children.as_ref()[0];
            let row = &rows.children.as_ref()[0];

            // (what, node, state, whether it declares rules in that state)
            let expected = [
                // a hovered title lights up
                ("header item", header_item, PseudoStateType::Hover, true),
                // a pressed one sinks
                ("header item", header_item, PseudoStateType::Active, true),
                // a header does not take focus
                ("header item", header_item, PseudoStateType::Focus, false),
                // a hovered row washes
                ("row", row, PseudoStateType::Hover, true),
                // the focused row is ringed
                ("row", row, PseudoStateType::Focus, true),
                // a row is chosen on release, not on press
                ("row", row, PseudoStateType::Active, false),
            ];

            for (what, node, state, declares) in expected {
                let (light, dark) = state_halves(node, state);
                assert_eq!(
                    !light.is_empty(),
                    declares,
                    "{theme:?} {what} {state:?}: light rules {light:?}",
                );
                let types = |half: &[(CssPropertyType, usize)]| {
                    half.iter().map(|(t, _)| *t).collect::<Vec<_>>()
                };
                assert_eq!(
                    types(light.as_slice()),
                    types(dark.as_slice()),
                    "{theme:?} {what} {state:?}: every light rule needs a dark twin on the same \
                     property, or the {what} keeps its light-mode look on a dark surface",
                );
                // Inline CSS is last-wins, so a twin must FOLLOW its light rule
                // or dark mode would never see it.
                for ((t, light_at), (_, dark_at)) in light.iter().zip(&dark) {
                    assert!(
                        light_at < dark_at,
                        "{theme:?} {what} {state:?} {t}: the dark twin is declared before its \
                         light rule, so the light rule wins in dark mode",
                    );
                }
            }

            // And the dark declarations really are gated, not unconditional.
            assert!(
                !theme_probe::dark(row).is_empty() && !theme_probe::dark(header_item).is_empty(),
                "{theme:?}: the theme contributed no dark-mode declarations at all"
            );
        }
    }
}

/// WAI-ARIA APG single-select listbox (P2-12): the rows are ONE Tab stop and
/// the arrow keys move focus - and the selection - between them.
#[cfg(test)]
mod roving_tabindex_tests {
    use azul_core::{
        dom::{DomId, DomNodeId, NodeId, TabIndex},
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::VirtualKeyCode,
    };

    use super::*;
    use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

    /// Every row index an `on_row_click` hears.
    struct RowLog {
        seen: Vec<usize>,
    }

    extern "C" fn record_row(
        mut data: RefAny,
        _: CallbackInfo,
        _: ListViewState,
        row: usize,
    ) -> Update {
        if let Some(mut log) = data.downcast_mut::<RowLog>() {
            log.seen.push(row);
        }
        Update::RefreshDom
    }

    fn rows_heard(log: &mut RefAny) -> Vec<usize> {
        log.downcast_ref::<RowLog>()
            .expect("payload must still be a RowLog")
            .seen
            .clone()
    }

    fn empty_rows(n: usize) -> ListViewRowVec {
        ListViewRowVec::from_vec(
            (0..n)
                .map(|_| ListViewRow {
                    cells: DomVec::from_const_slice(&[]),
                    height: None.into(),
                })
                .collect::<Vec<_>>(),
        )
    }

    /// A one-column list of `n` cell-less rows, with `on_row_click` logging
    /// into `log` when one is given.
    fn list(n: usize, log: Option<&RefAny>) -> ListView {
        let lv = ListView::create(StringVec::from_vec(vec![AzString::from("name")]))
            .with_rows(empty_rows(n));
        match log {
            Some(log) => {
                let rcb: ListViewOnRowClickCallbackType = record_row;
                lv.with_on_row_click(log.clone(), rcb)
            }
            None => lv,
        }
    }

    /// A plain tab stop, the list, another plain tab stop. Flattened: root 0,
    /// before 1, list container 2, header 3, column 4 (> label `<p>` 5 > text
    /// 6), rows container 7, row `i` at `8 + i`, after at `8 + n`.
    fn page(lv: ListView) -> StyledDom {
        let stop = || Dom::create_div().with_tab_index(TabIndex::Auto);
        let page = Dom::create_div().with_children(vec![stop(), lv.dom(), stop()].into());
        StyledDom::create_from_dom(page)
    }

    fn node(idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    fn before() -> DomNodeId {
        node(1)
    }

    fn row(i: usize) -> DomNodeId {
        node(8 + i)
    }

    fn after(n: usize) -> DomNodeId {
        node(8 + n)
    }

    fn press_row(
        styled: &StyledDom,
        i: usize,
        key: VirtualKeyCode,
        held: &[VirtualKeyCode],
    ) -> (Update, Vec<CallbackChange>) {
        rv::press(styled, row(i), key, held)
            .expect("every list row must carry a key handler for the arrow keys")
    }

    #[test]
    fn with_no_row_selected_tab_lands_on_the_first_row_and_the_next_tab_leaves_the_list() {
        let styled = page(list(4, None));
        assert_eq!(
            rv::tab_walk(&styled, Some(before()), true, 2),
            vec![row(0), after(4)],
            "the list is ONE tab stop, not one per row",
        );
        assert_eq!(
            rv::tab_walk(&styled, Some(after(4)), false, 2),
            vec![row(0), before()],
        );
    }

    #[test]
    fn tab_lands_on_the_selected_row_and_an_out_of_range_selection_falls_back_to_the_first() {
        let styled = page(list(4, None).with_selected_row(Some(2_usize).into()));
        assert_eq!(
            rv::tab_walk(&styled, Some(before()), true, 2),
            vec![row(2), after(4)],
        );
        assert_eq!(
            rv::tab_walk(&styled, Some(after(4)), false, 2),
            vec![row(2), before()],
        );

        let styled = page(list(4, None).with_selected_row(Some(9_usize).into()));
        assert_eq!(
            rv::tab_walk(&styled, Some(before()), true, 2),
            vec![row(0), after(4)],
        );
    }

    #[test]
    fn set_selected_row_and_with_selected_row_agree() {
        let mut lv = list(3, None);
        lv.set_selected_row(Some(1_usize).into());
        assert_eq!(lv.selected_row.as_ref().copied(), Some(1));
        let lv = lv.with_selected_row(None.into());
        assert!(lv.selected_row.is_none());
    }

    #[test]
    fn arrow_down_on_a_row_focuses_and_selects_the_next_row() {
        let mut log = RefAny::new(RowLog { seen: Vec::new() });
        let styled = page(list(4, Some(&log)));

        let (update, changes) = press_row(&styled, 0, VirtualKeyCode::Down, &[]);

        assert_eq!(rows_heard(&mut log), vec![1], "selection follows focus");
        assert_eq!(update, Update::RefreshDom, "the app's verdict is forwarded");
        assert_eq!(rv::focus_request(&changes), Some(row(1)));
        assert!(rv::prevented(&changes));
    }

    #[test]
    fn home_and_end_jump_to_the_ends_and_up_and_down_hold_there() {
        use azul_core::window::VirtualKeyCode as K;

        // (focused row, key, selected row - or None when nothing moves)
        for (from, key, to) in [
            (2, K::Up, Some(1)),
            (1, K::Down, Some(2)),
            (2, K::Home, Some(0)),
            (1, K::End, Some(3)),
            (0, K::Up, None),
            (3, K::Down, None),
            (0, K::Home, None),
            (3, K::End, None),
        ] {
            let mut log = RefAny::new(RowLog { seen: Vec::new() });
            let styled = page(list(4, Some(&log)));
            let (_, changes) = press_row(&styled, from, key, &[]);
            assert!(
                rv::prevented(&changes),
                "{key:?} on row {from} must stay inside the list"
            );
            match to {
                Some(to) => {
                    assert_eq!(rows_heard(&mut log), vec![to], "{key:?} on row {from}");
                    assert_eq!(rv::focus_request(&changes), Some(row(to)));
                }
                None => {
                    assert!(
                        rows_heard(&mut log).is_empty(),
                        "{key:?} at the end re-selected row {from}"
                    );
                    assert_eq!(rv::focus_request(&changes), None);
                }
            }
        }
    }

    #[test]
    fn after_an_arrow_the_focused_row_is_the_only_tab_stop() {
        let log = RefAny::new(RowLog { seen: Vec::new() });
        let mut styled = page(list(4, Some(&log)));
        let (_, changes) = press_row(&styled, 0, VirtualKeyCode::End, &[]);
        rv::apply_tab_index_writes(&mut styled, &changes);
        assert_eq!(
            rv::tab_walk(&styled, Some(before()), true, 2),
            vec![row(3), after(4)],
        );
        assert_eq!(
            rv::tab_walk(&styled, Some(row(3)), false, 1),
            vec![before()],
        );
    }

    #[test]
    fn a_list_without_on_row_click_still_moves_focus_with_the_arrows() {
        let styled = page(list(3, None));
        let (update, changes) = press_row(&styled, 0, VirtualKeyCode::Down, &[]);
        assert_eq!(update, Update::DoNothing);
        assert_eq!(rv::focus_request(&changes), Some(row(1)));
        assert!(rv::prevented(&changes));
    }

    #[test]
    fn sideways_modified_and_unused_keys_on_a_row_are_not_consumed() {
        use azul_core::window::VirtualKeyCode as K;

        for (key, held) in [
            (K::Left, None),
            (K::Right, None),
            (K::Tab, None),
            (K::Down, Some(K::LAlt)),
            (K::Up, Some(K::LControl)),
            (K::Down, Some(K::LShift)),
            (K::End, Some(K::LWin)),
        ] {
            let mut log = RefAny::new(RowLog { seen: Vec::new() });
            let styled = page(list(3, Some(&log)));
            let held: Vec<K> = held.into_iter().collect();
            let (update, changes) = press_row(&styled, 1, key, &held);
            assert_eq!(update, Update::DoNothing);
            assert!(
                rows_heard(&mut log).is_empty(),
                "{held:?}+{key:?} selected a row"
            );
            assert!(
                changes.is_empty(),
                "{held:?}+{key:?} must not be consumed: {changes:?}"
            );
        }
    }

    // ------------------------------------------------------------------
    // Accessibility: every row is an ITEM of the list (each row declared the
    // `List` role itself) and the selected one says so - also LIVE when an
    // arrow moves the selection, before the app rebuilds.
    // ------------------------------------------------------------------

    #[test]
    fn every_row_is_a_list_item_and_the_selected_one_says_so() {
        use azul_core::a11y::{
            AccessibilityRole::ListItem,
            AccessibilityState::{Selected, Unselected},
        };

        let styled = page(list(3, None).with_selected_row(Some(1_usize).into()));
        for i in 0..3 {
            assert_eq!(
                rv::declared(&styled, row(i)),
                Some((
                    ListItem,
                    if i == 1 { vec![Selected] } else { vec![Unselected] }
                )),
                "row {i}",
            );
        }
    }

    #[test]
    fn an_arrow_announces_the_row_it_selects() {
        use azul_core::a11y::AccessibilityState::{Selected, Unselected};

        let log = RefAny::new(RowLog { seen: Vec::new() });
        let styled = page(list(3, Some(&log)));
        let (_, changes) = press_row(&styled, 0, VirtualKeyCode::Down, &[]);
        assert_eq!(
            rv::announced_states(&changes),
            vec![
                (row(0), vec![Unselected]),
                (row(1), vec![Selected]),
                (row(2), vec![Unselected]),
            ],
        );
    }
}

/// The list FOLLOWS the app theme (the user, 2026-10-08: "the list view in
/// AzDrive (and in general?) doesn't follow the theme"). It painted one
/// hard-coded look under every theme - a #FCFCFC field, a white-to-grey
/// header, black titles, no stripes and no selection - so under flora it was
/// a flat island, and under flat it was not even flat's (Office 2010's)
/// paper. Now each theme paints the whole list in its own colours, by day
/// and by night: the ground, the header band and its titles, the stripes,
/// the selection; and every text reads.
#[cfg(test)]
mod theme_tests {
    use azul_css::{dynamic_selector::PseudoStateType, system::DarkLightMode};

    use super::*;
    use crate::widgets::themes::{
        decl, flat, flora,
        theme_blocks::checks::{under, BOTH},
        theme_checks as tc, UiTheme,
    };

    fn cols(names: &[&str]) -> StringVec {
        StringVec::from_vec(names.iter().map(|s| AzString::from(*s)).collect::<Vec<_>>())
    }

    /// One row of the caller's own cells (spans, as the C example builds them).
    fn row(cells: &[&str]) -> ListViewRow {
        ListViewRow {
            cells: DomVec::from_vec(
                cells
                    .iter()
                    .map(|t| Dom::create_span_with_text(AzString::from(*t)))
                    .collect::<Vec<_>>(),
            ),
            height: None.into(),
        }
    }

    /// Four files sorted by their size, the fourth selected: rows 1 and 3 are
    /// the stripes, row 3 is the selection AND the list's Tab stop.
    fn files() -> ListView {
        ListView::create(cols(&["Name", "Size", "Type"]))
            .with_rows(ListViewRowVec::from_vec(vec![
                row(&["report.pdf", "2 MB", "PDF"]),
                row(&["photo.png", "4 MB", "Image"]),
                row(&["notes.txt", "1 KB", "Text"]),
                row(&["budget.xlsx", "340 KB", "Sheet"]),
            ]))
            .with_sorted_by(Some(1_usize).into())
            .with_selected_row(Some(3_usize).into())
    }

    fn header(dom: &Dom) -> &Dom {
        &dom.children.as_ref()[0]
    }

    fn rows(dom: &Dom) -> &[Dom] {
        dom.children.as_ref()[1].children.as_ref()
    }

    /// A column header's title (`<p>`).
    fn title(column: &Dom) -> &Dom {
        &column.children.as_ref()[0]
    }

    fn fill(node: &Dom, dark: bool) -> Option<ColorU> {
        tc::background(node, dark).as_ref().and_then(tc::bg_color)
    }

    fn layers(node: &Dom, dark: bool) -> Vec<StyleBackgroundContent> {
        tc::background(node, dark)
            .map(|p| tc::bg_layers(&p))
            .unwrap_or_default()
    }

    fn property(node: &Dom, ty: CssPropertyType) -> Option<CssProperty> {
        tc::resolve(node, ty, false, None)
    }

    fn right_rule(node: &Dom, dark: bool) -> Option<ColorU> {
        tc::resolve(node, CssPropertyType::BorderRightColor, dark, None)
            .as_ref()
            .and_then(tc::border_color)
    }

    #[test]
    fn under_either_theme_an_empty_list_is_that_themes_field_in_its_ink() {
        for theme in BOTH {
            let (paper, ink) = match theme {
                UiTheme::Flat => ([flat::LIGHT_PG, flat::DARK_PG], [flat::LIGHT_INK, flat::DARK_INK]),
                UiTheme::Flora => (
                    [flora::LIGHT_FLD, flora::DARK_FLD],
                    [flora::LIGHT_INK, flora::DARK_INK],
                ),
            };
            under(theme, || {
                let dom = ListView::create(cols(&["Name"])).dom();
                for (i, dark) in [false, true].into_iter().enumerate() {
                    assert_eq!(
                        fill(&dom, dark),
                        Some(paper[i]),
                        "{theme:?} (dark: {dark}): the list's ground"
                    );
                    assert_eq!(
                        tc::text_color(&dom, dark),
                        Some(ink[i]),
                        "{theme:?} (dark: {dark}): the list's ink"
                    );
                }
            });
        }
    }

    #[test]
    fn every_colour_a_list_paints_is_one_of_its_themes() {
        for theme in BOTH {
            under(theme, || {
                let foreign = tc::foreign_colours(&files().dom(), theme);
                assert!(
                    foreign.is_empty(),
                    "a list built for {theme:?} paints colours its theme does not have:\n  {}",
                    foreign.join("\n  ")
                );
            });
        }
    }

    #[test]
    fn a_selected_row_wears_its_themes_selection_by_day_and_by_night() {
        for theme in BOTH {
            under(theme, || {
                let dom = files().dom();
                let picked = &rows(&dom)[3];
                for dark in [false, true] {
                    match theme {
                        UiTheme::Flat => {
                            let (top, foot, rim) = if dark {
                                (
                                    flat::DARK_SELECTION_TOP,
                                    flat::DARK_SELECTION_BOTTOM,
                                    flat::DARK_SELECTION_BORDER,
                                )
                            } else {
                                (
                                    flat::LIGHT_SELECTION_TOP,
                                    flat::LIGHT_SELECTION_BOTTOM,
                                    flat::LIGHT_SELECTION_BORDER,
                                )
                            };
                            assert_eq!(
                                layers(picked, dark),
                                vec![decl::face(top, foot)],
                                "flat (dark: {dark}): Office 2010's light-blue selection face"
                            );
                            assert_eq!(
                                tc::border_top_color(picked, dark, None),
                                Some(rim),
                                "flat (dark: {dark}): in its blue rim"
                            );
                        }
                        UiTheme::Flora => {
                            let (wash, ink) = if dark {
                                (flora::DARK_ACC, flora::DARK_ON_ACC)
                            } else {
                                (flora::LIGHT_SOFT, flora::LIGHT_DEEP)
                            };
                            assert_eq!(
                                fill(picked, dark),
                                Some(wash),
                                "flora (dark: {dark}): the accent's wash (flora.css ::selection)"
                            );
                            assert_eq!(
                                tc::text_color(picked, dark),
                                Some(ink),
                                "flora (dark: {dark}): written in the wash's own ink"
                            );
                        }
                    }
                    assert_ne!(
                        layers(&rows(&dom)[2], dark),
                        layers(picked, dark),
                        "{theme:?} (dark: {dark}): an unselected row is not the selection"
                    );
                }
            });
        }
    }

    #[test]
    fn every_other_row_is_striped_in_its_themes_band() {
        for theme in BOTH {
            let band = match theme {
                UiTheme::Flat => [flat::LIGHT_SUR, flat::DARK_SUR],
                UiTheme::Flora => [flora::LIGHT_SUR, flora::DARK_SUR],
            };
            under(theme, || {
                let dom = files().dom();
                for (i, dark) in [false, true].into_iter().enumerate() {
                    assert_eq!(
                        fill(&rows(&dom)[1], dark),
                        Some(band[i]),
                        "{theme:?} (dark: {dark}): the second row is a stripe"
                    );
                    for plain in [0, 2] {
                        assert_eq!(
                            fill(&rows(&dom)[plain], dark),
                            None,
                            "{theme:?} (dark: {dark}): row {plain} lies on the list's ground"
                        );
                    }
                }
            });
        }
    }

    #[test]
    fn the_header_is_its_themes_band_and_flora_titles_the_columns_in_garamond_capitals() {
        for theme in BOTH {
            under(theme, || {
                let dom = files().dom();
                let band = header(&dom);
                let name = &band.children.as_ref()[0];
                let size = &band.children.as_ref()[1];
                for dark in [false, true] {
                    let (face, ink, rule, accent) = match (theme, dark) {
                        (UiTheme::Flat, false) => (
                            decl::face(flat::LIGHT_RT, flat::LIGHT_RB),
                            flat::LIGHT_INK2,
                            flat::LIGHT_SEP,
                            flat::LIGHT_ACC,
                        ),
                        (UiTheme::Flat, true) => (
                            decl::face(flat::DARK_RT, flat::DARK_RB),
                            flat::DARK_INK2,
                            flat::DARK_SEP,
                            flat::DARK_SOFT,
                        ),
                        (UiTheme::Flora, false) => (
                            flora::RAISED_FACE_LIGHT,
                            flora::LIGHT_INTRO,
                            flora::LIGHT_SEP,
                            flora::LIGHT_ACC,
                        ),
                        (UiTheme::Flora, true) => (
                            flora::RAISED_FACE_DARK,
                            flora::DARK_INTRO,
                            flora::DARK_SEP,
                            flora::DARK_GLOW,
                        ),
                    };
                    assert_eq!(layers(band, dark), vec![face], "{theme:?} (dark: {dark}): the band");
                    assert_eq!(
                        tc::text_color(title(name), dark),
                        Some(ink),
                        "{theme:?} (dark: {dark}): a column's title"
                    );
                    assert_eq!(
                        right_rule(name, dark),
                        Some(rule),
                        "{theme:?} (dark: {dark}): the separator between two columns"
                    );
                    assert_eq!(
                        tc::text_color(title(size), dark),
                        Some(accent),
                        "{theme:?} (dark: {dark}): the sorted column's title is the accent"
                    );
                    assert_eq!(
                        tc::text_color(&size.children.as_ref()[1], dark),
                        Some(accent),
                        "{theme:?} (dark: {dark}): and so is its sort arrow"
                    );
                }
                if theme == UiTheme::Flora {
                    assert_eq!(
                        property(title(name), CssPropertyType::FontFamily),
                        Some(CssProperty::const_font_family(flora::FONT_CAPS)),
                        "flora sets its chrome in EB Garamond"
                    );
                    assert_eq!(
                        property(title(name), CssPropertyType::TextTransform),
                        Some(CssProperty::TextTransform(StyleTextTransform::Uppercase.into())),
                        "in capitals"
                    );
                }
            });
        }
    }

    #[test]
    fn every_text_of_a_list_reads_at_least_two_to_one_in_both_themes_by_day_and_by_night() {
        let mut bad = Vec::new();
        for theme in BOTH {
            for mode in [DarkLightMode::Light, DarkLightMode::Dark] {
                bad.extend(crate::widgets::theme_contrast::findings_under(
                    theme,
                    mode,
                    "list_view",
                    || files().dom(),
                ));
                bad.extend(crate::widgets::theme_contrast::findings_under(
                    theme,
                    mode,
                    "list_view (empty)",
                    || ListView::create(cols(&["Name", "Size"])).dom(),
                ));
            }
        }
        assert!(bad.is_empty(), "{} text(s) do not read:\n  {}", bad.len(), bad.join("\n  "));
    }

    fn layers_in(node: &Dom, dark: bool, state: Option<PseudoStateType>) -> Vec<StyleBackgroundContent> {
        tc::resolve(node, CssPropertyType::BackgroundContent, dark, state)
            .map(|p| tc::bg_layers(&p))
            .unwrap_or_default()
    }

    #[test]
    fn a_list_without_a_theme_follows_the_app_theme_and_set_theme_pins_it() {
        assert_eq!(files().theme, OptionUiTheme::None, "a fresh list follows the app");
        let mut pinned = files();
        pinned.set_theme(UiTheme::Flora);
        assert_eq!(pinned.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(
            files().with_theme(UiTheme::Flora).theme,
            pinned.theme,
            "set_theme and with_theme agree"
        );
    }

    #[test]
    fn a_list_that_follows_the_app_theme_is_the_pinned_list_of_that_theme() {
        use crate::widgets::themes::theme_blocks::checks::assert_follows_the_app_theme;
        assert_follows_the_app_theme(
            "list_view",
            || files().dom(),
            |t: UiTheme| files().with_theme(t).dom(),
        );
        assert_follows_the_app_theme(
            "list_view (empty)",
            || ListView::create(cols(&["Name"])).dom(),
            |t: UiTheme| ListView::create(cols(&["Name"])).with_theme(t).dom(),
        );
    }

    #[test]
    fn a_pinned_list_carries_no_other_themes_block_whatever_the_app_theme() {
        use crate::widgets::themes::{style_kit::FLORA_CLASS, theme_blocks::checks::theme_names};
        for app in BOTH {
            for pin in BOTH {
                let dom = under(app, || files().with_theme(pin).dom());
                assert!(
                    theme_names(&dom).is_empty(),
                    "pinned to {pin:?} under {app:?}: carries the blocks {:?}",
                    theme_names(&dom)
                );
                assert_eq!(
                    tc::has_class(&dom, FLORA_CLASS),
                    pin == UiTheme::Flora,
                    "pinned to {pin:?} under {app:?}: the marker is the pin's"
                );
            }
        }
    }

    #[test]
    fn a_list_declares_its_structure_once_for_every_theme() {
        for theme in BOTH {
            let dom = under(theme, || files().dom());
            tc::assert_structure_is_shared(
                &alloc::format!("list view, built for {}", theme.name()),
                &dom,
                &[],
            );
        }
    }

    #[test]
    fn a_lists_rows_wash_under_the_pointer_and_its_tab_stop_rings_on_focus_in_both_themes() {
        for theme in BOTH {
            under(theme, || {
                let dom = files().dom();
                tc::assert_theme_invariants(&alloc::format!("list view ({})", theme.name()), &dom);
                let stop = &rows(&dom)[3];
                for dark in [false, true] {
                    assert!(
                        tc::has_focus_ring(stop, dark),
                        "{theme:?} (dark: {dark}): the Tab stop rings on focus"
                    );
                    for plain in [0, 1] {
                        let node = &rows(&dom)[plain];
                        assert_ne!(
                            layers_in(node, dark, Some(PseudoStateType::Hover)),
                            layers_in(node, dark, None),
                            "{theme:?} (dark: {dark}): row {plain} answers the pointer"
                        );
                    }
                    assert_eq!(
                        layers_in(stop, dark, Some(PseudoStateType::Hover)),
                        layers_in(stop, dark, None),
                        "{theme:?} (dark: {dark}): the selection keeps its face under the pointer"
                    );
                }
            });
        }
    }
}

// A window of a long list: the rows handed in and two spacers, the place of a row in the whole list,
// the keys that aim outside the window.
#[cfg(test)]
#[path = "list_view_window_test.rs"]
mod list_view_window_test;

// The rules between the columns and the rows they run through.
#[cfg(test)]
#[path = "list_view_test.rs"]
mod list_view_test;
