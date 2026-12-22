//! Toolbar widget - a row of tool buttons, toggles, drop-down (menu) buttons,
//! separators, spacers and embedded app controls (a search field), with
//! the items that do not fit moving into a "more" menu when the bar is
//! narrow. The command bar of a file manager, a mail list, a PDF viewer, a
//! paint app - not the ribbon (`ribbon.rs`).
//!
//! THE APP OWNS THE ITEMS: each [`ToolbarItem`] says what it is
//! ([`ToolbarItemKind`]), its `id` (what its events carry: "bold"), its
//! label, its icon (a `Dom::create_icon` name), whether a toggle is pressed,
//! why it is disabled (an empty reason: enabled), the choices of a menu
//! button. One callback reports what happened ([`ToolbarEvent`]):
//!
//! - `Activate` (a button, or an embedded control picked from the "more"
//!   menu, was clicked or pressed with Enter / Space);
//! - `Toggle` (a toggle was clicked: `pressed` is its NEW state - the app
//!   stores it and rebuilds);
//! - `Choose` (a choice of a menu button: `choice` is its index).
//!
//! EACH TOOL IS THE `Button` WIDGET with the toolbar's look handed in as its
//! styles (as the ribbon does): a quiet key - no face at rest, the hover
//! face under the pointer, the pressed face while held, a toggle that is on
//! pushed in - so a disabled tool is the Button's (dimmed, inert, announced
//! unavailable, its reason as a tooltip) and Enter / Space are its
//! activation. An icon-only tool is named by its label and shows it as a
//! tooltip under the pointer.
//!
//! OVERFLOW: the bar measures itself. After every layout that changes its
//! size it reports a `Resize` event with its width and its tools' measured
//! widths; the app stores them and builds the bar with them
//! ([`Toolbar::with_available_width`], [`Toolbar::with_measured_widths`];
//! 0 = no limit, like the data table's viewport). An item not measured yet
//! counts its estimate ([`item_width`]: the padding, the 20 px icon, the
//! label at 0.6 em a character, the menu arrow). When they do not fit, the
//! items at the END move, one by one,
//! into the menu of a "more" button (`more_horiz`) at the end of the bar -
//! except the ones marked [`ToolbarItem::never_overflow`] (the search
//! field). In the menu a button is an entry, a toggle a check entry, a menu
//! button a submenu of its choices, a separator a separator.
//!
//! KEYBOARD (WAI-ARIA APG toolbar): the tools are ONE Tab stop. Left /
//! Right move between them (wrapping), Home / End go to the ends, Enter /
//! Space press the focused tool, Down opens a menu button's menu (and the
//! "more" menu). An embedded control keeps its own Tab stop.
//!
//! Key types: [`Toolbar`], [`ToolbarItem`], [`ToolbarEvent`].

use alloc::vec::Vec;

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec},
    callbacks::Update,
    dom::{Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass::Class, IdOrClassVec, OptionDom},
    events::FocusEventFilter,
    menu::{
        Menu, MenuItem, MenuItemIcon, MenuItemState, MenuItemVec, MenuPopupPosition, OptionMenuItemIcon,
        StringMenuItem,
    },
    refany::RefAny,
    window::VirtualKeyCode,
};
use azul_css::{
    corety::U32Vec,
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut, impl_vec_partialeq,
    props::{
        basic::{length::FloatValue, StyleFontSize},
        layout::{
            LayoutAlignItems, LayoutBoxSizing, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutFlexShrink, LayoutFlexWrap, LayoutHeight, LayoutJustifyContent, LayoutMarginLeft,
            LayoutMarginRight, LayoutMinHeight, LayoutMinWidth, LayoutOverflow, LayoutPaddingBottom,
            LayoutPaddingLeft, LayoutPaddingRight, LayoutPaddingTop, LayoutWidth,
        },
        property::CssProperty,
        style::{
            BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
            LayoutBorderTopWidth, StyleBorderBottomStyle, StyleBorderLeftStyle,
            StyleBorderRightStyle, StyleBorderTopStyle, StyleCursor,
        },
    },
    AzString, StringVec,
};

use crate::{
    callbacks::CallbackInfo,
    widgets::{
        button::{ButtonOnClick, ButtonOnClickCallbackType},
        roving::{self, Step},
        themes::{OptionUiTheme, UiTheme},
    },
};

/// The toolbar's class.
pub(crate) const TOOLBAR_CLASS: &str = "__azul-native-toolbar";
/// A tool (a button, a toggle, a menu button, the "more" button): the items
/// the arrow keys walk.
pub(crate) const ITEM_CLASS: &str = "__azul-native-toolbar-item";
/// A toggle that is on (added to [`ITEM_CLASS`]).
pub(crate) const ITEM_PRESSED_CLASS: &str = "__azul-native-toolbar-item-pressed";
/// The "more" button (added to [`ITEM_CLASS`]).
pub(crate) const MORE_CLASS: &str = "__azul-native-toolbar-more";
/// A separator.
pub(crate) const SEPARATOR_CLASS: &str = "__azul-native-toolbar-separator";
/// A spacer (it takes the free width: the items after it go to the right).
pub(crate) const SPACER_CLASS: &str = "__azul-native-toolbar-spacer";
/// The box around an embedded app control.
pub(crate) const CUSTOM_CLASS: &str = "__azul-native-toolbar-custom";

/// What the "more" button is called (and shows as its tooltip).
pub const TOOLBAR_MORE_LABEL: &str = "More";

// ---- the metrics the overflow estimate and the bases share ----

/// A tool's font size, px (the label's width is estimated from it).
pub(crate) const TOOLBAR_FONT_PX: f32 = 13.0;
/// A tool's icon box, px (an 18 px glyph and its side bearings).
pub(crate) const TOOLBAR_ICON_PX: f32 = 20.0;
/// A menu button's arrow, px.
pub(crate) const TOOLBAR_ARROW_PX: f32 = 16.0;
/// A tool's border and padding across, px (1 + 5 on each side).
pub(crate) const TOOLBAR_ITEM_PAD_PX: f32 = 12.0;
/// The gap between a tool's icon, label and arrow, px.
pub(crate) const TOOLBAR_GAP_PX: f32 = 4.0;
/// The space after every item, px.
pub(crate) const TOOLBAR_ITEM_GAP_PX: f32 = 2.0;
/// A separator across: 1 px and 4 px either side.
pub(crate) const TOOLBAR_SEPARATOR_PX: f32 = 9.0;
/// The "more" button across (an icon-only tool).
pub(crate) const TOOLBAR_MORE_PX: f32 = TOOLBAR_ITEM_PAD_PX + TOOLBAR_ICON_PX + TOOLBAR_ITEM_GAP_PX;
/// A label's width per character, in em (a little more than the UI face's
/// average, so an estimate errs toward overflowing, never toward clipping).
pub(crate) const TOOLBAR_CHAR_EM: f32 = 0.6;
/// A tool's least height, px: a tool is as tall as its label needs when the system's text size
/// makes the label taller than this.
pub(crate) const TOOLBAR_ITEM_HEIGHT_PX: isize = crate::widgets::themes::control_size::NORMAL.height;

// ==== Types ====

/// What a toolbar item is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ToolbarItemKind {
    /// A command: a click reports `Activate`.
    #[default]
    Button,
    /// On or off: a click reports `Toggle` with the new state.
    Toggle,
    /// A drop-down button: a click opens a menu of its `choices`; a pick
    /// reports `Choose`.
    MenuButton,
    /// A thin rule between groups of tools.
    Separator,
    /// The free width: the items after it sit at the bar's right end.
    Spacer,
    /// An app control (a search field, a zoom box): `content`, `width` px
    /// wide.
    Custom,
}

/// One item of a toolbar.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct ToolbarItem {
    /// The app's name for the item ("bold"): what its events carry.
    pub id: AzString,
    /// The label: shown beside the icon when `show_label` (or when there is
    /// no icon), the accessible name and tooltip otherwise.
    pub label: AzString,
    /// The icon (a `Dom::create_icon` name), or empty.
    pub icon: AzString,
    /// A longer description for the tooltip and screen readers, or empty.
    pub tooltip: AzString,
    /// Why the item cannot be used now ("Select a file first"); empty =
    /// enabled.
    pub disabled_reason: AzString,
    /// A menu button's choices.
    pub choices: StringVec,
    /// A custom item's control.
    pub content: OptionDom,
    /// A custom item's width, px (what the overflow estimate counts).
    pub width: f32,
    /// What the item is.
    pub kind: ToolbarItemKind,
    /// A toggle is on.
    pub pressed: bool,
    /// Show the label beside the icon.
    pub show_label: bool,
    /// The item stays in the bar when it is narrow (never in the "more"
    /// menu).
    pub never_overflow: bool,
}

impl ToolbarItem {
    /// An item of `kind`, nothing else set.
    #[must_use]
    const fn of_kind(kind: ToolbarItemKind, id: AzString, label: AzString, icon: AzString) -> Self {
        Self {
            id,
            label,
            icon,
            tooltip: AzString::from_const_str(""),
            disabled_reason: AzString::from_const_str(""),
            choices: StringVec::from_const_slice(&[]),
            content: OptionDom::None,
            width: 0.0,
            kind,
            pressed: false,
            show_label: false,
            never_overflow: false,
        }
    }

    /// A command button `id` showing `icon` (named `label`; without an
    /// icon the label shows).
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `icon` - Icon string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `ToolbarItem` instance initialized via `create_button` (for example `ToolbarItem::create_button(...)`).
    #[must_use]
    pub const fn create_button(id: AzString, label: AzString, icon: AzString) -> Self {
        Self::of_kind(ToolbarItemKind::Button, id, label, icon)
    }

    /// A toggle button `id`, on or off.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `icon` - Icon string (for example `"Hello"`).
    /// * `pressed` - Boolean flag controlling `pressed` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// A new `ToolbarItem` instance initialized via `create_toggle` (for example `ToolbarItem::create_toggle(...)`).
    #[must_use]
    pub const fn create_toggle(id: AzString, label: AzString, icon: AzString, pressed: bool) -> Self {
        let mut item = Self::of_kind(ToolbarItemKind::Toggle, id, label, icon);
        item.pressed = pressed;
        item
    }

    /// A drop-down button `id` that offers `choices`.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `icon` - Icon string (for example `"Hello"`).
    /// * `choices` - Choices parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// A new `ToolbarItem` instance initialized via `create_menu_button` (for example `ToolbarItem::create_menu_button(...)`).
    #[must_use]
    pub fn create_menu_button(id: AzString, label: AzString, icon: AzString, choices: StringVec) -> Self {
        let mut item = Self::of_kind(ToolbarItemKind::MenuButton, id, label, icon);
        item.choices = choices;
        item
    }

    /// A separator.
    ///
    /// # Returns
    ///
    /// A new `ToolbarItem` instance initialized via `create_separator` (for example `ToolbarItem::create_separator(...)`).
    #[must_use]
    pub const fn create_separator() -> Self {
        Self::of_kind(
            ToolbarItemKind::Separator,
            AzString::from_const_str(""),
            AzString::from_const_str(""),
            AzString::from_const_str(""),
        )
    }

    /// A spacer: the items after it go to the right end.
    ///
    /// # Returns
    ///
    /// A new `ToolbarItem` instance initialized via `create_spacer` (for example `ToolbarItem::create_spacer(...)`).
    #[must_use]
    pub const fn create_spacer() -> Self {
        Self::of_kind(
            ToolbarItemKind::Spacer,
            AzString::from_const_str(""),
            AzString::from_const_str(""),
            AzString::from_const_str(""),
        )
    }

    /// An app control `id` (`content`, `width` px wide), named `label` in
    /// the "more" menu.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `content` - Content parameter (`Dom`, for example `Dom::create_div()`).
    /// * `width` - Horizontal size in logical pixels (for example `320.0`).
    ///
    /// # Returns
    ///
    /// A new `ToolbarItem` instance initialized via `create_custom` (for example `ToolbarItem::create_custom(...)`).
    #[must_use]
    pub fn create_custom(id: AzString, label: AzString, content: Dom, width: f32) -> Self {
        let mut item = Self::of_kind(ToolbarItemKind::Custom, id, label, AzString::from_const_str(""));
        item.content = OptionDom::Some(content);
        item.width = width.max(0.0);
        item
    }

    /// Show the label beside the icon or not.
    pub const fn set_show_label(&mut self, show_label: bool) {
        self.show_label = show_label;
    }

    /// Builder method for `set_show_label`.
    #[must_use]
    pub const fn with_show_label(mut self, show_label: bool) -> Self {
        self.set_show_label(show_label);
        self
    }

    /// The tooltip's longer description.
    pub fn set_tooltip(&mut self, tooltip: AzString) {
        self.tooltip = tooltip;
    }

    /// Builder method for `set_tooltip`.
    #[must_use]
    pub fn with_tooltip(mut self, tooltip: AzString) -> Self {
        self.set_tooltip(tooltip);
        self
    }

    /// Disables the item: `reason` says why (empty enables it).
    pub fn set_disabled(&mut self, reason: AzString) {
        self.disabled_reason = reason;
    }

    /// Builder method for `set_disabled`.
    #[must_use]
    pub fn with_disabled(mut self, reason: AzString) -> Self {
        self.set_disabled(reason);
        self
    }

    /// A toggle on or off.
    pub const fn set_pressed(&mut self, pressed: bool) {
        self.pressed = pressed;
    }

    /// Builder method for `set_pressed`.
    #[must_use]
    pub const fn with_pressed(mut self, pressed: bool) -> Self {
        self.set_pressed(pressed);
        self
    }

    /// Keep the item in the bar when it is narrow.
    pub const fn set_never_overflow(&mut self, never_overflow: bool) {
        self.never_overflow = never_overflow;
    }

    /// Builder method for `set_never_overflow`.
    #[must_use]
    pub const fn with_never_overflow(mut self, never_overflow: bool) -> Self {
        self.set_never_overflow(never_overflow);
        self
    }

    /// Whether the item is disabled (it has a reason).
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        !self.disabled_reason.as_str().is_empty()
    }

    /// Whether the label shows (asked for, or there is no icon to show).
    #[must_use]
    pub fn shows_label(&self) -> bool {
        self.show_label || self.icon.as_str().is_empty()
    }

    /// Whether the item is a tool the arrow keys walk.
    #[must_use]
    pub const fn is_tool(&self) -> bool {
        matches!(
            self.kind,
            ToolbarItemKind::Button | ToolbarItemKind::Toggle | ToolbarItemKind::MenuButton
        )
    }
}

impl Default for ToolbarItem {
    fn default() -> Self {
        Self::create_separator()
    }
}

impl_option!(
    ToolbarItem,
    OptionToolbarItem,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    ToolbarItem,
    ToolbarItemVec,
    ToolbarItemVecDestructor,
    ToolbarItemVecDestructorType,
    ToolbarItemVecSlice,
    OptionToolbarItem
);
impl_vec_clone!(ToolbarItem, ToolbarItemVec, ToolbarItemVecDestructor);
impl_vec_debug!(ToolbarItem, ToolbarItemVec);
impl_vec_partialeq!(ToolbarItem, ToolbarItemVec);
impl_vec_mut!(ToolbarItem, ToolbarItemVec);

/// What happened in the toolbar.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ToolbarEventKind {
    /// A button (or an embedded control picked from the "more" menu) was
    /// pressed.
    Activate,
    /// A toggle was pressed: `pressed` is its new state.
    Toggle,
    /// A choice of a menu button was picked: `choice` is its index.
    Choose,
    /// The bar was laid out at a new width, or its tools measured other
    /// than the widths it was built with: store `width` and `widths` and
    /// rebuild with them (`with_available_width`, `with_measured_widths`).
    Resize,
}

/// One action in the toolbar.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarEvent {
    /// The item's `id`.
    pub id: AzString,
    /// The item's index in the toolbar's items.
    pub index: usize,
    /// `Choose`: the picked choice.
    pub choice: usize,
    /// What happened.
    pub kind: ToolbarEventKind,
    /// `Toggle`: the toggle's new state.
    pub pressed: bool,
    /// `Resize`: the bar's laid-out width, whole px.
    pub width: u32,
    /// `Resize`: every item's measured width, whole px, by item index (0:
    /// not measured - the item was in the "more" menu; its estimate counts).
    pub widths: U32Vec,
}

impl ToolbarEvent {
    /// A `kind` event on item `index` (named `id`).
    ///
    /// # Arguments
    ///
    /// * `kind` - Kind parameter (`ToolbarEventKind`, passed as `ToolbarEventKind`).
    /// * `index` - Zero-based item index (for example `0` for the first item).
    /// * `id` - Id string (for example `"main-panel"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ToolbarEvent` instance ready for configuration or use.
    #[must_use]
    pub const fn create(kind: ToolbarEventKind, index: usize, id: AzString) -> Self {
        Self {
            id,
            index,
            choice: 0,
            kind,
            pressed: false,
            width: 0,
            widths: U32Vec::from_const_slice(&[]),
        }
    }
}

/// Callback invoked for an action in the toolbar.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Event payload `ToolbarEvent` describing the user action or widget state transition.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ToolbarOnEventCallbackType = extern "C" fn(RefAny, CallbackInfo, ToolbarEvent) -> Update;
impl_widget_callback!(
    ToolbarOnEvent,
    OptionToolbarOnEvent,
    ToolbarOnEventCallback,
    ToolbarOnEventCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ToolbarOnEventCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: TOOLBAR_ON_EVENT_INVOKER,
    invoker_ty:     AzToolbarOnEventCallbackInvoker,
    thunk_fn:       az_toolbar_on_event_callback_thunk,
    setter_fn:      AzApp_setToolbarOnEventCallbackInvoker,
    from_handle_fn: AzToolbarOnEventCallback_createFromHostHandle,
    from_handle_byref_fn: AzToolbarOnEventCallback_createFromHostHandleByref,
    extra_args:     [ event: ToolbarEvent ],
}

/// The toolbar (module docs).
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct Toolbar {
    /// The items, left to right.
    pub items: ToolbarItemVec,
    /// What a screen reader calls the bar ("Formatting").
    pub accessibility_name: AzString,
    /// Every action in the bar.
    pub on_event: OptionToolbarOnEvent,
    /// The width the bar may take, px: the items that do not fit go into
    /// the "more" menu. 0 = no limit.
    pub available_width: f32,
    /// Widget theme pinned via `with_theme`, or `None` to follow the application theme.
    pub theme: OptionUiTheme,
    /// The items' widths as the bar last measured them (a `Resize` event's
    /// `widths`), whole px by item index; 0 or missing: the estimate.
    pub measured_widths: U32Vec,
}

impl Toolbar {
    /// An empty toolbar a screen reader calls `accessibility_name`.
    ///
    /// # Arguments
    ///
    /// * `accessibility_name` - Accessibility name string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Toolbar` instance ready for configuration or use.
    #[must_use]
    pub const fn create(accessibility_name: AzString) -> Self {
        Self {
            items: ToolbarItemVec::from_const_slice(&[]),
            accessibility_name,
            on_event: OptionToolbarOnEvent::None,
            available_width: 0.0,
            theme: OptionUiTheme::None,
            measured_widths: U32Vec::from_const_slice(&[]),
        }
    }

    /// The items' measured widths (a `Resize` event's `widths`).
    pub fn set_measured_widths(&mut self, widths: U32Vec) {
        self.measured_widths = widths;
    }

    /// Builder method for `set_measured_widths`.
    #[must_use]
    pub fn with_measured_widths(mut self, widths: U32Vec) -> Self {
        self.set_measured_widths(widths);
        self
    }

    /// Adds an item at the end.
    pub fn add_item(&mut self, item: ToolbarItem) {
        let mut items =
            core::mem::replace(&mut self.items, ToolbarItemVec::from_const_slice(&[])).into_library_owned_vec();
        items.push(item);
        self.items = ToolbarItemVec::from_vec(items);
    }

    /// Builder method for `add_item`.
    #[must_use]
    pub fn with_item(mut self, item: ToolbarItem) -> Self {
        self.add_item(item);
        self
    }

    /// Replaces the items.
    pub fn set_items(&mut self, items: ToolbarItemVec) {
        self.items = items;
    }

    /// Builder method for `set_items`.
    #[must_use]
    pub fn with_items(mut self, items: ToolbarItemVec) -> Self {
        self.set_items(items);
        self
    }

    /// The width the bar may take, px (0 = no limit).
    pub const fn set_available_width(&mut self, width: f32) {
        self.available_width = if width.is_finite() { width.max(0.0) } else { 0.0 };
    }

    /// Builder method for `set_available_width`.
    #[must_use]
    pub const fn with_available_width(mut self, width: f32) -> Self {
        self.set_available_width(width);
        self
    }

    /// Every action in the bar.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ToolbarOnEventCallback` invoked by `Toolbar::set_on_event` (`ToolbarOnEventCallback` callback wrapper).
    pub fn set_on_event<C: Into<ToolbarOnEventCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_event = OptionToolbarOnEvent::Some(ToolbarOnEvent {
            refany: data,
            callback: callback.into(),
        });
    }

    /// Builder method for `set_on_event`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ToolbarOnEventCallback` invoked by `Toolbar::with_on_event` (`ToolbarOnEventCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Toolbar` with `on event` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_event<C: Into<ToolbarOnEventCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_event(data, callback);
        self
    }

    /// Pin the widget theme; unset, the bar follows the app theme.
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Replaces `self` with an empty toolbar and returns the original.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::default();
        core::mem::swap(&mut s, self);
        s
    }

    /// The toolbar's DOM, in the pinned theme's look or both looks merged
    /// (built once).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Toolbar::dom`.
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

impl Default for Toolbar {
    fn default() -> Self {
        Self::create(AzString::tr("azul-toolbar-label"))
    }
}

impl From<Toolbar> for Dom {
    fn from(t: Toolbar) -> Self {
        t.dom()
    }
}

// ==== The overflow estimate ====

/// Which items a toolbar shows and which go into its "more" menu (indices
/// into the items, in order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolbarFit {
    /// The items in the bar.
    pub shown: Vec<usize>,
    /// The items in the "more" menu.
    pub overflow: Vec<usize>,
}

/// How wide `item` is in the bar, px (an estimate: the label at
/// [`TOOLBAR_CHAR_EM`] a character).
#[must_use]
pub(crate) fn item_width(item: &ToolbarItem) -> f32 {
    match item.kind {
        ToolbarItemKind::Separator => TOOLBAR_SEPARATOR_PX,
        ToolbarItemKind::Spacer => 0.0,
        ToolbarItemKind::Custom => item.width.max(0.0) + TOOLBAR_ITEM_GAP_PX,
        ToolbarItemKind::Button | ToolbarItemKind::Toggle | ToolbarItemKind::MenuButton => {
            // The tool's parts (icon, label, arrow) sit a gap apart.
            let mut content = 0.0_f32;
            let mut parts = 0_u8;
            if !item.icon.as_str().is_empty() {
                content += TOOLBAR_ICON_PX;
                parts += 1;
            }
            if item.shows_label() {
                content += label_px(item.label.as_str());
                parts += 1;
            }
            if item.kind == ToolbarItemKind::MenuButton {
                content += TOOLBAR_ARROW_PX;
                parts += 1;
            }
            let gaps = f32::from(parts.saturating_sub(1)) * TOOLBAR_GAP_PX;
            TOOLBAR_ITEM_PAD_PX + content + gaps + TOOLBAR_ITEM_GAP_PX
        }
    }
}

/// A label's estimated width, px.
#[allow(clippy::cast_precision_loss)] // a label is far shorter than 2^24 characters
fn label_px(label: &str) -> f32 {
    label.chars().count() as f32 * TOOLBAR_FONT_PX * TOOLBAR_CHAR_EM
}

/// [`fit`] with the widths the bar measured (`measured`, whole px by item
/// index) in place of the estimates.
#[must_use]
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn fit_measured(items: &[ToolbarItem], measured: &[u32], available: f32) -> ToolbarFit {
    let widths: Vec<f32> = items
        .iter()
        .enumerate()
        .map(|(index, item)| match measured.get(index).copied().filter(|w| *w > 0) {
            Some(w) => w as f32,
            None => item_width(item),
        })
        .collect();
    fit_widths(items, &widths, available)
}

/// What the bar reports after a layout at `bar_width` px, its shown items
/// (`shown`, item indices in order) measured `node_widths` px wide: a
/// `Resize` event when the width or a measured width differs from what the
/// bar was built with (`available`, `measured`), else nothing.
#[must_use]
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn resize_report(
    items: &[ToolbarItem],
    shown: &[usize],
    available: f32,
    measured: &[u32],
    bar_width: f32,
    node_widths: &[f32],
) -> Option<ToolbarEvent> {
    let before: Vec<u32> = (0..items.len()).map(|i| measured.get(i).copied().unwrap_or(0)).collect();
    let mut widths = before.clone();
    for (position, &index) in shown.iter().enumerate() {
        let Some(item) = items.get(index) else {
            continue;
        };
        // The tools and the embedded controls; a separator and a spacer
        // keep their fixed widths.
        let measurable = matches!(
            item.kind,
            ToolbarItemKind::Button
                | ToolbarItemKind::Toggle
                | ToolbarItemKind::MenuButton
                | ToolbarItemKind::Custom
        );
        let Some(&node) = node_widths.get(position) else {
            continue;
        };
        if measurable && node.is_finite() && node > 0.0 {
            // The tool and the gap after it, whole px rounded up.
            widths[index] = (node + TOOLBAR_ITEM_GAP_PX).ceil() as u32;
        }
    }
    let whole = |px: f32| if px.is_finite() && px > 0.0 { px.round() as u32 } else { 0 };
    let width = whole(bar_width);
    if width == whole(available) && widths == before {
        return None;
    }
    let mut event = ToolbarEvent::create(ToolbarEventKind::Resize, 0, AzString::from_const_str(""));
    event.width = width;
    event.widths = U32Vec::from_vec(widths);
    Some(event)
}

/// Which of `items` fit into `available` px (0 = everything): from the
/// end, the items that do not fit move into the "more" menu (whose button
/// then takes [`TOOLBAR_MORE_PX`]), except `never_overflow` ones and the
/// spacers; a separator left at an end of either list, or doubled, goes.
#[must_use]
pub(crate) fn fit(items: &[ToolbarItem], available: f32) -> ToolbarFit {
    let widths: Vec<f32> = items.iter().map(item_width).collect();
    fit_widths(items, &widths, available)
}

/// [`fit`] with each item `widths[index]` px wide.
fn fit_widths(items: &[ToolbarItem], widths: &[f32], available: f32) -> ToolbarFit {
    let total: f32 = widths.iter().sum();
    let mut shown = alloc::vec![true; items.len()];
    if available.is_finite() && available > 0.0 && total > available {
        let budget = (available - TOOLBAR_MORE_PX).max(0.0);
        let mut used = total;
        for index in (0..items.len()).rev() {
            if used <= budget {
                break;
            }
            let item = &items[index];
            if item.never_overflow || item.kind == ToolbarItemKind::Spacer {
                continue;
            }
            shown[index] = false;
            used -= widths[index];
        }
    }
    let on: Vec<usize> = (0..items.len()).filter(|i| shown[*i]).collect();
    let off: Vec<usize> = (0..items.len()).filter(|i| !shown[*i]).collect();
    ToolbarFit {
        shown: without_stray_separators(items, &on),
        overflow: without_stray_separators(items, &off),
    }
}

/// `list` (indices into `items`) without the separators that separate
/// nothing: one before the first item, one after the last, the second of
/// two in a row. Spacers are not items here (a separator before a spacer
/// still separates the groups either side of it).
fn without_stray_separators(items: &[ToolbarItem], list: &[usize]) -> Vec<usize> {
    let is_content = |i: usize| {
        !matches!(
            items[i].kind,
            ToolbarItemKind::Separator | ToolbarItemKind::Spacer
        )
    };
    let mut out = Vec::with_capacity(list.len());
    // Whether the last item kept (spacers aside) is content, not a separator.
    let mut after_content = false;
    for (position, &index) in list.iter().enumerate() {
        if items[index].kind == ToolbarItemKind::Separator {
            let content_follows = list[position + 1..].iter().any(|&j| is_content(j));
            if after_content && content_follows {
                out.push(index);
                after_content = false;
            }
        } else {
            out.push(index);
            if is_content(index) {
                after_content = true;
            }
        }
    }
    out
}

// ==== The look and the DOM ====

/// What a theme decides about a toolbar: the SKIN of each part, laid over
/// the part's base (`TOOLBAR_*_BASE`) by [`build`].
#[derive(Debug, Clone, Default)]
pub(crate) struct ToolbarLook {
    /// The bar (its ground, its rule).
    pub bar: Vec<CssPropertyWithConditions>,
    /// A tool: a quiet key (its ink, its hover / pressed / focus states).
    pub item: Vec<CssPropertyWithConditions>,
    /// Stacked on a toggle that is on: the pushed-in face (and the states
    /// again after it).
    pub item_pressed: Vec<CssPropertyWithConditions>,
    /// A tool's label.
    pub label: Vec<CssPropertyWithConditions>,
    /// A tool's icon.
    pub icon: Vec<CssPropertyWithConditions>,
    /// A menu button's arrow.
    pub arrow: Vec<CssPropertyWithConditions>,
    /// A separator's rule.
    pub separator: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the bar, if it has one.
    pub marker: Option<&'static str>,
}

/// The look a toolbar with the theme option `theme` is built with: the
/// pinned theme's own look, or the one of the theme the DOM is built for.
pub(crate) fn look_for(theme: OptionUiTheme) -> ToolbarLook {
    use crate::widgets::themes::{flat, flora};
    match crate::widgets::themes::theme_blocks::live_theme(theme) {
        UiTheme::Flat => flat::toolbar_look(),
        UiTheme::Flora => flora::toolbar_look(),
    }
}

// ---- the base: the bar's structure, in every theme ----
//
// The metrics the overflow estimate counts (the item's border, padding,
// gap, height and font size, the separator's width) are structure: they
// live here, so a skin cannot make an item wider than [`item_width`] says.

/// The gap between a tool's parts.
const fn column_gap(px: isize) -> CssPropertyWithConditions {
    use azul_css::props::{basic::pixel::PixelValue, layout::LayoutColumnGap, property::LayoutColumnGapValue};
    CssPropertyWithConditions::simple(CssProperty::ColumnGap(LayoutColumnGapValue::Exact(LayoutColumnGap {
        inner: PixelValue::const_px(px),
    })))
}

/// The bar: one row of items, centred on it, never wrapping - what an
/// estimate got wrong is clipped, not wrapped onto a second row.
pub(crate) static TOOLBAR_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_wrap(LayoutFlexWrap::NoWrap)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
];

/// A tool: its parts in a row a gap apart, centred, a 1 px border (the
/// skin colours it: transparent at rest), 3 x 5 px of padding, a least
/// height (the label grows with the system's text size, and the tool with
/// it), never shrinking, the space after it.
pub(crate) fn toolbar_item_base() -> Vec<CssPropertyWithConditions> {
    let mut v = alloc::vec![
        CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
        CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
        CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_justify_content(LayoutJustifyContent::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
        CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
            inner: FloatValue::const_new(0),
        })),
        CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
        CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(
            TOOLBAR_ITEM_HEIGHT_PX,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Default)),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_width(LayoutBorderTopWidth::const_px(1))),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_width(LayoutBorderRightWidth::const_px(
            1,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
            LayoutBorderBottomWidth::const_px(1),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_width(LayoutBorderLeftWidth::const_px(1))),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_style(StyleBorderTopStyle {
            inner: BorderStyle::Solid,
        })),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_style(StyleBorderRightStyle {
            inner: BorderStyle::Solid,
        })),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(StyleBorderBottomStyle {
            inner: BorderStyle::Solid,
        })),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_style(StyleBorderLeftStyle {
            inner: BorderStyle::Solid,
        })),
        CssPropertyWithConditions::simple(CssProperty::const_padding_top(LayoutPaddingTop::const_px(3))),
        CssPropertyWithConditions::simple(CssProperty::const_padding_right(LayoutPaddingRight::const_px(5))),
        CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(LayoutPaddingBottom::const_px(3))),
        CssPropertyWithConditions::simple(CssProperty::const_padding_left(LayoutPaddingLeft::const_px(5))),
        CssPropertyWithConditions::simple(CssProperty::const_margin_right(LayoutMarginRight::const_px(2))),
    ];
    v.push(column_gap(4));
    v
}

/// A tool's label: the estimate's font size, on one line.
pub(crate) fn toolbar_label_base() -> Vec<CssPropertyWithConditions> {
    alloc::vec![
        CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(13))),
        crate::widgets::themes::decl::nowrap(),
    ]
}

/// A tool's icon: an 18 px glyph that keeps its width.
pub(crate) static TOOLBAR_ICON_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(18))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// A menu button's arrow: a 16 px glyph that keeps its width.
pub(crate) static TOOLBAR_ARROW_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(16))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// A separator: a 1 x 20 px rule, 4 px either side.
pub(crate) static TOOLBAR_SEPARATOR_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(1))),
    CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(20))),
    CssPropertyWithConditions::simple(CssProperty::const_margin_left(LayoutMarginLeft::const_px(4))),
    CssPropertyWithConditions::simple(CssProperty::const_margin_right(LayoutMarginRight::const_px(4))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
];

/// A spacer: the free width.
pub(crate) static TOOLBAR_SPACER_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
];

/// The box around an app control: centred on the bar, keeping its width,
/// the space after it.
pub(crate) static TOOLBAR_CUSTOM_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })),
    CssPropertyWithConditions::simple(CssProperty::const_margin_right(LayoutMarginRight::const_px(2))),
];

/// A part's declarations: its base (the structure), then the look's skin.
fn part(base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(crate::widgets::themes::decl::on_base(base, skin))
}

/// What every tool of one toolbar shares: the app's hook, the items (their
/// embedded controls taken out) and the ones in the "more" menu.
struct ToolbarShared {
    on_event: OptionToolbarOnEvent,
    items: Vec<ToolbarItem>,
    overflow: Vec<usize>,
    /// The items in the bar, in order: the root's children, the "more"
    /// button after them (the resize handler measures them).
    shown: Vec<usize>,
    /// The width the bar was built for (0: no limit).
    available: f32,
    /// The measured widths it was built with, by item index.
    measured: Vec<u32>,
}

/// A tool's payload: its index (or [`MORE_INDEX`]) and the shared part.
struct ItemData {
    index: usize,
    shared: RefAny,
}

/// The index the "more" button's payload carries.
const MORE_INDEX: usize = usize::MAX;

/// The toolbar's DOM in `look`: [tool | separator | spacer | control].. and
/// the "more" button when items overflow.
pub(crate) fn build(toolbar: Toolbar, look: &ToolbarLook) -> Dom {
    let Toolbar {
        items,
        accessibility_name,
        on_event,
        available_width,
        theme,
        measured_widths,
    } = toolbar;
    let mut items = items.into_library_owned_vec();
    let measured = measured_widths.into_library_owned_vec();
    let fitted = fit_measured(&items, &measured, available_width);
    // The embedded controls go into the DOM; the shared items keep the rest.
    let mut contents: Vec<Option<Dom>> = items
        .iter_mut()
        .map(|item| core::mem::replace(&mut item.content, OptionDom::None).into_option())
        .collect();
    let shared = RefAny::new(ToolbarShared {
        on_event,
        items: items.clone(),
        overflow: fitted.overflow.clone(),
        shown: fitted.shown.clone(),
        available: available_width,
        measured,
    });

    let mut children: Vec<Dom> = Vec::with_capacity(fitted.shown.len() + 1);
    let mut position = 0usize;
    for &index in &fitted.shown {
        let item = &items[index];
        match item.kind {
            ToolbarItemKind::Separator => children.push(
                Dom::create_div()
                    .with_class(AzString::from_const_str(SEPARATOR_CLASS))
                    .with_css_props(part(TOOLBAR_SEPARATOR_BASE, &look.separator))
                    .with_accessibility_info(AccessibilityInfo {
                        role: AccessibilityRole::Separator,
                        ..Default::default()
                    }),
            ),
            ToolbarItemKind::Spacer => children.push(
                Dom::create_div()
                    .with_class(AzString::from_const_str(SPACER_CLASS))
                    .with_css_props(part(TOOLBAR_SPACER_BASE, &[])),
            ),
            ToolbarItemKind::Custom => {
                let mut style = TOOLBAR_CUSTOM_BASE.to_vec();
                if item.width > 0.0 {
                    style.push(crate::widgets::themes::decl::px_width(item.width));
                }
                let content = contents[index].take().unwrap_or_else(Dom::create_div);
                children.push(
                    Dom::create_div()
                        .with_class(AzString::from_const_str(CUSTOM_CLASS))
                        .with_css_props(CssPropertyWithConditionsVec::from_vec(style))
                        .with_child(content),
                );
            }
            ToolbarItemKind::Button | ToolbarItemKind::Toggle | ToolbarItemKind::MenuButton => {
                children.push(tool(item, index, position, &shared, look, theme));
                position += 1;
            }
        }
    }
    if !fitted.overflow.is_empty() {
        let more = ToolbarItem::create_button(
            AzString::from_const_str("more"),
            AzString::from_const_str(TOOLBAR_MORE_LABEL),
            AzString::from_const_str("more_horiz"),
        );
        let mut dom = tool(&more, MORE_INDEX, position, &shared, look, theme);
        dom.add_class(AzString::from_const_str(MORE_CLASS));
        children.push(dom);
    }

    let mut classes = alloc::vec![Class(AzString::from_const_str(TOOLBAR_CLASS))];
    if let Some(marker) = look.marker {
        classes.push(Class(AzString::from_const_str(marker)));
    }
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(classes))
        .with_css_props(part(TOOLBAR_BASE, &look.bar))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Toolbar,
            accessibility_name: Some(accessibility_name).into(),
            ..Default::default()
        })
        // The bar hears its own size: it measures itself after a layout.
        .with_callback(
            EventFilter::Component(azul_core::dom::ComponentEventFilter::NodeResized),
            shared,
            on_toolbar_resized as usize,
        )
        .with_children(DomVec::from_vec(children))
}

/// The bar was laid out at a new size: it measures itself and its items
/// and reports them when they differ from what it was built with.
extern "C" fn on_toolbar_resized(mut data: RefAny, info: CallbackInfo) -> Update {
    let bar = info.get_hit_node();
    let Some(size) = info.get_node_size(bar) else {
        return Update::DoNothing;
    };
    let node_widths: Vec<f32> = roving::children_of(&info, bar)
        .into_iter()
        .map(|node| info.get_node_size(node).map_or(0.0, |s| s.width))
        .collect();
    let event = data.downcast_ref::<ToolbarShared>().and_then(|s| {
        resize_report(&s.items, &s.shown, s.available, &s.measured, size.width, &node_widths)
    });
    match event {
        Some(event) => emit(&mut data, info, event),
        None => Update::DoNothing,
    }
}

/// One tool: the `Button` widget in the toolbar's look (a quiet key; a
/// toggle that is on pushed in), the item's index as its payload, its
/// place in the roving Tab order (`position` among the tools), the arrow
/// keys, a menu role for a menu button and the "more" button, the name as a
/// tooltip for an icon-only tool.
fn tool(
    item: &ToolbarItem,
    index: usize,
    position: usize,
    shared: &RefAny,
    look: &ToolbarLook,
    theme: OptionUiTheme,
) -> Dom {
    use crate::widgets::button::{DisabledReason, OptionButtonOnClick};

    let shows_label = item.shows_label();
    let disabled = item.is_disabled();
    let pressed = item.kind == ToolbarItemKind::Toggle && item.pressed;
    let opens_menu = item.kind == ToolbarItemKind::MenuButton || index == MORE_INDEX;

    // A finger's size on a phone (48 dp on Android, 44 pt on iOS; nothing on a desktop): a tool
    // is a button, and a button is a touch target.
    let mut container = part(&toolbar_item_base(), &look.item).into_library_owned_vec();
    container.extend(crate::widgets::themes::decl::touch_target_floor());
    let mut container = CssPropertyWithConditionsVec::from_vec(container);
    if pressed {
        container = crate::widgets::themes::theme_blocks::stack_parts(
            &container,
            &CssPropertyWithConditionsVec::from_vec(look.item_pressed.clone()),
        );
    }
    let none = || AzString::from_const_str("");
    let data = RefAny::new(ItemData {
        index,
        shared: shared.clone(),
    });
    let on_click: ButtonOnClickCallbackType = on_item_click;
    let mut b = crate::widgets::button::styled_button(
        item.icon.clone(),
        if shows_label { item.label.clone() } else { none() },
        if item.kind == ToolbarItemKind::MenuButton {
            AzString::from_const_str("arrow_drop_down")
        } else {
            none()
        },
        container,
        part(TOOLBAR_ICON_BASE, &look.icon),
        part(&toolbar_label_base(), &look.label),
        part(TOOLBAR_ARROW_BASE, &look.arrow),
        OptionButtonOnClick::Some(ButtonOnClick::create(data.clone(), on_click)),
        item.disabled_reason.clone(),
        // An icon-only tool is named by its label.
        if shows_label { none() } else { item.label.clone() },
        theme,
    );
    if item.kind == ToolbarItemKind::Toggle {
        b.set_toggled(item.pressed);
    }

    let mut dom = b.dom();
    if !item.id.as_str().is_empty() {
        dom.root.add_id(item.id.clone());
    }
    dom.add_class(AzString::from_const_str(ITEM_CLASS));
    if pressed {
        dom.add_class(AzString::from_const_str(ITEM_PRESSED_CLASS));
    }
    dom.set_tab_index(roving::item_tab_index(position, 0));
    dom.add_callback(
        EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
        data,
        on_item_key as usize,
    );

    let mut info = dom.root.get_accessibility_info().cloned().unwrap_or_default();
    if opens_menu {
        info.role = AccessibilityRole::ButtonMenu;
        let mut states = info.states.clone().into_library_owned_vec();
        states.push(AccessibilityState::Collapsed);
        info.states = AccessibilityStateVec::from_vec(states);
    }
    if !disabled && !item.tooltip.as_str().is_empty() {
        info.description = Some(item.tooltip.clone()).into();
    }
    dom.root.set_accessibility_info(info);

    // The pointer over an icon-only tool (or one with a description) shows
    // it, and so does the keyboard on it; a disabled tool shows its reason
    // (the Button's own tooltip).
    if !disabled && (!shows_label || !item.tooltip.as_str().is_empty()) {
        let tip = if item.tooltip.as_str().is_empty() {
            item.label.clone()
        } else {
            item.tooltip.clone()
        };
        use crate::widgets::button::{hide_disabled_reason, show_disabled_reason};
        for (event, cb) in [
            (EventFilter::Hover(HoverEventFilter::MouseEnter), show_disabled_reason as usize),
            (EventFilter::Hover(HoverEventFilter::MouseLeave), hide_disabled_reason as usize),
            (EventFilter::Focus(FocusEventFilter::FocusReceived), show_disabled_reason as usize),
            (EventFilter::Focus(FocusEventFilter::FocusLost), hide_disabled_reason as usize),
        ] {
            dom.add_callback(event, RefAny::new(DisabledReason(tip.clone())), cb);
        }
    }
    dom
}

/// The menu of a menu button's choices (item `index`): one entry per choice,
/// reporting `Choose`.
pub(crate) fn choice_menu_items(item: &ToolbarItem, index: usize, shared: &RefAny) -> Vec<MenuItem> {
    item.choices
        .as_ref()
        .iter()
        .enumerate()
        .map(|(choice, label)| {
            MenuItem::String(StringMenuItem::create(label.clone()).with_callback(
                RefAny::new(MenuPick {
                    index,
                    choice,
                    kind: ToolbarEventKind::Choose,
                    shared: shared.clone(),
                }),
                on_menu_pick as usize,
            ))
        })
        .collect()
}

/// The "more" menu: the `overflow` items of `items` as entries (a button an
/// entry, a toggle a check entry, a menu button a submenu of its choices, a
/// separator a separator, a disabled item a disabled entry).
pub(crate) fn overflow_menu_items(items: &[ToolbarItem], overflow: &[usize], shared: &RefAny) -> Vec<MenuItem> {
    let pick = |index: usize, kind: ToolbarEventKind| {
        RefAny::new(MenuPick {
            index,
            choice: 0,
            kind,
            shared: shared.clone(),
        })
    };
    let mut out = Vec::with_capacity(overflow.len());
    for &index in overflow {
        let Some(item) = items.get(index) else {
            continue;
        };
        match item.kind {
            ToolbarItemKind::Separator => {
                out.push(MenuItem::Separator);
                continue;
            }
            ToolbarItemKind::Spacer => continue,
            ToolbarItemKind::Button | ToolbarItemKind::Toggle | ToolbarItemKind::MenuButton | ToolbarItemKind::Custom => {}
        }
        let mut entry = StringMenuItem::create(item.label.clone());
        if item.kind == ToolbarItemKind::Toggle {
            entry.icon = OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(item.pressed));
        }
        if item.is_disabled() {
            entry.menu_item_state = MenuItemState::Disabled;
        } else {
            entry = match item.kind {
                ToolbarItemKind::MenuButton => {
                    entry.with_children(MenuItemVec::from_vec(choice_menu_items(item, index, shared)))
                }
                ToolbarItemKind::Toggle => entry.with_callback(pick(index, ToolbarEventKind::Toggle), on_menu_pick as usize),
                _ => entry.with_callback(pick(index, ToolbarEventKind::Activate), on_menu_pick as usize),
            };
        }
        out.push(MenuItem::String(entry));
    }
    out
}

// ==== The callbacks ====

/// The tool's index and the toolbar's shared part.
fn item_of(data: &mut RefAny) -> Option<(usize, RefAny)> {
    let d = data.downcast_ref::<ItemData>()?;
    Some((d.index, d.shared.clone()))
}

/// Hands `event` to the app.
fn emit(shared: &mut RefAny, info: CallbackInfo, event: ToolbarEvent) -> Update {
    let hook = match shared.downcast_ref::<ToolbarShared>() {
        Some(s) => s.on_event.clone(),
        None => return Update::DoNothing,
    };
    match hook.as_ref() {
        Some(ToolbarOnEvent { refany, callback }) => callback.invoke(refany.clone(), info, event),
        None => Update::DoNothing,
    }
}

/// What pressing `item` (at `index`) reports: a button activates, a toggle
/// flips; a menu button opens its menu instead (no event).
fn press_event(item: &ToolbarItem, index: usize) -> Option<ToolbarEvent> {
    match item.kind {
        ToolbarItemKind::Button | ToolbarItemKind::Custom => {
            Some(ToolbarEvent::create(ToolbarEventKind::Activate, index, item.id.clone()))
        }
        ToolbarItemKind::Toggle => {
            let mut event = ToolbarEvent::create(ToolbarEventKind::Toggle, index, item.id.clone());
            event.pressed = !item.pressed;
            Some(event)
        }
        ToolbarItemKind::MenuButton | ToolbarItemKind::Separator | ToolbarItemKind::Spacer => None,
    }
}

/// Opens the menu of the tool at `index` under it - a menu button's
/// choices, or the "more" menu ([`MORE_INDEX`]). `false` when the tool has
/// no menu (or an empty one).
fn open_menu(info: &mut CallbackInfo, index: usize, shared: &RefAny) -> bool {
    let mut handle = shared.clone();
    let entries = {
        let Some(s) = handle.downcast_ref::<ToolbarShared>() else {
            return false;
        };
        if index == MORE_INDEX {
            overflow_menu_items(&s.items, &s.overflow, shared)
        } else {
            match s.items.get(index) {
                Some(item) if item.kind == ToolbarItemKind::MenuButton => choice_menu_items(item, index, shared),
                _ => return false,
            }
        }
    };
    if entries.is_empty() {
        return false;
    }
    let menu = Menu::create(MenuItemVec::from_vec(entries)).with_position(MenuPopupPosition::BottomOfHitRect);
    // Under the tool; without its rect (a headless test, a tool not laid
    // out yet) the menu places itself by its own position.
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
    true
}

/// A click (or Enter / Space) on a tool.
extern "C" fn on_item_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((index, mut shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    if open_menu(&mut info, index, &shared) {
        return Update::DoNothing;
    }
    let event = shared
        .downcast_ref::<ToolbarShared>()
        .and_then(|s| s.items.get(index).and_then(|item| press_event(item, index)));
    match event {
        Some(event) => emit(&mut shared, info, event),
        None => Update::DoNothing,
    }
}

/// A key on the focused tool (module docs, KEYBOARD).
extern "C" fn on_item_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let ks = info.get_current_keyboard_state();
    let Some(key) = roving::plain_key(&ks) else {
        return Update::DoNothing;
    };
    let Some((index, shared)) = item_of(&mut data) else {
        return Update::DoNothing;
    };
    let step = match key {
        VirtualKeyCode::Left => Step::Previous,
        VirtualKeyCode::Right => Step::Next,
        VirtualKeyCode::Home => Step::First,
        VirtualKeyCode::End => Step::Last,
        VirtualKeyCode::Down => {
            if open_menu(&mut info, index, &shared) {
                info.prevent_default();
            }
            return Update::DoNothing;
        }
        _ => return Update::DoNothing,
    };
    info.prevent_default();
    let focused = info.get_hit_node();
    let Some(bar) = info.get_parent(focused) else {
        return Update::DoNothing;
    };
    let tools = roving::items_of(&info, bar, ITEM_CLASS);
    let Some(current) = tools.iter().position(|n| *n == focused) else {
        return Update::DoNothing;
    };
    if let Some(next) = roving::step_target(current, tools.len(), step, true) {
        if next != current {
            roving::move_stop(&mut info, &tools, next);
        }
    }
    Update::DoNothing
}

/// A pick in a menu: a choice, or an item of the "more" menu.
extern "C" fn on_menu_pick(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((index, choice, kind, mut shared)) = data
        .downcast_ref::<MenuPick>()
        .map(|p| (p.index, p.choice, p.kind, p.shared.clone()))
    else {
        return Update::DoNothing;
    };
    let item = shared
        .downcast_ref::<ToolbarShared>()
        .and_then(|s| s.items.get(index).cloned());
    let Some(item) = item else {
        return Update::DoNothing;
    };
    let mut event = ToolbarEvent::create(kind, index, item.id.clone());
    event.choice = choice;
    if kind == ToolbarEventKind::Toggle {
        event.pressed = !item.pressed;
    }
    emit(&mut shared, info, event)
}

/// What a menu entry carries: the item, the choice and what picking it
/// reports.
struct MenuPick {
    index: usize,
    choice: usize,
    kind: ToolbarEventKind,
    shared: RefAny,
}

// ==== fixtures (the widget manifest's sample) ====

/// The toolbar the widget manifest builds (`widgets::label_convention`):
/// a labelled button, two toggles (one on), a separator, a menu button with
/// its label, a disabled tool, a spacer and an embedded control.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    /// The sample bar (no width limit; `with_available_width(240.0)` makes it
    /// overflow into the more menu).
    fn s(text: &str) -> AzString {
        AzString::from(text)
    }

    pub(crate) fn sample() -> Toolbar {
        Toolbar::create(s("Formatting"))
            .with_item(ToolbarItem::create_button(s("share"), s("Share"), s("share")).with_show_label(true))
            .with_item(ToolbarItem::create_toggle(s("bold"), s("Bold"), s("format_bold"), true))
            .with_item(ToolbarItem::create_toggle(s("italic"), s("Italic"), s("format_italic"), false))
            .with_item(ToolbarItem::create_separator())
            .with_item(
                ToolbarItem::create_menu_button(
                    s("align"),
                    s("Align"),
                    s("format_align_left"),
                    StringVec::from_vec(alloc::vec![s("Left"), s("Center"), s("Right")]),
                )
                .with_show_label(true),
            )
            .with_item(ToolbarItem::create_button(s("delete"), s("Delete"), s("delete")).with_disabled(s("Nothing selected")))
            .with_item(ToolbarItem::create_spacer())
            .with_item(
                ToolbarItem::create_custom(s("search"), s("Search"), Dom::create_div(), 120.0).with_never_overflow(true),
            )
    }
}

#[cfg(test)]
mod toolbar_tests {
    use std::sync::{Arc, Mutex};

    use azul_core::{
        dom::{DomId, DomNodeId, NodeId, TabIndex},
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

    /// An app's E2E clicks a tool by its item's id (`#__azpdf_next`), and so
    /// does the app's own code that looks a tool up: the tool node carries
    /// the item's id as its DOM id (FIX9 APPSB R-1, 2026-10-05).
    #[test]
    fn a_tool_carries_its_items_id_as_its_dom_id() {
        let dom = fixtures::sample().dom();
        let nodes = theme_checks::nodes(&dom);
        let found: Vec<&str> = ["share", "bold", "italic", "align"]
            .into_iter()
            .filter(|id| nodes.iter().any(|(_, n)| n.root.has_id(id)))
            .collect();
        assert_eq!(found, ["share", "bold", "italic", "align"]);
    }

    extern "C" fn record(mut data: RefAny, _: CallbackInfo, e: ToolbarEvent) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push(format!(
                "{:?} {} {}{}{}",
                e.kind,
                e.id.as_str(),
                e.index,
                if e.kind == ToolbarEventKind::Choose {
                    format!(" choice {}", e.choice)
                } else {
                    String::new()
                },
                if e.pressed { " pressed" } else { "" },
            ));
        }
        Update::RefreshDom
    }

    fn log() -> Log {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn logged(log: &Log) -> Vec<String> {
        log.lock().expect("log").clone()
    }

    fn s(text: &str) -> AzString {
        AzString::from(text)
    }

    fn choices(items: &[&str]) -> StringVec {
        StringVec::from_vec(items.iter().map(|c| AzString::from(*c)).collect())
    }

    fn icon_button(id: &str) -> ToolbarItem {
        ToolbarItem::create_button(s(id), s(id), s("star"))
    }

    /// Save, Bold (off), Italic (on), a separator, Align (a menu button with
    /// its label), Delete (disabled), a spacer and a search field that never
    /// overflows.
    fn bar(log: &Log) -> Toolbar {
        Toolbar::create(s("Formatting"))
            .with_item(ToolbarItem::create_button(s("save"), s("Save"), s("save")))
            .with_item(ToolbarItem::create_toggle(s("bold"), s("Bold"), s("format_bold"), false))
            .with_item(ToolbarItem::create_toggle(s("italic"), s("Italic"), s("format_italic"), true))
            .with_item(ToolbarItem::create_separator())
            .with_item(
                ToolbarItem::create_menu_button(
                    s("align"),
                    s("Align"),
                    s("format_align_left"),
                    choices(&["Left", "Center", "Right"]),
                )
                .with_show_label(true),
            )
            .with_item(
                ToolbarItem::create_button(s("delete"), s("Delete"), s("delete"))
                    .with_disabled(s("Select a file first")),
            )
            .with_item(ToolbarItem::create_spacer())
            .with_item(
                ToolbarItem::create_custom(
                    s("search"),
                    s("Search"),
                    Dom::create_div().with_class(s("search-box")),
                    160.0,
                )
                .with_never_overflow(true),
            )
            .with_on_event(RefAny::new(log.clone()), record as ToolbarOnEventCallbackType)
    }

    fn id(n: NodeId) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(n)),
        }
    }

    /// The bar's direct children's node ids, in order.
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

    fn a11y(node: &Dom) -> AccessibilityInfo {
        node.root.get_accessibility_info().cloned().unwrap_or_default()
    }

    fn name_of(node: &Dom) -> Option<String> {
        a11y(node).accessibility_name.as_ref().map(crate::engine_words::in_english)
    }

    // ---- the overflow estimate ----

    #[test]
    fn an_items_width_counts_its_padding_icon_label_and_arrow() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(close(item_width(&icon_button("a")), 34.0), "an icon-only tool");
        assert!(
            close(
                item_width(&ToolbarItem::create_button(s("save"), s("Save"), s(""))),
                12.0 + 4.0 * 13.0 * 0.6 + 2.0
            ),
            "a label without an icon"
        );
        assert!(
            close(
                item_width(&ToolbarItem::create_button(s("open"), s("Open"), s("folder")).with_show_label(true)),
                12.0 + 20.0 + 4.0 + 4.0 * 13.0 * 0.6 + 2.0
            ),
            "an icon and its label"
        );
        assert!(
            close(
                item_width(&ToolbarItem::create_menu_button(s("m"), s("Menu"), s("star"), choices(&["x"]))),
                12.0 + 20.0 + 4.0 + 16.0 + 2.0
            ),
            "an icon-only menu button and its arrow, a gap apart"
        );
        assert!(close(item_width(&ToolbarItem::create_separator()), 9.0));
        assert!(close(item_width(&ToolbarItem::create_spacer()), 0.0));
        assert!(close(
            item_width(&ToolbarItem::create_custom(s("c"), s("C"), Dom::create_div(), 200.0)),
            202.0
        ));
    }

    #[test]
    fn everything_shows_without_a_limit_or_when_the_bar_is_wide_enough() {
        let log = log();
        let items = bar(&log).items.into_library_owned_vec();
        for available in [0.0, 10_000.0] {
            let f = fit(&items, available);
            assert_eq!(f.shown, (0..items.len()).collect::<Vec<_>>(), "{available}");
            assert!(f.overflow.is_empty(), "{available}");
        }
    }

    #[test]
    fn a_narrow_bar_moves_its_last_items_into_the_more_menu() {
        let items: Vec<ToolbarItem> = ["a", "b", "c", "d", "e"].iter().map(|i| icon_button(i)).collect();
        // 5 x 34 = 170 px; 120 px leave 86 beside the more button: two fit.
        let f = fit(&items, 120.0);
        assert_eq!(f.shown, vec![0, 1]);
        assert_eq!(f.overflow, vec![2, 3, 4]);
    }

    #[test]
    fn an_item_that_never_overflows_stays_and_the_ones_before_it_go_first() {
        let mut items: Vec<ToolbarItem> = ["a", "b", "c"].iter().map(|i| icon_button(i)).collect();
        items.push(
            ToolbarItem::create_custom(s("search"), s("Search"), Dom::create_div(), 100.0).with_never_overflow(true),
        );
        // 3 x 34 + 102 = 204 px; 180 px leave 146 beside the more button.
        let f = fit(&items, 180.0);
        assert_eq!(f.shown, vec![0, 3]);
        assert_eq!(f.overflow, vec![1, 2]);
    }

    /// What the bar measured counts, not the estimate: five icon tools
    /// estimated 34 px fit 200 px, but measured 60 px wide only two do.
    #[test]
    fn the_measured_widths_replace_the_estimates() {
        let items: Vec<ToolbarItem> = ["a", "b", "c", "d", "e"].iter().map(|i| icon_button(i)).collect();
        assert_eq!(fit_measured(&items, &[], 200.0).shown, vec![0, 1, 2, 3, 4], "estimated: all fit");
        let f = fit_measured(&items, &[60, 60, 60, 60, 60], 200.0);
        assert_eq!(f.shown, vec![0, 1], "measured: 200 - 34 for the more button leaves room for two");
        assert_eq!(f.overflow, vec![2, 3, 4]);
    }

    /// After a layout the bar reports its width and its tools' widths when
    /// they differ from what it was built with, and nothing when they do
    /// not (no rebuild loop).
    #[test]
    fn the_bar_reports_its_laid_out_width_and_its_measured_tools() {
        let items: Vec<ToolbarItem> = ["a", "b", "c"].iter().map(|i| icon_button(i)).collect();
        let e = resize_report(&items, &[0, 1, 2], 0.0, &[], 320.4, &[40.0, 41.2, 40.0])
            .expect("a new width");
        assert_eq!(e.kind, ToolbarEventKind::Resize);
        assert_eq!(e.width, 320);
        // A tool's width and the gap after it, rounded up.
        assert_eq!(e.widths.as_slice(), &[42, 44, 42]);
        assert_eq!(
            resize_report(&items, &[0, 1, 2], 320.0, &[42, 44, 42], 320.4, &[40.0, 41.2, 40.0]),
            None,
            "the same width and widths: nothing to rebuild"
        );
        // An item in the "more" menu keeps what it measured when it showed.
        let e = resize_report(&items, &[0], 320.0, &[42, 44, 42], 150.0, &[40.0]).expect("narrower");
        assert_eq!(e.widths.as_slice(), &[42, 44, 42]);
        assert_eq!(e.width, 150);
    }

    /// The bar hears its own size: a `NodeResized` handler on its root.
    #[test]
    fn the_bar_listens_for_its_own_size() {
        use azul_core::dom::ComponentEventFilter;
        let log = log();
        let dom = bar(&log).with_theme(UiTheme::Flat).dom();
        assert!(dom
            .root
            .get_callbacks()
            .as_ref()
            .iter()
            .any(|cb| cb.event == EventFilter::Component(ComponentEventFilter::NodeResized)));
    }

    #[test]
    fn a_separator_at_an_end_of_either_list_goes() {
        let sep = ToolbarItem::create_separator;
        // a b | c d: the separator would lead the menu.
        let items = vec![icon_button("a"), icon_button("b"), sep(), icon_button("c"), icon_button("d")];
        let f = fit(&items, 110.0);
        assert_eq!(f.shown, vec![0, 1]);
        assert_eq!(f.overflow, vec![3, 4]);
        // a | b c: the separator would end the bar.
        let items = vec![icon_button("a"), sep(), icon_button("b"), icon_button("c")];
        let f = fit(&items, 100.0);
        assert_eq!(f.shown, vec![0]);
        assert_eq!(f.overflow, vec![2, 3]);
        // a | | b: a doubled separator shows once.
        let items = vec![icon_button("a"), sep(), sep(), icon_button("b")];
        let f = fit(&items, 0.0);
        assert_eq!(f.shown, vec![0, 1, 3]);
    }

    #[test]
    fn a_spacer_never_overflows() {
        let items = vec![icon_button("a"), ToolbarItem::create_spacer(), icon_button("b"), icon_button("c")];
        let f = fit(&items, 80.0);
        assert_eq!(f.shown, vec![0, 1]);
        assert_eq!(f.overflow, vec![2, 3]);
    }

    // ---- the DOM ----

    #[test]
    fn the_bar_is_a_named_toolbar_with_one_child_per_item() {
        let log = log();
        for theme in checks::BOTH {
            let dom = bar(&log).with_theme(theme).dom();
            assert!(theme_checks::has_class(&dom, TOOLBAR_CLASS));
            let info = a11y(&dom);
            assert_eq!(info.role, AccessibilityRole::Toolbar);
            assert_eq!(name_of(&dom), Some(String::from("Formatting")));
            let kids = dom.children.as_ref();
            assert_eq!(kids.len(), 8, "{}: every item, no more button", theme.name());
            for tool in [0, 1, 2, 4, 5] {
                assert!(theme_checks::has_class(&kids[tool], ITEM_CLASS), "{}: tool {tool}", theme.name());
            }
            assert!(theme_checks::has_class(&kids[2], ITEM_PRESSED_CLASS), "italic is on");
            assert!(!theme_checks::has_class(&kids[1], ITEM_PRESSED_CLASS), "bold is off");
            assert!(theme_checks::has_class(&kids[3], SEPARATOR_CLASS));
            assert_eq!(a11y(&kids[3]).role, AccessibilityRole::Separator);
            assert!(theme_checks::has_class(&kids[6], SPACER_CLASS));
            assert!(theme_checks::has_class(&kids[7], CUSTOM_CLASS));
            assert!(theme_checks::find(&kids[7], "search-box").is_some(), "the app's control sits in the box");
            assert!(theme_checks::find(&dom, MORE_CLASS).is_none());
        }
    }

    #[test]
    fn the_tools_are_named_by_their_labels_and_announce_their_state() {
        let log = log();
        let dom = bar(&log).with_theme(UiTheme::Flat).dom();
        let kids = dom.children.as_ref();
        assert_eq!(name_of(&kids[0]), Some(String::from("Save")), "an icon-only tool is named by its label");
        assert_eq!(name_of(&kids[1]), Some(String::from("Bold")));
        assert!(a11y(&kids[1]).states.as_ref().contains(&AccessibilityState::CheckedFalse));
        assert!(a11y(&kids[2]).states.as_ref().contains(&AccessibilityState::CheckedTrue));
        let menu = a11y(&kids[4]);
        assert_eq!(menu.role, AccessibilityRole::ButtonMenu);
        assert!(menu.states.as_ref().contains(&AccessibilityState::Collapsed));
        let delete = a11y(&kids[5]);
        assert!(delete.states.as_ref().contains(&AccessibilityState::Unavailable));
        assert_eq!(
            delete.description.as_ref().map(crate::engine_words::in_english),
            Some(String::from("Select a file first"))
        );
    }

    #[test]
    fn the_tools_are_one_tab_stop_and_the_arrows_walk_them_wrapping() {
        let log = log();
        let styled = StyledDom::create_from_dom(bar(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let tools: Vec<NodeId> = [0, 1, 2, 4, 5].iter().map(|i| kids[*i]).collect();
        let stops: Vec<Option<TabIndex>> = tools
            .iter()
            .map(|n| styled.node_data.as_ref()[n.index()].get_tab_index())
            .collect();
        assert_eq!(
            stops,
            vec![
                Some(TabIndex::Auto),
                Some(TabIndex::NoKeyboardFocus),
                Some(TabIndex::NoKeyboardFocus),
                Some(TabIndex::NoKeyboardFocus),
                Some(TabIndex::NoKeyboardFocus),
            ]
        );
        let step = |from: NodeId, key: K| {
            let (_, changes) = rv::press(&styled, id(from), key, &[]).expect("a key handler");
            assert!(rv::prevented(&changes), "{key:?} is the toolbar's");
            rv::focus_request(&changes)
        };
        assert_eq!(step(tools[0], K::Right), Some(id(tools[1])));
        assert_eq!(step(tools[2], K::Right), Some(id(tools[3])), "over the separator");
        assert_eq!(step(tools[4], K::Right), Some(id(tools[0])), "past the end: the first");
        assert_eq!(step(tools[0], K::Left), Some(id(tools[4])), "before the start: the last");
        assert_eq!(step(tools[1], K::End), Some(id(tools[4])));
        assert_eq!(step(tools[3], K::Home), Some(id(tools[0])));
        let (_, changes) = rv::press(&styled, id(tools[0]), K::Right, &[K::LShift]).expect("a key handler");
        assert_eq!(rv::focus_request(&changes), None, "a held modifier leaves the key alone");
        assert!(!rv::prevented(&changes));
    }

    #[test]
    fn a_click_activates_a_button_flips_a_toggle_and_a_disabled_tool_reports_nothing() {
        let log = log();
        let styled = StyledDom::create_from_dom(bar(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let click = EventFilter::Hover(HoverEventFilter::Click);
        rv::fire(&styled, id(kids[0]), click).expect("a click target");
        rv::fire(&styled, id(kids[1]), click).expect("a click target");
        rv::fire(&styled, id(kids[2]), click).expect("a click target");
        let _ = rv::fire(&styled, id(kids[5]), click);
        assert_eq!(
            logged(&log),
            vec!["Activate save 0", "Toggle bold 1 pressed", "Toggle italic 2"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    /// The menu a callback opened, if it opened one.
    fn opened_menu(changes: &[CallbackChange]) -> Option<Menu> {
        changes.iter().find_map(|c| match c {
            CallbackChange::OpenMenu { menu, .. } => Some(menu.clone()),
            _ => None,
        })
    }

    fn label_of(item: &MenuItem) -> String {
        match item {
            MenuItem::String(s) => s.label.as_str().to_string(),
            MenuItem::Separator => String::from("-"),
            MenuItem::BreakLine => String::from("|"),
        }
    }

    #[test]
    fn a_menu_button_opens_its_choices_on_a_click_and_on_down() {
        let log = log();
        let styled = StyledDom::create_from_dom(bar(&log).with_theme(UiTheme::Flat).dom());
        let kids = children(&styled);
        let (_, changes) = rv::fire(&styled, id(kids[4]), EventFilter::Hover(HoverEventFilter::Click))
            .expect("a click target");
        let menu = opened_menu(&changes).expect("the choices");
        let labels: Vec<String> = menu.items.as_ref().iter().map(label_of).collect();
        assert_eq!(labels, vec!["Left", "Center", "Right"]);
        let (_, changes) = rv::press(&styled, id(kids[4]), K::Down, &[]).expect("a key handler");
        assert!(opened_menu(&changes).is_some(), "Down opens it too");
        assert!(rv::prevented(&changes));
    }

    #[test]
    fn a_picked_choice_names_its_menu_button_and_its_index() {
        let item = ToolbarItem::create_menu_button(s("align"), s("Align"), s("x"), choices(&["Left", "Right"]));
        let shared = RefAny::new(0_u8);
        let entries = choice_menu_items(&item, 4, &shared);
        assert_eq!(entries.len(), 2);
        let MenuItem::String(right) = &entries[1] else {
            panic!("an entry");
        };
        let cb = right.callback.as_ref().expect("a pick");
        let mut data = cb.refany.clone();
        let pick = data.downcast_ref::<MenuPick>().map(|p| (p.index, p.choice, p.kind));
        assert_eq!(pick, Some((4, 1, ToolbarEventKind::Choose)));
    }

    #[test]
    fn a_narrow_bar_ends_with_a_more_button_whose_menu_lists_the_rest() {
        let log = log();
        // 400 px of items in 300: Delete, Align and the separator go (the
        // separator would lead the menu, so it is dropped).
        let dom = bar(&log).with_available_width(300.0).with_theme(UiTheme::Flat).dom();
        let kids = dom.children.as_ref();
        assert_eq!(kids.len(), 6, "save, bold, italic, the spacer, the search field, more");
        let more = &kids[5];
        assert!(theme_checks::has_class(more, MORE_CLASS));
        assert!(theme_checks::has_class(more, ITEM_CLASS), "the more button is a tool too");
        assert_eq!(name_of(more), Some(String::from(TOOLBAR_MORE_LABEL)));
        assert!(theme_checks::find(&kids[4], "search-box").is_some(), "the search field stays");

        let items = bar(&log).items.into_library_owned_vec();
        let f = fit(&items, 300.0);
        assert_eq!(f.overflow, vec![4, 5]);
        let entries = overflow_menu_items(&items, &f.overflow, &RefAny::new(0_u8));
        let labels: Vec<String> = entries.iter().map(label_of).collect();
        assert_eq!(labels, vec!["Align", "Delete"]);
        let MenuItem::String(align) = &entries[0] else {
            panic!("an entry");
        };
        assert_eq!(align.children.len(), 3, "a menu button is a submenu of its choices");
        let MenuItem::String(delete) = &entries[1] else {
            panic!("an entry");
        };
        assert_eq!(delete.menu_item_state, MenuItemState::Disabled);
        assert!(delete.callback.is_none(), "a disabled entry picks nothing");
    }

    #[test]
    fn a_toggle_in_the_more_menu_is_a_check_entry_after_a_separator() {
        let items = vec![
            icon_button("a"),
            ToolbarItem::create_separator(),
            ToolbarItem::create_toggle(s("bold"), s("Bold"), s("format_bold"), true),
        ];
        let entries = overflow_menu_items(&items, &[0, 1, 2], &RefAny::new(0_u8));
        let labels: Vec<String> = entries.iter().map(label_of).collect();
        assert_eq!(labels, vec!["a", "-", "Bold"]);
        let MenuItem::String(bold) = &entries[2] else {
            panic!("an entry");
        };
        assert_eq!(bold.icon.as_ref(), Some(&MenuItemIcon::Checkbox(true)));
        let cb = bold.callback.as_ref().expect("a pick");
        let mut data = cb.refany.clone();
        let pick = data.downcast_ref::<MenuPick>().map(|p| (p.index, p.kind));
        assert_eq!(pick, Some((2, ToolbarEventKind::Toggle)));
    }

    #[test]
    fn a_toolbar_without_a_theme_follows_the_app_theme_and_declares_its_structure_once() {
        let log = log();
        for width in [0.0, 300.0] {
            checks::assert_follows_the_app_theme(
                "toolbar",
                || bar(&log).with_available_width(width).dom(),
                |t: UiTheme| bar(&log).with_available_width(width).with_theme(t).dom(),
            );
            for theme in checks::BOTH {
                let dom = checks::under(theme, || bar(&log).with_available_width(width).dom());
                theme_checks::assert_structure_is_shared(&format!("toolbar built for {}", theme.name()), &dom, &[]);
                theme_checks::assert_theme_invariants(&format!("toolbar ({})", theme.name()), &dom);
            }
        }
    }
}

#[cfg(test)]
#[path = "toolbar_tooltip_test.rs"]
mod toolbar_tooltip_test;
