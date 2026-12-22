//! Multi-line text input (text area) widget.
//!
//! A multi-line sibling of [`crate::widgets::text_input::TextInput`], built on
//! the same flow: the container is a `contenteditable` host carrying the tab
//! index and the focus callbacks, so the engine's `TextEditManager` owns the
//! caret, the selection and the buffer, and edits run through
//! `record_text_input` / `apply_text_changeset`. Caret and selection are
//! display-list items driven by that manager; the widget emits no cursor node.
//!
//! Value and placeholder are `<p>` blocks wrapping a bare text node — a
//! [`NodeType::Text`](azul_core::dom::NodeType::Text) node is always
//! inline-level and owns no rect, so box-model properties on one are inert.
//! Line wrapping relies on the text layout honouring `white-space: pre-wrap`.
//!
//! [`TextAreaState`] is a *mirror* of the engine's state, refreshed from its
//! changesets so the public callbacks keep the shape existing hosts bind
//! against. The widget reuses [`TextInput`]'s [`OnTextInputReturn`] /
//! [`TextInputValid`] return types for its `on_text_input` callback so existing
//! host bindings and validation logic apply unchanged; a `TextInputValid::No`
//! answer turns into `CallbackInfo::prevent_default`, which stops the engine
//! from applying the edit it recorded.
//!
//! KNOWN GAP: caret-relative *deletion* (Backspace/Delete) and Enter are engine
//! default actions and the mirror cannot see their result, because the engine
//! exposes no post-apply text for a node whose value sits under a block
//! wrapper. Enter in a contenteditable host records a structural block split
//! rather than inserting a `'\n'` into the buffer, so a multi-paragraph value
//! no longer round-trips through [`TextAreaState::get_text`] as newlines.
//!
//! Key types: [`TextArea`], [`TextAreaState`], [`TextAreaOnTextInput`],
//! [`TextAreaOnVirtualKeyDown`], [`TextAreaOnFocusLost`].

use alloc::{string::String, vec::Vec};

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{Dom, DomNodeId},
    refany::RefAny,
};
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{ColorU, StyleFontFamily, StyleFontFamilyVec, StyleFontSize},
        layout::{
            LayoutBoxSizing, LayoutDisplay, LayoutFlexGrow, LayoutHeight, LayoutLeft,
            LayoutMinHeight, LayoutOverflow, LayoutPaddingBottom, LayoutPaddingLeft,
            LayoutPaddingRight, LayoutPaddingTop, LayoutPosition, LayoutTop,
        },
        property::{CssProperty, StyleWhiteSpaceValue},
        style::{
            BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
            LayoutBorderTopWidth, StyleBackgroundContent, StyleBackgroundContentVec,
            StyleBorderBottomColor, StyleBorderBottomStyle, StyleBorderLeftColor,
            StyleBorderLeftStyle, StyleBorderRightColor, StyleBorderRightStyle,
            StyleBorderTopColor, StyleBorderTopStyle, StyleCursor, StyleOpacity, StyleTextAlign,
            StyleTextColor, StyleWhiteSpace,
        },
    },
    AzString, OptionString, U32Vec,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::text_input::{OnTextInputReturn, TextInputValid},
};

// ---- colours ----
static BACKGROUND_COLOR: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
}; // white
static COLOR_9B9B9B: ColorU = ColorU {
    r: 155,
    g: 155,
    b: 155,
    a: 255,
}; // #9b9b9b border
static COLOR_4286F4: ColorU = ColorU {
    r: 66,
    g: 134,
    b: 244,
    a: 255,
}; // #4286f4 focus/hover
static COLOR_4C4C4C: ColorU = ColorU {
    r: 76,
    g: 76,
    b: 76,
    a: 255,
}; // #4C4C4C text

static BACKGROUND_THEME_LIGHT: &[StyleBackgroundContent] =
    &[StyleBackgroundContent::Color(BACKGROUND_COLOR)];
const BACKGROUND_COLOR_LIGHT: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(BACKGROUND_THEME_LIGHT);

const SANS_SERIF_STR: &str = "system:ui";
const SANS_SERIF: AzString = AzString::from_const_str(SANS_SERIF_STR);
static SANS_SERIF_FAMILIES: &[StyleFontFamily] = &[StyleFontFamily::System(SANS_SERIF)];
const SANS_SERIF_FAMILY: StyleFontFamilyVec =
    StyleFontFamilyVec::from_const_slice(SANS_SERIF_FAMILIES);

/// Minimum height of the editable area (~4 lines).
const MIN_HEIGHT_PX: isize = 64;

// -- container style (cross-platform single style) --
pub static TEXT_AREA_CONTAINER_PROPS: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Text)),
    CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(
        MIN_HEIGHT_PX,
    ))),
    // A DEFINITE height, not just a floor. A `<textarea>` in a browser is sized
    // by its `rows`, never by its content — and that is exactly what makes it
    // scroll. With `height: auto` the flex path (Taffy, which has no equivalent
    // of the block path's `skip_expansion` guard in solver3/cache.rs) grew this
    // box to its max-content height inside an auto-height flex column, so the
    // text NEVER overflowed: no overflow means no scroll node is registered
    // (scroll_registration.rs bails on `!needs_vertical && !needs_horizontal`),
    // and a wheel over the textarea therefore found no scrollable node under
    // the pointer and chained straight to the page. `flex-grow: 1` above still
    // lets it stretch inside a definite-height column.
    CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(
        MIN_HEIGHT_PX,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(13))),
    CssPropertyWithConditions::simple(CssProperty::const_background_content(
        BACKGROUND_COLOR_LIGHT,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
        inner: COLOR_4C4C4C,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_padding_left(
        LayoutPaddingLeft::const_px(4),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(
        LayoutPaddingRight::const_px(4),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_top(LayoutPaddingTop::const_px(
        4,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
        LayoutPaddingBottom::const_px(4),
    )),
    // border: 1px inset #9b9b9b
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
        inner: BorderStyle::Inset,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
        StyleBorderBottomStyle {
            inner: BorderStyle::Inset,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_style(StyleBorderLeftStyle {
        inner: BorderStyle::Inset,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
        StyleBorderRightStyle {
            inner: BorderStyle::Inset,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_color(StyleBorderTopColor {
        inner: COLOR_9B9B9B,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_color(
        StyleBorderBottomColor {
            inner: COLOR_9B9B9B,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_color(StyleBorderLeftColor {
        inner: COLOR_9B9B9B,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_color(
        StyleBorderRightColor {
            inner: COLOR_9B9B9B,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    // `auto`, not `scroll`: the web-model textarea shows a scrollbar only
    // once the content overflows — an EMPTY field with a permanent track +
    // full-length thumb was the reported artifact.
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Auto)),
    CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Left)),
    CssPropertyWithConditions::simple(CssProperty::const_font_family(SANS_SERIF_FAMILY)),
    // Preserve newlines + wrap long lines.
    CssPropertyWithConditions::simple(CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
        StyleWhiteSpace::PreWrap,
    ))),
    // Hover and focus border states are NOT here. They live in the theme
    // modules (`flat::FIELD_BORDER_STATES`, `flora::FIELD_BORDER_STATES`) and
    // are appended by `flat::text_area` / `flora::text_area`, because the dark
    // half of each pair needs the theme's `DARK_ACC` — a colour this file cannot
    // see. Declared here, they could only ever name the light-mode blue, which
    // is why a hovered field kept its light ring on a dark surface.
];

// -- label style (the `<p>` block wrapping the multi-line value) --
pub static TEXT_AREA_LABEL_PROPS: &[CssPropertyWithConditions] = &[
    // See text_input: the prompt's colour through the `::placeholder`
    // cascade, overridable by any app rule.
    CssPropertyWithConditions::on_placeholder(CssProperty::const_text_color(StyleTextColor {
        inner: COLOR_9B9B9B,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Block)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(13))),
    CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
        inner: COLOR_4C4C4C,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_font_family(SANS_SERIF_FAMILY)),
    CssPropertyWithConditions::simple(CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
        StyleWhiteSpace::PreWrap,
    ))),
];

/// Multi-line text input widget.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct TextArea {
    /// Wrapped multi-line text buffer, cursor, and editing callbacks.
    pub text_area_state: TextAreaStateWrapper,
    /// Optional custom CSS properties applied to the outer container.
    pub container_style: OptionCssPropertyWithConditionsVec,
    /// Optional custom CSS properties applied to the inner text element.
    pub label_style: OptionCssPropertyWithConditionsVec,
    /// Accessible label exposed to assistive technology via the widget's generated accessibility declaration.
    pub accessibility_name: OptionString,
    /// Optional `UiTheme` override (`None` follows the window/app theme).
    pub theme: crate::widgets::themes::OptionUiTheme,
}

/// Editable state of a text area (text buffer + cursor position).
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct TextAreaState {
    /// The text buffer as `Vec<char>` (newlines included).
    pub text: U32Vec,
    /// Optional hint text displayed when the buffer is empty.
    pub placeholder: OptionString,
    /// Maximum character length accepted by the text area.
    pub max_len: usize,
    /// Zero-based cursor index within the multi-line text buffer.
    pub cursor_pos: usize,
}

/// `TextAreaState` together with optional user callbacks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct TextAreaStateWrapper {
    /// Current inner widget state struct passed to `TextAreaState` callbacks.
    pub inner: TextAreaState,
    /// Optional callback fired when text changes.
    pub on_text_input: OptionTextAreaOnTextInput,
    /// Optional callback fired when focus leaves the text area.
    pub on_focus_lost: OptionTextAreaOnFocusLost,
    /// Whether text state updates before firing `on_focus_lost`.
    pub update_text_area_before_calling_focus_lost_fn: bool,
    /// Optional callback fired on virtual key press.
    // appended at the END of the repr(C) struct for ABI stability
    pub on_virtual_key_down: OptionTextAreaOnVirtualKeyDown,
}

// -- callbacks --

/// Invoked on each text edit. Returns whether the edit is valid (reusing
/// `TextInput`'s `OnTextInputReturn`).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `TextAreaState` reflecting the latest user interaction.
///
/// # Returns
///
/// `OnTextInputReturn` combining an `Update` action with whether the text edit is accepted (`update: Update::RefreshDom`, `valid: TextInputValid::Yes`).
pub type TextAreaOnTextInputCallbackType =
    extern "C" fn(RefAny, CallbackInfo, TextAreaState) -> OnTextInputReturn;
impl_widget_callback!(
    TextAreaOnTextInput,
    OptionTextAreaOnTextInput,
    TextAreaOnTextInputCallback,
    TextAreaOnTextInputCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        TextAreaOnTextInputCallback,
    info_ty:        CallbackInfo,
    return_ty:      OnTextInputReturn,
    default_ret:    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes },
    invoker_static: TEXT_AREA_ON_TEXT_INPUT_INVOKER,
    invoker_ty:     AzTextAreaOnTextInputCallbackInvoker,
    thunk_fn:       az_text_area_on_text_input_callback_thunk,
    setter_fn:      AzApp_setTextAreaOnTextInputCallbackInvoker,
    from_handle_fn: AzTextAreaOnTextInputCallback_createFromHostHandle,
    from_handle_byref_fn: AzTextAreaOnTextInputCallback_createFromHostHandleByref,
    extra_args:     [ state: TextAreaState ],
}

/// Invoked on every virtual-key press while the text area is focused (reusing
/// `TextInput`'s `OnTextInputReturn`).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `TextAreaState` reflecting the latest user interaction.
///
/// # Returns
///
/// `OnTextInputReturn` combining an `Update` action with whether the text edit is accepted (`update: Update::RefreshDom`, `valid: TextInputValid::Yes`).
pub type TextAreaOnVirtualKeyDownCallbackType =
    extern "C" fn(RefAny, CallbackInfo, TextAreaState) -> OnTextInputReturn;
impl_widget_callback!(
    TextAreaOnVirtualKeyDown,
    OptionTextAreaOnVirtualKeyDown,
    TextAreaOnVirtualKeyDownCallback,
    TextAreaOnVirtualKeyDownCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        TextAreaOnVirtualKeyDownCallback,
    info_ty:        CallbackInfo,
    return_ty:      OnTextInputReturn,
    default_ret:    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes },
    invoker_static: TEXT_AREA_ON_VIRTUAL_KEY_DOWN_INVOKER,
    invoker_ty:     AzTextAreaOnVirtualKeyDownCallbackInvoker,
    thunk_fn:       az_text_area_on_virtual_key_down_callback_thunk,
    setter_fn:      AzApp_setTextAreaOnVirtualKeyDownCallbackInvoker,
    from_handle_fn: AzTextAreaOnVirtualKeyDownCallback_createFromHostHandle,
    from_handle_byref_fn: AzTextAreaOnVirtualKeyDownCallback_createFromHostHandleByref,
    extra_args:     [ state: TextAreaState ],
}

/// Invoked when the text area loses focus.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `TextAreaState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type TextAreaOnFocusLostCallbackType =
    extern "C" fn(RefAny, CallbackInfo, TextAreaState) -> Update;
impl_widget_callback!(
    TextAreaOnFocusLost,
    OptionTextAreaOnFocusLost,
    TextAreaOnFocusLostCallback,
    TextAreaOnFocusLostCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        TextAreaOnFocusLostCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: TEXT_AREA_ON_FOCUS_LOST_INVOKER,
    invoker_ty:     AzTextAreaOnFocusLostCallbackInvoker,
    thunk_fn:       az_text_area_on_focus_lost_callback_thunk,
    setter_fn:      AzApp_setTextAreaOnFocusLostCallbackInvoker,
    from_handle_fn: AzTextAreaOnFocusLostCallback_createFromHostHandle,
    from_handle_byref_fn: AzTextAreaOnFocusLostCallback_createFromHostHandleByref,
    extra_args:     [ state: TextAreaState ],
}

impl Default for TextAreaState {
    fn default() -> Self {
        Self {
            text: Vec::new().into(),
            placeholder: None.into(),
            // Unlimited, like a browser <textarea> without `maxlength`. The
            // old default was an arbitrary 1000 that nothing enforced; now
            // that typing past `max_len` is vetoed (default_on_text_input),
            // keeping it would have silently capped every existing area.
            max_len: usize::MAX,
            cursor_pos: 0,
        }
    }
}

impl TextAreaState {
    /// Reconstructs the (multi-line) string, including `'\n'` characters.
    #[must_use]
    pub fn get_text(&self) -> String {
        self.text
            .iter()
            .filter_map(|c| core::char::from_u32(*c))
            .collect()
    }
}

impl Default for TextAreaStateWrapper {
    fn default() -> Self {
        Self {
            inner: TextAreaState::default(),
            on_text_input: None.into(),
            on_focus_lost: None.into(),
            update_text_area_before_calling_focus_lost_fn: true,
            on_virtual_key_down: None.into(),
        }
    }
}

impl Default for TextArea {
    fn default() -> Self {
        Self {
            text_area_state: TextAreaStateWrapper::default(),
            container_style: OptionCssPropertyWithConditionsVec::None,
            label_style: OptionCssPropertyWithConditionsVec::None,
            accessibility_name: OptionString::None,
            // No opinion: the area follows the app theme (`dom`).
            theme: crate::widgets::themes::OptionUiTheme::None,
        }
    }
}

impl TextArea {
    /// The container style this widget renders with.
    ///
    /// `None` means no opinion, so the widget's default applies — the same
    /// answer both themes give, asked in one place.
    #[must_use]
    pub fn resolved_container_style(&self) -> CssPropertyWithConditionsVec {
        self.container_style
            .clone()
            .into_option()
            .unwrap_or_else(|| {
                CssPropertyWithConditionsVec::from_const_slice(TEXT_AREA_CONTAINER_PROPS)
            })
    }

    /// The label style this widget renders with.
    ///
    /// `None` means no opinion, so the widget's default applies — the same
    /// answer both themes give, asked in one place.
    #[must_use]
    pub fn resolved_label_style(&self) -> CssPropertyWithConditionsVec {
        self.label_style.clone().into_option().unwrap_or_else(|| {
            CssPropertyWithConditionsVec::from_const_slice(TEXT_AREA_LABEL_PROPS)
        })
    }

    /// Name this control for assistive technology.
    #[must_use]
    pub fn with_accessibility_name<S: Into<AzString>>(mut self, name: S) -> Self {
        self.accessibility_name = Some(name.into()).into();
        self
    }

    /// Creates an empty multi-line `TextArea` widget.
    ///
    /// # Returns
    ///
    /// A newly constructed `TextArea` instance ready for configuration or use.
    #[must_use]
    pub fn create() -> Self {
        Self::default()
    }

    /// Sets the (multi-line) text. Newlines in `text` are preserved.
    #[allow(clippy::needless_pass_by_value)] // public by-value setter; builder with_text moves the
                                             // arg in
    pub fn set_text(&mut self, text: AzString) {
        self.text_area_state.inner.text = text
            .as_str()
            .chars()
            .map(|c| c as u32)
            .collect::<Vec<_>>()
            .into();
    }

    /// Sets initial multi-line text content and returns `self`.
    #[must_use]
    pub fn with_text(mut self, text: AzString) -> Self {
        self.set_text(text);
        self
    }

    /// Sets the widget theme (uses the default UI theme when unset).
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets placeholder text shown when the text area is empty.
    pub fn set_placeholder(&mut self, placeholder: AzString) {
        self.text_area_state.inner.placeholder = Some(placeholder).into();
    }

    /// Sets placeholder text and returns `self`.
    #[must_use]
    pub fn with_placeholder(mut self, placeholder: AzString) -> Self {
        self.set_placeholder(placeholder);
        self
    }

    /// Registers a callback fired on text edits inside the text area.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TextAreaOnTextInputCallback` invoked by `TextArea::set_on_text_input` (`TextAreaOnTextInputCallback` callback wrapper).
    pub fn set_on_text_input<C: Into<TextAreaOnTextInputCallback>>(
        &mut self,
        refany: RefAny,
        callback: C,
    ) {
        self.text_area_state.on_text_input = Some(TextAreaOnTextInput {
            callback: callback.into(),
            refany,
        })
        .into();
    }

    /// Attaches an `on_text_input` callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TextAreaOnTextInputCallback` invoked by `TextArea::with_on_text_input` (`TextAreaOnTextInputCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `TextArea` with `on text input` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_text_input<C: Into<TextAreaOnTextInputCallback>>(
        mut self,
        refany: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_text_input(refany, callback);
        self
    }

    /// Registers a callback fired on key press while focused.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TextAreaOnVirtualKeyDownCallback` invoked by `TextArea::set_on_virtual_key_down` (`TextAreaOnVirtualKeyDownCallback` callback wrapper).
    pub fn set_on_virtual_key_down<C: Into<TextAreaOnVirtualKeyDownCallback>>(
        &mut self,
        refany: RefAny,
        callback: C,
    ) {
        self.text_area_state.on_virtual_key_down = Some(TextAreaOnVirtualKeyDown {
            callback: callback.into(),
            refany,
        })
        .into();
    }

    /// Attaches an `on_virtual_key_down` callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TextAreaOnVirtualKeyDownCallback` invoked by `TextArea::with_on_virtual_key_down` (`TextAreaOnVirtualKeyDownCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `TextArea` with `on virtual key down` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_virtual_key_down<C: Into<TextAreaOnVirtualKeyDownCallback>>(
        mut self,
        refany: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_virtual_key_down(refany, callback);
        self
    }

    /// Registers a callback fired when focus leaves the text area.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TextAreaOnFocusLostCallback` invoked by `TextArea::set_on_focus_lost` (`TextAreaOnFocusLostCallback` callback wrapper).
    pub fn set_on_focus_lost<C: Into<TextAreaOnFocusLostCallback>>(
        &mut self,
        refany: RefAny,
        callback: C,
    ) {
        self.text_area_state.on_focus_lost = Some(TextAreaOnFocusLost {
            callback: callback.into(),
            refany,
        })
        .into();
    }

    /// Attaches an `on_focus_lost` callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `TextAreaOnFocusLostCallback` invoked by `TextArea::with_on_focus_lost` (`TextAreaOnFocusLostCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `TextArea` with `on focus lost` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_focus_lost<C: Into<TextAreaOnFocusLostCallback>>(
        mut self,
        refany: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_focus_lost(refany, callback);
        self
    }

    /// Sets custom CSS properties on the outer container.
    pub fn set_container_style(&mut self, style: CssPropertyWithConditionsVec) {
        self.container_style = OptionCssPropertyWithConditionsVec::Some(style);
    }

    /// Sets custom CSS properties on the outer container and returns `self`.
    #[must_use]
    pub fn with_container_style(mut self, style: CssPropertyWithConditionsVec) -> Self {
        self.set_container_style(style);
        self
    }

    /// Sets custom CSS properties on the inner text label element (the text and the hint).
    pub fn set_label_style(&mut self, style: CssPropertyWithConditionsVec) {
        self.label_style = OptionCssPropertyWithConditionsVec::Some(style);
    }

    /// Sets custom CSS properties on the inner text label element and returns `self`.
    #[must_use]
    pub fn with_label_style(mut self, style: CssPropertyWithConditionsVec) -> Self {
        self.set_label_style(style);
        self
    }

    /// Swaps `self` with a default `TextArea` and returns the previous instance.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::default();
        core::mem::swap(&mut s, self);
        s
    }

    /// Renders the multi-line text area into a `Dom` subtree.
    ///
    /// - Places `contenteditable`, tab index, and focus callbacks on the outer container because focus events do not bubble; emits only two `<p>` child blocks wrapping bare text nodes (no synthetic caret node).
    /// - When `theme` is `None` (default), includes both `flat` and `flora` theme blocks via `themes::theme_blocks::follow_app_theme`.
    ///
    /// # Returns
    ///
    /// Rendered `Dom` subtree for this `TextArea`.
    #[must_use]
    pub fn dom(self) -> Dom {
        use crate::widgets::themes::{flat, flora, theme_blocks, UiTheme};
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(UiTheme::Flat) => flat::text_area(self),
            Some(UiTheme::Flora) => flora::text_area(self),
            None => theme_blocks::follow_app_theme(self, flat::text_area, flora::text_area),
        })
    }
}

/// The value `<p>` - the editable line the engine paints the `placeholder`
/// attribute's prompt into while it is empty and unfocused.
///
/// Resolved through the same hierarchy hop the container's own layout
/// guarantees; a subtree of any other shape yields `None` and every handler
/// bails out. (Was `label_nodes`, returning an overlay node too, until the
/// prompt became an engine-painted attribute.)
fn value_node(info: &CallbackInfo) -> Option<DomNodeId> {
    let child = info.get_first_child(info.get_hit_node())?;
    // SHAPE GUARD: the value `<p>` always wraps exactly one text leaf, so a
    // childless first child means the hit node was NOT the container (it was
    // the value line itself, whose first child IS that leaf). The two-child
    // layout used to get this for free - `first child -> next sibling` walked
    // off the end - and a handler that mutates the buffer on a malformed
    // subtree silently diverges the model from the screen.
    let node = child.node.into_crate_internal()?;
    if info.get_children_count(child.dom, node) == 0 {
        return None;
    }
    Some(child)
}

/// Adopts the engine's text for `node` into the widget's mirror.
///
/// The engine owns the buffer, so its answer wins - an EMPTY answer too: it is
/// the text the user just cleared. `get_node_text_content` answers `None` for a
/// node it cannot read, and the read descends into the value `<p>`, so
/// `Some("")` is an empty text area. (`TextInput`'s `adopt_engine_text` is this
/// function's twin; both ignored an empty read over a non-empty mirror, so a
/// cleared field never reached the app's `on_text_input`.)
fn adopt_engine_text(state: &mut TextAreaState, info: &CallbackInfo, node: DomNodeId) {
    let Some(text) = crate::widgets::text_mirror::engine_text(info, node) else {
        return;
    };
    state.text = text.chars().map(|c| c as u32).collect::<Vec<_>>().into();
}

/// Mirrors the insertion the engine is about to apply (`text_mirror::insertion`:
/// a live selection is replaced, else the text goes in at the caret).
fn mirror_insertion(
    state: &mut TextAreaState,
    inserted: &str,
    caret: Option<usize>,
    selected: Option<(usize, usize)>,
) {
    let (next, cursor) =
        crate::widgets::text_mirror::insertion(&state.get_text(), inserted, caret, selected);
    state.text = next.chars().map(|c| c as u32).collect::<Vec<_>>().into();
    state.cursor_pos = cursor;
}

use crate::widgets::text_mirror::{engine_caret, engine_selected_bytes};

#[must_use]
pub extern "C" fn default_on_focus_received(
    mut text_area: RefAny,
    mut info: CallbackInfo,
) -> Update {
    let Some(mut text_area) = text_area.downcast_mut::<TextAreaStateWrapper>() else {
        return Update::DoNothing;
    };

    let text_area = &mut *text_area;

    let Some(_value) = value_node(&info) else {
        return Update::DoNothing;
    };

    let container = info.get_hit_node();
    adopt_engine_text(&mut text_area.inner, &info, container);

    // The prompt hides itself: the engine paints it only while the value is
    // empty AND unfocused, recomputed per display list.

    // The engine seeds the caret at the end of the value when focus lands on a
    // contenteditable host; the mirror follows it.
    let end_of_text = text_area.inner.text.len();
    text_area.inner.cursor_pos = engine_caret(&info, container).unwrap_or(end_of_text);

    Update::DoNothing
}

#[must_use]
pub extern "C" fn default_on_focus_lost(mut text_area: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut text_area) = text_area.downcast_mut::<TextAreaStateWrapper>() else {
        return Update::DoNothing;
    };

    let text_area = &mut *text_area;

    let Some(_value) = value_node(&info) else {
        return Update::DoNothing;
    };

    let container = info.get_hit_node();
    adopt_engine_text(&mut text_area.inner, &info, container);

    // The prompt reappears on its own once the blur lands.

    let text_area = &mut *text_area;
    let onfocuslost = &mut text_area.on_focus_lost;
    let inner = text_area.inner.clone();

    match onfocuslost.as_mut() {
        Some(TextAreaOnFocusLost { callback, refany }) => {
            callback.invoke(refany.clone(), info, inner)
        }
        None => Update::DoNothing,
    }
}

#[must_use]
pub extern "C" fn default_on_text_input(text_area: RefAny, info: CallbackInfo) -> Update {
    default_on_text_input_inner(text_area, info).unwrap_or(Update::DoNothing)
}

fn default_on_text_input_inner(mut text_area: RefAny, mut info: CallbackInfo) -> Option<Update> {
    let mut text_area = text_area.downcast_mut::<TextAreaStateWrapper>()?;

    // The engine records the edit before the callbacks run and applies it after
    // them; this handler only observes it and mirrors it into the widget state.
    // An `Input` WITHOUT a pending record is a post-edit NOTIFICATION: an edit
    // committed outside the record pipeline (deletion, the Enter line break,
    // programmatic edit) that is already applied — adopt it and inform the
    // user hook; `valid` cannot veto what already happened.
    let inserted_text = info
        .get_text_changeset()
        .map_or_default(|c| c.inserted_text.as_str().to_string());

    let _value = value_node(&info)?;
    let container = info.get_hit_node();

    if inserted_text.is_empty() {
        // Idempotent: a notification that changed nothing observable stays a
        // strict no-op, so the no-changeset pins keep holding.
        let before = text_area.inner.get_text();
        adopt_engine_text(&mut text_area.inner, &info, container);
        if text_area.inner.get_text() == before {
            return None;
        }
        let result = {
            let text_area = &mut *text_area;
            let inner_clone = text_area.inner.clone();
            match text_area.on_text_input.as_mut() {
                Some(TextAreaOnTextInput { callback, refany }) => {
                    callback.invoke(refany.clone(), info, inner_clone)
                }
                None => OnTextInputReturn {
                    update: Update::DoNothing,
                    valid: TextInputValid::Yes,
                },
            }
        };
        return Some(result.update);
    }

    let caret = engine_caret(&info, container);
    adopt_engine_text(&mut text_area.inner, &info, container);
    // The live selection the engine replaces with the typed text.
    let selected = engine_selected_bytes(&info, container, &text_area.inner.get_text());

    // maxlength: veto an insertion that would GROW the value past `max_len`
    // (counted in characters, the stored unit). Replacement-aware: the engine
    // deletes the live selection before inserting, so the prospective length
    // is current − selected + inserted. An edit that shrinks or holds the
    // length always passes, and a value pushed over the limit programmatically
    // (`set_text` is deliberately NOT capped) can still be edited back down.
    {
        let current = text_area.inner.get_text();
        let current_chars = current.chars().count();
        let selected_chars = selected.map_or(0, |(a, b)| current[a..b].chars().count());
        let prospective = current_chars
            .saturating_sub(selected_chars)
            .saturating_add(inserted_text.chars().count());
        if prospective > text_area.inner.max_len && prospective > current_chars {
            info.prevent_default();
            return Some(Update::DoNothing);
        }
    }

    let result = {
        let text_area = &mut *text_area;
        let ontextinput = &mut text_area.on_text_input;

        // inner_clone has the new (would-be) text
        let mut inner_clone = text_area.inner.clone();
        mirror_insertion(&mut inner_clone, &inserted_text, caret, selected);

        match ontextinput.as_mut() {
            Some(TextAreaOnTextInput { callback, refany }) => {
                callback.invoke(refany.clone(), info, inner_clone)
            }
            None => OnTextInputReturn {
                update: Update::DoNothing,
                valid: TextInputValid::Yes,
            },
        }
    };

    if result.valid == TextInputValid::Yes {
        // No placeholder bookkeeping: the first accepted character makes the
        // value non-empty and the engine stops painting the prompt.
        mirror_insertion(&mut text_area.inner, &inserted_text, caret, selected);
    } else {
        // The engine applies the recorded changeset once the callbacks return,
        // unless one of them vetoes it.
        info.prevent_default();
    }

    Some(result.update)
}

#[must_use]
pub extern "C" fn default_on_virtual_key_down(text_area: RefAny, info: CallbackInfo) -> Update {
    default_on_virtual_key_down_inner(text_area, info).unwrap_or(Update::DoNothing)
}

fn default_on_virtual_key_down_inner(
    mut text_area: RefAny,
    mut info: CallbackInfo,
) -> Option<Update> {
    let mut text_area = text_area.downcast_mut::<TextAreaStateWrapper>()?;
    let keyboard_state = info.get_current_keyboard_state();

    let _keycode = keyboard_state.current_virtual_keycode.into_option()?;
    let _value = value_node(&info)?;

    let container = info.get_hit_node();
    adopt_engine_text(&mut text_area.inner, &info, container);

    // Editing keys (Backspace, Delete, the arrows, Enter) are the engine's
    // default actions; this handler only forwards the key to the user's hook
    // and lets a rejection stop the default from running.
    let result = {
        // rustc doesn't understand the borrowing lifetime here
        let text_area = &mut *text_area;
        let inner_clone = text_area.inner.clone();
        match text_area.on_virtual_key_down.as_mut() {
            Some(TextAreaOnVirtualKeyDown { callback, refany }) => {
                callback.invoke(refany.clone(), info, inner_clone)
            }
            None => OnTextInputReturn {
                update: Update::DoNothing,
                valid: TextInputValid::Yes,
            },
        }
    };

    if result.valid == TextInputValid::No {
        info.prevent_default();
    }

    Some(result.update)
}

impl From<TextArea> for Dom {
    fn from(t: TextArea) -> Self {
        t.dom()
    }
}

#[cfg(test)]
// `redundant_closure`: NOT redundant here. `run()` takes
// `impl FnOnce(RefAny, CallbackInfo) -> R`; `CallbackInfo` carries an elided
// lifetime, so the bound is higher-ranked (`for<'a> FnOnce(_, CallbackInfo<'a>)`).
// The handlers are `extern "C" fn` items, which do NOT satisfy a higher-ranked
// `FnOnce` bound — passing one bare fails to compile with E0277. The `|r, ci| f(r, ci)`
// wrapper is what makes the coercion happen and must stay.
#[allow(clippy::redundant_closure)]
mod autotest_generated {
    use std::{
        collections::{BTreeMap, HashMap},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{
            AttributeType, DomId, DomNodeId, EventFilter, FocusEventFilter, NodeId, NodeType,
            TabIndex,
        },
        geom::{LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle, VirtualKeyCode},
    };
    use azul_css::dynamic_selector::{DynamicSelector, PseudoStateType, ThemeCondition};
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        managers::text_input::PendingTextEdit,
        solver3::{display_list::DisplayList, layout_tree::LayoutTree},
        widgets::theme_probe,
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ==================================================================
    // Sample data
    // ==================================================================

    /// Strings the buffer must round-trip verbatim through `set_text` ->
    /// `get_text`. Every entry is a valid Rust `str`, so none of them can be
    /// lost to the `char::from_u32` filter in `get_text` — anything that does
    /// not come back is real damage, not an encoding limit.
    const ROUND_TRIP: [&str; 22] = [
        "",
        " ",
        "a",
        "hello",
        "\n",
        "\n\n\n",
        "a\nb",
        "a\r\nb", // CRLF: *both* units have to survive
        "trailing\n",
        "\nleading",
        "\t\ttabbed",
        "\0", // NUL is a perfectly good `char`
        "line1\nline2\nline3",
        "ünïcödé",
        "e\u{301}", // combining acute: 2 chars, 1 grapheme
        "😀",       // astral plane: 1 char, 4 bytes
        "👩‍👩‍👧‍👦",       // ZWJ family: 7 chars, 25 bytes
        "🇩🇪",       // regional-indicator pair
        "مرحبا",    // RTL
        "日本語",
        "a\u{200b}b", // zero-width space wedged between two letters
        "\u{10FFFF}", // the largest scalar value there is
    ];

    /// `u32` values that are *not* Unicode scalar values. The buffer is a
    /// `U32Vec`, not a `String`, so it can hold them — `get_text` has to drop
    /// them rather than panic.
    const NON_SCALAR: [u32; 6] = [
        0xD800, // lone high surrogate
        0xDBFF,
        0xDC00, // lone low surrogate
        0xDFFF,
        0x0011_0000, // one past the last scalar value
        u32::MAX,
    ];

    // ==================================================================
    // Fixtures
    // ==================================================================

    /// A state buffer built from a `&str` exactly the way `set_text` builds it.
    fn buffer(text: &str) -> U32Vec {
        text.chars().map(|c| c as u32).collect::<Vec<_>>().into()
    }

    /// A `TextAreaStateWrapper` with no user hooks, holding `text`.
    fn wrapper(text: &str) -> TextAreaStateWrapper {
        TextAreaStateWrapper {
            inner: TextAreaState {
                text: buffer(text),
                ..TextAreaState::default()
            },
            ..TextAreaStateWrapper::default()
        }
    }

    /// The state currently stored behind a `TextAreaStateWrapper` payload.
    fn read(state: &RefAny) -> TextAreaState {
        let mut handle = state.clone();
        let w = handle
            .downcast_ref::<TextAreaStateWrapper>()
            .expect("the payload must still be a TextAreaStateWrapper");
        w.inner.clone()
    }

    /// Mutates the shared state behind a payload (the borrow is released before
    /// this returns, so a handler may be invoked right afterwards).
    fn poke(state: &RefAny, f: impl FnOnce(&mut TextAreaStateWrapper)) {
        let mut handle = state.clone();
        let mut w = handle
            .downcast_mut::<TextAreaStateWrapper>()
            .expect("the payload must still be a TextAreaStateWrapper");
        f(&mut w);
    }

    /// `n` properties lifted off the default container style — an easy way to
    /// mint pairwise-distinct style vectors without hard-coding CSS.
    fn style(n: usize) -> CssPropertyWithConditionsVec {
        let all: Vec<CssPropertyWithConditions> = TextArea::default()
            .resolved_container_style()
            .as_slice()
            .to_vec();
        assert!(n <= all.len(), "not enough default properties to slice");
        CssPropertyWithConditionsVec::from_vec(all.into_iter().take(n).collect())
    }

    /// The text a node carries, looking through the `<p>` block wrapper the
    /// widget convention mandates (`p > text`).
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

    // ---- recording hooks -------------------------------------------------
    //
    // NOTE: each hook below has a deliberately *different* body. Identical
    // function bodies can be folded onto a single symbol by the linker, and
    // these callbacks are compared by function-pointer identity.

    /// Records every `TextAreaState` an `on_text_input` / `on_virtual_key_down`
    /// hook is handed, and answers with a fixed verdict.
    struct EditLog {
        seen: Vec<TextAreaState>,
        ret: OnTextInputReturn,
    }

    /// Records every `TextAreaState` an `on_focus_lost` hook is handed.
    struct FocusLog {
        seen: Vec<TextAreaState>,
        ret: Update,
    }

    extern "C" fn record_text_input(
        mut data: RefAny,
        _: CallbackInfo,
        state: TextAreaState,
    ) -> OnTextInputReturn {
        let Some(mut log) = data.downcast_mut::<EditLog>() else {
            return OnTextInputReturn {
                update: Update::DoNothing,
                valid: TextInputValid::Yes,
            };
        };
        log.seen.push(state);
        log.ret
    }

    extern "C" fn record_virtual_key(
        mut data: RefAny,
        _: CallbackInfo,
        state: TextAreaState,
    ) -> OnTextInputReturn {
        match data.downcast_mut::<EditLog>() {
            Some(mut log) => {
                log.seen.push(state.clone());
                log.ret
            }
            None => OnTextInputReturn {
                update: Update::RefreshDom,
                valid: TextInputValid::Yes,
            },
        }
    }

    extern "C" fn record_focus_lost(
        mut data: RefAny,
        _: CallbackInfo,
        state: TextAreaState,
    ) -> Update {
        let mut update = Update::DoNothing;
        if let Some(mut log) = data.downcast_mut::<FocusLog>() {
            log.seen.push(state);
            update = log.ret;
        }
        update
    }

    fn edit_log(ret: OnTextInputReturn) -> RefAny {
        RefAny::new(EditLog {
            seen: Vec::new(),
            ret,
        })
    }

    fn focus_log(ret: Update) -> RefAny {
        RefAny::new(FocusLog {
            seen: Vec::new(),
            ret,
        })
    }

    fn edits_seen(log: &RefAny) -> Vec<TextAreaState> {
        let mut handle = log.clone();
        let l = handle
            .downcast_ref::<EditLog>()
            .expect("the payload must still be an EditLog");
        l.seen.clone()
    }

    fn focus_seen(log: &RefAny) -> Vec<TextAreaState> {
        let mut handle = log.clone();
        let l = handle
            .downcast_ref::<FocusLog>()
            .expect("the payload must still be a FocusLog");
        l.seen.clone()
    }

    const ACCEPT: OnTextInputReturn = OnTextInputReturn {
        update: Update::RefreshDom,
        valid: TextInputValid::Yes,
    };
    const REJECT: OnTextInputReturn = OnTextInputReturn {
        update: Update::RefreshDomAllWindows,
        valid: TextInputValid::No,
    };

    // ==================================================================
    // CallbackInfo harness
    // ==================================================================

    /// Flattened node indices of a `TextArea::dom()`.
    #[derive(Copy, Clone, Debug)]
    struct Nodes {
        container: usize,
        label: usize,
        label_text: usize,
    }

    /// Which node the event hit.
    #[derive(Copy, Clone, Debug)]
    enum Hit {
        /// `NodeHierarchyItemId::NONE` — no node was hit at all.
        Nothing,
        Container,
        /// The value's bare text leaf: it has no children, so every handler
        /// must bail out.
        TextLeaf,
    }

    /// Flattened indices of every node carrying `class`, in tree order.
    fn nodes_with_class(styled: &StyledDom, class: &str) -> Vec<usize> {
        styled
            .node_data
            .as_ref()
            .iter()
            .enumerate()
            .filter(|(_, nd)| nd.has_class(class))
            .map(|(i, _)| i)
            .collect()
    }

    /// A styled, but never laid out, `TextArea::dom()` — the handlers only walk
    /// `styled_dom.node_hierarchy`, so no real layout (and no font) is needed.
    /// The DOM here is a pure *navigation skeleton*: the state a handler edits
    /// is always the `RefAny` passed to it, never this DOM's own dataset.
    /// The widget's tree holding `text` - the ENGINE's buffer. The handlers
    /// adopt it as the truth (an emptied field included), so a harness that
    /// rendered an empty tree under a non-empty mirror told them the user had
    /// cleared it; the real window's tree always shows the mirror's text
    /// before the event.
    fn skeleton(text: &str) -> (StyledDom, Nodes) {
        let styled =
            StyledDom::create_from_dom(TextArea::create().with_text(AzString::from(text)).dom());

        fn one(styled: &StyledDom, class: &str) -> usize {
            let found = nodes_with_class(styled, class);
            assert_eq!(found.len(), 1, "expected exactly one `{class}` node");
            found[0]
        }

        let label = one(&styled, "__azul-native-text-area-label");
        let nodes = Nodes {
            container: one(&styled, "__azul-native-text-area-container"),
            label,
            label_text: first_child(&styled, label),
        };
        (styled, nodes)
    }

    /// The flattened index of `node`'s first child.
    fn first_child(styled: &StyledDom, node: usize) -> usize {
        styled
            .node_hierarchy
            .as_ref()
            .get(node)
            .and_then(|item| item.first_child_id(NodeId::new(node)))
            .expect("expected a child node")
            .index()
    }

    fn dom_node(idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    /// A `DomLayoutResult` with an empty layout tree and no display list.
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

    /// Everything the handlers read out of the window.
    struct Env {
        /// `false` installs a `LayoutWindow` with no layout result at all — the
        /// "callback fired before the first layout" case.
        with_dom: bool,
        changeset: Option<PendingTextEdit>,
        keycode: Option<VirtualKeyCode>,
        hit: Hit,
        /// A live selection in the area, as the engine holds it.
        selection: Option<azul_core::selection::SelectionRange>,
        /// The engine's caret in the area, which has the focus.
        caret: Option<azul_core::selection::TextCursor>,
    }

    impl Default for Env {
        fn default() -> Self {
            Self {
                with_dom: true,
                changeset: None,
                keycode: None,
                hit: Hit::Container,
                selection: None,
                caret: None,
            }
        }
    }

    impl Env {
        fn typed(text: &str) -> Self {
            Self {
                changeset: Some(PendingTextEdit {
                    node: dom_node(0),
                    inserted_text: AzString::from(text),
                    old_text: AzString::from(""),
                }),
                ..Self::default()
            }
        }

        fn key(code: VirtualKeyCode) -> Self {
            Self {
                keycode: Some(code),
                ..Self::default()
            }
        }

        fn hitting(mut self, hit: Hit) -> Self {
            self.hit = hit;
            self
        }

        /// A live selection: from before the cluster at byte `from` to after the cluster
        /// at byte `last` (a Ctrl+A over "krug" is `selecting(0, 3)`).
        fn selecting(self, from: u32, last: u32) -> Self {
            self.selecting_from_to((0, from), (0, last))
        }

        /// A live selection over several lines, each end as `(run, byte)`: a line is a
        /// run, and so is the break between two.
        fn selecting_from_to(mut self, from: (u32, u32), last: (u32, u32)) -> Self {
            use azul_core::selection::{CursorAffinity, SelectionRange};
            self.selection = Some(SelectionRange {
                start: Self::cursor(from, CursorAffinity::Leading),
                end: Self::cursor(last, CursorAffinity::Trailing),
            });
            self
        }

        /// The caret before the cluster at `(run, byte)`.
        fn with_caret(mut self, at: (u32, u32)) -> Self {
            self.caret = Some(Self::cursor(at, azul_core::selection::CursorAffinity::Leading));
            self
        }

        fn cursor(
            (source_run, start_byte_in_run): (u32, u32),
            affinity: azul_core::selection::CursorAffinity,
        ) -> azul_core::selection::TextCursor {
            azul_core::selection::TextCursor {
                cluster_id: azul_core::selection::GraphemeClusterId {
                    source_run,
                    start_byte_in_run,
                },
                affinity,
            }
        }
    }

    /// Invokes `call` against a `LayoutWindow` built from `env`. Returns the
    /// handler's value, every recorded `CallbackChange`, and the node indices.
    fn run<R>(
        env: Env,
        data: &RefAny,
        call: impl FnOnce(RefAny, CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>, Nodes) {
        // (A foreign payload - the "ignores a foreign payload" tests - has no
        // text: the tree is empty.)
        let mirror = data
            .clone()
            .downcast_ref::<TextAreaStateWrapper>()
            .map(|w| w.inner.get_text())
            .unwrap_or_default();
        let (styled, nodes) = skeleton(&mirror);

        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        if env.with_dom {
            layout_window
                .layout_results
                .insert(DomId::ROOT_ID, layout_result(styled));
        }
        if let Some(changeset) = env.changeset {
            layout_window.text_input_manager.set_changeset(changeset);
        }
        if let Some(range) = env.selection {
            use azul_core::selection::{MultiCursorState, TextBlock, TextBlockKey};
            let block = TextBlock::from_resolved(
                DomId::ROOT_ID,
                TextBlockKey::Element(NodeId::new(nodes.container)),
            );
            let mut session = MultiCursorState::new_with_cursor(range.end, block, 0);
            session.set_single_range(range);
            layout_window.text_edit_manager.multi_cursor = Some(session);
        }
        if let Some(caret) = env.caret {
            use azul_core::selection::{MultiCursorState, TextBlock, TextBlockKey};
            let block = TextBlock::from_resolved(
                DomId::ROOT_ID,
                TextBlockKey::Element(NodeId::new(nodes.container)),
            );
            layout_window.text_edit_manager.multi_cursor =
                Some(MultiCursorState::new_with_cursor(caret, block, 0));
            layout_window
                .focus_manager
                .set_focused_node(Some(dom_node(nodes.container)));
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
            system_style: Arc::new(azul_css::system::SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let hit = match env.hit {
            Hit::Nothing => DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::NONE,
            },
            Hit::Container => dom_node(nodes.container),
            Hit::TextLeaf => dom_node(nodes.label_text),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
        let info = CallbackInfo::new(
            &ref_data,
            &changes,
            hit,
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let out = call(data.clone(), info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (out, recorded, nodes)
    }

    /// Every opacity write in the change log, as `(node index, normalized opacity)`.
    fn opacity_writes(changes: &[CallbackChange]) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        for change in changes {
            if let CallbackChange::ChangeNodeCssProperties {
                node_id,
                properties,
                ..
            } = change
            {
                for p in properties.as_ref() {
                    if let CssProperty::Opacity(v) = p {
                        if let Some(o) = v.get_property() {
                            out.push((node_id.index(), o.inner.normalized()));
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

    // ==================================================================
    // TextAreaState::get_text
    // ==================================================================

    #[test]
    fn get_text_on_a_default_state_is_empty() {
        let state = TextAreaState::default();
        assert_eq!(state.get_text(), "");
        assert!(state.text.is_empty());
        assert_eq!(state.cursor_pos, 0);
        // Unlimited by default, like a <textarea> without `maxlength`.
        assert_eq!(state.max_len, usize::MAX);
        assert!(state.placeholder.is_none());
    }

    #[test]
    fn get_text_round_trips_every_sample_string() {
        for s in ROUND_TRIP {
            let area = TextArea::create().with_text(AzString::from(s));
            assert_eq!(
                area.text_area_state.inner.get_text(),
                s,
                "set_text -> get_text must be lossless for {s:?}"
            );
            assert_eq!(
                area.text_area_state.inner.text.len(),
                s.chars().count(),
                "the buffer counts chars, not bytes, for {s:?}"
            );
        }
    }

    #[test]
    fn get_text_drops_code_units_that_are_not_scalar_values() {
        // A `U32Vec` is not a `String`: it can hold surrogates and out-of-range
        // values. `get_text` must silently drop them, never panic.
        for unit in NON_SCALAR {
            let state = TextAreaState {
                text: vec![unit].into(),
                ..TextAreaState::default()
            };
            assert_eq!(
                state.get_text(),
                "",
                "0x{unit:X} is not a scalar value and must not reach the string"
            );
            assert_eq!(state.text.len(), 1, "the raw buffer keeps the unit");
        }
    }

    #[test]
    fn get_text_keeps_the_scalars_around_dropped_units() {
        let mut units = vec!['a' as u32];
        units.extend(NON_SCALAR);
        units.push('b' as u32);
        let state = TextAreaState {
            text: units.into(),
            ..TextAreaState::default()
        };

        assert_eq!(
            state.get_text(),
            "ab",
            "only the non-scalars may be dropped"
        );
        assert_eq!(state.text.len(), NON_SCALAR.len() + 2);
    }

    #[test]
    fn get_text_accepts_the_boundary_scalars() {
        // The exact edges of the two legal ranges: 0, the last code point below
        // the surrogate block, the first above it, and the very last scalar.
        let units = vec![0x0000, 0xD7FF, 0xE000, 0x0010_FFFF];
        let state = TextAreaState {
            text: units.clone().into(),
            ..TextAreaState::default()
        };
        assert_eq!(
            state.get_text().chars().count(),
            units.len(),
            "every boundary scalar must survive"
        );
    }

    #[test]
    fn get_text_handles_a_very_large_buffer() {
        let big: String = "line 😀 ünicode\n".repeat(20_000);
        let area = TextArea::create().with_text(AzString::from(big.as_str()));

        assert_eq!(area.text_area_state.inner.text.len(), big.chars().count());
        assert_eq!(area.text_area_state.inner.get_text(), big);
    }

    // ==================================================================
    // TextArea::create
    // ==================================================================

    #[test]
    fn create_equals_default() {
        assert_eq!(TextArea::create(), TextArea::default());
    }

    #[test]
    fn create_starts_empty_with_no_hooks() {
        let area = TextArea::create();
        let s = &area.text_area_state;

        assert!(s.inner.text.is_empty());
        assert!(s.inner.placeholder.is_none());
        assert_eq!(s.inner.max_len, usize::MAX);
        assert_eq!(s.inner.cursor_pos, 0);
        assert!(s.on_text_input.is_none());
        assert!(s.on_virtual_key_down.is_none());
        assert!(s.on_focus_lost.is_none());
        assert!(s.update_text_area_before_calling_focus_lost_fn);
    }

    #[test]
    fn create_ships_both_style_vectors_non_empty() {
        // Two slots, not three: the prompt is styled through the
        // `::placeholder` cascade (an `on_placeholder` declaration on the
        // label), not through a separate vector with no node to apply to.
        let area = TextArea::create();
        assert!(!area.resolved_container_style().as_ref().is_empty());
        assert!(!area.resolved_label_style().as_ref().is_empty());
    }

    #[test]
    fn create_is_repeatable_and_unshared() {
        // Two areas must be equal but must not alias: editing one may not be
        // visible in the other.
        let mut a = TextArea::create();
        let b = TextArea::create();
        a.set_text(AzString::from("mutated"));

        assert_ne!(a, b);
        assert_eq!(b.text_area_state.inner.get_text(), "");
    }

    // ==================================================================
    // TextArea::set_text / with_text
    // ==================================================================

    #[test]
    fn set_text_preserves_newlines() {
        let mut area = TextArea::create();
        area.set_text(AzString::from("a\nb\n\nc\n"));

        assert_eq!(area.text_area_state.inner.get_text(), "a\nb\n\nc\n");
        assert_eq!(
            area.text_area_state
                .inner
                .text
                .iter()
                .filter(|c| **c == '\n' as u32)
                .count(),
            4,
            "all four newlines have to be stored"
        );
    }

    #[test]
    fn set_text_replaces_rather_than_appends() {
        let mut area = TextArea::create();
        area.set_text(AzString::from("first"));
        area.set_text(AzString::from("second"));

        assert_eq!(area.text_area_state.inner.get_text(), "second");
        assert_eq!(area.text_area_state.inner.text.len(), 6);
    }

    #[test]
    fn set_text_with_an_empty_string_clears_the_buffer() {
        let mut area = TextArea::create().with_text(AzString::from("something"));
        area.set_text(AzString::from(""));

        assert!(area.text_area_state.inner.text.is_empty());
        assert_eq!(area.text_area_state.inner.get_text(), "");
    }

    #[test]
    fn with_text_is_exactly_set_text() {
        for s in ROUND_TRIP {
            let mut a = TextArea::create();
            a.set_text(AzString::from(s));
            let b = TextArea::create().with_text(AzString::from(s));
            assert_eq!(a, b, "the builder and the setter must agree for {s:?}");
        }
    }

    #[test]
    fn set_text_ignores_max_len() {
        // INTENDED: `max_len` caps USER input (the text-input handler vetoes a
        // growing keystroke) but a PROGRAMMATIC assignment is stored whole —
        // the same split a browser makes: `maxlength` never truncates a value
        // set from script.
        let mut area = TextArea::create();
        area.text_area_state.inner.max_len = 3;
        area.set_text(AzString::from("far past the limit"));

        assert_eq!(area.text_area_state.inner.text.len(), 18);
        assert_eq!(area.text_area_state.inner.max_len, 3);
    }

    #[test]
    fn set_text_leaves_a_stale_cursor_behind() {
        // `set_text` does not touch `cursor_pos`, so shrinking the text can
        // leave the cursor pointing past the end. `dom()` is what repairs it.
        let mut area = TextArea::create().with_text(AzString::from("0123456789"));
        area.text_area_state.inner.cursor_pos = 10;
        area.set_text(AzString::from(""));

        assert_eq!(
            area.text_area_state.inner.cursor_pos, 10,
            "the setter deliberately leaves the cursor alone"
        );
        assert!(area.text_area_state.inner.text.is_empty());

        let dom = area.dom();
        let mut dataset = dom
            .root
            .get_dataset()
            .cloned()
            .expect("dom() must attach the state");
        let w = dataset
            .downcast_ref::<TextAreaStateWrapper>()
            .expect("the dataset must be a TextAreaStateWrapper");
        assert_eq!(w.inner.cursor_pos, 0, "dom() must repair the stale cursor");
    }

    #[test]
    fn set_text_does_not_disturb_the_other_fields() {
        let area = TextArea::create()
            .with_placeholder(AzString::from("type here"))
            .with_container_style(style(3))
            .with_text(AzString::from("body"));

        assert_eq!(
            area.text_area_state
                .inner
                .placeholder
                .as_ref()
                .map(AzString::as_str),
            Some("type here")
        );
        assert_eq!(area.resolved_container_style().len(), 3);
        assert_eq!(area.text_area_state.inner.get_text(), "body");
    }

    // ==================================================================
    // TextArea::set_placeholder / with_placeholder
    // ==================================================================

    #[test]
    fn placeholder_round_trips_every_sample_string() {
        for s in ROUND_TRIP {
            let area = TextArea::create().with_placeholder(AzString::from(s));
            assert_eq!(
                area.text_area_state
                    .inner
                    .placeholder
                    .as_ref()
                    .map(AzString::as_str),
                Some(s)
            );
        }
    }

    #[test]
    fn an_empty_placeholder_is_some_not_none() {
        // `Some("")` and `None` are different states: only the former means
        // "the user explicitly asked for no placeholder text".
        let area = TextArea::create().with_placeholder(AzString::from(""));
        assert!(area.text_area_state.inner.placeholder.is_some());
        assert_eq!(
            area.text_area_state
                .inner
                .placeholder
                .as_ref()
                .map(AzString::as_str),
            Some("")
        );
    }

    #[test]
    fn set_placeholder_overwrites_the_previous_one() {
        let mut area = TextArea::create();
        area.set_placeholder(AzString::from("one"));
        area.set_placeholder(AzString::from("two"));

        assert_eq!(
            area.text_area_state
                .inner
                .placeholder
                .as_ref()
                .map(AzString::as_str),
            Some("two")
        );
    }

    #[test]
    fn with_placeholder_is_exactly_set_placeholder() {
        let mut a = TextArea::create();
        a.set_placeholder(AzString::from("hint"));
        let b = TextArea::create().with_placeholder(AzString::from("hint"));
        assert_eq!(a, b);
    }

    #[test]
    fn set_placeholder_does_not_touch_the_text() {
        let area = TextArea::create()
            .with_text(AzString::from("body\ntext"))
            .with_placeholder(AzString::from("hint"));

        assert_eq!(area.text_area_state.inner.get_text(), "body\ntext");
        assert_eq!(area.text_area_state.inner.cursor_pos, 0);
    }

    // ==================================================================
    // TextArea::set_on_* / with_on_*
    // ==================================================================

    #[test]
    fn each_hook_setter_touches_only_its_own_slot() {
        let text_in = TextArea::create().with_on_text_input(
            RefAny::new(1u32),
            record_text_input as TextAreaOnTextInputCallbackType,
        );
        assert!(text_in.text_area_state.on_text_input.is_some());
        assert!(text_in.text_area_state.on_virtual_key_down.is_none());
        assert!(text_in.text_area_state.on_focus_lost.is_none());

        let key_down = TextArea::create().with_on_virtual_key_down(
            RefAny::new(2u32),
            record_virtual_key as TextAreaOnVirtualKeyDownCallbackType,
        );
        assert!(key_down.text_area_state.on_text_input.is_none());
        assert!(key_down.text_area_state.on_virtual_key_down.is_some());
        assert!(key_down.text_area_state.on_focus_lost.is_none());

        let focus = TextArea::create().with_on_focus_lost(
            RefAny::new(3u32),
            record_focus_lost as TextAreaOnFocusLostCallbackType,
        );
        assert!(focus.text_area_state.on_text_input.is_none());
        assert!(focus.text_area_state.on_virtual_key_down.is_none());
        assert!(focus.text_area_state.on_focus_lost.is_some());
    }

    #[test]
    fn hook_setters_keep_the_user_payload_reachable() {
        let payload = RefAny::new(0xDEAD_BEEF_u32);
        let area = TextArea::create().with_on_text_input(
            payload.clone(),
            record_text_input as TextAreaOnTextInputCallbackType,
        );

        let mut stored = area
            .text_area_state
            .on_text_input
            .as_ref()
            .expect("the hook must be stored")
            .refany
            .clone();
        assert_eq!(
            *stored
                .downcast_ref::<u32>()
                .expect("payload type must survive"),
            0xDEAD_BEEF_u32
        );
    }

    #[test]
    fn setting_a_hook_twice_replaces_it_and_keeps_the_old_payload_alive() {
        let first = RefAny::new(11u32);
        let second = RefAny::new(22u32);
        let mut area = TextArea::create();
        area.set_on_text_input(
            first.clone(),
            record_text_input as TextAreaOnTextInputCallbackType,
        );
        area.set_on_text_input(second, record_text_input as TextAreaOnTextInputCallbackType);

        let mut stored = area
            .text_area_state
            .on_text_input
            .as_ref()
            .expect("the hook must be stored")
            .refany
            .clone();
        assert_eq!(*stored.downcast_ref::<u32>().expect("payload"), 22);

        // The replaced handle must not have been freed out from under us.
        let mut first = first;
        assert_eq!(*first.downcast_ref::<u32>().expect("payload"), 11);
    }

    #[test]
    fn with_on_hooks_are_exactly_their_setters() {
        let payload = RefAny::new(7u32);

        let mut a = TextArea::create();
        a.set_on_focus_lost(
            payload.clone(),
            record_focus_lost as TextAreaOnFocusLostCallbackType,
        );
        let b = TextArea::create().with_on_focus_lost(
            payload,
            record_focus_lost as TextAreaOnFocusLostCallbackType,
        );
        assert_eq!(a, b);
    }

    #[test]
    fn all_three_hooks_can_coexist() {
        let area = TextArea::create()
            .with_on_text_input(
                RefAny::new(1u32),
                record_text_input as TextAreaOnTextInputCallbackType,
            )
            .with_on_virtual_key_down(
                RefAny::new(2u32),
                record_virtual_key as TextAreaOnVirtualKeyDownCallbackType,
            )
            .with_on_focus_lost(
                RefAny::new(3u32),
                record_focus_lost as TextAreaOnFocusLostCallbackType,
            )
            .with_text(AzString::from("still here"));

        assert!(area.text_area_state.on_text_input.is_some());
        assert!(area.text_area_state.on_virtual_key_down.is_some());
        assert!(area.text_area_state.on_focus_lost.is_some());
        assert_eq!(area.text_area_state.inner.get_text(), "still here");
    }

    #[test]
    fn hook_setters_leave_a_zero_sized_payload_usable() {
        // A `RefAny` over a ZST is the degenerate case for the refcount /
        // destructor plumbing.
        struct Zst;
        let area = TextArea::create().with_on_text_input(
            RefAny::new(Zst),
            record_text_input as TextAreaOnTextInputCallbackType,
        );

        let mut stored = area
            .text_area_state
            .on_text_input
            .as_ref()
            .expect("the hook must be stored")
            .refany
            .clone();
        assert!(stored.downcast_ref::<Zst>().is_some());
        assert!(
            stored.downcast_ref::<u32>().is_none(),
            "the type tag must still discriminate"
        );
    }

    // ==================================================================
    // TextArea::set_container_style / with_container_style
    // ==================================================================

    #[test]
    fn set_container_style_replaces_the_whole_vector() {
        let mut area = TextArea::create();
        let before = area.resolved_container_style().len();
        area.set_container_style(style(2));

        assert_eq!(area.resolved_container_style().len(), 2);
        assert_ne!(before, 2, "the fixture has to actually change something");
    }

    #[test]
    fn an_empty_container_style_is_accepted() {
        let area = TextArea::create()
            .with_container_style(CssPropertyWithConditionsVec::from_vec(Vec::new()));
        assert!(area.resolved_container_style().as_ref().is_empty());

        // ...and still produces a DOM.
        let dom = area.dom();
        assert_eq!(dom.children.as_ref().len(), 1);
    }

    #[test]
    fn container_style_does_not_leak_into_the_other_style_slots() {
        let default_label = TextArea::create().resolved_label_style();
        let area = TextArea::create().with_container_style(style(1));

        assert_eq!(area.resolved_label_style(), default_label);
    }

    // ==================================================================
    // TextArea::swap_with_default
    // ==================================================================

    #[test]
    fn swap_with_default_hands_back_the_old_value_and_resets_self() {
        let mut area = TextArea::create()
            .with_text(AzString::from("keep\nme"))
            .with_placeholder(AzString::from("hint"));

        let old = area.swap_with_default();

        assert_eq!(old.text_area_state.inner.get_text(), "keep\nme");
        assert_eq!(
            old.text_area_state
                .inner
                .placeholder
                .as_ref()
                .map(AzString::as_str),
            Some("hint")
        );
        assert_eq!(area, TextArea::default(), "self must be a fresh default");
    }

    #[test]
    fn swap_with_default_twice_yields_a_default_the_second_time() {
        let mut area = TextArea::create().with_text(AzString::from("x"));
        let first = area.swap_with_default();
        let second = area.swap_with_default();

        assert_eq!(first.text_area_state.inner.get_text(), "x");
        assert_eq!(second, TextArea::default());
        assert_eq!(area, TextArea::default());
    }

    #[test]
    fn swap_with_default_carries_the_hooks_out_with_it() {
        let payload = RefAny::new(99u32);
        let mut area = TextArea::create().with_on_focus_lost(
            payload,
            record_focus_lost as TextAreaOnFocusLostCallbackType,
        );

        let old = area.swap_with_default();

        assert!(old.text_area_state.on_focus_lost.is_some());
        assert!(area.text_area_state.on_focus_lost.is_none());

        let mut stored = old
            .text_area_state
            .on_focus_lost
            .as_ref()
            .expect("hook")
            .refany
            .clone();
        assert_eq!(*stored.downcast_ref::<u32>().expect("payload"), 99);
    }

    // ==================================================================
    // TextArea::dom
    // ==================================================================

    #[test]
    fn dom_has_the_shape_the_handlers_navigate() {
        let dom = TextArea::create().dom();
        let children = dom.children.as_ref();

        assert_eq!(
            children.len(),
            1,
            "a text area is exactly [label] - the prompt is an ATTRIBUTE on it"
        );
        assert!(dom.root.has_class("__azul-native-text-area-container"));
        assert!(children[0].root.has_class("__azul-native-text-area-label"));

        for block in children {
            assert!(matches!(block.root.get_node_type(), NodeType::P));
            assert_eq!(
                block.children.as_ref().len(),
                1,
                "a label wraps one text node"
            );
            let leaf = &block.children.as_ref()[0];
            assert!(matches!(leaf.root.get_node_type(), NodeType::Text(_)));
            assert!(leaf.children.as_ref().is_empty(), "the text node is a leaf");
        }
    }

    #[test]
    fn dom_emits_no_cursor_node() {
        // The caret and the selection are display-list items driven by the
        // engine's TextEditManager; a widget-owned cursor div resolved against
        // the container and never tracked the caret.
        let styled = StyledDom::create_from_dom(TextArea::create().dom());
        assert!(nodes_with_class(&styled, "__azul-native-text-area-cursor").is_empty());
    }

    #[test]
    fn dom_carries_no_state_on_any_text_node() {
        // A NodeType::Text node is unconditionally inline-level and owns no
        // rect, so css props / callbacks / a tab index / a dataset / children on
        // one are all inert. Every text node must be a bare leaf under a <p>.
        fn walk(node: &Dom, parent_is_p: bool, bad: &mut Vec<String>) {
            if let NodeType::Text(t) = node.root.get_node_type() {
                let carries = !node.root.get_style().is_empty()
                    || !node.root.get_callbacks().as_ref().is_empty()
                    || node.root.get_tab_index().is_some()
                    || node.root.get_dataset().is_some()
                    || !node.children.as_ref().is_empty()
                    || !parent_is_p;
                if carries {
                    bad.push(t.as_ref().as_str().to_string());
                }
            }
            let is_p = matches!(node.root.get_node_type(), NodeType::P);
            for c in node.children.as_ref() {
                walk(c, is_p, bad);
            }
        }

        for area in [
            TextArea::create(),
            TextArea::create()
                .with_text(AzString::from("a\nb"))
                .with_placeholder(AzString::from("hint")),
        ] {
            let mut bad = Vec::new();
            walk(&area.dom(), false, &mut bad);
            assert!(bad.is_empty(), "text nodes carrying inert state: {bad:?}");
        }
    }

    #[test]
    fn dom_carries_the_themes_hover_and_focus_border_states_with_dark_twins() {
        // The rules moved OUT of `TEXT_AREA_CONTAINER_PROPS` and into the theme
        // modules, which is a move nothing else in this suite would notice: no
        // compiler error, and every other assertion here still passes if the
        // theme silently forgets to append them. Hence this test. (One
        // theme's field: unpinned, each theme's block carries its own set.)
        let dom = TextArea::create()
            .with_theme(crate::widgets::themes::UiTheme::Flat)
            .dom();

        let conditioned = |want_dark: bool, want_focus: bool| -> usize {
            dom.root
                .style
                .iter_inline_properties()
                .filter(|(p, conds)| {
                    let is_border = matches!(
                        p,
                        CssProperty::BorderTopColor(_)
                            | CssProperty::BorderBottomColor(_)
                            | CssProperty::BorderLeftColor(_)
                            | CssProperty::BorderRightColor(_)
                    );
                    let mut dark = false;
                    let mut state_matches = false;
                    for c in conds.as_ref() {
                        match c {
                            DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark) => dark = true,
                            DynamicSelector::PseudoState(PseudoStateType::Focus) => {
                                state_matches = want_focus;
                            }
                            DynamicSelector::PseudoState(PseudoStateType::Hover) => {
                                state_matches = !want_focus;
                            }
                            _ => {}
                        }
                    }
                    is_border && state_matches && dark == want_dark
                })
                .count()
        };

        for (state, want_focus) in [("hover", false), ("focus", true)] {
            assert_eq!(
                conditioned(false, want_focus),
                4,
                "{state}: all four border edges must take the accent, or the ring is drawn on \
                 some sides only",
            );
            assert_eq!(
                conditioned(true, want_focus),
                4,
                "{state}: the dark twin is missing, so the field keeps its light-mode ring on a \
                 dark surface",
            );
        }

        // And the dark declarations really are gated, not unconditional.
        assert!(
            !theme_probe::dark(&dom).is_empty(),
            "the theme contributed no dark-mode declarations at all"
        );
    }

    #[test]
    fn dom_marks_the_container_as_keyboard_focusable_and_editable() {
        // Focus events do not bubble and the engine records an edit against the
        // FOCUSED node, so the tab index and the contenteditable flag have to
        // sit on the same node the handlers are attached to.
        let dom = TextArea::create().dom();
        assert_eq!(dom.root.get_tab_index(), Some(TabIndex::Auto));
        assert!(dom.root.is_contenteditable());
    }

    #[test]
    fn dom_keeps_the_placeholder_out_of_the_editable_content() {
        // Everything inside a contenteditable host is editable content unless a
        // node blocks the inheritance walk; the prompt must never be typed into.
        let dom = TextArea::create()
            .with_placeholder(AzString::from("hint"))
            .dom();
        let children = dom.children.as_ref();
        assert_eq!(children.len(), 1, "the prompt must not be a node at all");
        assert_eq!(
            children[0].root.get_placeholder(),
            Some("hint"),
            "the prompt rides on the value line as an attribute",
        );
        assert_eq!(
            text_of(&children[0]),
            Some(""),
            "and it is NOT part of the editable content",
        );
    }

    #[test]
    fn dom_renders_the_text_into_the_label_and_the_prompt_into_the_attribute() {
        let dom = TextArea::create()
            .with_text(AzString::from("body\nlines"))
            .with_placeholder(AzString::from("hint"))
            .dom();
        let children = dom.children.as_ref();

        assert_eq!(children[0].root.get_placeholder(), Some("hint"));
        assert_eq!(text_of(&children[0]), Some("body\nlines"));
    }

    #[test]
    fn dom_renders_an_empty_placeholder_attribute_when_none_was_set() {
        // No prompt set: the attribute is present but empty, and the engine
        // paints nothing for an empty prompt.
        let dom = TextArea::create().with_text(AzString::from("x")).dom();
        assert_eq!(dom.children.as_ref()[0].root.get_placeholder(), Some(""));
    }

    #[test]
    fn dom_renders_every_sample_string_into_the_label_as_the_input_rule_reads_it() {
        for s in ROUND_TRIP {
            // The label is a text node, so it holds the text as the input rule reads it
            // (NUL as U+FFFD, CR LF as LF); nothing else of it may change.
            let dom = TextArea::create().with_text(AzString::from(s)).dom();
            assert_eq!(
                text_of(&dom.children.as_ref()[0]),
                Some(&*azul_css::input_chars::normalize_input_text(s)),
                "the label must render {s:?} as the input rule reads it"
            );
        }
    }

    #[test]
    fn dom_drops_non_scalar_units_from_the_label() {
        let mut area = TextArea::create().with_text(AzString::from("ab"));
        let mut units = area
            .text_area_state
            .inner
            .text
            .clone()
            .into_library_owned_vec();
        units.extend(NON_SCALAR);
        area.text_area_state.inner.text = units.into();

        let dom = area.dom();
        assert_eq!(
            text_of(&dom.children.as_ref()[0]),
            Some("ab"),
            "the rendered label may only contain real scalars"
        );
    }

    #[test]
    fn dom_snaps_the_cursor_to_the_end_of_the_buffer() {
        for (text, expected) in [("", 0), ("abc", 3), ("😀😀", 2), ("a\nb", 3)] {
            let mut area = TextArea::create().with_text(AzString::from(text));
            area.text_area_state.inner.cursor_pos = usize::MAX;

            let dom = area.dom();
            let mut dataset = dom.root.get_dataset().cloned().expect("dataset");
            let w = dataset
                .downcast_ref::<TextAreaStateWrapper>()
                .expect("the dataset must be a TextAreaStateWrapper");
            assert_eq!(
                w.inner.cursor_pos, expected,
                "dom() must clamp the cursor to the buffer for {text:?}"
            );
        }
    }

    #[test]
    fn dom_wires_up_all_four_focus_callbacks() {
        let dom = TextArea::create().dom();
        let callbacks = dom.root.get_callbacks();
        assert_eq!(callbacks.len(), 4);

        let expected = [
            (
                EventFilter::Focus(FocusEventFilter::FocusReceived),
                default_on_focus_received as usize,
            ),
            (
                EventFilter::Focus(FocusEventFilter::FocusLost),
                default_on_focus_lost as usize,
            ),
            (
                EventFilter::Focus(FocusEventFilter::TextInput),
                default_on_text_input as usize,
            ),
            (
                EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                default_on_virtual_key_down as usize,
            ),
        ];

        for (cd, (event, cb)) in callbacks.as_ref().iter().zip(expected) {
            assert_eq!(cd.event, event);
            assert_eq!(cd.callback.cb, cb, "wrong handler wired to {event:?}");
        }
    }

    #[test]
    fn dom_shares_one_state_handle_between_the_dataset_and_every_callback() {
        let dom = TextArea::create().with_text(AzString::from("seed")).dom();
        let dataset = dom.root.get_dataset().cloned().expect("dataset");
        poke(&dataset, |w| w.inner.max_len = 7);

        for cd in dom.root.get_callbacks().as_ref() {
            let mut handle = cd.refany.clone();
            let w = handle
                .downcast_ref::<TextAreaStateWrapper>()
                .expect("every callback must carry the state wrapper");
            assert_eq!(
                w.inner.max_len, 7,
                "every callback must see the *same* state object as the dataset"
            );
        }
    }

    #[test]
    fn dom_survives_a_very_large_buffer() {
        let big: String = "wide 😀 line\n".repeat(20_000);
        let dom = TextArea::create()
            .with_text(AzString::from(big.as_str()))
            .dom();
        assert_eq!(text_of(&dom.children.as_ref()[0]), Some(big.as_str()));
    }

    #[test]
    fn styled_dom_navigation_matches_what_the_handlers_assume() {
        // Every handler walks container -> first child (the value line). If
        // that walk ever stops matching the DOM, all of them silently no-op.
        // (It used to hop container -> placeholder -> next sibling; the
        // prompt is an attribute now, so the value line IS the first child.)
        let (styled, nodes) = skeleton("");
        let hierarchy = styled.node_hierarchy.as_container();

        let label = hierarchy[NodeId::new(nodes.container)]
            .first_child_id(NodeId::new(nodes.container))
            .expect("the container must have a first child");
        assert_eq!(label.index(), nodes.label);

        let leaf = hierarchy[label]
            .first_child_id(label)
            .expect("the value block must wrap a text node");
        assert_eq!(leaf.index(), nodes.label_text);
        assert!(
            hierarchy[leaf].first_child_id(leaf).is_none(),
            "the text node is a leaf"
        );
    }

    // ==================================================================
    // default_on_focus_received
    // ==================================================================

    #[test]
    fn focus_received_ignores_a_foreign_payload() {
        let data = RefAny::new(0u8);
        let (update, changes, _) = run(Env::default(), &data, |r, ci| {
            default_on_focus_received(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a foreign payload must not touch the DOM"
        );
    }

    #[test]
    fn focus_received_bails_out_without_a_hit_node() {
        let data = RefAny::new(wrapper(""));
        poke(&data, |w| w.inner.cursor_pos = 42);

        let (update, changes, _) = run(Env::default().hitting(Hit::Nothing), &data, |r, ci| {
            default_on_focus_received(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(
            read(&data).cursor_pos,
            42,
            "the early return happens *before* the cursor is repaired"
        );
    }

    #[test]
    fn focus_received_bails_out_on_a_childless_hit_node() {
        let data = RefAny::new(wrapper("text"));
        let (update, changes, _) = run(Env::default().hitting(Hit::TextLeaf), &data, |r, ci| {
            default_on_focus_received(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn focus_writes_no_placeholder_css_at_all() {
        let empty = RefAny::new(wrapper(""));
        let (update, changes, nodes) = run(Env::default(), &empty, |r, ci| {
            default_on_focus_received(r, ci)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "focus must write NO css: empty+unfocused is recomputed per display list, so there is \
             no override to set (or to latch)"
        );
        let _ = nodes;

        let filled = RefAny::new(wrapper("typed"));
        let (update, changes, _) = run(Env::default(), &filled, |r, ci| {
            default_on_focus_received(r, ci)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a non-empty area has nothing to hide — the placeholder is already gone"
        );
    }

    #[test]
    fn focus_received_repairs_a_stale_cursor() {
        for (text, expected) in [("", 0usize), ("abc", 3), ("😀 x", 3)] {
            let data = RefAny::new(wrapper(text));
            poke(&data, |w| w.inner.cursor_pos = usize::MAX);

            let (_, _, _) = run(Env::default(), &data, |r, ci| {
                default_on_focus_received(r, ci)
            });
            assert_eq!(
                read(&data).cursor_pos,
                expected,
                "focus must snap the cursor to the end for {text:?}"
            );
        }
    }

    #[test]
    fn focus_received_does_not_edit_the_buffer() {
        let data = RefAny::new(wrapper("untouched\ntext"));
        let (_, _, _) = run(Env::default(), &data, |r, ci| {
            default_on_focus_received(r, ci)
        });
        assert_eq!(read(&data).get_text(), "untouched\ntext");
    }

    // ==================================================================
    // default_on_focus_lost
    // ==================================================================

    #[test]
    fn focus_lost_ignores_a_foreign_payload() {
        let data = RefAny::new("not a text area".to_string());
        let (update, changes, _) = run(Env::default(), &data, |r, ci| default_on_focus_lost(r, ci));

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn blur_writes_no_placeholder_css_at_all() {
        let empty = RefAny::new(wrapper(""));
        let (update, changes, nodes) =
            run(Env::default(), &empty, |r, ci| default_on_focus_lost(r, ci));
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "blur must write no css either");
        let _ = nodes;

        let filled = RefAny::new(wrapper("typed"));
        let (update, changes, _) = run(Env::default(), &filled, |r, ci| {
            default_on_focus_lost(r, ci)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn focus_lost_forwards_the_state_to_the_user_hook() {
        let log = focus_log(Update::RefreshDomAllWindows);
        let mut state = wrapper("saved\ntext");
        state.on_focus_lost = Some(TextAreaOnFocusLost {
            callback: (record_focus_lost as TextAreaOnFocusLostCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (update, _, _) = run(Env::default(), &data, |r, ci| default_on_focus_lost(r, ci));

        assert_eq!(
            update,
            Update::RefreshDomAllWindows,
            "the hook's Update must be propagated verbatim"
        );
        let seen = focus_seen(&log);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].get_text(), "saved\ntext");
    }

    #[test]
    fn focus_lost_skips_the_user_hook_when_the_dom_has_no_children() {
        // The DOM walk happens *before* the hook is dispatched, so a text area
        // whose node has no children never notifies its owner. Pinned as the
        // current contract, not endorsed as ideal.
        let log = focus_log(Update::RefreshDom);
        let mut state = wrapper("x");
        state.on_focus_lost = Some(TextAreaOnFocusLost {
            callback: (record_focus_lost as TextAreaOnFocusLostCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (update, changes, _) = run(Env::default().hitting(Hit::TextLeaf), &data, |r, ci| {
            default_on_focus_lost(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(focus_seen(&log).is_empty(), "the hook must not have run");
    }

    #[test]
    fn focus_lost_hands_the_hook_a_snapshot_it_cannot_write_back_through() {
        // The hook receives a *clone* of the inner state; mutating it (which the
        // signature allows, it is by value) must not reach the widget.
        let log = focus_log(Update::DoNothing);
        let mut state = wrapper("original");
        state.on_focus_lost = Some(TextAreaOnFocusLost {
            callback: (record_focus_lost as TextAreaOnFocusLostCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (_, _, _) = run(Env::default(), &data, |r, ci| default_on_focus_lost(r, ci));

        let mut seen = focus_seen(&log);
        assert_eq!(seen.len(), 1);
        seen[0].text = buffer("clobbered");
        assert_eq!(read(&data).get_text(), "original");
    }

    #[test]
    fn focus_lost_without_a_hook_reports_do_nothing() {
        let data = RefAny::new(wrapper("text"));
        let (update, _, _) = run(Env::default(), &data, |r, ci| default_on_focus_lost(r, ci));
        assert_eq!(update, Update::DoNothing);
    }

    #[test]
    fn focus_lost_does_not_move_the_cursor() {
        let data = RefAny::new(wrapper("abcdef"));
        poke(&data, |w| w.inner.cursor_pos = 2);

        let (_, _, _) = run(Env::default(), &data, |r, ci| default_on_focus_lost(r, ci));

        assert_eq!(
            read(&data).cursor_pos,
            2,
            "only focus-received re-snaps the cursor"
        );
    }

    // ==================================================================
    // default_on_text_input / default_on_text_input_inner
    // ==================================================================

    #[test]
    fn text_input_without_a_changeset_does_nothing() {
        let data = RefAny::new(wrapper("abc"));
        let (out, changes, _) = run(Env::default(), &data, default_on_text_input_inner);

        assert_eq!(out, None);
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc");
    }

    #[test]
    fn text_input_with_an_empty_insertion_does_nothing() {
        let data = RefAny::new(wrapper("abc"));
        let (out, changes, _) = run(Env::typed(""), &data, default_on_text_input_inner);

        assert_eq!(out, None, "an empty insertion is not an edit");
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc");
    }

    #[test]
    fn text_input_ignores_a_foreign_payload() {
        let data = RefAny::new(1234u64);
        let (out, changes, _) = run(Env::typed("x"), &data, default_on_text_input_inner);

        assert_eq!(out, None);
        assert!(changes.is_empty());
    }

    #[test]
    fn text_input_bails_out_on_a_childless_hit_node() {
        let data = RefAny::new(wrapper("abc"));
        let (out, changes, _) = run(
            Env::typed("x").hitting(Hit::TextLeaf),
            &data,
            default_on_text_input_inner,
        );

        assert_eq!(out, None);
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc", "no DOM, no edit");
    }

    #[test]
    fn text_input_bails_out_when_the_hit_node_has_no_sibling_chain() {
        // Hitting the placeholder: its own text leaf has no next sibling, so
        // the walk stops one step in.
        let data = RefAny::new(wrapper("abc"));
        let (out, changes, _) = run(
            Env::typed("x").hitting(Hit::TextLeaf),
            &data,
            default_on_text_input_inner,
        );

        assert_eq!(out, None);
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc");
    }

    #[test]
    fn text_input_mirrors_the_insertion_and_writes_no_placeholder_css() {
        // The FIRST character into an empty area used to write a display /
        // opacity override to hide the overlay prompt. The prompt is an
        // engine-painted attribute now: the line simply stops being empty.
        let data = RefAny::new(wrapper(""));
        let (out, changes, nodes) = run(Env::typed("cd"), &data, default_on_text_input_inner);

        assert_eq!(out, Some(Update::DoNothing), "no hook means no refresh");
        assert_eq!(read(&data).get_text(), "cd");
        assert!(
            opacity_writes(&changes).is_empty(),
            "typing must not toggle any placeholder override"
        );
        let _ = nodes;
        assert!(
            text_writes(&changes).is_empty(),
            "the widget repainted the value itself; the engine owns the buffer"
        );

        // ...and a keystroke into an already-filled area writes NOTHING:
        // the placeholder is already hidden, and re-writing the same
        // display/opacity override charged a full relayout per character
        // (2026-08-29). This test used to pin the redundant write.
        let data = RefAny::new(wrapper("ab"));
        let (out, changes, _) = run(Env::typed("cd"), &data, default_on_text_input_inner);
        assert_eq!(out, Some(Update::DoNothing));
        assert_eq!(read(&data).get_text(), "abcd");
        assert!(
            opacity_writes(&changes).is_empty(),
            "no transition, no placeholder write: {changes:?}"
        );
    }

    /// Typing over a selection REPLACES it, as the engine does: TextInput's mirror learned it
    /// (E2E-A, 2026-10-06), its TextArea twin appended - select-all + "e" over "krug" mirrored
    /// "kruge".
    #[test]
    fn typing_over_a_select_all_replaces_the_text() {
        let data = RefAny::new(wrapper("krug"));
        let (out, _, _) = run(
            Env::typed("e").selecting(0, 3),
            &data,
            default_on_text_input_inner,
        );
        assert_eq!(out, Some(Update::DoNothing));
        assert_eq!(read(&data).get_text(), "e");
    }

    /// The mirror of a field of several lines is the field's text, wherever the caret stands: a
    /// line is a run of its own, and a caret names a byte of its run. The mirror read it as a
    /// byte of the whole text - "x" typed on the second line of AzChat's message field went to
    /// the front of the draft, and the draft is what was sent.
    #[test]
    fn typing_on_a_later_line_goes_in_on_that_line() {
        for (text, caret, want) in [
            ("one\ntwo", (2, 1), "one\ntxwo"),
            ("one\ntwo", (2, 0), "one\nxtwo"),
            ("one\ntwo", (0, 1), "oxne\ntwo"),
            ("one\n", (2, 0), "one\nx"),
            ("a\n\u{e9}b\nc", (2, 2), "a\n\u{e9}xb\nc"),
        ] {
            let data = RefAny::new(wrapper(text));
            let (out, _, _) =
                run(Env::typed("x").with_caret(caret), &data, default_on_text_input_inner);
            assert_eq!(out, Some(Update::DoNothing));
            assert_eq!(read(&data).get_text(), want, "{text:?}, caret at {caret:?}");
        }
    }

    #[test]
    fn typing_over_a_selection_of_several_lines_replaces_it() {
        let data = RefAny::new(wrapper("one\ntwo"));
        let (out, _, _) = run(
            Env::typed("x").selecting_from_to((0, 1), (2, 0)),
            &data,
            default_on_text_input_inner,
        );
        assert_eq!(out, Some(Update::DoNothing));
        assert_eq!(read(&data).get_text(), "oxwo");
    }

    #[test]
    fn text_input_preserves_embedded_newlines() {
        let data = RefAny::new(wrapper("first"));
        let (out, changes, _) = run(Env::typed("\nsecond\n"), &data, default_on_text_input_inner);

        assert_eq!(out, Some(Update::DoNothing));
        assert_eq!(read(&data).get_text(), "first\nsecond\n");
        assert!(text_writes(&changes).is_empty());
    }

    #[test]
    fn text_input_stores_pasted_unicode_by_char() {
        for s in ROUND_TRIP {
            if s.is_empty() {
                continue; // an empty insertion is a documented no-op
            }
            let data = RefAny::new(wrapper(""));
            let (out, _, _) = run(Env::typed(s), &data, default_on_text_input_inner);

            assert_eq!(out, Some(Update::DoNothing), "insertion of {s:?}");
            let state = read(&data);
            assert_eq!(state.get_text(), s, "insertion of {s:?} must be lossless");
            assert_eq!(state.text.len(), s.chars().count());
        }
    }

    #[test]
    fn text_input_advances_the_cursor_by_bytes_not_chars() {
        // KNOWN QUIRK: the buffer grows by `chars`, but `cursor_pos` is advanced
        // by `inserted_text.len()`, which is a *byte* count. For any non-ASCII
        // insertion the cursor therefore ends up past the end of the buffer.
        // `dom()` and `default_on_focus_received` both re-snap it, which is why
        // this is survivable — pinned here so the divergence is visible.
        let data = RefAny::new(wrapper(""));
        let (_, _, _) = run(Env::typed("😀"), &data, default_on_text_input_inner);

        let state = read(&data);
        assert_eq!(state.text.len(), 1, "one char went into the buffer");
        assert_eq!(state.cursor_pos, 4, "but the cursor moved by four bytes");
        assert!(
            state.cursor_pos > state.text.len(),
            "the cursor is left past the end of the buffer"
        );

        // ASCII is the case where the two counts happen to agree.
        let ascii = RefAny::new(wrapper(""));
        let (_, _, _) = run(Env::typed("abcd"), &ascii, default_on_text_input_inner);
        let ascii_state = read(&ascii);
        assert_eq!(ascii_state.cursor_pos, ascii_state.text.len());
    }

    #[test]
    fn typing_past_max_len_is_vetoed() {
        // maxlength: a keystroke that would GROW the value past `max_len` is
        // vetoed — the widget keeps the old text and `PreventDefault` stops
        // the engine from applying the recorded changeset. (Programmatic
        // `set_text` stays uncapped; see `set_text_ignores_max_len`.)
        let data = RefAny::new(wrapper("ab"));
        poke(&data, |w| w.inner.max_len = 2);

        let (out, changes, _) = run(Env::typed("cdefgh"), &data, default_on_text_input_inner);

        assert_eq!(out, Some(Update::DoNothing));
        assert_eq!(
            read(&data).get_text(),
            "ab",
            "the over-limit keystroke was applied anyway"
        );
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, CallbackChange::PreventDefault)),
            "the over-limit keystroke did not veto the engine changeset: {changes:?}",
        );
    }

    #[test]
    fn text_input_shows_the_hook_the_would_be_text_before_committing() {
        let log = edit_log(ACCEPT);
        let mut state = wrapper("old");
        state.on_text_input = Some(TextAreaOnTextInput {
            callback: (record_text_input as TextAreaOnTextInputCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (out, _, _) = run(Env::typed("+new"), &data, default_on_text_input_inner);

        assert_eq!(out, Some(Update::RefreshDom), "the hook's Update wins");
        let seen = edits_seen(&log);
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].get_text(),
            "old+new",
            "the hook is shown the text as it *would* be after the edit"
        );
        assert_eq!(read(&data).get_text(), "old+new");
    }

    #[test]
    fn text_input_rejected_by_the_hook_changes_nothing() {
        let log = edit_log(REJECT);
        let mut state = wrapper("locked");
        state.on_text_input = Some(TextAreaOnTextInput {
            callback: (record_text_input as TextAreaOnTextInputCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (out, changes, _) = run(Env::typed("nope"), &data, default_on_text_input_inner);

        assert_eq!(
            out,
            Some(Update::RefreshDomAllWindows),
            "a rejected edit still returns the hook's Update"
        );
        assert_eq!(
            changes.len(),
            1,
            "a rejected edit must push nothing but the preventDefault: {changes:?}"
        );
        assert!(matches!(changes[0], CallbackChange::PreventDefault));
        let state = read(&data);
        assert_eq!(state.get_text(), "locked");
        assert_eq!(state.cursor_pos, 0, "and must not move the cursor");
        assert_eq!(edits_seen(&log).len(), 1, "the hook still ran exactly once");
    }

    #[test]
    fn text_input_accumulates_across_edits() {
        let data = RefAny::new(wrapper(""));
        for chunk in ["a", "b\n", "c"] {
            let (out, _, _) = run(Env::typed(chunk), &data, default_on_text_input_inner);
            assert_eq!(out, Some(Update::DoNothing));
        }

        let state = read(&data);
        assert_eq!(state.get_text(), "ab\nc");
        assert_eq!(state.cursor_pos, 4);
    }

    #[test]
    fn text_input_drops_non_scalar_units_the_engine_could_never_hold() {
        // The mirror is rebuilt from the *string* the engine works in, so
        // non-scalar units planted directly into the buffer do not survive an
        // edit. Nothing can render them either, so there is nothing to lose.
        let data = RefAny::new(wrapper("a"));
        poke(&data, |w| {
            let mut units = w.inner.text.clone().into_library_owned_vec();
            units.extend(NON_SCALAR);
            w.inner.text = units.into();
        });

        let (out, changes, _) = run(Env::typed("b"), &data, default_on_text_input_inner);

        assert_eq!(out, Some(Update::DoNothing));
        assert!(text_writes(&changes).is_empty());
        assert_eq!(read(&data).get_text(), "ab");
        assert_eq!(read(&data).text.len(), 2);
    }

    #[test]
    fn text_input_extern_wrapper_maps_none_onto_do_nothing() {
        let data = RefAny::new(wrapper("abc"));
        let (update, changes, _) = run(Env::default(), &data, |r, ci| default_on_text_input(r, ci));

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn text_input_survives_a_very_large_insertion() {
        let big: String = "chunk 😀\n".repeat(10_000);
        let data = RefAny::new(wrapper(""));

        let (out, changes, _) = run(Env::typed(&big), &data, default_on_text_input_inner);

        assert_eq!(out, Some(Update::DoNothing));
        assert_eq!(read(&data).text.len(), big.chars().count());
        assert_eq!(read(&data).get_text(), big);
        assert!(text_writes(&changes).is_empty());
    }

    // ==================================================================
    // default_on_virtual_key_down / default_on_virtual_key_down_inner
    // ==================================================================

    #[test]
    fn virtual_key_down_without_a_keycode_does_nothing() {
        let data = RefAny::new(wrapper("abc"));
        let (out, changes, _) = run(Env::default(), &data, default_on_virtual_key_down_inner);

        assert_eq!(out, None);
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc");
    }

    #[test]
    fn virtual_key_down_ignores_a_foreign_payload() {
        let data = RefAny::new(0i64);
        let (out, changes, _) = run(
            Env::key(VirtualKeyCode::Back),
            &data,
            default_on_virtual_key_down_inner,
        );

        assert_eq!(out, None);
        assert!(changes.is_empty());
    }

    #[test]
    fn virtual_key_down_bails_out_on_a_childless_hit_node() {
        let log = edit_log(ACCEPT);
        let mut state = wrapper("abc");
        state.on_virtual_key_down = Some(TextAreaOnVirtualKeyDown {
            callback: (record_virtual_key as TextAreaOnVirtualKeyDownCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (out, changes, _) = run(
            Env::key(VirtualKeyCode::Back).hitting(Hit::TextLeaf),
            &data,
            default_on_virtual_key_down_inner,
        );

        assert_eq!(out, None);
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc");
        assert!(
            edits_seen(&log).is_empty(),
            "the DOM walk precedes the hook, so it never ran"
        );
    }

    #[test]
    fn no_key_edits_the_buffer_behind_the_engine() {
        // Backspace, Delete and the arrows are `SystemChange::ApplySelectionOp`
        // and Enter records a structural block split — all of them engine
        // default actions. A widget that also edited its own buffer would
        // double-apply every one of them.
        for key in [
            VirtualKeyCode::Back,
            VirtualKeyCode::Delete,
            VirtualKeyCode::Return,
            VirtualKeyCode::NumpadEnter,
            VirtualKeyCode::Left,
            VirtualKeyCode::A,
            VirtualKeyCode::Space,
            VirtualKeyCode::Tab,
            VirtualKeyCode::Escape,
        ] {
            for text in ["", "abc", "a\nb"] {
                let data = RefAny::new(wrapper(text));
                let before = read(&data);
                let (out, changes, _) =
                    run(Env::key(key), &data, default_on_virtual_key_down_inner);

                assert_eq!(out, Some(Update::DoNothing), "{key:?} on {text:?}");
                assert!(
                    changes.is_empty(),
                    "{key:?} on {text:?} mutated the DOM: {changes:?}"
                );
                assert_eq!(read(&data), before, "{key:?} on {text:?} edited the mirror");
            }
        }
    }

    #[test]
    fn the_hook_runs_even_for_keys_that_do_not_edit() {
        let log = edit_log(ACCEPT);
        let mut state = wrapper("abc");
        state.on_virtual_key_down = Some(TextAreaOnVirtualKeyDown {
            callback: (record_virtual_key as TextAreaOnVirtualKeyDownCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (out, changes, _) = run(
            Env::key(VirtualKeyCode::F1),
            &data,
            default_on_virtual_key_down_inner,
        );

        assert_eq!(
            out,
            Some(Update::RefreshDom),
            "the hook's Update is returned"
        );
        assert!(changes.is_empty());
        let seen = edits_seen(&log);
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].get_text(),
            "abc",
            "the hook sees the pre-edit state"
        );
    }

    #[test]
    fn a_rejecting_hook_vetoes_the_engines_default_action() {
        for key in [VirtualKeyCode::Back, VirtualKeyCode::Return] {
            let log = edit_log(REJECT);
            let mut state = wrapper("frozen");
            state.on_virtual_key_down = Some(TextAreaOnVirtualKeyDown {
                callback: (record_virtual_key as TextAreaOnVirtualKeyDownCallbackType).into(),
                refany: log.clone(),
            })
            .into();
            let data = RefAny::new(state);

            let (out, changes, _) = run(Env::key(key), &data, default_on_virtual_key_down_inner);

            assert_eq!(out, Some(Update::RefreshDomAllWindows), "{key:?}");
            assert_eq!(
                changes.len(),
                1,
                "{key:?} pushed more than the veto: {changes:?}"
            );
            assert!(
                matches!(changes[0], CallbackChange::PreventDefault),
                "{key:?}"
            );
            assert_eq!(read(&data).get_text(), "frozen", "{key:?} must not edit");
            assert_eq!(edits_seen(&log).len(), 1);
        }
    }

    #[test]
    fn an_accepting_hook_leaves_the_default_action_alone_and_still_sets_the_update() {
        let log = edit_log(ACCEPT);
        let mut state = wrapper("ab");
        state.on_virtual_key_down = Some(TextAreaOnVirtualKeyDown {
            callback: (record_virtual_key as TextAreaOnVirtualKeyDownCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (out, changes, _) = run(
            Env::key(VirtualKeyCode::Back),
            &data,
            default_on_virtual_key_down_inner,
        );

        assert_eq!(out, Some(Update::RefreshDom));
        assert!(
            changes.is_empty(),
            "an accepted key must push nothing: {changes:?}"
        );
        assert_eq!(read(&data).get_text(), "ab", "the engine owns the deletion");
    }

    #[test]
    fn virtual_key_down_extern_wrapper_maps_none_onto_do_nothing() {
        let data = RefAny::new(wrapper("abc"));
        let (update, changes, _) = run(Env::default(), &data, |r, ci| {
            default_on_virtual_key_down(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn successive_insertions_accumulate_in_the_mirror_without_touching_the_dom() {
        // The engine repaints the value; the widget only tracks what was
        // inserted so its callbacks can hand the host a current state.
        let data = RefAny::new(wrapper(""));

        for (chunk, expected) in [
            ("hello", "hello"),
            ("\n", "hello\n"),
            ("world", "hello\nworld"),
        ] {
            let (_, changes, _) = run(Env::typed(chunk), &data, default_on_text_input_inner);
            assert!(
                text_writes(&changes).is_empty(),
                "the widget repainted the value for {chunk:?}"
            );
            assert_eq!(read(&data).get_text(), expected);
        }

        assert_eq!(read(&data).cursor_pos, "hello\nworld".len());
    }

    // ==================================================================
    // Every handler, fired before the first layout
    // ==================================================================

    /// An `Env` whose `LayoutWindow` holds no layout result at all — the state a
    /// callback sees if it is dispatched before the DOM has ever been laid out.
    fn before_first_layout() -> Env {
        Env {
            with_dom: false,
            ..Env::default()
        }
    }

    #[test]
    fn focus_received_is_inert_before_the_first_layout() {
        let data = RefAny::new(wrapper(""));
        poke(&data, |w| w.inner.cursor_pos = 5);

        let (update, changes, _) = run(before_first_layout(), &data, |r, ci| {
            default_on_focus_received(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(
            read(&data).cursor_pos,
            5,
            "the cursor is not repaired either"
        );
    }

    #[test]
    fn focus_lost_is_inert_before_the_first_layout() {
        let log = focus_log(Update::RefreshDom);
        let mut state = wrapper("");
        state.on_focus_lost = Some(TextAreaOnFocusLost {
            callback: (record_focus_lost as TextAreaOnFocusLostCallbackType).into(),
            refany: log.clone(),
        })
        .into();
        let data = RefAny::new(state);

        let (update, changes, _) = run(before_first_layout(), &data, |r, ci| {
            default_on_focus_lost(r, ci)
        });

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(focus_seen(&log).is_empty());
    }

    #[test]
    fn text_input_is_inert_before_the_first_layout() {
        let data = RefAny::new(wrapper("abc"));
        let env = Env {
            with_dom: false,
            ..Env::typed("xyz")
        };

        let (out, changes, _) = run(env, &data, default_on_text_input_inner);

        assert_eq!(out, None);
        assert!(changes.is_empty());
        assert_eq!(read(&data).get_text(), "abc", "no DOM to walk, no edit");
    }

    #[test]
    fn virtual_key_down_is_inert_before_the_first_layout() {
        for key in [VirtualKeyCode::Back, VirtualKeyCode::Return] {
            let data = RefAny::new(wrapper("abc"));
            let env = Env {
                with_dom: false,
                ..Env::key(key)
            };

            let (out, changes, _) = run(env, &data, default_on_virtual_key_down_inner);

            assert_eq!(out, None, "{key:?}");
            assert!(changes.is_empty(), "{key:?}");
            assert_eq!(read(&data).get_text(), "abc", "{key:?}");
        }
    }
}

/// R5: a text area's STRUCTURE (display, flex, overflow, cursor, ...) is its
/// base - declared once, outside every `@theme(<name>)` block, so it holds
/// under flat, flora and any theme to come.
#[cfg(test)]
mod structure_tests {
    use azul_css::AzString;

    use super::TextArea;
    use crate::widgets::themes::{
        theme_blocks::checks::{under, BOTH},
        theme_checks::assert_structure_is_shared,
    };

    #[test]
    fn a_text_area_declares_its_structure_once_for_every_theme() {
        for t in BOTH {
            let areas = [
                ("empty", TextArea::create()),
                ("with text", TextArea::create().with_text(AzString::from("Dear diary"))),
                (
                    "with a placeholder",
                    TextArea::create().with_placeholder(AzString::from("Notes")),
                ),
            ];
            for (what, area) in areas {
                let dom = under(t, move || area.dom());
                assert_structure_is_shared(
                    &format!("text area {what}, built for {}", t.name()),
                    &dom,
                    &[],
                );
            }
        }
    }
}
