//! Summary list widget - a list of summaries, each a title line, a second
//! line and a preview: a mail window's middle pane (Outlook 2010's message
//! list), a notes app's note list. A search field with scope buttons over it,
//! the sort header ("Arrange by: Date" and the "Newest on top" toggle), then
//! the rows, grouped under headers ("Today", "Yesterday"), each row an icon
//! beside its title in bold when unread, the subject, a preview line, the
//! date at the right and a mark (a flag, or a pin). Named `SummaryList` until
//! wave 7; its fields still use the mail words.
//!
//! THOUSANDS OF ROWS: the list is virtualised. The app hands it the WINDOW
//! of rows it rendered ([`SummaryList::rows`], starting at
//! [`SummaryList::first_row`] of [`SummaryList::total_rows`]) and every row's
//! height ([`SummaryList::row_height`]); the list draws spacers for the rows
//! above and below the window, and when a scroll settles it tells the app
//! which rows are now in view (`on_scroll`, [`SummaryListEventKind::Scroll`]:
//! `ListView::visible_row_range` over the scroll box's offset and size) so
//! the app rebuilds with those rows. The scroll box listens for the SETTLED
//! gesture, never the wheel, which stays the page's.
//!
//! FIXED HEIGHTS (opt in with [`SummaryList::fixed_heights`]): the position of a row in the whole
//! list is only known when every row has the height the list assumes. With fixed heights a message
//! row is exactly [`SummaryList::row_height`] tall and a group strip exactly
//! [`SummaryList::group_height`] (both in px at text scale 1.0, drawn in `rem`, so they grow with
//! the system's text size and the text inside them still fits), the app names the slots of its group
//! strips ([`SummaryList::group_slots`]) and the list then knows where every row of the WHOLE list
//! stands: the spacers add up to the height of the list whichever window is drawn (the list does not
//! jump when the window slides) and the first row the scroll report names is the row at the top
//! edge, exactly, at every text scale. Without it the heights are estimates (`row_height` for
//! every row, the strips included) and the report is only as good as the estimate.
//!
//! THE APP OWNS THE SELECTION: a row carries [`SummaryRow::selected`], a
//! click or an arrow reports [`SummaryListEventKind::Select`] with the
//! modifiers held, and the shared list selection model
//! ([`crate::widgets::list_selection::ListSelection::select`], keyed by the
//! row's index in the whole list)
//! turns that into the next selection (plain: this row; Ctrl: toggle it;
//! Shift: the range from the anchor). The app stores it and rebuilds.
//!
//! KEYBOARD (WAI-ARIA APG listbox): the message rows are ONE Tab stop - the
//! selected row, or the first. Up / Down move to the neighbouring message
//! (group headers are skipped), Home / End to the first / last row of the
//! list (asking the app for a window it has not rendered), PageUp / PageDown
//! by a box's worth of rows; a plain move selects (Shift extends, Ctrl moves
//! focus alone). Enter opens the row, Delete deletes it, the flag button
//! flags it, Ctrl+A (Cmd+A) asks the app to select every row, and a right
//! click, the Menu key or Shift+F10 asks it for the row's menu. The two are
//! kinds of the `on_select` hook ([`SummaryListEventKind::SelectAll`],
//! [`SummaryListEventKind::ContextMenu`]); the app selects the row first when
//! it is not in the selection. A finger's press-and-hold is the long press.
//!
//! Key types: [`SummaryList`], [`SummaryRow`], [`SummaryListEvent`];
//! the selection is a [`crate::widgets::list_selection::ListSelection`].

use alloc::vec::Vec;

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{
        Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClass::Class, IdOrClassVec,
        TabIndex,
    },
    events::FocusEventFilter,
    refany::{OptionRefAny, RefAny},
    window::VirtualKeyCode,
};
use azul_css::{
    corety::U64Vec,
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut,
    props::{
        basic::{length::FloatValue, pixel::PixelValue},
        layout::{
            LayoutAlignItems, LayoutBoxSizing, LayoutDisplay, LayoutFlexDirection,
            LayoutFlexGrow, LayoutFlexShrink, LayoutFlexWrap, LayoutHeight, LayoutMinHeight,
            LayoutMinWidth, LayoutOverflow, LayoutWidth,
        },
        property::CssProperty,
        style::{StyleCursor, StyleUserSelect},
    },
    AzString, StringVec,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::{
        button::{
            hide_disabled_reason, show_disabled_reason, Button, ButtonOnClickCallbackType, DisabledReason,
        },
        list_view::{scroll_settled_hook, scroll_window_of, ListView},
        roving::{self, Step},
        segmented::{Segmented, SegmentedOnChangeCallbackType, SegmentedState},
        text_input::{
            OnTextInputReturn, TextInput, TextInputOnTextInputCallbackType, TextInputState,
            TextInputValid,
        },
        tile::{TILE_COLUMN_BASE, TILE_ICON_BASE, TILE_LINE_BASE},
    },
};

#[path = "summary_list_slots.rs"]
mod slot_map;
use slot_map::{measured_scale, SlotMap, ROOT_PX};

static LIST_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-summary-list"))];
static TOOLBAR_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-toolbar",
))];
static SEARCH_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-search",
))];
static SCOPES_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-scopes",
))];
static SORT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-sort",
))];
static SORT_FIELD_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-sort-field",
))];
static SORT_DIRECTION_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-sort-direction",
))];
static ROWS_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-rows",
))];
static SPACER_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-spacer",
))];
static ROW_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-row",
))];
/// The class string of [`ROW_CLASS`], for the key handler to find the rows.
const ROW_CLASS_NAME: &str = "__azul-native-summary-list-row";
static ROW_UNREAD_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-row-unread",
))];
static ROW_SELECTED_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-row-selected",
))];
static GROUP_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-group",
))];
/// The class string of [`GROUP_CLASS`], for the scroll report to measure a strip.
const GROUP_CLASS_NAME: &str = "__azul-native-summary-list-group";
static ICON_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-icon",
))];
static TEXT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-text",
))];
static FROM_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-from",
))];
static SUBJECT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-subject",
))];
static PREVIEW_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-preview",
))];
static META_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-meta",
))];
static DATE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-date",
))];
static MARKS_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-marks",
))];
static ATTACHMENT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-attachment",
))];
static FLAG_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-flag",
))];
static FLAGGED_GLYPH_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-flagged",
))];
static SENDER_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-sender",
))];
static SENDER_MARK_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-sender-mark",
))];
static DOT_SLOT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-dot-slot",
))];
static DOT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-summary-list-unread-dot",
))];

/// What happened in the list.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SummaryListEventKind {
    /// Row clicked or selected via keyboard (`index`, `id`, and modifiers: `shift` extends from anchor, `ctrl` toggles); see `select`.
    Select,
    /// A row was double-clicked or Enter was pressed on it: open it.
    Open,
    /// A row's flag was clicked: flag or unflag it.
    Flag,
    /// Delete was pressed on a row: delete it.
    Delete,
    /// The "Arrange by" field was clicked: `text` is the field; the app
    /// opens a menu of fields.
    Sort,
    /// The direction toggle was clicked: reverse the order.
    SortDirection,
    /// The search box changed: `text` is its text.
    Search,
    /// A scope button was clicked: `index`.
    Scope,
    /// A scroll settled: the rows `index..end` are in view - render them. With
    /// [`SummaryList::fixed_heights`] `index` is the row at the top edge, exactly.
    Scroll,
    /// A row was pressed and held (a phone's long press): `index` and `id` name it; the app opens
    /// its quick-action sheet.
    LongPress,
    /// A row was right-clicked, or the Menu key or Shift+F10 was pressed on it: `index` and `id`
    /// name it. The app opens its menu for the selection, and selects the row first when it is
    /// not in the selection. Reported through the `on_select` hook.
    ContextMenu,
    /// Ctrl+A (Cmd+A) was pressed: the app selects every row (`ListSelection::select_all` with
    /// `total_rows`). Reported through the `on_select` hook.
    SelectAll,
}

/// One action in the list: what, on which row, with what.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryListEvent {
    /// The search text (`Search`) or the sort field (`Sort`); empty otherwise.
    pub text: AzString,
    /// The row's id (`Select`, `Open`, `Flag`, `Delete`, `LongPress`, `ContextMenu`, `SelectAll`); 0 otherwise.
    pub id: u64,
    /// The row's index in the whole list (`Select`, `Open`, `Flag`,
    /// `Delete`, `LongPress`, `ContextMenu`, `SelectAll`), the first row in view (`Scroll`), the scope (`Scope`); 0
    /// otherwise.
    pub index: usize,
    /// One past the last row in view (`Scroll`); 0 otherwise.
    pub end: usize,
    /// What happened.
    pub kind: SummaryListEventKind,
    /// `Select`: Shift was held.
    pub shift: bool,
    /// `Select`: the primary modifier was held (Cmd on macOS, Ctrl elsewhere).
    pub ctrl: bool,
}

impl SummaryListEvent {
    /// A `kind` event on row `index` (id `id`), no text, no modifiers.
    ///
    /// # Arguments
    ///
    /// * `kind` - Kind parameter (`SummaryListEventKind`, passed as `SummaryListEventKind`).
    /// * `index` - Zero-based item index (for example `0` for the first item).
    /// * `id` - Id value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SummaryListEvent` instance ready for configuration or use.
    #[must_use]
    pub const fn create(kind: SummaryListEventKind, index: usize, id: u64) -> Self {
        Self {
            text: AzString::from_const_str(""),
            id,
            index,
            end: 0,
            kind,
            shift: false,
            ctrl: false,
        }
    }
}

/// Callback invoked for an action in the list.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Event payload `SummaryListEvent` describing the user action or widget state transition.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type SummaryListOnEventCallbackType =
    extern "C" fn(RefAny, CallbackInfo, SummaryListEvent) -> Update;
impl_widget_callback!(
    SummaryListOnEvent,
    OptionSummaryListOnEvent,
    SummaryListOnEventCallback,
    SummaryListOnEventCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        SummaryListOnEventCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: SUMMARY_LIST_ON_EVENT_INVOKER,
    invoker_ty:     AzSummaryListOnEventCallbackInvoker,
    thunk_fn:       az_summary_list_on_event_callback_thunk,
    setter_fn:      AzApp_setSummaryListOnEventCallbackInvoker,
    from_handle_fn: AzSummaryListOnEventCallback_createFromHostHandle,
    from_handle_byref_fn: AzSummaryListOnEventCallback_createFromHostHandleByref,
    extra_args:     [ event: SummaryListEvent ],
}

/// What a row of the list is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum SummaryRowKind {
    /// A message.
    #[default]
    Message,
    /// A group header ("Today", "Last week"): its `subject` is the title;
    /// it is not selectable and the arrow keys skip it.
    Group,
}

/// Semantic role of the trailing mark on a message row (such as a mail follow-up flag, a note pin, or none); pressing any mark emits `SummaryListEventKind::Flag`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum SummaryListMark {
    /// The follow-up flag on every row ("Flag" / "Unflag"): a mail list.
    #[default]
    Flag,
    /// Pin indicator shown only on pinned rows (for example, an `"Unpin"` action in a notes list), where the row's `flagged` field reflects its pinned state.
    Pin,
    /// No mark on any row.
    None,
}

impl SummaryListMark {
    /// The glyph of a row's mark (`Dom::create_icon` name), set (`on`) or
    /// not; empty when such a row carries no mark.
    #[must_use]
    pub const fn icon(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Flag, true) => "flag",
            (Self::Flag, false) => "outlined_flag",
            (Self::Pin, true) => "push_pin",
            (Self::Pin, false) | (Self::None, _) => "",
        }
    }

    /// The mark's name: what a press on it does ("Unflag", "Pin"); empty
    /// when such a row carries no mark.
    #[must_use]
    pub const fn name(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Flag, true) => "Unflag",
            (Self::Flag, false) => "Flag",
            (Self::Pin, true) => "Unpin",
            (Self::Pin, false) | (Self::None, _) => "",
        }
    }

    /// The key of [`Self::name`] in the engine's words (`crate::engine_words`): what the mark says in the window's language.
    const fn key(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Flag, true) => "azul-list-unflag",
            (Self::Flag, false) => "azul-list-flag",
            (Self::Pin, true) => "azul-action-unpin",
            (Self::Pin, false) | (Self::None, _) => "",
        }
    }
}

/// One row of the list: a message, or a group header.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryRow {
    /// The message's id, reported back with every action on the row.
    pub id: u64,
    /// The sender ("Google Mail-Team").
    pub from: AzString,
    /// The subject; a group header's title.
    pub subject: AzString,
    /// The first line of the body, or empty for none.
    pub preview: AzString,
    /// The date as the app writes it ("Mi 21:12", "30.09.2026").
    pub date: AzString,
    /// The row's glyph (a `Dom::create_icon` name: "mail", "drafts",
    /// "reply"), or empty for none.
    pub icon: AzString,
    /// A message or a group header.
    pub kind: SummaryRowKind,
    /// Not read yet: the sender and subject in bold.
    pub unread: bool,
    /// Flagged for follow-up: the flag is filled.
    pub flagged: bool,
    /// Carries an attachment: the paper clip.
    pub has_attachment: bool,
    /// Drawn and announced as selected.
    pub selected: bool,
    /// What a screen reader says for the row, when the list's own "<from>: <subject>" is too little
    /// ("unread, Iris Takahashi, Planning meeting moved to 14:00, Thursday 4"). Empty: the list's own.
    pub accessible_name: AzString,
    /// The full text of the date, shown as a tooltip while the pointer rests on the row's date
    /// ("Thursday, 4 December 2026, 14:03"). Empty: no tooltip.
    pub tooltip: AzString,
}

impl SummaryRow {
    /// A read, unflagged message `id` from `from` about `subject`.
    ///
    /// # Arguments
    ///
    /// * `id` - Id value as `u64` (for example `0` or `1`).
    /// * `from` - From string (for example `"Hello"`).
    /// * `subject` - Subject string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SummaryRow` instance ready for configuration or use.
    #[must_use]
    pub const fn create(id: u64, from: AzString, subject: AzString) -> Self {
        Self {
            id,
            from,
            subject,
            preview: AzString::from_const_str(""),
            date: AzString::from_const_str(""),
            icon: AzString::from_const_str(""),
            kind: SummaryRowKind::Message,
            unread: false,
            flagged: false,
            has_attachment: false,
            selected: false,
            accessible_name: AzString::from_const_str(""),
            tooltip: AzString::from_const_str(""),
        }
    }

    /// A group header titled `title`.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A new `SummaryRow` instance initialized via `create_group` (for example `SummaryRow::create_group(...)`).
    #[must_use]
    pub const fn create_group(title: AzString) -> Self {
        let mut row = Self::create(0, AzString::from_const_str(""), title);
        row.kind = SummaryRowKind::Group;
        row
    }

    /// The preview line.
    #[must_use]
    pub fn with_preview(mut self, preview: AzString) -> Self {
        self.preview = preview;
        self
    }

    /// The date text.
    #[must_use]
    pub fn with_date(mut self, date: AzString) -> Self {
        self.date = date;
        self
    }

    /// The row's glyph.
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.icon = icon;
        self
    }

    /// Not read yet.
    #[must_use]
    pub const fn with_unread(mut self, unread: bool) -> Self {
        self.unread = unread;
        self
    }

    /// Flagged for follow-up.
    #[must_use]
    pub const fn with_flagged(mut self, flagged: bool) -> Self {
        self.flagged = flagged;
        self
    }

    /// Carries an attachment.
    #[must_use]
    pub const fn with_attachment(mut self, has_attachment: bool) -> Self {
        self.has_attachment = has_attachment;
        self
    }

    /// Selected.
    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// What a screen reader says for the row.
    #[must_use]
    pub fn with_accessible_name(mut self, accessible_name: AzString) -> Self {
        self.accessible_name = accessible_name;
        self
    }

    /// The tooltip of the row's date.
    #[must_use]
    pub fn with_tooltip(mut self, tooltip: AzString) -> Self {
        self.tooltip = tooltip;
        self
    }
}

impl_option!(
    SummaryRow,
    OptionSummaryRow,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);
impl_vec!(
    SummaryRow,
    SummaryRowVec,
    SummaryRowVecDestructor,
    SummaryRowVecDestructorType,
    SummaryRowVecSlice,
    OptionSummaryRow
);
impl_vec_clone!(SummaryRow, SummaryRowVec, SummaryRowVecDestructor);
impl_vec_debug!(SummaryRow, SummaryRowVec);
impl_vec_mut!(SummaryRow, SummaryRowVec);

/// The message list: a search row, the sort header (both optional) and the rows in view.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct SummaryList {
    /// Visible slice of rows currently in view, starting at `first_row` within the full list.
    pub rows: SummaryRowVec,
    /// The scope buttons over the rows ("All", "Unread"), or empty for
    /// none.
    pub scopes: StringVec,
    /// The slots of the group strips in the whole list (the index of each strip among the
    /// `total_rows` rows), ascending: what the list needs, with `fixed_heights`, to know where
    /// every row of the whole list stands. Empty: the list has no strips.
    pub group_slots: U64Vec,
    /// The search box's text.
    pub search: AzString,
    /// The search box's prompt when it is empty ("Search Inbox (Ctrl+E)").
    pub search_placeholder: AzString,
    /// The sort header's caption ("Arrange by:").
    pub sort_label: AzString,
    /// The field the rows are sorted by ("Date").
    pub sort_field: AzString,
    /// The direction toggle's text ("Newest on top").
    pub sort_direction_label: AzString,
    /// A row was clicked or reached with the keyboard.
    pub on_select: OptionSummaryListOnEvent,
    /// A row was double-clicked or Enter pressed on it.
    pub on_open: OptionSummaryListOnEvent,
    /// A row's flag was clicked.
    pub on_flag: OptionSummaryListOnEvent,
    /// Delete was pressed on a row.
    pub on_delete: OptionSummaryListOnEvent,
    /// The sort field or the direction toggle was clicked.
    pub on_sort: OptionSummaryListOnEvent,
    /// The search box changed.
    pub on_search: OptionSummaryListOnEvent,
    /// A scope button was clicked.
    pub on_scope: OptionSummaryListOnEvent,
    /// A scroll settled: the rows in view changed.
    pub on_scroll: OptionSummaryListOnEvent,
    /// A row was pressed and held (a phone's long press).
    pub on_long_press: OptionSummaryListOnEvent,
    /// The whole list's row count (group headers included).
    pub total_rows: usize,
    /// The index of `rows[0]` in the whole list.
    pub first_row: usize,
    /// A message row's height in px at text scale 1.0: what the spacers and the scroll window are
    /// computed from. With `fixed_heights` the rows are exactly this tall; without it, it is the
    /// estimate for every row, the group strips included.
    pub row_height: usize,
    /// A group strip's height in px at text scale 1.0, used with `fixed_heights`: the strips are
    /// exactly this tall.
    pub group_height: usize,
    /// The active scope.
    pub scope: usize,
    /// What the mark at a row's end stands for (the flag by default).
    pub mark: SummaryListMark,
    /// Widget theme override pinned via `with_theme`, or `None` to follow the application theme.
    pub theme: crate::widgets::themes::OptionUiTheme,
    /// Newest first ("Newest on top"); the toggle shows the other text
    /// when unset.
    pub sort_descending: bool,
    /// The rows and the strips have the exact heights `row_height` and `group_height` (in `rem`,
    /// so they follow the text size), the spacers are computed from the strips' `group_slots`, and
    /// the scroll report names the row at the top edge exactly. Off: the rows are as tall as their
    /// content and the heights are estimates.
    pub fixed_heights: bool,
    /// The search row and the sort header stand over the rows (the default). Off: the list is
    /// its rows only, for a phone whose search is the command line at its foot and whose order is
    /// a command of its ribbon.
    pub header: bool,
    /// A dot instead of the glyph column: an unread row has a small dot in the margin and a read row has
    /// none, so the text starts further left. The rows' `icon` is not drawn then, and a flagged row of a
    /// list without a mark shows the flag as a glyph. Off (the default): the glyph column.
    pub unread_dot: bool,
}

/// What a theme decides about a message list: the SKIN of each part, laid
/// over the part's base (the list's structure, the same in every theme:
/// `SUMMARY_LIST_*_BASE`) by [`build`].
pub(crate) struct SummaryListLook {
    /// The list.
    pub list: Vec<CssPropertyWithConditions>,
    /// The search row.
    pub toolbar: Vec<CssPropertyWithConditions>,
    /// The box around the search input.
    pub search: Vec<CssPropertyWithConditions>,
    /// The box around the scope buttons.
    pub scopes: Vec<CssPropertyWithConditions>,
    /// The sort header.
    pub sort: Vec<CssPropertyWithConditions>,
    /// The rows box.
    pub rows: Vec<CssPropertyWithConditions>,
    /// A message row at rest, hover and focus included.
    pub row: Vec<CssPropertyWithConditions>,
    /// Added to an unread row.
    pub row_unread: Vec<CssPropertyWithConditions>,
    /// Added to a selected row.
    pub row_selected: Vec<CssPropertyWithConditions>,
    /// A group header row.
    pub group: Vec<CssPropertyWithConditions>,
    /// The row's glyph.
    pub icon: Vec<CssPropertyWithConditions>,
    /// The sender line.
    pub from: Vec<CssPropertyWithConditions>,
    /// The sender line when unread.
    pub from_unread: Vec<CssPropertyWithConditions>,
    /// The subject line.
    pub subject: Vec<CssPropertyWithConditions>,
    /// The preview line.
    pub preview: Vec<CssPropertyWithConditions>,
    /// The date.
    pub date: Vec<CssPropertyWithConditions>,
    /// The paper clip.
    pub attachment: Vec<CssPropertyWithConditions>,
    /// The unread dot (its shape is the base's; the look gives the round corners and the colour).
    pub unread_dot: Vec<CssPropertyWithConditions>,
    /// The box around the flag button.
    pub flag: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the list, if it has one.
    pub marker: Option<&'static str>,
}

// ---- the base: the list's structure, in every theme ----

/// The list: a column that takes its pane and lets its rows box shrink.
pub(crate) static SUMMARY_LIST_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
];

/// A strip of the list (the search row, the sort header, a group header):
/// one row, centred on its midline, never growing, its text never selected
/// by a drag.
pub(crate) static SUMMARY_LIST_STRIP_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The sort header: a strip whose direction goes to a line of its own when
/// the column is narrower than its three parts, rather than cutting the
/// caption or breaking a link over two lines.
pub(crate) static SUMMARY_LIST_SORT_STRIP_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_wrap(LayoutFlexWrap::Wrap)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The search box takes the rest of the search row.
pub(crate) static SUMMARY_LIST_SEARCH_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
];

/// The sort direction takes the rest of the sort header, never less than
/// its label: in a narrow column the caption before it gives way, the label
/// never wraps.
pub(crate) static SUMMARY_LIST_SORT_DIRECTION_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// The scope buttons keep their size.
pub(crate) static SUMMARY_LIST_FIXED_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// The sender's name and the mark behind it: the name shortens, the mark does not.
static SUMMARY_LIST_SENDER_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
];

/// The width of the slot the unread dot stands in, px.
const DOT_SLOT_PX: isize = 12;
/// The side of the unread dot, px.
const DOT_PX: isize = 8;

/// The slot of the unread dot, in place of the glyph column: a fixed width, so that the text of every row starts
/// at one place whether the row is unread or not.
pub(crate) static SUMMARY_LIST_DOT_SLOT_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(DOT_SLOT_PX))),
];

/// The unread dot: a small box that keeps its size; the look rounds it and paints it.
pub(crate) static SUMMARY_LIST_DOT_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(DOT_PX))),
    CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(DOT_PX))),
];

/// The rows box: the rest of the list, scrolling.
pub(crate) static SUMMARY_LIST_ROWS_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Auto)),
];

/// A spacer standing in for the rows outside the window: its height is the
/// rows' (set per list), and it never shrinks.
pub(crate) static SUMMARY_LIST_SPACER_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// A message row: the glyph, the text column and the meta column on one
/// line, a click target whose text a drag never selects.
pub(crate) static SUMMARY_LIST_ROW_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Default)),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The meta column (date, clip, flag): set at the row's end, keeping its
/// size.
pub(crate) static SUMMARY_LIST_META_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::End)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

impl SummaryList {
    /// A list of `rows`, all of them (the window is the whole list), with
    /// no scopes, no search text, sorted by "Date", newest on top.
    ///
    /// # Arguments
    ///
    /// * `rows` - Rows parameter (`SummaryRowVec`, passed as `SummaryRowVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SummaryList` instance ready for configuration or use.
    #[must_use]
    pub fn create(rows: SummaryRowVec) -> Self {
        let total_rows = rows.as_ref().len();
        Self {
            rows,
            scopes: StringVec::from_const_slice(&[]),
            group_slots: U64Vec::from_const_slice(&[]),
            search: AzString::from_const_str(""),
            search_placeholder: AzString::from_const_str("Search"),
            sort_label: AzString::tr("azul-list-arrange"),
            sort_field: AzString::tr("azul-list-date"),
            sort_direction_label: AzString::tr("azul-list-newest"),
            on_select: None.into(),
            on_open: None.into(),
            on_flag: None.into(),
            on_delete: None.into(),
            on_sort: None.into(),
            on_search: None.into(),
            on_scope: None.into(),
            on_scroll: None.into(),
            on_long_press: None.into(),
            total_rows,
            first_row: 0,
            row_height: 48,
            group_height: 24,
            scope: 0,
            mark: SummaryListMark::Flag,
            theme: crate::widgets::themes::OptionUiTheme::None,
            sort_descending: true,
            fixed_heights: false,
            header: true,
            unread_dot: false,
        }
    }

    /// The window: `rows` are rows `first_row..` of a list of `total_rows`.
    pub const fn set_window(&mut self, first_row: usize, total_rows: usize) {
        self.first_row = first_row;
        self.total_rows = total_rows;
    }

    /// Builder method for `set_window`.
    #[must_use]
    pub const fn with_window(mut self, first_row: usize, total_rows: usize) -> Self {
        self.set_window(first_row, total_rows);
        self
    }

    /// A message row's height in px at text scale 1.0.
    pub const fn set_row_height(&mut self, row_height: usize) {
        self.row_height = row_height;
    }

    /// Builder method for `set_row_height`.
    #[must_use]
    pub const fn with_row_height(mut self, row_height: usize) -> Self {
        self.set_row_height(row_height);
        self
    }

    /// A group strip's height in px at text scale 1.0 (used with `fixed_heights`).
    pub const fn set_group_height(&mut self, group_height: usize) {
        self.group_height = group_height;
    }

    /// Builder method for `set_group_height`.
    #[must_use]
    pub const fn with_group_height(mut self, group_height: usize) -> Self {
        self.set_group_height(group_height);
        self
    }

    /// The slots of the group strips in the whole list, ascending (used with `fixed_heights`).
    /// At most 65,536 are taken; the rest are dropped with a diagnostic.
    pub fn set_group_slots(&mut self, group_slots: U64Vec) {
        self.group_slots = group_slots;
    }

    /// Builder method for `set_group_slots`.
    #[must_use]
    pub fn with_group_slots(mut self, group_slots: U64Vec) -> Self {
        self.set_group_slots(group_slots);
        self
    }

    /// Whether the rows and the strips have exact heights and the list knows where every row of
    /// the whole list stands: see the module's FIXED HEIGHTS.
    pub const fn set_fixed_heights(&mut self, fixed_heights: bool) {
        self.fixed_heights = fixed_heights;
    }

    /// Builder method for `set_fixed_heights`.
    #[must_use]
    pub const fn with_fixed_heights(mut self, fixed_heights: bool) -> Self {
        self.set_fixed_heights(fixed_heights);
        self
    }

    /// Shows the search row and the sort header over the rows (the default) or leaves them out.
    pub const fn set_header(&mut self, header: bool) {
        self.header = header;
    }

    /// Builder method for `set_header`.
    #[must_use]
    pub const fn with_header(mut self, header: bool) -> Self {
        self.set_header(header);
        self
    }

    /// An unread row wears a dot in the margin, and no row has a glyph column (the default is the glyph column).
    pub const fn set_unread_dot(&mut self, unread_dot: bool) {
        self.unread_dot = unread_dot;
    }

    /// Builder method for `set_unread_dot`.
    #[must_use]
    pub const fn with_unread_dot(mut self, unread_dot: bool) -> Self {
        self.set_unread_dot(unread_dot);
        self
    }

    /// What the mark at a row's end stands for.
    pub const fn set_mark(&mut self, mark: SummaryListMark) {
        self.mark = mark;
    }

    /// Builder method for `set_mark`.
    #[must_use]
    pub const fn with_mark(mut self, mark: SummaryListMark) -> Self {
        self.set_mark(mark);
        self
    }

    /// The scope buttons and the active one.
    pub fn set_scopes(&mut self, scopes: StringVec, active: usize) {
        self.scopes = scopes;
        self.scope = active;
    }

    /// Builder method for `set_scopes`.
    #[must_use]
    pub fn with_scopes(mut self, scopes: StringVec, active: usize) -> Self {
        self.set_scopes(scopes, active);
        self
    }

    /// The search box's text.
    pub fn set_search(&mut self, search: AzString) {
        self.search = search;
    }

    /// Builder method for `set_search`.
    #[must_use]
    pub fn with_search(mut self, search: AzString) -> Self {
        self.set_search(search);
        self
    }

    /// The search box's prompt.
    pub fn set_search_placeholder(&mut self, placeholder: AzString) {
        self.search_placeholder = placeholder;
    }

    /// Builder method for `set_search_placeholder`.
    #[must_use]
    pub fn with_search_placeholder(mut self, placeholder: AzString) -> Self {
        self.set_search_placeholder(placeholder);
        self
    }

    /// The sort header: its caption, the field and the direction.
    pub fn set_sort(&mut self, label: AzString, field: AzString, descending: bool) {
        self.sort_label = label;
        self.sort_field = field;
        self.sort_descending = descending;
    }

    /// Builder method for `set_sort`.
    #[must_use]
    pub fn with_sort(mut self, label: AzString, field: AzString, descending: bool) -> Self {
        self.set_sort(label, field, descending);
        self
    }

    /// The direction toggle's text.
    pub fn set_sort_direction_label(&mut self, label: AzString) {
        self.sort_direction_label = label;
    }

    /// Builder method for `set_sort_direction_label`.
    #[must_use]
    pub fn with_sort_direction_label(mut self, label: AzString) -> Self {
        self.set_sort_direction_label(label);
        self
    }

    /// Pin the widget theme; unset, the list follows the app theme.
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// A row was clicked or reached with the keyboard.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_select` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_select<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_select = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_select`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_select` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on select` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_select<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_select(data, cb);
        self
    }

    /// A row was double-clicked or Enter pressed on it.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_open` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_open<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_open = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_open`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_open` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on open` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_open<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_open(data, cb);
        self
    }

    /// A row's flag was clicked.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_flag` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_flag<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_flag = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_flag`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_flag` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on flag` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_flag<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_flag(data, cb);
        self
    }

    /// Delete was pressed on a row.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_delete` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_delete<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_delete = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_delete`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_delete` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on delete` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_delete<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_delete(data, cb);
        self
    }

    /// The sort field or the direction toggle was clicked.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_sort` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_sort<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_sort = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_sort`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_sort` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on sort` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_sort<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_sort(data, cb);
        self
    }

    /// The search box changed.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_search` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_search<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_search = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_search`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_search` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on search` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_search<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_search(data, cb);
        self
    }

    /// A scope button was clicked.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_scope` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_scope<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_scope = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_scope`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_scope` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on scope` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_scope<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_scope(data, cb);
        self
    }

    /// A scroll settled: the rows in view changed.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_scroll` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_scroll<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_scroll = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// Builder method for `set_on_scroll`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_scroll` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on scroll` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_scroll<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_scroll(data, cb);
        self
    }

    /// A row was pressed and held: the app opens its quick-action sheet on `index` and `id`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::set_on_long_press` (`SummaryListOnEventCallback` callback wrapper).
    pub fn set_on_long_press<C: Into<SummaryListOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_long_press = OptionSummaryListOnEvent::Some(SummaryListOnEvent::create(data, cb));
    }

    /// `set_on_long_press` for the builder chain.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `SummaryListOnEventCallback` invoked by `SummaryList::with_on_long_press` (`SummaryListOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SummaryList` with `on long press` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_long_press<C: Into<SummaryListOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_long_press(data, cb);
        self
    }

    /// Replaces `self` with an empty list and returns the original.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(SummaryRowVec::from_const_slice(&[]));
        core::mem::swap(&mut s, self);
        s
    }

    /// Builds the summary list DOM styled for the configured or active app theme.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `SummaryList::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        use crate::widgets::themes::UiTheme;
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(UiTheme::Flora) => crate::widgets::themes::flora::summary_list(self),
            Some(UiTheme::Flat) => crate::widgets::themes::flat::summary_list(self),
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                crate::widgets::themes::flat::summary_list,
                crate::widgets::themes::flora::summary_list,
            ),
        })
    }
}

impl Default for SummaryList {
    fn default() -> Self {
        Self::create(SummaryRowVec::from_const_slice(&[]))
    }
}

impl From<SummaryList> for Dom {
    fn from(l: SummaryList) -> Self {
        l.dom()
    }
}

/// What every part of one list shares: the app's hooks and the window.
struct ListShared {
    on_select: OptionSummaryListOnEvent,
    on_open: OptionSummaryListOnEvent,
    on_flag: OptionSummaryListOnEvent,
    on_delete: OptionSummaryListOnEvent,
    on_sort: OptionSummaryListOnEvent,
    on_search: OptionSummaryListOnEvent,
    on_scope: OptionSummaryListOnEvent,
    on_scroll: OptionSummaryListOnEvent,
    on_long_press: OptionSummaryListOnEvent,
    sort_field: AzString,
    total_rows: usize,
    first_row: usize,
    row_height: usize,
    group_height: usize,
    /// Exact heights: the scroll report and the page keys read the slots, not the estimate.
    fixed: bool,
    slots: SlotMap,
}

/// Hands `event` to `hook`.
fn fire(hook: &OptionSummaryListOnEvent, info: CallbackInfo, event: SummaryListEvent) -> Update {
    match hook.as_ref() {
        Some(SummaryListOnEvent { callback, refany }) => callback.invoke(refany.clone(), info, event),
        None => Update::DoNothing,
    }
}

/// A row's payload: which row it is, and the list's shared state.
struct RowData {
    /// The row's index in the whole list.
    index: usize,
    id: u64,
    shared: RefAny,
}

/// `(index, id)` of the row whose dataset is `node`'s, if it is a message
/// row of this list.
fn row_identity(info: &mut CallbackInfo, node: azul_core::dom::DomNodeId) -> Option<(usize, u64)> {
    let mut dataset = info.get_dataset(node)?;
    let row = dataset.downcast_ref::<RowData>()?;
    Some((row.index, row.id))
}

/// A click on a row: select it, with the modifiers held. The row becomes
/// the rows' one Tab stop (the click already focused it).
extern "C" fn on_row_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let (index, id, mut shared) = {
        let Some(row) = data.downcast_ref::<RowData>() else {
            return Update::DoNothing;
        };
        (row.index, row.id, row.shared.clone())
    };
    let clicked = info.get_hit_node();
    if let Some(rows_box) = info.get_parent(clicked) {
        let rows = roving::items_of(&info, rows_box, ROW_CLASS_NAME);
        if let Some(at) = rows.iter().position(|n| *n == clicked) {
            roving::set_stop(&mut info, &rows, at);
        }
    }
    let ks = info.get_current_keyboard_state();
    let (shift, ctrl) = (ks.shift_down(), ks.primary_down());
    let mut event = SummaryListEvent::create(SummaryListEventKind::Select, index, id);
    event.shift = shift;
    event.ctrl = ctrl;
    let Some(shared) = shared.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    fire(&shared.on_select, info, event)
}

/// A double-click on a row: open it.
extern "C" fn on_row_double_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let (index, id, mut shared) = {
        let Some(row) = data.downcast_ref::<RowData>() else {
            return Update::DoNothing;
        };
        (row.index, row.id, row.shared.clone())
    };
    let Some(shared) = shared.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    fire(
        &shared.on_open,
        info,
        SummaryListEvent::create(SummaryListEventKind::Open, index, id),
    )
}

/// A right click on a row: the app opens its menu (`ContextMenu`, through the
/// `on_select` hook).
extern "C" fn on_row_right_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let (index, id, mut shared) = {
        let Some(row) = data.downcast_ref::<RowData>() else {
            return Update::DoNothing;
        };
        (row.index, row.id, row.shared.clone())
    };
    let Some(shared) = shared.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let mut event = SummaryListEvent::create(SummaryListEventKind::ContextMenu, index, id);
    event.shift = ks.shift_down();
    event.ctrl = ks.primary_down();
    fire(&shared.on_select, info, event)
}

/// A press-and-hold on a row: the app opens its quick-action sheet.
extern "C" fn on_row_long_press(mut data: RefAny, info: CallbackInfo) -> Update {
    let (index, id, mut shared) = {
        let Some(row) = data.downcast_ref::<RowData>() else {
            return Update::DoNothing;
        };
        (row.index, row.id, row.shared.clone())
    };
    let Some(shared) = shared.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    fire(
        &shared.on_long_press,
        info,
        SummaryListEvent::create(SummaryListEventKind::LongPress, index, id),
    )
}

/// The flag of a row was clicked: flag it. The click stops at the flag, so
/// the row under it is not selected.
extern "C" fn on_flag_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    let (index, id, mut shared) = {
        let Some(row) = data.downcast_ref::<RowData>() else {
            return Update::DoNothing;
        };
        (row.index, row.id, row.shared.clone())
    };
    let Some(shared) = shared.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    fire(
        &shared.on_flag,
        info,
        SummaryListEvent::create(SummaryListEventKind::Flag, index, id),
    )
}

/// The keys on a message row (see the module's KEYBOARD).
extern "C" fn on_row_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use VirtualKeyCode as K;

    let (index, id, mut shared) = {
        let Some(row) = data.downcast_ref::<RowData>() else {
            return Update::DoNothing;
        };
        (row.index, row.id, row.shared.clone())
    };
    let ks = info.get_current_keyboard_state();
    if ks.alt_down() {
        return Update::DoNothing;
    }
    let Some(key) = ks.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let shift = ks.shift_down();
    let ctrl = ks.primary_down();
    let (
        on_select,
        on_open,
        on_delete,
        total_rows,
        first_row,
        row_height,
        group_height,
        fixed,
        slots,
    ) = {
        let Some(shared) = shared.downcast_ref::<ListShared>() else {
            return Update::DoNothing;
        };
        (
            shared.on_select.clone(),
            shared.on_open.clone(),
            shared.on_delete.clone(),
            shared.total_rows,
            shared.first_row,
            shared.row_height,
            shared.group_height,
            shared.fixed,
            shared.slots.clone(),
        )
    };

    match key {
        K::Return | K::NumpadEnter => {
            info.prevent_default();
            return fire(
                &on_open,
                info,
                SummaryListEvent::create(SummaryListEventKind::Open, index, id),
            );
        }
        K::Delete | K::Back => {
            info.prevent_default();
            return fire(
                &on_delete,
                info,
                SummaryListEvent::create(SummaryListEventKind::Delete, index, id),
            );
        }
        K::A if ctrl => {
            info.prevent_default();
            return fire(
                &on_select,
                info,
                SummaryListEvent::create(SummaryListEventKind::SelectAll, index, id),
            );
        }
        K::Apps => {
            info.prevent_default();
            return fire(
                &on_select,
                info,
                SummaryListEvent::create(SummaryListEventKind::ContextMenu, index, id),
            );
        }
        K::F10 if shift => {
            info.prevent_default();
            return fire(
                &on_select,
                info,
                SummaryListEvent::create(SummaryListEventKind::ContextMenu, index, id),
            );
        }
        K::Up | K::Down | K::Home | K::End | K::PageUp | K::PageDown => {}
        _ => return Update::DoNothing,
    }

    // The message rows of the box, in order (group headers are not among
    // them: they carry another class).
    let focused = info.get_hit_node();
    let Some(rows_box) = info.get_parent(focused) else {
        return Update::DoNothing;
    };
    let rows = roving::items_of(&info, rows_box, ROW_CLASS_NAME);
    let Some(current) = rows.iter().position(|n| *n == focused) else {
        return Update::DoNothing;
    };
    // A page: the rows the box shows at once.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
    let page = {
        let height = info.get_node_size(rows_box).map_or(0.0, |s| s.height);
        if fixed {
            let scale = rows_scale(&info, rows_box, row_height, group_height);
            slots.page(f64::from(height), scale)
        } else {
            ((height / row_height.max(1) as f32).floor() as usize).max(1)
        }
    };
    let last = rows.len() - 1;
    let target = match key {
        K::Up => roving::step_target(current, rows.len(), Step::Previous, false),
        K::Down => roving::step_target(current, rows.len(), Step::Next, false),
        K::Home => Some(0),
        K::End => Some(last),
        K::PageUp => Some(current.saturating_sub(page)),
        K::PageDown => Some((current + page).min(last)),
        _ => None,
    };
    // The key is the list's either way: spatial navigation must not walk
    // out of it from an end.
    info.prevent_default();
    let Some(target) = target else {
        return Update::DoNothing;
    };

    // Home, End and a page past the window's edge aim at rows the app has
    // not rendered: ask it for them (a selection there rebuilds the window).
    let beyond = match key {
        K::Home if first_row > 0 => Some(0),
        K::End if first_row + rows.len() < total_rows => Some(total_rows.saturating_sub(1)),
        K::PageUp if target == current && index > 0 => Some(index.saturating_sub(page)),
        K::PageDown if target == current && index + 1 < total_rows => {
            Some((index + page).min(total_rows.saturating_sub(1)))
        }
        _ => None,
    };
    if let Some(index) = beyond {
        if ctrl {
            return Update::DoNothing;
        }
        let mut event = SummaryListEvent::create(SummaryListEventKind::Select, index, 0);
        event.shift = shift;
        return fire(&on_select, info, event);
    }
    if target == current {
        return Update::DoNothing;
    }

    // Moved BEFORE the app hears the selection, so a focus it asks for wins.
    roving::move_stop(&mut info, &rows, target);
    if ctrl {
        // Ctrl + arrow: focus moves, the selection stays.
        return Update::DoNothing;
    }
    let (target_index, target_id) = row_identity(&mut info, rows[target]).unwrap_or((0, 0));
    if !shift {
        roving::announce_selected(&mut info, &rows, target);
    }
    let mut event = SummaryListEvent::create(SummaryListEventKind::Select, target_index, target_id);
    event.shift = shift;
    fire(&on_select, info, event)
}

/// The sort field was clicked: the app opens the field menu.
extern "C" fn on_sort_field(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(shared) = data.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    let mut event = SummaryListEvent::create(SummaryListEventKind::Sort, 0, 0);
    // the app hears the field it named, or the default by its English name, whatever the window speaks
    event.text = AzString::from(crate::engine_words::in_english(&shared.sort_field));
    fire(&shared.on_sort, info, event)
}

/// The direction toggle was clicked.
extern "C" fn on_sort_direction(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(shared) = data.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    fire(
        &shared.on_sort,
        info,
        SummaryListEvent::create(SummaryListEventKind::SortDirection, 0, 0),
    )
}

/// The search box changed.
extern "C" fn on_search_text(
    mut data: RefAny,
    info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let update = match data.downcast_ref::<ListShared>() {
        Some(shared) => {
            let mut event = SummaryListEvent::create(SummaryListEventKind::Search, 0, 0);
            event.text = AzString::from(state.get_text());
            fire(&shared.on_search, info, event)
        }
        None => Update::DoNothing,
    };
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// A scope button was clicked.
extern "C" fn on_scope_change(mut data: RefAny, info: CallbackInfo, state: SegmentedState) -> Update {
    let Some(shared) = data.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    fire(
        &shared.on_scope,
        info,
        SummaryListEvent::create(SummaryListEventKind::Scope, state.selected_index, 0),
    )
}

/// A scroll over the rows box settled: which rows are in view now.
extern "C" fn on_rows_scroll_settled(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(shared) = data.downcast_ref::<ListShared>() else {
        return Update::DoNothing;
    };
    let rows_box = info.get_hit_node();
    let (offset, size) = scroll_window_of(&info, rows_box);
    #[allow(clippy::cast_precision_loss)]
    let (first, end) = if shared.fixed {
        // the rows are in rem: the scroll offset is in the px they really have
        let scale = rows_scale(&info, rows_box, shared.row_height, shared.group_height);
        shared
            .slots
            .visible_range(f64::from(offset.y), f64::from(size.height), scale)
    } else {
        ListView::visible_row_range(
            offset.y,
            size.height,
            shared.row_height as f32,
            shared.total_rows,
        )
    };
    let mut event = SummaryListEvent::create(SummaryListEventKind::Scroll, first, 0);
    event.end = end;
    fire(&shared.on_scroll, info, event)
}

/// A click hook on a row part.
fn click(event: EventFilter, cb: extern "C" fn(RefAny, CallbackInfo) -> Update, data: RefAny) -> CoreCallbackData {
    CoreCallbackData {
        event,
        callback: CoreCallback {
            cb: cb as usize,
            ctx: OptionRefAny::None,
        },
        refany: data,
    }
}

/// The scale the rows really have: the height of a rendered message row over its nominal one,
/// else a strip's (1 where neither is rendered). The rows of a fixed-height list are in `rem`,
/// so this is the system's text scale as the layout applied it.
fn rows_scale(
    info: &CallbackInfo,
    rows_box: azul_core::dom::DomNodeId,
    row_height: usize,
    group_height: usize,
) -> f64 {
    let height_of = |class: &str| {
        roving::items_of(info, rows_box, class)
            .first()
            .and_then(|node| info.get_node_size(*node))
            .map(|size| size.height)
    };
    match height_of(ROW_CLASS_NAME) {
        Some(real) => measured_scale(Some(real), row_height),
        None => measured_scale(height_of(GROUP_CLASS_NAME), group_height),
    }
}

/// `nominal_px` (px at text scale 1.0) as a length in `rem`: it grows with the text size.
fn rem_height(nominal_px: f64) -> LayoutHeight {
    LayoutHeight::Px(PixelValue::rem((nominal_px / ROOT_PX) as f32))
}

/// The box of a row or a strip with an EXACT height: `nominal_px` at text scale 1.0, in `rem`,
/// padding and border inside it, whatever does not fit cut off.
fn fixed_box(nominal_px: usize) -> [CssPropertyWithConditions; 4] {
    [
        CssPropertyWithConditions::simple(CssProperty::height(rem_height(nominal_px as f64))),
        CssPropertyWithConditions::simple(CssProperty::const_box_sizing(
            LayoutBoxSizing::BorderBox,
        )),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    ]
}

/// The tallest box of a spacer, px at text scale 1.0: at the largest text scale it is still one length of the engine.
const LONGEST_SPACER_PX: f64 =
    (azul_css::props::basic::pixel::MAX_LENGTH_PX / azul_css::accessibility::MAX_TEXT_SCALE) as f64;

/// A spacer `nominal_px` tall (px at text scale 1.0), its length made by `height`: the rows outside the window.
fn spacer(nominal_px: f64, height: impl Fn(f64) -> LayoutHeight) -> Dom {
    crate::widgets::window_spacer(SUMMARY_LIST_SPACER_BASE.to_vec(), nominal_px, LONGEST_SPACER_PX, |piece| {
        CssPropertyWithConditions::simple(CssProperty::height(height(piece)))
    })
    .with_ids_and_classes(IdOrClassVec::from_const_slice(SPACER_CLASS))
}

/// The length of a spacer over rows that are as tall as their content: `row_height` px each, in whole px.
#[allow(clippy::cast_possible_truncation)] // whole px, no larger than LONGEST_SPACER_PX
fn plain_height(px: f64) -> LayoutHeight {
    LayoutHeight::const_px(px as isize)
}

/// The list's DOM in `look`: list [toolbar [search, scopes?], sort [label,
/// field, direction], rows [spacer, row.., spacer]]. Every part is its base
/// (the structure), then the look's skin; the search box, the scope buttons
/// and the sort buttons are the toolkit's own widgets, pinned to the list's
/// theme (or following the app theme with it).
#[allow(clippy::too_many_lines)]
pub(crate) fn build(list: SummaryList, look: &SummaryListLook) -> Dom {
    let part = |base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]| {
        CssPropertyWithConditionsVec::from_vec(crate::widgets::themes::decl::on_base(base, skin))
    };
    let SummaryList {
        rows,
        scopes,
        group_slots,
        search,
        search_placeholder,
        sort_label,
        sort_field,
        sort_direction_label,
        on_select,
        on_open,
        on_flag,
        on_delete,
        on_sort,
        on_search,
        on_scope,
        on_scroll,
        on_long_press,
        total_rows,
        first_row,
        row_height,
        group_height,
        scope,
        mark,
        theme,
        sort_descending,
        fixed_heights,
        header,
        unread_dot,
    } = list;
    let theme = theme.into_option();
    let row_height = row_height.max(1);
    let group_height = group_height.max(1);
    let slots = SlotMap::new(row_height, group_height, group_slots.as_ref(), total_rows);
    if slots.dropped() > 0 {
        let dropped = slots.dropped();
        azul_core::diagnostics::emit_once(0x5c11_5701, || {
            alloc::format!(
                "SummaryList: {dropped} group slot(s) past the limit of {} were dropped",
                slot_map::MAX_GROUP_SLOTS
            )
        });
    }
    let has_scroll_hook = on_scroll.is_some();
    let shared = RefAny::new(ListShared {
        on_select,
        on_open,
        on_flag,
        on_delete,
        on_sort,
        on_search,
        on_scope,
        on_scroll,
        on_long_press,
        sort_field: sort_field.clone(),
        total_rows,
        first_row,
        row_height,
        group_height,
        fixed: fixed_heights,
        slots: slots.clone(),
    });

    // The search row: the search box, then the scope buttons.
    let on_text: TextInputOnTextInputCallbackType = on_search_text;
    let mut search_input = TextInput::create_search()
        .with_text(search)
        .with_placeholder(search_placeholder)
        .with_on_text_input(shared.clone(), on_text);
    if let Some(theme) = theme {
        search_input = search_input.with_theme(theme);
    }
    let mut toolbar = alloc::vec![Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(SEARCH_CLASS))
        .with_css_props(part(SUMMARY_LIST_SEARCH_BASE, &look.search))
        .with_child(search_input.dom())];
    if !scopes.as_ref().is_empty() {
        let on_change: SegmentedOnChangeCallbackType = on_scope_change;
        let mut segmented = Segmented::create(scopes)
            .with_selected_index(scope)
            .with_on_change(shared.clone(), on_change);
        if let Some(theme) = theme {
            segmented = segmented.with_theme(theme);
        }
        toolbar.push(
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(SCOPES_CLASS))
                .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &look.scopes))
                .with_child(segmented.dom()),
        );
    }
    let toolbar = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(TOOLBAR_CLASS))
        .with_css_props(part(SUMMARY_LIST_STRIP_BASE, &look.toolbar))
        .with_children(DomVec::from_vec(toolbar));

    // The sort header: the caption, the field, the direction toggle. The
    // field and the toggle show the list's ORDER - a value the user clicks to
    // change, as Outlook's "Arrange By: Date": links, and in flora flora's
    // text link (the running hand, no box, no capitals) - its boxed command
    // in capitals is wider than a list column.
    let link = |label: AzString, icon: &'static str, cb: ButtonOnClickCallbackType| {
        crate::widgets::button::data_link(
            crate::widgets::button::DataLink {
                label,
                data: shared.clone(),
                on_click: cb,
                trailing_icon: icon,
            },
            theme,
        )
    };
    // The toggle shows the order it stands for: an arrow down for newest
    // (or A) on top, up for the reverse.
    let direction_icon = if sort_descending {
        "arrow_downward"
    } else {
        "arrow_upward"
    };
    let sort = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(SORT_CLASS))
        .with_css_props(part(SUMMARY_LIST_SORT_STRIP_BASE, &look.sort))
        .with_children(DomVec::from_vec(alloc::vec![
            crate::widgets::widget_p_with_text(sort_label)
                .with_css_props(part(TILE_LINE_BASE, &[])),
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(SORT_FIELD_CLASS))
                .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &[]))
                .with_child(link(sort_field, "", on_sort_field)),
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(SORT_DIRECTION_CLASS))
                .with_css_props(part(SUMMARY_LIST_SORT_DIRECTION_BASE, &[]))
                .with_child(link(sort_direction_label, direction_icon, on_sort_direction)),
        ]));

    // The rows: the window between two spacers. The selected row (or the
    // first message) is the rows' one Tab stop.
    let messages: Vec<usize> = rows
        .as_ref()
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind == SummaryRowKind::Message)
        .map(|(i, _)| i)
        .collect();
    let stop = messages
        .iter()
        .position(|i| rows.as_ref()[*i].selected)
        .unwrap_or(0);
    let mut row_doms: Vec<Dom> = Vec::with_capacity(rows.as_ref().len() + 2);
    let window = rows.as_ref().len();
    // the rows outside the window stand in as spacers: with fixed heights their exact height, else
    // `row_height` each
    row_doms.push(if fixed_heights {
        spacer(slots.above(first_row), rem_height)
    } else {
        spacer(first_row as f64 * row_height as f64, plain_height)
    });
    let mut group_skin = look.group.clone();
    if fixed_heights {
        group_skin.extend(fixed_box(group_height));
    }
    let mut message_at = 0usize;
    for (i, row) in rows.into_library_owned_vec().into_iter().enumerate() {
        let index = first_row + i;
        if row.kind == SummaryRowKind::Group {
            row_doms.push(
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(GROUP_CLASS))
                    .with_css_props(part(SUMMARY_LIST_STRIP_BASE, &group_skin))
                    .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                        role: azul_core::a11y::AccessibilityRole::Grouping,
                        accessibility_name: Some(row.subject.clone()).into(),
                        ..Default::default()
                    })
                    .with_child(
                        crate::widgets::widget_p_with_text(row.subject)
                            .with_css_props(part(TILE_LINE_BASE, &[])),
                    ),
            );
            continue;
        }
        let SummaryRow {
            id,
            from,
            subject,
            preview,
            date,
            icon,
            kind: _,
            unread,
            flagged,
            has_attachment,
            selected,
            accessible_name,
            tooltip,
        } = row;
        let data = RefAny::new(RowData {
            index,
            id,
            shared: shared.clone(),
        });

        // The row's lead: the glyph column, or (with `unread_dot`) the slot with the dot of an unread row. The
        // row's icon stands behind the sender's name then.
        let sender_mark = (unread_dot && !icon.as_str().is_empty()).then(|| icon.clone());
        let icon_node = if unread_dot {
            let slot = Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(DOT_SLOT_CLASS))
                .with_css_props(part(SUMMARY_LIST_DOT_SLOT_BASE, &[]));
            if unread {
                slot.with_child(
                    Dom::create_div()
                        .with_ids_and_classes(IdOrClassVec::from_const_slice(DOT_CLASS))
                        .with_css_props(part(SUMMARY_LIST_DOT_BASE, &look.unread_dot)),
                )
            } else {
                slot
            }
        } else {
            let glyph = if icon.as_str().is_empty() {
                Dom::create_div()
            } else {
                Dom::create_icon(icon)
            };
            glyph
                .with_ids_and_classes(IdOrClassVec::from_const_slice(ICON_CLASS))
                .with_css_props(part(TILE_ICON_BASE, &look.icon))
        };

        let line = |text: AzString, class: &'static [IdOrClass], skin: &[CssPropertyWithConditions]| {
            crate::widgets::widget_p_with_text(text)
                .with_ids_and_classes(IdOrClassVec::from_const_slice(class))
                .with_css_props(part(TILE_LINE_BASE, skin))
        };
        let mut from_skin = look.from.clone();
        if unread {
            from_skin.extend(look.from_unread.iter().cloned());
        }
        let mut sender = line(from.clone(), FROM_CLASS, &from_skin);
        if let Some(mark) = sender_mark {
            // The ink of the date; on a selected row that of the row.
            let mut skin = if selected { Vec::new() } else { look.date.clone() };
            skin.push(crate::widgets::themes::decl::font_size(12));
            skin.extend(crate::widgets::themes::decl::margin(0, 0, 0, 4));
            sender = Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(SENDER_CLASS))
                .with_css_props(part(SUMMARY_LIST_SENDER_BASE, &[]))
                .with_child(sender)
                .with_child(
                    Dom::create_icon(mark)
                        .with_ids_and_classes(IdOrClassVec::from_const_slice(SENDER_MARK_CLASS))
                        .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &skin)),
                );
        }
        let mut text = alloc::vec![
            sender,
            line(subject.clone(), SUBJECT_CLASS, &look.subject),
        ];
        if !preview.as_str().is_empty() {
            text.push(line(preview, PREVIEW_CLASS, &look.preview));
        }
        let text = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(TEXT_CLASS))
            .with_css_props(part(TILE_COLUMN_BASE, &[]))
            .with_children(DomVec::from_vec(text));

        // The meta column: the date over the clip and the flag.
        let mut marks: Vec<Dom> = Vec::with_capacity(2);
        if has_attachment {
            marks.push(
                Dom::create_icon(AzString::from_const_str("attach_file"))
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(ATTACHMENT_CLASS))
                    .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &look.attachment)),
            );
        }
        // The mark (the flag, or a pinned note's pin): a row of a kind the
        // mark leaves bare carries none.
        let mark_icon = mark.icon(flagged);
        // A list that has no glyph column and no mark still tells a flagged row: the flag is a glyph, not a button.
        if unread_dot && flagged && mark == SummaryListMark::None {
            marks.push(
                Dom::create_icon(AzString::from_const_str("flag"))
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(FLAGGED_GLYPH_CLASS))
                    .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &look.attachment)),
            );
        }
        if !mark_icon.is_empty() {
            let on_click: ButtonOnClickCallbackType = on_flag_click;
            let mut flag = Button::create(AzString::from_const_str(""))
                .with_icon(AzString::from_const_str(mark_icon))
                .with_on_click(data.clone(), on_click);
            // The mark's name says what a press does.
            flag.alt = match mark.key(flagged) {
                "" => AzString::from_const_str(""),
                key => AzString::tr(key),
            };
            if let Some(theme) = theme {
                flag = flag.with_theme(theme);
            }
            marks.push(
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(FLAG_CLASS))
                    .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &look.flag))
                    .with_child(flag.dom()),
            );
        }
        // The full text of the date, while the pointer rests on it.
        let mut date_line = line(date, DATE_CLASS, &look.date);
        if !tooltip.as_str().is_empty() {
            let reason = RefAny::new(DisabledReason(tooltip));
            date_line = date_line.with_callbacks(
                alloc::vec![
                    click(EventFilter::Hover(HoverEventFilter::MouseEnter), show_disabled_reason, reason.clone()),
                    click(EventFilter::Hover(HoverEventFilter::MouseLeave), hide_disabled_reason, reason),
                ]
                .into(),
            );
        }
        let meta = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(META_CLASS))
            .with_css_props(part(SUMMARY_LIST_META_BASE, &[]))
            .with_children(DomVec::from_vec(alloc::vec![
                date_line,
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(MARKS_CLASS))
                    .with_css_props(part(SUMMARY_LIST_FIXED_BASE, &[]))
                    .with_children(DomVec::from_vec(marks)),
            ]));

        let mut skin = look.row.clone();
        let mut classes: Vec<IdOrClass> = ROW_CLASS.to_vec();
        if unread {
            skin.extend(look.row_unread.iter().cloned());
            classes.push(ROW_UNREAD_CLASS[0].clone());
        }
        if selected {
            skin.extend(look.row_selected.iter().cloned());
            skin.extend(crate::widgets::themes::decl::selected_mark());
            classes.push(ROW_SELECTED_CLASS[0].clone());
        }
        if fixed_heights {
            skin.extend(fixed_box(row_height));
        }
        let callbacks = alloc::vec![
            click(EventFilter::Hover(HoverEventFilter::Click), on_row_click, data.clone()),
            click(
                EventFilter::Hover(HoverEventFilter::DoubleClick),
                on_row_double_click,
                data.clone()
            ),
            click(
                EventFilter::Hover(HoverEventFilter::LongPress),
                on_row_long_press,
                data.clone()
            ),
            click(
                EventFilter::Hover(HoverEventFilter::RightMouseUp),
                on_row_right_click,
                data.clone()
            ),
            click(
                EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                on_row_key,
                data.clone()
            ),
        ];
        row_doms.push(
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_vec(classes))
                .with_css_props(part(SUMMARY_LIST_ROW_BASE, &skin))
                .with_tab_index(roving::item_tab_index(message_at, stop))
                // An ITEM of the list, named "<from>: <subject>", selected or
                // not; its dataset says which row it is.
                .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                    role: azul_core::a11y::AccessibilityRole::ListItem,
                    accessibility_name: Some(if accessible_name.as_str().is_empty() {
                        AzString::from(alloc::format!("{}: {}", from.as_str(), subject.as_str()))
                    } else {
                        accessible_name
                    })
                    .into(),
                    states: roving::selection_states(selected),
                    ..Default::default()
                })
                .with_dataset(Some(data).into())
                .with_callbacks(callbacks.into())
                .with_children(DomVec::from_vec(alloc::vec![icon_node, text, meta])),
        );
        message_at += 1;
    }
    row_doms.push(if fixed_heights {
        spacer(slots.below(first_row + window), rem_height)
    } else {
        spacer(total_rows.saturating_sub(first_row + window) as f64 * row_height as f64, plain_height)
    });
    let mut rows_box = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(ROWS_CLASS))
        .with_css_props(part(SUMMARY_LIST_ROWS_BASE, &look.rows))
        // The rows are a LIST (a listbox: one Tab stop, the arrows within).
        .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
            role: azul_core::a11y::AccessibilityRole::List,
            states: azul_core::a11y::AccessibilityStateVec::from_vec(alloc::vec![
                azul_core::a11y::AccessibilityState::Multiselectable,
            ]),
            ..Default::default()
        })
        .with_children(DomVec::from_vec(row_doms));
    if has_scroll_hook {
        rows_box = rows_box.with_callbacks(
            alloc::vec![scroll_settled_hook(on_rows_scroll_settled, shared.clone())].into(),
        );
    }

    let mut classes: Vec<IdOrClass> = LIST_CLASS.to_vec();
    if let Some(marker) = look.marker {
        classes.push(Class(AzString::from_const_str(marker)));
    }
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(classes))
        .with_css_props(part(SUMMARY_LIST_BASE, &look.list))
        .with_children(DomVec::from_vec(if header {
            alloc::vec![toolbar, sort, rows_box]
        } else {
            alloc::vec![rows_box]
        }))
}

#[cfg(test)]
mod summary_list_tests {
    use std::sync::{Arc, Mutex};

    use azul_core::{
        dom::{DomId, DomNodeId, NodeId, NodeType},
        styled_dom::{NodeHierarchyItemId, StyledDom},
    };

    use super::*;
    use crate::widgets::{
        roving::test_support as rv,
        themes::{theme_blocks::checks, theme_checks, UiTheme},
    };

    type Log = Arc<Mutex<Vec<(SummaryListEventKind, usize, u64, bool, bool, String)>>>;

    extern "C" fn record(mut data: RefAny, _: CallbackInfo, event: SummaryListEvent) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push((
                event.kind,
                event.index,
                event.id,
                event.shift,
                event.ctrl,
                event.text.as_str().to_string(),
            ));
        }
        Update::RefreshDom
    }

    fn kinds(log: &Log) -> Vec<SummaryListEventKind> {
        log.lock().expect("log").iter().map(|e| e.0).collect()
    }

    fn strs(items: &[&str]) -> StringVec {
        StringVec::from_vec(items.iter().map(|s| AzString::from(*s)).collect::<Vec<_>>())
    }

    /// Today: an unread flagged mail (selected), a read one with a clip;
    /// Yesterday: one more.
    fn inbox() -> SummaryRowVec {
        SummaryRowVec::from_vec(vec![
            SummaryRow::create_group(AzString::from("Today")),
            SummaryRow::create(11, AzString::from("Google Mail-Team"), AzString::from("Welcome"))
                .with_preview(AzString::from("Thanks for joining"))
                .with_date(AzString::from("21:12"))
                .with_icon(AzString::from("mail"))
                .with_unread(true)
                .with_flagged(true)
                .with_selected(true),
            SummaryRow::create(12, AzString::from("Alice"), AzString::from("Invoice"))
                .with_date(AzString::from("18:03"))
                .with_attachment(true),
            SummaryRow::create_group(AzString::from("Yesterday")),
            SummaryRow::create(13, AzString::from("Bob"), AzString::from("Lunch?"))
                .with_date(AzString::from("Mo")),
        ])
    }

    fn list(log: &Log) -> SummaryList {
        let data = || RefAny::new(log.clone());
        let cb = record as SummaryListOnEventCallbackType;
        SummaryList::create(inbox())
            .with_scopes(strs(&["All", "Unread"]), 0)
            .with_search_placeholder(AzString::from("Search Inbox (Ctrl+E)"))
            .with_on_select(data(), cb)
            .with_on_open(data(), cb)
            .with_on_flag(data(), cb)
            .with_on_delete(data(), cb)
            .with_on_sort(data(), cb)
            .with_on_search(data(), cb)
            .with_on_scope(data(), cb)
            .with_on_scroll(data(), cb)
            .with_on_long_press(data(), cb)
    }

    /// Every text of the subtree, in document order.
    /// The visible texts. An icon's empty text leaf (`Dom::create_icon`
    /// holds one for the resolved glyph) is not a text the user reads.
    fn texts(node: &Dom, out: &mut Vec<String>) {
        if let NodeType::Text(s) = node.root.get_node_type() {
            if !s.as_ref().as_str().is_empty() {
                out.push(crate::engine_words::in_english(s.as_ref()));
            }
        }
        for c in node.children.as_ref() {
            texts(c, out);
        }
    }

    fn id(n: NodeId) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(n)),
        }
    }

    /// The nodes of `styled` carrying `class`, in document order.
    fn nodes_with(styled: &StyledDom, class: &str) -> Vec<NodeId> {
        styled
            .node_data
            .as_ref()
            .iter()
            .enumerate()
            .filter(|(_, nd)| {
                nd.get_ids_and_classes()
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, Class(s) if s.as_str() == class))
            })
            .map(|(i, _)| NodeId::new(i))
            .collect()
    }

    fn summary_rows(styled: &StyledDom) -> Vec<NodeId> {
        nodes_with(styled, ROW_CLASS_NAME)
    }

    #[test]
    fn the_list_is_the_search_row_the_sort_header_and_the_rows_box() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        for theme in checks::BOTH {
            let dom = list(&log).with_theme(theme).dom();
            let parts = dom.children.as_ref();
            assert_eq!(parts.len(), 3, "{}: toolbar, sort, rows", theme.name());
            assert!(theme_checks::has_class(&parts[0], "__azul-native-summary-list-toolbar"));
            assert_eq!(
                parts[0].children.as_ref().len(),
                2,
                "{}: the search box and the scopes",
                theme.name()
            );
            assert!(
                theme_checks::find(&parts[0], "__azul-native-segmented").is_some()
                    || theme_checks::find(&parts[0], "__azul-native-summary-list-scopes").is_some(),
                "{}: the scope buttons",
                theme.name()
            );
            let mut sort = Vec::new();
            texts(&parts[1], &mut sort);
            for t in ["Arrange by:", "Date", "Newest on top"] {
                assert!(sort.iter().any(|s| s == t), "{}: {t} in {sort:?}", theme.name());
            }
            assert!(theme_checks::has_class(&parts[2], "__azul-native-summary-list-rows"));
            assert_eq!(
                parts[2].root.get_accessibility_info().map(|i| i.role),
                Some(azul_core::a11y::AccessibilityRole::List)
            );
        }
    }

    #[test]
    fn rows_show_their_sender_subject_preview_date_and_marks_and_groups_their_title() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let dom = list(&log).with_theme(UiTheme::Flat).dom();
        let rows = dom.children.as_ref()[2].children.as_ref();
        assert_eq!(rows.len(), 7, "spacer, 5 rows, spacer");
        assert!(theme_checks::has_class(&rows[0], "__azul-native-summary-list-spacer"));
        assert!(theme_checks::has_class(&rows[6], "__azul-native-summary-list-spacer"));
        let group = &rows[1];
        assert!(theme_checks::has_class(group, "__azul-native-summary-list-group"));
        assert!(group.root.get_tab_index().is_none(), "a group header takes no focus");
        assert!(group.root.get_callbacks().as_ref().is_empty());
        let welcome = &rows[2];
        assert!(theme_checks::has_class(welcome, ROW_CLASS_NAME));
        assert!(theme_checks::has_class(welcome, "__azul-native-summary-list-row-unread"));
        assert!(theme_checks::has_class(welcome, "__azul-native-summary-list-row-selected"));
        let mut found = Vec::new();
        texts(welcome, &mut found);
        assert_eq!(found, vec!["Google Mail-Team", "Welcome", "Thanks for joining", "21:12"]);
        assert!(
            theme_checks::find(welcome, "__azul-native-summary-list-flag").is_some(),
            "every message has its flag"
        );
        assert!(theme_checks::find(welcome, "__azul-native-summary-list-attachment").is_none());
        let invoice = &rows[3];
        assert!(
            theme_checks::find(invoice, "__azul-native-summary-list-attachment").is_some(),
            "the clip"
        );
        assert!(!theme_checks::has_class(invoice, "__azul-native-summary-list-row-unread"));
        let info = welcome.root.get_accessibility_info().expect("a role");
        assert_eq!(info.role, azul_core::a11y::AccessibilityRole::ListItem);
        assert_eq!(
            info.accessibility_name.as_ref().map(crate::engine_words::in_english).as_deref(),
            Some("Google Mail-Team: Welcome")
        );
        assert_eq!(
            info.states.as_ref(),
            &[azul_core::a11y::AccessibilityState::Selected]
        );
        let other = invoice.root.get_accessibility_info().expect("a role");
        assert_eq!(
            other.states.as_ref(),
            &[azul_core::a11y::AccessibilityState::Unselected],
            "a row that is not selected is told as not selected"
        );
        assert_ne!(
            welcome.root.get_style(),
            invoice.root.get_style(),
            "an unread selected row is painted differently"
        );
    }

    #[test]
    fn the_selected_row_is_the_one_tab_stop_of_the_rows() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let rows = summary_rows(&styled);
        assert_eq!(rows.len(), 3);
        let stops: Vec<bool> = rows
            .iter()
            .map(|r| styled.node_data.as_ref()[r.index()].get_tab_index() == Some(TabIndex::Auto))
            .collect();
        assert_eq!(stops, vec![true, false, false], "the selected row holds the stop");
    }

    #[test]
    fn spacers_stand_in_for_the_rows_outside_the_window_and_the_box_hears_a_settled_scroll() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let dom = list(&log)
            .with_window(100, 1000)
            .with_row_height(40)
            .with_theme(UiTheme::Flat)
            .dom();
        let rows_box = &dom.children.as_ref()[2];
        let rows = rows_box.children.as_ref();
        let height = |n: &Dom| {
            n.root
                .get_style()
                .iter_inline_properties()
                .find_map(|(property, _)| match property {
                    CssProperty::Height(h) => Some(format!("{h:?}")),
                    _ => None,
                })
                .unwrap_or_default()
        };
        assert!(height(&rows[0]).contains("4000"), "100 rows above: {}", height(&rows[0]));
        assert!(
            height(&rows[6]).contains("35800"),
            "895 rows below: {}",
            height(&rows[6])
        );
        let events: Vec<EventFilter> = rows_box
            .root
            .get_callbacks()
            .as_ref()
            .iter()
            .map(|cb| cb.event)
            .collect();
        assert_eq!(events, vec![EventFilter::Hover(HoverEventFilter::ScrollEnd)]);

        let plain = SummaryList::create(inbox()).with_theme(UiTheme::Flat).dom();
        assert!(
            plain.children.as_ref()[2]
                .root
                .get_callbacks()
                .as_ref()
                .is_empty(),
            "no scroll hook, no listener"
        );
        let rows = plain.children.as_ref()[2].children.as_ref();
        assert!(
            !height(&rows[0]).contains("4000"),
            "the whole list in view: nothing above it ({})",
            height(&rows[0])
        );

        // The settled scroll reports the window the app should render.
        let styled = StyledDom::create_from_dom(dom);
        let rows_box = nodes_with(&styled, "__azul-native-summary-list-rows")[0];
        let (update, _) = rv::fire(
            &styled,
            id(rows_box),
            EventFilter::Hover(HoverEventFilter::ScrollEnd),
        )
        .expect("the box hears the settled scroll");
        assert_eq!(update, Update::RefreshDom);
        assert_eq!(kinds(&log), vec![SummaryListEventKind::Scroll]);
    }

    #[test]
    fn a_click_selects_with_its_modifiers_a_double_click_opens_and_the_flag_flags() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let rows = summary_rows(&styled);
        let invoice = rows[1];
        let (update, _) = rv::fire(&styled, id(invoice), EventFilter::Hover(HoverEventFilter::Click))
            .expect("a row takes the click");
        assert_eq!(update, Update::RefreshDom, "the app's verdict is forwarded");
        rv::fire(
            &styled,
            id(invoice),
            EventFilter::Hover(HoverEventFilter::DoubleClick),
        )
        .expect("a row takes the double-click");
        let flag = nodes_with(&styled, "__azul-native-summary-list-flag")[1];
        let button = styled.node_hierarchy.as_ref()[flag.index()]
            .first_child_id(flag)
            .expect("the flag button");
        let (_, changes) = rv::fire(&styled, id(button), EventFilter::Hover(HoverEventFilter::Click))
            .expect("the flag takes the click");
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, crate::callbacks::CallbackChange::StopPropagation)),
            "the click stops at the flag"
        );
        let events = log.lock().expect("log").clone();
        assert_eq!(events.len(), 3);
        assert_eq!(
            (events[0].0, events[0].1, events[0].2, events[0].3, events[0].4),
            (SummaryListEventKind::Select, 2, 12, false, false),
            "row 2 of the list, id 12, no modifiers"
        );
        assert_eq!((events[1].0, events[1].1, events[1].2), (SummaryListEventKind::Open, 2, 12));
        assert_eq!((events[2].0, events[2].1, events[2].2), (SummaryListEventKind::Flag, 2, 12));
    }

    #[test]
    fn a_long_press_on_a_row_reports_its_index_and_id_to_the_long_press_hook() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let rows = summary_rows(&styled);
        rv::fire(&styled, id(rows[1]), EventFilter::Hover(HoverEventFilter::LongPress))
            .expect("a row takes the long press");
        let events = log.lock().expect("log").clone();
        assert_eq!(events.len(), 1, "only the long press hook heard it");
        assert_eq!((events[0].0, events[0].1, events[0].2), (SummaryListEventKind::LongPress, 2, 12));
        // a list without the hook does nothing with it
        let bare = StyledDom::create_from_dom(SummaryList::create(inbox()).with_theme(UiTheme::Flat).dom());
        let bare_rows = summary_rows(&bare);
        let (update, _) = rv::fire(&bare, id(bare_rows[1]), EventFilter::Hover(HoverEventFilter::LongPress))
            .expect("the row listens anyway");
        assert_eq!(update, Update::DoNothing);
    }

    #[test]
    fn a_right_click_or_the_menu_key_asks_for_a_row_menu_and_ctrl_a_for_every_row() {
        use azul_core::window::VirtualKeyCode as K;

        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let rows = summary_rows(&styled);
        let (primary, _) = rv::command_keys();
        let right = EventFilter::Hover(HoverEventFilter::RightMouseUp);
        rv::fire(&styled, id(rows[1]), right).expect("a row takes the right click");
        rv::fire_at(&styled, id(rows[1]), right, (5.0, 5.0), &[primary])
            .expect("a row takes the right click");
        rv::press(&styled, id(rows[0]), K::Apps, &[]).expect("a key handler");
        rv::press(&styled, id(rows[0]), K::F10, &[K::LShift]).expect("a key handler");
        // F10 alone is the app's menu bar, not the list's
        let (update, _) = rv::press(&styled, id(rows[0]), K::F10, &[]).expect("a key handler");
        assert_eq!(update, Update::DoNothing);
        rv::press(&styled, id(rows[0]), K::A, &[primary]).expect("a key handler");
        // a plain A is a letter, typed into a search box, not a command
        let (update, _) = rv::press(&styled, id(rows[0]), K::A, &[]).expect("a key handler");
        assert_eq!(update, Update::DoNothing);
        let events = log.lock().expect("log").clone();
        assert_eq!(
            events.iter().map(|e| (e.0, e.1, e.2, e.3, e.4)).collect::<Vec<_>>(),
            vec![
                (SummaryListEventKind::ContextMenu, 2, 12, false, false),
                (SummaryListEventKind::ContextMenu, 2, 12, false, true),
                (SummaryListEventKind::ContextMenu, 1, 11, false, false),
                (SummaryListEventKind::ContextMenu, 1, 11, false, false),
                (SummaryListEventKind::SelectAll, 1, 11, false, false),
            ],
            "the right click names its row and its modifiers; the keys name the focused row; Ctrl+A is the whole list"
        );
    }

    #[test]
    fn arrows_move_over_summary_rows_and_select_enter_opens_delete_deletes() {
        use azul_core::window::VirtualKeyCode as K;

        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let rows = summary_rows(&styled);
        // Down from Invoice skips the "Yesterday" header and lands on Lunch.
        let (_, changes) = rv::press(&styled, id(rows[1]), K::Down, &[]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), Some(id(rows[2])));
        assert!(rv::prevented(&changes));
        // Up from Welcome, the first message, stays.
        let (_, changes) = rv::press(&styled, id(rows[0]), K::Up, &[]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), None);
        assert!(rv::prevented(&changes), "the key is the list's even at its end");
        // Shift+Down extends; Ctrl+Down only moves.
        let (_, changes) =
            rv::press(&styled, id(rows[0]), K::Down, &[K::LShift]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), Some(id(rows[1])));
        let (primary, _) = rv::command_keys();
        let (_, changes) =
            rv::press(&styled, id(rows[0]), K::Down, &[primary]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), Some(id(rows[1])));
        rv::press(&styled, id(rows[2]), K::Return, &[]).expect("a key handler");
        rv::press(&styled, id(rows[2]), K::Delete, &[]).expect("a key handler");
        let events = log.lock().expect("log").clone();
        let brief: Vec<(SummaryListEventKind, usize, u64, bool, bool)> = events
            .iter()
            .map(|e| (e.0, e.1, e.2, e.3, e.4))
            .collect();
        assert_eq!(
            brief,
            vec![
                (SummaryListEventKind::Select, 4, 13, false, false),
                (SummaryListEventKind::Select, 2, 12, true, false),
                (SummaryListEventKind::Open, 4, 13, false, false),
                (SummaryListEventKind::Delete, 4, 13, false, false),
            ],
            "the moved-to row is reported with its list index and id; Ctrl moves silently"
        );
    }

    #[test]
    fn home_and_end_ask_the_app_for_rows_the_window_does_not_hold() {
        use azul_core::window::VirtualKeyCode as K;

        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(
            list(&log)
                .with_window(100, 1000)
                .with_theme(UiTheme::Flat)
                .dom(),
        );
        let rows = summary_rows(&styled);
        rv::press(&styled, id(rows[1]), K::Home, &[]).expect("a key handler");
        rv::press(&styled, id(rows[1]), K::End, &[]).expect("a key handler");
        let events = log.lock().expect("log").clone();
        assert_eq!(
            events.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>(),
            vec![
                (SummaryListEventKind::Select, 0),
                (SummaryListEventKind::Select, 999)
            ]
        );
    }

    /// Primary+Down moves the focus and keeps the selection; the OTHER
    /// command key is no modifier of the list's, so Down with it held is a
    /// plain Down that selects. On a Mac Cmd is primary and Ctrl is not;
    /// elsewhere Ctrl is primary and the Win key is not.
    #[test]
    fn only_the_platforms_primary_modifier_moves_the_focus_without_selecting() {
        use azul_core::window::VirtualKeyCode as K;

        let (primary, other) = rv::command_keys();
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let rows = summary_rows(&styled);
        rv::press(&styled, id(rows[0]), K::Down, &[primary]).expect("a key handler");
        assert!(log.lock().expect("log").is_empty(), "{primary:?}+Down selects nothing");
        rv::press(&styled, id(rows[0]), K::Down, &[other]).expect("a key handler");
        let events = log.lock().expect("log").clone();
        assert_eq!(
            events.iter().map(|e| (e.0, e.1, e.2, e.3, e.4)).collect::<Vec<_>>(),
            vec![(SummaryListEventKind::Select, 2, 12, false, false)],
            "{other:?}+Down is a plain Down: it selects the next row, with no toggle modifier"
        );
    }

    #[test]
    fn the_search_scopes_and_sort_header_report() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let styled = StyledDom::create_from_dom(list(&log).with_theme(UiTheme::Flat).dom());
        let field = nodes_with(&styled, "__azul-native-summary-list-sort-field")[0];
        let field_button = styled.node_hierarchy.as_ref()[field.index()]
            .first_child_id(field)
            .expect("the field link");
        rv::fire(&styled, id(field_button), EventFilter::Hover(HoverEventFilter::Click))
            .expect("the field takes the click");
        let direction = nodes_with(&styled, "__azul-native-summary-list-sort-direction")[0];
        let direction_button = styled.node_hierarchy.as_ref()[direction.index()]
            .first_child_id(direction)
            .expect("the direction link");
        rv::fire(
            &styled,
            id(direction_button),
            EventFilter::Hover(HoverEventFilter::Click),
        )
        .expect("the toggle takes the click");
        let events = log.lock().expect("log").clone();
        assert_eq!(events[0].0, SummaryListEventKind::Sort);
        assert_eq!(events[0].5, "Date");
        assert_eq!(events[1].0, SummaryListEventKind::SortDirection);
    }

    /// The list's `Select` event (index + Shift / Ctrl) goes through the
    /// shared [`ListSelection`], keyed by the row's index in the whole list.
    #[test]
    fn a_select_event_applies_through_the_shared_list_selection() {
        use crate::widgets::list_selection::ListSelection;
        let rows = |s: &ListSelection| s.keys.as_slice().to_vec();
        let s = ListSelection::create();
        assert!(s.is_empty());
        let s = s.apply(4, false, false);
        assert_eq!(rows(&s), vec![4]);
        let s = s.apply(7, false, true);
        assert_eq!(rows(&s), vec![4, 7], "Ctrl adds");
        let s = s.apply(4, false, true);
        assert_eq!(rows(&s), vec![7], "Ctrl again removes");
        // As in Explorer and Outlook, a Ctrl+click moves the anchor even when
        // it deselects: the next Shift+click ranges from the row last clicked.
        assert_eq!(s.anchor, azul_css::corety::OptionU64::Some(4));
        let s = s.apply(9, true, false);
        assert_eq!(rows(&s), vec![4, 5, 6, 7, 8, 9], "Shift: the range from the anchor");
        assert!(s.contains(5));
        assert_eq!(s.len(), 6);
        let s = s.apply(2, true, false);
        assert_eq!(rows(&s), vec![2, 3, 4], "Shift again: the range flips around the anchor");
        let s = s.apply(9, false, false);
        assert_eq!(rows(&s), vec![9], "a plain click starts over");
    }

    #[test]
    fn a_list_without_a_theme_follows_the_app_theme_and_declares_its_structure_once() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        checks::assert_follows_the_app_theme(
            "summary_list",
            || list(&log).dom(),
            |t: UiTheme| list(&log).with_theme(t).dom(),
        );
        for theme in checks::BOTH {
            let dom = checks::under(theme, || list(&log).dom());
            theme_checks::assert_structure_is_shared(
                &format!("summary_list built for {}", theme.name()),
                &dom,
                &[],
            );
        }
    }

    /// The mark at a row's end and its name, if the row carries one.
    fn mark_of(row: &Dom) -> Option<(Vec<String>, String)> {
        fn icons(node: &Dom, out: &mut Vec<String>) {
            if let NodeType::Icon(name) = node.root.get_node_type() {
                out.push(name.as_ref().as_str().to_string());
            }
            for c in node.children.as_ref() {
                icons(c, out);
            }
        }
        let mark = theme_checks::find(row, "__azul-native-summary-list-flag")?;
        let mut glyphs = Vec::new();
        icons(mark, &mut glyphs);
        let name = mark
            .children
            .as_ref()
            .first()
            .and_then(|button| {
                button.root.attributes().as_ref().iter().find_map(|a| match a {
                    azul_core::dom::AttributeType::Alt(s) => Some(crate::engine_words::in_english(s)),
                    _ => None,
                })
            })
            .unwrap_or_default();
        Some((glyphs, name))
    }

    /// A notes list pins instead of flagging: the pinned row carries the pin,
    /// named by what a press does ("Unpin"), an unpinned row no mark (notes
    /// are pinned by a command); a list without marks has none; the default
    /// stays mail's flag on every row. The press reports `Flag` either way.
    #[test]
    fn a_list_names_its_row_mark_after_what_it_stands_for() {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let rows_of = |list: SummaryList| -> Vec<Dom> {
            let dom = list.with_theme(UiTheme::Flat).dom();
            dom.children.as_ref()[2].children.as_ref().to_vec()
        };

        // rows: spacer, Today, Welcome (flagged), Invoice, Yesterday, Lunch, spacer
        let flagged = rows_of(list(&log));
        assert_eq!(
            mark_of(&flagged[2]),
            Some((vec!["flag".to_string()], "Unflag".to_string())),
            "the default is the flag"
        );
        assert_eq!(
            mark_of(&flagged[3]),
            Some((vec!["outlined_flag".to_string()], "Flag".to_string()))
        );

        let pinned = rows_of(list(&log).with_mark(SummaryListMark::Pin));
        assert_eq!(
            mark_of(&pinned[2]),
            Some((vec!["push_pin".to_string()], "Unpin".to_string())),
            "a pinned note carries the pin, named by what a press does"
        );
        assert_eq!(mark_of(&pinned[3]), None, "an unpinned note carries no mark");

        let bare = rows_of(list(&log).with_mark(SummaryListMark::None));
        assert!(
            bare.iter().all(|row| mark_of(row).is_none()),
            "a list without marks has none"
        );
    }

    /// Flora's chosen message rests on flora's selection - the stone's soft
    /// wash by day, its deep tone at night - so it reads as chosen against
    /// the leaf the list lies on. It rested on the trough (`--fl-track`):
    /// 1.1:1 against the leaf by day and darker than it at night, no
    /// selection to see at all (AzMail, AzNotes).
    #[test]
    fn a_flora_selected_row_rests_on_floras_selection() {
        use crate::widgets::themes::flora as f;
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let dom = list(&log).with_theme(UiTheme::Flora).dom();
        let selected = theme_checks::find(&dom, "__azul-native-summary-list-row-selected")
            .expect("the selected row");
        for (dark, want) in [(false, f::LIGHT_SOFT), (true, f::DARK_DEEP)] {
            let fill = theme_checks::background(selected, dark)
                .and_then(|p| theme_checks::bg_color(&p));
            assert_eq!(fill, Some(want), "the selected row's fill (dark {dark})");
        }
    }

    /// A flora group header ("Today", "Yesterday") is flora's label
    /// (`.fl-label`): Garamond capitals, bold, tracked out, in the label ink.
    #[test]
    fn a_flora_group_header_is_floras_label_in_capitals() {
        use azul_css::props::{property::CssPropertyType, style::text::StyleTextTransform};
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let dom = list(&log).with_theme(UiTheme::Flora).dom();
        let group =
            theme_checks::find(&dom, "__azul-native-summary-list-group").expect("a group header");
        let transform = theme_checks::resolve(group, CssPropertyType::TextTransform, false, None);
        assert!(
            matches!(
                &transform,
                Some(CssProperty::TextTransform(v))
                    if v.get_property() == Some(&StyleTextTransform::Uppercase)
            ),
            "the header is set in capitals: {transform:?}"
        );
        assert_eq!(
            theme_checks::text_color(group, false),
            Some(crate::widgets::themes::flora::LIGHT_SOFT1)
        );
    }
}

/// The sort header ("Arrange by: Date modified / Newest on top") in AzNotes'
/// list column, about 300 px: flora set its two links as boxed commands in
/// capitals, wider than the column, so the caption was cut ("Arrange b") and
/// the direction box shrank under its label, which wrapped ("NEWEST ON /
/// TOP"). Chrome does the same with that CSS (a `min-width: 0` box shrinks
/// below its content, its text wraps) - the widget was wrong: the header has
/// to fit, every part in the size it has in a roomy column.
#[cfg(test)]
mod a_sort_header_fits_its_column_tests {
    use azul_core::{
        dom::{Dom, DomId, NodeId},
        geom::LogicalSize,
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use rust_fontconfig::FcFontCache;

    use super::*;
    use crate::{
        callbacks::ExternalSystemCallbacks, widgets::themes::UiTheme, window::LayoutWindow,
        window_state::FullWindowState,
    };

    /// The used sizes of the sort header's caption, field and direction in a
    /// `width` px wide list column, AzNotes' labels, flora.
    fn sort_parts(width: f32) -> [LogicalSize; 3] {
        let list = SummaryList::create(SummaryRowVec::from_vec(Vec::new()))
            .with_sort(
                AzString::from("Arrange by:"),
                AzString::from("Date modified"),
                true,
            )
            .with_sort_direction_label(AzString::from("Newest on top"))
            .with_theme(UiTheme::Flora);
        let mut dom = Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(
                Dom::create_div()
                    .with_css(&alloc::format!(
                        "display: flex; flex-direction: column; width: {width}px; height: 380px;"
                    ))
                    .with_child(list.dom()),
            );
        let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
        let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(800.0, 400.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the list lays out");
        let lr = &lw.layout_results[&DomId::ROOT_ID];
        let nodes = lr.styled_dom.node_data.as_container();
        let with_class = |class: &str| {
            nodes
                .internal
                .iter()
                .position(|n| n.has_class(class))
                .map(NodeId::new)
                .unwrap_or_else(|| panic!("no node .{class}"))
        };
        let sort = with_class("__azul-native-summary-list-sort");
        let caption = lr.styled_dom.node_hierarchy.as_ref()[sort.index()]
            .first_child_id(sort)
            .expect("the caption");
        let size = |node: NodeId| {
            let index = *lr
                .layout_tree
                .dom_to_layout
                .get(&node)
                .and_then(|v| v.first())
                .expect("the node is laid out");
            lr.layout_tree
                .get(index)
                .and_then(|n| n.used_size)
                .expect("the node has a size")
        };
        [
            size(caption),
            size(with_class("__azul-native-summary-list-sort-field")),
            size(with_class("__azul-native-summary-list-sort-direction")),
        ]
    }

    /// A column narrower than the header's three parts (a wider UI face, a
    /// longer translation, a narrow pane): the direction goes to a line of
    /// its own, so the caption is not cut and no link breaks over two lines.
    #[test]
    fn a_sort_header_wider_than_its_column_puts_the_direction_on_a_line_of_its_own() {
        let [caption, field, direction] = sort_parts(200.0);
        let [roomy_caption, roomy_field, roomy_direction] = sort_parts(800.0);
        assert!(
            (caption.width - roomy_caption.width).abs() < 0.5,
            "the caption is not cut: {} px in the column, {} px with room",
            caption.width,
            roomy_caption.width
        );
        assert!(
            (field.width - roomy_field.width).abs() < 0.5,
            "the field keeps its size: {field:?} vs {roomy_field:?}"
        );
        for (name, got, want) in [
            ("caption", caption, roomy_caption),
            ("field", field, roomy_field),
            ("direction", direction, roomy_direction),
        ] {
            assert!(
                (got.height - want.height).abs() < 0.5,
                "the {name} stays on one line: {} px high in the column, {} px with room",
                got.height,
                want.height
            );
        }
    }

    #[test]
    fn in_aznotes_list_column_a_flora_sort_header_keeps_its_caption_and_one_line_links() {
        let [caption, field, direction] = sort_parts(300.0);
        let [roomy_caption, roomy_field, roomy_direction] = sort_parts(800.0);
        assert!(
            (caption.width - roomy_caption.width).abs() < 0.5,
            "the caption is not cut: {} px in the column, {} px with room",
            caption.width,
            roomy_caption.width
        );
        assert!(
            (field.width - roomy_field.width).abs() < 0.5,
            "the field keeps its size: {field:?} vs {roomy_field:?}"
        );
        for (name, got, want) in [
            ("caption", caption, roomy_caption),
            ("field", field, roomy_field),
            ("direction", direction, roomy_direction),
        ] {
            assert!(
                (got.height - want.height).abs() < 0.5,
                "the {name} stays on one line: {} px high in the column, {} px with room",
                got.height,
                want.height
            );
        }
    }
}

#[cfg(test)]
#[path = "summary_list_fixed_test.rs"]
mod summary_list_fixed_test;

#[cfg(test)]
#[path = "summary_list_header_test.rs"]
mod summary_list_header_test;

#[cfg(test)]
#[path = "summary_list_dot_test.rs"]
mod summary_list_dot_test;

#[cfg(test)]
#[path = "summary_list_tooltip_test.rs"]
mod summary_list_tooltip_test;
