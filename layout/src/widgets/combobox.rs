//! Combobox widget — an editable text field with a click-toggled drop-down list
//! of options. A blend of [`crate::widgets::drop_down::DropDown`] (the list of
//! options + click-to-select-by-index + `on_select` callback) and
//! [`crate::widgets::text_input::TextInput`] (the editable text field on top: the
//! user may type a free value, with `get_text_changeset` insertion + backspace
//! deletion). The open/close show-hide mirrors
//! [`crate::widgets::popover::Popover`] (an absolutely-positioned panel toggled
//! via `set_css_property(display)`), but the panel here holds a list of clickable
//! options rather than a single native menu popup.
//!
//! Structure: a `position: relative` wrapper containing a focusable *input field*
//! (a text node + a drop-down arrow) followed by an absolutely-positioned
//! *options list*, hidden by default (`display: none`). A single shared
//! [`RefAny`] holding the [`ComboBoxStateWrapper`] is attached to every callback
//! (the field's toggle/text-input/key-down handlers and each option's click
//! handler) so all of them read and mutate the *same* state — clicking the field
//! flips `open` and shows/hides the list; clicking an option fills the field with
//! the option's label (`change_node_text`), sets `selected`, closes the list, and
//! invokes the optional user `on_select(state)` with the new [`ComboBoxState`].
//! The clicked option's index is derived from its position (counting previous
//! siblings), exactly like the index-by-position approach used elsewhere.
//!
//! TODO2 — type-to-filter is NOT implemented. Live "filter-as-you-type" requires
//! the option list to be RE-RENDERED (a DOM rebuild) from the typed text on every
//! keystroke. Azul widget handlers can only patch *live* state through
//! `info.set_css_property` / `info.change_node_text` (show/hide/restyle/retext an
//! existing node) — they cannot add/remove DOM nodes, so the visible option set
//! cannot be re-filtered from a handler with the tools the other widgets use. The
//! field is therefore genuinely *editable* (you can type a free value, which is
//! reported in [`ComboBoxState::text`]), and selecting from the *full* list works
//! — but the list does not shrink as you type. A future revision could rebuild
//! the list via a full relayout (`Update::RefreshDom`) driven by a user callback
//! that owns the items, once that is runtime-verifiable.
//!
//! TODO2 — like [`Popover`], the list is placed at a fixed offset below the field
//! (it does not measure the field's height, flip near a screen edge, escape an
//! `overflow: hidden` ancestor, or raise its z-order — it relies on being the
//! later sibling to paint on top). The list closes on selection, on clicking
//! the field again, on a click outside it, and when the field loses focus
//! (Tab, a click elsewhere - WAI-ARIA combobox). The blur cannot swallow a
//! pick: options are never focused and the list popup is never the key
//! window, so a click on an option does not blur the field.
//!
//! Typing while the list shows an ACTIVE option clears it (WAI-ARIA
//! combobox): Enter then keeps the typed text, the next arrow starts over.
//! The popup still paints the stale highlight until its next key - the
//! field (parent window) cannot restyle the popup window's nodes; the shared
//! state (`active_option_cleared`) carries only the decision across.
//!
//! LONG LISTS: the list is the popup window's own DOM, and every option in it
//! is a few nodes, so a list of a hundred thousand options would take seconds to
//! build and style. The combobox builds the first [`ComboBox::option_limit`]
//! options (1,000 unless the app says [`ComboBox::with_max_options`]), says so
//! in a last line of the list (a screen reader hears the same, and the place of
//! each option in the whole list), and tells the developer once with a
//! diagnostic. An app with a long list hands the combobox the options that
//! match the typed text instead, from its `on_text_input` callback: the app owns
//! the items, so the app narrows them. The state keeps every item and an
//! option's index is its place in the list handed over.
//!
//! Key types: [`ComboBox`], [`ComboBoxState`], [`ComboBoxOnSelect`].

use alloc::{string::String, vec::Vec};

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{
        ComponentEventFilter, Dom, DomVec, EventFilter, FocusEventFilter, HoverEventFilter,
        IdOrClass, IdOrClass::Class, IdOrClassVec, NodeData, NodeType, TabIndex,
        WindowEventFilter,
    },
    refany::{OptionRefAny, RefAny},
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
    window::VirtualKeyCode,
};
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{
            color::ColorU,
            font::{StyleFontFamily, StyleFontFamilyVec},
            StyleFontSize,
        },
        layout::{
            LayoutBoxSizing, LayoutAlignItems, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow, LayoutLeft,
            LayoutMinWidth, LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight,
            LayoutPaddingTop, LayoutPosition, LayoutTop,
        },
        property::{CssProperty, *},
        style::{
            BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
            LayoutBorderTopWidth, StyleBackgroundContent, StyleBackgroundContentVec,
            StyleBorderBottomColor, StyleBorderBottomLeftRadius, StyleBorderBottomRightRadius,
            StyleBorderBottomStyle, StyleBorderLeftColor, StyleBorderLeftStyle,
            StyleBorderRightColor, StyleBorderRightStyle, StyleBorderTopColor,
            StyleBorderTopLeftRadius, StyleBorderTopRightRadius, StyleBorderTopStyle, StyleCursor,
            StyleTextAlign, StyleTextColor, StyleUserSelect,
        },
    },
    AzString, OptionString, StringVec,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::themes::{OptionUiTheme, UiTheme},
};

/// The most options a list builds unless the app says otherwise
/// (`ComboBox::with_max_options`): a thousand rows fill a hundred screens, and
/// the build stays far under a frame.
pub const DEFAULT_MAX_OPTIONS: usize = 1_000;

static COMBOBOX_WRAPPER_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-combobox"))];
static COMBOBOX_INPUT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-combobox-input",
))];
static COMBOBOX_TEXT_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-combobox-text",
))];
static COMBOBOX_ARROW_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-combobox-arrow",
))];
static COMBOBOX_LIST_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-combobox-list",
))];
/// An option row's class - what the list's key handler finds its options by.
const COMBOBOX_OPTION_CLASS_NAME: &str = "__azul-native-combobox-option";
static COMBOBOX_OPTION_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    COMBOBOX_OPTION_CLASS_NAME,
))];
/// The class the list puts on its ACTIVE option - the one the arrow keys
/// moved to while the field keeps focus (WAI-ARIA combobox,
/// `aria-activedescendant`). It lives in the popup window's own dom, so a
/// list shown afresh starts with none.
const COMBOBOX_OPTION_ACTIVE_CLASS_NAME: &str = "__azul-native-combobox-option-active";
/// The list's status line ([`ComboBox::status`]) - not an option.
static COMBOBOX_STATUS_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-combobox-status",
))];

/// A quieter line in the row's own ink: `px` text at 70% opacity - an
/// option's detail, the list's status. Inheriting the ink is what makes it
/// right in every theme and mode without a colour of its own.
fn quiet_line(px: isize) -> Vec<CssPropertyWithConditions> {
    use azul_css::props::style::StyleOpacity;
    alloc::vec![
        CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(px))),
        CssPropertyWithConditions::simple(CssProperty::const_opacity(StyleOpacity::const_new(70))),
    ]
}

const SYSTEM_UI_STR: AzString = AzString::from_const_str("system:ui");
static SYSTEM_UI_FAMILIES: &[StyleFontFamily] = &[StyleFontFamily::System(SYSTEM_UI_STR)];
const SYSTEM_UI_FAMILY: StyleFontFamilyVec =
    StyleFontFamilyVec::from_const_slice(SYSTEM_UI_FAMILIES);

// ---- layout (logical px) ----
/// Fixed vertical offset of the list below the wrapper's top edge (a
/// simplification - see the module-level `TODO2`; the field is ~26px tall).
const LIST_OFFSET_Y: isize = 28;
/// Minimum width of the field and the list.
pub(crate) const MIN_WIDTH: isize = 160;
const RADIUS: isize = crate::widgets::themes::control_size::NORMAL.radius;
const ARROW_FONT_SIZE_PX: isize = crate::widgets::themes::control_size::NORMAL.icon;

// ---- colours ----
static WHITE: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
static BORDER_COLOR: ColorU = ColorU {
    r: 172,
    g: 172,
    b: 172,
    a: 255,
}; // #acacac
static TEXT_COLOR: ColorU = ColorU {
    r: 51,
    g: 51,
    b: 51,
    a: 255,
}; // #333333

static WHITE_BG_ITEMS: &[StyleBackgroundContent] = &[StyleBackgroundContent::Color(WHITE)];
const WHITE_BG_VEC: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(WHITE_BG_ITEMS);

/// Callback invoked when an option is chosen. The `ComboBoxState` carries the
/// new `selected` index and the field `text` (set to the chosen label).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `ComboBoxState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ComboBoxOnSelectCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ComboBoxState) -> Update;
impl_widget_callback!(
    ComboBoxOnSelect,
    OptionComboBoxOnSelect,
    ComboBoxOnSelectCallback,
    ComboBoxOnSelectCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ComboBoxOnSelectCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: COMBOBOX_ON_SELECT_INVOKER,
    invoker_ty:     AzComboBoxOnSelectCallbackInvoker,
    thunk_fn:       az_combobox_on_select_callback_thunk,
    setter_fn:      AzApp_setComboBoxOnSelectCallbackInvoker,
    from_handle_fn: AzComboBoxOnSelectCallback_createFromHostHandle,
    from_handle_byref_fn: AzComboBoxOnSelectCallback_createFromHostHandleByref,
    extra_args:     [ state: ComboBoxState ],
}

/// Callback invoked on each text insertion or deletion in the combobox field (matching HTML `<input list>` `input` events), where `ComboBoxState.text` holds the typed value regardless of whether it matches a suggestion; list selections report via `on_select`.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `ComboBoxState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ComboBoxOnTextInputCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ComboBoxState) -> Update;
impl_widget_callback!(
    ComboBoxOnTextInput,
    OptionComboBoxOnTextInput,
    ComboBoxOnTextInputCallback,
    ComboBoxOnTextInputCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        ComboBoxOnTextInputCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: COMBOBOX_ON_TEXT_INPUT_INVOKER,
    invoker_ty:     AzComboBoxOnTextInputCallbackInvoker,
    thunk_fn:       az_combobox_on_text_input_callback_thunk,
    setter_fn:      AzApp_setComboBoxOnTextInputCallbackInvoker,
    from_handle_fn: AzComboBoxOnTextInputCallback_createFromHostHandle,
    from_handle_byref_fn: AzComboBoxOnTextInputCallback_createFromHostHandleByref,
    extra_args:     [ state: ComboBoxState ],
}

/// An editable filtered-select widget: a text field plus a click-toggled list of
/// options.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct ComboBox {
    /// Runtime state (`open`/`selected`/`text`) plus the item list and the
    /// optional select callback.
    pub combo_state: ComboBoxStateWrapper,
    /// Greyed text shown in the field when no value has been typed/selected.
    pub placeholder: AzString,
    /// Style for the outer `position: relative` wrapper, or `None` to use the widget default.
    ///
    /// `None` lets the widget apply its default styles, whereas `Some(empty)` clears all properties.
    pub wrapper_style: OptionCssPropertyWithConditionsVec,
    /// Style for the clickable, focusable, editable input field, or `None` to use the widget default.
    ///
    /// `None` lets the widget apply its default styles, whereas `Some(empty)` clears all properties.
    pub field_style: OptionCssPropertyWithConditionsVec,
    /// Style for the text inside the input field, or `None` to use the widget default.
    ///
    /// `None` lets the widget apply its default styles, whereas `Some(empty)` clears all properties.
    pub text_style: OptionCssPropertyWithConditionsVec,
    /// Style for the drop-down arrow icon on the right of the field, or `None` to use the widget default.
    ///
    /// `None` lets the widget apply its default styles, whereas `Some(empty)` clears all properties.
    pub arrow_style: OptionCssPropertyWithConditionsVec,
    /// Style for each option row inside the drop-down list panel, or `None` to use the widget default.
    ///
    /// `None` lets the widget apply its default styles, whereas `Some(empty)` clears all properties.
    pub option_style: OptionCssPropertyWithConditionsVec,
    /// Additional CSS properties merged into the options-list panel style, or `None` for no extra properties.
    ///
    /// Unlike the other style fields, `Some` merges rather than replaces so the widget retains control over the panel's open/close `display` toggle (properties specified here still override defaults via last-wins inline resolution).
    pub list_style: OptionCssPropertyWithConditionsVec,
    /// Accessible name announced for this control by assistive technology, stored on the widget so build-time checks can verify it was provided.
    pub accessibility_name: OptionString,
    /// Non-selectable status line shown at the bottom of the options list (for example, `"Searching..."` or `"No matches"`), or `None` for no status line.
    pub status: OptionString,
    /// The most options built into the list; 0 means the default of 1,000. The list is a window of its own, and each option is a few nodes, so a list of a hundred thousand would take seconds to build. The options past the limit are left out with one diagnostic and a line in the list that says so; the app hands the matches of the typed text instead (`on_text_input`).
    pub max_options: usize,
    /// Widget theme override, or `None` to follow the application theme (`AppConfig::with_theme`); changing this rebuilds the combobox skin.
    pub theme: OptionUiTheme,
}

/// What a theme supplies for a combobox: the style of every part a caller
/// did not style itself, and the theme it belongs to (whose marker class
/// goes on the wrapper). Built by `themes::flat::combobox_skin` /
/// `themes::flora::combobox_skin`.
pub(crate) struct ComboBoxSkin {
    pub theme: UiTheme,
    /// The `position: relative` wrapper.
    pub wrapper: CssPropertyWithConditionsVec,
    /// The editable field - focusable, so it owes the focus ring.
    pub field: CssPropertyWithConditionsVec,
    /// The text inside the field.
    pub text: CssPropertyWithConditionsVec,
    /// The drop-down arrow.
    pub arrow: CssPropertyWithConditionsVec,
    /// One option row - a Tab stop too, so it owes the focus ring.
    pub option: CssPropertyWithConditionsVec,
    /// The options panel; a caller's `list_style` extras are appended to it.
    pub list: CssPropertyWithConditionsVec,
}

/// The skin `theme` draws comboboxes with.
#[must_use]
pub(crate) fn skin_for(theme: UiTheme) -> ComboBoxSkin {
    match theme {
        UiTheme::Flat => crate::widgets::themes::flat::combobox_skin(),
        UiTheme::Flora => crate::widgets::themes::flora::combobox_skin(),
    }
}

/// The skin a combobox carrying `theme` renders with: the pinned theme's, or
/// - unpinned - the one of the theme the DOM is built for. What the render
/// and the style resolvers both ask.
#[must_use]
pub(crate) fn skin_of(theme: OptionUiTheme) -> ComboBoxSkin {
    skin_for(crate::widgets::themes::theme_blocks::live_theme(theme))
}

/// Retained FFI state wrapper holding selected item state and selection callback for a `ComboBox`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct ComboBoxStateWrapper {
    /// The mutable per-interaction state passed to `on_select`.
    pub inner: ComboBoxState,
    /// The full set of selectable options (rendered into the list).
    pub items: StringVec,
    /// Optional: function to call when an option is selected.
    pub on_select: OptionComboBoxOnSelect,
    /// Optional callback invoked when the user types into the field, where the typed text is treated as the value whether or not an option is selected.
    pub on_text_input: OptionComboBoxOnTextInput,
    /// Optional secondary detail line displayed below each option (`item_details[i]` under `items[i]`), such as font samples or shortcut labels; empty by default.
    pub item_details: StringVec,
    /// Tracks whether the user typed or deleted text since the list last highlighted an option, clearing the active option per WAI-ARIA combobox behavior.
    ///
    /// While set, arrow navigation restarts from no active selection and pressing Enter keeps the typed text; the popup clears this flag when highlighting an option.
    pub active_option_cleared: bool,
    /// Whether typing into the closed field automatically opens the suggestions list (off by default, where the list opens on click or Down arrow).
    pub open_on_type: bool,
}

impl Default for ComboBoxStateWrapper {
    fn default() -> Self {
        Self {
            inner: ComboBoxState::default(),
            items: StringVec::from_const_slice(&[]),
            on_select: None.into(),
            on_text_input: None.into(),
            item_details: StringVec::from_const_slice(&[]),
            active_option_cleared: false,
            open_on_type: false,
        }
    }
}

/// The live state of a `ComboBox`: whether the list is open, the currently
/// selected index, and the current (editable) field text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct ComboBoxState {
    /// `true` = list shown, `false` (default) = list hidden.
    pub open: bool,
    /// Zero-based index of the most recently selected option.
    pub selected: usize,
    /// The current text shown in the field (typed or set from a selection).
    pub text: AzString,
}

impl Default for ComboBoxState {
    fn default() -> Self {
        Self {
            open: false,
            selected: 0,
            text: AzString::from_const_str(""),
        }
    }
}

// ---- styles ----

/// Wrapper: an inline-block positioning context so the absolutely-positioned list
/// is placed relative to it.
pub(crate) static COMBOBOX_WRAPPER_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::InlineBlock)),
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
        MIN_WIDTH,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(13))),
    CssPropertyWithConditions::simple(CssProperty::const_font_family(SYSTEM_UI_FAMILY)),
];

// ---- the structure: the same in every theme (R5) ----
//
// A part's layout - display, flex, alignment, cursor, user-select - is the
// widget's, not a theme's: every theme's skin comes AFTER its base, so the
// merge (`themes::theme_blocks`) declares the base once, outside every
// `@theme` block, and it holds under any app theme.

/// The field's structure: a row centring the text and the arrow, never
/// growing, with the text cursor of an editable value.
pub(crate) static COMBOBOX_FIELD_BASE: &[CssPropertyWithConditions] = &[
    // The step's height is the whole field's, its border and padding included.
    CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Text)),
];

/// The options panel's structure: a block filling its popup window (the
/// WINDOW opens and closes, never the panel - see [`build_list_style`]).
pub(crate) static COMBOBOX_LIST_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Block)),
];

/// An option row's structure: a block, a pointer target whose label is not
/// selectable text.
pub(crate) static COMBOBOX_OPTION_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Block)),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The clickable, focusable, editable input field (text + arrow): flat's
/// skin of it, after [`COMBOBOX_FIELD_BASE`].
pub(crate) static COMBOBOX_INPUT_STYLE: &[CssPropertyWithConditions] = &[
    // The height and the room of every field.
    crate::widgets::themes::control_size::NORMAL.min_height(),
    CssPropertyWithConditions::simple(CssProperty::const_padding_top(LayoutPaddingTop::const_px(
        crate::widgets::themes::control_size::NORMAL.pad_y,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(LayoutPaddingBottom::const_px(
        crate::widgets::themes::control_size::NORMAL.pad_y,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_left(LayoutPaddingLeft::const_px(
        crate::widgets::themes::control_size::NORMAL.field_pad_x,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(LayoutPaddingRight::const_px(
        crate::widgets::themes::control_size::NORMAL.field_pad_x,
    ))),
    // border: 1px solid #acacac
    CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
        LayoutBorderTopWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
        LayoutBorderBottomWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_width(
        LayoutBorderLeftWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_width(
        LayoutBorderRightWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_style(StyleBorderTopStyle {
        inner: BorderStyle::Solid,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
        StyleBorderBottomStyle {
            inner: BorderStyle::Solid,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_style(StyleBorderLeftStyle {
        inner: BorderStyle::Solid,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
        StyleBorderRightStyle {
            inner: BorderStyle::Solid,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_color(StyleBorderTopColor {
        inner: BORDER_COLOR,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_color(
        StyleBorderBottomColor {
            inner: BORDER_COLOR,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_color(StyleBorderLeftColor {
        inner: BORDER_COLOR,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_color(
        StyleBorderRightColor {
            inner: BORDER_COLOR,
        },
    )),
    // Dark twins of the resting edges - BEFORE the focus-ring rules below, so
    // the ring still wins on focus (last match wins, and a `dark_theme` twin
    // matches in every pseudo-state).
    crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_TOP,
    crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_BOTTOM,
    crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_LEFT,
    crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_RIGHT,
    // border-radius: 4px
    CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
        StyleBorderTopLeftRadius::const_px(RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_right_radius(
        StyleBorderTopRightRadius::const_px(RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
        StyleBorderBottomLeftRadius::const_px(RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
        StyleBorderBottomRightRadius::const_px(RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_background_content(WHITE_BG_VEC)),
    crate::widgets::themes::system_palette::DARK_CONTROL_BACKGROUND,
    CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
        inner: TEXT_COLOR,
    })),
    crate::widgets::themes::system_palette::DARK_TEXT,
    // Focus ring, light and dark. Declared in the theme module — see
    // `themes::flat::FOCUS_BORDER_TOP` — because the dark half needs the
    // palette's `DARK_ACC`, which this file cannot see. All four edges, because
    // a ring that sets only some leaves the rest at their resting colour.
    crate::widgets::themes::flat::FOCUS_BORDER_TOP,
    crate::widgets::themes::flat::FOCUS_BORDER_BOTTOM,
    crate::widgets::themes::flat::FOCUS_BORDER_LEFT,
    crate::widgets::themes::flat::FOCUS_BORDER_RIGHT,
    crate::widgets::themes::flat::FOCUS_BORDER_TOP_DARK,
    crate::widgets::themes::flat::FOCUS_BORDER_BOTTOM_DARK,
    crate::widgets::themes::flat::FOCUS_BORDER_LEFT_DARK,
    crate::widgets::themes::flat::FOCUS_BORDER_RIGHT_DARK,
];

/// The editable text inside the field - takes the remaining horizontal space.
pub(crate) static COMBOBOX_TEXT_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Left)),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(
        LayoutPaddingRight::const_px(4),
    )),
];

/// The drop-down arrow icon on the right of the field.
pub(crate) static COMBOBOX_ARROW_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(
        ARROW_FONT_SIZE_PX,
    ))),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// Builds the options-list panel style.
///
/// The list lives inside a `<transient-window>` — a REAL OS popup — so it is
/// laid out at the origin of its own window, NOT absolutely-positioned inside
/// the parent DOM. It used to be an `position: absolute` sibling toggled with
/// `set_css_property(display)`, which is why it collided with everything
/// painted after it: an in-DOM panel is bound by its stacking context and
/// clipped by the window, so no z-index could lift it above later siblings.
/// The popup window has no such ceiling.
///
/// `open` therefore no longer selects `display` — the WINDOW opens and closes —
/// but the parameter stays so the caller keeps one entry point, and the panel
/// is explicitly `display: block` in both states ([`COMBOBOX_LIST_BASE`], the
/// structure every theme's panel starts from; the rest is flat's skin).
pub(crate) fn build_list_style(_open: bool) -> CssPropertyWithConditionsVec {
    let mut style = COMBOBOX_LIST_BASE.to_vec();
    style.extend(alloc::vec![
        CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
            MIN_WIDTH,
        ))),
        // border: 1px solid #acacac
        CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
            LayoutBorderTopWidth::const_px(1),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
            LayoutBorderBottomWidth::const_px(1),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_width(
            LayoutBorderLeftWidth::const_px(1),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_width(
            LayoutBorderRightWidth::const_px(1),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_style(
            StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            }
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
            StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_style(
            StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            }
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
            StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_color(
            StyleBorderTopColor {
                inner: BORDER_COLOR,
            }
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_color(
            StyleBorderBottomColor {
                inner: BORDER_COLOR,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_color(
            StyleBorderLeftColor {
                inner: BORDER_COLOR,
            }
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_color(
            StyleBorderRightColor {
                inner: BORDER_COLOR,
            },
        )),
        crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_TOP,
        crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_BOTTOM,
        crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_LEFT,
        crate::widgets::themes::system_palette::DARK_SEPARATOR_BORDER_RIGHT,
        // border-radius: 4px
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
            StyleBorderBottomLeftRadius::const_px(RADIUS),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
            StyleBorderBottomRightRadius::const_px(RADIUS),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(WHITE_BG_VEC)),
        // The list is a field surface: the desktop's field colour in dark.
        crate::widgets::themes::system_palette::DARK_CONTROL_BACKGROUND,
    ]);
    CssPropertyWithConditionsVec::from_vec(style)
}

/// Per-option row style: flat's skin of a row - padded, highlighted on hover
/// - after [`COMBOBOX_OPTION_BASE`] (the pointer-cursor block).
pub(crate) static COMBOBOX_OPTION_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_padding_top(LayoutPaddingTop::const_px(
        6,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
        LayoutPaddingBottom::const_px(6),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_left(
        LayoutPaddingLeft::const_px(10),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(
        LayoutPaddingRight::const_px(10),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
        inner: TEXT_COLOR,
    })),
    crate::widgets::themes::system_palette::DARK_TEXT,
    // Option-row hover, light and dark — see `themes::flat::OPTION_HOVER`.
    crate::widgets::themes::flat::OPTION_HOVER,
    crate::widgets::themes::flat::OPTION_HOVER_DARK,
];

impl ComboBox {
    /// Sets the accessible name announced for this combobox by assistive technology.
    #[must_use]
    pub fn with_accessibility_name<S: Into<AzString>>(mut self, name: S) -> Self {
        self.accessibility_name = Some(name.into()).into();
        self
    }

    /// Creates a new combobox with the given options, empty text, and no callback.
    ///
    /// # Arguments
    ///
    /// * `items` - Items parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// A new `ComboBox` instance initialized via `create_with_items` (for example `ComboBox::create_with_items(...)`).
    #[must_use]
    pub fn new(items: StringVec) -> Self {
        Self {
            combo_state: ComboBoxStateWrapper {
                items,
                ..ComboBoxStateWrapper::default()
            },
            placeholder: AzString::from_const_str(""),
            wrapper_style: OptionCssPropertyWithConditionsVec::None,
            field_style: OptionCssPropertyWithConditionsVec::None,
            text_style: OptionCssPropertyWithConditionsVec::None,
            arrow_style: OptionCssPropertyWithConditionsVec::None,
            option_style: OptionCssPropertyWithConditionsVec::None,
            list_style: OptionCssPropertyWithConditionsVec::None,
            accessibility_name: OptionString::None,
            status: OptionString::None,
            max_options: 0,
            theme: OptionUiTheme::None,
        }
    }

    /// The most options built into the list (see `max_options`).
    pub const fn set_max_options(&mut self, max_options: usize) {
        self.max_options = max_options;
    }

    /// Builder method for `set_max_options`.
    #[must_use]
    pub const fn with_max_options(mut self, max_options: usize) -> Self {
        self.set_max_options(max_options);
        self
    }

    /// The most options the list builds: `max_options`, or the default of
    /// [`DEFAULT_MAX_OPTIONS`] when it is 0.
    #[must_use]
    pub const fn option_limit(&self) -> usize {
        if self.max_options == 0 {
            DEFAULT_MAX_OPTIONS
        } else {
            self.max_options
        }
    }

    /// A second line under each option (`details[i]` under item `i`; see
    /// `ComboBoxStateWrapper::item_details`).
    pub fn set_item_details(&mut self, details: StringVec) {
        self.combo_state.item_details = details;
    }

    /// Builder method for `set_item_details`.
    #[must_use]
    pub fn with_item_details(mut self, details: StringVec) -> Self {
        self.set_item_details(details);
        self
    }

    /// A line at the end of the list that is not an option (see
    /// `status`).
    pub fn set_status(&mut self, status: AzString) {
        self.status = OptionString::Some(status);
    }

    /// Builder method for `set_status`.
    #[must_use]
    pub fn with_status(mut self, status: AzString) -> Self {
        self.set_status(status);
        self
    }

    /// Typing opens the closed list (see
    /// `ComboBoxStateWrapper::open_on_type`).
    pub const fn set_open_on_type(&mut self, open_on_type: bool) {
        self.combo_state.open_on_type = open_on_type;
    }

    /// Builder method for `set_open_on_type`.
    #[must_use]
    pub const fn with_open_on_type(mut self, open_on_type: bool) -> Self {
        self.set_open_on_type(open_on_type);
        self
    }

    /// Creates an empty combobox.
    ///
    /// # Returns
    ///
    /// A newly constructed `ComboBox` instance ready for configuration or use.
    #[must_use]
    pub fn create() -> Self {
        Self::new(StringVec::from_const_slice(&[]))
    }

    /// Pick the widget theme. Unset (`None`), the combobox follows the app
    /// theme (`AppConfig::with_theme`, flat by default).
    #[inline]
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[inline]
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets the initially-selected option index.
    #[inline]
    pub const fn set_selected(&mut self, selected: usize) {
        self.combo_state.inner.selected = selected;
    }

    /// Builder-style setter for the initially-selected index.
    #[inline]
    #[must_use]
    pub const fn with_selected(mut self, selected: usize) -> Self {
        self.set_selected(selected);
        self
    }

    /// Sets the initial (editable) field text.
    #[inline]
    pub fn set_text(&mut self, text: AzString) {
        self.combo_state.inner.text = text;
    }

    /// Builder-style setter for the initial field text.
    #[inline]
    #[must_use]
    pub fn with_text(mut self, text: AzString) -> Self {
        self.set_text(text);
        self
    }

    /// Sets the greyed placeholder shown when the field is empty.
    #[inline]
    pub fn set_placeholder(&mut self, placeholder: AzString) {
        self.placeholder = placeholder;
    }

    /// Builder-style setter for the placeholder.
    #[inline]
    #[must_use]
    pub fn with_placeholder(mut self, placeholder: AzString) -> Self {
        self.set_placeholder(placeholder);
        self
    }

    /// Sets the callback invoked when an option is selected.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_select` - Callback of type `ComboBoxOnSelectCallback` invoked by `ComboBox::set_on_select` (`ComboBoxOnSelectCallback` callback wrapper).
    #[inline]
    pub fn set_on_select<C: Into<ComboBoxOnSelectCallback>>(&mut self, data: RefAny, on_select: C) {
        self.combo_state.on_select = Some(ComboBoxOnSelect {
            callback: on_select.into(),
            refany: data,
        })
        .into();
    }

    /// Builder-style setter for the select callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_select` - Callback of type `ComboBoxOnSelectCallback` invoked by `ComboBox::with_on_select` (`ComboBoxOnSelectCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ComboBox` with `on select` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_select<C: Into<ComboBoxOnSelectCallback>>(
        mut self,
        data: RefAny,
        on_select: C,
    ) -> Self {
        self.set_on_select(data, on_select);
        self
    }

    /// Sets the callback invoked when the user types into the field.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_text_input` - Callback of type `ComboBoxOnTextInputCallback` invoked by `ComboBox::set_on_text_input` (`ComboBoxOnTextInputCallback` callback wrapper).
    #[inline]
    pub fn set_on_text_input<C: Into<ComboBoxOnTextInputCallback>>(
        &mut self,
        data: RefAny,
        on_text_input: C,
    ) {
        self.combo_state.on_text_input = Some(ComboBoxOnTextInput {
            callback: on_text_input.into(),
            refany: data,
        })
        .into();
    }

    /// Builder-style setter for the text-input callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_text_input` - Callback of type `ComboBoxOnTextInputCallback` invoked by `ComboBox::with_on_text_input` (`ComboBoxOnTextInputCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ComboBox` with `on text input` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_text_input<C: Into<ComboBoxOnTextInputCallback>>(
        mut self,
        data: RefAny,
        on_text_input: C,
    ) -> Self {
        self.set_on_text_input(data, on_text_input);
        self
    }

    /// The wrapper CSS this combobox renders with.
    ///
    /// `None` means no opinion, so the theme's part applies - asked of the
    /// same skin the render uses (`skin_of`), so the two cannot drift. The
    /// five resolvers below follow the same rule.
    #[must_use]
    pub fn resolved_wrapper_style(&self) -> CssPropertyWithConditionsVec {
        self.wrapper_style
            .clone()
            .into_option()
            .unwrap_or_else(|| skin_of(self.theme).wrapper)
    }

    /// The input-field CSS this combobox renders with.
    #[must_use]
    pub fn resolved_field_style(&self) -> CssPropertyWithConditionsVec {
        self.field_style
            .clone()
            .into_option()
            .unwrap_or_else(|| skin_of(self.theme).field)
    }

    /// The field-text CSS this combobox renders with.
    #[must_use]
    pub fn resolved_text_style(&self) -> CssPropertyWithConditionsVec {
        self.text_style
            .clone()
            .into_option()
            .unwrap_or_else(|| skin_of(self.theme).text)
    }

    /// The arrow CSS this combobox renders with.
    #[must_use]
    pub fn resolved_arrow_style(&self) -> CssPropertyWithConditionsVec {
        self.arrow_style
            .clone()
            .into_option()
            .unwrap_or_else(|| skin_of(self.theme).arrow)
    }

    /// The option-row CSS this combobox renders with.
    #[must_use]
    pub fn resolved_option_style(&self) -> CssPropertyWithConditionsVec {
        self.option_style
            .clone()
            .into_option()
            .unwrap_or_else(|| skin_of(self.theme).option)
    }

    /// The panel CSS this combobox renders with: the theme's panel, with the
    /// caller's extras appended so they win.
    ///
    /// Unlike the others this MERGES rather than replaces — see
    /// [`Self::list_style`]. `None` and `Some(empty)` therefore resolve alike
    /// here, but they still say different things, and only one of them survives
    /// a caller asking a second time.
    #[must_use]
    pub fn resolved_list_style(&self, open: bool) -> CssPropertyWithConditionsVec {
        Self::list_style_on(skin_of(self.theme).list, self.list_style.as_ref(), open)
    }

    /// `base` (a theme's panel) with the caller's `extra` stacked on it, so
    /// the extras win under every app theme (`theme_blocks::stack_parts`: a
    /// panel that follows the app theme carries themed declarations, which
    /// would otherwise outrank a plain extra). The panel is `display: block`
    /// open or closed - the popup WINDOW is what opens and closes
    /// (`build_list_style`) - so `open` changes nothing.
    fn list_style_on(
        base: CssPropertyWithConditionsVec,
        extra: Option<&CssPropertyWithConditionsVec>,
        _open: bool,
    ) -> CssPropertyWithConditionsVec {
        match extra {
            None => base,
            Some(extra) => crate::widgets::themes::theme_blocks::stack_parts(&base, extra),
        }
    }

    /// Replaces `self` with a default (empty) combobox and returns the original.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create();
        core::mem::swap(&mut s, self);
        s
    }

    /// Renders the combobox into a `Dom` subtree with the `__azul-native-combobox`
    /// class.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `ComboBox::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(match crate::widgets::themes::theme_blocks::live_theme(self.theme) {
            UiTheme::Flora => crate::widgets::themes::flora::combobox(self),
            UiTheme::Flat => crate::widgets::themes::flat::combobox(self),
        })
    }

    /// Renders the combobox with `skin` supplying every part the caller did
    /// not style - what `themes::flat::combobox` / `themes::flora::combobox`
    /// call.
    #[must_use]
    pub(crate) fn build(self, skin: ComboBoxSkin) -> Dom {
        // Initial field text: the typed/selected text if present, else the
        // placeholder (a simplification — there is no separate placeholder node,
        // so the placeholder is just the initial label and is replaced on the
        // first keystroke or selection).
        let field_text = if self.combo_state.inner.text.as_str().is_empty() {
            self.placeholder.clone()
        } else {
            self.combo_state.inner.text.clone()
        };

        let open = self.combo_state.inner.open;
        let items = self.combo_state.items.clone();
        let details = self.combo_state.item_details.clone();
        let status = self.status.clone();
        // The options built: the first `limit` of them. The rest is said, in the list and once to
        // the developer; the state keeps every item, so an index is still an index.
        let total = items.as_ref().len();
        let limit = self.option_limit();
        let capped = total > limit;
        if capped {
            azul_core::diagnostics::emit_once(0xc0b0_0001, || {
                alloc::format!(
                    "ComboBox: {} option(s) past the limit of {limit} were left out of the list; hand the matches of the typed text (on_text_input) or raise the limit (with_max_options)",
                    total - limit
                )
            });
        }

        // Resolved before `self.combo_state` is moved into the shared RefAny
        // below. A caller's style replaces the skin's part; the list's extras
        // are appended to the skin's panel.
        let theme = skin.theme;
        let wrapper_style = self.wrapper_style.into_option().unwrap_or(skin.wrapper);
        let field_style = self.field_style.into_option().unwrap_or(skin.field);
        let text_style = self.text_style.into_option().unwrap_or(skin.text);
        let arrow_style = self.arrow_style.into_option().unwrap_or(skin.arrow);
        let option_style = self.option_style.into_option().unwrap_or(skin.option);
        let list_style = Self::list_style_on(skin.list, self.list_style.as_ref(), open);

        // ONE shared RefAny: the field handlers and every option handler all
        // read/mutate the same ComboBoxStateWrapper (the text_input shared-state
        // pattern), so open/selected/text stay in sync across interactions.
        let state_ref = RefAny::new(self.combo_state);

        let text_node = crate::widgets::widget_p_with_text(field_text)
            .with_ids_and_classes(IdOrClassVec::from_const_slice(COMBOBOX_TEXT_CLASS))
            .with_css_props(text_style);

        let arrow = Dom::create_icon(AzString::from_const_str("arrow_drop_down"))
            .with_ids_and_classes(IdOrClassVec::from_const_slice(COMBOBOX_ARROW_CLASS))
            .with_css_props(arrow_style);

        // The focusable, editable input field. Clicking it toggles the list
        // (Hover::MouseUp) and focuses it; typing edits the text node
        // (Focus::TextInput / VirtualKeyDown), mirroring text_input.
        let field = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(COMBOBOX_INPUT_CLASS))
            .with_css_props(field_style)
            .with_tab_index(TabIndex::Auto)
            // The field itself: an editable value with a list of choices,
            // saying whether that list is open (aria-expanded). Focus never
            // leaves it - the list only shows an ACTIVE option.
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                role: azul_core::a11y::AccessibilityRole::ComboBox,
                states: expanded_states(open),
                ..Default::default()
            })
            .with_callbacks(
                alloc::vec![
                    CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::Click),
                        callback: CoreCallback {
                            cb: on_combobox_toggle as usize,
                            ctx: OptionRefAny::None,
                        },
                        refany: state_ref.clone(),
                    },
                    CoreCallbackData {
                        event: EventFilter::Focus(FocusEventFilter::TextInput),
                        callback: CoreCallback {
                            cb: on_combobox_text_input as usize,
                            ctx: OptionRefAny::None,
                        },
                        refany: state_ref.clone(),
                    },
                    CoreCallbackData {
                        event: EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                        callback: CoreCallback {
                            cb: on_combobox_key_down as usize,
                            ctx: OptionRefAny::None,
                        },
                        refany: state_ref.clone(),
                    },
                    // Focus leaving the field closes its list.
                    CoreCallbackData {
                        event: EventFilter::Focus(FocusEventFilter::FocusLost),
                        callback: CoreCallback {
                            cb: on_combobox_blur as usize,
                            ctx: OptionRefAny::None,
                        },
                        refany: state_ref.clone(),
                    },
                ]
                .into(),
            )
            .with_children(DomVec::from_vec(alloc::vec![text_node, arrow]));

        // Build the option rows. Each carries a CLONE of the shared state so its
        // click handler can mutate selected/open and read the chosen label.
        let mut option_doms: Vec<Dom> = Vec::with_capacity(total.min(limit) + 2);
        for (i, option) in items.as_ref().iter().take(limit).enumerate() {
            // An option with a detail is a box of two lines - the label, then
            // the detail, smaller and quieter (it inherits the row's ink, so
            // it follows every theme and mode); without one it is the label
            // `<p>` itself, as it always was.
            let detail = details
                .as_ref()
                .get(i)
                .filter(|d| !d.as_str().is_empty())
                .cloned();
            let row = match detail {
                Some(detail) => Dom::create_div().with_children(DomVec::from_vec(alloc::vec![
                    crate::widgets::widget_p_with_text(option.clone()),
                    crate::widgets::widget_p_with_text(detail)
                        .with_css_props(CssPropertyWithConditionsVec::from_vec(quiet_line(11))),
                ])),
                None => crate::widgets::widget_p_with_text(option.clone()),
            };
            option_doms.push(
                row.with_ids_and_classes(IdOrClassVec::from_const_slice(COMBOBOX_OPTION_CLASS))
                    .with_css_props(option_style.clone())
                    // NOT a tab stop: an option is never focused - the field
                    // keeps focus and the list shows an ACTIVE option.
                    // Each option is an item within the popup list.
                    .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                        role: azul_core::a11y::AccessibilityRole::ListItem,
                        states: crate::widgets::roving::selection_states(false),
                        // The list holds a window of the options: each one says its place in all.
                        position_in_set: if capped { Some(i + 1).into() } else { None.into() },
                        ..Default::default()
                    })
                    .with_callbacks(
                        alloc::vec![CoreCallbackData {
                            event: EventFilter::Hover(HoverEventFilter::Click),
                            callback: CoreCallback {
                                cb: on_combobox_option_click as usize,
                                ctx: OptionRefAny::None,
                            },
                            refany: state_ref.clone(),
                        }]
                        .into(),
                    ),
            );
        }
        // The list's own word about its options ("Searching...", "No
        // matches"): after them, so an option's index is still its place
        // among its siblings; no option class, so the keys never make it
        // active; no click. A live region: it changes while the app looks.
        // The app's line first, then the engine's word that the list is longer than it shows.
        let more = capped.then(|| AzString::tr("azul-combobox-more-options"));
        for line in [status.into_option(), more] {
            let Some(line) = line else { continue };
            let mut style = quiet_line(12);
            style.extend(crate::widgets::themes::decl::padding(6, 10, 6, 10));
            option_doms.push(
                crate::widgets::widget_p_with_text(line)
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(COMBOBOX_STATUS_CLASS))
                    .with_css_props(CssPropertyWithConditionsVec::from_vec(style))
                    .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                        role: azul_core::a11y::AccessibilityRole::StaticText,
                        is_live_region: true,
                        ..Default::default()
                    }),
            );
        }

        // A LIST, not a panel: that role is what tells the engine this popup
        // leaves focus on the field (`transient_takes_focus`), the WAI-ARIA
        // combobox model - typing keeps editing the field while it is open.
        // Its window key handler moves the ACTIVE option on the navigation
        // keys the field's window forwards to it; the theme marker tells that
        // handler, inside the popup window (no wrapper there), which theme's
        // fill the active option wears.
        let mut list_classes: Vec<IdOrClass> = COMBOBOX_LIST_CLASS.to_vec();
        list_classes.push(crate::widgets::themes::style_kit::marker(theme));
        let list = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(list_classes))
            .with_css_props(list_style)
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                role: azul_core::a11y::AccessibilityRole::List,
                size_of_set: if capped { Some(total).into() } else { None.into() },
                ..Default::default()
            })
            .with_callbacks(
                alloc::vec![CoreCallbackData {
                    event: EventFilter::Window(WindowEventFilter::VirtualKeyDown),
                    callback: CoreCallback {
                        cb: on_combobox_list_key as usize,
                        ctx: OptionRefAny::None,
                    },
                    refany: state_ref.clone(),
                }]
                .into(),
            )
            .with_children(DomVec::from_vec(option_doms));

        // The list is a REAL OS popup anchored under the field, not an
        // absolutely-positioned sibling: an in-DOM panel is trapped in its
        // stacking context and clipped by the window, so the old one was
        // painted under later siblings and cut off at the window edge. The
        // popup dismisses itself on an outside click; `Dismissed` syncs the
        // widget's own `open` flag so the next field click still toggles
        // correctly (without it the state says "open" and the click closes
        // nothing).
        let mut transient = NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed()
                .with_anchor(TransientAnchor::Bottom)
                .with_dismiss(TransientDismiss::Outside),
        ));
        transient.add_callback(
            EventFilter::Component(ComponentEventFilter::Dismissed),
            state_ref.clone(),
            Callback::from_ptr(on_combobox_dismissed).to_core(),
        );
        let popup = Dom::create_from_data(transient).with_child(list);

        let mut classes: Vec<IdOrClass> = COMBOBOX_WRAPPER_CLASS.to_vec();
        classes.push(crate::widgets::themes::style_kit::marker(theme));
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(classes))
            .with_css_props(wrapper_style)
            // The state on the root, where the combobox IS: a form reads its
            // value (the field's text, typed or picked) there.
            .with_dataset(Some(state_ref).into())
            // children: [field, popup] — the popup (holding the list) is the
            // field's next sibling, so `get_next_sibling(field)` still names it.
            .with_children(DomVec::from_vec(alloc::vec![field, popup]))
    }
}

impl Default for ComboBox {
    fn default() -> Self {
        Self::create()
    }
}

/// Field click handler. The hit node is the field; its next sibling is the
/// `<transient-window>` holding the list. Flips `open` and opens/closes that
/// popup WINDOW (it used to toggle `display` on an in-DOM panel, which could
/// never escape its stacking context).
extern "C" fn on_combobox_toggle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let field = info.get_hit_node();
    let Some(popup) = info.get_next_sibling(field) else {
        return Update::DoNothing;
    };
    // The ENGINE knows whether the popup is open: its latch survives the
    // app's rebuilds, the payload's flag does not (a rebuilt combobox starts
    // "closed" over a list that is still showing).
    let engine_open = info.is_transient_window_open(popup);

    let now_open = {
        let Some(mut combo) = data.downcast_mut::<ComboBoxStateWrapper>() else {
            return Update::DoNothing;
        };
        combo.inner.open = !(combo.inner.open || engine_open);
        combo.inner.open
    };

    show_list(&mut info, field, popup, now_open);

    Update::DoNothing
}

/// Opens or closes the field's list - its popup WINDOW (`popup`, the
/// field's next sibling) - and the field says so. The one place a field
/// handler shows or hides the list: a click, Down / Up, Tab, a blur.
fn show_list(
    info: &mut CallbackInfo,
    field: azul_core::dom::DomNodeId,
    popup: azul_core::dom::DomNodeId,
    open: bool,
) {
    info.set_transient_window_open(popup, open);
    announce_expanded(info, field, open);
}

/// Closes the field's list if it is open - what a blur and Tab do
/// (WAI-ARIA combobox): `open` cleared, the popup window closed, the field
/// says Collapsed. The field's text stays the value. `false`, and nothing
/// written, when the list is closed already or the state is not a
/// combobox's.
fn close_list(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    field: azul_core::dom::DomNodeId,
) -> bool {
    let Some(popup) = info.get_next_sibling(field) else {
        return false;
    };
    {
        let Some(mut combo) = data.downcast_mut::<ComboBoxStateWrapper>() else {
            return false;
        };
        if !combo.inner.open {
            return false;
        }
        combo.inner.open = false;
    }
    show_list(info, field, popup, false);
    true
}

/// The field lost focus - Tab, Shift+Tab, a click elsewhere: its list
/// closes (WAI-ARIA combobox). A pick is not lost to this: an option is
/// never focused and the list popup is never the key window, so a click on
/// an option does not blur the field.
extern "C" fn on_combobox_blur(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let field = info.get_hit_node();
    close_list(&mut data, &mut info, field);
    Update::DoNothing
}

/// The field's accessibility states: its list open or closed
/// (aria-expanded).
fn expanded_states(open: bool) -> azul_core::a11y::AccessibilityStateVec {
    use azul_core::a11y::AccessibilityState::{Collapsed, Expanded};

    azul_core::a11y::AccessibilityStateVec::from_vec(alloc::vec![if open {
        Expanded
    } else {
        Collapsed
    }])
}

/// The field says, live, whether its list is open - opening and closing the
/// list rebuilds nothing, so the state published at build time would go
/// stale.
fn announce_expanded(info: &mut CallbackInfo, field: azul_core::dom::DomNodeId, open: bool) {
    info.set_accessibility_state(field, expanded_states(open));
}

/// The popup dismissed itself (outside click / Escape / an option was picked
/// INSIDE the popup window). Clear `open` so the widget's flag matches reality —
/// otherwise the next field click would "toggle off" an already-closed list and
/// the user would have to click twice.
///
/// This runs in the PARENT window (the `Dismissed` lifecycle event targets the
/// `<transient-window>` node in the parent dom), so it is the one place a
/// selection made inside the popup WINDOW can reach the parent's field node:
/// [`on_combobox_option_click`] wrote the chosen label into the shared state but
/// could not address the field from the popup's dom — apply it here. For a plain
/// outside-click dismissal the state text is whatever the field already shows,
/// so the write is a no-op (and an empty text is skipped so a never-touched
/// field keeps its placeholder).
extern "C" fn on_combobox_dismissed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let text = {
        let Some(mut combo) = data.downcast_mut::<ComboBoxStateWrapper>() else {
            return Update::DoNothing;
        };
        combo.inner.open = false;
        let text = combo.inner.text.clone();
        if text.as_str().is_empty() {
            None
        } else {
            Some(text)
        }
    };

    // The list closed: the field says so (popup -> wrapper -> field).
    let field = info
        .get_parent(info.get_hit_node())
        .and_then(|wrapper| info.get_first_child(wrapper));
    if let Some(field) = field {
        announce_expanded(&mut info, field, false);
    }

    // popup (= the event's target, the <transient-window> node) -> wrapper ->
    // field -> label <p> -> text leaf, all in the parent dom.
    if let Some(text) = text {
        let popup = info.get_hit_node();
        if let Some(wrapper) = info.get_parent(popup) {
            if let Some(field) = info.get_first_child(wrapper) {
                if let Some(text_box) = info.get_first_child(field) {
                    if let Some(text_node) = info.get_first_child(text_box) {
                        info.change_node_text(text_node, text);
                    }
                }
            }
        }
    }
    Update::DoNothing
}

/// Field text-input handler - appends the typed character(s) to the editable
/// field text (mirroring `text_input`). Does NOT re-filter the list (see the
/// module-level type-to-filter `TODO2`).
extern "C" fn on_combobox_text_input(data: RefAny, info: CallbackInfo) -> Update {
    on_combobox_text_input_inner(data, info).unwrap_or(Update::DoNothing)
}

fn on_combobox_text_input_inner(mut data: RefAny, mut info: CallbackInfo) -> Option<Update> {
    let field = info.get_hit_node();
    // field -> label `<p>` -> bare text leaf: the label convention keeps the
    // styling on the block box, so the re-textable node is one level deeper.
    let text_node = info.get_first_child(info.get_first_child(field)?)?;

    let changeset = info.get_text_changeset()?;
    let inserted_text = changeset.inserted_text.as_str().to_string();
    if inserted_text.is_empty() {
        return None;
    }

    let (new_text, open_now) = {
        let mut combo = data.downcast_mut::<ComboBoxStateWrapper>()?;
        let mut s: String = combo.inner.text.as_str().into();
        s.push_str(&inserted_text);
        combo.inner.text = s.clone().into();
        // Typing clears the list's active option (WAI-ARIA combobox).
        combo.active_option_cleared = true;
        // Suggestions as you type: the closed list opens.
        let open_now = combo.open_on_type && !combo.inner.open;
        if open_now {
            combo.inner.open = true;
        }
        (s, open_now)
    };

    info.change_node_text(text_node, new_text.into());
    if open_now {
        if let Some(popup) = info.get_next_sibling(field) {
            show_list(&mut info, field, popup, true);
        }
    }
    Some(report_typed_text(&mut data, info))
}

/// Field key-down handler - implements backspace deletion (mirroring
/// `text_input`), opens the list on Down / Up and closes it on Tab.
extern "C" fn on_combobox_key_down(data: RefAny, info: CallbackInfo) -> Update {
    on_combobox_key_down_inner(data, info).unwrap_or(Update::DoNothing)
}

fn on_combobox_key_down_inner(mut data: RefAny, mut info: CallbackInfo) -> Option<Update> {
    let field = info.get_hit_node();
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    // Tab (and Shift+Tab) closes the list - the blur that follows closes
    // it too, but the field may be the window's only stop, and then no blur
    // follows. The key stays Tab: not consumed, focus moves on.
    if key == Some(VirtualKeyCode::Tab) {
        return close_list(&mut data, &mut info, field).then_some(Update::DoNothing);
    }
    if let Some(update) = open_list_from_the_keyboard(&mut data, &mut info, field) {
        return Some(update);
    }
    // field -> label `<p>` -> bare text leaf (see `on_combobox_text_input_inner`).
    let text_node = info.get_first_child(info.get_first_child(field)?)?;

    if key? != VirtualKeyCode::Back {
        return None;
    }

    let new_text = {
        let mut combo = data.downcast_mut::<ComboBoxStateWrapper>()?;
        let mut s: String = combo.inner.text.as_str().into();
        s.pop();
        combo.inner.text = s.clone().into();
        // Deleting is typing: it clears the list's active option too.
        combo.active_option_cleared = true;
        s
    };

    info.change_node_text(text_node, new_text.into());
    Some(report_typed_text(&mut data, info))
}

/// The user typed into the field: hand the app its new text through
/// `on_text_input` - the typed text is the value, picked or not. Taken out of
/// the state before it runs, so a hook that reads the combobox finds it free.
/// Its `Update`, or `DoNothing` without a hook.
fn report_typed_text(data: &mut RefAny, info: CallbackInfo) -> Update {
    let (hook, state) = match data.downcast_ref::<ComboBoxStateWrapper>() {
        Some(combo) => (combo.on_text_input.clone(), combo.inner.clone()),
        None => return Update::DoNothing,
    };
    match hook.as_ref() {
        Some(ComboBoxOnTextInput { callback, refany }) => {
            callback.invoke(refany.clone(), info, state)
        }
        None => Update::DoNothing,
    }
}

/// Down or Up on the field while its list is CLOSED opens it (WAI-ARIA
/// combobox; Alt+Down is the classic spelling, so Alt is allowed). While the
/// list is open its navigation keys are the list's - the field's window
/// forwards them (`parent_key_route` in the shell) - and one that still
/// reaches the field (before the list has a window) is only kept from
/// walking focus off the field. `None`: not a key of the list's; the field's
/// other keys go on as before.
fn open_list_from_the_keyboard(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    field: azul_core::dom::DomNodeId,
) -> Option<Update> {
    use azul_core::window::VirtualKeyCode as K;

    let key = {
        let ks = info.get_current_keyboard_state();
        if ks.ctrl_down() || ks.super_down() || ks.shift_down() {
            return None;
        }
        ks.current_virtual_keycode.into_option()?
    };
    let open = data.downcast_ref::<ComboBoxStateWrapper>()?.inner.open;
    match key {
        K::Down | K::Up if !open => {
            let popup = info.get_next_sibling(field)?;
            data.downcast_mut::<ComboBoxStateWrapper>()?.inner.open = true;
            show_list(info, field, popup, true);
            info.prevent_default();
            Some(Update::DoNothing)
        }
        K::Down | K::Up | K::Home | K::End | K::PageUp | K::PageDown if open => {
            info.prevent_default();
            Some(Update::DoNothing)
        }
        _ => None,
    }
}

/// The list's key handler. It runs in the POPUP window, on the navigation
/// keys the field's window forwards to it: the field keeps focus (WAI-ARIA
/// combobox, `aria-activedescendant`), the list only moves its ACTIVE
/// option. Down / Up step to the next / previous option (the first / the
/// last when none is active), Home / `PageUp` and End / `PageDown` jump to the
/// ends, holding there. Enter picks the active option exactly as a click on
/// it would; with none active it just closes the list. Every other key, and
/// every key held with Alt, Ctrl, Cmd or Shift, is left alone.
///
/// The list node exists in the PARENT's dom too (a popup is the parent's
/// extracted subtree), where a window key handler hears every key the parent
/// gets; only the popup window's copy - the list right under the window's
/// root - acts.
///
/// Typing into the field since the active option was shown clears it
/// (`ComboBoxStateWrapper::active_option_cleared`): the list then acts as
/// with no option active - Enter keeps the typed text, Down starts at the
/// first option.
extern "C" fn on_combobox_list_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::VirtualKeyCode as K;

    use crate::widgets::roving::{self, Step};

    let Some(key) = roving::plain_key(&info.get_current_keyboard_state()) else {
        return Update::DoNothing;
    };
    let step = match key {
        K::Down => Some(Step::Next),
        K::Up => Some(Step::Previous),
        K::Home | K::PageUp => Some(Step::First),
        K::End | K::PageDown => Some(Step::Last),
        K::Return | K::NumpadEnter => None,
        _ => return Update::DoNothing,
    };
    let list = info.get_hit_node();
    let Some(popup) = info.get_parent(list) else {
        return Update::DoNothing;
    };
    if info.get_parent(popup).is_some() {
        // The parent's copy of the list, not the popup window's.
        return Update::DoNothing;
    }
    let options = roving::items_of(&info, list, COMBOBOX_OPTION_CLASS_NAME);
    let cleared = data
        .downcast_ref::<ComboBoxStateWrapper>()
        .is_some_and(|combo| combo.active_option_cleared);
    let active = if cleared {
        None
    } else {
        options
            .iter()
            .position(|o| roving::has_class(&info, *o, COMBOBOX_OPTION_ACTIVE_CLASS_NAME))
    };
    info.prevent_default();

    let Some(step) = step else {
        // Enter: the active option is picked like a click on it; with none
        // active the list just closes (the field keeps what was typed).
        return if let Some(a) = active { pick_option(data, info, options[a]) } else {
            info.set_transient_window_open(popup, false);
            Update::DoNothing
        };
    };
    let target = match (active, step) {
        (None, Step::Next | Step::First) => (!options.is_empty()).then_some(0),
        (None, Step::Previous | Step::Last) => options.len().checked_sub(1),
        (Some(a), step) => roving::step_target(a, options.len(), step, false),
    };
    let Some(target) = target.filter(|t| Some(*t) != active) else {
        return Update::DoNothing;
    };
    // An option is active again: it counts until the next typing.
    if let Some(mut combo) = data.downcast_mut::<ComboBoxStateWrapper>() {
        combo.active_option_cleared = false;
    }
    show_active_option(&mut info, list, &options, target);
    Update::DoNothing
}

/// Makes `options[active]` the list's ACTIVE option: it gets the marker class
/// (how the next key finds it again), the theme's option-hover fill and the
/// `Selected` state; every other option loses all three. The fill is the
/// theme the list was built in (its marker class) in the mode the window
/// renders in - these writes are plain overrides and beat the dark twins.
fn show_active_option(
    info: &mut CallbackInfo,
    list: azul_core::dom::DomNodeId,
    options: &[azul_core::dom::DomNodeId],
    active: usize,
) {
    use crate::widgets::themes::{decl, flat, flora, style_kit};

    let theme = style_kit::theme_of_classes(info.get_node_classes(list).as_ref());
    // THE mode decision (`get_resolved_mode`: the AZ_MODE pin, the app's
    // mode, the window's own) - the widgets' `window_is_dark` twins are gone.
    let mode = usize::from(info.get_resolved_mode() == azul_core::window::DarkLightMode::Dark);
    let fill = match theme {
        UiTheme::Flat => flat::COMBOBOX_ACTIVE_OPTION[mode],
        UiTheme::Flora => flora::COMBOBOX_ACTIVE_OPTION[mode],
    };
    for (i, option) in options.iter().enumerate() {
        let Some(node) = option.node.into_crate_internal() else {
            continue;
        };
        let is_active = i == active;
        let mut classes: Vec<IdOrClass> = COMBOBOX_OPTION_CLASS.to_vec();
        if is_active {
            classes.push(Class(AzString::from_const_str(
                COMBOBOX_OPTION_ACTIVE_CLASS_NAME,
            )));
        }
        info.set_node_ids_and_classes(option.dom, node, IdOrClassVec::from_vec(classes));
        info.set_css_property(
            *option,
            decl::fill(if is_active { fill } else { ColorU::TRANSPARENT }),
        );
    }
    crate::widgets::roving::announce_selected(info, options, active);
}

/// Option click handler. The hit node is the clicked option's `<p>`; its index is
/// the number of previous siblings. Fills the field with the option's label, sets
/// `selected`, closes the list, and invokes the optional user callback.
///
/// RUNS IN TWO DIFFERENT DOMS. The options list lives in a `<transient-window>`,
/// so on a device this callback fires inside the POPUP's own window, whose DOM is
/// the extracted subtree: `root div (the former transient node) > list > options`.
/// The wrapper / field / label ancestors DO NOT EXIST there — the old
/// walk-all-the-way-up version bailed out at `get_parent(popup) == None` and a
/// click on an option did nothing at all. In a harness (or an inline-docked
/// panel) the same callback runs against the PARENT dom, where the full chain
/// exists. Every step below therefore works from the two ancestors both doms
/// share (list, and the node above it), does the state + `on_select` work first,
/// and treats the field re-text as best-effort:
///
///   * parent dom: `popup` is the `<transient-window>` node — closing it releases the engine's
///     forced-open latch, and the field text is written directly;
///   * popup dom: `popup` is the popup's ROOT — `set_transient_window_open(false)` on it is
///     recognised by the shell as "this popup dismisses itself" (it posts `dismissed` to the
///     parent's mailbox and closes the window), and the parent applies the field text in its
///     `Dismissed` handler, where the parent's field node is addressable
///     ([`on_combobox_dismissed`]).
extern "C" fn on_combobox_option_click(data: RefAny, info: CallbackInfo) -> Update {
    let option = info.get_hit_node();
    pick_option(data, info, option)
}

/// Picks `option`: a click on it ([`on_combobox_option_click`], whose doc
/// says what this does in which dom) or Enter on the list's ACTIVE option
/// ([`on_combobox_list_key`]).
fn pick_option(
    mut data: RefAny,
    mut info: CallbackInfo,
    option: azul_core::dom::DomNodeId,
) -> Update {
    // index = number of previous siblings.
    let mut index = 0usize;
    let mut cursor = option;
    while let Some(prev) = info.get_previous_sibling(cursor) {
        index += 1;
        cursor = prev;
    }

    // option -> list -> popup. Both exist in the parent dom (popup = the
    // `<transient-window>` node) AND in the popup window's dom (popup = root).
    let Some(list) = info.get_parent(option) else {
        return Update::DoNothing;
    };
    let Some(popup) = info.get_parent(list) else {
        return Update::DoNothing;
    };

    // State + user callback BEFORE any DOM write, so an `items.get(index)` miss
    // still aborts without a partial write.
    let (label, result) = {
        let Some(mut combo) = data.downcast_mut::<ComboBoxStateWrapper>() else {
            return Update::DoNothing;
        };
        let Some(label) = combo.items.as_ref().get(index).cloned() else {
            return Update::DoNothing;
        };
        combo.inner.selected = index;
        combo.inner.text = label.clone();
        combo.inner.open = false;
        let inner = combo.inner.clone();
        let combo = &mut *combo;
        let result = match combo.on_select.as_mut() {
            Some(ComboBoxOnSelect { callback, refany }) => {
                callback.invoke(refany.clone(), info, inner)
            }
            None => Update::DoNothing,
        };
        (label, result)
    };

    // Close the popup WINDOW (or, inside it, dismiss ourselves — see above).
    info.set_transient_window_open(popup, false);

    // Fill the field with the chosen label — only reachable from the parent dom.
    // Inside the popup this walk stops at `get_parent(root) == None` and the
    // parent's `Dismissed` handler writes the text instead.
    if let Some(wrapper) = info.get_parent(popup) {
        if let Some(field) = info.get_first_child(wrapper) {
            if let Some(text_box) = info.get_first_child(field) {
                if let Some(text_node) = info.get_first_child(text_box) {
                    info.change_node_text(text_node, label);
                }
            }
        }
    }

    result
}

impl From<ComboBox> for Dom {
    fn from(c: ComboBox) -> Self {
        c.dom()
    }
}

#[cfg(all(test, feature = "std"))]
#[allow(clippy::too_many_lines)]
// `redundant_closure`: NOT redundant here. `run()` takes
// `impl FnOnce(RefAny, CallbackInfo) -> R`; `CallbackInfo` carries an elided
// lifetime, so the bound is higher-ranked (`for<'a> FnOnce(_, CallbackInfo<'a>)`).
// The handlers are `extern "C" fn` items, which do NOT satisfy a higher-ranked
// `FnOnce` bound — passing one bare fails to compile with E0277. The `|r, ci| f(r, ci)`
// wrapper is what makes the coercion happen and must stay.
#[allow(clippy::redundant_closure)]
mod autotest_generated {
    use std::{
        cell::{Cell, RefCell},
        collections::{BTreeMap, HashMap},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, DomNodeId, NodeId, NodeType, WindowEventFilter},
        geom::{LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle},
    };
    use azul_css::system::SystemStyle;
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        managers::text_input::PendingTextEdit,
        solver3::{display_list::DisplayList, layout_tree::LayoutTree},
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Fixtures / helpers
    // ------------------------------------------------------------------

    /// A `StringVec` of options from string literals.
    fn sv(items: &[&str]) -> StringVec {
        StringVec::from_vec(items.iter().map(|s| AzString::from(*s)).collect())
    }

    /// True if `node` carries the CSS class `name`.
    fn has_class(node: &Dom, name: &str) -> bool {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, Class(s) if s.as_str() == name))
    }

    /// The text of a text node, looking through the `<p>` block wrapper the
    /// label convention mandates (`p > text`).
    fn text_of(node: &Dom) -> Option<&str> {
        match node.root.get_node_type() {
            NodeType::Text(s) => Some(s.as_ref().as_str()),
            NodeType::P => match node.children.as_ref() {
                [only] => match only.root.get_node_type() {
                    NodeType::Text(s) => Some(s.as_ref().as_str()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }
    }

    /// The icon name of a `NodeType::Icon` node.
    fn icon_of(node: &Dom) -> Option<&str> {
        match node.root.get_node_type() {
            NodeType::Icon(s) => Some(s.as_ref().as_str()),
            _ => None,
        }
    }

    /// The `display` value in a node's *inline* style, if it sets one.
    fn inline_display(node: &Dom) -> Option<LayoutDisplay> {
        node.root
            .style
            .iter_inline_properties()
            .find_map(|(p, _)| match p {
                CssProperty::Display(v) => v.get_property().copied(),
                _ => None,
            })
    }

    /// The `display` declared in a built style vec.
    fn display_of(props: &CssPropertyWithConditionsVec) -> Option<LayoutDisplay> {
        props.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::Display(v) => v.get_property().copied(),
            _ => None,
        })
    }

    /// The `position` declared in a built style vec.
    fn position_of(props: &CssPropertyWithConditionsVec) -> Option<LayoutPosition> {
        props.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::Position(v) => v.get_property().copied(),
            _ => None,
        })
    }

    /// `(field, list)` of a rendered combobox DOM.
    /// `(field, list)`, descending THROUGH the `<transient-window>`.
    ///
    /// A combobox is `[field, <transient-window> > list]`: the options list is a
    /// real OS popup, not an absolutely-positioned sibling, so the list is the
    /// popup's only child rather than the wrapper's second child.
    fn parts(dom: &Dom) -> (&Dom, &Dom) {
        let children = dom.children.as_ref();
        assert_eq!(
            children.len(),
            2,
            "a combobox is exactly [field, <transient-window>]"
        );
        let popup = &children[1];
        assert!(
            matches!(popup.root.get_node_type(), NodeType::TransientWindow(_)),
            "the list must live in a <transient-window> so it can escape the parent's stacking \
             context and the window bounds",
        );
        let popup_children = popup.children.as_ref();
        assert_eq!(
            popup_children.len(),
            1,
            "the popup holds exactly the options list"
        );
        (&children[0], &popup_children[0])
    }

    /// The `<transient-window>` node itself (the wrapper's second child).
    fn popup_of(dom: &Dom) -> &Dom {
        &dom.children.as_ref()[1]
    }

    /// Flattened indices of every node carrying `class`, in tree order. Used
    /// instead of hard-coded indices so the tests do not encode the DOM
    /// flattening order.
    fn nodes_with_class(styled: &StyledDom, class: &str) -> Vec<usize> {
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
            .map(|(i, _)| i)
            .collect()
    }

    /// A styled `ComboBox::new(items).dom()` plus the flattened index of every
    /// node the handlers navigate to.
    struct Fixture {
        styled: StyledDom,
        wrapper: usize,
        field: usize,
        text: usize,
        /// The `<transient-window>` node — what the handlers open/close.
        popup: usize,
        list: usize,
        options: Vec<usize>,
    }

    fn fixture(items: &[&str]) -> Fixture {
        let styled = StyledDom::create_from_dom(ComboBox::new(sv(items)).dom());

        fn one(styled: &StyledDom, class: &str) -> usize {
            let found = nodes_with_class(styled, class);
            assert_eq!(found.len(), 1, "expected exactly one `{class}` node");
            found[0]
        }

        let wrapper = one(&styled, "__azul-native-combobox");
        let field = one(&styled, "__azul-native-combobox-input");
        // The class sits on the label `<p>`; the node the handlers re-text is
        // the bare text leaf inside it, which pre-order flattening puts next.
        let text_box = one(&styled, "__azul-native-combobox-text");
        let text = text_box + 1;
        assert!(
            matches!(
                styled.node_data.as_ref()[text].get_node_type(),
                NodeType::Text(_)
            ),
            "the combobox field label must be `p > text`"
        );
        let list = one(&styled, "__azul-native-combobox-list");
        // The popup is the list's PARENT: pre-order flattening puts the
        // `<transient-window>` immediately before the list it wraps.
        let popup = list - 1;
        assert!(
            matches!(
                styled.node_data.as_ref()[popup].get_node_type(),
                NodeType::TransientWindow(_)
            ),
            "the options list must be wrapped in a <transient-window>",
        );
        let options = nodes_with_class(&styled, "__azul-native-combobox-option");
        assert_eq!(options.len(), items.len());

        Fixture {
            styled,
            wrapper,
            field,
            text,
            popup,
            list,
            options,
        }
    }

    /// A `DomNodeId` in the root DOM pointing at flattened node `idx`.
    fn node(idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    /// A `DomLayoutResult` with an *empty* layout tree: these handlers only walk
    /// `styled_dom.node_hierarchy`, so no real layout (and no font) is needed.
    fn layout_result(styled_dom: StyledDom) -> DomLayoutResult {
        DomLayoutResult {
            styled_dom,
            layout_tree: LayoutTree {
                nodes: Vec::new(),
                warm: Vec::new(),
                cold: Vec::new(),
                root: 0,
                dom_to_layout: Default::default(),
                children_arena: Vec::new(),
                children_offsets: Vec::new(),
                subtree_needs_intrinsic: Vec::new(),
            }.into(),
            calculated_positions: Vec::new(),
            viewport: LogicalRect::zero(),
            display_list: Arc::new(DisplayList::default()),
            scroll_ids: HashMap::new(),
            scroll_id_to_node_id: HashMap::new(),
        }
    }

    /// Everything the combobox handlers read out of the window: the styled DOM
    /// they navigate, the pending text changeset, and the pressed key.
    #[derive(Default)]
    struct Env {
        styled: Option<StyledDom>,
        changeset: Option<PendingTextEdit>,
        keycode: Option<VirtualKeyCode>,
        /// `<transient-window>` nodes the ENGINE holds open (a
        /// `set_transient_window_open(true)` that survived a rebuild).
        forced_open: Vec<usize>,
    }

    /// Invokes `call` against a `LayoutWindow` built from `env`, with `hit` as the
    /// hit node. Returns the handler's value plus every recorded `CallbackChange`.
    fn run<R>(
        env: Env,
        hit: usize,
        data: RefAny,
        call: impl FnOnce(RefAny, CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        if let Some(sd) = env.styled {
            layout_window
                .layout_results
                .insert(DomId::ROOT_ID, layout_result(sd));
        }
        if let Some(changeset) = env.changeset {
            layout_window.text_input_manager.set_changeset(changeset);
        }
        for popup in env.forced_open {
            let _ = layout_window
                .transient_windows
                .set_forced_open(NodeId::new(popup), true);
        }

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let mut current_window_state = FullWindowState::default();
        current_window_state.keyboard_state.current_virtual_keycode = env.keycode.into();
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let info = CallbackInfo::new(
            &ref_data,
            &changes,
            node(hit),
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let out = call(data, info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (out, recorded)
    }

    /// Every `display` write in the change log, as `(node index, display)`.
    /// Every `SetTransientWindowOpen` a handler pushed, as `(node, open)`.
    /// The open/close of the options list travels this way now — it used to be
    /// a `display` write on an in-DOM panel (see `display_writes`).
    fn transient_writes(changes: &[CallbackChange]) -> Vec<(usize, bool)> {
        changes
            .iter()
            .filter_map(|change| match change {
                CallbackChange::SetTransientWindowOpen { node, open } => {
                    Some((node.node.into_crate_internal()?.index(), *open))
                }
                _ => None,
            })
            .collect()
    }

    #[allow(dead_code)]
    fn display_writes(changes: &[CallbackChange]) -> Vec<(usize, LayoutDisplay)> {
        let mut out = Vec::new();
        for change in changes {
            if let CallbackChange::ChangeNodeCssProperties {
                node_id,
                properties,
                ..
            } = change
            {
                for p in properties.as_ref() {
                    if let CssProperty::Display(v) = p {
                        if let Some(d) = v.get_property() {
                            out.push((node_id.index(), *d));
                        }
                    }
                }
            }
        }
        out
    }

    /// Every text write in the change log, as `(node index, new text)`.
    fn text_writes(changes: &[CallbackChange]) -> Vec<(usize, String)> {
        changes
            .iter()
            .filter_map(|change| match change {
                CallbackChange::ChangeNodeText { node_id, text } => Some((
                    node_id
                        .node
                        .into_crate_internal()
                        .expect("a text write always targets a real node")
                        .index(),
                    text.as_str().to_string(),
                )),
                _ => None,
            })
            .collect()
    }

    /// A `ComboBoxStateWrapper` payload with no user callback.
    fn state(items: &[&str], text: &str, open: bool, selected: usize) -> RefAny {
        RefAny::new(ComboBoxStateWrapper {
            inner: ComboBoxState {
                open,
                selected,
                text: AzString::from(text),
            },
            items: sv(items),
            on_select: None.into(),
            ..ComboBoxStateWrapper::default()
        })
    }

    /// Reads the (still shared) `ComboBoxState` back out of a payload.
    fn inner_of(data: &mut RefAny) -> ComboBoxState {
        data.downcast_ref::<ComboBoxStateWrapper>()
            .expect("payload must still be a ComboBoxStateWrapper")
            .inner
            .clone()
    }

    fn on_select_cb(f: ComboBoxOnSelectCallbackType) -> ComboBoxOnSelectCallback {
        f.into()
    }

    /// Records every `ComboBoxState` a user `on_select` was handed.
    struct SelectLog {
        calls: Vec<ComboBoxState>,
    }

    extern "C" fn record_select(mut data: RefAny, _: CallbackInfo, s: ComboBoxState) -> Update {
        if let Some(mut log) = data.downcast_mut::<SelectLog>() {
            log.calls.push(s);
        }
        Update::RefreshDom
    }

    extern "C" fn select_do_nothing(_: RefAny, _: CallbackInfo, _: ComboBoxState) -> Update {
        Update::DoNothing
    }

    thread_local! {
        /// A clone of the shared state handle, smuggled into `probe_reborrow`
        /// without building a self-referential `RefAny` cycle.
        static SHARED_ALIAS: RefCell<Option<RefAny>> = const { RefCell::new(None) };
        /// `Some(true)` once `probe_reborrow` has seen the re-borrow refused.
        static REBORROW_REFUSED: Cell<Option<bool>> = const { Cell::new(None) };
    }

    extern "C" fn probe_reborrow(_: RefAny, _: CallbackInfo, _: ComboBoxState) -> Update {
        let refused = SHARED_ALIAS.with(|alias| {
            alias
                .borrow_mut()
                .as_mut()
                .expect("alias installed by the test")
                .downcast_mut::<ComboBoxStateWrapper>()
                .is_none()
        });
        REBORROW_REFUSED.with(|c| c.set(Some(refused)));
        Update::DoNothing
    }

    // ------------------------------------------------------------------
    // build_list_style
    // ------------------------------------------------------------------

    /// The panel is ALWAYS visible and ALWAYS in normal flow.
    ///
    /// The list now lives inside a `<transient-window>` — a real OS popup — so
    /// the WINDOW opens and closes, not a `display` property, and the panel is
    /// laid out at its own window's origin rather than absolutely-positioned in
    /// the parent DOM. These replace four tests that asserted the opposite
    /// (display flips with `open`, `position: absolute` in both states); that
    /// design is exactly what made the list collide with later siblings and
    /// clip at the window edge, which is the bug this widget was changed to fix.
    #[test]
    fn build_list_style_is_open_state_independent() {
        let closed = build_list_style(false);
        let open = build_list_style(true);
        assert_eq!(
            closed, open,
            "the popup WINDOW carries the open/closed state; the panel style must not",
        );
    }

    #[test]
    fn build_list_style_is_always_displayed_and_never_absolutely_positioned() {
        for open in [false, true] {
            let props = build_list_style(open);
            assert_eq!(
                display_of(&props),
                Some(LayoutDisplay::Block),
                "open={open}: the panel fills its popup window and is always shown",
            );
            assert_ne!(
                position_of(&props),
                Some(LayoutPosition::Absolute),
                "open={open}: absolute positioning belonged to the old in-DOM panel; inside a \
                 popup window it would offset the list away from the window origin",
            );
        }
    }

    #[test]
    fn build_list_style_is_deterministic_and_unshared() {
        // Two calls must be equal, and neither may alias the other (it
        // allocates a fresh vec every call).
        assert_eq!(build_list_style(true), build_list_style(true));
        assert_eq!(build_list_style(false), build_list_style(false));
    }

    // ------------------------------------------------------------------
    // ComboBox::new / create / Default
    // ------------------------------------------------------------------

    #[test]
    fn new_stores_items_and_starts_at_documented_defaults() {
        let combo = ComboBox::new(sv(&["a", "b", "c"]));

        assert_eq!(combo.combo_state.items.as_ref().len(), 3);
        assert_eq!(combo.combo_state.items.as_ref()[2].as_str(), "c");
        assert_eq!(combo.combo_state.inner, ComboBoxState::default());
        assert!(!combo.combo_state.inner.open, "the list starts closed");
        assert_eq!(combo.combo_state.inner.selected, 0);
        assert!(combo.combo_state.inner.text.as_str().is_empty());
        assert!(combo.placeholder.as_str().is_empty());
        assert!(
            combo.combo_state.on_select.is_none(),
            "ComboBox::new sets no callback"
        );
    }

    #[test]
    fn new_survives_extreme_item_lists() {
        let long = "ab".repeat(50_000);
        let cases: Vec<Vec<AzString>> = alloc::vec![
            Vec::new(),
            alloc::vec![AzString::from("")],
            alloc::vec![AzString::from("a\0b"), AzString::from("")],
            alloc::vec![AzString::from("👨‍👩‍👧‍👦 e\u{0301}\u{0327} مرحبا שלום 🇩🇪")],
            alloc::vec![AzString::from("\u{feff}\u{202e}rtl-override")],
            alloc::vec![AzString::from(long.as_str())],
        ];

        for items in cases {
            let combo = ComboBox::new(StringVec::from_vec(items.clone()));
            assert_eq!(combo.combo_state.items.as_ref(), items.as_slice());

            // ...and every option survives the trip through the DOM as the input rule reads
            // it (the NUL is U+FFFD there, as in every text; nothing else changes)
            let dom = combo.dom();
            let (_, list) = parts(&dom);
            assert_eq!(list.children.as_ref().len(), items.len());
            for (i, item) in items.iter().enumerate() {
                assert_eq!(
                    text_of(&list.children.as_ref()[i]),
                    Some(&*azul_css::input_chars::normalize_input_text(item.as_str()))
                );
            }
        }
    }

    #[test]
    fn new_handles_many_duplicate_items() {
        // Duplicates are legal: selection is by index, not by label.
        let items = sv(&["same"; 512]);
        let combo = ComboBox::new(items);
        assert_eq!(combo.combo_state.items.as_ref().len(), 512);

        let dom = combo.dom();
        let (_, list) = parts(&dom);
        assert_eq!(list.children.as_ref().len(), 512);
    }

    #[test]
    fn create_is_empty_and_equals_default() {
        let combo = ComboBox::create();
        assert!(combo.combo_state.items.as_ref().is_empty());
        assert!(combo.combo_state.on_select.is_none());
        assert_eq!(combo.combo_state.inner, ComboBoxState::default());
        assert_eq!(combo, ComboBox::default());
        // repeated calls are independent, equal values
        assert_eq!(ComboBox::create(), ComboBox::create());
    }

    // ------------------------------------------------------------------
    // set_selected / with_selected  (numeric)
    // ------------------------------------------------------------------

    #[test]
    fn set_selected_stores_every_index_verbatim() {
        // The setter is documented as a plain store: no clamping to items.len(),
        // no saturation, no wrap — assert exactly that at both ends of usize.
        for value in [0usize, 1, 2, usize::MAX - 1, usize::MAX] {
            let mut combo = ComboBox::new(sv(&["a", "b"]));
            combo.set_selected(value);
            assert_eq!(combo.combo_state.inner.selected, value);
            // nothing else moved
            assert!(!combo.combo_state.inner.open);
            assert!(combo.combo_state.inner.text.as_str().is_empty());
            assert_eq!(combo.combo_state.items.as_ref().len(), 2);
        }
    }

    #[test]
    fn set_selected_last_write_wins() {
        let mut combo = ComboBox::create();
        combo.set_selected(usize::MAX);
        combo.set_selected(0);
        assert_eq!(combo.combo_state.inner.selected, 0);
        combo.set_selected(7);
        combo.set_selected(7);
        assert_eq!(combo.combo_state.inner.selected, 7, "idempotent re-set");
    }

    #[test]
    fn with_selected_matches_set_selected() {
        for value in [0usize, 3, usize::MAX] {
            let built = ComboBox::new(sv(&["a"])).with_selected(value);
            let mut mutated = ComboBox::new(sv(&["a"]));
            mutated.set_selected(value);
            assert_eq!(built, mutated);
        }
    }

    #[test]
    fn out_of_range_selected_still_renders_without_panicking() {
        // `dom()` never indexes `items` by `selected`, so an out-of-range index
        // (including usize::MAX on an EMPTY item list) must render fine.
        for (items, selected) in [
            (alloc::vec![], usize::MAX),
            (alloc::vec!["a"], 99),
            (alloc::vec!["a", "b"], usize::MAX - 1),
        ] {
            let combo = ComboBox::new(sv(&items)).with_selected(selected);
            assert_eq!(combo.combo_state.inner.selected, selected);
            let dom = combo.dom();
            let (_, list) = parts(&dom);
            assert_eq!(list.children.as_ref().len(), items.len());
        }
    }

    // ------------------------------------------------------------------
    // set_text / with_text
    // ------------------------------------------------------------------

    #[test]
    fn set_text_stores_every_string_verbatim() {
        let long = "x".repeat(100_000);
        let cases = [
            "",
            " ",
            "a\0b",
            "line\nbreak\ttab",
            "👨‍👩‍👧‍👦 e\u{0301}\u{0327} مرحبا שלום 🇩🇪",
            "\u{feff}\u{202e}rtl",
            long.as_str(),
        ];

        for case in cases {
            let mut combo = ComboBox::create();
            combo.set_text(AzString::from(case));
            assert_eq!(combo.combo_state.inner.text.as_str(), case);
            assert_eq!(
                combo.combo_state.inner.text.as_str().len(),
                case.len(),
                "no truncation at the NUL or anywhere else"
            );
        }
    }

    #[test]
    fn with_text_matches_set_text_and_last_write_wins() {
        let built = ComboBox::create()
            .with_text("a".into())
            .with_text("b".into());
        let mut mutated = ComboBox::create();
        mutated.set_text("a".into());
        mutated.set_text("b".into());
        assert_eq!(built, mutated);
        assert_eq!(built.combo_state.inner.text.as_str(), "b");
    }

    // ------------------------------------------------------------------
    // set_placeholder / with_placeholder
    // ------------------------------------------------------------------

    #[test]
    fn set_placeholder_stores_verbatim_and_does_not_touch_text() {
        let mut combo = ComboBox::new(sv(&["a"]));
        combo.set_placeholder("Pick one…\u{0}".into());
        assert_eq!(combo.placeholder.as_str(), "Pick one…\u{0}");
        assert!(
            combo.combo_state.inner.text.as_str().is_empty(),
            "the placeholder is not the value"
        );

        let built = ComboBox::new(sv(&["a"])).with_placeholder("Pick one…\u{0}".into());
        assert_eq!(built, combo);
    }

    #[test]
    fn placeholder_is_the_field_label_only_while_text_is_empty() {
        // Documented simplification: there is no separate placeholder node, so the
        // field label is `text` if non-empty, else `placeholder`.
        let dom = ComboBox::create().with_placeholder("ph".into()).dom();
        let (field, _) = parts(&dom);
        assert_eq!(text_of(&field.children.as_ref()[0]), Some("ph"));

        // a single SPACE is non-empty, so it must win over the placeholder
        let spaced = ComboBox::create()
            .with_placeholder("ph".into())
            .with_text(" ".into());
        let dom = spaced.dom();
        let (field, _) = parts(&dom);
        assert_eq!(text_of(&field.children.as_ref()[0]), Some(" "));

        // ...and with no placeholder and no text the label is the empty string
        let bare = ComboBox::create().dom();
        let (field, _) = parts(&bare);
        assert_eq!(text_of(&field.children.as_ref()[0]), Some(""));
    }

    // ------------------------------------------------------------------
    // set_on_select / with_on_select
    // ------------------------------------------------------------------

    #[test]
    fn set_on_select_last_call_wins() {
        let mut combo = ComboBox::create();

        combo.set_on_select(RefAny::new(1u8), on_select_cb(select_do_nothing));
        assert!(combo.combo_state.on_select.is_some());

        // a second call must *replace* (not append / leak / panic)
        combo.set_on_select(RefAny::new(9i64), on_select_cb(record_select));
        let set = combo.combo_state.on_select.as_ref().expect("still Some");
        assert_eq!(set.refany.get_type_id(), RefAny::new(0i64).get_type_id());
        assert_eq!(set.callback, on_select_cb(record_select));
        assert_ne!(set.callback, on_select_cb(select_do_nothing));
    }

    #[test]
    fn with_on_select_matches_set_on_select() {
        let built = ComboBox::new(sv(&["a"]))
            .with_on_select(RefAny::new(7u32), on_select_cb(record_select));

        let mut mutated = ComboBox::new(sv(&["a"]));
        mutated.set_on_select(RefAny::new(7u32), on_select_cb(record_select));

        assert_eq!(
            built.combo_state.on_select.as_ref().unwrap().callback,
            mutated.combo_state.on_select.as_ref().unwrap().callback
        );
        // the builder form must not disturb the items or the state
        assert_eq!(built.combo_state.items.as_ref().len(), 1);
        assert_eq!(built.combo_state.inner, ComboBoxState::default());
    }

    // ------------------------------------------------------------------
    // swap_with_default
    // ------------------------------------------------------------------

    #[test]
    fn swap_with_default_moves_all_state_out() {
        let mut combo = ComboBox::new(sv(&["a", "b"]))
            .with_selected(1)
            .with_text("typed".into())
            .with_placeholder("ph".into())
            .with_on_select(RefAny::new(5u8), on_select_cb(record_select));

        let original = combo.swap_with_default();

        assert_eq!(original.combo_state.items.as_ref().len(), 2);
        assert_eq!(original.combo_state.inner.selected, 1);
        assert_eq!(original.combo_state.inner.text.as_str(), "typed");
        assert_eq!(original.placeholder.as_str(), "ph");
        assert!(original.combo_state.on_select.is_some());

        assert_eq!(combo, ComboBox::create(), "self must be left empty");

        // swapping an already-empty combobox is a no-op, not a panic
        let second = combo.swap_with_default();
        assert_eq!(second, ComboBox::create());
        assert_eq!(combo, ComboBox::create());
    }

    // ------------------------------------------------------------------
    // ComboBox::dom
    // ------------------------------------------------------------------

    #[test]
    fn dom_of_empty_combobox_still_has_field_and_empty_list() {
        let dom = ComboBox::create().dom();
        assert!(has_class(&dom, "__azul-native-combobox"));

        let (field, list) = parts(&dom);
        assert!(has_class(field, "__azul-native-combobox-input"));
        assert!(has_class(list, "__azul-native-combobox-list"));
        assert!(
            list.children.as_ref().is_empty(),
            "no items -> no option rows"
        );
        // the field still has its text node + arrow
        assert_eq!(field.children.as_ref().len(), 2);
    }

    #[test]
    fn dom_structure_classes_and_callbacks() {
        let dom = ComboBox::new(sv(&["one", "two"])).dom();
        let (field, list) = parts(&dom);

        let text_node = &field.children.as_ref()[0];
        let arrow = &field.children.as_ref()[1];
        assert!(has_class(text_node, "__azul-native-combobox-text"));
        assert!(has_class(arrow, "__azul-native-combobox-arrow"));
        assert_eq!(icon_of(arrow), Some("arrow_drop_down"));

        // the field is focusable and wires exactly toggle / text-input /
        // key-down / focus-lost (its list closes when it loses focus)
        assert!(matches!(field.root.get_tab_index(), Some(TabIndex::Auto)));
        let cbs = field.root.get_callbacks();
        assert_eq!(cbs.len(), 4);
        assert_eq!(
            cbs.as_ref()[3].event,
            EventFilter::Focus(FocusEventFilter::FocusLost)
        );
        assert_eq!(cbs.as_ref()[3].callback.cb, on_combobox_blur as usize);
        assert_eq!(
            cbs.as_ref()[0].event,
            EventFilter::Hover(HoverEventFilter::Click)
        );
        assert_eq!(cbs.as_ref()[0].callback.cb, on_combobox_toggle as usize);
        assert_eq!(
            cbs.as_ref()[1].event,
            EventFilter::Focus(FocusEventFilter::TextInput)
        );
        assert_eq!(cbs.as_ref()[1].callback.cb, on_combobox_text_input as usize);
        assert_eq!(
            cbs.as_ref()[2].event,
            EventFilter::Focus(FocusEventFilter::VirtualKeyDown)
        );
        assert_eq!(cbs.as_ref()[2].callback.cb, on_combobox_key_down as usize);

        // The list answers the keys the field forwards to it (WAI-ARIA
        // combobox: focus stays on the field, the list moves its ACTIVE
        // option) - a WINDOW key handler, since nothing in the list window is
        // ever focused.
        assert!(
            list.root
                .get_callbacks()
                .as_ref()
                .iter()
                .any(|cb| cb.event == EventFilter::Window(WindowEventFilter::VirtualKeyDown)),
            "the list carries the key handler for its active option"
        );

        // every option is clickable (exactly one click handler) and NEVER
        // focused - not even reachable by Tab inside the list window
        for (i, option) in list.children.as_ref().iter().enumerate() {
            assert!(has_class(option, "__azul-native-combobox-option"));
            assert_eq!(text_of(option), Some(["one", "two"][i]));
            assert!(
                option.root.get_tab_index().is_none(),
                "option {i} must not be focusable: the field keeps focus"
            );
            let cbs = option.root.get_callbacks();
            assert_eq!(cbs.len(), 1);
            assert_eq!(
                cbs.as_ref()[0].event,
                EventFilter::Hover(HoverEventFilter::Click)
            );
            assert_eq!(
                cbs.as_ref()[0].callback.cb,
                on_combobox_option_click as usize
            );
        }
    }

    #[test]
    fn dom_list_is_always_displayed_inside_its_popup() {
        // The panel no longer hides itself — the popup WINDOW is what opens and
        // closes, so the list is `display: block` whatever `open` says. (It used
        // to flip between block/none as an in-DOM sibling, which is the design
        // that could not escape the stacking context.)
        for open_flag in [false, true] {
            let mut combo = ComboBox::new(sv(&["a"]));
            combo.combo_state.inner.open = open_flag;
            let dom = combo.dom();
            assert_eq!(
                inline_display(parts(&dom).1),
                Some(LayoutDisplay::Block),
                "open={open_flag}",
            );
            assert!(
                matches!(
                    popup_of(&dom).root.get_node_type(),
                    NodeType::TransientWindow(_)
                ),
                "open={open_flag}: the list must be wrapped in a popup window",
            );
        }
    }

    #[test]
    fn dom_shares_exactly_one_refany_across_every_callback() {
        // The module doc promises ONE shared RefAny: a write through the field's
        // handle must be visible through every option's handle.
        let dom = ComboBox::new(sv(&["a", "b", "c"])).dom();
        let (field, list) = parts(&dom);

        let field_refany = &field.root.get_callbacks().as_ref()[0].refany;
        for cb in field.root.get_callbacks().as_ref() {
            assert_eq!(&cb.refany, field_refany, "field handlers share one state");
        }
        for option in list.children.as_ref() {
            assert_eq!(
                &option.root.get_callbacks().as_ref()[0].refany,
                field_refany,
                "option handlers share the field's state"
            );
        }

        // ...and it is actually the same allocation, not just an equal one
        let mut writer = field_refany.clone();
        {
            let mut w = writer
                .downcast_mut::<ComboBoxStateWrapper>()
                .expect("the shared payload is a ComboBoxStateWrapper");
            w.inner.selected = 2;
            w.inner.open = true;
        }
        let mut reader = list.children.as_ref()[0].root.get_callbacks().as_ref()[0]
            .refany
            .clone();
        let seen = inner_of(&mut reader);
        assert_eq!(seen.selected, 2);
        assert!(seen.open);
    }

    #[test]
    fn dom_round_trips_items_and_state_into_the_shared_payload() {
        let combo = ComboBox::new(sv(&["α", "β", "\0"]))
            .with_selected(2)
            .with_text("typed".into());
        let expected = combo.combo_state.clone();

        let dom = combo.dom();
        let mut shared = parts(&dom).0.root.get_callbacks().as_ref()[0]
            .refany
            .clone();
        let decoded = shared
            .downcast_ref::<ComboBoxStateWrapper>()
            .expect("payload type is preserved");

        assert_eq!(decoded.inner, expected.inner);
        assert_eq!(decoded.items.as_ref(), expected.items.as_ref());
        assert!(decoded.on_select.is_none());
    }

    #[test]
    fn dom_child_count_cache_stays_consistent() {
        // A wrong `estimated_total_children` under-allocates the compact-DOM
        // arena and panics much later.
        for items in [
            alloc::vec![],
            alloc::vec!["a"],
            alloc::vec!["a", "", "\u{1F600}"],
        ] {
            let dom = ComboBox::new(sv(&items))
                .with_placeholder("ph".into())
                .dom();
            assert_eq!(
                dom.estimated_total_children,
                dom.recompute_estimated_total_children(),
                "cached descendant count desynced for {} item(s)",
                items.len()
            );
        }
    }

    #[test]
    fn from_combobox_for_dom_renders_the_same_tree() {
        // `Dom::from` delegates to `dom()`; the trees are structurally identical
        // (they are NOT `==`, because each render mints a fresh shared `RefAny`).
        let combo = ComboBox::new(sv(&["a", "b"])).with_text("t".into());
        let via_from = Dom::from(combo.clone());
        let via_dom = combo.dom();

        assert_eq!(
            via_from.estimated_total_children,
            via_dom.estimated_total_children
        );
        let (ff, fl) = parts(&via_from);
        let (df, dl) = parts(&via_dom);
        assert_eq!(
            text_of(&ff.children.as_ref()[0]),
            text_of(&df.children.as_ref()[0])
        );
        assert_eq!(inline_display(fl), inline_display(dl));
        assert_eq!(fl.children.as_ref().len(), dl.children.as_ref().len());
        assert_ne!(
            ff.root.get_callbacks().as_ref()[0].refany,
            df.root.get_callbacks().as_ref()[0].refany,
            "each render owns its own state allocation"
        );
    }

    // ------------------------------------------------------------------
    // on_combobox_toggle
    // ------------------------------------------------------------------

    #[test]
    fn toggle_without_any_layout_result_is_a_noop() {
        let mut data = state(&["a"], "", false, 0);
        let (update, changes) = run(Env::default(), 0, data.clone(), |r, ci| {
            on_combobox_toggle(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(!inner_of(&mut data).open, "state must not flip");
    }

    #[test]
    fn toggle_with_a_stale_hit_node_is_a_noop() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            9_999,
            data.clone(),
            |r, ci| on_combobox_toggle(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(!inner_of(&mut data).open);
    }

    #[test]
    fn toggle_on_a_node_without_a_next_sibling_does_not_flip_state() {
        // The list is the wrapper's LAST child: hitting it finds no sibling, and
        // crucially `open` must NOT have been toggled on the way out.
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "", true, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.list,
            data.clone(),
            |r, ci| on_combobox_toggle(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(inner_of(&mut data).open, "state must be untouched");
    }

    #[test]
    fn toggle_with_a_foreign_payload_does_not_restyle() {
        let fx = fixture(&["a"]);
        let data = RefAny::new(0xdead_beef_u64);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.field,
            data,
            |r, ci| on_combobox_toggle(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a foreign payload must not show or hide the list"
        );
    }

    #[test]
    fn toggle_flips_open_and_opens_then_closes_the_popup_window() {
        let fx = fixture(&["a", "b"]);
        let mut data = state(&["a", "b"], "", false, 0);

        // closed -> open
        let (update, changes) = run(
            Env {
                styled: Some(fx.styled.clone()),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_toggle(r, ci),
        );
        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            transient_writes(&changes),
            alloc::vec![(fx.popup, true)],
            "the field's next sibling (the <transient-window>) is the node that opens"
        );
        assert!(inner_of(&mut data).open);

        // open -> closed (same payload, so the flip must be stateful)
        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_toggle(r, ci),
        );
        assert_eq!(update, Update::DoNothing);
        assert_eq!(transient_writes(&changes), alloc::vec![(fx.popup, false)]);
        assert!(!inner_of(&mut data).open);
    }

    // ------------------------------------------------------------------
    // The keyboard and the field (WAI-ARIA combobox): focus stays on the
    // field, Down / Up open the list, and the field says whether it is open.
    // ------------------------------------------------------------------

    /// Down (or Up) on a CLOSED field opens its list - the keyboard's way to
    /// what a click on the field does. The key is the field's: spatial
    /// navigation must not also move focus off it.
    #[test]
    fn down_or_up_on_a_closed_field_opens_the_list() {
        for key in [VirtualKeyCode::Down, VirtualKeyCode::Up] {
            let fx = fixture(&["a", "b"]);
            let mut data = state(&["a", "b"], "", false, 0);
            let (_, changes) = run(
                Env {
                    styled: Some(fx.styled),
                    keycode: Some(key),
                    ..Env::default()
                },
                fx.field,
                data.clone(),
                |r, ci| on_combobox_key_down(r, ci),
            );
            assert_eq!(
                transient_writes(&changes),
                alloc::vec![(fx.popup, true)],
                "{key:?} opens the list"
            );
            assert!(inner_of(&mut data).open, "{key:?}");
            assert!(
                changes
                    .iter()
                    .any(|c| matches!(c, CallbackChange::PreventDefault)),
                "{key:?} is the field's key"
            );
        }
    }

    /// The field says whether its list is open (aria-expanded) from the
    /// moment it is built.
    #[test]
    fn the_field_says_whether_its_list_is_open() {
        use azul_core::a11y::AccessibilityState::{Collapsed, Expanded};

        for (open, expected) in [(false, Collapsed), (true, Expanded)] {
            let mut combo = ComboBox::new(sv(&["a"]));
            combo.combo_state.inner.open = open;
            let dom = combo.dom();
            let states = parts(&dom)
                .0
                .root
                .get_accessibility_info()
                .map(|a| a.states.as_ref().to_vec());
            assert_eq!(states, Some(alloc::vec![expected]), "open={open}");
        }
    }

    /// ...and says it LIVE when a click opens or closes the list, or the
    /// list is dismissed - none of which rebuilds the field.
    #[test]
    fn opening_and_closing_the_list_is_announced_on_the_field() {
        use azul_core::a11y::AccessibilityState::{Collapsed, Expanded};

        use crate::widgets::roving::test_support::announced_states;

        let fx = fixture(&["a", "b"]);
        let data = state(&["a", "b"], "", false, 0);
        let toggle = |data: &RefAny| {
            run(
                Env {
                    styled: Some(fx.styled.clone()),
                    ..Env::default()
                },
                fx.field,
                data.clone(),
                |r, ci| on_combobox_toggle(r, ci),
            )
            .1
        };
        assert_eq!(
            announced_states(&toggle(&data)),
            alloc::vec![(node(fx.field), alloc::vec![Expanded])],
            "a click opens it"
        );
        assert_eq!(
            announced_states(&toggle(&data)),
            alloc::vec![(node(fx.field), alloc::vec![Collapsed])],
            "a second click closes it"
        );

        let (_, changes) = run(
            Env {
                styled: Some(fx.styled.clone()),
                ..Env::default()
            },
            fx.popup,
            state(&["a", "b"], "", true, 0),
            |r, ci| on_combobox_dismissed(r, ci),
        );
        assert_eq!(
            announced_states(&changes),
            alloc::vec![(node(fx.field), alloc::vec![Collapsed])],
            "a dismissal closes it"
        );
    }

    // ------------------------------------------------------------------
    // on_combobox_text_input / on_combobox_text_input_inner
    // ------------------------------------------------------------------

    #[test]
    fn text_input_without_a_changeset_is_a_noop() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "abc", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(inner_of(&mut data).text.as_str(), "abc", "text untouched");
    }

    #[test]
    fn text_input_with_an_empty_insertion_is_a_noop() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "abc", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from(""),
                    old_text: AzString::from("abc"),
                }),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "an empty insertion must not re-text the node"
        );
        assert_eq!(inner_of(&mut data).text.as_str(), "abc");
    }

    #[test]
    fn text_input_on_a_childless_node_is_a_noop() {
        // A bare text leaf has no children of its own: `get_first_child`
        // returns None before any state is touched.
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "abc", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from("z"),
                    old_text: AzString::from("abc"),
                }),
                ..Env::default()
            },
            fx.text,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(inner_of(&mut data).text.as_str(), "abc");
    }

    #[test]
    fn text_input_appends_to_state_and_retexts_the_field() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "ab", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from("c"),
                    old_text: AzString::from("ab"),
                }),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("abc"))],
            "the text leaf inside the field's label <p> is the node that is re-texted"
        );
        assert_eq!(inner_of(&mut data).text.as_str(), "abc");
        // selection/open state is not disturbed by typing
        assert!(!inner_of(&mut data).open);
        assert_eq!(inner_of(&mut data).selected, 0);
    }

    #[test]
    fn text_input_accumulates_across_keystrokes() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "", false, 0);

        for (i, ch) in ["h", "é", "🌍", "\0"].iter().enumerate() {
            let (update, changes) = run(
                Env {
                    styled: Some(fx.styled.clone()),
                    changeset: Some(PendingTextEdit {
                        node: node(fx.text),
                        inserted_text: AzString::from(*ch),
                        old_text: AzString::from(""),
                    }),
                    ..Env::default()
                },
                fx.field,
                data.clone(),
                |r, ci| on_combobox_text_input(r, ci),
            );
            assert_eq!(update, Update::DoNothing);
            assert_eq!(changes.len(), 1, "keystroke {i} produced one text write");
        }

        assert_eq!(inner_of(&mut data).text.as_str(), "hé🌍\0");
    }

    #[test]
    fn text_input_ignores_the_changesets_own_target_node() {
        // Quirk worth pinning: the handler re-texts the HIT node's first child and
        // never looks at `changeset.node`. A changeset naming a nonexistent node
        // is applied to the field anyway (rather than being dropped or panicking).
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    // usize::MAX - 1 is the largest index the 1-based
                    // `NodeHierarchyItemId` encoding accepts without overflowing.
                    node: node(usize::MAX - 1),
                    inserted_text: AzString::from("q"),
                    old_text: AzString::from("ignored"),
                }),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("q"))]
        );
        assert_eq!(
            inner_of(&mut data).text.as_str(),
            "q",
            "`old_text` is ignored: the append is against the widget's own state"
        );
    }

    #[test]
    fn text_input_with_a_foreign_payload_leaves_the_dom_untouched() {
        let fx = fixture(&["a"]);
        let data = RefAny::new("not a combobox");

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from("x"),
                    old_text: AzString::from(""),
                }),
                ..Env::default()
            },
            fx.field,
            data,
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn text_input_survives_a_huge_insertion() {
        let fx = fixture(&["a"]);
        let huge = "y".repeat(100_000);
        let mut data = state(&["a"], "", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from(huge.as_str()),
                    old_text: AzString::from(""),
                }),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(changes.len(), 1);
        assert_eq!(inner_of(&mut data).text.as_str().len(), 100_000);
    }

    #[test]
    fn text_input_inner_reports_none_when_it_does_nothing() {
        // The `_inner` half distinguishes "nothing to do" (None) from "handled"
        // (Some) — the extern wrapper collapses both to DoNothing.
        let fx = fixture(&["a"]);

        let (out, _) = run(
            Env {
                styled: Some(fx.styled.clone()),
                ..Env::default()
            },
            fx.field,
            state(&["a"], "", false, 0),
            on_combobox_text_input_inner,
        );
        assert_eq!(out, None, "no changeset -> None");

        let (out, _) = run(
            Env {
                styled: Some(fx.styled),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from("k"),
                    old_text: AzString::from(""),
                }),
                ..Env::default()
            },
            fx.field,
            state(&["a"], "", false, 0),
            on_combobox_text_input_inner,
        );
        assert_eq!(out, Some(Update::DoNothing), "handled -> Some");
    }

    // ------------------------------------------------------------------
    // on_combobox_key_down / on_combobox_key_down_inner
    // ------------------------------------------------------------------

    #[test]
    fn key_down_without_a_keycode_is_a_noop() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "abc", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(inner_of(&mut data).text.as_str(), "abc");
    }

    #[test]
    fn key_down_ignores_every_key_except_backspace() {
        let fx = fixture(&["a"]);

        for key in [
            VirtualKeyCode::A,
            VirtualKeyCode::Return,
            VirtualKeyCode::Escape,
            VirtualKeyCode::Delete,
            VirtualKeyCode::Space,
        ] {
            let mut data = state(&["a"], "abc", false, 0);
            let (update, changes) = run(
                Env {
                    styled: Some(fx.styled.clone()),
                    keycode: Some(key),
                    ..Env::default()
                },
                fx.field,
                data.clone(),
                |r, ci| on_combobox_key_down(r, ci),
            );

            assert_eq!(update, Update::DoNothing);
            assert!(changes.is_empty(), "{key:?} must not edit the text");
            assert_eq!(inner_of(&mut data).text.as_str(), "abc");
        }
    }

    #[test]
    fn key_down_backspace_pops_one_char_not_one_byte() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "hé🌍", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled.clone()),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("hé"))],
            "the 4-byte 🌍 is removed whole — no UTF-8 boundary panic"
        );
        assert_eq!(inner_of(&mut data).text.as_str(), "hé");

        // the two-byte é goes next, still whole
        let (_, changes) = run(
            Env {
                styled: Some(fx.styled),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("h"))]
        );
        assert_eq!(inner_of(&mut data).text.as_str(), "h");
    }

    #[test]
    fn key_down_backspace_deletes_by_codepoint_not_by_grapheme() {
        // Documented consequence of `String::pop`: a combining mark and a ZWJ
        // emoji sequence lose ONE codepoint per press, not the whole cluster.
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "e\u{0301}", false, 0);

        let (_, changes) = run(
            Env {
                styled: Some(fx.styled.clone()),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("e"))]
        );
        assert_eq!(inner_of(&mut data).text.as_str(), "e");

        // Expected value is derived, not spelled out: the ZWJ joiners the family
        // sequence is built from are invisible in source.
        let family_str = "👨‍👩‍👧";
        let all_but_last: String = {
            let mut s = String::from(family_str);
            s.pop();
            s
        };
        assert_eq!(
            family_str.chars().count(),
            5,
            "man ZWJ woman ZWJ girl — 5 codepoints, 1 grapheme"
        );

        let mut family = state(&["a"], family_str, false, 0);
        let (_, _) = run(
            Env {
                styled: Some(fx.styled),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            family.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );
        let after = inner_of(&mut family).text.as_str().to_string();
        assert_eq!(
            after, all_but_last,
            "only the trailing codepoint is dropped, not the whole cluster"
        );
        assert_eq!(
            after.chars().count(),
            4,
            "the cluster is still visually broken — one press removed one codepoint"
        );
    }

    #[test]
    fn key_down_backspace_on_empty_text_is_safe() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::new())],
            "popping an empty string is a no-op write, not a panic"
        );
        assert!(inner_of(&mut data).text.as_str().is_empty());
    }

    #[test]
    fn key_down_on_a_childless_node_is_a_noop() {
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "abc", false, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.options[0],
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(inner_of(&mut data).text.as_str(), "abc");
    }

    #[test]
    fn key_down_with_a_foreign_payload_is_a_noop() {
        let fx = fixture(&["a"]);
        let data = RefAny::new(7u16);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            data,
            |r, ci| on_combobox_key_down(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn key_down_inner_reports_none_when_it_does_nothing() {
        let fx = fixture(&["a"]);

        let (out, _) = run(
            Env {
                styled: Some(fx.styled.clone()),
                keycode: Some(VirtualKeyCode::A),
                ..Env::default()
            },
            fx.field,
            state(&["a"], "abc", false, 0),
            on_combobox_key_down_inner,
        );
        assert_eq!(out, None, "a non-backspace key -> None");

        let (out, _) = run(
            Env {
                styled: Some(fx.styled),
                keycode: Some(VirtualKeyCode::Back),
                ..Env::default()
            },
            fx.field,
            state(&["a"], "abc", false, 0),
            on_combobox_key_down_inner,
        );
        assert_eq!(out, Some(Update::DoNothing), "backspace -> Some");
    }

    // ------------------------------------------------------------------
    // on_combobox_option_click
    // ------------------------------------------------------------------

    #[test]
    fn option_click_without_any_layout_result_is_a_noop() {
        let mut data = state(&["a"], "", true, 0);
        let (update, changes) = run(Env::default(), 0, data.clone(), |r, ci| {
            on_combobox_option_click(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(inner_of(&mut data).open, "state must not change");
    }

    #[test]
    fn option_click_on_a_parentless_node_is_a_noop() {
        // The wrapper is the root: it has no parent, so the walk bails out.
        let fx = fixture(&["a"]);
        let mut data = state(&["a"], "", true, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.wrapper,
            data.clone(),
            |r, ci| on_combobox_option_click(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(inner_of(&mut data).open);
    }

    #[test]
    fn option_click_selects_by_previous_sibling_count() {
        let labels = ["zero", "one", "two", "three"];
        let fx = fixture(&labels);

        for (i, label) in labels.iter().enumerate() {
            let mut data = state(&labels, "", true, 999);
            let (update, changes) = run(
                Env {
                    styled: Some(fx.styled.clone()),
                    ..Env::default()
                },
                fx.options[i],
                data.clone(),
                |r, ci| on_combobox_option_click(r, ci),
            );

            assert_eq!(update, Update::DoNothing, "no user callback -> DoNothing");

            let inner = inner_of(&mut data);
            assert_eq!(inner.selected, i, "index = number of previous siblings");
            assert_eq!(inner.text.as_str(), *label, "the field takes the label");
            assert!(!inner.open, "selecting closes the list");

            assert_eq!(
                text_writes(&changes),
                alloc::vec![(fx.text, String::from(*label))]
            );
            assert_eq!(
                transient_writes(&changes),
                alloc::vec![(fx.popup, false)],
                "selecting closes the popup WINDOW",
            );
        }
    }

    #[test]
    fn option_click_index_walk_scales_to_a_long_list() {
        // The index is derived by walking previous siblings one at a time; make
        // sure a long list terminates and lands on the right (last) index.
        let labels: Vec<String> = (0..200).map(|i| alloc::format!("item{i}")).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let fx = fixture(&refs);
        let mut data = state(&refs, "", true, 0);

        let (update, _) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.options[199],
            data.clone(),
            |r, ci| on_combobox_option_click(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        let inner = inner_of(&mut data);
        assert_eq!(inner.selected, 199);
        assert_eq!(inner.text.as_str(), "item199");
    }

    #[test]
    fn option_click_with_an_out_of_range_index_changes_nothing() {
        // The rendered list has 3 rows but the payload only knows 1 item — the
        // `items.get(index)` miss must abort BEFORE any state or DOM write.
        let fx = fixture(&["a", "b", "c"]);
        let mut data = state(&["only"], "keep", true, 42);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.options[2],
            data.clone(),
            |r, ci| on_combobox_option_click(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "no partial write may escape");
        let inner = inner_of(&mut data);
        assert_eq!(inner.selected, 42, "selected must not move");
        assert_eq!(inner.text.as_str(), "keep");
        assert!(inner.open, "the list must not be closed either");
    }

    #[test]
    fn option_click_with_an_empty_item_list_changes_nothing() {
        // Same miss, taken from the other side: a DOM with rows, a payload with
        // no items at all.
        let fx = fixture(&["a"]);
        let mut data = state(&[], "keep", true, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.options[0],
            data.clone(),
            |r, ci| on_combobox_option_click(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(inner_of(&mut data).text.as_str(), "keep");
    }

    #[test]
    fn option_click_with_a_foreign_payload_is_a_noop() {
        let fx = fixture(&["a"]);
        let data = RefAny::new(1u8);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.options[0],
            data,
            |r, ci| on_combobox_option_click(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn option_click_selects_labels_with_nul_and_emoji_verbatim() {
        let labels = ["a\0b", "👨‍👩‍👧‍👦", ""];
        let fx = fixture(&labels);

        for (i, label) in labels.iter().enumerate() {
            let mut data = state(&labels, "", true, 0);
            let (_, changes) = run(
                Env {
                    styled: Some(fx.styled.clone()),
                    ..Env::default()
                },
                fx.options[i],
                data.clone(),
                |r, ci| on_combobox_option_click(r, ci),
            );

            assert_eq!(inner_of(&mut data).text.as_str(), *label);
            assert_eq!(
                text_writes(&changes),
                alloc::vec![(fx.text, String::from(*label))]
            );
        }
    }

    /// The dom shape an option click ACTUALLY runs against on a device: the
    /// popup window's own dom, i.e. the `<transient-window>` subtree extracted
    /// by `azul_core::transient::extract_subtree_as_dom` — root div (the former
    /// transient node) > list > options, with NO wrapper/field above it.
    /// Returns the styled popup dom plus the flattened option indices.
    fn popup_window_fixture(items: &[&str]) -> (StyledDom, Vec<usize>) {
        let fx = fixture(items);
        let extracted =
            azul_core::transient::extract_subtree_as_dom(&fx.styled, NodeId::new(fx.popup))
                .expect("the popup node is a <transient-window>, extraction must succeed");
        assert!(
            matches!(extracted.root.get_node_type(), NodeType::Div),
            "inside its own window the transient container is a plain div"
        );
        let styled = StyledDom::create_from_dom(extracted);
        let options = nodes_with_class(&styled, "__azul-native-combobox-option");
        assert_eq!(options.len(), items.len());
        // Extraction must carry the click callback AND the same shared RefAny
        // allocation — that sharing is the only channel a popup-side pick has
        // back to the parent's handlers.
        let orig = fx.styled.node_data.as_ref()[fx.options[0]]
            .get_callbacks()
            .as_ref()[0]
            .clone();
        let copy = styled.node_data.as_ref()[options[0]]
            .get_callbacks()
            .as_ref()[0]
            .clone();
        assert_eq!(copy.callback.cb, on_combobox_option_click as usize);
        assert_eq!(
            copy.refany, orig.refany,
            "the extracted option must share the parent's state RefAny"
        );
        (styled, options)
    }

    #[test]
    fn option_click_inside_the_popup_window_selects_and_dismisses() {
        // DEVICE BUG: clicking an option in the real popup window did NOTHING —
        // the handler walked option -> list -> popup -> wrapper, and in the
        // popup's extracted dom `get_parent(popup)` is None (the wrapper lives
        // in the PARENT window's dom), so it bailed before touching the state,
        // before the user callback, and before closing anything. Pin the fixed
        // contract: state + on_select + a close request on the popup ROOT (the
        // shell recognises that as "this popup dismisses itself"), and NO text
        // write (there is no field in this dom to mis-address).
        let labels = ["Apple", "Banana", "Cherry"];
        let (styled, options) = popup_window_fixture(&labels);

        let mut log = RefAny::new(SelectLog { calls: Vec::new() });
        let mut data = RefAny::new(ComboBoxStateWrapper {
            inner: ComboBoxState {
                open: true,
                selected: 0,
                text: AzString::from(""),
            },
            items: sv(&labels),
            on_select: Some(ComboBoxOnSelect {
                callback: on_select_cb(record_select),
                refany: log.clone(),
            })
            .into(),
            ..ComboBoxStateWrapper::default()
        });

        let (update, changes) = run(
            Env {
                styled: Some(styled),
                ..Env::default()
            },
            options[1],
            data.clone(),
            |r, ci| on_combobox_option_click(r, ci),
        );

        // The shared state is the SAME RefAny allocation the parent's handlers
        // hold — this is the leg that makes the selection visible to the parent.
        let inner = inner_of(&mut data);
        assert_eq!(inner.selected, 1, "the pick must land in the shared state");
        assert_eq!(inner.text.as_str(), "Banana");
        assert!(!inner.open, "selecting closes the list");

        assert_eq!(update, Update::RefreshDom, "the user callback's verdict");
        let logged = log
            .downcast_ref::<SelectLog>()
            .expect("log payload survived");
        assert_eq!(
            logged.calls.len(),
            1,
            "on_select must fire inside the popup"
        );
        assert_eq!(logged.calls[0].selected, 1);

        // Root of the extracted dom = flattened index 0.
        assert_eq!(
            transient_writes(&changes),
            alloc::vec![(0, false)],
            "the close request names the popup's ROOT — the shell's cue to dismiss the popup \
             window itself",
        );
        assert!(
            text_writes(&changes).is_empty(),
            "no field exists in the popup dom — a text write here would land on an arbitrary node",
        );
    }

    // ------------------------------------------------------------------
    // on_combobox_list_key: the ACTIVE option (WAI-ARIA combobox)
    // ------------------------------------------------------------------

    /// The options a handler marked ACTIVE (the class it wrote), as
    /// flattened indices.
    fn marked_active(changes: &[CallbackChange]) -> Vec<usize> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::SetNodeIdsAndClasses {
                    node_id,
                    ids_and_classes,
                    ..
                } if ids_and_classes.as_ref().iter().any(
                    |c| matches!(c, Class(s) if s.as_str() == COMBOBOX_OPTION_ACTIVE_CLASS_NAME),
                ) =>
                {
                    Some(node_id.index())
                }
                _ => None,
            })
            .collect()
    }

    /// The options a handler announced as selected, as flattened indices.
    fn announced_selected(changes: &[CallbackChange]) -> Vec<usize> {
        crate::widgets::roving::test_support::announced_states(changes)
            .into_iter()
            .filter(|(_, states)| states.contains(&azul_core::a11y::AccessibilityState::Selected))
            .filter_map(|(n, _)| n.node.into_crate_internal().map(|n| n.index()))
            .collect()
    }

    /// Presses `key` on the list of `styled` (a popup-window dom).
    fn press_list(
        styled: &StyledDom,
        key: VirtualKeyCode,
        data: &RefAny,
    ) -> (Update, Vec<CallbackChange>) {
        let list = nodes_with_class(styled, "__azul-native-combobox-list")[0];
        run(
            Env {
                styled: Some(styled.clone()),
                keycode: Some(key),
                ..Env::default()
            },
            list,
            data.clone(),
            |r, ci| on_combobox_list_key(r, ci),
        )
    }

    #[test]
    fn the_list_makes_an_option_active_and_never_focuses_one() {
        let (styled, options) = popup_window_fixture(&["a", "b", "c"]);
        let data = state(&["a", "b", "c"], "", true, 0);
        for (key, expected) in [
            (VirtualKeyCode::Down, 0),
            (VirtualKeyCode::Home, 0),
            (VirtualKeyCode::Up, 2),
            (VirtualKeyCode::End, 2),
        ] {
            // Nothing is active in the fixture yet: Down / Home take the
            // first option, Up / End the last.
            let (update, changes) = press_list(&styled, key, &data);
            assert_eq!(update, Update::DoNothing);
            assert_eq!(marked_active(&changes), alloc::vec![options[expected]], "{key:?}");
            assert_eq!(announced_selected(&changes), alloc::vec![options[expected]], "{key:?}");
            assert!(
                changes
                    .iter()
                    .any(|c| matches!(c, CallbackChange::PreventDefault)),
                "{key:?} is the list's"
            );
            assert!(
                !changes
                    .iter()
                    .any(|c| matches!(c, CallbackChange::SetFocusTarget { .. })),
                "{key:?}: the field keeps focus, no option takes it"
            );
        }
    }

    /// Marks `option` of the popup-window dom `styled` ACTIVE, as a previous
    /// key left it (the marker class the list handler writes and reads).
    fn mark_active(styled: &mut StyledDom, option: usize) {
        styled.node_data.as_container_mut()[NodeId::new(option)].set_ids_and_classes(
            IdOrClassVec::from_vec(alloc::vec![
                Class(AzString::from_const_str(COMBOBOX_OPTION_CLASS_NAME)),
                Class(AzString::from_const_str(COMBOBOX_OPTION_ACTIVE_CLASS_NAME)),
            ]),
        );
    }

    #[test]
    fn the_active_option_steps_and_holds_at_the_ends() {
        let (mut styled, options) = popup_window_fixture(&["a", "b", "c"]);
        // Option 1 is active, as a previous key left it.
        mark_active(&mut styled, options[1]);
        let data = state(&["a", "b", "c"], "", true, 0);
        let (_, down) = press_list(&styled, VirtualKeyCode::Down, &data);
        assert_eq!(marked_active(&down), alloc::vec![options[2]]);
        let (_, up) = press_list(&styled, VirtualKeyCode::Up, &data);
        assert_eq!(marked_active(&up), alloc::vec![options[0]]);
        let (_, home) = press_list(&styled, VirtualKeyCode::Home, &data);
        assert_eq!(marked_active(&home), alloc::vec![options[0]]);
    }

    /// Enter picks the active option exactly like a click on it; with none
    /// active it only closes the list.
    #[test]
    fn enter_on_the_list_picks_its_active_option() {
        let (mut styled, options) = popup_window_fixture(&["a", "b", "c"]);
        let mut data = state(&["a", "b", "c"], "", true, 0);
        let (_, none_active) = press_list(&styled, VirtualKeyCode::Return, &data);
        assert_eq!(
            transient_writes(&none_active),
            alloc::vec![(0, false)],
            "nothing active: Enter closes the list (its root)"
        );
        assert_eq!(inner_of(&mut data).selected, 0, "and picks nothing");

        mark_active(&mut styled, options[2]);
        let (_, picked) = press_list(&styled, VirtualKeyCode::Return, &data);
        let inner = inner_of(&mut data);
        assert_eq!(inner.selected, 2, "Enter picked the active option");
        assert_eq!(inner.text.as_str(), "c");
        assert_eq!(transient_writes(&picked), alloc::vec![(0, false)], "and closed the list");
    }

    /// In the PARENT's dom the list sits under the `<transient-window>`
    /// node, not under a window root: its window key handler hears every
    /// key the parent gets there and must leave them alone.
    #[test]
    fn the_parents_copy_of_the_list_ignores_the_keys() {
        let fx = fixture(&["a", "b"]);
        let data = state(&["a", "b"], "", true, 0);
        for key in [VirtualKeyCode::Down, VirtualKeyCode::Return] {
            let (update, changes) = run(
                Env {
                    styled: Some(fx.styled.clone()),
                    keycode: Some(key),
                    ..Env::default()
                },
                fx.list,
                data.clone(),
                |r, ci| on_combobox_list_key(r, ci),
            );
            assert_eq!(update, Update::DoNothing);
            assert!(changes.is_empty(), "{key:?}: {changes:?}");
        }
    }

    #[test]
    fn dismissed_applies_the_popup_side_selection_to_the_field() {
        // The parent-side half of the popup selection: `Dismissed` targets the
        // <transient-window> node in the PARENT dom, and the handler must copy
        // the shared state's text (written by the popup-side click) into the
        // field's text leaf — the write the popup window could not address.
        let fx = fixture(&["Apple", "Banana"]);
        let mut data = state(&["Apple", "Banana"], "Banana", true, 1);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.popup,
            data.clone(),
            |r, ci| on_combobox_dismissed(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(!inner_of(&mut data).open, "Dismissed resyncs the open flag");
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("Banana"))],
            "the parent-side handler is where the popup's pick reaches the field",
        );
    }

    #[test]
    fn dismissed_with_no_text_keeps_the_placeholder() {
        // An open-then-outside-click dismissal with nothing ever picked or
        // typed: the shared text is empty, and writing "" would erase the
        // placeholder the field was built with.
        let fx = fixture(&["Apple"]);
        let mut data = state(&["Apple"], "", true, 0);

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.popup,
            data.clone(),
            |r, ci| on_combobox_dismissed(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert!(!inner_of(&mut data).open);
        // (The field still hears that its list closed - an accessibility
        // state, not a text write.)
        assert!(
            text_writes(&changes).is_empty(),
            "an empty shared text must not blank the field's placeholder"
        );
    }

    #[test]
    fn option_click_invokes_the_user_callback_and_propagates_its_update() {
        let fx = fixture(&["a", "b"]);
        let mut log = RefAny::new(SelectLog { calls: Vec::new() });
        let data = RefAny::new(ComboBoxStateWrapper {
            inner: ComboBoxState {
                open: true,
                selected: 0,
                text: AzString::from(""),
            },
            items: sv(&["a", "b"]),
            on_select: Some(ComboBoxOnSelect {
                callback: on_select_cb(record_select),
                refany: log.clone(),
            })
            .into(),
            ..ComboBoxStateWrapper::default()
        });

        let (update, changes) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.options[1],
            data,
            |r, ci| on_combobox_option_click(r, ci),
        );

        // the user's return value wins over the internal DoNothing
        assert_eq!(update, Update::RefreshDom);
        // ...and the field/list are still updated, even though the user ran
        assert_eq!(
            text_writes(&changes),
            alloc::vec![(fx.text, String::from("b"))]
        );
        assert_eq!(transient_writes(&changes), alloc::vec![(fx.popup, false)]);

        let logged = log
            .downcast_ref::<SelectLog>()
            .expect("log payload survived");
        assert_eq!(logged.calls.len(), 1);
        assert_eq!(
            logged.calls[0].selected, 1,
            "the callback sees the NEW index"
        );
        assert_eq!(logged.calls[0].text.as_str(), "b", "...and the NEW text");
        assert!(!logged.calls[0].open, "...and an already-closed list");
    }

    #[test]
    fn option_click_holds_the_state_borrow_across_the_user_callback() {
        // The handler invokes `on_select` while its own `downcast_mut` guard is
        // still alive, so a re-entrant borrow of the shared state from inside the
        // user callback is REFUSED (returns None) rather than aliasing or
        // deadlocking. Pinning this documents the constraint on user callbacks.
        let fx = fixture(&["a"]);
        let data = RefAny::new(ComboBoxStateWrapper {
            inner: ComboBoxState::default(),
            items: sv(&["a"]),
            on_select: Some(ComboBoxOnSelect {
                callback: on_select_cb(probe_reborrow),
                refany: RefAny::new(0u8),
            })
            .into(),
            ..ComboBoxStateWrapper::default()
        });

        SHARED_ALIAS.with(|a| *a.borrow_mut() = Some(data.clone()));
        REBORROW_REFUSED.with(|c| c.set(None));

        let (update, _) = run(
            Env {
                styled: Some(fx.styled),
                ..Env::default()
            },
            fx.options[0],
            data,
            |r, ci| on_combobox_option_click(r, ci),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            REBORROW_REFUSED.with(|c| c.get()),
            Some(true),
            "a re-entrant downcast_mut must fail cleanly, not alias or hang"
        );

        SHARED_ALIAS.with(|a| *a.borrow_mut() = None);
    }

    // ------------------------------------------------------------------
    // WAI-ARIA combobox (APG): typing clears the active option; the list
    // closes when the field loses focus (Tab, Shift+Tab, a click elsewhere).
    // ------------------------------------------------------------------

    /// Types `typed` into the field of the PARENT dom (`fx`), sharing `data`
    /// with the popup's list - the one channel between the two windows.
    fn type_into_field(fx: &Fixture, data: &RefAny, typed: &str) -> Vec<CallbackChange> {
        let old = inner_of(&mut data.clone()).text;
        run(
            Env {
                styled: Some(fx.styled.clone()),
                changeset: Some(PendingTextEdit {
                    node: node(fx.text),
                    inserted_text: AzString::from(typed),
                    old_text: old,
                }),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_text_input(r, ci),
        )
        .1
    }

    /// Presses `key` on the field of the PARENT dom (`fx`).
    fn press_field(fx: &Fixture, data: &RefAny, key: VirtualKeyCode) -> Vec<CallbackChange> {
        run(
            Env {
                styled: Some(fx.styled.clone()),
                keycode: Some(key),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_key_down(r, ci),
        )
        .1
    }

    /// Runs the field's own `FocusLost` handler, as the engine does when
    /// focus leaves the field; panics when the field registers none.
    fn blur_field(fx: &Fixture, data: &RefAny) -> (Update, Vec<CallbackChange>) {
        let blur = EventFilter::Focus(FocusEventFilter::FocusLost);
        let handler = fx.styled.node_data.as_ref()[fx.field]
            .get_callbacks()
            .as_ref()
            .iter()
            .find(|cb| cb.event == blur)
            .map(|cb| cb.callback.clone())
            .expect("the field must close its list when it loses focus (a FocusLost handler)");
        run(
            Env {
                styled: Some(fx.styled.clone()),
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| Callback::from_core(handler).invoke(r, ci),
        )
    }

    /// APG: typing while an option is active clears it - the field's text is
    /// the value again. Enter then keeps what was typed and just closes the
    /// list; it no longer picks the option the list showed before the typing.
    #[test]
    fn typing_while_an_option_is_active_clears_it_so_enter_keeps_the_typed_text() {
        let items = ["a", "b", "c"];
        let fx = fixture(&items);
        let (mut styled, options) = popup_window_fixture(&items);
        mark_active(&mut styled, options[1]);
        let mut data = state(&items, "", true, 0);

        type_into_field(&fx, &data, "x");
        let (_, enter) = press_list(&styled, VirtualKeyCode::Return, &data);

        let inner = inner_of(&mut data);
        assert_eq!(inner.text.as_str(), "x", "the typed text is the value");
        assert_eq!(
            inner.selected, 0,
            "the option active before the typing was not picked"
        );
        assert_eq!(
            transient_writes(&enter),
            alloc::vec![(0, false)],
            "Enter closes the list (its root)"
        );
    }

    /// ...and the list's next arrow starts over, as from no active option:
    /// Down lands on the first option, not on the one after the stale one.
    #[test]
    fn after_typing_the_next_arrow_starts_over_from_no_active_option() {
        let items = ["a", "b", "c"];
        let fx = fixture(&items);
        let (mut styled, options) = popup_window_fixture(&items);
        mark_active(&mut styled, options[1]);
        let data = state(&items, "", true, 0);

        type_into_field(&fx, &data, "x");
        let (_, down) = press_list(&styled, VirtualKeyCode::Down, &data);
        assert_eq!(marked_active(&down), alloc::vec![options[0]]);
        assert_eq!(announced_selected(&down), alloc::vec![options[0]]);

        // Once an arrow made an option active again, it counts again.
        mark_active(&mut styled, options[0]);
        let mut data_after = data.clone();
        let (_, enter) = press_list(&styled, VirtualKeyCode::Return, &data);
        assert_eq!(transient_writes(&enter), alloc::vec![(0, false)]);
        assert_eq!(
            inner_of(&mut data_after).text.as_str(),
            "a",
            "Enter picked it"
        );
    }

    /// Deleting is typing too: Backspace clears the active option.
    #[test]
    fn backspace_while_an_option_is_active_clears_it_too() {
        let items = ["a", "b", "c"];
        let fx = fixture(&items);
        let (mut styled, options) = popup_window_fixture(&items);
        mark_active(&mut styled, options[2]);
        let mut data = state(&items, "xy", true, 0);

        press_field(&fx, &data, VirtualKeyCode::Back);
        press_list(&styled, VirtualKeyCode::Return, &data);

        let inner = inner_of(&mut data);
        assert_eq!(inner.text.as_str(), "x", "the edited text is the value");
        assert_eq!(inner.selected, 0, "the stale active option was not picked");
    }

    /// APG: the list closes when focus leaves the field - Tab, Shift+Tab, a
    /// click elsewhere - and the field says so.
    #[test]
    fn the_list_closes_when_the_field_loses_focus() {
        use azul_core::a11y::AccessibilityState::Collapsed;

        use crate::widgets::roving::test_support::announced_states;

        let fx = fixture(&["a", "b"]);
        let mut data = state(&["a", "b"], "a", true, 0);
        let (update, changes) = blur_field(&fx, &data);

        assert_eq!(update, Update::DoNothing);
        assert!(!inner_of(&mut data).open, "the list is closed");
        assert_eq!(transient_writes(&changes), alloc::vec![(fx.popup, false)]);
        assert_eq!(
            announced_states(&changes),
            alloc::vec![(node(fx.field), alloc::vec![Collapsed])],
            "the field says its list closed"
        );
        assert!(text_writes(&changes).is_empty(), "the value is left alone");
        assert_eq!(inner_of(&mut data).text.as_str(), "a");
    }

    /// Losing focus with the list already closed changes nothing.
    #[test]
    fn losing_focus_with_the_list_closed_changes_nothing() {
        let fx = fixture(&["a", "b"]);
        let data = state(&["a", "b"], "", false, 0);
        let (update, changes) = blur_field(&fx, &data);
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "{changes:?}");
    }

    /// Tab closes the list even when it has nowhere else to go (the field
    /// is the window's only stop, so it keeps focus and no blur follows) -
    /// and it stays Tab: focus moves on, the key is not consumed.
    #[test]
    fn tab_in_the_field_closes_its_list_and_still_moves_focus() {
        let fx = fixture(&["a", "b"]);
        let mut data = state(&["a", "b"], "", true, 0);
        let changes = press_field(&fx, &data, VirtualKeyCode::Tab);

        assert!(!inner_of(&mut data).open, "the list is closed");
        assert_eq!(transient_writes(&changes), alloc::vec![(fx.popup, false)]);
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, CallbackChange::PreventDefault)),
            "Tab still moves focus"
        );
    }

    // ------------------------------------------------------------------
    // Suggestions the app rebuilds (the reference picker): the list stays
    // open across the app's rebuilds, options carry a detail line, the
    // list can say something that is not an option, typing opens it.
    // ------------------------------------------------------------------

    /// The app rebuilt the combobox (its payload says "closed") while the
    /// ENGINE holds the popup open: one click closes it. It used to take
    /// two - the stale flag "opened" the open list first.
    #[test]
    fn a_click_closes_a_list_the_engine_holds_open_after_a_rebuild() {
        let fx = fixture(&["a", "b"]);
        let mut data = state(&["a", "b"], "", false, 0);
        let (_, changes) = run(
            Env {
                styled: Some(fx.styled.clone()),
                forced_open: alloc::vec![fx.popup],
                ..Env::default()
            },
            fx.field,
            data.clone(),
            |r, ci| on_combobox_toggle(r, ci),
        );
        assert_eq!(transient_writes(&changes), alloc::vec![(fx.popup, false)]);
        assert!(!inner_of(&mut data).open);
    }

    /// The text of every node under `node`, in order.
    fn texts_under(node: &Dom) -> Vec<String> {
        let mut out = Vec::new();
        if let NodeType::Text(t) = node.root.get_node_type() {
            out.push(t.as_str().to_string());
        }
        for child in node.children.as_ref() {
            out.extend(texts_under(child));
        }
        out
    }

    /// Every node of `dom` carrying `class`, in order.
    fn all_with_class<'a>(dom: &'a Dom, class: &str) -> Vec<&'a Dom> {
        let mut out = Vec::new();
        if has_class(dom, class) {
            out.push(dom);
        }
        for child in dom.children.as_ref() {
            out.extend(all_with_class(child, class));
        }
        out
    }

    #[test]
    fn an_option_shows_its_detail_line_under_its_label() {
        let dom = ComboBox::new(sv(&["ACME GmbH", "Globex"]))
            .with_item_details(sv(&["Customer 1042, Berlin", ""]))
            .dom();
        let options = all_with_class(&dom, COMBOBOX_OPTION_CLASS_NAME);
        assert_eq!(options.len(), 2, "still one option per item");
        assert_eq!(
            texts_under(options[0]),
            alloc::vec![
                String::from("ACME GmbH"),
                String::from("Customer 1042, Berlin")
            ]
        );
        assert_eq!(texts_under(options[1]), alloc::vec![String::from("Globex")]);
    }

    #[test]
    fn the_status_line_follows_the_options_and_is_not_one() {
        let dom = ComboBox::new(sv(&["a", "b"]))
            .with_status(AzString::from_const_str("Searching..."))
            .dom();
        let list = all_with_class(&dom, "__azul-native-combobox-list")[0];
        let kids = list.children.as_ref();
        assert_eq!(kids.len(), 3, "two options, then the status");
        assert_eq!(texts_under(&kids[2]), alloc::vec![String::from("Searching...")]);
        assert!(
            !has_class(&kids[2], COMBOBOX_OPTION_CLASS_NAME),
            "the status is no option: no click, no active state"
        );
        assert!(kids[2].root.get_callbacks().as_ref().is_empty());
    }

    #[test]
    fn typing_opens_the_closed_list_when_asked_to() {
        let fx = fixture(&["a", "b"]);
        let data = RefAny::new(ComboBoxStateWrapper {
            items: sv(&["a", "b"]),
            open_on_type: true,
            ..ComboBoxStateWrapper::default()
        });
        let changes = type_into_field(&fx, &data, "a");
        assert_eq!(transient_writes(&changes), alloc::vec![(fx.popup, true)]);
        assert!(inner_of(&mut data.clone()).open);
        // Without the flag typing leaves the list alone (as before).
        let plain = state(&["a", "b"], "", false, 0);
        let changes = type_into_field(&fx, &plain, "a");
        assert!(transient_writes(&changes).is_empty());
    }
}

#[cfg(test)]
mod theme_tests {
    //! The combobox takes a theme like every other widget: the field, its
    //! arrow, the options list and its rows are built from the skin of the
    //! theme it carries - and, with none, it follows the app theme. Flat is the
    //! established look; flora is a field of flora paper over a leaf.

    use azul_core::dom::Dom;
    use azul_css::{
        dynamic_selector::{CssPropertyWithConditions, PseudoStateType},
        props::{basic::color::ColorU, property::CssProperty, style::StyleTextColor},
    };

    use super::*;
    use crate::widgets::themes::{flora, theme_checks as tc, OptionUiTheme, UiTheme};

    const FLAT: &str = "__azul-theme-flat";
    const FLORA: &str = "__azul-theme-flora";

    fn items() -> StringVec {
        StringVec::from_vec(alloc::vec![AzString::from("One"), AzString::from("Two")])
    }

    fn combo(theme: Option<UiTheme>) -> Dom {
        let c = ComboBox::new(items()).with_accessibility_name("Pick");
        match theme {
            Some(t) => c.with_theme(t).dom(),
            None => c.dom(),
        }
    }

    fn field(dom: &Dom) -> &Dom {
        tc::find(dom, "__azul-native-combobox-input").expect("the combobox has a field")
    }

    fn list(dom: &Dom) -> &Dom {
        tc::find(dom, "__azul-native-combobox-list").expect("the combobox has a list")
    }

    fn bg(node: &Dom, dark: bool) -> Option<ColorU> {
        tc::background(node, dark).and_then(|p| tc::bg_color(&p))
    }

    #[test]
    fn a_combobox_without_a_theme_follows_the_app_theme_flat_by_default() {
        let c = ComboBox::new(items());
        assert_eq!(c.theme, OptionUiTheme::None, "no opinion until the app picks one");
        assert!(tc::has_class(&combo(None), FLAT));
        let dom = {
            let _app = azul_core::app_theme::ThemeScope::enter(AzString::from_const_str("flora"));
            combo(None)
        };
        assert!(tc::has_class(&dom, FLORA), "built for flora, it is flora's");
        assert!(!tc::has_class(&dom, FLAT));
    }

    #[test]
    fn set_theme_and_with_theme_agree() {
        let mut a = ComboBox::new(items());
        a.set_theme(UiTheme::Flora);
        assert_eq!(a.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(a, ComboBox::new(items()).with_theme(UiTheme::Flora));
    }

    #[test]
    fn a_flat_combobox_keeps_its_established_field_and_list() {
        let dom = combo(Some(UiTheme::Flat));
        assert!(tc::has_class(&dom, FLAT));
        let f = field(&dom);
        assert_eq!(bg(f, false), Some(ColorU::rgb(255, 255, 255)), "white field");
        assert_eq!(
            tc::border_top_color(f, false, None),
            Some(ColorU::rgb(172, 172, 172)),
            "the #acacac hairline"
        );
        assert_eq!(bg(list(&dom), false), Some(ColorU::rgb(255, 255, 255)));
    }

    #[test]
    fn a_flora_combobox_is_a_field_of_flora_paper_over_a_leaf() {
        let dom = combo(Some(UiTheme::Flora));
        assert!(tc::has_class(&dom, FLORA));
        let f = field(&dom);
        assert_eq!(bg(f, false), Some(flora::LIGHT_FLD), "the field's paper by day");
        assert_eq!(bg(f, true), Some(flora::DARK_SUR), "flora's night field");
        assert_eq!(tc::border_top_color(f, false, None), Some(flora::LIGHT_BD2));
        assert_eq!(tc::border_top_color(f, true, None), Some(flora::DARK_BD));
        assert_eq!(tc::text_color(f, false), Some(flora::LIGHT_INK));
        assert_eq!(tc::text_color(f, true), Some(flora::DARK_INK));
        let l = list(&dom);
        assert_eq!(bg(l, false), Some(flora::LIGHT_SUR), "the list is a leaf");
        assert_eq!(bg(l, true), Some(flora::DARK_SUR));
        assert_eq!(tc::border_top_color(l, true, None), Some(flora::DARK_BD2));
        for row in tc::find_all(&dom, "__azul-native-combobox-option") {
            assert_eq!(tc::text_color(row, false), Some(flora::LIGHT_INK));
            assert_eq!(tc::text_color(row, true), Some(flora::DARK_INK));
        }
    }

    #[test]
    fn every_combobox_tab_stop_is_ringed_in_every_theme_and_mode() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = combo(Some(theme));
            // The field is the one stop: the options are never focused (the
            // field keeps focus and the list moves its ACTIVE option).
            assert_eq!(tc::focusable(&dom).len(), 1, "{theme:?}: the field alone");
            tc::assert_theme_invariants(&format!("combobox {theme:?}"), &dom);
        }
    }

    #[test]
    fn a_flora_focus_ring_lifts_to_the_glow_in_the_dark() {
        let dom = combo(Some(UiTheme::Flora));
        let focus = Some(PseudoStateType::Focus);
        assert_eq!(tc::border_top_color(field(&dom), false, focus), Some(flora::LIGHT_ACC));
        assert_eq!(tc::border_top_color(field(&dom), true, focus), Some(flora::DARK_GLOW));
    }

    #[test]
    fn the_theme_changes_the_look_not_the_accessibility_tree() {
        let flat = combo(Some(UiTheme::Flat));
        let flora_dom = combo(Some(UiTheme::Flora));
        assert!(!tc::a11y_outline(&flat).is_empty());
        assert_eq!(tc::a11y_outline(&flat), tc::a11y_outline(&flora_dom));
    }

    #[test]
    fn a_caller_field_style_wins_over_either_theme() {
        let own = CssPropertyWithConditionsVec::from_vec(alloc::vec![
            CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
                inner: ColorU::rgb(1, 2, 3),
            })),
        ]);
        for theme in [None, Some(UiTheme::Flat), Some(UiTheme::Flora)] {
            let mut c = ComboBox::new(items());
            c.field_style = OptionCssPropertyWithConditionsVec::Some(own.clone());
            if let Some(t) = theme {
                c.set_theme(t);
            }
            let dom = c.dom();
            let props: alloc::vec::Vec<CssPropertyWithConditions> = field(&dom)
                .root
                .style
                .iter_inline_properties()
                .map(|(p, c)| CssPropertyWithConditions {
                    property: p.clone(),
                    apply_if: c.clone(),
                })
                .collect();
            assert_eq!(props, own.as_ref().to_vec(), "{theme:?}");
        }
    }

    #[test]
    fn the_style_resolvers_answer_for_the_theme() {
        let flora_combo = ComboBox::new(items()).with_theme(UiTheme::Flora);
        assert!(flora_combo
            .resolved_field_style()
            .as_ref()
            .iter()
            .any(|p| tc::bg_color(&p.property) == Some(flora::LIGHT_FLD)));
        let flat_combo = ComboBox::new(items()).with_theme(UiTheme::Flat);
        assert_eq!(
            flat_combo.resolved_field_style(),
            CssPropertyWithConditionsVec::from_vec(
                [
                    COMBOBOX_FIELD_BASE,
                    COMBOBOX_INPUT_STYLE,
                    &crate::widgets::themes::decl::touch_target_floor(),
                ]
                .concat()
            ),
            "flat's field: the widget's structure, then flat's skin, then a finger's room on a phone"
        );
    }

    /// R5: the widget's structure (display, flex, alignment, cursor, ...) is
    /// the same in every theme, so it is declared ONCE, outside every
    /// `@theme` block - it holds under flat, flora and any theme to come. A
    /// theme's block carries only its skin.
    #[test]
    fn a_combobox_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::theme_blocks::checks::{under, BOTH};
        for theme in BOTH {
            for open in [false, true] {
                let dom = under(theme, || {
                    let mut c = ComboBox::new(items()).with_accessibility_name("Pick");
                    c.combo_state.inner.open = open;
                    c.combo_state.inner.selected = 1;
                    c.dom()
                });
                tc::assert_structure_is_shared(
                    &format!("combobox (open: {open}) built for {}", theme.name()),
                    &dom,
                    &[],
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "combobox_cap_test.rs"]
mod combobox_cap_test;
