//! Stepper / wizard widget — a horizontal multi-step progress indicator: a row
//! of numbered step circles with labels, joined by connector lines. Completed
//! and current steps are highlighted in the accent colour; upcoming steps (and
//! the connectors that lead to them) are muted.
//!
//! This is a blend of [`crate::widgets::segmented::Segmented`] (a horizontal row
//! of clickable items whose clicked index is derived from sibling position and
//! whose parts are live-restyled with the style a build in the new state gives
//! them - `CallbackInfo::set_node_style`) and the filled-track
//! look of [`crate::widgets::progressbar::ProgressBar`] (the accent connector).
//!
//! Steps are CLICKABLE (free navigation, like a segmented control): clicking
//! step `i` sets `current_step = i`, invokes the optional `on_step_change(state)`,
//! and live-restyles every circle / connector / label to reflect the new
//! position — no DOM rebuild. (A non-clickable, display-only stepper is also a
//! valid design; this widget chooses clickable to exercise the segmented restyle
//! pattern, and `set_current_step` still drives it from app code on rebuild.)
//!
//! A circle is "reached" (accent) iff its index `<= current_step`; the connector
//! gap between circle `i` and `i+1` is accent iff `i < current_step`. Clicking the
//! already-current step is a no-op (no callback).
//!
//! Key types: [`Stepper`], [`StepperState`], [`StepperOnStepChange`].

use std::vec::Vec;

use azul_core::{
    callbacks::{CoreCallbackData, Update},
    dom::{Dom, IdOrClass, IdOrClass::Class, IdOrClassVec},
    refany::RefAny,
};
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{color::ColorU, PixelValue, StyleFontSize},
        layout::{
            LayoutAlignItems, LayoutBoxSizing, LayoutDisplay, LayoutFlexBasis, LayoutFlexDirection,
            LayoutFlexGrow, LayoutHeight, LayoutJustifyContent, LayoutMaxWidth, LayoutMinWidth,
            LayoutPaddingLeft, LayoutPaddingRight, LayoutPaddingTop, LayoutWidth, StyleTextOverflow,
        },
        property::{CssProperty, LayoutFlexBasisValue, LayoutWidthValue, StyleTextOverflowValue},
        style::{
            StyleBackgroundContent, StyleBackgroundContentVec, StyleBorderBottomLeftRadius,
            StyleBorderBottomRightRadius, StyleBorderTopLeftRadius, StyleBorderTopRightRadius,
            StyleCursor, StyleTextAlign, StyleTextColor, StyleUserSelect,
        },
    },
    AzString, StringVec,
};

use crate::{
    callbacks::CallbackInfo,
    widgets::themes::{style_kit, system_palette, OptionUiTheme, UiTheme},
};

static STEPPER_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str("__azul-native-stepper"))];
/// A step cell's class - what the key handler and the Tab-stop rewrite find
/// the steps by (an inner node that reached a handler is not one).
const STEPPER_STEP_CLASS_NAME: &str = "__azul-native-stepper-step";
static STEPPER_STEP_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    STEPPER_STEP_CLASS_NAME,
))];
static STEPPER_ROW_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-stepper-row"))];
static STEPPER_CIRCLE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-stepper-circle",
))];
static STEPPER_CONNECTOR_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-stepper-connector",
))];
static STEPPER_LABEL_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-stepper-label",
))];

/// Callback function type invoked when the current step changes.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `StepperState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type StepperOnStepChangeCallbackType =
    extern "C" fn(RefAny, CallbackInfo, StepperState) -> Update;
impl_widget_callback!(
    StepperOnStepChange,
    OptionStepperOnStepChange,
    StepperOnStepChangeCallback,
    StepperOnStepChangeCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        StepperOnStepChangeCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: STEPPER_ON_STEP_CHANGE_INVOKER,
    invoker_ty:     AzStepperOnStepChangeCallbackInvoker,
    thunk_fn:       az_stepper_on_step_change_callback_thunk,
    setter_fn:      AzApp_setStepperOnStepChangeCallbackInvoker,
    from_handle_fn: AzStepperOnStepChangeCallback_createFromHostHandle,
    from_handle_byref_fn: AzStepperOnStepChangeCallback_createFromHostHandleByref,
    extra_args:     [ state: StepperState ],
}

/// A horizontal numbered-step progress indicator with a step-change callback.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Stepper {
    /// Wrapped active step state and change callback.
    pub stepper_state: StepperStateWrapper,
    /// The label of each step, in order. The step count is `labels.len()`.
    pub labels: StringVec,
    /// Custom CSS properties for the step row container (`None` uses the widget default; `Some` of an empty list clears default styling).
    pub container_style: OptionCssPropertyWithConditionsVec,
    /// Widget theme, or `None` to follow the application theme (`AppConfig::with_theme`); determines the step skin and click restyling colors, so switching theme rebuilds the stepper.
    pub theme: OptionUiTheme,
}

/// Retained FFI state wrapper holding active wizard step index and change callback.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct StepperStateWrapper {
    /// The current step + total step count.
    pub inner: StepperState,
    /// Optional: function to call when the current step changes.
    pub on_step_change: OptionStepperOnStepChange,
}

/// State of a `Stepper`: the zero-based current step and the total step count.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
#[repr(C)]
pub struct StepperState {
    /// Zero-based index of the current (active) step.
    pub current_step: usize,
    /// Total number of steps.
    pub total_steps: usize,
}

// ---- colours ----
/// Accent (reached/current) colour (#0d6efd).
static ACCENT_COLOR: ColorU = ColorU {
    r: 13,
    g: 110,
    b: 253,
    a: 255,
};
/// Accent text colour (white) — the number inside a reached circle.
static WHITE: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
/// Upcoming-circle background (#e9ecef, light grey).
static MUTED_CIRCLE_COLOR: ColorU = ColorU {
    r: 233,
    g: 236,
    b: 239,
    a: 255,
};
/// Muted text colour (#868e96) — upcoming numbers/labels.
static MUTED_TEXT_COLOR: ColorU = ColorU {
    r: 134,
    g: 142,
    b: 150,
    a: 255,
};
/// Reached-label text colour (#212529, dark).
static DARK_TEXT_COLOR: ColorU = ColorU {
    r: 33,
    g: 37,
    b: 41,
    a: 255,
};
/// Upcoming-connector colour (#ced4da).
static CONNECTOR_MUTED_COLOR: ColorU = ColorU {
    r: 206,
    g: 212,
    b: 218,
    a: 255,
};
/// Transparent — used for the (absent) connector at the row's two ends.
static TRANSPARENT_COLOR: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};

static ACCENT_BG_ITEMS: &[StyleBackgroundContent] = &[StyleBackgroundContent::Color(ACCENT_COLOR)];
const ACCENT_BG: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(ACCENT_BG_ITEMS);
static MUTED_CIRCLE_BG_ITEMS: &[StyleBackgroundContent] =
    &[StyleBackgroundContent::Color(MUTED_CIRCLE_COLOR)];
const MUTED_CIRCLE_BG: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(MUTED_CIRCLE_BG_ITEMS);
static CONNECTOR_MUTED_BG_ITEMS: &[StyleBackgroundContent] =
    &[StyleBackgroundContent::Color(CONNECTOR_MUTED_COLOR)];
const CONNECTOR_MUTED_BG: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(CONNECTOR_MUTED_BG_ITEMS);
static TRANSPARENT_BG_ITEMS: &[StyleBackgroundContent] =
    &[StyleBackgroundContent::Color(TRANSPARENT_COLOR)];
const TRANSPARENT_BG: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(TRANSPARENT_BG_ITEMS);

// Every theme's step has this geometry.
pub(crate) const CIRCLE_SIZE: isize = 28;
pub(crate) const CIRCLE_RADIUS: isize = 14;
pub(crate) const CONNECTOR_HEIGHT: isize = 2;

/// Connector fill state for one half-segment.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnFill {
    /// Reached (accent).
    Accent,
    /// Not reached (muted grey).
    Muted,
    /// At a row end — drawn transparent so the line doesn't stick out.
    Hidden,
}

impl ConnFill {
    const fn bg(self) -> StyleBackgroundContentVec {
        match self {
            Self::Accent => ACCENT_BG,
            Self::Muted => CONNECTOR_MUTED_BG,
            Self::Hidden => TRANSPARENT_BG,
        }
    }
}

/// Row container: a horizontal flex row as wide as its place, whose steps share the width evenly.
static STEPPER_CONTAINER_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Start)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    // Its own width would be that of the names one after the other, wherever it stands in a row.
    CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::Px(PixelValue::const_percent(100)))),
];

/// One step cell: a vertical flex column (indicator row over label) that grows to
/// an equal share of the row (`flex-grow: 1; flex-basis: 0`).
pub(crate) static STEPPER_STEP_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::FlexBasis(LayoutFlexBasisValue::Exact(
        LayoutFlexBasis::Exact(PixelValue::const_px(0)),
    ))),
    // A long name takes no room from its neighbours: it is cut ([`LABEL_BASE`]).
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
];

// ---- R5: the parts' BASE - the structure every theme's step shares ----
//
// A theme's circle, connector and label are the base below, THEN its skin
// (paint and metrics): `circle_style` & co. for flat, `themes::flora`'s
// `stepper_*` for flora. The base comes first in every theme.

/// A step circle's structure: a flex box that centres its number and keeps
/// its size, any hairline a theme draws inside the box (`border-box`: the
/// circle is the same 28px in every theme), and a clickable number - the
/// pointer, never a text selection.
pub(crate) static CIRCLE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_justify_content(
        LayoutJustifyContent::Center,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
];

/// A connector half-line's structure: it grows into what the row leaves.
pub(crate) static CONNECTOR_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
];

/// The room at each side of a step's name, in px: two names never touch.
const LABEL_SIDE_PX: isize = 6;

/// A step label's structure: clickable text - the pointer, never a text
/// selection - on one line, cut with "..." where the step is narrower.
pub(crate) static LABEL_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
    CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
    CssPropertyWithConditions::simple(CssProperty::const_max_width(LayoutMaxWidth::const_percent(100))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_left(LayoutPaddingLeft::const_px(LABEL_SIDE_PX))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(LayoutPaddingRight::const_px(LABEL_SIDE_PX))),
    crate::widgets::themes::decl::overflow_x_hidden(),
    crate::widgets::themes::decl::nowrap(),
    CssPropertyWithConditions::simple(CssProperty::TextOverflow(StyleTextOverflowValue::Exact(StyleTextOverflow::Ellipsis))),
];

/// Builds the indicator-row style: a full-width flex row that vertically centres
/// the connectors (height `CONNECTOR_HEIGHT`) on the circle.
fn row_style() -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![
        CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
        CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
            LayoutFlexDirection::Row,
        )),
        CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
        // Full cell width so the flex-grow connectors actually have space to fill.
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::percent(100.0)),
        ))),
    ])
}

/// Builds the style for one numbered circle: [`CIRCLE_BASE`], then flat's skin.
/// Background + number colour are the only reached-dependent properties.
pub(crate) fn circle_style(reached: bool) -> CssPropertyWithConditionsVec {
    let (bg, text) = if reached {
        (ACCENT_BG, WHITE)
    } else {
        (MUTED_CIRCLE_BG, MUTED_TEXT_COLOR)
    };
    let mut v = CIRCLE_BASE.to_vec();
    v.extend([
        CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(
            CIRCLE_SIZE,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(
            CIRCLE_SIZE,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
            CIRCLE_SIZE,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
            StyleBorderTopLeftRadius::const_px(CIRCLE_RADIUS),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_right_radius(
            StyleBorderTopRightRadius::const_px(CIRCLE_RADIUS),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
            StyleBorderBottomLeftRadius::const_px(CIRCLE_RADIUS),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
            StyleBorderBottomRightRadius::const_px(CIRCLE_RADIUS),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(
            13,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(bg)),
        CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
            inner: text,
        })),
    ]);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// Builds the style for one connector half-line (left or right of a circle):
/// [`CONNECTOR_BASE`], then flat's skin.
pub(crate) fn connector_style(fill: ConnFill) -> CssPropertyWithConditionsVec {
    let mut v = CONNECTOR_BASE.to_vec();
    v.extend([
        CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(
            CONNECTOR_HEIGHT,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(fill.bg())),
    ]);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// Builds the style for one step label: [`LABEL_BASE`], then flat's skin.
pub(crate) fn label_style(reached: bool) -> CssPropertyWithConditionsVec {
    let text = if reached {
        DARK_TEXT_COLOR
    } else {
        MUTED_TEXT_COLOR
    };
    let mut v = LABEL_BASE.to_vec();
    v.extend([
        CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(
            12,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_padding_top(
            LayoutPaddingTop::const_px(6),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
            inner: text,
        })),
    ]);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// A style vec with the dark twins appended after its (unconditional) light
/// face. The builders above stay the light face alone; `dom()` renders with
/// this.
pub(crate) fn with_dark_twins(
    light: CssPropertyWithConditionsVec,
    twins: &[CssPropertyWithConditions],
) -> CssPropertyWithConditionsVec {
    let mut v = light.into_library_owned_vec();
    v.extend_from_slice(twins);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// Dark twins of [`circle_style`]: a reached circle is the accent in both
/// themes; an upcoming one takes the desktop's quiet neutral highlight
/// (#e9ecef on a dark window is a light island) and its secondary label
/// colour.
pub(crate) fn circle_dark_twins(reached: bool) -> Vec<CssPropertyWithConditions> {
    if reached {
        Vec::new()
    } else {
        vec![
            system_palette::DARK_SELECTION_BACKGROUND_INACTIVE,
            system_palette::DARK_SECONDARY_TEXT,
        ]
    }
}

/// Dark twins of [`connector_style`]: only the muted line changes.
pub(crate) fn connector_dark_twins(fill: ConnFill) -> Vec<CssPropertyWithConditions> {
    match fill {
        ConnFill::Muted => vec![system_palette::DARK_SELECTION_BACKGROUND_INACTIVE],
        ConnFill::Accent | ConnFill::Hidden => Vec::new(),
    }
}

/// Dark twins of [`label_style`]: the desktop's label colour for a reached
/// step (#212529 on a dark window is dark-on-dark), its secondary one for
/// an upcoming step.
pub(crate) fn label_dark_twins(reached: bool) -> Vec<CssPropertyWithConditions> {
    vec![if reached {
        system_palette::DARK_TEXT
    } else {
        system_palette::DARK_SECONDARY_TEXT
    }]
}

/// Connector fill for the left half-line of step `i` (the gap entering circle `i`).
const fn conn_left_fill(i: usize, current: usize) -> ConnFill {
    if i == 0 {
        ConnFill::Hidden
    } else if i <= current {
        ConnFill::Accent
    } else {
        ConnFill::Muted
    }
}

/// Connector fill for the right half-line of step `i` (the gap leaving circle `i`).
const fn conn_right_fill(i: usize, last: usize, current: usize) -> ConnFill {
    if i == last {
        ConnFill::Hidden
    } else if i < current {
        ConnFill::Accent
    } else {
        ConnFill::Muted
    }
}

/// What a theme supplies for a stepper: the style of every part. Built by
/// `themes::flat::stepper_skin` / `themes::flora::stepper_skin`. A click
/// restyles each part with the same functions
/// (`CallbackInfo::set_node_style`), so a clicked stepper is the
/// stepper built on its new step - in every mode.
#[derive(Clone, Copy)]
pub(crate) struct StepperSkin {
    pub theme: UiTheme,
    /// A step cell - the focusable part, so it owes the focus ring.
    pub cell: fn() -> CssPropertyWithConditionsVec,
    /// A step's numbered circle, reached or upcoming.
    pub circle: fn(bool) -> CssPropertyWithConditionsVec,
    /// One connector half-line.
    pub connector: fn(ConnFill) -> CssPropertyWithConditionsVec,
    /// A step's label, reached or upcoming.
    pub label: fn(bool) -> CssPropertyWithConditionsVec,
}

/// The skin `theme` draws steppers with.
#[must_use]
pub(crate) fn skin_for(theme: UiTheme) -> StepperSkin {
    match theme {
        UiTheme::Flat => crate::widgets::themes::flat::stepper_skin(),
        UiTheme::Flora => crate::widgets::themes::flora::stepper_skin(),
    }
}

impl Stepper {
    /// Creates a stepper from the given step labels, with the first step current.
    ///
    /// # Arguments
    ///
    /// * `labels` - Labels parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Stepper` instance ready for configuration or use.
    #[must_use]
    pub fn create(labels: StringVec) -> Self {
        let total_steps = labels.as_ref().len();
        Self {
            stepper_state: StepperStateWrapper {
                inner: StepperState {
                    current_step: 0,
                    total_steps,
                },
                ..Default::default()
            },
            labels,
            container_style: OptionCssPropertyWithConditionsVec::None,
            theme: OptionUiTheme::None,
        }
    }

    /// Pick the widget theme. Unset (`None`), the stepper renders in the
    /// default theme (`UiTheme::default()`, flat).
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

    /// The container CSS this stepper renders with.
    ///
    /// `None` means no opinion, so the widget's default applies — the same
    /// answer both themes give, asked in one place so they cannot drift.
    #[must_use]
    pub fn resolved_container_style(&self) -> CssPropertyWithConditionsVec {
        self.container_style
            .clone()
            .into_option()
            .unwrap_or_else(|| {
                CssPropertyWithConditionsVec::from_const_slice(STEPPER_CONTAINER_STYLE)
            })
    }

    /// Sets the current (zero-based) step, clamped into `[0, total_steps - 1]`.
    #[inline]
    pub fn set_current_step(&mut self, current_step: usize) {
        let total = self.stepper_state.inner.total_steps;
        self.stepper_state.inner.current_step = if total == 0 {
            0
        } else {
            current_step.min(total - 1)
        };
    }

    /// Builder-style setter for the current step.
    #[inline]
    #[must_use]
    pub fn with_current_step(mut self, current_step: usize) -> Self {
        self.set_current_step(current_step);
        self
    }

    /// Swaps `self` with an empty `Stepper` and returns the previous instance.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(StringVec::from_const_slice(&[]));
        core::mem::swap(&mut s, self);
        s
    }

    /// Registers a callback fired when the user clicks a step indicator.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_step_change` - Callback of type `StepperOnStepChangeCallback` invoked by `Stepper::set_on_step_change` (`StepperOnStepChangeCallback` callback wrapper).
    #[inline]
    pub fn set_on_step_change<C: Into<StepperOnStepChangeCallback>>(
        &mut self,
        data: RefAny,
        on_step_change: C,
    ) {
        self.stepper_state.on_step_change = Some(StepperOnStepChange {
            callback: on_step_change.into(),
            refany: data,
        })
        .into();
    }

    /// Attaches an `on_step_change` callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_step_change` - Callback of type `StepperOnStepChangeCallback` invoked by `Stepper::with_on_step_change` (`StepperOnStepChangeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Stepper` with `on step change` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_step_change<C: Into<StepperOnStepChangeCallback>>(
        mut self,
        data: RefAny,
        on_step_change: C,
    ) -> Self {
        self.set_on_step_change(data, on_step_change);
        self
    }

    /// Renders the stepper into a `Dom` subtree using the configured theme module, or follows the application theme when `theme` is `None`.
    ///
    /// # Returns
    ///
    /// Rendered `Dom` subtree for this `Stepper`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(match crate::widgets::themes::theme_blocks::live_theme(self.theme) {
            UiTheme::Flora => crate::widgets::themes::flora::stepper(self),
            UiTheme::Flat => crate::widgets::themes::flat::stepper(self),
        })
    }

    /// Renders the stepper with `skin` styling its parts - what
    /// `themes::flat::stepper` / `themes::flora::stepper` call.
    #[must_use]
    pub(crate) fn build(self, skin: StepperSkin) -> Dom {
        // Read before the state is moved into the callbacks below.
        let step_now = self.stepper_state.inner.current_step;
        // Resolved before `the state` is moved out below.
        let container_style = self.resolved_container_style();
        let steps_total = self.stepper_state.inner.total_steps;

        use azul_core::{
            callbacks::CoreCallback,
            dom::{EventFilter, FocusEventFilter, HoverEventFilter},
            refany::OptionRefAny,
        };

        let current = self.stepper_state.inner.current_step;
        let count = self.labels.as_ref().len();
        let last = count.saturating_sub(1);
        // A spin button is ONE Tab stop: the current step (or the first, for
        // an out-of-range step); the rest are focusable by click and code.
        let tab_stop = crate::widgets::roving::stop_index(Some(current), count);

        // One shared RefAny across every step's callback (RefAny::clone shares the
        // underlying state — same pattern as segmented/pagination/map).
        let state = RefAny::new(self.stepper_state);

        let mut children: Vec<Dom> = Vec::with_capacity(count);
        for (i, label) in self.labels.as_ref().iter().enumerate() {
            let reached = i <= current;

            // Indicator row: [connector-left, circle, connector-right].
            let row = Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(STEPPER_ROW_CLASS))
                .with_css_props(row_style())
                .with_children(
                    vec![
                        Dom::create_div()
                            .with_ids_and_classes(IdOrClassVec::from_const_slice(
                                STEPPER_CONNECTOR_CLASS,
                            ))
                            .with_css_props((skin.connector)(conn_left_fill(i, current))),
                        crate::widgets::widget_p_with_text(AzString::from(
                            format!("{}", i + 1).as_str(),
                        ))
                        .with_ids_and_classes(IdOrClassVec::from_const_slice(STEPPER_CIRCLE_CLASS))
                        .with_css_props((skin.circle)(reached)),
                        Dom::create_div()
                            .with_ids_and_classes(IdOrClassVec::from_const_slice(
                                STEPPER_CONNECTOR_CLASS,
                            ))
                            .with_css_props((skin.connector)(conn_right_fill(i, last, current))),
                    ]
                    .into(),
                );

            let cell = Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(STEPPER_STEP_CLASS))
                .with_css_props((skin.cell)())
                .with_callbacks(
                    vec![
                        CoreCallbackData {
                            event: EventFilter::Hover(HoverEventFilter::Click),
                            callback: CoreCallback {
                                cb: on_step_click as usize,
                                ctx: OptionRefAny::None,
                            },
                            refany: state.clone(),
                        },
                        CoreCallbackData {
                            event: EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                            callback: CoreCallback {
                                cb: on_step_key as usize,
                                ctx: OptionRefAny::None,
                            },
                            refany: state.clone(),
                        },
                    ]
                    .into(),
                )
                .with_tab_index(crate::widgets::roving::item_tab_index(i, tab_stop))
                // A stepper is a spin button: the VALUE is which step you are
                // on, and "step 2 of 5" is the entire content of the control.
                .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                    role: azul_core::a11y::AccessibilityRole::SpinButton,
                    accessibility_value: Some(step_value(step_now, steps_total)).into(),
                    ..Default::default()
                })
                .with_children(
                    vec![
                        row,
                        crate::widgets::widget_p_with_text(label.clone())
                            .with_ids_and_classes(IdOrClassVec::from_const_slice(
                                STEPPER_LABEL_CLASS,
                            ))
                            .with_css_props((skin.label)(reached)),
                    ]
                    .into(),
                );

            children.push(cell);
        }

        // The stepper carries the theme's marker: the click restyle reads it
        // back to write the colours of the theme it was built in.
        let mut classes: Vec<IdOrClass> = STEPPER_CLASS.to_vec();
        classes.push(style_kit::marker(skin.theme));
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(classes))
            .with_css_props(container_style)
            .with_children(children.into())
    }
}

impl Default for Stepper {
    fn default() -> Self {
        Self::create(StringVec::from_const_slice(&[]))
    }
}

/// Click handler shared by all step cells: steps to the clicked cell, see
/// [`go_to_step_cell`].
extern "C" fn on_step_click(data: RefAny, info: CallbackInfo) -> Update {
    let clicked = info.get_hit_node();
    go_to_step_cell(data, info, clicked)
}

/// The stepper is a SPIN BUTTON (its value is the current step, WAI-ARIA APG
/// spinbutton): ONE Tab stop, and the arrow keys change the value - Up and
/// Right to the next step, Down and Left to the previous one, Home / End to
/// the first / last - holding at the ends. Focus and the Tab stop follow the
/// value, and the change is a click's in every other way (the state,
/// `on_step_change`, the live restyle, the announced value). A handled key's
/// default (spatial navigation) is cancelled, also at an end, so the arrows
/// never walk out of the stepper. Every other key, and every key held with
/// Alt, Ctrl, Cmd or Shift, keeps its default.
extern "C" fn on_step_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::{callbacks::FocusTarget, window::VirtualKeyCode as K};

    use crate::widgets::roving::{self, Step};

    let step = match roving::plain_key(&info.get_current_keyboard_state()) {
        Some(K::Up | K::Right) => Step::Next,
        Some(K::Down | K::Left) => Step::Previous,
        Some(K::Home) => Step::First,
        Some(K::End) => Step::Last,
        _ => return Update::DoNothing,
    };
    let focused = info.get_hit_node();
    let Some(parent) = info.get_parent(focused) else {
        return Update::DoNothing;
    };
    let cells = roving::items_of(&info, parent, STEPPER_STEP_CLASS_NAME);
    let Some(current) = cells.iter().position(|n| *n == focused) else {
        return Update::DoNothing;
    };
    let Some(target) = roving::step_target(current, cells.len(), step, false) else {
        return Update::DoNothing;
    };
    // Not our state (or already borrowed): leave the key alone rather than
    // move focus onto a step the value could not follow.
    if data.downcast_ref::<StepperStateWrapper>().is_none() {
        return Update::DoNothing;
    }

    info.prevent_default();
    if target == current {
        return Update::DoNothing;
    }
    // Focus moves BEFORE the user callback runs, so a focus it asks for wins.
    info.set_focus(FocusTarget::Id(cells[target]));
    go_to_step_cell(data, info, cells[target])
}

/// The value a stepper announces: "step N of M", 1-based.
fn step_value(current_step: usize, total_steps: usize) -> AzString {
    use crate::engine_words::{say, word_with, WordArg};

    let count = |n: usize| WordArg::Number(i64::try_from(n).unwrap_or(i64::MAX));
    say(&word_with(
        "azul-stepper-step",
        &[("step", count(current_step.saturating_add(1))), ("steps", count(total_steps))],
    ))
}

/// Steps to `clicked`, one of the step cells. Resolves the cell from its
/// sibling position (= the zero-based step index), and - only if the step
/// actually changed - updates the state, invokes the user callback, and
/// live-restyles every circle / connector / label (the segmented pattern).
/// The new step becomes the spin button's one Tab stop and every step
/// announces the new value.
fn go_to_step_cell(
    mut data: RefAny,
    mut info: CallbackInfo,
    clicked: azul_core::dom::DomNodeId,
) -> Update {
    use azul_core::dom::DomNodeId;

    let Some(parent) = info.get_parent(clicked) else {
        return Update::DoNothing;
    };

    // Collect the step cells in document order.
    let mut cells: Vec<DomNodeId> = Vec::new();
    let mut cur = info.get_first_child(parent);
    while let Some(node) = cur {
        cells.push(node);
        cur = info.get_next_sibling(node);
    }
    let count = cells.len();
    if count == 0 {
        return Update::DoNothing;
    }
    let last = count - 1;

    let Some(clicked_idx) = cells.iter().position(|n| *n == clicked) else {
        return Update::DoNothing;
    };

    let current = {
        let Some(st) = data.downcast_ref::<StepperStateWrapper>() else {
            return Update::DoNothing;
        };
        st.inner.current_step
    };
    if clicked_idx == current {
        // Clicked the already-current step — no change, no callback.
        return Update::DoNothing;
    }

    let result = {
        let Some(mut st) = data.downcast_mut::<StepperStateWrapper>() else {
            return Update::DoNothing;
        };
        st.inner.current_step = clicked_idx;
        let inner = st.inner;
        let st = &mut *st;
        match st.on_step_change.as_mut() {
            Some(StepperOnStepChange { callback, refany }) => {
                callback.invoke(refany.clone(), info, inner)
            }
            None => Update::DoNothing,
        }
    };

    // Live-restyle every cell: circle (reached → accent fill + white number),
    // its two connector half-lines, and its label - each the style the
    // stepper BUILT on the new step gives it (light face, dark twins), in the
    // theme it was built in (its marker class). The cascade, not this
    // handler, picks the mode's colours - now and after a light / dark switch.
    let skin = skin_for(style_kit::theme_of_classes(
        info.get_node_classes(parent).as_ref(),
    ));
    for (i, cell) in cells.iter().enumerate() {
        let reached = i <= clicked_idx;

        let Some(row) = info.get_first_child(*cell) else {
            continue;
        };
        let conn_left = info.get_first_child(row);
        let circle = conn_left.and_then(|cl| info.get_next_sibling(cl));
        let conn_right = circle.and_then(|c| info.get_next_sibling(c));
        let label = info.get_next_sibling(row);

        if let Some(circle) = circle {
            info.set_node_style(circle, (skin.circle)(reached).into());
        }
        if let Some(cl) = conn_left {
            info.set_node_style(cl, (skin.connector)(conn_left_fill(i, clicked_idx)).into());
        }
        if let Some(cr) = conn_right {
            info.set_node_style(
                cr,
                (skin.connector)(conn_right_fill(i, last, clicked_idx)).into(),
            );
        }
        if let Some(label) = label {
            info.set_node_style(label, (skin.label)(reached).into());
        }
    }

    // The new step is the spin button's one Tab stop, and every step
    // announces the new value - no rebuild follows to do either. Only real
    // step cells take part: an inner node that reached this handler has none
    // among its siblings.
    let items = crate::widgets::roving::items_of(&info, parent, STEPPER_STEP_CLASS_NAME);
    if let Some(stop) = items.iter().position(|n| *n == clicked) {
        crate::widgets::roving::set_stop(&mut info, &items, stop);
        let total = data
            .downcast_ref::<StepperStateWrapper>()
            .map_or(items.len(), |st| st.inner.total_steps);
        let value = step_value(clicked_idx, total);
        for item in &items {
            info.set_accessibility_value(*item, value.clone());
        }
    }

    result
}

impl From<Stepper> for Dom {
    fn from(s: Stepper) -> Self {
        s.dom()
    }
}

#[cfg(test)]
mod autotest_generated {
    use std::{
        collections::{BTreeMap, HashMap, HashSet},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, NodeId, NodeType},
        geom::{LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle},
    };
    use azul_css::{
        css::Css,
        props::basic::{length::SizeMetric, pixel::PixelValue},
        system::SystemStyle,
    };
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        solver3::{display_list::DisplayList, layout_tree::LayoutTree},
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Const-evaluated extremes
    //
    // `conn_left_fill` / `conn_right_fill` are `const fn`, so evaluating them at
    // the integer extremes in a `const` item makes the compiler itself prove
    // there is no overflow / no const-eval panic on the whole `usize` range.
    // ------------------------------------------------------------------

    const _LEFT_AT_MAX: ConnFill = conn_left_fill(usize::MAX, usize::MAX);
    const _LEFT_MAX_AT_ZERO: ConnFill = conn_left_fill(usize::MAX, 0);
    const _LEFT_ZERO_AT_MAX: ConnFill = conn_left_fill(0, usize::MAX);
    const _RIGHT_AT_MAX: ConnFill = conn_right_fill(usize::MAX, usize::MAX, usize::MAX);
    const _RIGHT_MAX_AT_ZERO: ConnFill = conn_right_fill(usize::MAX, 0, 0);
    const _RIGHT_ZERO_AT_MAX: ConnFill = conn_right_fill(0, usize::MAX, usize::MAX);

    // ------------------------------------------------------------------
    // Flattened node layout
    //
    // `convert_dom_into_compact_dom` walks the tree in pre-order, and one step
    // cell contributes exactly eight nodes — the circle and the label are both
    // `<p>` boxes wrapping one bare text node each (the widget label convention):
    //
    //     cell → row → [conn-left, circle <p> → text, conn-right] , label <p> → text
    //
    // so step `i` occupies `1 + 8*i ..= 8 + 8*i`. `flattened_layout_is_eight_nodes_per_step`
    // pins this against the real hierarchy so the click tests below cannot drift.
    // ------------------------------------------------------------------

    const NODES_PER_STEP: usize = 8;

    fn cell_node(i: usize) -> usize {
        1 + NODES_PER_STEP * i
    }
    fn row_node(i: usize) -> usize {
        2 + NODES_PER_STEP * i
    }
    fn conn_left_node(i: usize) -> usize {
        3 + NODES_PER_STEP * i
    }
    /// The circle's `<p>` box — the node the restyle writes to.
    fn circle_node(i: usize) -> usize {
        4 + NODES_PER_STEP * i
    }
    fn conn_right_node(i: usize) -> usize {
        6 + NODES_PER_STEP * i
    }
    /// The label's `<p>` box — the node the restyle writes to.
    fn label_node(i: usize) -> usize {
        7 + NODES_PER_STEP * i
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    fn labels(v: &[&str]) -> StringVec {
        StringVec::from_vec(v.iter().map(|s| AzString::from(*s)).collect::<Vec<_>>())
    }

    /// `n` distinct labels: `s0, s1, … s{n-1}`.
    fn n_labels(n: usize) -> StringVec {
        StringVec::from_vec(
            (0..n)
                .map(|i| AzString::from(format!("s{i}")))
                .collect::<Vec<_>>(),
        )
    }

    fn stepper(v: &[&str]) -> Stepper {
        Stepper::create(labels(v))
    }

    /// The declared properties of a style vec, in declaration order.
    fn properties(v: &CssPropertyWithConditionsVec) -> Vec<CssProperty> {
        v.as_ref().iter().map(|p| p.property.clone()).collect()
    }

    /// The *kind* of every declared property, in order (ignores the values).
    fn property_kinds(
        v: &CssPropertyWithConditionsVec,
    ) -> Vec<core::mem::Discriminant<CssProperty>> {
        v.as_ref()
            .iter()
            .map(|p| core::mem::discriminant(&p.property))
            .collect()
    }

    /// Asserts a style vec declares each property kind at most once and attaches
    /// no selector conditions. A duplicate is silently last-wins (hiding a value
    /// conflict); a stray condition leaves the node unstyled until some selector
    /// state happens to match.
    fn assert_unconditional_and_unique(v: &CssPropertyWithConditionsVec, ctx: &str) {
        let mut seen = HashSet::new();
        for p in v.as_ref() {
            assert!(
                p.apply_if.as_ref().is_empty(),
                "{ctx}: {:?} is conditional, not an unconditional declaration",
                p.property
            );
            assert!(
                seen.insert(core::mem::discriminant(&p.property)),
                "{ctx}: {:?} is declared twice",
                p.property
            );
        }
        assert_eq!(
            seen.len(),
            v.as_ref().len(),
            "{ctx}: declaration count / kind count disagree"
        );
    }

    /// The single background layer of a background vec, asserting there is
    /// exactly one and that it is a flat colour (a gradient would not be `Color`).
    fn only_color(bg: &StyleBackgroundContentVec) -> ColorU {
        assert_eq!(
            bg.as_ref().len(),
            1,
            "a stepper fill must be a single background layer"
        );
        match &bg.as_ref()[0] {
            StyleBackgroundContent::Color(c) => *c,
            other => panic!("stepper background is not a flat colour: {other:?}"),
        }
    }

    /// `ConnFill` derives neither `Debug` nor `PartialEq`, so the three variants
    /// are compared through the one thing they actually control: the colour.
    fn fill_color(f: ConnFill) -> ColorU {
        only_color(&f.bg())
    }

    fn background_color(props: &[CssProperty]) -> Option<ColorU> {
        let found: Vec<&StyleBackgroundContentVec> = props
            .iter()
            .filter_map(|p| match p {
                CssProperty::BackgroundContent(v) => v.get_property(),
                _ => None,
            })
            .collect();
        assert!(
            found.len() <= 1,
            "a stepper node must declare at most one background"
        );
        found.first().map(|bg| only_color(bg))
    }

    fn text_color(props: &[CssProperty]) -> Option<ColorU> {
        let found: Vec<ColorU> = props
            .iter()
            .filter_map(|p| match p {
                CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
                _ => None,
            })
            .collect();
        assert!(
            found.len() <= 1,
            "a stepper node must declare at most one text colour"
        );
        found.first().copied()
    }

    /// The raw `PixelValue` of `width` / `height` (the sizing *enums*), so the
    /// metric can be asserted separately — the circle is absolute `px`, the
    /// indicator row is a `%`.
    fn width_value(props: &[CssProperty]) -> Option<PixelValue> {
        props.iter().find_map(|p| match p {
            CssProperty::Width(v) => match v.get_property() {
                Some(LayoutWidth::Px(pv)) => Some(*pv),
                _ => None,
            },
            _ => None,
        })
    }

    fn height_value(props: &[CssProperty]) -> Option<PixelValue> {
        props.iter().find_map(|p| match p {
            CssProperty::Height(v) => match v.get_property() {
                Some(LayoutHeight::Px(pv)) => Some(*pv),
                _ => None,
            },
            _ => None,
        })
    }

    fn min_width_value(props: &[CssProperty]) -> Option<PixelValue> {
        props.iter().find_map(|p| match p {
            CssProperty::MinWidth(v) => v.get_property().map(|x| x.inner),
            _ => None,
        })
    }

    fn font_size_value(props: &[CssProperty]) -> Option<PixelValue> {
        props.iter().find_map(|p| match p {
            CssProperty::FontSize(v) => v.get_property().map(|x| x.inner),
            _ => None,
        })
    }

    fn padding_top_value(props: &[CssProperty]) -> Option<PixelValue> {
        props.iter().find_map(|p| match p {
            CssProperty::PaddingTop(v) => v.get_property().map(|x| x.inner),
            _ => None,
        })
    }

    fn flex_grow_value(props: &[CssProperty]) -> Option<f32> {
        props.iter().find_map(|p| match p {
            CssProperty::FlexGrow(v) => v.get_property().map(|f| f.inner.get()),
            _ => None,
        })
    }

    /// The four corner radii as `(top-left, top-right, bottom-left, bottom-right)`.
    fn radii(
        props: &[CssProperty],
    ) -> (
        Option<PixelValue>,
        Option<PixelValue>,
        Option<PixelValue>,
        Option<PixelValue>,
    ) {
        let find = |f: &dyn Fn(&CssProperty) -> Option<PixelValue>| props.iter().find_map(f);
        (
            find(&|p| match p {
                CssProperty::BorderTopLeftRadius(v) => v.get_property().map(|r| r.inner),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::BorderTopRightRadius(v) => v.get_property().map(|r| r.inner),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::BorderBottomLeftRadius(v) => v.get_property().map(|r| r.inner),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::BorderBottomRightRadius(v) => v.get_property().map(|r| r.inner),
                _ => None,
            }),
        )
    }

    /// The `f32` of a `PixelValue`, asserting it is an absolute `px` length. An
    /// `em`/`%` slipping into the circle geometry would resolve against the
    /// parent font/box instead of the intended fixed size.
    fn px(pv: PixelValue) -> f32 {
        assert_eq!(
            pv.metric,
            SizeMetric::Px,
            "stepper geometry must be absolute px, got {:?}",
            pv.metric
        );
        pv.number.get()
    }

    /// Perceived brightness (0..=255) of an sRGB colour, Rec.709 weights. Kept to
    /// plain `+`/`*` (no gamma expansion) so the readability assertions stay exact
    /// and toolchain-independent.
    fn luma(c: ColorU) -> f32 {
        0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b)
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

    /// The UNCONDITIONAL properties of a rendered node's *inline* style - its
    /// light face - in declaration order. The dark twins `dom()` appends after
    /// them are pinned by `dom_appends_the_dark_twins_after_the_light_face`.
    fn inline_properties(node: &Dom) -> Vec<CssProperty> {
        node.root
            .style
            .iter_inline_properties()
            .filter(|(_, conds)| conds.as_ref().is_empty())
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Every inline declaration of a rendered node, conditions included.
    fn inline_declarations(node: &Dom) -> Vec<CssPropertyWithConditions> {
        node.root
            .style
            .iter_inline_properties()
            .map(|(p, c)| CssPropertyWithConditions {
                property: p.clone(),
                apply_if: c.clone(),
            })
            .collect()
    }

    #[test]
    fn dom_appends_the_dark_twins_after_the_light_face() {
        let dom = Stepper::create(n_labels(3)).with_current_step(1).with_theme(UiTheme::Flat).dom();
        for (i, cell) in dom.children.as_ref().iter().enumerate() {
            let reached = i <= 1;
            let circle = inline_declarations(circle_of(row_of(cell)));
            let label = inline_declarations(label_of(cell));
            assert_eq!(
                &circle[circle_style(reached).as_ref().len()..],
                circle_dark_twins(reached).as_slice(),
                "circle {i}"
            );
            assert_eq!(
                &label[label_style(reached).as_ref().len()..],
                label_dark_twins(reached).as_slice(),
                "label {i}"
            );
        }
    }

    /// The true recursive descendant count of a `Dom` — what
    /// `estimated_total_children` is documented to cache. Under-counting makes
    /// `convert_dom_into_compact_dom` under-allocate and panic.
    fn recursive_descendants(node: &Dom) -> usize {
        node.children
            .as_ref()
            .iter()
            .map(|c| 1 + recursive_descendants(c))
            .sum()
    }

    fn step_cell(dom: &Dom, i: usize) -> &Dom {
        &dom.children.as_ref()[i]
    }
    fn row_of(cell: &Dom) -> &Dom {
        &cell.children.as_ref()[0]
    }
    fn label_of(cell: &Dom) -> &Dom {
        &cell.children.as_ref()[1]
    }
    fn conn_left_of(row: &Dom) -> &Dom {
        &row.children.as_ref()[0]
    }
    fn circle_of(row: &Dom) -> &Dom {
        &row.children.as_ref()[1]
    }
    fn conn_right_of(row: &Dom) -> &Dom {
        &row.children.as_ref()[2]
    }

    /// Boundary + "negative" step indices. `usize` has no negative values, so a
    /// `-1` handed in through FFI arrives here as `usize::MAX`; both wrapped
    /// forms are included so the setter is exercised at the two's-complement ends.
    fn boundary_indices() -> Vec<usize> {
        vec![
            0,
            1,
            2,
            usize::MAX / 2,
            usize::MAX / 2 + 1,
            usize::MAX - 1,
            usize::MAX,
            (-1i64) as usize,
            i64::MIN as usize,
            u32::MAX as usize,
        ]
    }

    /// Adversarial step labels: empty, whitespace, combining marks, ZWJ emoji,
    /// RTL, embedded NULs (`AzString` is length-based, so a NUL must not
    /// truncate), control characters, and a string far longer than any plausible
    /// step caption.
    fn adversarial_strings() -> Vec<String> {
        let mut v: Vec<String> = [
            "",
            "Details",
            " ",
            "e\u{0301}",                                   // e + combining acute
            "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}", // ZWJ family emoji
            "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",                // RTL Hebrew
            "\0",                                          // a single NUL
            "a\0b",                                        // embedded NUL
            "\u{FFFD}\u{202E}\u{200B}",                    // replacement, RTL override, ZWSP
            "line\nbreak\ttab",                            // control characters
            "-9223372036854775808",                        // i64::MIN as a caption
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        v.push("x".repeat(100_000));
        v
    }

    /// Forces the `fn`-item -> `fn`-pointer coercion the `Into` bound needs.
    fn cb(f: StepperOnStepChangeCallbackType) -> StepperOnStepChangeCallback {
        f.into()
    }

    /// A `RefAny` payload recording every state a user `on_step_change` observes.
    struct StepLog {
        seen: Vec<StepperState>,
    }

    extern "C" fn record_step(mut data: RefAny, _: CallbackInfo, state: StepperState) -> Update {
        if let Some(mut log) = data.downcast_mut::<StepLog>() {
            log.seen.push(state);
        }
        Update::RefreshDom
    }

    extern "C" fn step_do_nothing(_: RefAny, _: CallbackInfo, _: StepperState) -> Update {
        Update::DoNothing
    }

    extern "C" fn step_refresh_all(_: RefAny, _: CallbackInfo, state: StepperState) -> Update {
        // `current_step` is read (and discarded) purely so this body cannot be
        // identical-code-folded onto another handler; the tests below compare
        // callback function pointers for equality/inequality.
        let _ = state.current_step;
        Update::RefreshDomAllWindows
    }

    /// A payload whose callback tries to read the *same* `StepperStateWrapper`
    /// `RefAny` that the handler is currently holding a mutable borrow on.
    struct ReentrantProbe {
        /// A clone of the state `RefAny` the handler was invoked with.
        state: RefAny,
        /// `Some(step)` if the re-entrant read succeeded, `None` if it was
        /// refused. Starts as `Some(usize::MAX)` so "never ran" is distinguishable.
        saw_step: Option<usize>,
        calls: usize,
    }

    extern "C" fn probe_state_reentrantly(
        mut data: RefAny,
        _: CallbackInfo,
        _: StepperState,
    ) -> Update {
        if let Some(mut probe) = data.downcast_mut::<ReentrantProbe>() {
            probe.calls += 1;
            let mut state = probe.state.clone();
            probe.saw_step = state
                .downcast_ref::<StepperStateWrapper>()
                .map(|w| w.inner.current_step);
        }
        Update::DoNothing
    }

    fn logged(data: &mut RefAny) -> Vec<StepperState> {
        data.downcast_ref::<StepLog>()
            .expect("payload must still be a StepLog")
            .seen
            .clone()
    }

    fn current_step_of(data: &mut RefAny) -> usize {
        data.downcast_ref::<StepperStateWrapper>()
            .expect("payload must still be a StepperStateWrapper")
            .inner
            .current_step
    }

    /// The `RefAny` carried by step `i`'s click callback.
    fn step_state(dom: &Dom, i: usize) -> RefAny {
        dom.children.as_ref()[i]
            .root
            .get_callbacks()
            .as_ref()
            .first()
            .expect("every step cell must carry the click callback")
            .refany
            .clone()
    }

    fn node(idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    /// A `DomNodeId` whose node component is `None` — the "no concrete node was
    /// hit" case. `CallbackInfo::set_css_property` *panics* on such an id, so the
    /// handler must bail out long before reaching the restyle loop.
    fn node_none() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::NONE,
        }
    }

    /// A `DomLayoutResult` with an *empty* layout tree: `on_step_click` only walks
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

    /// Renders `s`, then hands back both the flattened DOM *and* the very `RefAny`
    /// the widget registered on step 0's mouse-up callback. Driving the handler
    /// with these two is the real wiring — nothing is re-created by hand, so a
    /// mismatch between what `dom()` stores and what the handler expects cannot
    /// hide behind the fixture. Requires at least one label.
    fn flatten(s: Stepper) -> (StyledDom, RefAny) {
        let dom = s.dom();
        let state = step_state(&dom, 0);
        (StyledDom::create_from_dom(dom), state)
    }

    /// Invokes `on_step_click` against a `LayoutWindow` holding `styled` (or
    /// nothing at all, when `styled` is `None`), with `hit` as the hit node.
    /// Returns the `Update` plus every recorded `CallbackChange`.
    fn run_click(
        styled: Option<StyledDom>,
        hit: DomNodeId,
        data: RefAny,
    ) -> (Update, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        if let Some(sd) = styled {
            layout_window
                .layout_results
                .insert(DomId::ROOT_ID, layout_result(sd));
        }

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState::default();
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
            hit,
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let update = on_step_click(data, info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (update, recorded)
    }

    /// Every colour the live restyle wrote, as `(flattened node index, "bg" |
    /// "text", colour)` in emission order. Panics on any property other than the
    /// two the handler is documented to write. The roving Tab stop and the
    /// announced value a step change also writes are not colours and are
    /// skipped (the spin-button tests below check them).
    fn restyle_writes(changes: &[CallbackChange]) -> Vec<(usize, &'static str, ColorU)> {
        use azul_css::props::property::CssPropertyType;
        let mut out = Vec::new();
        for (node, style) in inline_writes(changes) {
            // The LIGHT resting face: the last unconditional declaration of
            // each colour (the dark twins travel in the same style).
            let resting = |ty: CssPropertyType| {
                style
                    .iter_inline_properties()
                    .filter(|(p, c)| c.as_ref().is_empty() && p.get_type() == ty)
                    .last()
                    .map(|(p, _)| p.clone())
            };
            if let Some(CssProperty::BackgroundContent(v)) =
                resting(CssPropertyType::BackgroundContent)
            {
                let layers = v
                    .get_property()
                    .expect("the restyle must write an exact background");
                out.push((node, "bg", only_color(layers)));
            }
            if let Some(CssProperty::TextColor(v)) = resting(CssPropertyType::TextColor) {
                let c = v
                    .get_property()
                    .expect("the restyle must write an exact text colour");
                out.push((node, "text", c.inner));
            }
        }
        out
    }

    /// Every part style the live restyle wrote (`set_node_style`), as
    /// `(node index, style)` in emission order. The restyle pins no value: any
    /// other change is a bug (a `ChangeNodeCssProperties` would outlive a light
    /// / dark switch).
    fn inline_writes(changes: &[CallbackChange]) -> Vec<(usize, Css)> {
        changes
            .iter()
            .filter_map(|change| match change {
                CallbackChange::SetNodeStyle { node_id, style, .. } => {
                    Some((node_id.index(), style.clone()))
                }
                // The restyle must never go back to BAKED overrides: they
                // outrank the cascade and go stale on a mode switch (V1).
                baked @ CallbackChange::ChangeNodeCssProperties { .. } => {
                    panic!("the restyle must only replace inline styles, got {baked:?}")
                }
                // Everything else a step emits is not a style write: the one
                // tab stop and the focus moving with the step, the live
                // "step N of M" value, the handled key (S2).
                _ => None,
            })
            .collect()
    }

    /// What a correct restyle of an `n`-step stepper landing on `clicked` looks
    /// like: per step the circle fill + number, both connector halves and the
    /// label colour, in the handler's documented emission order.
    fn expected_restyle(n: usize, clicked: usize) -> Vec<(usize, &'static str, ColorU)> {
        let last = n.saturating_sub(1);
        let mut out = Vec::with_capacity(5 * n);
        for i in 0..n {
            let reached = i <= clicked;
            out.push((
                circle_node(i),
                "bg",
                if reached {
                    ACCENT_COLOR
                } else {
                    MUTED_CIRCLE_COLOR
                },
            ));
            out.push((
                circle_node(i),
                "text",
                if reached { WHITE } else { MUTED_TEXT_COLOR },
            ));
            out.push((
                conn_left_node(i),
                "bg",
                fill_color(conn_left_fill(i, clicked)),
            ));
            out.push((
                conn_right_node(i),
                "bg",
                fill_color(conn_right_fill(i, last, clicked)),
            ));
            out.push((
                label_node(i),
                "text",
                if reached {
                    DARK_TEXT_COLOR
                } else {
                    MUTED_TEXT_COLOR
                },
            ));
        }
        out
    }

    // ==================================================================
    // ConnFill::bg
    // ==================================================================

    #[test]
    fn conn_fill_bg_maps_each_variant_to_its_own_flat_colour() {
        assert_eq!(fill_color(ConnFill::Accent), ACCENT_COLOR);
        assert_eq!(fill_color(ConnFill::Muted), CONNECTOR_MUTED_COLOR);
        assert_eq!(fill_color(ConnFill::Hidden), TRANSPARENT_COLOR);
    }

    #[test]
    fn conn_fill_bg_colours_are_pairwise_distinct_and_correctly_opaque() {
        let accent = fill_color(ConnFill::Accent);
        let muted = fill_color(ConnFill::Muted);
        let hidden = fill_color(ConnFill::Hidden);

        assert_ne!(
            accent, muted,
            "reached and unreached connectors must be distinguishable"
        );
        assert_ne!(accent, hidden);
        assert_ne!(muted, hidden);

        assert_eq!(
            accent.a, 255,
            "a translucent accent track lets the page bleed through"
        );
        assert_eq!(
            muted.a, 255,
            "a translucent muted track lets the page bleed through"
        );
        assert_eq!(
            hidden.a, 0,
            "the row-end connector must be fully transparent, not merely pale"
        );
    }

    #[test]
    fn conn_fill_bg_is_pure_and_single_layered() {
        // Called four times per step on every click; a hidden `static mut` cache
        // or an accumulating vec would show up as drift between two calls.
        for f in [ConnFill::Accent, ConnFill::Muted, ConnFill::Hidden] {
            let a = f.bg();
            let b = f.bg();
            assert_eq!(a, b, "ConnFill::bg is not pure");
            assert_eq!(a.as_ref().len(), 1, "a connector fill is exactly one layer");
        }
    }

    // ==================================================================
    // row_style
    // ==================================================================

    #[test]
    fn row_style_is_a_full_width_vertically_centred_flex_row() {
        let style = row_style();
        let props = properties(&style);
        assert_eq!(
            props.len(),
            4,
            "the indicator row declares exactly four properties"
        );

        assert!(
            props.iter().any(|p| matches!(
                p, CssProperty::Display(d) if d.get_property() == Some(&LayoutDisplay::Flex))),
            "the indicator row must be a flex box"
        );
        assert!(
            props.iter().any(|p| matches!(
                p, CssProperty::FlexDirection(d)
                    if d.get_property() == Some(&LayoutFlexDirection::Row))),
            "connectors sit left/right of the circle, so the row is horizontal"
        );
        assert!(
            props.iter().any(|p| matches!(
                p, CssProperty::AlignItems(a)
                    if a.get_property() == Some(&LayoutAlignItems::Center))),
            "the 2px connectors must be centred on the 28px circle"
        );
    }

    #[test]
    fn row_style_width_is_a_full_percentage_not_a_pixel_length() {
        // A `px` width here would stop the flex-grow connectors from having any
        // space to fill, collapsing the track to nothing at every cell width.
        let style = row_style();
        let w = width_value(&properties(&style)).expect("the indicator row must declare a width");
        assert_eq!(
            w.metric,
            SizeMetric::Percent,
            "the row width must be relative to the cell"
        );
        assert!(
            (w.number.get() - 100.0).abs() < f32::EPSILON,
            "the row must span the whole cell, got {}",
            w.number.get()
        );
    }

    #[test]
    fn row_style_is_unconditional_unique_and_pure() {
        assert_unconditional_and_unique(&row_style(), "row_style");
        assert_eq!(
            properties(&row_style()),
            properties(&row_style()),
            "row_style is not pure"
        );
    }

    // ==================================================================
    // circle_style
    // ==================================================================

    #[test]
    fn circle_style_declares_the_same_property_set_for_both_states() {
        // A property present in one state but not the other would not be reset on
        // restyle — the circle would keep a stale declaration after a click.
        let reached = circle_style(true);
        let unreached = circle_style(false);

        // Nineteen: the eight of `CIRCLE_BASE` (R5 made `box-sizing:
        // border-box` part of it), then flat's eleven.
        assert_eq!(
            reached.as_ref().len(),
            19,
            "the circle declares nineteen properties"
        );
        assert_eq!(unreached.as_ref().len(), 19);
        assert_eq!(
            property_kinds(&reached),
            property_kinds(&unreached),
            "the two circle states must declare the same properties in the same order"
        );
    }

    #[test]
    fn circle_style_colours_are_the_only_reached_dependent_declarations() {
        let reached = properties(&circle_style(true));
        let unreached = properties(&circle_style(false));

        assert_eq!(background_color(&reached), Some(ACCENT_COLOR));
        assert_eq!(text_color(&reached), Some(WHITE));
        assert_eq!(background_color(&unreached), Some(MUTED_CIRCLE_COLOR));
        assert_eq!(text_color(&unreached), Some(MUTED_TEXT_COLOR));

        // Everything that is not a colour must be byte-identical between states.
        let strip = |v: &[CssProperty]| -> Vec<CssProperty> {
            v.iter()
                .filter(|p| {
                    !matches!(
                        p,
                        CssProperty::BackgroundContent(_) | CssProperty::TextColor(_)
                    )
                })
                .cloned()
                .collect()
        };
        assert_eq!(
            strip(&reached),
            strip(&unreached),
            "reached-ness leaked into a non-colour property"
        );
    }

    #[test]
    fn circle_style_geometry_is_a_fixed_pixel_circle() {
        for reached in [false, true] {
            let props = properties(&circle_style(reached));
            let ctx = format!("reached={reached}");

            let w = px(width_value(&props).expect("width"));
            let h = px(height_value(&props).expect("height"));
            let mw = px(min_width_value(&props).expect("min-width"));

            assert!(
                (w - CIRCLE_SIZE as f32).abs() < f32::EPSILON,
                "{ctx}: width"
            );
            assert!(
                (h - CIRCLE_SIZE as f32).abs() < f32::EPSILON,
                "{ctx}: height"
            );
            assert!(
                (mw - CIRCLE_SIZE as f32).abs() < f32::EPSILON,
                "{ctx}: without a min-width the circle would squash in a tight flex row"
            );
            assert!(
                (w - h).abs() < f32::EPSILON,
                "{ctx}: a circle must be square"
            );

            let (tl, tr, bl, br) = radii(&props);
            let r = CIRCLE_RADIUS as f32;
            for (corner, v) in [
                ("top-left", tl),
                ("top-right", tr),
                ("bottom-left", bl),
                ("bottom-right", br),
            ] {
                let v = px(v.unwrap_or_else(|| panic!("{ctx}: missing {corner} radius")));
                assert!(
                    (v - r).abs() < f32::EPSILON,
                    "{ctx}: {corner} radius is {v}, want {r}"
                );
            }

            assert_eq!(
                CIRCLE_RADIUS * 2,
                CIRCLE_SIZE,
                "a radius that is not half the box renders a rounded square, not a circle"
            );
            assert_eq!(
                flex_grow_value(&props),
                Some(0.0),
                "{ctx}: the circle must keep its fixed size, not stretch"
            );
            assert!(
                (px(font_size_value(&props).expect("font size")) - 13.0).abs() < f32::EPSILON,
                "{ctx}: font size"
            );
        }
    }

    #[test]
    fn circle_style_centres_its_number_and_declares_the_interaction_affordances() {
        for reached in [false, true] {
            let props = properties(&circle_style(reached));
            let ctx = format!("reached={reached}");

            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::JustifyContent(j)
                        if j.get_property() == Some(&LayoutJustifyContent::Center))),
                "{ctx}: the step number must be horizontally centred in the circle"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::AlignItems(a)
                        if a.get_property() == Some(&LayoutAlignItems::Center))),
                "{ctx}: the step number must be vertically centred in the circle"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::TextAlign(t)
                        if t.get_property() == Some(&StyleTextAlign::Center))),
                "{ctx}: text-align"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::Cursor(c) if c.get_property() == Some(&StyleCursor::Pointer))),
                "{ctx}: a clickable step must show the pointer cursor"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::UserSelect(u)
                        if u.get_property() == Some(&StyleUserSelect::None))),
                "{ctx}: click-dragging a step must not select its number"
            );
        }
    }

    #[test]
    fn circle_style_keeps_the_number_readable_and_opaque() {
        for reached in [false, true] {
            let props = properties(&circle_style(reached));
            let bg = background_color(&props).expect("background");
            let fg = text_color(&props).expect("text colour");

            assert_eq!(
                bg.a, 255,
                "reached={reached}: a translucent circle lets the page bleed through"
            );
            assert_eq!(fg.a, 255, "reached={reached}: translucent number");
            assert_ne!(
                bg, fg,
                "reached={reached}: an invisible number is not a step indicator"
            );
            assert!(
                (luma(bg) - luma(fg)).abs() >= 60.0,
                "reached={reached}: brightness gap {:.1} is too low to read",
                (luma(bg) - luma(fg)).abs()
            );
        }

        // The two states must be visually distinguishable — that is the entire
        // point of a progress indicator.
        assert_ne!(
            background_color(&properties(&circle_style(true))),
            background_color(&properties(&circle_style(false)))
        );
    }

    #[test]
    fn circle_style_is_unconditional_unique_and_pure() {
        for reached in [false, true] {
            let ctx = format!("circle_style({reached})");
            assert_unconditional_and_unique(&circle_style(reached), &ctx);
            assert_eq!(
                properties(&circle_style(reached)),
                properties(&circle_style(reached)),
                "{ctx} is not pure"
            );
        }
    }

    // ==================================================================
    // connector_style
    // ==================================================================

    #[test]
    fn connector_style_declares_only_grow_height_and_fill() {
        for f in [ConnFill::Accent, ConnFill::Muted, ConnFill::Hidden] {
            let style = connector_style(f);
            let props = properties(&style);
            assert_eq!(
                props.len(),
                3,
                "a connector half-line declares exactly three properties"
            );

            assert_eq!(
                flex_grow_value(&props),
                Some(1.0),
                "a connector must absorb all leftover width, otherwise the track is invisible"
            );
            let h = px(height_value(&props).expect("a connector must declare a height"));
            assert!(
                (h - CONNECTOR_HEIGHT as f32).abs() < f32::EPSILON,
                "connector height {h}, want {CONNECTOR_HEIGHT}"
            );
            assert_eq!(background_color(&props), Some(fill_color(f)));
        }
    }

    #[test]
    fn connector_style_geometry_is_independent_of_the_fill() {
        // A hidden connector must still reserve exactly the same box as a visible
        // one, or the circles would shift horizontally at the row's two ends.
        let strip = |f: ConnFill| -> Vec<CssProperty> {
            properties(&connector_style(f))
                .into_iter()
                .filter(|p| !matches!(p, CssProperty::BackgroundContent(_)))
                .collect()
        };
        let accent = strip(ConnFill::Accent);
        assert_eq!(
            accent,
            strip(ConnFill::Muted),
            "muted connectors changed shape"
        );
        assert_eq!(
            accent,
            strip(ConnFill::Hidden),
            "hidden connectors changed shape"
        );
        assert_eq!(
            property_kinds(&connector_style(ConnFill::Accent)),
            property_kinds(&connector_style(ConnFill::Hidden)),
            "a hidden connector must declare the same properties, only a different colour"
        );
    }

    #[test]
    fn connector_style_is_unconditional_unique_and_pure() {
        for (name, f) in [
            ("accent", ConnFill::Accent),
            ("muted", ConnFill::Muted),
            ("hidden", ConnFill::Hidden),
        ] {
            let ctx = format!("connector_style({name})");
            assert_unconditional_and_unique(&connector_style(f), &ctx);
            assert_eq!(
                properties(&connector_style(f)),
                properties(&connector_style(f)),
                "{ctx} is not pure"
            );
        }
    }

    // ==================================================================
    // label_style
    // ==================================================================

    #[test]
    fn label_style_declares_the_same_properties_for_both_states() {
        let reached = label_style(true);
        let unreached = label_style(false);
        assert_eq!(reached.as_ref().len(), LABEL_BASE.len() + 4, "the structure, then flat's size, place and ink");
        assert_eq!(unreached.as_ref().len(), reached.as_ref().len());
        assert_eq!(property_kinds(&reached), property_kinds(&unreached));
    }

    #[test]
    fn label_style_colour_is_the_only_reached_dependent_declaration() {
        let reached = properties(&label_style(true));
        let unreached = properties(&label_style(false));

        assert_eq!(text_color(&reached), Some(DARK_TEXT_COLOR));
        assert_eq!(text_color(&unreached), Some(MUTED_TEXT_COLOR));
        assert_ne!(
            text_color(&reached),
            text_color(&unreached),
            "reached and upcoming labels must be distinguishable"
        );
        assert_eq!(
            background_color(&reached),
            None,
            "a step label paints no background"
        );

        let strip = |v: &[CssProperty]| -> Vec<CssProperty> {
            v.iter()
                .filter(|p| !matches!(p, CssProperty::TextColor(_)))
                .cloned()
                .collect()
        };
        assert_eq!(
            strip(&reached),
            strip(&unreached),
            "reached-ness leaked past the colour"
        );
    }

    #[test]
    fn label_style_geometry_and_affordances() {
        for reached in [false, true] {
            let props = properties(&label_style(reached));
            let ctx = format!("reached={reached}");

            assert!(
                (px(font_size_value(&props).expect("font size")) - 12.0).abs() < f32::EPSILON,
                "{ctx}: labels are one point smaller than the circle number"
            );
            assert!(
                (px(padding_top_value(&props).expect("padding-top")) - 6.0).abs() < f32::EPSILON,
                "{ctx}: the label must clear the indicator row"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::TextAlign(t)
                        if t.get_property() == Some(&StyleTextAlign::Center))),
                "{ctx}: labels are centred under their circle"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::Cursor(c) if c.get_property() == Some(&StyleCursor::Pointer))),
                "{ctx}: the label is part of the clickable cell"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::UserSelect(u)
                        if u.get_property() == Some(&StyleUserSelect::None))),
                "{ctx}: click-dragging must not select the caption"
            );
        }
    }

    #[test]
    fn label_style_stays_readable_on_a_white_page() {
        for reached in [false, true] {
            let fg = text_color(&properties(&label_style(reached))).expect("text colour");
            assert_eq!(fg.a, 255, "reached={reached}: translucent label text");
            assert!(
                (luma(WHITE) - luma(fg)) >= 60.0,
                "reached={reached}: label brightness gap against white is only {:.1}",
                luma(WHITE) - luma(fg)
            );
        }
    }

    #[test]
    fn label_style_is_unconditional_unique_and_pure() {
        for reached in [false, true] {
            let ctx = format!("label_style({reached})");
            assert_unconditional_and_unique(&label_style(reached), &ctx);
            assert_eq!(
                properties(&label_style(reached)),
                properties(&label_style(reached)),
                "{ctx} is not pure"
            );
        }
    }

    // ==================================================================
    // conn_left_fill  (numeric)
    // ==================================================================

    #[test]
    fn conn_left_fill_hides_the_leading_edge_whatever_the_current_step() {
        // Step 0 has nothing to its left; a visible stub there would stick out of
        // the row. Index 0 must win over *every* `current`, including `usize::MAX`.
        for current in [0usize, 1, 2, usize::MAX / 2, usize::MAX - 1, usize::MAX] {
            assert_eq!(
                fill_color(conn_left_fill(0, current)),
                TRANSPARENT_COLOR,
                "current={current}: the row's leading edge must stay hidden"
            );
        }
    }

    #[test]
    fn conn_left_fill_is_accent_up_to_and_including_the_current_step() {
        for current in 0..6usize {
            for i in 1..8usize {
                let want = if i <= current {
                    ACCENT_COLOR
                } else {
                    CONNECTOR_MUTED_COLOR
                };
                assert_eq!(
                    fill_color(conn_left_fill(i, current)),
                    want,
                    "i={i}, current={current}: wrong left-connector fill"
                );
            }
        }
    }

    #[test]
    fn conn_left_fill_at_the_integer_extremes_does_not_panic() {
        // `usize::MAX` is also what a `-1` handed in through FFI looks like.
        let cases: [(usize, usize, ColorU); 7] = [
            (usize::MAX, usize::MAX, ACCENT_COLOR),
            (usize::MAX, usize::MAX - 1, CONNECTOR_MUTED_COLOR),
            (usize::MAX - 1, usize::MAX, ACCENT_COLOR),
            (usize::MAX, 0, CONNECTOR_MUTED_COLOR),
            (1, usize::MAX, ACCENT_COLOR),
            ((-1i64) as usize, (-1i64) as usize, ACCENT_COLOR),
            (i64::MIN as usize, usize::MAX, ACCENT_COLOR),
        ];
        for (i, current, want) in cases {
            assert_eq!(
                fill_color(conn_left_fill(i, current)),
                want,
                "i={i}, current={current}"
            );
        }
    }

    #[test]
    fn conn_left_fill_is_monotone_in_the_current_step() {
        // Advancing the wizard may only ever fill more of the track, never unfill
        // an already-accented segment.
        for i in 1..6usize {
            let mut seen_accent = false;
            for current in 0..12usize {
                let accent = fill_color(conn_left_fill(i, current)) == ACCENT_COLOR;
                if seen_accent {
                    assert!(
                        accent,
                        "i={i}: the left connector un-filled at current={current}"
                    );
                }
                seen_accent |= accent;
            }
            assert!(seen_accent, "i={i}: the left connector never fills");
        }
    }

    #[test]
    fn conn_left_fill_only_ever_returns_one_of_the_three_known_colours() {
        for i in 0..8usize {
            for current in 0..8usize {
                let c = fill_color(conn_left_fill(i, current));
                assert!(
                    c == ACCENT_COLOR || c == CONNECTOR_MUTED_COLOR || c == TRANSPARENT_COLOR,
                    "i={i}, current={current}: unexpected colour {c:?}"
                );
            }
        }
    }

    // ==================================================================
    // conn_right_fill  (numeric)
    // ==================================================================

    #[test]
    fn conn_right_fill_hides_the_trailing_edge_of_the_last_step() {
        for last in [0usize, 1, 4, usize::MAX] {
            for current in [0usize, 1, usize::MAX] {
                assert_eq!(
                    fill_color(conn_right_fill(last, last, current)),
                    TRANSPARENT_COLOR,
                    "last={last}, current={current}: the row's trailing edge must stay hidden"
                );
            }
        }
    }

    #[test]
    fn conn_right_fill_is_accent_strictly_before_the_current_step() {
        let last = 7usize;
        for current in 0..8usize {
            for i in 0..last {
                let want = if i < current {
                    ACCENT_COLOR
                } else {
                    CONNECTOR_MUTED_COLOR
                };
                assert_eq!(
                    fill_color(conn_right_fill(i, last, current)),
                    want,
                    "i={i}, last={last}, current={current}: wrong right-connector fill"
                );
            }
        }
    }

    #[test]
    fn conn_right_fill_lets_last_win_over_an_accent_current() {
        // `i == last` is checked first, so a `current` beyond the end must not
        // paint a stub past the final circle.
        for current in [3usize, 4, 100, usize::MAX] {
            assert_eq!(
                fill_color(conn_right_fill(3, 3, current)),
                TRANSPARENT_COLOR,
                "current={current}: the last step grew a trailing accent stub"
            );
        }
    }

    #[test]
    fn conn_right_fill_at_the_integer_extremes_does_not_panic() {
        let cases: [(usize, usize, usize, ColorU); 7] = [
            (usize::MAX, usize::MAX, usize::MAX, TRANSPARENT_COLOR),
            (usize::MAX - 1, usize::MAX, usize::MAX, ACCENT_COLOR),
            (usize::MAX - 1, usize::MAX, 0, CONNECTOR_MUTED_COLOR),
            (0, usize::MAX, usize::MAX, ACCENT_COLOR),
            (0, 0, usize::MAX, TRANSPARENT_COLOR),
            ((-1i64) as usize, (-1i64) as usize, 0, TRANSPARENT_COLOR),
            (i64::MIN as usize, usize::MAX, usize::MAX, ACCENT_COLOR),
        ];
        for (i, last, current, want) in cases {
            assert_eq!(
                fill_color(conn_right_fill(i, last, current)),
                want,
                "i={i}, last={last}, current={current}"
            );
        }
    }

    #[test]
    fn the_two_halves_of_every_gap_agree() {
        // The gap between circle `i` and circle `i+1` is drawn by two independent
        // half-lines: `conn_right_fill(i, ..)` and `conn_left_fill(i + 1, ..)`.
        // If they ever disagree the track renders half accent / half grey.
        for n in 1..8usize {
            let last = n - 1;
            for current in 0..(n + 2) {
                for i in 0..last {
                    assert_eq!(
                        fill_color(conn_right_fill(i, last, current)),
                        fill_color(conn_left_fill(i + 1, current)),
                        "n={n}, current={current}: the two halves of gap {i}→{} disagree",
                        i + 1
                    );
                }
            }
        }
    }

    // ==================================================================
    // Stepper::create
    // ==================================================================

    #[test]
    fn create_preserves_labels_verbatim() {
        for case in [
            vec![],
            vec!["only"],
            vec!["Account", "Address"],
            vec!["Account", "Address", "Payment", "Review"],
            vec!["dup", "dup", "dup"],
        ] {
            let s = Stepper::create(labels(&case));
            let got: Vec<&str> = s.labels.as_ref().iter().map(AzString::as_str).collect();
            assert_eq!(
                got, case,
                "create must not reorder/drop/dedupe/rewrite labels"
            );
        }
    }

    #[test]
    fn create_preserves_adversarial_labels_byte_for_byte() {
        for s in adversarial_strings() {
            let w = Stepper::create(labels(&[s.as_str()]));
            assert_eq!(
                w.labels.as_ref()[0].as_str(),
                s.as_str(),
                "the caption changed on its way into the widget"
            );
            assert_eq!(
                w.labels.as_ref()[0].as_ref().len(),
                s.len(),
                "byte length changed (NUL truncation?)"
            );
            assert_eq!(w.stepper_state.inner.total_steps, 1);
        }
    }

    #[test]
    fn create_derives_total_steps_from_the_label_count_and_starts_at_zero() {
        for n in [0usize, 1, 2, 7, 4096] {
            let s = Stepper::create(n_labels(n));
            assert_eq!(s.stepper_state.inner.total_steps, n, "n={n}: total_steps");
            assert_eq!(
                s.stepper_state.inner.current_step, 0,
                "n={n}: a fresh stepper starts at 0"
            );
            assert_eq!(s.labels.as_ref().len(), n, "n={n}: label count");
            assert!(
                s.stepper_state.on_step_change.as_ref().is_none(),
                "n={n}: create wires no callback"
            );
        }
    }

    #[test]
    fn create_keeps_total_steps_and_the_label_count_in_lockstep() {
        // `dom()` counts labels while `set_current_step` clamps against
        // `total_steps`; a mismatch between the two is what would let the clamp
        // admit a step that does not render.
        for n in [0usize, 1, 3, 64] {
            let s = Stepper::create(n_labels(n));
            assert_eq!(
                s.stepper_state.inner.total_steps,
                s.labels.as_ref().len(),
                "n={n}: total_steps drifted from the label count"
            );
        }
    }

    #[test]
    fn create_installs_the_shared_container_style() {
        let s = stepper(&["a", "b"]);
        assert_eq!(
            s.resolved_container_style().as_ref(),
            STEPPER_CONTAINER_STYLE,
            "create must install the shared container style"
        );

        let props = properties(&s.resolved_container_style());
        assert_eq!(props.len(), 5);
        assert!(
            props.contains(&CssProperty::const_width(LayoutWidth::Px(PixelValue::const_percent(100)))),
            "as wide as its place, also in a row, or the names run together"
        );
        assert!(props.iter().any(|p| matches!(
            p, CssProperty::Display(d) if d.get_property() == Some(&LayoutDisplay::Flex))));
        assert!(props.iter().any(|p| matches!(
            p, CssProperty::FlexDirection(d)
                if d.get_property() == Some(&LayoutFlexDirection::Row))));
        assert!(
            props.iter().any(|p| matches!(
            p, CssProperty::AlignItems(a) if a.get_property() == Some(&LayoutAlignItems::Start))),
            "step cells must be top-aligned so labels of different heights do not shift the \
             circles"
        );
        assert_eq!(
            flex_grow_value(&props),
            Some(0.0),
            "the stepper takes no height from a column it stands in"
        );
        assert_unconditional_and_unique(&s.resolved_container_style(), "STEPPER_CONTAINER_STYLE");
    }

    #[test]
    fn create_with_no_labels_equals_default() {
        let empty = Stepper::create(StringVec::from_const_slice(&[]));
        assert_eq!(
            empty,
            Stepper::default(),
            "Default must be the empty stepper"
        );
        assert_eq!(empty.labels.as_ref().len(), 0);
        assert_eq!(
            empty.stepper_state.inner,
            StepperState {
                current_step: 0,
                total_steps: 0
            }
        );
    }

    #[test]
    fn create_scales_to_a_very_long_label_list() {
        let n = 4096;
        let s = Stepper::create(n_labels(n));
        assert_eq!(s.labels.as_ref().len(), n);
        assert_eq!(s.labels.as_ref()[n - 1].as_str(), format!("s{}", n - 1));
        assert_eq!(s.stepper_state.inner.total_steps, n);
    }

    // ==================================================================
    // Stepper::set_current_step  (numeric)
    // ==================================================================

    #[test]
    fn set_current_step_clamps_every_boundary_value_into_range() {
        for i in boundary_indices() {
            let mut s = stepper(&["a", "b", "c"]);
            s.set_current_step(i);
            assert_eq!(
                s.stepper_state.inner.current_step,
                i.min(2),
                "index {i} was not clamped to [0, total_steps - 1]"
            );
        }
    }

    #[test]
    fn set_current_step_on_an_empty_stepper_never_underflows() {
        // `total - 1` on an empty stepper would underflow to `usize::MAX` in
        // release and panic in debug; the `total == 0` guard must win.
        let mut s = Stepper::default();
        for i in boundary_indices() {
            s.set_current_step(i);
            assert_eq!(
                s.stepper_state.inner.current_step, 0,
                "index {i} on an empty stepper"
            );
            assert_eq!(s.stepper_state.inner.total_steps, 0);
        }
    }

    #[test]
    fn set_current_step_at_zero_and_at_the_last_index_is_exact() {
        for n in [1usize, 2, 5, 64] {
            let mut s = Stepper::create(n_labels(n));
            s.set_current_step(0);
            assert_eq!(s.stepper_state.inner.current_step, 0, "n={n}: zero");
            s.set_current_step(n - 1);
            assert_eq!(
                s.stepper_state.inner.current_step,
                n - 1,
                "n={n}: last index is in range"
            );
            s.set_current_step(n);
            assert_eq!(
                s.stepper_state.inner.current_step,
                n - 1,
                "n={n}: one past the end clamps"
            );
        }
    }

    #[test]
    fn set_current_step_on_a_single_step_stepper_is_always_zero() {
        let mut s = stepper(&["only"]);
        for i in boundary_indices() {
            s.set_current_step(i);
            assert_eq!(
                s.stepper_state.inner.current_step, 0,
                "index {i} on a one-step stepper"
            );
        }
    }

    #[test]
    fn set_current_step_is_idempotent_and_last_write_wins() {
        let mut s = stepper(&["a", "b", "c"]);
        for _ in 0..3 {
            s.set_current_step(1);
        }
        assert_eq!(s.stepper_state.inner.current_step, 1);

        for i in [0usize, usize::MAX, 2, 0] {
            s.set_current_step(i);
        }
        assert_eq!(
            s.stepper_state.inner.current_step, 0,
            "the last write must win"
        );
    }

    #[test]
    fn set_current_step_leaves_every_other_field_alone() {
        let mut s = stepper(&["a", "b"]).with_on_step_change(RefAny::new(7u8), cb(step_do_nothing));
        let before = s.clone();

        s.set_current_step(usize::MAX);

        assert_eq!(s.labels, before.labels, "labels changed");
        assert_eq!(
            s.resolved_container_style(),
            before.resolved_container_style(),
            "container style changed"
        );
        assert_eq!(
            s.stepper_state.inner.total_steps, before.stepper_state.inner.total_steps,
            "total_steps changed"
        );
        assert!(
            s.stepper_state.on_step_change.as_ref().is_some(),
            "the callback was dropped"
        );
    }

    #[test]
    fn set_current_step_clamps_against_total_steps_not_the_label_count() {
        // `total_steps` is a public field, so app code can desync it from
        // `labels`. This documents which of the two the clamp actually consults.
        let mut s = stepper(&["a", "b", "c"]);
        s.stepper_state.inner.total_steps = 100;
        s.set_current_step(50);
        assert_eq!(
            s.stepper_state.inner.current_step, 50,
            "the clamp follows total_steps, not labels.len()"
        );
        s.set_current_step(usize::MAX);
        assert_eq!(s.stepper_state.inner.current_step, 99);
        assert_eq!(
            s.labels.as_ref().len(),
            3,
            "the setter must not touch the labels"
        );
    }

    // ==================================================================
    // Stepper::with_current_step  (constructor)
    // ==================================================================

    #[test]
    fn with_current_step_round_trips_through_the_setter() {
        for i in boundary_indices() {
            let via_builder = stepper(&["a", "b", "c"]).with_current_step(i);
            let mut via_setter = stepper(&["a", "b", "c"]);
            via_setter.set_current_step(i);

            assert_eq!(
                via_builder, via_setter,
                "index {i}: builder and setter diverge"
            );
            assert_eq!(via_builder.stepper_state.inner.current_step, i.min(2));
        }
    }

    #[test]
    fn with_current_step_stores_exactly_what_it_reads_back_in_range() {
        // encode == decode for every in-range step of a 6-step wizard.
        let n = 6;
        for i in 0..n {
            let s = Stepper::create(n_labels(n)).with_current_step(i);
            assert_eq!(
                s.stepper_state.inner.current_step, i,
                "step {i} did not round-trip"
            );
            assert_eq!(s.stepper_state.inner.total_steps, n);
        }
    }

    #[test]
    fn with_current_step_does_not_panic_on_extreme_arguments() {
        for n in [0usize, 1, 3] {
            for i in boundary_indices() {
                let s = Stepper::create(n_labels(n)).with_current_step(i);
                let cur = s.stepper_state.inner.current_step;
                assert!(
                    n == 0 && cur == 0 || n > 0 && cur < n,
                    "n={n}, i={i}: current_step {cur} escaped the valid range"
                );
            }
        }
    }

    #[test]
    fn with_current_step_preserves_the_rest_of_the_widget() {
        let base = stepper(&["a", "b", "c"]);
        let built = base.clone().with_current_step(2);

        assert_eq!(built.labels, base.labels);
        assert_eq!(
            built.resolved_container_style(),
            base.resolved_container_style()
        );
        assert_eq!(
            built.labels.as_ref().len(),
            3,
            "len/contents must stay consistent"
        );
        assert_eq!(built.stepper_state.inner.total_steps, 3);
        assert!(built.stepper_state.on_step_change.as_ref().is_none());
    }

    #[test]
    fn with_current_step_chains_with_last_wins() {
        let s = stepper(&["a", "b", "c"])
            .with_current_step(usize::MAX)
            .with_current_step(0)
            .with_current_step(1);
        assert_eq!(s.stepper_state.inner.current_step, 1);
    }

    // ==================================================================
    // Stepper::swap_with_default
    // ==================================================================

    #[test]
    fn swap_with_default_returns_the_original_and_leaves_a_default_behind() {
        let mut s = stepper(&["Account", "Address", "Payment"]).with_current_step(2);
        let expected = s.clone();

        let taken = s.swap_with_default();

        assert_eq!(
            taken, expected,
            "the caller must get the original widget back"
        );
        assert_eq!(s, Stepper::default(), "a default must be left in its place");
        assert_eq!(s.labels.as_ref().len(), 0);
        assert_eq!(
            s.stepper_state.inner,
            StepperState {
                current_step: 0,
                total_steps: 0
            }
        );
    }

    #[test]
    fn swap_with_default_moves_the_callback_out_with_the_widget() {
        let mut s = stepper(&["a", "b"]).with_on_step_change(RefAny::new(1u8), cb(record_step));

        let taken = s.swap_with_default();

        assert!(
            taken.stepper_state.on_step_change.as_ref().is_some(),
            "the callback must travel with the taken widget"
        );
        assert!(
            s.stepper_state.on_step_change.as_ref().is_none(),
            "the leftover default must not keep a handle on the callback"
        );
    }

    #[test]
    fn swap_with_default_on_a_default_is_a_no_op() {
        let mut s = Stepper::default();
        let taken = s.swap_with_default();
        assert_eq!(taken, Stepper::default());
        assert_eq!(s, Stepper::default());
    }

    #[test]
    fn swap_with_default_twice_yields_a_default_the_second_time() {
        let mut s = stepper(&["a", "b"]).with_current_step(1);
        let first = s.swap_with_default();
        let second = s.swap_with_default();

        assert_eq!(first.labels.as_ref().len(), 2);
        assert_eq!(first.stepper_state.inner.current_step, 1);
        assert_eq!(
            second,
            Stepper::default(),
            "the second take is the default we left behind"
        );
        assert_eq!(s, Stepper::default());
    }

    #[test]
    fn swap_with_default_does_not_truncate_a_large_label_list() {
        let n = 1024;
        let mut s = Stepper::create(n_labels(n)).with_current_step(n - 1);
        let taken = s.swap_with_default();

        assert_eq!(taken.labels.as_ref().len(), n);
        assert_eq!(taken.labels.as_ref()[n - 1].as_str(), format!("s{}", n - 1));
        assert_eq!(taken.stepper_state.inner.current_step, n - 1);
        assert_eq!(taken.stepper_state.inner.total_steps, n);
    }

    // ==================================================================
    // Stepper::set_on_step_change  /  with_on_step_change
    // ==================================================================

    #[test]
    fn set_on_step_change_installs_the_callback_and_shares_its_payload() {
        let mut s = stepper(&["a", "b"]);
        let mut payload = RefAny::new(StepLog { seen: Vec::new() });
        s.set_on_step_change(payload.clone(), cb(record_step));

        let installed = s
            .stepper_state
            .on_step_change
            .as_ref()
            .expect("set_on_step_change must install a callback");
        assert_eq!(
            installed.callback.cb as usize, record_step as usize,
            "wrong function installed"
        );
        assert!(
            matches!(installed.callback.ctx, OptionRefAny::None),
            "a native Rust callback carries no FFI context"
        );

        // The stored `RefAny` must be a *share* of the caller's, not a copy:
        // writing through the widget's handle must be visible to the caller.
        let mut stored = installed.refany.clone();
        {
            let mut log = stored
                .downcast_mut::<StepLog>()
                .expect("payload type must survive");
            log.seen.push(StepperState {
                current_step: 42,
                total_steps: 43,
            });
        }
        assert_eq!(
            logged(&mut payload),
            vec![StepperState {
                current_step: 42,
                total_steps: 43
            }],
            "the payload was copied, not shared"
        );
    }

    #[test]
    fn set_on_step_change_overwrites_a_previously_installed_callback() {
        let mut s = stepper(&["a", "b"]);
        s.set_on_step_change(RefAny::new(1u8), cb(record_step));
        s.set_on_step_change(RefAny::new(2u8), cb(step_refresh_all));

        let installed = s.stepper_state.on_step_change.as_ref().expect("callback");
        assert_eq!(
            installed.callback.cb as usize, step_refresh_all as usize,
            "the last setter must win"
        );
        assert_ne!(installed.callback.cb as usize, record_step as usize);
    }

    #[test]
    fn set_on_step_change_does_not_disturb_the_labels_or_the_state() {
        let mut s = stepper(&["a", "b", "c"]).with_current_step(2);
        s.set_on_step_change(RefAny::new(0u8), cb(step_do_nothing));

        assert_eq!(s.labels.as_ref().len(), 3);
        assert_eq!(
            s.stepper_state.inner,
            StepperState {
                current_step: 2,
                total_steps: 3
            },
            "installing a callback moved the current step"
        );
    }

    #[test]
    fn set_on_step_change_accepts_an_arbitrary_payload_without_reading_it() {
        for payload in [
            RefAny::new(0u8),
            RefAny::new(String::new()),
            RefAny::new([0u64; 64]),
        ] {
            let mut s = stepper(&["a"]);
            s.set_on_step_change(payload, cb(step_do_nothing));
            assert!(s.stepper_state.on_step_change.as_ref().is_some());
        }
    }

    #[test]
    fn with_on_step_change_matches_the_setter_exactly() {
        let payload = RefAny::new(9u8);
        let via_builder =
            stepper(&["a", "b"]).with_on_step_change(payload.clone(), cb(step_do_nothing));
        let mut via_setter = stepper(&["a", "b"]);
        via_setter.set_on_step_change(payload, cb(step_do_nothing));

        assert_eq!(
            via_builder, via_setter,
            "builder and setter must produce the same widget"
        );
    }

    #[test]
    fn with_on_step_change_holds_its_invariants_after_construction() {
        let s = Stepper::create(n_labels(5))
            .with_current_step(3)
            .with_on_step_change(RefAny::new(0u8), cb(step_refresh_all));

        assert_eq!(
            s.labels.as_ref().len(),
            5,
            "label count must survive the builder chain"
        );
        assert_eq!(
            s.stepper_state.inner,
            StepperState {
                current_step: 3,
                total_steps: 5
            },
            "the state must survive"
        );
        assert_eq!(
            s.resolved_container_style().as_ref(),
            STEPPER_CONTAINER_STYLE,
            "the container style must survive"
        );
        let installed = s.stepper_state.on_step_change.as_ref().expect("callback");
        assert_eq!(installed.callback.cb as usize, step_refresh_all as usize);
    }

    #[test]
    fn with_on_step_change_chains_with_last_wins() {
        let s = stepper(&["a"])
            .with_on_step_change(RefAny::new(0u8), cb(record_step))
            .with_on_step_change(RefAny::new(0u8), cb(step_do_nothing));
        let installed = s.stepper_state.on_step_change.as_ref().expect("callback");
        assert_eq!(installed.callback.cb as usize, step_do_nothing as usize);
    }

    // ==================================================================
    // Stepper::dom
    // ==================================================================

    #[test]
    fn dom_emits_one_six_node_cell_per_label_in_order() {
        let case = ["Account", "Address", "Payment", "Review"];
        let dom = Stepper::create(labels(&case)).dom();

        assert!(
            matches!(dom.root.get_node_type(), NodeType::Div),
            "the stepper is a div"
        );
        assert!(dom.root.has_class("__azul-native-stepper"));
        assert!(
            dom.root.get_callbacks().as_ref().is_empty(),
            "the container itself is not clickable"
        );

        let children = dom.children.as_ref();
        assert_eq!(children.len(), case.len());
        for (i, cell) in children.iter().enumerate() {
            assert!(
                cell.root.has_class("__azul-native-stepper-step"),
                "step {i}: cell class"
            );
            assert_eq!(
                cell.children.as_ref().len(),
                2,
                "step {i}: cell holds a row + a label"
            );

            let row = row_of(cell);
            assert!(
                row.root.has_class("__azul-native-stepper-row"),
                "step {i}: row class"
            );
            assert_eq!(
                row.children.as_ref().len(),
                3,
                "step {i}: connector, circle, connector"
            );

            assert!(
                conn_left_of(row)
                    .root
                    .has_class("__azul-native-stepper-connector"),
                "step {i}: left connector class"
            );
            assert!(
                conn_right_of(row)
                    .root
                    .has_class("__azul-native-stepper-connector"),
                "step {i}: right connector class"
            );
            assert!(
                circle_of(row)
                    .root
                    .has_class("__azul-native-stepper-circle"),
                "step {i}: circle class"
            );
            assert!(
                label_of(cell).root.has_class("__azul-native-stepper-label"),
                "step {i}: label class"
            );
            assert_eq!(
                text_of(label_of(cell)),
                Some(case[i]),
                "step {i}: wrong caption"
            );
        }
    }

    #[test]
    fn dom_numbers_the_circles_from_one() {
        // The circle shows a *one-based* number while every index in the widget is
        // zero-based; an off-by-one here is invisible to every other assertion.
        let n = 12;
        let dom = Stepper::create(n_labels(n)).dom();
        for (i, cell) in dom.children.as_ref().iter().enumerate() {
            let want = format!("{}", i + 1);
            assert_eq!(
                text_of(circle_of(row_of(cell))),
                Some(want.as_str()),
                "step {i} shows the wrong number"
            );
        }
    }

    #[test]
    fn dom_of_an_empty_stepper_is_a_childless_container() {
        // `count == 0` makes `last = count.saturating_sub(1)`; the saturation must
        // hold and no stray child may be emitted.
        let dom = Stepper::default().dom();
        assert_eq!(dom.children.as_ref().len(), 0);
        assert_eq!(dom.estimated_total_children, 0);
        assert!(dom.root.has_class("__azul-native-stepper"));

        let styled = StyledDom::create_from_dom(dom);
        assert_eq!(
            styled.node_hierarchy.as_ref().len(),
            1,
            "just the container"
        );
    }

    #[test]
    fn dom_styles_every_circle_and_label_by_reached_ness() {
        for n in [1usize, 2, 3, 5] {
            for current in 0..n {
                let dom = Stepper::create(n_labels(n))
                    .with_current_step(current)
                    .with_theme(UiTheme::Flat)
                    .dom();
                for (i, cell) in dom.children.as_ref().iter().enumerate() {
                    let reached = i <= current;
                    assert_eq!(
                        inline_properties(circle_of(row_of(cell))),
                        properties(&circle_style(reached)),
                        "n={n} current={current}: circle {i} carries the wrong style"
                    );
                    assert_eq!(
                        inline_properties(label_of(cell)),
                        properties(&label_style(reached)),
                        "n={n} current={current}: label {i} carries the wrong style"
                    );
                }
            }
        }
    }

    #[test]
    fn dom_paints_the_connectors_exactly_as_the_fill_helpers_say() {
        for n in [1usize, 2, 3, 6] {
            let last = n - 1;
            for current in 0..n {
                let dom = Stepper::create(n_labels(n))
                    .with_current_step(current)
                    .with_theme(UiTheme::Flat)
                    .dom();
                for (i, cell) in dom.children.as_ref().iter().enumerate() {
                    let row = row_of(cell);
                    assert_eq!(
                        background_color(&inline_properties(conn_left_of(row))),
                        Some(fill_color(conn_left_fill(i, current))),
                        "n={n} current={current}: left connector of step {i}"
                    );
                    assert_eq!(
                        background_color(&inline_properties(conn_right_of(row))),
                        Some(fill_color(conn_right_fill(i, last, current))),
                        "n={n} current={current}: right connector of step {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn dom_hides_the_two_outer_connectors_of_every_stepper() {
        for n in [1usize, 2, 5] {
            for current in 0..n {
                let dom = Stepper::create(n_labels(n))
                    .with_current_step(current)
                    .with_theme(UiTheme::Flat)
                    .dom();
                let children = dom.children.as_ref();

                let first_row = row_of(&children[0]);
                assert_eq!(
                    background_color(&inline_properties(conn_left_of(first_row))),
                    Some(TRANSPARENT_COLOR),
                    "n={n} current={current}: the track sticks out to the left of step 1"
                );

                let last_row = row_of(&children[n - 1]);
                assert_eq!(
                    background_color(&inline_properties(conn_right_of(last_row))),
                    Some(TRANSPARENT_COLOR),
                    "n={n} current={current}: the track sticks out past the final step"
                );
            }
        }
    }

    #[test]
    fn dom_of_a_single_step_hides_both_of_its_connectors() {
        let dom = stepper(&["only"]).with_theme(UiTheme::Flat).dom();
        let row = row_of(step_cell(&dom, 0));
        assert_eq!(
            background_color(&inline_properties(conn_left_of(row))),
            Some(TRANSPARENT_COLOR)
        );
        assert_eq!(
            background_color(&inline_properties(conn_right_of(row))),
            Some(TRANSPARENT_COLOR)
        );
        assert_eq!(
            inline_properties(circle_of(row)),
            properties(&circle_style(true)),
            "a lone step is always the current one"
        );
    }

    #[test]
    fn dom_marks_a_contiguous_reached_prefix() {
        // "Reached" must be a prefix, never a hole: exactly `current + 1` accent
        // circles, all at the front.
        for n in [1usize, 4, 9] {
            for current in 0..n {
                let dom = Stepper::create(n_labels(n))
                    .with_current_step(current)
                    .with_theme(UiTheme::Flat)
                    .dom();
                let accent: Vec<usize> = dom
                    .children
                    .as_ref()
                    .iter()
                    .enumerate()
                    .filter(|(_, cell)| {
                        background_color(&inline_properties(circle_of(row_of(cell))))
                            == Some(ACCENT_COLOR)
                    })
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(
                    accent,
                    (0..=current).collect::<Vec<_>>(),
                    "n={n} current={current}: the reached prefix is not contiguous"
                );
            }
        }
    }

    #[test]
    fn dom_with_an_out_of_range_current_step_renders_fully_complete_without_panicking() {
        // `current_step` is a public field, so it can be written past the end
        // without going through the clamping setter. Rendering must degrade to
        // "everything reached" rather than panic or wrap onto a real step.
        for current in [3usize, 4, 1_000, usize::MAX - 1, usize::MAX] {
            let mut s = Stepper::create(n_labels(3));
            s.stepper_state.inner.current_step = current;
            let dom = s.with_theme(UiTheme::Flat).dom();

            assert_eq!(
                dom.children.as_ref().len(),
                3,
                "current={current}: child count changed"
            );
            for (i, cell) in dom.children.as_ref().iter().enumerate() {
                assert_eq!(
                    inline_properties(circle_of(row_of(cell))),
                    properties(&circle_style(true)),
                    "current={current}: circle {i} must render reached"
                );
            }
            // The two row-end connectors still win over the accent fill.
            let children = dom.children.as_ref();
            assert_eq!(
                background_color(&inline_properties(conn_left_of(row_of(&children[0])))),
                Some(TRANSPARENT_COLOR),
                "current={current}: leading edge"
            );
            assert_eq!(
                background_color(&inline_properties(conn_right_of(row_of(&children[2])))),
                Some(TRANSPARENT_COLOR),
                "current={current}: trailing edge"
            );
        }
    }

    #[test]
    fn dom_ignores_a_total_steps_that_disagrees_with_the_label_count() {
        // Only `labels.len()` drives rendering; a stale `total_steps` must not
        // emit phantom cells or truncate real ones.
        let mut s = stepper(&["a", "b", "c"]);
        s.stepper_state.inner.total_steps = 99;
        let dom = s.with_theme(UiTheme::Flat).dom();
        assert_eq!(dom.children.as_ref().len(), 3);
        assert_eq!(
            background_color(&inline_properties(conn_right_of(row_of(step_cell(
                &dom, 2
            ))))),
            Some(TRANSPARENT_COLOR),
            "`last` must come from the rendered label count, not from total_steps"
        );
    }

    /// Every step is clickable and carries the spin button's key handler, but
    /// only the CURRENT step is a Tab stop: a spin button is one stop (WAI-ARIA
    /// APG), the others stay focusable by click and from code.
    #[test]
    fn dom_makes_every_step_clickable_and_the_current_step_the_one_tab_stop() {
        let n = 3;
        let dom = Stepper::create(n_labels(n)).with_current_step(1).dom();
        for (i, cell) in dom.children.as_ref().iter().enumerate() {
            let cbs = cell.root.get_callbacks();
            assert_eq!(cbs.as_ref().len(), 2, "step {i}: a click and a key handler");
            assert_eq!(
                cbs.as_ref()[0].event,
                EventFilter::Hover(HoverEventFilter::Click)
            );
            assert_eq!(cbs.as_ref()[0].callback.cb, on_step_click as usize);
            assert!(matches!(cbs.as_ref()[0].callback.ctx, OptionRefAny::None));
            assert_eq!(
                cbs.as_ref()[1].event,
                EventFilter::Focus(azul_core::dom::FocusEventFilter::VirtualKeyDown)
            );
            assert_eq!(
                cell.root.get_tab_index(),
                Some(if i == 1 {
                    TabIndex::Auto
                } else {
                    TabIndex::NoKeyboardFocus
                }),
                "step {i}: only the current step is a Tab stop"
            );

            // Only the cell is clickable — a handler on an inner node would
            // resolve its index against the wrong sibling list.
            let row = row_of(cell);
            for (name, inner) in [
                ("row", row),
                ("conn-left", conn_left_of(row)),
                ("circle", circle_of(row)),
                ("conn-right", conn_right_of(row)),
                ("label", label_of(cell)),
            ] {
                assert!(
                    inner.root.get_callbacks().as_ref().is_empty(),
                    "step {i}: the {name} node must not carry its own handler"
                );
            }
        }
    }

    #[test]
    fn dom_shares_one_state_refany_across_every_step() {
        // The handler resolves the clicked index from the DOM, so all cells *must*
        // observe the same state — a per-cell copy would let two steps believe
        // they are both current.
        let dom = Stepper::create(n_labels(4)).dom();

        let mut first = step_state(&dom, 0);
        {
            let mut w = first
                .downcast_mut::<StepperStateWrapper>()
                .expect("step state must be a StepperStateWrapper");
            w.inner.current_step = 3;
        }

        for i in 1..4 {
            let mut other = step_state(&dom, i);
            assert_eq!(
                current_step_of(&mut other),
                3,
                "step {i} does not share step 0's state"
            );
        }
    }

    #[test]
    fn dom_carries_the_installed_callback_and_the_total_into_the_shared_state() {
        let dom = Stepper::create(n_labels(4))
            .with_current_step(2)
            .with_on_step_change(RefAny::new(0u8), cb(step_refresh_all))
            .dom();
        let mut state = step_state(&dom, 0);
        let wrapper = state
            .downcast_ref::<StepperStateWrapper>()
            .expect("StepperStateWrapper");

        assert_eq!(
            wrapper.inner,
            StepperState {
                current_step: 2,
                total_steps: 4
            }
        );
        let installed = wrapper
            .on_step_change
            .as_ref()
            .expect("the callback must reach the DOM");
        assert_eq!(installed.callback.cb as usize, step_refresh_all as usize);
    }

    #[test]
    fn dom_holds_adversarial_labels_as_the_input_rule_reads_them() {
        for s in adversarial_strings() {
            // The DOM holds a text as the input rule reads it (NUL, controls and U+FFFE /
            // U+FFFF as U+FFFD, CR LF as LF); nothing else of the caption may change.
            let ruled = azul_css::input_chars::normalize_input_text(&s);
            let dom = Stepper::create(labels(&[s.as_str(), "other"])).dom();
            let children = dom.children.as_ref();
            assert_eq!(children.len(), 2);
            match label_of(&children[0]).children.as_ref() {
                [only] => match only.root.get_node_type() {
                    NodeType::Text(t) => {
                        assert_eq!(
                            t.as_ref().as_str(),
                            &*ruled,
                            "the caption changed inside dom()"
                        );
                        assert_eq!(
                            t.as_ref().len(),
                            ruled.len(),
                            "byte length changed (NUL truncation?)"
                        );
                    }
                    other => panic!("expected a text node, got {other:?}"),
                },
                other => panic!("expected `p > text`, got {} children", other.len()),
            }
            // The circle number must not be affected by the caption next to it.
            assert_eq!(text_of(circle_of(row_of(&children[0]))), Some("1"));
        }
    }

    #[test]
    fn dom_keeps_estimated_total_children_in_sync() {
        // `estimated_total_children` is a cached count; if it under-counts,
        // `convert_dom_into_compact_dom` under-allocates and panics.
        for n in [0usize, 1, 2, 3, 5, 64, 257] {
            let dom = Stepper::create(n_labels(n)).dom();
            assert_eq!(dom.children.as_ref().len(), n, "child count for n={n}");
            assert_eq!(
                dom.estimated_total_children,
                recursive_descendants(&dom),
                "cached descendant count desynced for n={n}"
            );
            assert_eq!(
                dom.estimated_total_children,
                NODES_PER_STEP * n,
                "a step must cost exactly {NODES_PER_STEP} nodes (n={n})"
            );
        }
    }

    #[test]
    fn dom_of_many_steps_flattens_without_panicking() {
        let n = 512;
        let styled = StyledDom::create_from_dom(Stepper::create(n_labels(n)).dom());
        assert_eq!(
            styled.node_hierarchy.as_ref().len(),
            NODES_PER_STEP * n + 1,
            "root + eight nodes per step"
        );
    }

    #[test]
    fn flattened_layout_is_eight_nodes_per_step() {
        // Pins the pre-order node numbering the click tests below depend on.
        let n = 4;
        let styled = StyledDom::create_from_dom(Stepper::create(n_labels(n)).dom());
        let data = styled.node_data.as_container();
        assert_eq!(styled.node_hierarchy.as_ref().len(), NODES_PER_STEP * n + 1);

        assert!(data
            .get(NodeId::new(0))
            .expect("root")
            .has_class("__azul-native-stepper"));

        for i in 0..n {
            for (idx, class) in [
                (cell_node(i), "__azul-native-stepper-step"),
                (row_node(i), "__azul-native-stepper-row"),
                (conn_left_node(i), "__azul-native-stepper-connector"),
                (circle_node(i), "__azul-native-stepper-circle"),
                (conn_right_node(i), "__azul-native-stepper-connector"),
                (label_node(i), "__azul-native-stepper-label"),
            ] {
                let nd = data
                    .get(NodeId::new(idx))
                    .unwrap_or_else(|| panic!("step {i}: node {idx} is missing"));
                assert!(nd.has_class(class), "step {i}: node {idx} is not a {class}");
            }
            assert!(
                matches!(
                    data.get(NodeId::new(circle_node(i)))
                        .expect("circle")
                        .get_node_type(),
                    NodeType::P
                ),
                "step {i}: the circle box must be a <p> — a text node owns no rect, so \
                 width/height/border-radius could never make it a circle"
            );
            let want = format!("{}", i + 1);
            match data
                .get(NodeId::new(circle_node(i) + 1))
                .expect("circle text")
                .get_node_type()
            {
                NodeType::Text(t) => {
                    assert_eq!(
                        t.as_ref().as_str(),
                        want.as_str(),
                        "step {i}: circle number"
                    );
                }
                other => panic!("step {i}: the circle does not wrap a text node: {other:?}"),
            }
        }
    }

    #[test]
    fn dom_via_from_matches_dom_exactly() {
        let build = || Stepper::create(n_labels(4)).with_current_step(2);
        let via_into: Dom = build().into();
        let via_dom = build().dom();

        assert_eq!(
            via_into.children.as_ref().len(),
            via_dom.children.as_ref().len()
        );
        assert_eq!(
            via_into.estimated_total_children,
            via_dom.estimated_total_children
        );
        for i in 0..via_dom.children.as_ref().len() {
            let a = step_cell(&via_into, i);
            let b = step_cell(&via_dom, i);
            assert_eq!(
                inline_properties(a),
                inline_properties(b),
                "`From` diverges at cell {i}"
            );
            assert_eq!(
                inline_properties(circle_of(row_of(a))),
                inline_properties(circle_of(row_of(b))),
                "`From` diverges at circle {i}"
            );
            assert_eq!(text_of(label_of(a)), text_of(label_of(b)));
        }
    }

    #[test]
    fn dom_with_duplicate_labels_still_produces_distinct_positional_steps() {
        // Position, not caption, decides reached-ness.
        let dom = stepper(&["same", "same", "same"])
            .with_current_step(1)
            .with_theme(UiTheme::Flat)
            .dom();
        for (i, cell) in dom.children.as_ref().iter().enumerate() {
            assert_eq!(text_of(label_of(cell)), Some("same"));
            assert_eq!(
                inline_properties(circle_of(row_of(cell))),
                properties(&circle_style(i <= 1)),
                "step {i}"
            );
            let want = format!("{}", i + 1);
            assert_eq!(
                text_of(circle_of(row_of(cell))),
                Some(want.as_str()),
                "step {i}: the number must still be positional"
            );
        }
    }

    #[test]
    fn dom_gives_every_cell_the_shared_equal_share_style() {
        let dom = Stepper::create(n_labels(3)).with_theme(UiTheme::Flat).dom();
        for (i, cell) in dom.children.as_ref().iter().enumerate() {
            let props = inline_properties(cell);
            assert_eq!(
                props,
                properties(&CssPropertyWithConditionsVec::from_const_slice(
                    STEPPER_STEP_STYLE
                )),
                "cell {i} does not carry the shared step style"
            );
            assert_eq!(
                flex_grow_value(&props),
                Some(1.0),
                "cell {i}: steps must spread evenly across the row"
            );
            assert!(
                props.iter().any(|p| matches!(
                    p, CssProperty::FlexBasis(b)
                        if matches!(b.get_property(), Some(LayoutFlexBasis::Exact(pv))
                            if pv.metric == SizeMetric::Px && pv.number.get() == 0.0))),
                "cell {i}: flex-basis must be 0 so flex-grow alone decides the share"
            );
        }
    }

    // ==================================================================
    // on_step_click
    // ==================================================================

    #[test]
    fn click_moves_to_the_clicked_step_and_restyles_the_whole_row() {
        let n = 4;
        for clicked in 1..n {
            let (styled, state) = flatten(Stepper::create(n_labels(n)));
            let mut probe = state.clone();

            let (update, changes) = run_click(Some(styled), node(cell_node(clicked)), state);

            assert_eq!(
                update,
                Update::DoNothing,
                "with no on_step_change installed the handler reports nothing to redraw"
            );
            assert_eq!(
                current_step_of(&mut probe),
                clicked,
                "the stored step did not move"
            );
            assert_eq!(
                restyle_writes(&changes),
                expected_restyle(n, clicked),
                "clicked={clicked}: the live restyle is wrong"
            );
        }
    }

    #[test]
    fn click_restyle_agrees_with_a_freshly_built_dom() {
        // The live restyle and a full rebuild must not drift apart, or a click
        // followed by a `RefreshDom` would visibly change the widget twice.
        let n = 5;
        for clicked in 1..n {
            let (styled, state) = flatten(Stepper::create(n_labels(n)));
            let (_, changes) = run_click(Some(styled), node(cell_node(clicked)), state);
            let writes = restyle_writes(&changes);
            assert_eq!(
                writes.len(),
                5 * n,
                "clicked={clicked}: five writes per step"
            );

            let rebuilt = Stepper::create(n_labels(n))
                .with_current_step(clicked)
                .with_theme(UiTheme::Flat)
                .dom();
            for i in 0..n {
                let cell = step_cell(&rebuilt, i);
                let row = row_of(cell);
                let circle = inline_properties(circle_of(row));
                let label = inline_properties(label_of(cell));

                assert_eq!(
                    writes[5 * i],
                    (
                        circle_node(i),
                        "bg",
                        background_color(&circle).expect("circle bg")
                    ),
                    "clicked={clicked}: circle {i} background"
                );
                assert_eq!(
                    writes[5 * i + 1],
                    (
                        circle_node(i),
                        "text",
                        text_color(&circle).expect("circle text")
                    ),
                    "clicked={clicked}: circle {i} number colour"
                );
                assert_eq!(
                    writes[5 * i + 2],
                    (
                        conn_left_node(i),
                        "bg",
                        background_color(&inline_properties(conn_left_of(row)))
                            .expect("left connector bg")
                    ),
                    "clicked={clicked}: left connector {i}"
                );
                assert_eq!(
                    writes[5 * i + 3],
                    (
                        conn_right_node(i),
                        "bg",
                        background_color(&inline_properties(conn_right_of(row)))
                            .expect("right connector bg")
                    ),
                    "clicked={clicked}: right connector {i}"
                );
                assert_eq!(
                    writes[5 * i + 4],
                    (
                        label_node(i),
                        "text",
                        text_color(&label).expect("label text")
                    ),
                    "clicked={clicked}: label {i} colour"
                );
            }
        }
    }

    #[test]
    fn click_on_the_already_current_step_is_a_complete_no_op() {
        // Documented: no state write, no callback, and — critically — no restyle,
        // so a repeated click cannot flicker the row.
        for current in 0..4usize {
            let mut log = RefAny::new(StepLog { seen: Vec::new() });
            let s = Stepper::create(n_labels(4))
                .with_current_step(current)
                .with_on_step_change(log.clone(), cb(record_step));
            let (styled, state) = flatten(s);
            let mut probe = state.clone();

            let (update, changes) = run_click(Some(styled), node(cell_node(current)), state);

            assert_eq!(update, Update::DoNothing, "current={current}");
            assert!(
                changes.is_empty(),
                "current={current}: a no-op click restyled the row"
            );
            assert_eq!(
                current_step_of(&mut probe),
                current,
                "current={current}: state moved"
            );
            assert!(
                logged(&mut log).is_empty(),
                "current={current}: the callback was invoked"
            );
        }
    }

    #[test]
    fn click_invokes_the_user_callback_with_the_updated_state() {
        let mut log = RefAny::new(StepLog { seen: Vec::new() });
        let s = Stepper::create(n_labels(4)).with_on_step_change(log.clone(), cb(record_step));
        let (styled, state) = flatten(s);

        let (update, changes) = run_click(Some(styled), node(cell_node(2)), state.clone());
        assert_eq!(
            update,
            Update::RefreshDom,
            "the user's Update must propagate"
        );
        assert_eq!(
            logged(&mut log),
            vec![StepperState {
                current_step: 2,
                total_steps: 4
            }],
            "the callback must see the *new* step, with the total intact"
        );
        assert_eq!(
            restyle_writes(&changes).len(),
            20,
            "the restyle must still run"
        );

        // A second click moves the shared state again — the step is not sticky.
        let (styled2, _) = flatten(Stepper::create(n_labels(4)));
        let (_, _) = run_click(Some(styled2), node(cell_node(1)), state.clone());
        assert_eq!(
            logged(&mut log),
            vec![
                StepperState {
                    current_step: 2,
                    total_steps: 4
                },
                StepperState {
                    current_step: 1,
                    total_steps: 4
                },
            ]
        );

        let mut state = state;
        assert_eq!(
            current_step_of(&mut state),
            1,
            "the state holds the *last* clicked step"
        );
    }

    #[test]
    fn click_propagates_every_update_variant_unchanged() {
        for (handler, expected) in [
            (cb(step_do_nothing), Update::DoNothing),
            (cb(step_refresh_all), Update::RefreshDomAllWindows),
        ] {
            let s = Stepper::create(n_labels(2)).with_on_step_change(RefAny::new(0u8), handler);
            let (styled, state) = flatten(s);
            let (update, changes) = run_click(Some(styled), node(cell_node(1)), state);
            assert_eq!(update, expected);
            assert_eq!(
                restyle_writes(&changes).len(),
                10,
                "the restyle runs regardless of what the user returns"
            );
        }
    }

    #[test]
    fn click_restyles_even_without_a_user_callback() {
        let (styled, state) = flatten(stepper(&["a", "b"]));
        let (update, changes) = run_click(Some(styled), node(cell_node(1)), state);

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            restyle_writes(&changes),
            expected_restyle(2, 1),
            "progress feedback must not depend on the user wiring a callback"
        );
    }

    #[test]
    fn click_on_a_single_step_stepper_stays_at_zero() {
        let (styled, state) = flatten(stepper(&["only"]));
        let mut probe = state.clone();
        let (update, changes) = run_click(Some(styled), node(cell_node(0)), state);

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a one-step stepper has nothing to restyle"
        );
        assert_eq!(current_step_of(&mut probe), 0);
    }

    #[test]
    fn click_can_walk_backwards() {
        // Free navigation: a stepper is not a one-way ratchet, so clicking an
        // earlier step must un-fill the track behind it.
        let n = 5;
        let (styled, state) = flatten(Stepper::create(n_labels(n)).with_current_step(4));
        let mut probe = state.clone();

        let (_, changes) = run_click(Some(styled), node(cell_node(1)), state);

        assert_eq!(current_step_of(&mut probe), 1);
        assert_eq!(restyle_writes(&changes), expected_restyle(n, 1));
        // Steps 2..4 must have been actively reset, not merely left alone.
        assert!(
            restyle_writes(&changes).contains(&(circle_node(4), "bg", MUTED_CIRCLE_COLOR)),
            "walking back left a stale accent circle behind"
        );
    }

    #[test]
    fn click_on_the_root_node_does_nothing() {
        // The container has no parent -> the handler must bail, not index into nothing.
        let (styled, state) = flatten(stepper(&["a", "b"]));
        let mut probe = state.clone();

        let (update, changes) = run_click(Some(styled), node(0), state);

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "a parentless hit pushed a DOM change");
        assert_eq!(
            current_step_of(&mut probe),
            0,
            "the state must be untouched"
        );
    }

    #[test]
    fn click_on_a_stale_or_absent_node_does_nothing() {
        // Stale hit ids reach callbacks after a DOM mutation, and
        // `set_css_property` *panics* on a None node id — so the handler has to
        // bail out well before the restyle loop.
        for hit in [node(9999), node(usize::MAX - 1), node_none()] {
            let (styled, state) = flatten(Stepper::create(n_labels(3)).with_current_step(1));
            let mut probe = state.clone();

            let (update, changes) = run_click(Some(styled), hit, state);

            assert_eq!(
                update,
                Update::DoNothing,
                "{hit:?}: a stale hit was acted on"
            );
            assert!(
                changes.is_empty(),
                "{hit:?}: a stale hit pushed a DOM change"
            );
            assert_eq!(
                current_step_of(&mut probe),
                1,
                "{hit:?}: a stale hit moved the step"
            );
        }
    }

    #[test]
    fn click_with_no_layout_result_does_nothing() {
        let dom = stepper(&["a", "b"]).dom();
        let state = step_state(&dom, 0);

        let (update, changes) = run_click(None, node(cell_node(1)), state);

        assert_eq!(
            update,
            Update::DoNothing,
            "an empty LayoutWindow must be handled, not unwrapped"
        );
        assert!(changes.is_empty());
    }

    #[test]
    fn click_with_a_foreign_payload_does_nothing_and_leaves_it_intact() {
        // The handler downcasts blind; a foreign RefAny must bail out, not
        // reinterpret the bytes as a StepperStateWrapper.
        let (styled, _) = flatten(stepper(&["a", "b"]));
        let foreign = RefAny::new(0xDEAD_BEEF_u32);

        let (update, changes) = run_click(Some(styled), node(cell_node(1)), foreign.clone());

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a failed downcast must not leave a half-applied restyle"
        );
        let mut foreign = foreign;
        assert_eq!(
            *foreign
                .downcast_ref::<u32>()
                .expect("the foreign payload was reinterpreted"),
            0xDEAD_BEEF,
            "the handler corrupted a RefAny it did not understand"
        );
    }

    #[test]
    fn click_with_the_state_already_borrowed_does_nothing() {
        let (styled, state) = flatten(stepper(&["a", "b"]));

        // A live mutable borrow on a sibling clone: the `downcast_ref` inside the
        // handler must fail (returning DoNothing) instead of aliasing `&mut`.
        let mut held = state.clone();
        let guard = held
            .downcast_mut::<StepperStateWrapper>()
            .expect("first borrow succeeds");

        let (update, changes) = run_click(Some(styled), node(cell_node(1)), state);

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "the handler restyled after failing to read the state"
        );
        drop(guard);
    }

    #[test]
    fn click_holds_the_state_borrow_across_the_user_callback() {
        // The handler invokes the user callback while its own `downcast_mut` on
        // the state is still live. A user callback that re-enters the *same*
        // state `RefAny` is therefore refused — it must get `None` back rather
        // than a second aliasing borrow (or a panic).
        //
        // NOTE: probe <-> state form a RefAny reference cycle, so this fixture
        // leaks. That is deliberate and harmless for a single test.
        let mut probe = RefAny::new(ReentrantProbe {
            state: RefAny::new(0u8),
            saw_step: Some(usize::MAX),
            calls: 0,
        });
        let s = Stepper::create(n_labels(3))
            .with_on_step_change(probe.clone(), cb(probe_state_reentrantly));
        let (styled, state) = flatten(s);
        {
            let mut p = probe.downcast_mut::<ReentrantProbe>().expect("probe");
            p.state = state.clone();
        }

        let (update, changes) = run_click(Some(styled), node(cell_node(2)), state);

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            restyle_writes(&changes).len(),
            15,
            "the restyle must still run"
        );

        let p = probe.downcast_ref::<ReentrantProbe>().expect("probe");
        assert_eq!(p.calls, 1, "the user callback must run exactly once");
        assert_eq!(
            p.saw_step, None,
            "a re-entrant read of the state must be refused, not aliased"
        );
    }

    #[test]
    fn a_hit_inside_a_cell_stays_memory_safe() {
        // The handler documents `currentTarget` semantics: only the step cells
        // carry the callback, so the hit node is always a cell. Should an inner
        // node ever reach it anyway, it must stay memory-safe and push no
        // half-finished restyle — the sibling walk simply finds no cells to
        // update. (Documenting the actual resolution, not endorsing it: an inner
        // hit resolves against *its own* siblings, so it can move the stored step
        // without any visual feedback.)
        for (hit, expected_step) in [
            (row_node(0), 0usize),   // row is child 0 of its cell -> no change
            (row_node(1), 0),        // ditto, whichever cell it belongs to
            (conn_left_node(0), 0),  // connector-left is child 0 of its row
            (circle_node(0), 1),     // circle is child 1 of its row
            (conn_right_node(0), 2), // connector-right is child 2 of its row
        ] {
            let (styled, state) = flatten(Stepper::create(n_labels(3)));
            let mut probe = state.clone();

            let (update, changes) = run_click(Some(styled), node(hit), state);

            assert_eq!(update, Update::DoNothing, "node {hit}");
            assert!(
                changes.is_empty(),
                "node {hit}: an inner hit pushed a partial restyle"
            );
            assert_eq!(current_step_of(&mut probe), expected_step, "node {hit}");
        }
    }

    #[test]
    fn many_clicks_keep_the_state_and_the_restyle_in_agreement() {
        // A drift between the stored step and the pushed colours is exactly the
        // class of bug that makes a wizard render a step it does not hold.
        let n = 5;
        let (_, state) = flatten(Stepper::create(n_labels(n)));

        for click in 0..60usize {
            // Never click the current step twice in a row — that is a documented
            // no-op and would push no changes at all.
            let expected = (click * 2 + 1) % n;
            let mut probe = state.clone();
            if current_step_of(&mut probe) == expected {
                continue;
            }

            let (styled, _) = flatten(Stepper::create(n_labels(n)));
            let (_, changes) = run_click(Some(styled), node(cell_node(expected)), state.clone());

            assert_eq!(
                current_step_of(&mut probe),
                expected,
                "click #{click}: the stored step drifted"
            );
            assert_eq!(
                restyle_writes(&changes),
                expected_restyle(n, expected),
                "click #{click}: the pushed colours disagree with the stored step"
            );
        }
    }

    #[test]
    fn click_never_touches_total_steps() {
        let n = 4;
        let (styled, state) = flatten(Stepper::create(n_labels(n)));
        let (_, _) = run_click(Some(styled), node(cell_node(3)), state.clone());

        let mut state = state;
        let wrapper = state
            .downcast_ref::<StepperStateWrapper>()
            .expect("StepperStateWrapper");
        assert_eq!(
            wrapper.inner,
            StepperState {
                current_step: 3,
                total_steps: n
            },
            "a click must move the current step and nothing else"
        );
    }

    /// The click restyle writes the parts of the theme the stepper was BUILT
    /// in (read back from its marker class): a flora stepper must not be
    /// repainted in flat's blue and grey on the first click. Each part takes
    /// the whole style a flora build on the new step gives it.
    #[test]
    fn a_click_on_a_flora_stepper_restyles_in_flora_s_colours() {
        use crate::widgets::themes::{flora, theme_checks as tc, UiTheme};

        let (styled, state) = flatten(Stepper::create(n_labels(3)).with_theme(UiTheme::Flora));
        let (_, changes) = run_click(Some(styled), node(cell_node(1)), state);
        let written = inline_writes(&changes);
        let skin = flora::stepper_skin();
        let style_of = |n: usize| {
            written
                .iter()
                .find(|(i, _)| *i == n)
                .map(|(_, s)| s.clone())
                .unwrap_or_else(|| panic!("node {n} is restyled"))
        };
        assert_eq!(style_of(circle_node(1)), Css::from((skin.circle)(true)), "a reached circle");
        assert_eq!(style_of(circle_node(2)), Css::from((skin.circle)(false)), "an upcoming circle");
        assert_eq!(style_of(label_node(2)), Css::from((skin.label)(false)), "an upcoming label");
        assert_eq!(
            style_of(conn_right_node(0)),
            Css::from((skin.connector)(conn_right_fill(0, 2, 1))),
            "the walked line"
        );

        // ...which is the accent stone, flora paper and soft ink, by night too.
        let node_of = |n: usize| Dom::create_div().with_style(style_of(n));
        assert_eq!(tc::text_color(&node_of(circle_node(1)), false), Some(flora::LIGHT_ON_ACC));
        for dark in [false, true] {
            let upcoming = tc::background(&node_of(circle_node(2)), dark).map(|p| tc::bg_layers(&p));
            assert_eq!(
                upcoming,
                Some(vec![if dark {
                    flora::RAISED_FACE_DARK
                } else {
                    flora::RAISED_FACE_LIGHT
                }]),
                "dark={dark}: an upcoming step is flora paper"
            );
            assert_eq!(
                tc::text_color(&node_of(label_node(2)), dark),
                Some(if dark { flora::DARK_SOFT1 } else { flora::LIGHT_SOFT1 }),
                "dark={dark}: an upcoming label is soft ink"
            );
        }
    }

    /// An UNPINNED stepper follows the app theme, and so does its click
    /// restyle: built for flora, it repaints in flora's parts.
    #[test]
    fn a_click_on_an_unpinned_stepper_built_for_flora_restyles_in_flora_s_colours() {
        use crate::widgets::themes::{flora, theme_checks as tc};

        let (styled, state) = {
            let _app = azul_core::app_theme::ThemeScope::enter(AzString::from_const_str("flora"));
            flatten(Stepper::create(n_labels(3)))
        };
        let (_, changes) = run_click(Some(styled), node(cell_node(1)), state);
        let circle = inline_writes(&changes)
            .into_iter()
            .find(|(n, _)| *n == circle_node(1))
            .map(|(_, style)| style)
            .expect("circle 1 is restyled");
        assert_eq!(
            tc::text_color(&Dom::create_div().with_style(circle), false),
            Some(flora::LIGHT_ON_ACC),
            "a reached step wears flora's stone ink"
        );
    }

    // ------------------------------------------------------------------
    // A spin button is ONE Tab stop (WAI-ARIA APG spinbutton): the stepper
    // declares itself one (every step's role is `SpinButton`, its value
    // "step N of M"), so Tab lands on the current step and leaves the
    // stepper with the next Tab, and the arrow keys change the value.
    // ------------------------------------------------------------------

    use azul_core::{dom::TabIndex, window::VirtualKeyCode};

    use crate::widgets::roving::test_support as rv;

    /// A plain tab stop, the stepper, another plain tab stop. Flattened:
    /// root 0, before 1, stepper 2, step `i` at `3 + 8 * i`, after at
    /// `3 + 8 * n`. Also hands back the stepper's shared state.
    fn page(s: Stepper) -> (StyledDom, RefAny) {
        let dom = s.dom();
        let state = step_state(&dom, 0);
        let stop = || Dom::create_div().with_tab_index(TabIndex::Auto);
        let page = Dom::create_div().with_children(vec![stop(), dom, stop()].into());
        (StyledDom::create_from_dom(page), state)
    }

    fn page_before() -> DomNodeId {
        node(1)
    }

    fn page_step(i: usize) -> DomNodeId {
        node(3 + NODES_PER_STEP * i)
    }

    fn page_after(n: usize) -> DomNodeId {
        node(3 + NODES_PER_STEP * n)
    }

    /// Presses `key` on step `i` of `page`; panics when the step has no key
    /// handler - every step before the spin-button model.
    fn press_step(
        styled: &StyledDom,
        i: usize,
        key: VirtualKeyCode,
        held: &[VirtualKeyCode],
    ) -> (Update, Vec<CallbackChange>) {
        rv::press(styled, page_step(i), key, held)
            .expect("every step must carry the spin button's key handler")
    }

    /// The values the change announced, per flattened node index, in
    /// emission order (`rv::announced_values`, by index).
    fn announced(changes: &[CallbackChange]) -> Vec<(usize, String)> {
        rv::announced_values(changes)
            .into_iter()
            .filter_map(|(node_id, value)| node_id.node.into_crate_internal().map(|n| (n.index(), value)))
            .collect()
    }

    #[test]
    fn tab_lands_on_the_current_step_and_the_next_tab_leaves_the_stepper() {
        let (styled, _) = page(Stepper::create(n_labels(3)).with_current_step(1));
        assert_eq!(
            rv::tab_walk(&styled, Some(page_before()), true, 2),
            vec![page_step(1), page_after(3)],
            "the stepper is ONE tab stop: the current step, then out",
        );
        assert_eq!(
            rv::tab_walk(&styled, Some(page_after(3)), false, 2),
            vec![page_step(1), page_before()],
        );
    }

    #[test]
    fn the_arrow_keys_step_like_a_spin_button_and_hold_at_the_ends() {
        use azul_core::window::VirtualKeyCode as K;

        for (from, key, to) in [
            (1, K::Right, 2),
            (1, K::Up, 2),
            (1, K::Left, 0),
            (1, K::Down, 0),
            (1, K::Home, 0),
            (1, K::End, 2),
            (0, K::Left, 0),
            (0, K::Down, 0),
            (2, K::Right, 2),
            (2, K::Up, 2),
        ] {
            let (styled, state) = page(Stepper::create(n_labels(3)).with_current_step(from));
            let mut probe = state.clone();
            let (_, changes) = press_step(&styled, from, key, &[]);
            assert_eq!(
                current_step_of(&mut probe),
                to,
                "{key:?} on step {from} must land on step {to}",
            );
            assert!(rv::prevented(&changes), "{key:?} on step {from} is the stepper's");
            assert_eq!(
                rv::focus_request(&changes),
                (to != from).then(|| page_step(to)),
                "{key:?} on step {from}: focus follows the value",
            );
        }
    }

    #[test]
    fn after_an_arrow_the_current_step_is_the_only_tab_stop() {
        let (mut styled, _) = page(Stepper::create(n_labels(3)));
        let (_, changes) = press_step(&styled, 0, VirtualKeyCode::End, &[]);
        rv::apply_tab_index_writes(&mut styled, &changes);
        assert_eq!(
            rv::tab_walk(&styled, Some(page_before()), true, 2),
            vec![page_step(2), page_after(3)],
        );
    }

    /// An arrow is a click in every other way: the user hears it, and the
    /// row repaints for the new step.
    #[test]
    fn a_step_taken_with_the_arrow_keys_is_heard_and_repainted_like_a_click() {
        let mut log = RefAny::new(StepLog { seen: Vec::new() });
        let (styled, _) = page(
            Stepper::create(n_labels(3)).with_on_step_change(log.clone(), cb(record_step)),
        );
        let (update, changes) = press_step(&styled, 0, VirtualKeyCode::Right, &[]);
        assert_eq!(
            logged(&mut log),
            vec![StepperState {
                current_step: 1,
                total_steps: 3
            }]
        );
        assert_eq!(update, Update::RefreshDom, "the user callback's update");
        assert_eq!(
            restyle_writes(&changes).len(),
            5 * 3,
            "every step's circle, connectors and label are repainted"
        );
    }

    /// The spin button's value is live: every step announces the new one,
    /// by arrow and by click alike, without waiting for a rebuild.
    #[test]
    fn a_step_change_announces_the_new_value_on_every_step() {
        let expected: Vec<(usize, String)> = (0..3)
            .map(|i| {
                let step = page_step(i).node.into_crate_internal().unwrap();
                (step.index(), "step 3 of 3".to_string())
            })
            .collect();

        let (styled, _) = page(Stepper::create(n_labels(3)));
        let (_, changes) = press_step(&styled, 0, VirtualKeyCode::End, &[]);
        assert_eq!(announced(&changes), expected, "by arrow");

        let (styled, state) = flatten(Stepper::create(n_labels(3)));
        let (_, changes) = run_click(Some(styled), node(cell_node(2)), state);
        let by_click: Vec<(usize, String)> = (0..3)
            .map(|i| (cell_node(i), "step 3 of 3".to_string()))
            .collect();
        assert_eq!(announced(&changes), by_click, "by click");
    }

    #[test]
    fn clicking_a_step_makes_it_the_tab_stop() {
        let (mut styled, state) = flatten(Stepper::create(n_labels(3)));
        let (_, changes) = run_click(Some(styled.clone()), node(cell_node(2)), state);
        rv::apply_tab_index_writes(&mut styled, &changes);
        let stop = node(cell_node(2));
        assert_eq!(rv::tab_walk(&styled, None, true, 2), vec![stop, stop]);
    }

    #[test]
    fn a_modified_or_unused_key_on_a_step_is_not_consumed() {
        use azul_core::window::VirtualKeyCode as K;

        for (key, held) in [
            (K::Right, Some(K::LAlt)),
            (K::Right, Some(K::RControl)),
            (K::Left, Some(K::LWin)),
            (K::Left, Some(K::LShift)),
            (K::Tab, None),
            (K::Escape, None),
            (K::Space, None),
        ] {
            let (styled, state) = page(Stepper::create(n_labels(3)).with_current_step(1));
            let mut probe = state.clone();
            let held: Vec<K> = held.into_iter().collect();
            let (update, changes) = press_step(&styled, 1, key, &held);
            assert_eq!(update, Update::DoNothing);
            assert_eq!(current_step_of(&mut probe), 1, "{held:?}+{key:?}");
            assert!(
                changes.is_empty(),
                "{held:?}+{key:?} must not be consumed: {changes:?}"
            );
        }
    }
}

#[cfg(test)]
mod theme_tests {
    //! The stepper's theme is a DOM-level choice: cells, circles, connectors
    //! and labels are built from the skin of the theme the stepper carries,
    //! flat by default, and the click restyle writes that theme's colours.

    use azul_core::dom::Dom;
    use azul_css::props::{
        basic::color::ColorU,
        property::{CssProperty, CssPropertyType},
        style::StyleBackgroundContent,
    };

    use super::*;
    use crate::widgets::themes::{flora, system_palette, theme_checks as tc, OptionUiTheme, UiTheme};

    const FLAT: &str = "__azul-theme-flat";
    const FLORA: &str = "__azul-theme-flora";

    /// Three steps, the second current: step 0 and 1 reached, 2 upcoming.
    fn steps(theme: Option<UiTheme>) -> Dom {
        let s = Stepper::create(StringVec::from_vec(vec![
            AzString::from("Start"),
            AzString::from("Details"),
            AzString::from("Done"),
        ]))
        .with_current_step(1);
        match theme {
            Some(t) => s.with_theme(t).dom(),
            None => s.dom(),
        }
    }

    fn cell(dom: &Dom, i: usize) -> &Dom {
        &dom.children.as_ref()[i]
    }
    fn circle(dom: &Dom, i: usize) -> &Dom {
        &cell(dom, i).children.as_ref()[0].children.as_ref()[1]
    }
    fn connector(dom: &Dom, i: usize, right: bool) -> &Dom {
        &cell(dom, i).children.as_ref()[0].children.as_ref()[if right { 2 } else { 0 }]
    }
    fn label(dom: &Dom, i: usize) -> &Dom {
        &cell(dom, i).children.as_ref()[1]
    }
    fn bg(node: &Dom, dark: bool) -> Option<ColorU> {
        tc::background(node, dark).and_then(|p| tc::bg_color(&p))
    }
    fn layers(node: &Dom, dark: bool) -> Vec<StyleBackgroundContent> {
        tc::background(node, dark)
            .map(|p| tc::bg_layers(&p))
            .unwrap_or_default()
    }

    #[test]
    fn a_stepper_without_a_theme_follows_the_app_theme_flat_by_default() {
        let s = Stepper::create(StringVec::from_const_slice(&[]));
        assert_eq!(s.theme, OptionUiTheme::None);
        assert!(tc::has_class(&steps(None), FLAT));
        let dom = {
            let _app = azul_core::app_theme::ThemeScope::enter(AzString::from_const_str("flora"));
            steps(None)
        };
        assert!(tc::has_class(&dom, FLORA), "built for flora, it is flora's");
        assert!(!tc::has_class(&dom, FLAT));
    }

    #[test]
    fn set_theme_and_with_theme_agree() {
        let mut a = Stepper::create(StringVec::from_const_slice(&[]));
        a.set_theme(UiTheme::Flora);
        assert_eq!(a.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(
            a,
            Stepper::create(StringVec::from_const_slice(&[])).with_theme(UiTheme::Flora)
        );
    }

    #[test]
    fn a_flat_stepper_keeps_its_look_and_takes_the_desktop_palette_in_the_dark() {
        let dom = steps(Some(UiTheme::Flat));
        assert_eq!(bg(circle(&dom, 1), false), Some(ColorU::rgb(13, 110, 253)));
        assert_eq!(bg(circle(&dom, 2), false), Some(ColorU::rgb(233, 236, 239)));
        assert_eq!(
            layers(circle(&dom, 2), true),
            system_palette::SELECTION_BACKGROUND_INACTIVE.as_ref().to_vec()
        );
    }

    #[test]
    fn a_flora_stepper_marks_the_way_in_accent_stones_on_flora_paper() {
        let dom = steps(Some(UiTheme::Flora));
        assert!(tc::has_class(&dom, FLORA));
        for dark in [false, true] {
            // Reached: the accent stone, its own colour by day and by night.
            let stone = layers(circle(&dom, 1), dark);
            assert_eq!(
                stone.first(),
                Some(&StyleBackgroundContent::Color(flora::LIGHT_ACC)),
                "dark={dark}: {stone:?}"
            );
            assert!(stone.len() > 1, "dark={dark}: the stone carries its rig");
            assert_eq!(tc::text_color(circle(&dom, 1), dark), Some(flora::LIGHT_ON_ACC));
            // The line walked so far is the accent.
            assert_eq!(bg(connector(&dom, 1, false), dark), Some(flora::LIGHT_ACC));
        }
        // Upcoming: raised paper, soft ink, a BD line ahead.
        assert_eq!(layers(circle(&dom, 2), false), vec![flora::RAISED_FACE_LIGHT]);
        assert_eq!(layers(circle(&dom, 2), true), vec![flora::RAISED_FACE_DARK]);
        assert_eq!(tc::text_color(circle(&dom, 2), false), Some(flora::LIGHT_SOFT1));
        assert_eq!(tc::text_color(circle(&dom, 2), true), Some(flora::DARK_SOFT1));
        assert_eq!(bg(connector(&dom, 1, true), false), Some(flora::LIGHT_BD));
        assert_eq!(bg(connector(&dom, 1, true), true), Some(flora::DARK_BD));
        // Labels: ink for the way walked, soft ink for the way ahead.
        assert_eq!(tc::text_color(label(&dom, 0), false), Some(flora::LIGHT_INK));
        assert_eq!(tc::text_color(label(&dom, 0), true), Some(flora::DARK_INK));
        assert_eq!(tc::text_color(label(&dom, 2), false), Some(flora::LIGHT_SOFT1));
        assert_eq!(tc::text_color(label(&dom, 2), true), Some(flora::DARK_SOFT1));
    }

    #[test]
    fn a_step_circle_keeps_its_size_in_every_theme() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = steps(Some(theme));
            assert_eq!(
                tc::resolve(circle(&dom, 0), CssPropertyType::Width, false, None),
                Some(CssProperty::const_width(LayoutWidth::const_px(CIRCLE_SIZE))),
                "{theme:?}"
            );
        }
    }

    #[test]
    fn every_step_shows_a_focus_ring_in_every_theme_and_mode() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = steps(Some(theme));
            // ONE stop for the whole stepper, stepped with the arrow keys
            // (the spinbutton pattern, S2) - no longer one stop per step.
            assert_eq!(tc::focusable(&dom).len(), 1, "{theme:?}: one stop");
            tc::assert_theme_invariants(&format!("stepper {theme:?}"), &dom);
        }
        let dom = steps(Some(UiTheme::Flora));
        assert_eq!(tc::focus_ring_color(cell(&dom, 0), false), Some(flora::LIGHT_ACC));
        assert_eq!(tc::focus_ring_color(cell(&dom, 0), true), Some(flora::DARK_GLOW));
    }

    #[test]
    fn the_theme_changes_the_look_not_the_accessibility_tree() {
        let flat = steps(Some(UiTheme::Flat));
        let flora_dom = steps(Some(UiTheme::Flora));
        assert_eq!(tc::a11y_outline(&flat).len(), 3);
        assert_eq!(tc::a11y_outline(&flat), tc::a11y_outline(&flora_dom));
    }
}

/// R5: a stepper's STRUCTURE (display, flex, box-sizing, cursor,
/// user-select, ...) is its base - declared once, outside every
/// `@theme(<name>)` block, so it holds under flat, flora and any theme to
/// come. What a theme owns is its skin: paint and metrics.
#[cfg(test)]
mod structure_tests {
    use azul_css::{AzString, StringVec};

    use super::Stepper;
    use crate::widgets::themes::{
        theme_blocks::checks::{under, BOTH},
        theme_checks::assert_structure_is_shared,
    };

    #[test]
    fn a_stepper_declares_its_structure_once_for_every_theme() {
        let labels = || {
            StringVec::from_vec(vec![
                AzString::from("Cart"),
                AzString::from("Address"),
                AzString::from("Pay"),
            ])
        };
        for t in BOTH {
            // Each step current in turn: reached and upcoming circles and
            // labels; accent, muted and hidden connectors.
            for current in 0..3 {
                let dom = under(t, || Stepper::create(labels()).with_current_step(current).dom());
                assert_structure_is_shared(
                    &format!("stepper at step {current}, built for {}", t.name()),
                    &dom,
                    &[],
                );
            }
        }
    }
}
