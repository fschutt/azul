//! Thumbnail strip widget - a list of previews the user picks from and
//! reorders: PowerPoint's slide rail (a column: the number beside each
//! slide) and its slide sorter (a wrapping grid: the number under each),
//! with section headers that fold their run of items away.
//!
//! THE APP OWNS THE ITEMS: each [`ThumbnailItem`] carries the preview `Dom`
//! the app drew (the strip gives it a `thumb_width` x `thumb_height` px box
//! that clips it), its number, its accessible name, a badge glyph (a build,
//! a transition), and whether it is selected, hidden (dimmed) or the first
//! of a section ([`ThumbnailItem::section`]: a header titled so goes before
//! it; [`ThumbnailItem::section_collapsed`] folds the section's items). One
//! callback reports what happened ([`ThumbnailStripEvent`]):
//!
//! - `Select` (a click, or an arrow key: the item `index`; `shift` extends
//!   from the anchor, `ctrl` toggles - the app's selection rule);
//! - `Activate` (a double-click or Enter: open it in the editor);
//! - `Move` (a drag dropped on another item, or Ctrl+Up / Ctrl+Down: move
//!   `index` - and the app's other selected items - so they stand before the
//!   item that is now at `target`; `target == count` is the end);
//! - `Delete` (Delete / Backspace on the focused item);
//! - `SectionToggled` (a click on a header: `index` is the section's first
//!   item);
//! - `SectionRename` (a click, or Enter or Space, on the pen at the front of a
//!   header's title, which a strip made `with_rename_sections(true)` has:
//!   `index` is the section's first item; the app lets the person type the
//!   new title);
//! - `ContextMenu` (a right click, a press-and-hold, the Menu key or
//!   Shift+F10 on item `index`: the app opens its menu for the selection and
//!   selects the item first when it is not in it);
//! - `SelectAll` (Ctrl+A or Cmd+A: the app selects every item).
//!
//! DRAG REORDER goes through the engine's drag and drop: every item is
//! `draggable`; `DragStart` sets the item's index as drag data (MIME
//! [`DRAG_MIME`]), `DragOver` accepts a move, `Drop` reports the `Move`.
//! A drop on an item after the dragged one puts the dragged one after it,
//! a drop on one before puts it before.
//!
//! KEYBOARD (WAI-ARIA APG listbox): the items are ONE Tab stop - the active
//! item. Up / Down (and Left / Right in the grid) select the neighbour and
//! take the focus there, Shift extends; Home / End go to the ends; Ctrl /
//! Cmd + Up / Down move the item; Enter activates; Delete / Backspace delete;
//! Ctrl / Cmd + A selects all; the Menu key and Shift+F10 ask for the menu.
//!
//! THOUSANDS OF ITEMS (a window of the list, as the mail `SummaryList` has):
//! the strip builds the items it is handed and nothing else, so an app with a
//! long list hands it a window. [`ThumbnailStrip::with_window`] says where the
//! window starts and how long the whole list is. Spacers stand for the items
//! above and below, every item has one fixed height
//! ([`ThumbnailStrip::item_height_px`]), and an item keeps its key whichever
//! window it is built in, so the focus and the hover stay on it. The events
//! carry the index in the WHOLE list. A settled scroll sends a `Scroll` event
//! whose `index` is the first item in view: the app hands the window around
//! it. An arrow key that aims past the window scrolls there, selects the item
//! and so asks the app for its window. A screen reader hears each item as
//! "n of the whole count". In a grid the app also says how many items a row
//! holds ([`ThumbnailStrip::with_window`]), the window starts at a row and
//! the items are `item_width_px` wide. The section headers of a window are
//! `SECTION_PX` tall; [`ThumbnailStrip::with_headers_outside`] names how many
//! stand above and below. The app leaves the items of a folded section out
//! of the window and out of the count.
//!
//! Key types: [`ThumbnailStrip`], [`ThumbnailItem`], [`ThumbnailStripEvent`].

use alloc::vec::Vec;

use azul_core::{
    callbacks::{CoreCallbackData, Update},
    dom::{AttributeType, Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClass::Class, IdOrClassVec},
    events::FocusEventFilter,
    refany::RefAny,
    geom::LogicalPosition,
    window::VirtualKeyCode,
};
use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut,
    impl_vec_partialeq,
    props::{
        basic::length::FloatValue,
        layout::{
            LayoutAlignContent, LayoutAlignItems, LayoutBoxSizing, LayoutDisplay,
            LayoutFlexDirection, LayoutFlexShrink, LayoutFlexWrap, LayoutHeight, LayoutMinHeight,
            LayoutMarginLeft, LayoutOverflow, LayoutPosition, LayoutWidth,
        },
        property::CssProperty,
        style::StyleCursor,
    },
    AzString,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::{
        roving::{self, Step},
        themes::{OptionUiTheme, UiTheme},
    },
};

/// The key of an item of a windowed strip (and of its section header, with the
/// high bit set): an item is the same item, with its focus and hover, whichever
/// window it is built in.
const STRIP_KEY: u8 = 0x53;
/// What an item of a windowed strip adds around its preview, px: the theme's
/// padding and the preview's border. The item is exactly this and the preview
/// tall (`ThumbnailStrip::item_height_px`).
const WINDOW_FRAME_PX: f32 = 12.0;
/// The line of the number under a preview in a windowed grid, px.
const WINDOW_NUMBER_PX: f32 = 20.0;
/// A section header in a windowed strip, px.
pub const SECTION_PX: f32 = 28.0;

/// The MIME type of a thumbnail drag: the dragged item's index as decimal text.
pub const DRAG_MIME: &str = "application/x-azul-thumbnail";

/// The strip's class.
pub(crate) const STRIP_CLASS: &str = "__azul-native-thumbnail-strip";
/// The strip's class in the grid layout (added to [`STRIP_CLASS`]).
pub(crate) const GRID_CLASS: &str = "__azul-native-thumbnail-strip-grid";
/// How far the items of a section stand in from the left in a column, px: a header and its items read as an outline.
pub(crate) const SECTION_INDENT_PX: isize = 16;

/// The pen in a section header (it asks for a new title).
pub(crate) const SECTION_PEN_CLASS: &str = "__azul-native-thumbnail-strip-section-pen";
/// A section header.
pub(crate) const SECTION_CLASS: &str = "__azul-native-thumbnail-strip-section";
/// An item.
pub(crate) const ITEM_CLASS: &str = "__azul-native-thumbnail-strip-item";
/// A selected item (added to [`ITEM_CLASS`]).
pub(crate) const ITEM_SELECTED_CLASS: &str = "__azul-native-thumbnail-strip-item-selected";
/// A hidden item (added to [`ITEM_CLASS`]).
pub(crate) const ITEM_HIDDEN_CLASS: &str = "__azul-native-thumbnail-strip-item-hidden";
/// An item's number and badge.
pub(crate) const NUMBER_CLASS: &str = "__azul-native-thumbnail-strip-number";
/// An item's badge glyph.
pub(crate) const BADGE_CLASS: &str = "__azul-native-thumbnail-strip-badge";
/// The box that holds an item's preview.
pub(crate) const THUMB_CLASS: &str = "__azul-native-thumbnail-strip-thumb";

// ==== Types ====

/// A column (the slide rail) or a wrapping grid (the slide sorter).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ThumbnailStripLayout {
    /// Single vertical strip of thumbnails.
    #[default]
    Column,
    /// Wrapping multi-column grid of thumbnails.
    Grid,
}

/// One preview of the strip.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct ThumbnailItem {
    /// The preview the app drew; the strip clips it to its box.
    pub content: Dom,
    /// The number shown beside (column) or under (grid) the preview.
    pub label: AzString,
    /// The accessible name ("Slide 3: Why local-first").
    pub name: AzString,
    /// A glyph under the number (a `Dom::create_icon` name), or empty.
    pub badge: AzString,
    /// Non-empty: a section titled so starts at this item.
    pub section: AzString,
    /// Selected.
    pub selected: bool,
    /// Hidden from the show: dimmed.
    pub hidden: bool,
    /// The section that starts here is folded: its items are not shown.
    pub section_collapsed: bool,
}

impl ThumbnailItem {
    /// An item showing `content`, numbered `label`, named `name`.
    ///
    /// # Arguments
    ///
    /// * `content` - Content parameter (`Dom`, for example `Dom::create_div()`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ThumbnailItem` instance ready for configuration or use.
    #[must_use]
    pub const fn create(content: Dom, label: AzString, name: AzString) -> Self {
        Self {
            content,
            label,
            name,
            badge: AzString::from_const_str(""),
            section: AzString::from_const_str(""),
            selected: false,
            hidden: false,
            section_collapsed: false,
        }
    }

    /// The badge glyph.
    #[must_use]
    pub fn with_badge(mut self, badge: AzString) -> Self {
        self.badge = badge;
        self
    }

    /// A section titled `title` starts at this item.
    #[must_use]
    pub fn with_section(mut self, title: AzString) -> Self {
        self.section = title;
        self
    }

    /// Selected or not.
    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Hidden (dimmed) or not.
    #[must_use]
    pub const fn with_hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// The section that starts here folded or not.
    #[must_use]
    pub const fn with_section_collapsed(mut self, collapsed: bool) -> Self {
        self.section_collapsed = collapsed;
        self
    }
}

impl_option!(
    ThumbnailItem,
    OptionThumbnailItem,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    ThumbnailItem,
    ThumbnailItemVec,
    ThumbnailItemVecDestructor,
    ThumbnailItemVecDestructorType,
    ThumbnailItemVecSlice,
    OptionThumbnailItem
);
impl_vec_clone!(ThumbnailItem, ThumbnailItemVec, ThumbnailItemVecDestructor);
impl_vec_debug!(ThumbnailItem, ThumbnailItemVec);
impl_vec_partialeq!(ThumbnailItem, ThumbnailItemVec);
impl_vec_mut!(ThumbnailItem, ThumbnailItemVec);

/// What happened in the strip.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThumbnailStripEventKind {
    /// Item `index` was clicked or reached with an arrow key.
    Select,
    /// Item `index` was double-clicked or Enter was pressed on it.
    Activate,
    /// Move item `index` (and the other selected items) before the item at
    /// `target` (`target` = the count: to the end).
    Move,
    /// Delete / Backspace on item `index`.
    Delete,
    /// The section whose first item is `index` was folded or unfolded.
    SectionToggled,
    /// Item `index` was right-clicked or long-pressed, or the Menu key or Shift+F10 was pressed on
    /// it: the app opens its menu for the selection, and selects the item first when it is not in
    /// the selection (`shift` and `ctrl` say what was held on a click).
    ContextMenu,
    /// Ctrl+A (Cmd+A) was pressed on item `index`: the app selects every item.
    SelectAll,
    /// A windowed strip was scrolled and stopped: `index` is the first item in view. The app
    /// hands the strip a window around it.
    Scroll,
    // APPENDED for ABI stability: the variants above keep the numbers an earlier build gave them
    /// The pen in front of the title of the section whose first item is `index` was pressed: the section's
    /// title is to be changed. The section keeps its fold.
    SectionRename,
}

/// One action in the strip.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ThumbnailStripEvent {
    /// The item acted on.
    pub index: usize,
    /// `Move`: where it goes (before the item now at `target`).
    pub target: usize,
    /// What happened.
    pub kind: ThumbnailStripEventKind,
    /// `Select`: Shift was held (extend from the anchor).
    pub shift: bool,
    /// `Select`: the primary modifier was held (toggle): Cmd on macOS, Ctrl elsewhere.
    pub ctrl: bool,
}

impl ThumbnailStripEvent {
    /// A `kind` event on item `index`, no target, no modifiers.
    #[must_use]
    pub const fn create(kind: ThumbnailStripEventKind, index: usize) -> Self {
        Self {
            index,
            target: 0,
            kind,
            shift: false,
            ctrl: false,
        }
    }
}

/// Callback invoked for an action in the strip.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Event payload `ThumbnailStripEvent` describing the user action or widget state transition.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ThumbnailStripOnEventCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ThumbnailStripEvent) -> Update;
impl_widget_callback!(
    ThumbnailStripOnEvent,
    OptionThumbnailStripOnEvent,
    ThumbnailStripOnEventCallback,
    ThumbnailStripOnEventCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ThumbnailStripOnEventCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: THUMBNAIL_STRIP_ON_EVENT_INVOKER,
    invoker_ty:     AzThumbnailStripOnEventCallbackInvoker,
    thunk_fn:       az_thumbnail_strip_on_event_callback_thunk,
    setter_fn:      AzApp_setThumbnailStripOnEventCallbackInvoker,
    from_handle_fn: AzThumbnailStripOnEventCallback_createFromHostHandle,
    from_handle_byref_fn: AzThumbnailStripOnEventCallback_createFromHostHandleByref,
    extra_args:     [ event: ThumbnailStripEvent ],
}

/// The strip of previews (module docs).
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct ThumbnailStrip {
    /// The items, in order.
    pub items: ThumbnailItemVec,
    /// Every action in the strip.
    pub on_event: OptionThumbnailStripOnEvent,
    /// The strip's accessible name ("Slides").
    pub accessibility_name: AzString,
    /// The item holding the Tab stop (the current slide).
    pub active: usize,
    /// A preview box's width, px.
    pub thumb_width: f32,
    /// A preview box's height, px.
    pub thumb_height: f32,
    /// A column or a grid.
    pub layout: ThumbnailStripLayout,
    /// A window of a long list: the index of `items[0]` in the whole list (module docs).
    pub first_item: usize,
    /// A window of a long list: how many items the whole list has; 0 means `items` is all of it.
    pub total_items: usize,
    /// A window of a grid: how many items a row holds (a column holds one).
    pub columns: usize,
    /// A window: how many section headers stand above the items it holds.
    pub headers_above: usize,
    /// A window: how many section headers stand below the items it holds.
    pub headers_below: usize,
    /// Explicit widget theme (`with_theme`), or `None` to follow the app theme.
    pub theme: OptionUiTheme,
    /// Whether the app changes the title of a section (it answers [`ThumbnailStripEventKind::SectionRename`]): each section header
    /// then has a pen, a button of its own that the keyboard reaches.
    pub rename_sections: bool,
}

impl ThumbnailStrip {
    /// A column of `items` with 160 x 90 px previews, the first active.
    ///
    /// # Arguments
    ///
    /// * `items` - Items parameter (`ThumbnailItemVec`, passed as `ThumbnailItemVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ThumbnailStrip` instance ready for configuration or use.
    #[must_use]
    pub fn create(items: ThumbnailItemVec) -> Self {
        Self {
            items,
            on_event: None.into(),
            accessibility_name: AzString::tr("azul-thumbnails-label"),
            active: 0,
            thumb_width: 160.0,
            thumb_height: 90.0,
            layout: ThumbnailStripLayout::Column,
            first_item: 0,
            total_items: 0,
            columns: 1,
            headers_above: 0,
            headers_below: 0,
            theme: OptionUiTheme::None,
            rename_sections: false,
        }
    }

    /// Adds an item at the end.
    pub fn add_item(&mut self, item: ThumbnailItem) {
        let mut items = core::mem::replace(&mut self.items, ThumbnailItemVec::from_const_slice(&[]))
            .into_library_owned_vec();
        items.push(item);
        self.items = ThumbnailItemVec::from_vec(items);
    }

    /// Builder method for `add_item`.
    #[must_use]
    pub fn with_item(mut self, item: ThumbnailItem) -> Self {
        self.add_item(item);
        self
    }

    /// The item holding the Tab stop.
    pub const fn set_active(&mut self, active: usize) {
        self.active = active;
    }

    /// Builder method for `set_active`.
    #[must_use]
    pub const fn with_active(mut self, active: usize) -> Self {
        self.set_active(active);
        self
    }

    /// The preview box's size, px.
    pub const fn set_thumb_size(&mut self, width: f32, height: f32) {
        self.thumb_width = width.max(1.0);
        self.thumb_height = height.max(1.0);
    }

    /// Builder method for `set_thumb_size`.
    #[must_use]
    pub const fn with_thumb_size(mut self, width: f32, height: f32) -> Self {
        self.set_thumb_size(width, height);
        self
    }

    /// A column or a grid.
    pub const fn set_layout(&mut self, layout: ThumbnailStripLayout) {
        self.layout = layout;
    }

    /// Builder method for `set_layout`.
    #[must_use]
    pub const fn with_layout(mut self, layout: ThumbnailStripLayout) -> Self {
        self.set_layout(layout);
        self
    }

    /// The strip holds a window of a long list: `items[0]` is item `first_item` of `total_items`,
    /// a row of a grid holds `columns` items (module docs, THOUSANDS OF ITEMS).
    pub const fn set_window(&mut self, first_item: usize, total_items: usize, columns: usize) {
        self.first_item = first_item;
        self.total_items = total_items;
        self.columns = if columns == 0 { 1 } else { columns };
    }

    /// Builder method for `set_window`.
    #[must_use]
    pub const fn with_window(mut self, first_item: usize, total_items: usize, columns: usize) -> Self {
        self.set_window(first_item, total_items, columns);
        self
    }

    /// Whether the app changes the title of a section: each section header has a pen that asks for it.
    pub const fn set_rename_sections(&mut self, on: bool) {
        self.rename_sections = on;
    }

    /// Builder method for `set_rename_sections`.
    #[must_use]
    pub const fn with_rename_sections(mut self, on: bool) -> Self {
        self.set_rename_sections(on);
        self
    }

    /// How many section headers stand above and below the window.
    pub const fn set_headers_outside(&mut self, above: usize, below: usize) {
        self.headers_above = above;
        self.headers_below = below;
    }

    /// Builder method for `set_headers_outside`.
    #[must_use]
    pub const fn with_headers_outside(mut self, above: usize, below: usize) -> Self {
        self.set_headers_outside(above, below);
        self
    }

    /// The height in px of one item of a windowed strip: the preview and its frame, and in a grid
    /// the line of the number. The app multiplies it by the rows it scrolls past.
    #[must_use]
    pub const fn item_height_px(&self) -> f32 {
        let frame = self.thumb_height + WINDOW_FRAME_PX;
        match self.layout {
            ThumbnailStripLayout::Column => frame,
            ThumbnailStripLayout::Grid => frame + WINDOW_NUMBER_PX,
        }
    }

    /// The width in px of one item of a windowed grid: the preview and its frame. A grid of width
    /// `w` px (less its padding) holds `floor(w / item_width_px)` items in a row.
    #[must_use]
    pub const fn item_width_px(&self) -> f32 {
        self.thumb_width + WINDOW_FRAME_PX
    }

    /// Whether `items` is a window of a longer list.
    #[must_use]
    pub const fn is_windowed(&self) -> bool {
        self.total_items > 0 && (self.first_item > 0 || self.total_items > self.items.len())
    }

    /// The strip's accessible name.
    pub fn set_accessibility_name(&mut self, name: AzString) {
        self.accessibility_name = name;
    }

    /// Builder method for `set_accessibility_name`.
    #[must_use]
    pub fn with_accessibility_name(mut self, name: AzString) -> Self {
        self.set_accessibility_name(name);
        self
    }

    /// Every action in the strip.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `ThumbnailStripOnEventCallback` invoked by `ThumbnailStrip::set_on_event` (`ThumbnailStripOnEventCallback` callback wrapper).
    pub fn set_on_event<C: Into<ThumbnailStripOnEventCallback>>(&mut self, data: RefAny, cb: C) {
        self.on_event = Some(ThumbnailStripOnEvent {
            refany: data,
            callback: cb.into(),
        })
        .into();
    }

    /// Builder method for `set_on_event`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `cb` - Callback of type `ThumbnailStripOnEventCallback` invoked by `ThumbnailStrip::with_on_event` (`ThumbnailStripOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ThumbnailStrip` with `on event` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_event<C: Into<ThumbnailStripOnEventCallback>>(
        mut self,
        data: RefAny,
        cb: C,
    ) -> Self {
        self.set_on_event(data, cb);
        self
    }

    /// Pin the widget theme; unset, the strip follows the app theme.
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Replaces `self` with an empty strip and returns the original.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::default();
        core::mem::swap(&mut s, self);
        s
    }

    /// The strip's DOM, in the pinned theme's look or both looks merged
    /// (the previews are built once).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `ThumbnailStrip::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(self.dom_with_defaults())
    }

    /// [`Self::dom`] before the layout defaults of its root move below the app's css.
    fn dom_with_defaults(self) -> Dom {
        let look = look_for(self.theme);
        build(self, &look)
    }
}

impl Default for ThumbnailStrip {
    fn default() -> Self {
        Self::create(ThumbnailItemVec::from_const_slice(&[]))
    }
}

impl From<ThumbnailStrip> for Dom {
    fn from(s: ThumbnailStrip) -> Self {
        s.dom()
    }
}

/// Where a dragged item goes when it is dropped on item `on`: after it when
/// it came from before it, before it otherwise (`target` of a `Move`).
#[must_use]
pub const fn drop_target(from: usize, on: usize) -> usize {
    if from < on {
        on + 1
    } else {
        on
    }
}

// ==== The look and the DOM ====

/// What a theme decides about a strip: the SKIN of each part, laid over the
/// part's base (`THUMBNAIL_*_BASE`) by [`build`].
#[derive(Debug, Clone, Default)]
pub(crate) struct ThumbnailStripLook {
    /// The strip (its ground, its padding).
    pub strip: Vec<CssPropertyWithConditions>,
    /// A section header.
    pub section: Vec<CssPropertyWithConditions>,
    /// A section header's chevron.
    pub section_icon: Vec<CssPropertyWithConditions>,
    /// An item (its spacing, its focus ring).
    pub item: Vec<CssPropertyWithConditions>,
    /// Added to a selected item.
    pub item_selected: Vec<CssPropertyWithConditions>,
    /// An item's number column.
    pub number: Vec<CssPropertyWithConditions>,
    /// An item's badge glyph.
    pub badge: Vec<CssPropertyWithConditions>,
    /// The preview box.
    pub thumb: Vec<CssPropertyWithConditions>,
    /// Added to a selected item's preview box.
    pub thumb_selected: Vec<CssPropertyWithConditions>,
    /// Added to a hidden item's preview box.
    pub thumb_hidden: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the strip, if it has one.
    pub marker: Option<&'static str>,
}

// ---- the base: the strip's structure, in every theme ----

/// The column: items top to bottom, scrolling when they overflow.
pub(crate) static THUMBNAIL_COLUMN_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Column)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Auto)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
];

/// The grid: items in rows that wrap, scrolling when they overflow.
pub(crate) static THUMBNAIL_GRID_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_wrap(LayoutFlexWrap::Wrap)),
    CssPropertyWithConditions::simple(CssProperty::const_align_content(LayoutAlignContent::Start)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Auto)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
];

/// A section header: chevron and title on one line, the strip's full width.
pub(crate) static THUMBNAIL_SECTION_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::Px(
        azul_css::props::basic::pixel::PixelValue::const_percent(100),
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Default)),
];

/// A column item: the number beside the preview.
pub(crate) static THUMBNAIL_ITEM_COLUMN_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Start)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Default)),
];

/// A grid item: the preview over the number.
pub(crate) static THUMBNAIL_ITEM_GRID_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Column)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Default)),
];

/// The width of the rail's number column (column layout): three digits of
/// the 12 px number or one 14 px badge, whichever is wider, fit in it.
const NUMBER_COLUMN_WIDTH_PX: f32 = 24.0;

/// The number column: the number over the badge.
pub(crate) static THUMBNAIL_NUMBER_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Column)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// The preview box: the positioning context of the app's preview, clipping it.
pub(crate) static THUMBNAIL_THUMB_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// The look a strip with the theme option `theme` is built with: the pinned
/// theme's own look, or the one of the theme the DOM is being built for
/// (the previews are built once).
pub(crate) fn look_for(theme: OptionUiTheme) -> ThumbnailStripLook {
    use crate::widgets::themes::{flat, flora};
    match crate::widgets::themes::theme_blocks::live_theme(theme) {
        UiTheme::Flat => flat::thumbnail_strip_look(),
        UiTheme::Flora => flora::thumbnail_strip_look(),
    }
}

/// A part's declarations: its base (the structure), then the look's skin.
fn part(
    base: &[CssPropertyWithConditions],
    skin: &[CssPropertyWithConditions],
) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(crate::widgets::themes::decl::on_base(base, skin))
}

/// What every node of one strip shares: the app's hook, the items shown
/// (as indices into the items, in DOM order) and the drag in flight.
struct StripShared {
    on_event: OptionThumbnailStripOnEvent,
    visible: Vec<usize>,
    /// The window of a long list the strip holds, if it holds one.
    window: Option<StripWindow>,
    drag_from: Option<usize>,
    grid: bool,
    /// The item showing the drop line, which side (`true`: after) and its
    /// node.
    indicated: Option<(usize, bool, azul_core::dom::DomNodeId)>,
}

/// What a windowed strip knows of the whole list.
#[derive(Debug, Clone, Copy)]
struct StripWindow {
    /// The items of the whole list.
    total: usize,
    /// The items in a row (1 in a column).
    columns: usize,
    /// The height of a row of items, px.
    pitch: f32,
    /// The height of the section headers above the window, px.
    above_px: f32,
}

/// An item's (or a section header's) payload: its index and the shared part.
struct ItemData {
    index: usize,
    shared: RefAny,
}

/// The strip's DOM in `look`: [header?, item].. for the items shown.
#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
pub(crate) fn build(strip: ThumbnailStrip, look: &ThumbnailStripLook) -> Dom {
    use azul_core::a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec};

    let item_px = strip.item_height_px();
    let item_width = strip.item_width_px();
    let windowed = strip.is_windowed();
    let ThumbnailStrip {
        items,
        on_event,
        accessibility_name,
        active,
        thumb_width,
        thumb_height,
        layout,
        first_item,
        total_items,
        columns,
        headers_above,
        headers_below,
        theme: _,
        rename_sections,
    } = strip;
    let grid = layout == ThumbnailStripLayout::Grid;
    let items = items.into_library_owned_vec();
    // The place of the first item in the whole list: 0 unless the strip is a window.
    let first = if windowed { first_item } else { 0 };
    let columns = if grid { columns.max(1) } else { 1 };

    // The items shown, by their index in the whole list: everything but the runs of folded
    // sections.
    let mut visible = Vec::with_capacity(items.len());
    let mut folded = false;
    for (i, item) in items.iter().enumerate() {
        if !item.section.as_str().is_empty() {
            folded = item.section_collapsed;
        }
        if !folded {
            visible.push(first + i);
        }
    }
    let stop = visible.iter().position(|&i| i == active).unwrap_or(0);
    let window = windowed.then_some(StripWindow {
        total: total_items,
        columns,
        pitch: item_px,
        above_px: headers_above as f32 * SECTION_PX,
    });
    let shared = RefAny::new(StripShared {
        on_event,
        visible: visible.clone(),
        window,
        drag_from: None,
        grid,
        indicated: None,
    });

    let mut children: Vec<Dom> = Vec::with_capacity(items.len() + 4);
    // The spacers above and below the items built: the rows they stand for, and the headers.
    let spacers = window.map(|_| {
        window_spacers(first, visible.len(), total_items, columns, item_px, headers_above, headers_below)
    });
    if let Some((top, _)) = spacers {
        children.push(strip_spacer(top, grid, "top"));
    }
    let mut position = 0usize;
    // the items after a section's header stand in from the left in a column (an outline); a window that starts below a header is
    // already inside a section
    let mut in_section = headers_above > 0;
    for (local, item) in items.into_iter().enumerate() {
        let index = first + local;
        let ThumbnailItem {
            content,
            label,
            name,
            badge,
            section,
            selected,
            hidden,
            section_collapsed,
        } = item;
        if !section.as_str().is_empty() {
            let data = RefAny::new(ItemData {
                index,
                shared: shared.clone(),
            });
            let data_for_pen = data.clone();
            in_section = true;
            let state = if section_collapsed {
                AccessibilityState::Collapsed
            } else {
                AccessibilityState::Expanded
            };
            let mut header_css = crate::widgets::themes::decl::on_base(THUMBNAIL_SECTION_BASE, &look.section);
            if windowed {
                header_css.extend(window_box_extra(SECTION_PX, None));
            }
            // the fold chevron, the pen when the app changes titles, the title
            let mut header_parts = alloc::vec![Dom::create_icon(AzString::from_const_str(if section_collapsed {
                "chevron_right"
            } else {
                "expand_more"
            }))
            .with_css_props(part(&[], &look.section_icon))];
            if rename_sections {
                header_parts.push(section_pen(data_for_pen, &look.section_icon));
            }
            header_parts.push(crate::widgets::widget_p_with_text(section.clone()));
            let mut header = Dom::create_div()
                    .with_class(AzString::from_const_str(SECTION_CLASS))
                    .with_css_props(CssPropertyWithConditionsVec::from_vec(header_css))
                    .with_accessibility_info(AccessibilityInfo {
                        role: AccessibilityRole::Grouping,
                        accessibility_name: Some(section).into(),
                        states: AccessibilityStateVec::from_vec(alloc::vec![state]),
                        ..Default::default()
                    })
                    .with_callbacks(
                        alloc::vec![CoreCallbackData::create(
                            EventFilter::Hover(HoverEventFilter::Click),
                            data,
                            on_section_click as usize,
                        )]
                        .into(),
                    )
                    .with_children(DomVec::from_vec(header_parts));
            if windowed {
                header.set_key((STRIP_KEY | 0x80, index));
            }
            children.push(header);
        }
        if visible.get(position) != Some(&index) {
            continue;
        }
        let tab = roving::item_tab_index(position, stop);
        position += 1;

        let mut number_parts = alloc::vec![crate::widgets::widget_p_with_text(label)];
        if !badge.as_str().is_empty() {
            number_parts.push(
                Dom::create_icon(badge)
                    .with_class(AzString::from_const_str(BADGE_CLASS))
                    .with_css_props(part(&[], &look.badge)),
            );
        }
        let mut number_css = crate::widgets::themes::decl::on_base(THUMBNAIL_NUMBER_BASE, &look.number);
        if !grid {
            // One column for every number and badge, as PowerPoint's rail
            // has: sized by its content, a badge under the number (or a
            // two-digit number) widened the column and pushed that item's
            // preview right of the others'.
            number_css.push(crate::widgets::themes::decl::px_width(NUMBER_COLUMN_WIDTH_PX));
            number_css.push(crate::widgets::themes::decl::px_min_width(NUMBER_COLUMN_WIDTH_PX));
        }
        let number = Dom::create_div()
            .with_class(AzString::from_const_str(NUMBER_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(number_css))
            .with_children(DomVec::from_vec(number_parts));

        let mut thumb_skin = look.thumb.clone();
        if selected {
            thumb_skin.extend(look.thumb_selected.iter().cloned());
        }
        if hidden {
            thumb_skin.extend(look.thumb_hidden.iter().cloned());
        }
        let mut thumb_css = crate::widgets::themes::decl::on_base(THUMBNAIL_THUMB_BASE, &thumb_skin);
        thumb_css.push(CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::px(
            thumb_width,
        ))));
        thumb_css.push(CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::px(
            thumb_height,
        ))));
        let thumb = Dom::create_div()
            .with_class(AzString::from_const_str(THUMB_CLASS))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(thumb_css))
            .with_child(content);

        let mut skin = look.item.clone();
        if selected {
            skin.extend(look.item_selected.iter().cloned());
        }
        if windowed {
            // One fixed height (and width in a grid): the spacers stand for as many px as the
            // items they replace.
            skin.extend(window_box_extra(item_px, grid.then_some(item_width)));
        }
        if in_section && !grid {
            skin.push(CssPropertyWithConditions::simple(CssProperty::const_margin_left(
                LayoutMarginLeft::const_px(SECTION_INDENT_PX),
            )));
        }
        let mut classes = alloc::vec![Class(AzString::from_const_str(ITEM_CLASS))];
        if selected {
            classes.push(Class(AzString::from_const_str(ITEM_SELECTED_CLASS)));
        }
        if hidden {
            classes.push(Class(AzString::from_const_str(ITEM_HIDDEN_CLASS)));
        }
        let data = RefAny::new(ItemData {
            index,
            shared: shared.clone(),
        });
        let callbacks = alloc::vec![
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::Click), data.clone(), on_item_click as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::DoubleClick), data.clone(), on_item_double_click as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::RightMouseUp), data.clone(), on_item_context_menu as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::LongPress), data.clone(), on_item_context_menu as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::DragStart), data.clone(), on_item_drag_start as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::DragOver), data.clone(), on_item_drag_over as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::DragLeave), data.clone(), on_item_drag_leave as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::DragEnd), data.clone(), on_item_drag_end as usize),
            CoreCallbackData::create(EventFilter::Hover(HoverEventFilter::Drop), data.clone(), on_item_drop as usize),
            CoreCallbackData::create(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), data, on_item_key as usize),
        ];
        let parts = if grid {
            alloc::vec![thumb, number]
        } else {
            alloc::vec![number, thumb]
        };
        let mut item_dom = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(classes))
            .with_css_props(part(
                if grid {
                    THUMBNAIL_ITEM_GRID_BASE
                } else {
                    THUMBNAIL_ITEM_COLUMN_BASE
                },
                &skin,
            ))
            .with_tab_index(tab)
            .with_attribute(AttributeType::Draggable(true))
            .with_accessibility_info(AccessibilityInfo {
                role: AccessibilityRole::ListItem,
                accessibility_name: Some(name).into(),
                states: roving::selection_states(selected),
                // Its place in the whole list, which the built window is only a part of.
                position_in_set: if windowed { Some(index + 1).into() } else { None.into() },
                ..Default::default()
            })
            .with_callbacks(callbacks.into())
            .with_children(DomVec::from_vec(parts));
        if windowed {
            item_dom.set_key((STRIP_KEY, index));
        }
        children.push(item_dom);
    }
    if let Some((_, bottom)) = spacers {
        children.push(strip_spacer(bottom, grid, "bottom"));
    }

    let mut classes = alloc::vec![Class(AzString::from_const_str(STRIP_CLASS))];
    if grid {
        classes.push(Class(AzString::from_const_str(GRID_CLASS)));
    }
    if let Some(marker) = look.marker {
        classes.push(Class(AzString::from_const_str(marker)));
    }
    let mut root = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(classes))
        .with_css_props(part(
            if grid {
                THUMBNAIL_GRID_BASE
            } else {
                THUMBNAIL_COLUMN_BASE
            },
            &look.strip,
        ))
        // A list of the previews, several may be selected.
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::List,
            accessibility_name: Some(accessibility_name).into(),
            states: AccessibilityStateVec::from_vec(alloc::vec![AccessibilityState::Multiselectable]),
            // The size of the whole list, not of the window.
            size_of_set: if windowed { Some(total_items).into() } else { None.into() },
            ..Default::default()
        })
        .with_children(DomVec::from_vec(children));
    if windowed {
        // The app hears where a scroll stopped and hands the window around it.
        root = root.with_callbacks(
            alloc::vec![crate::widgets::list_view::scroll_settled_hook(
                on_strip_scroll_settled,
                shared,
            )]
            .into(),
        );
    }
    root
}

/// The heights in px of the spacers above and below a window of `shown` items that starts at item
/// `first` of a list of `total` items laid in `columns` columns of rows `item_px` tall: the rows
/// they stand for, and the section headers outside the window.
#[must_use]
#[allow(clippy::cast_precision_loss)]
fn window_spacers(
    first: usize,
    shown: usize,
    total: usize,
    columns: usize,
    item_px: f32,
    headers_above: usize,
    headers_below: usize,
) -> (f32, f32) {
    let columns = columns.max(1);
    let rows_above = first / columns;
    let rows_in = shown.div_ceil(columns);
    let rows_below = total.div_ceil(columns).saturating_sub(rows_above + rows_in);
    (
        rows_above as f32 * item_px + headers_above as f32 * SECTION_PX,
        rows_below as f32 * item_px + headers_below as f32 * SECTION_PX,
    )
}

/// The height (and width) of the items and headers of a windowed strip: fixed, so the spacers
/// stand for as many px as the boxes they replace.
fn window_box_extra(height: f32, width: Option<f32>) -> Vec<CssPropertyWithConditions> {
    use crate::widgets::themes::decl;
    let mut css = alloc::vec![
        decl::px_height(height),
        decl::no_shrink(),
        CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    ];
    if let Some(width) = width {
        css.push(decl::px_width(width));
    }
    css
}

/// A spacer `px` tall: the rows above or below the window. In a grid it takes a whole line.
#[allow(clippy::cast_possible_truncation)] // px, from an f32 and no larger
fn strip_spacer(px: f32, grid: bool, which: &'static str) -> Dom {
    use crate::widgets::themes::decl;
    let mut css = alloc::vec![decl::no_shrink(), decl::grow(0)];
    if grid {
        css.push(CssPropertyWithConditions::simple(CssProperty::const_width(
            LayoutWidth::Px(azul_css::props::basic::pixel::PixelValue::const_percent(100)),
        )));
    }
    crate::widgets::window_spacer(
        css,
        f64::from(px),
        f64::from(azul_css::props::basic::pixel::MAX_LENGTH_PX),
        |piece| decl::px_height(piece as f32),
    )
    .with_key((STRIP_KEY, which))
}

/// A scroll over a windowed strip stopped: the app hears the first item in view.
extern "C" fn on_strip_scroll_settled(mut shared: RefAny, info: CallbackInfo) -> Update {
    let Some(window) = shared.downcast_ref::<StripShared>().and_then(|s| s.window) else {
        return Update::DoNothing;
    };
    let node = info.get_hit_node();
    let (offset, size) = crate::widgets::list_view::scroll_window_of(&info, node);
    let rows = window.total.div_ceil(window.columns);
    let (row, _) = crate::widgets::list_view::ListView::visible_row_range(
        (offset.y - window.above_px).max(0.0),
        size.height,
        window.pitch,
        rows,
    );
    let first = (row * window.columns).min(window.total.saturating_sub(1));
    emit(
        &mut shared,
        info,
        ThumbnailStripEvent::create(ThumbnailStripEventKind::Scroll, first),
    )
}

// ==== The callbacks ====

/// The item's index and the strip's shared part.
fn item_of(data: &mut RefAny) -> Option<(usize, RefAny)> {
    let d = data.downcast_ref::<ItemData>()?;
    Some((d.index, d.shared.clone()))
}

/// Hands `event` to the app.
fn emit(shared: &mut RefAny, info: CallbackInfo, event: ThumbnailStripEvent) -> Update {
    let hook = match shared.downcast_ref::<StripShared>() {
        Some(s) => s.on_event.clone(),
        None => return Update::DoNothing,
    };
    match hook.as_ref() {
        Some(ThumbnailStripOnEvent { refany, callback }) => callback.invoke(refany.clone(), info, event),
        None => Update::DoNothing,
    }
}

/// A click on an item: select it (Shift extends, Ctrl / Cmd toggles).
extern "C" fn on_item_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let mut event = ThumbnailStripEvent::create(ThumbnailStripEventKind::Select, index);
    event.shift = ks.shift_down();
    event.ctrl = ks.primary_down();
    emit(&mut shared, info, event)
}

/// A double-click on an item: activate it.
extern "C" fn on_item_double_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    emit(
        &mut shared,
        info,
        ThumbnailStripEvent::create(ThumbnailStripEventKind::Activate, index),
    )
}

/// A right click or a press-and-hold on an item: the app opens its menu.
extern "C" fn on_item_context_menu(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let mut event = ThumbnailStripEvent::create(ThumbnailStripEventKind::ContextMenu, index);
    event.shift = ks.shift_down();
    event.ctrl = ks.primary_down();
    emit(&mut shared, info, event)
}

/// A drag leaves an item: its index is the drag's data.
extern "C" fn on_item_drag_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    info.set_drag_data(
        AzString::from_const_str(DRAG_MIME),
        alloc::format!("{index}").into_bytes(),
    );
    if let Some(mut s) = shared.downcast_mut::<StripShared>() {
        s.drag_from = Some(index);
    }
    Update::DoNothing
}

/// The index of the dragged item the drag's data names.
fn dragged_index(info: &CallbackInfo) -> Option<usize> {
    info.get_drag_data(DRAG_MIME)
        .into_option()
        .and_then(|bytes| core::str::from_utf8(bytes.as_ref()).ok().and_then(|s| s.trim().parse::<usize>().ok()))
}

/// The drop line of an item: 3 px in the system accent, inset on the side
/// a drop lands (`Some(true)`: after it - the bottom in a column, the right
/// in a grid); `None` takes it away. In the RIGHT shadow slot, which no
/// item look uses, and as a transient override (a rebuild leaves no trace).
fn drop_line(info: &CallbackInfo, grid: bool, after: Option<bool>) -> CssProperty {
    use azul_css::{
        css::CssPropertyValue,
        props::{
            basic::{color::ColorU, pixel::PixelValue, pixel::PixelValueNoPercent},
            style::{BoxShadowClipMode, StyleBoxShadow},
        },
    };
    let Some(after) = after else {
        return CssProperty::BoxShadowRight(CssPropertyValue::Initial);
    };
    let accent = info
        .get_system_style()
        .colors
        .accent
        .into_option()
        .unwrap_or(ColorU { r: 0, g: 120, b: 215, a: 255 });
    let d: isize = if after { -3 } else { 3 };
    let (x, y) = if grid { (d, 0) } else { (0, d) };
    let px = |v: isize| PixelValueNoPercent {
        inner: PixelValue::const_px(v),
    };
    CssProperty::box_shadow_right(StyleBoxShadow {
        offset_x: px(x),
        offset_y: px(y),
        blur_radius: px(0),
        spread_radius: px(0),
        clip_mode: BoxShadowClipMode::Inset,
        color: accent,
    })
}

/// A drag over an item: it takes a move, and shows where the drop lands.
extern "C" fn on_item_drag_over(mut data: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    info.set_drop_effect(azul_core::drag::DropEffect::Move);
    let Some((on, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let node = info.get_hit_node();
    let from_data = dragged_index(&info);
    let (grid, after) = {
        let Some(mut s) = shared.downcast_mut::<StripShared>() else {
            return Update::DoNothing;
        };
        let after = s.drag_from.or(from_data).filter(|f| *f != on).map(|f| drop_target(f, on) > on);
        let now = after.map(|a| (on, a, node));
        if s.indicated.map(|(i, a, _)| (i, a)) == now.map(|(i, a, _)| (i, a)) {
            return Update::DoNothing;
        }
        s.indicated = now;
        (s.grid, after)
    };
    let line = drop_line(&info, grid, after);
    info.override_css_property(node, line);
    Update::DoNothing
}

/// A drag leaves an item: its drop line goes.
extern "C" fn on_item_drag_leave(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((on, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let grid = match shared.downcast_mut::<StripShared>() {
        Some(mut s) => {
            if s.indicated.is_some_and(|(i, _, _)| i == on) {
                s.indicated = None;
            }
            s.grid
        }
        None => return Update::DoNothing,
    };
    let node = info.get_hit_node();
    let line = drop_line(&info, grid, None);
    info.override_css_property(node, line);
    Update::DoNothing
}

/// The drag ends without a drop on an item (cancelled, dropped elsewhere):
/// the last drop line goes.
extern "C" fn on_item_drag_end(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((_, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let (grid, shown) = match shared.downcast_mut::<StripShared>() {
        Some(mut s) => (s.grid, s.indicated.take()),
        None => return Update::DoNothing,
    };
    if let Some((_, _, node)) = shown {
        let line = drop_line(&info, grid, None);
        info.override_css_property(node, line);
    }
    Update::DoNothing
}

/// A drop on an item: its drop line goes, the dragged item moves next to it.
extern "C" fn on_item_drop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((on, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let from_data = dragged_index(&info);
    let (grid, from_drag) = match shared.downcast_mut::<StripShared>() {
        Some(mut s) => {
            s.indicated = None;
            (s.grid, s.drag_from.take())
        }
        None => (false, None),
    };
    let node = info.get_hit_node();
    let line = drop_line(&info, grid, None);
    info.override_css_property(node, line);
    let Some(from) = from_data.or(from_drag) else {
        return Update::DoNothing;
    };
    if from == on {
        return Update::DoNothing;
    }
    let mut event = ThumbnailStripEvent::create(ThumbnailStripEventKind::Move, from);
    event.target = drop_target(from, on);
    emit(&mut shared, info, event)
}

/// The pen in front of a section's title: a press on it, or Enter or Space on it, asks the app to change the title (the section keeps
/// its fold). It is a button with a name and a place in the Tab order.
fn section_pen(data: RefAny, icon_look: &[CssPropertyWithConditions]) -> Dom {
    Dom::create_icon(AzString::from_const_str("edit"))
        .with_class(AzString::from_const_str(SECTION_PEN_CLASS))
        .with_accessibility_info(azul_core::a11y::AccessibilityInfo::named(
            AzString::tr("azul-thumbnails-section-rename"),
            azul_core::a11y::AccessibilityRole::PushButton,
        ))
        .with_tab_index(azul_core::dom::TabIndex::Auto)
        .with_css_props(part(
            &[
                CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
                CssPropertyWithConditions::simple(CssProperty::const_margin_left(LayoutMarginLeft::const_px(2))),
            ],
            icon_look,
        ))
        .with_callbacks(
            alloc::vec![CoreCallbackData::create(
                EventFilter::Hover(HoverEventFilter::Click),
                data,
                on_section_rename_click as usize,
            )]
            .into(),
        )
}

/// A click on the pen of a section header: its title is to be changed. The header's own click (fold) does not follow.
extern "C" fn on_section_rename_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    info.stop_propagation();
    emit(
        &mut shared,
        info,
        ThumbnailStripEvent::create(ThumbnailStripEventKind::SectionRename, index),
    )
}

/// A click on a section header: fold or unfold its section.
extern "C" fn on_section_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    emit(
        &mut shared,
        info,
        ThumbnailStripEvent::create(ThumbnailStripEventKind::SectionToggled, index),
    )
}

/// A key on the focused item (module docs, KEYBOARD).
extern "C" fn on_item_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use VirtualKeyCode as K;

    let ks = info.get_current_keyboard_state();
    let Some(key) = ks.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    if ks.alt_down() {
        return Update::DoNothing;
    }
    let shift = ks.shift_down();
    let ctrl = ks.primary_down();
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let Some((visible, grid, window)) = shared
        .downcast_ref::<StripShared>()
        .map(|s| (s.visible.clone(), s.grid, s.window))
    else {
        return Update::DoNothing;
    };
    let Some(local) = visible.iter().position(|&i| i == index) else {
        return Update::DoNothing;
    };
    // A window steps over the whole list, whose items are all shown (the app leaves the items of
    // a folded section out of it); a strip that is not one steps over the items shown.
    let (position, count) = match window {
        Some(w) => (index, w.total),
        None => (local, visible.len()),
    };
    let step = match key {
        K::Up => Some(Step::Previous),
        K::Down => Some(Step::Next),
        K::Left if grid => Some(Step::Previous),
        K::Right if grid => Some(Step::Next),
        K::Home => Some(Step::First),
        K::End => Some(Step::Last),
        _ => None,
    };
    if let Some(step) = step {
        let arrow = matches!(key, K::Up | K::Down | K::Left | K::Right);
        if ctrl {
            if !arrow {
                return Update::DoNothing;
            }
            // Ctrl / Cmd + arrow: move the item past its neighbour.
            info.prevent_default();
            let target = match (window, step) {
                (Some(_), Step::Previous) => index.checked_sub(1),
                (Some(w), _) => (index + 1 < w.total).then_some(index + 2),
                (None, Step::Previous) => position.checked_sub(1).map(|p| visible[p]),
                (None, _) => visible.get(position + 1).map(|&next| next + 1),
            };
            let Some(target) = target else {
                return Update::DoNothing;
            };
            let mut event = ThumbnailStripEvent::create(ThumbnailStripEventKind::Move, index);
            event.target = target;
            return emit(&mut shared, info, event);
        }
        info.prevent_default();
        let Some(next) = roving::step_target(position, count, step, false) else {
            return Update::DoNothing;
        };
        if next == position {
            return Update::DoNothing;
        }
        // The item's place among the items built, or none when it is past the window.
        let next_local = match window {
            Some(_) => visible.iter().position(|&i| i == next),
            None => Some(next),
        };
        let focused = info.get_hit_node();
        if let Some(strip) = info.get_parent(focused) {
            match (next_local, window) {
                (Some(next_local), _) => {
                    let nodes = roving::items_of(&info, strip, ITEM_CLASS);
                    if next_local < nodes.len() {
                        roving::move_stop(&mut info, &nodes, next_local);
                    }
                }
                (None, Some(w)) => {
                    // The strip shows the row the app is about to hand: its place in the whole
                    // list is its row times the height of a row.
                    #[allow(clippy::cast_precision_loss)]
                    let y = (next / w.columns.max(1)) as f32 * w.pitch + w.above_px;
                    info.scroll_to(strip.dom, strip.node, LogicalPosition::new(0.0, y));
                }
                (None, None) => {}
            }
        }
        let selected = if window.is_some() { next } else { visible[next] };
        let mut event = ThumbnailStripEvent::create(ThumbnailStripEventKind::Select, selected);
        event.shift = shift;
        return emit(&mut shared, info, event);
    }
    match key {
        K::Return if !ctrl && !shift => {
            info.prevent_default();
            emit(
                &mut shared,
                info,
                ThumbnailStripEvent::create(ThumbnailStripEventKind::Activate, index),
            )
        }
        K::Delete | K::Back => {
            info.prevent_default();
            emit(
                &mut shared,
                info,
                ThumbnailStripEvent::create(ThumbnailStripEventKind::Delete, index),
            )
        }
        K::A if ctrl && !shift => {
            info.prevent_default();
            emit(
                &mut shared,
                info,
                ThumbnailStripEvent::create(ThumbnailStripEventKind::SelectAll, index),
            )
        }
        K::Apps => {
            info.prevent_default();
            emit(
                &mut shared,
                info,
                ThumbnailStripEvent::create(ThumbnailStripEventKind::ContextMenu, index),
            )
        }
        K::F10 if shift => {
            info.prevent_default();
            emit(
                &mut shared,
                info,
                ThumbnailStripEvent::create(ThumbnailStripEventKind::ContextMenu, index),
            )
        }
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
mod thumbnail_strip_tests {
    use std::sync::{Arc, Mutex};

    use azul_core::{
        a11y::{AccessibilityRole, AccessibilityState},
        dom::{DomId, DomNodeId, NodeId, NodeType, TabIndex},
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::VirtualKeyCode as K,
    };

    use super::*;
    use crate::{
        callbacks::CallbackChange,
        widgets::{
            roving::test_support as rv,
            themes::{theme_blocks::checks, theme_checks},
        },
    };

    type Log = Arc<Mutex<Vec<String>>>;

    extern "C" fn record(mut data: RefAny, _: CallbackInfo, e: ThumbnailStripEvent) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push(format!(
                "{:?} {} {}{}{}",
                e.kind,
                e.index,
                e.target,
                if e.shift { " shift" } else { "" },
                if e.ctrl { " ctrl" } else { "" }
            ));
        }
        Update::RefreshDom
    }

    fn log() -> Log {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn preview(n: usize) -> Dom {
        Dom::create_div().with_class(AzString::from(format!("preview-{n}")))
    }

    fn item(n: usize) -> ThumbnailItem {
        ThumbnailItem::create(
            preview(n),
            AzString::from(format!("{}", n + 1)),
            AzString::from(format!("Slide {}", n + 1)),
        )
    }

    /// Four slides: a section "Intro" at the first, slide 2 selected, slide 3
    /// hidden with a badge, slide 2 active.
    fn strip(log: &Log) -> ThumbnailStrip {
        ThumbnailStrip::create(ThumbnailItemVec::from_vec(vec![
            item(0).with_section(AzString::from("Intro")),
            item(1).with_selected(true),
            item(2).with_hidden(true).with_badge(AzString::from("star")),
            item(3),
        ]))
        .with_active(1)
        .with_thumb_size(160.0, 90.0)
        .with_accessibility_name(AzString::from("Slides"))
        .with_on_event(RefAny::new(log.clone()), record as ThumbnailStripOnEventCallbackType)
    }

    fn texts(node: &Dom, out: &mut Vec<String>) {
        if let NodeType::Text(s) = node.root.get_node_type() {
            if !s.as_ref().as_str().is_empty() {
                out.push(s.as_ref().as_str().to_string());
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

    /// The strip's direct children's node ids, in order.
    fn children(styled: &StyledDom) -> Vec<NodeId> {
        let hierarchy = styled.node_hierarchy.as_ref();
        let mut out = Vec::new();
        let mut next = hierarchy[0].first_child_id(NodeId::new(0));
        while let Some(n) = next {
            out.push(n);
            next = hierarchy[n.index()].next_sibling_id();
        }
        out
    }

    fn sized(w: f32, h: f32) -> [CssProperty; 2] {
        [
            CssProperty::const_width(LayoutWidth::px(w)),
            CssProperty::const_height(LayoutHeight::px(h)),
        ]
    }

    #[test]
    fn a_column_shows_each_preview_in_its_box_beside_its_number_after_its_section_header() {
        let log = log();
        for theme in checks::BOTH {
            let dom = strip(&log).with_theme(theme).dom();
            let kids = dom.children.as_ref();
            assert_eq!(kids.len(), 5, "{}: the header and four items", theme.name());
            assert!(theme_checks::has_class(&kids[0], SECTION_CLASS));
            let mut header = Vec::new();
            texts(&kids[0], &mut header);
            assert_eq!(header, vec![String::from("Intro")]);
            for (n, kid) in kids[1..].iter().enumerate() {
                assert!(theme_checks::has_class(kid, ITEM_CLASS), "{}", theme.name());
                let number = theme_checks::find(kid, NUMBER_CLASS).expect("the number");
                let mut label = Vec::new();
                texts(number, &mut label);
                assert_eq!(label, vec![format!("{}", n + 1)]);
                let thumb = theme_checks::find(kid, THUMB_CLASS).expect("the preview box");
                let props = checks::live_properties(thumb);
                for want in sized(160.0, 90.0) {
                    assert!(props.contains(&want), "{}: {want:?} in {props:?}", theme.name());
                }
                assert!(
                    theme_checks::find(thumb, &format!("preview-{n}")).is_some(),
                    "the app's preview sits in the box"
                );
            }
            assert!(theme_checks::find(&kids[3], BADGE_CLASS).is_some(), "slide 3 shows its badge");
            assert!(!theme_checks::has_class(&dom, GRID_CLASS));
        }
    }

    #[test]
    fn a_grid_wraps_its_items() {
        let log = log();
        let dom = strip(&log)
            .with_layout(ThumbnailStripLayout::Grid)
            .with_theme(UiTheme::Flat)
            .dom();
        assert!(theme_checks::has_class(&dom, GRID_CLASS));
        assert!(checks::live_properties(&dom)
            .contains(&CssProperty::const_flex_wrap(LayoutFlexWrap::Wrap)));
    }

    #[test]
    fn a_folded_section_hides_its_items_until_the_next_section() {
        let log = log();
        let dom = ThumbnailStrip::create(ThumbnailItemVec::from_vec(vec![
            item(0).with_section(AzString::from("A")).with_section_collapsed(true),
            item(1),
            item(2).with_section(AzString::from("B")),
            item(3),
        ]))
        .with_on_event(RefAny::new(log.clone()), record as ThumbnailStripOnEventCallbackType)
        .with_theme(UiTheme::Flat)
        .dom();
        let kids = dom.children.as_ref();
        assert_eq!(kids.len(), 4, "header A, header B, slides 3 and 4");
        assert!(theme_checks::has_class(&kids[0], SECTION_CLASS));
        assert!(theme_checks::has_class(&kids[1], SECTION_CLASS));
        assert!(theme_checks::find(&kids[2], "preview-2").is_some());
        let state = kids[0]
            .root
            .get_accessibility_info()
            .map(|i| i.states.as_ref().to_vec())
            .unwrap_or_default();
        assert!(state.contains(&AccessibilityState::Collapsed), "{state:?}");
    }

    #[test]
    fn selected_and_hidden_items_are_marked_and_announced() {
        let log = log();
        let dom = strip(&log).with_theme(UiTheme::Flat).dom();
        let info = dom.root.get_accessibility_info().expect("a11y");
        assert_eq!(info.role, AccessibilityRole::List);
        assert_eq!(info.accessibility_name.as_ref().map(crate::engine_words::in_english), Some(String::from("Slides")));
        let kids = dom.children.as_ref();
        assert!(theme_checks::has_class(&kids[2], ITEM_SELECTED_CLASS));
        assert!(theme_checks::has_class(&kids[3], ITEM_HIDDEN_CLASS));
        let item = kids[2].root.get_accessibility_info().expect("a11y");
        assert_eq!(item.role, AccessibilityRole::ListItem);
        assert_eq!(item.accessibility_name.as_ref().map(crate::engine_words::in_english), Some(String::from("Slide 2")));
        assert!(item.states.as_ref().contains(&AccessibilityState::Selected));
        let other = kids[1].root.get_accessibility_info().expect("a11y");
        assert_eq!(
            other.states.as_ref(),
            &[AccessibilityState::Unselected],
            "an item that is not selected is told as not selected"
        );
        assert_ne!(kids[1].root.get_style(), kids[2].root.get_style(), "the selection shows");
    }

    #[test]
    fn the_active_item_is_the_one_tab_stop_and_the_keys_select_move_activate_and_delete() {
        let log = log();
        let styled = StyledDom::create_from_dom(strip(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let items = &kids[1..];
        let stops: Vec<bool> = items
            .iter()
            .map(|n| styled.node_data.as_ref()[n.index()].get_tab_index() == Some(TabIndex::Auto))
            .collect();
        assert_eq!(stops, vec![false, true, false, false]);

        let (_, changes) = rv::press(&styled, id(items[1]), K::Down, &[]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), Some(id(items[2])));
        assert!(rv::prevented(&changes));
        rv::press(&styled, id(items[1]), K::Down, &[K::LShift]);
        let (primary, _) = rv::command_keys();
        rv::press(&styled, id(items[1]), K::Down, &[primary]);
        rv::press(&styled, id(items[1]), K::Up, &[primary]);
        rv::press(&styled, id(items[1]), K::Return, &[]);
        rv::press(&styled, id(items[1]), K::Delete, &[]);
        rv::press(&styled, id(items[1]), K::Home, &[]);
        let (_, changes) = rv::press(&styled, id(items[0]), K::Up, &[]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), None, "the first item holds at the top");
        assert_eq!(
            *log.lock().expect("log"),
            vec![
                "Select 2 0",
                "Select 2 0 shift",
                "Move 1 3",
                "Move 1 0",
                "Activate 1 0",
                "Delete 1 0",
                "Select 0 0",
            ]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_click_selects_a_double_click_activates_and_a_header_click_folds_its_section() {
        let log = log();
        let styled = StyledDom::create_from_dom(strip(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        rv::fire(&styled, id(kids[3]), EventFilter::Hover(HoverEventFilter::Click)).expect("a click target");
        rv::fire(&styled, id(kids[3]), EventFilter::Hover(HoverEventFilter::DoubleClick)).expect("a double-click target");
        rv::fire(&styled, id(kids[0]), EventFilter::Hover(HoverEventFilter::Click)).expect("the header");
        assert_eq!(
            *log.lock().expect("log"),
            vec!["Select 2 0", "Activate 2 0", "SectionToggled 0 0"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_drag_onto_another_item_moves_it_there() {
        let log = log();
        let styled = StyledDom::create_from_dom(strip(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let items = &kids[1..];
        assert!(
            styled.node_data.as_ref()[items[0].index()]
                .attributes()
                .as_ref()
                .contains(&AttributeType::Draggable(true)),
            "an item is draggable"
        );
        let (_, changes) = rv::fire(&styled, id(items[0]), EventFilter::Hover(HoverEventFilter::DragStart))
            .expect("a drag source");
        assert!(changes.iter().any(|c| matches!(
            c,
            CallbackChange::SetDragData { mime_type, data }
                if mime_type.as_str() == DRAG_MIME && data.as_slice() == b"0"
        )));
        let (_, changes) = rv::fire(&styled, id(items[2]), EventFilter::Hover(HoverEventFilter::DragOver))
            .expect("a drop target");
        assert!(changes.iter().any(|c| matches!(c, CallbackChange::AcceptDrop)));
        rv::fire(&styled, id(items[2]), EventFilter::Hover(HoverEventFilter::Drop)).expect("a drop target");
        rv::fire(&styled, id(items[3]), EventFilter::Hover(HoverEventFilter::DragStart));
        rv::fire(&styled, id(items[1]), EventFilter::Hover(HoverEventFilter::Drop));
        assert_eq!(
            *log.lock().expect("log"),
            vec!["Move 0 3", "Move 3 1"].into_iter().map(String::from).collect::<Vec<_>>()
        );
    }

    /// The drop indicator a change sets on a node: `(node, Some(offset_y))`
    /// for a line (an inset shadow in the right slot), `(node, None)` for a
    /// cleared one.
    fn indicators(changes: &[CallbackChange]) -> Vec<(NodeId, Option<isize>)> {
        use azul_css::props::basic::pixel::PixelValue;
        let mut out = Vec::new();
        for change in changes {
            if let CallbackChange::OverrideNodeCssProperties { node_id, properties, .. } = change {
                for p in properties.as_ref() {
                    if let CssProperty::BoxShadowRight(value) = p {
                        out.push((
                            *node_id,
                            value.get_property().map(|s| {
                                let px: PixelValue = s.offset_y.inner;
                                px.number.get() as isize
                            }),
                        ));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn a_drag_over_an_item_draws_a_line_where_the_drop_lands_and_leaving_clears_it() {
        let log = log();
        let styled = StyledDom::create_from_dom(strip(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let items = &kids[1..];
        rv::fire(&styled, id(items[0]), EventFilter::Hover(HoverEventFilter::DragStart)).expect("a drag source");
        // Slide 1 over slide 3: the drop lands after slide 3, the line is at its
        // bottom (an inset shadow moved up).
        let (_, changes) = rv::fire(&styled, id(items[2]), EventFilter::Hover(HoverEventFilter::DragOver))
            .expect("a drop target");
        let lines = indicators(&changes);
        assert_eq!(lines.len(), 1, "one line: {lines:?}");
        assert_eq!(lines[0].0, items[2]);
        assert!(lines[0].1.is_some_and(|y| y < 0), "at the bottom: {lines:?}");
        // Leaving the item takes it away.
        let (_, changes) = rv::fire(&styled, id(items[2]), EventFilter::Hover(HoverEventFilter::DragLeave))
            .expect("a drag-leave handler");
        assert_eq!(indicators(&changes), vec![(items[2], None)]);
        // Slide 4 over slide 2: the drop lands before it, the line is at its top.
        rv::fire(&styled, id(items[3]), EventFilter::Hover(HoverEventFilter::DragStart));
        let (_, changes) = rv::fire(&styled, id(items[1]), EventFilter::Hover(HoverEventFilter::DragOver))
            .expect("a drop target");
        let lines = indicators(&changes);
        assert!(lines.len() == 1 && lines[0].1.is_some_and(|y| y > 0), "at the top: {lines:?}");
        // The drop clears it too.
        let (_, changes) = rv::fire(&styled, id(items[1]), EventFilter::Hover(HoverEventFilter::Drop))
            .expect("a drop target");
        assert_eq!(indicators(&changes), vec![(items[1], None)]);
        // A drag that ends without a drop (cancelled, dropped elsewhere) takes the last line away.
        rv::fire(&styled, id(items[0]), EventFilter::Hover(HoverEventFilter::DragStart)).expect("a drag source");
        rv::fire(&styled, id(items[2]), EventFilter::Hover(HoverEventFilter::DragOver)).expect("a drop target");
        let (_, changes) = rv::fire(&styled, id(items[0]), EventFilter::Hover(HoverEventFilter::DragEnd))
            .expect("the dragged item hears the end of the drag");
        assert_eq!(indicators(&changes), vec![(items[2], None)]);
        // With no line shown there is nothing to take away.
        let (_, changes) = rv::fire(&styled, id(items[0]), EventFilter::Hover(HoverEventFilter::DragEnd))
            .expect("the dragged item hears the end of the drag");
        assert!(indicators(&changes).is_empty());
    }

    #[test]
    fn a_right_click_a_long_press_the_menu_key_and_ctrl_a_ask_the_app() {
        let log = log();
        let styled = StyledDom::create_from_dom(strip(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let items = &kids[1..];
        let (primary, _) = rv::command_keys();
        rv::fire(&styled, id(items[2]), EventFilter::Hover(HoverEventFilter::RightMouseUp))
            .expect("an item takes the right click");
        rv::fire(&styled, id(items[0]), EventFilter::Hover(HoverEventFilter::LongPress))
            .expect("an item takes the long press");
        rv::press(&styled, id(items[1]), K::Apps, &[]).expect("a key handler");
        rv::press(&styled, id(items[1]), K::F10, &[K::LShift]).expect("a key handler");
        let (update, _) = rv::press(&styled, id(items[1]), K::F10, &[]).expect("a key handler");
        assert_eq!(update, Update::DoNothing, "F10 alone is the app's menu bar");
        rv::press(&styled, id(items[3]), K::A, &[primary]).expect("a key handler");
        let (update, _) = rv::press(&styled, id(items[3]), K::A, &[]).expect("a key handler");
        assert_eq!(update, Update::DoNothing, "a plain A is a letter");
        assert_eq!(
            log.lock().expect("log").as_slice(),
            [
                "ContextMenu 2 0",
                "ContextMenu 0 0",
                "ContextMenu 1 0",
                "ContextMenu 1 0",
                "SelectAll 3 0",
            ]
        );
    }

    #[test]
    fn a_drop_after_the_dragged_item_lands_after_and_before_it_lands_before() {
        assert_eq!(drop_target(0, 2), 3);
        assert_eq!(drop_target(3, 1), 1);
        assert_eq!(drop_target(2, 2), 2);
    }

    #[test]
    fn a_strip_without_a_theme_follows_the_app_theme_and_declares_its_structure_once() {
        let log = log();
        for layout in [ThumbnailStripLayout::Column, ThumbnailStripLayout::Grid] {
            checks::assert_follows_the_app_theme(
                "thumbnail_strip",
                || strip(&log).with_layout(layout).dom(),
                |t: UiTheme| strip(&log).with_layout(layout).with_theme(t).dom(),
            );
            for theme in checks::BOTH {
                let dom = checks::under(theme, || strip(&log).with_layout(layout).dom());
                theme_checks::assert_structure_is_shared(
                    &format!("thumbnail_strip built for {}", theme.name()),
                    &dom,
                    &[],
                );
                theme_checks::assert_theme_invariants(&format!("thumbnail_strip ({})", theme.name()), &dom);
            }
        }
    }
}

#[cfg(test)]
#[path = "thumbnail_strip_window_test.rs"]
mod thumbnail_strip_window_test;

#[cfg(test)]
#[path = "thumbnail_strip_section_test.rs"]
mod thumbnail_strip_section_test;
