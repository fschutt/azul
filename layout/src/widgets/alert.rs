//! Alert / banner widget — a coloured inline message box conveying an
//! informational, success, warning or danger status. A container (a near-clone
//! of [`crate::widgets::card::Card`] / [`crate::widgets::frame::Frame`]) holding
//! a message string, with an optional dismissible "x" close affordance.
//!
//! When made dismissible (`with_dismissible(true)` or `set_on_dismiss`), the
//! alert mirrors the stateful pattern of [`crate::widgets::check_box::CheckBox`]:
//! it carries an [`AlertStateWrapper`] (`{ visible } + on_dismiss`) in a
//! [`RefAny`] attached to the close button. Clicking the close button flips
//! `visible` to `false`, invokes the optional user `on_dismiss`, and hides the
//! whole alert by setting `display: none` on the container via
//! `set_css_property` (mirroring check_box's live restyle). A non-dismissible
//! alert renders no close button and carries no live callback — it is then just
//! a stateless styled container.
//!
//! Key types: [`Alert`], [`AlertKind`], [`AlertState`], [`AlertOnDismiss`].

use azul_core::{
    callbacks::{CoreCallbackData, Update},
    dom::{Dom, IdOrClass, IdOrClass::Class, IdOrClassVec, TabIndex},
    refany::RefAny,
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
            LayoutAlignItems, LayoutAlignSelf, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutMarginLeft, LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight,
            LayoutPaddingTop,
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
    AzString,
};

use crate::callbacks::{Callback, CallbackInfo};

static ALERT_CONTAINER_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-alert"))];
static ALERT_MESSAGE_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-alert-message",
))];
static ALERT_CLOSE_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-alert-close"))];

const SYSTEM_UI_STR: AzString = AzString::from_const_str("system:ui");
static SYSTEM_UI_FAMILIES: &[StyleFontFamily] = &[StyleFontFamily::System(SYSTEM_UI_STR)];
const SYSTEM_UI_FAMILY: StyleFontFamilyVec =
    StyleFontFamilyVec::from_const_slice(SYSTEM_UI_FAMILIES);

/// Callback function type invoked when a dismissible alert's close button is clicked.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `AlertState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type AlertOnDismissCallbackType = extern "C" fn(RefAny, CallbackInfo, AlertState) -> Update;
impl_widget_callback!(
    AlertOnDismiss,
    OptionAlertOnDismiss,
    AlertOnDismissCallback,
    AlertOnDismissCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        AlertOnDismissCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ALERT_ON_DISMISS_INVOKER,
    invoker_ty:     AzAlertOnDismissCallbackInvoker,
    thunk_fn:       az_alert_on_dismiss_callback_thunk,
    setter_fn:      AzApp_setAlertOnDismissCallbackInvoker,
    from_handle_fn: AzAlertOnDismissCallback_createFromHostHandle,
    from_handle_byref_fn: AzAlertOnDismissCallback_createFromHostHandleByref,
    extra_args:     [ state: AlertState ],
}

/// The semantic colour variant of an `Alert` (Bootstrap alert palette).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
#[repr(C)]
pub enum AlertKind {
    /// Blue informational alert - the default.
    #[default]
    Info,
    /// Green success alert.
    Success,
    /// Yellow warning alert.
    Warning,
    /// Red danger/error alert.
    Danger,
}

impl AlertKind {
    /// Returns the `(background, border, text)` colours for this alert kind.
    #[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                                 // pixel/coord path or to avoid churning call sites
                                                 // for a perf-neutral change)
    pub(crate) const fn colors(&self) -> (ColorU, ColorU, ColorU) {
        match self {
            Self::Info => (
                ColorU {
                    r: 207,
                    g: 244,
                    b: 252,
                    a: 255,
                }, // #cff4fc
                ColorU {
                    r: 182,
                    g: 239,
                    b: 251,
                    a: 255,
                }, // #b6effb
                ColorU {
                    r: 5,
                    g: 81,
                    b: 96,
                    a: 255,
                }, // #055160
            ),
            Self::Success => (
                ColorU {
                    r: 209,
                    g: 231,
                    b: 221,
                    a: 255,
                }, // #d1e7dd
                ColorU {
                    r: 186,
                    g: 219,
                    b: 204,
                    a: 255,
                }, // #badbcc
                ColorU {
                    r: 15,
                    g: 81,
                    b: 50,
                    a: 255,
                }, // #0f5132
            ),
            Self::Warning => (
                ColorU {
                    r: 255,
                    g: 243,
                    b: 205,
                    a: 255,
                }, // #fff3cd
                ColorU {
                    r: 255,
                    g: 236,
                    b: 181,
                    a: 255,
                }, // #ffecb5
                ColorU {
                    r: 102,
                    g: 77,
                    b: 3,
                    a: 255,
                }, // #664d03
            ),
            Self::Danger => (
                ColorU {
                    r: 248,
                    g: 215,
                    b: 218,
                    a: 255,
                }, // #f8d7da
                ColorU {
                    r: 245,
                    g: 194,
                    b: 199,
                    a: 255,
                }, // #f5c2c7
                ColorU {
                    r: 132,
                    g: 32,
                    b: 41,
                    a: 255,
                }, // #842029
            ),
        }
    }

    /// Returns the `(background, border, text)` colours this kind takes in
    /// the DARK theme: the same hue as a deep tint under light ink
    /// (Bootstrap's dark alert palette), so a dark window gets a dark banner
    /// instead of a pastel island. A semantic tint has no desktop slot to
    /// borrow - these are the widget's own colours, like the light ones.
    #[allow(clippy::trivially_copy_pass_by_ref)] // same shape as `colors`
    pub(crate) const fn dark_colors(&self) -> (ColorU, ColorU, ColorU) {
        match self {
            Self::Info => (
                ColorU::rgb(3, 40, 48),     // #032830
                ColorU::rgb(8, 121, 144),   // #087990
                ColorU::rgb(110, 223, 246), // #6edff6
            ),
            Self::Success => (
                ColorU::rgb(5, 27, 17),     // #051b11
                ColorU::rgb(15, 81, 50),    // #0f5132
                ColorU::rgb(117, 183, 152), // #75b798
            ),
            Self::Warning => (
                ColorU::rgb(51, 39, 1),     // #332701
                ColorU::rgb(153, 116, 4),   // #997404
                ColorU::rgb(255, 218, 106), // #ffda6a
            ),
            Self::Danger => (
                ColorU::rgb(44, 11, 14),    // #2c0b0e
                ColorU::rgb(132, 32, 41),   // #842029
                ColorU::rgb(234, 134, 143), // #ea868f
            ),
        }
    }

    /// CSS class name for this alert kind (mirrors `ButtonType::class_name`).
    #[must_use]
    pub const fn class_name(&self) -> &'static str {
        match self {
            Self::Info => "__azul-alert-info",
            Self::Success => "__azul-alert-success",
            Self::Warning => "__azul-alert-warning",
            Self::Danger => "__azul-alert-danger",
        }
    }
}

/// A coloured inline message box with an optional dismissible close button.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Alert {
    /// Runtime state (`visible`) plus the optional dismiss callback.
    pub alert_state: AlertStateWrapper,
    /// The message text shown inside the alert.
    pub message: AzString,
    /// The colour variant.
    pub kind: AlertKind,
    /// Whether to render the "x" close button (hides the alert on click).
    pub dismissible: bool,
    /// CSS override for the container (`None` derives styling from `kind`; `Some` with an empty list clears all properties).
    pub container_style: OptionCssPropertyWithConditionsVec,
    /// Widget theme pinned via `with_theme`, or `None` to follow the app theme (`AppConfig::with_theme` / `CallbackInfo::set_theme`, defaulting to `Flat`).
    pub theme: crate::widgets::themes::OptionUiTheme,
}

/// What a theme decides about an alert; [`build`] turns it and the widget's
/// state into the DOM. Built by `themes::flat::alert` and
/// `themes::flora::alert`.
pub(crate) struct AlertLook {
    /// The banner's style for a kind (light face and dark twins), used when
    /// the alert has no `container_style` of its own: [`ALERT_CONTAINER_BASE`]
    /// first, then the theme's skin.
    pub container: fn(AlertKind) -> Vec<CssPropertyWithConditions>,
    /// The message's skin ([`build`] lays it over [`ALERT_MESSAGE_BASE`]).
    pub message: Vec<CssPropertyWithConditions>,
    /// The close button's skin, focus ring included ([`build`] lays it over
    /// [`ALERT_CLOSE_BASE`]).
    pub close: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the banner, if it has one.
    pub marker: Option<&'static str>,
}

/// Retained FFI state wrapper tracking whether an `Alert` banner is visible and its dismiss callback.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct AlertStateWrapper {
    /// Whether the alert is currently visible.
    pub inner: AlertState,
    /// Optional: function to call when the alert is dismissed.
    pub on_dismiss: OptionAlertOnDismiss,
}

/// The visible/hidden state of an `Alert`.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct AlertState {
    /// `true` (default) = shown, `false` = dismissed/hidden.
    pub visible: bool,
}

impl Default for AlertState {
    fn default() -> Self {
        Self { visible: true }
    }
}

// ---- the base: the alert's structure, in every theme ----
//
// What lays an alert out is the same whichever theme paints it, so it is the
// widget's own: every theme's banner starts with `ALERT_CONTAINER_BASE`, and
// [`build`] declares the message's and the close button's base FIRST, then
// the theme's skin. No structure declaration then sits inside a `@theme`
// block, and it holds under a theme no widget knows (R5).

/// The banner: a row, its message and close button at the top, spanning the
/// full width of a flex-column parent, never growing along it.
pub(crate) static ALERT_CONTAINER_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Start)),
    // Span the full width of a flex-column parent.
    CssPropertyWithConditions::simple(CssProperty::align_self(LayoutAlignSelf::Stretch)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
];

/// The message: the banner's remaining width, set from the left.
pub(crate) static ALERT_MESSAGE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
    CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Left)),
];

/// The close button: it hugs its glyph, takes the pointer, and a drag never
/// selects the glyph.
pub(crate) static ALERT_CLOSE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// Builds the container style for a given [`AlertKind`]: the flat banner,
/// [`ALERT_CONTAINER_BASE`] then the flat skin. The colours are the
/// only kind-dependent properties, so the style is built at runtime per the
/// recipe's "runtime vec when param-dependent" path (see `badge::build_badge_style`).
pub(crate) fn build_alert_style(kind: AlertKind) -> CssPropertyWithConditionsVec {
    let (bg, border, text) = kind.colors();
    let bg_vec =
        StyleBackgroundContentVec::from_vec(alloc::vec![StyleBackgroundContent::Color(bg)]);
    let mut style = ALERT_CONTAINER_BASE.to_vec();
    style.extend(alloc::vec![
        // padding: 12px
        CssPropertyWithConditions::simple(CssProperty::const_padding_top(
            LayoutPaddingTop::const_px(12,)
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
            LayoutPaddingBottom::const_px(12),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_left(
            LayoutPaddingLeft::const_px(12),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_right(
            LayoutPaddingRight::const_px(12),
        )),
        // border: 1px solid <border>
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
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
            StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_color(
            StyleBorderTopColor { inner: border }
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_color(
            StyleBorderBottomColor { inner: border },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_color(
            StyleBorderLeftColor { inner: border },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_color(
            StyleBorderRightColor { inner: border },
        )),
        // border-radius: 6px
        CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
            StyleBorderTopLeftRadius::const_px(6),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_right_radius(
            StyleBorderTopRightRadius::const_px(6),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
            StyleBorderBottomLeftRadius::const_px(6),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
            StyleBorderBottomRightRadius::const_px(6),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(
            14
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_font_family(SYSTEM_UI_FAMILY)),
        // Text colour is inherited by the message + close children.
        CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
            inner: text,
        })),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(bg_vec)),
    ]);
    CssPropertyWithConditionsVec::from_vec(style)
}

/// The dark twins of [`build_alert_style`]'s kind colours - the four border
/// edges, the inherited text colour and the background - from
/// [`AlertKind::dark_colors`].
///
/// `dom()` appends them AFTER the light style, and only to the widget's own
/// style: inline declarations resolve last-match-wins, and a caller's
/// `container_style` owns every property, dark ones included.
pub(crate) fn build_alert_dark_twins(kind: AlertKind) -> [CssPropertyWithConditions; 6] {
    use crate::widgets::themes::system_palette::{
        dark_background_color, dark_border_bottom, dark_border_left, dark_border_right,
        dark_border_top, dark_text,
    };

    let (bg, border, text) = kind.dark_colors();
    [
        dark_border_top(border),
        dark_border_bottom(border),
        dark_border_left(border),
        dark_border_right(border),
        dark_text(text),
        dark_background_color(bg),
    ]
}

/// The flat close button's ("x") skin: a large glyph, 12px off the message
/// (its pointer and hug are [`ALERT_CLOSE_BASE`]).
pub(crate) static ALERT_CLOSE_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(18))),
    CssPropertyWithConditions::simple(CssProperty::const_margin_left(LayoutMarginLeft::const_px(
        12,
    ))),
];

impl Alert {
    /// Creates a new informational (blue) alert with the given message.
    ///
    /// # Arguments
    ///
    /// * `message` - Message string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Alert` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub fn create(message: AzString) -> Self {
        Self::with_kind(message, AlertKind::Info)
    }

    /// Creates a new alert with the given message and color variant.
    ///
    /// # Arguments
    ///
    /// * `message` - Message string (for example `"Hello"`).
    /// * `kind` - Kind parameter (`AlertKind`, passed as `AlertKind`).
    ///
    /// # Returns
    ///
    /// A new `Alert` instance initialized via `with_kind` (for example `Alert::with_kind(...)`).
    #[inline]
    #[must_use]
    pub fn with_kind(message: AzString, kind: AlertKind) -> Self {
        Self {
            alert_state: AlertStateWrapper::default(),
            message,
            kind,
            dismissible: false,
            container_style: OptionCssPropertyWithConditionsVec::None,
            theme: crate::widgets::themes::OptionUiTheme::None,
        }
    }

    /// Sets the color variant, recomputing the container style.
    #[inline]
    pub const fn set_kind(&mut self, kind: AlertKind) {
        self.kind = kind;
    }

    /// Replace the container's CSS.
    ///
    /// Passing an empty vec is meaningful: it says "no properties", as opposed
    /// to leaving this unset, which says "derive them from `kind`".
    #[inline]
    pub fn set_container_style(&mut self, css: CssPropertyWithConditionsVec) {
        self.container_style = OptionCssPropertyWithConditionsVec::Some(css);
    }

    /// Builder-style [`Self::set_container_style`].
    #[inline]
    #[must_use]
    pub fn with_container_style(mut self, css: CssPropertyWithConditionsVec) -> Self {
        self.set_container_style(css);
        self
    }

    /// Builder-style setter for the color variant.
    #[inline]
    #[must_use]
    pub const fn with_alert_kind(mut self, kind: AlertKind) -> Self {
        self.set_kind(kind);
        self
    }

    /// Sets whether the alert shows a "x" close button.
    #[inline]
    pub const fn set_dismissible(&mut self, dismissible: bool) {
        self.dismissible = dismissible;
    }

    /// Builder-style setter for the dismissible flag.
    #[inline]
    #[must_use]
    pub const fn with_dismissible(mut self, dismissible: bool) -> Self {
        self.set_dismissible(dismissible);
        self
    }

    /// Sets the dismiss callback. Implies `dismissible = true` so the close
    /// button is rendered.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_dismiss` - Callback of type `AlertOnDismissCallback` invoked by `Alert::set_on_dismiss` (`AlertOnDismissCallback` callback wrapper).
    #[inline]
    pub fn set_on_dismiss<C: Into<AlertOnDismissCallback>>(&mut self, data: RefAny, on_dismiss: C) {
        self.dismissible = true;
        self.alert_state.on_dismiss = Some(AlertOnDismiss {
            callback: on_dismiss.into(),
            refany: data,
        })
        .into();
    }

    /// Builder-style setter for the dismiss callback (implies dismissible).
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_dismiss` - Callback of type `AlertOnDismissCallback` invoked by `Alert::with_on_dismiss` (`AlertOnDismissCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Alert` with `on dismiss` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_dismiss<C: Into<AlertOnDismissCallback>>(
        mut self,
        data: RefAny,
        on_dismiss: C,
    ) -> Self {
        self.set_on_dismiss(data, on_dismiss);
        self
    }

    /// Replaces `self` with a default (empty info) alert and returns the original.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(AzString::from_const_str(""));
        core::mem::swap(&mut s, self);
        s
    }

    /// Sets the widget theme (uses the default UI theme when unset).
    #[inline]
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[inline]
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Renders the alert into a DOM subtree with class `__azul-native-alert` using `themes::flat::alert` and `themes::flora::alert` (emitting both `@theme(...)` blocks when `theme` is `None`).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Alert::dom`.
    #[inline]
    #[must_use]
    pub fn dom(self) -> Dom {
        use crate::widgets::themes::UiTheme;
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(UiTheme::Flora) => crate::widgets::themes::flora::alert(self),
            Some(UiTheme::Flat) => crate::widgets::themes::flat::alert(self),
            // No theme: follow the app theme - both looks in one DOM, each
            // inside its `@theme(<name>)` block, and the app theme picks.
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                crate::widgets::themes::flat::alert,
                crate::widgets::themes::flora::alert,
            ),
        })
    }
}

/// The sign of a message's kind, before its text: a success, a warning and an error differ by a shape as well as by their colour
/// while the user has the system tell things apart without colour (`differentiate-without-color: active`). `None` for the plain
/// notice, which is the one without a sign. Its ink is the message's; its name is a word of the engine (`engine_words`).
pub(crate) fn kind_sign(kind: AlertKind) -> Option<Dom> {
    kind_sign_in(kind, "font-size: 18px; margin-right: 8px;")
}

/// [`kind_sign`] with the size and the air it has where it stands (`place`: CSS).
pub(crate) fn kind_sign_in(kind: AlertKind, place: &str) -> Option<Dom> {
    use azul_core::a11y::{AccessibilityInfo, AccessibilityRole};
    let (glyph, name) = match kind {
        AlertKind::Info => return None,
        AlertKind::Success => ("check_circle", "azul-kind-success"),
        AlertKind::Warning => ("warning", "azul-kind-warning"),
        AlertKind::Danger => ("error", "azul-kind-danger"),
    };
    Some(
        Dom::create_icon(AzString::from_const_str(glyph))
            .with_class(AzString::from_const_str("__azul-native-kind-sign"))
            .with_css(
                alloc::format!(
                    "display: none; flex-shrink: 0; {place} \
                     @media (differentiate-without-color: active) {{ display: block; }}"
                )
                .as_str(),
            )
            .with_accessibility_info(AccessibilityInfo::named(AzString::tr(name), AccessibilityRole::Graphic)),
    )
}

/// The alert's DOM in `look`: the banner, its message and (when dismissible)
/// its close button, which carries the state.
pub(crate) fn build(alert: Alert, look: &AlertLook) -> Dom {
    use azul_core::{
        callbacks::CoreCallback,
        dom::{EventFilter, HoverEventFilter},
        refany::OptionRefAny,
    };

    {
        // A caller's `container_style` owns every property, dark ones
        // included; otherwise the theme's banner for the kind.
        let container_style = match alert.container_style.clone().into_option() {
            Some(own) => own,
            None => CssPropertyWithConditionsVec::from_vec((look.container)(alert.kind)),
        };

        // A part's declarations: its base first, then the theme's skin.
        let part = |base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]| {
            CssPropertyWithConditionsVec::from_vec(crate::widgets::themes::decl::on_base(
                base, skin,
            ))
        };

        let message = crate::widgets::widget_p_content_with_text(alert.message)
            .with_ids_and_classes(IdOrClassVec::from_const_slice(ALERT_MESSAGE_CLASS))
            .with_css_props(part(ALERT_MESSAGE_BASE, look.message.as_slice()));

        let mut children: Vec<Dom> = kind_sign(alert.kind).into_iter().collect();
        children.push(message);

        if alert.dismissible {
            let close = crate::widgets::widget_p_with_text(AzString::from_const_str("\u{00D7}"))
                .with_ids_and_classes(IdOrClassVec::from_const_slice(ALERT_CLOSE_CLASS))
                .with_css_props(part(ALERT_CLOSE_BASE, look.close.as_slice()))
                .with_tab_index(TabIndex::Auto)
                // This is the CLOSE BUTTON, not the alert — the tab stop is on
                // the dismiss affordance. Its visible label is "\u{00D7}", a
                // multiplication sign, which is a picture of an X and not a
                // name: a screen reader reads it as "times" or skips it. So the
                // name is explicit, and the role is PushButton rather than the
                // Alert role that belongs to the container.
                .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                    role: azul_core::a11y::AccessibilityRole::PushButton,
                    accessibility_name: Some(AzString::tr("azul-action-close")).into(),
                    ..Default::default()
                })
                .with_callbacks(
                    alloc::vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::Click),
                        callback: CoreCallback {
                            cb: default_on_alert_dismiss as usize,
                            ctx: OptionRefAny::None,
                        },
                        refany: RefAny::new(alert.alert_state),
                    }]
                    .into(),
                );
            children.push(close);
        }

        let mut classes: Vec<IdOrClass> = ALERT_CONTAINER_CLASS.to_vec();
        if let Some(marker) = look.marker {
            classes.push(Class(AzString::from_const_str(marker)));
        }

        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(classes))
            .with_css_props(container_style)
            .with_children(children.into())
    }
}

impl Default for Alert {
    fn default() -> Self {
        Self::create(AzString::from_const_str(""))
    }
}

/// Close-button click handler. The hit node is the close button (the
/// callback-bearing node, per `currentTarget` semantics — see `radio_group`);
/// its parent is the alert container. Flips `visible` to `false`, invokes the
/// optional user callback, then hides the whole alert via `display: none`.
extern "C" fn default_on_alert_dismiss(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let close_node = info.get_hit_node();
    let Some(container) = info.get_parent(close_node) else {
        return Update::DoNothing;
    };

    let result = {
        let Some(mut alert) = data.downcast_mut::<AlertStateWrapper>() else {
            return Update::DoNothing;
        };
        alert.inner.visible = false;
        let inner = alert.inner;
        let alert = &mut *alert;
        match alert.on_dismiss.as_mut() {
            Some(AlertOnDismiss { callback, refany }) => callback.invoke(refany.clone(), info, inner),
            None => Update::DoNothing,
        }
    };

    // TODO2: hides the alert by toggling `display: none` via set_css_property.
    // This follows the proven live-restyle pattern of switch/check_box/radio_group
    // (which toggle opacity/margin/background); the display:none relayout itself is
    // not GUI-verified in this build.
    info.set_css_property(container, CssProperty::const_display(LayoutDisplay::None));

    result
}

impl From<Alert> for Dom {
    fn from(a: Alert) -> Self {
        a.dom()
    }
}

#[cfg(test)]
mod autotest_generated {
    use std::{
        collections::{BTreeMap, HashMap},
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
    use azul_css::system::SystemStyle;

    /// The container CSS the widget renders its LIGHT face with, resolving the
    /// "no opinion" case the way `dom()` does. (For that case `dom()` then
    /// appends the kind's dark twins, `build_alert_dark_twins`.)
    ///
    /// The tests used to read `alert.container_style` directly, back when the
    /// constructor pre-filled it. It is `None` until somebody sets one, so the
    /// question "does this alert carry its kind's style" is now asked of the
    /// resolved value rather than of the field.
    fn resolved_style(alert: &Alert) -> CssPropertyWithConditionsVec {
        alert
            .container_style
            .clone()
            .into_option()
            .unwrap_or_else(|| build_alert_style(alert.kind))
    }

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
    // Helpers
    // ------------------------------------------------------------------

    const ALL_KINDS: [AlertKind; 4] = [
        AlertKind::Info,
        AlertKind::Success,
        AlertKind::Warning,
        AlertKind::Danger,
    ];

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

    /// The `background-color` of a style vec (first background layer only).
    fn background_color(style: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        style.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::BackgroundContent(v) => match v.get_property()?.as_ref().first()? {
                StyleBackgroundContent::Color(c) => Some(*c),
                _ => None,
            },
            _ => None,
        })
    }

    /// Every `border-*-color` in a style vec, in declaration order.
    fn border_colors(style: &CssPropertyWithConditionsVec) -> Vec<ColorU> {
        style
            .as_ref()
            .iter()
            .filter_map(|p| match &p.property {
                CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
                CssProperty::BorderBottomColor(v) => v.get_property().map(|c| c.inner),
                CssProperty::BorderLeftColor(v) => v.get_property().map(|c| c.inner),
                CssProperty::BorderRightColor(v) => v.get_property().map(|c| c.inner),
                _ => None,
            })
            .collect()
    }

    /// The `color` (text colour) of a style vec.
    fn text_color(style: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        style.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        })
    }

    /// The *kind* of every declared property, in order (ignores the values).
    fn property_types(
        style: &CssPropertyWithConditionsVec,
    ) -> Vec<core::mem::Discriminant<CssProperty>> {
        style
            .as_ref()
            .iter()
            .map(|p| core::mem::discriminant(&p.property))
            .collect()
    }

    /// A `RefAny` payload recording every `AlertState` a user `on_dismiss` sees.
    struct DismissLog {
        calls: Vec<bool>,
    }

    extern "C" fn record_dismiss(mut data: RefAny, _: CallbackInfo, state: AlertState) -> Update {
        if let Some(mut log) = data.downcast_mut::<DismissLog>() {
            log.calls.push(state.visible);
        }
        Update::RefreshDom
    }

    extern "C" fn dismiss_do_nothing(_: RefAny, _: CallbackInfo, _: AlertState) -> Update {
        Update::DoNothing
    }

    fn dismiss_cb(f: AlertOnDismissCallbackType) -> AlertOnDismissCallback {
        f.into()
    }

    /// `visible` of an `AlertStateWrapper` payload.
    fn wrapper_visible(data: &mut RefAny) -> bool {
        data.downcast_ref::<AlertStateWrapper>()
            .expect("payload must still be an AlertStateWrapper")
            .inner
            .visible
    }

    /// The `visible` flags recorded by a `DismissLog` payload.
    fn log_calls(data: &mut RefAny) -> Vec<bool> {
        data.downcast_ref::<DismissLog>()
            .expect("payload must still be a DismissLog")
            .calls
            .clone()
    }

    /// A `DomLayoutResult` with an *empty* layout tree: the dismiss handler only
    /// walks `styled_dom.node_hierarchy`, so no real layout (and no font) is needed.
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

    /// The flattened DOM of a dismissible alert: `container(0)`, `message(1)`,
    /// `close(2)` — i.e. exactly the hierarchy `default_on_alert_dismiss` walks
    /// (hit node -> parent).
    fn dismissible_styled_dom() -> StyledDom {
        let alert = Alert::create(AzString::from("msg")).with_dismissible(true);
        let styled = StyledDom::create_from_dom(alert.dom());
        assert_eq!(
            styled.node_hierarchy.as_ref().len(),
            5,
            "fixture must flatten to container / message <p> + text / close <p> + text"
        );
        styled
    }

    /// Invokes `default_on_alert_dismiss` against a `LayoutWindow` holding
    /// `styled` (or nothing at all, when `styled` is `None`), with `hit` as the
    /// hit node. Returns the `Update` plus every recorded `CallbackChange`.
    fn run_dismiss(
        styled: Option<StyledDom>,
        hit: usize,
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
            DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(hit))),
            },
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let update = default_on_alert_dismiss(data, info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (update, recorded)
    }

    /// Every `display` write recorded in the change log, as `(node index, display)`.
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

    // ------------------------------------------------------------------
    // AlertKind::colors  (getter)
    // ------------------------------------------------------------------

    #[test]
    fn kind_colors_are_the_documented_bootstrap_palette() {
        let expect = |(r, g, b): (u8, u8, u8)| ColorU { r, g, b, a: 255 };

        assert_eq!(
            AlertKind::Info.colors(),
            (
                expect((207, 244, 252)), // #cff4fc
                expect((182, 239, 251)), // #b6effb
                expect((5, 81, 96)),     // #055160
            )
        );
        assert_eq!(
            AlertKind::Success.colors(),
            (
                expect((209, 231, 221)), // #d1e7dd
                expect((186, 219, 204)), // #badbcc
                expect((15, 81, 50)),    // #0f5132
            )
        );
        assert_eq!(
            AlertKind::Warning.colors(),
            (
                expect((255, 243, 205)), // #fff3cd
                expect((255, 236, 181)), // #ffecb5
                expect((102, 77, 3)),    // #664d03
            )
        );
        assert_eq!(
            AlertKind::Danger.colors(),
            (
                expect((248, 215, 218)), // #f8d7da
                expect((245, 194, 199)), // #f5c2c7
                expect((132, 32, 41)),   // #842029
            )
        );
    }

    #[test]
    fn kind_colors_are_fully_opaque_and_pairwise_distinct() {
        for kind in ALL_KINDS {
            let (bg, border, text) = kind.colors();
            for (name, c) in [("bg", bg), ("border", border), ("text", text)] {
                assert_eq!(c.a, 255, "{kind:?}.{name} must be fully opaque");
            }
            // a coloured banner is only legible if bg != text
            assert_ne!(bg, text, "{kind:?}: background must differ from text");
        }

        for (i, a) in ALL_KINDS.iter().enumerate() {
            for b in &ALL_KINDS[i + 1..] {
                assert_ne!(
                    a.colors(),
                    b.colors(),
                    "{a:?} and {b:?} must be visually distinguishable"
                );
            }
        }
    }

    #[test]
    fn kind_colors_default_is_info_and_call_is_pure() {
        assert_eq!(AlertKind::default(), AlertKind::Info);
        assert_eq!(AlertKind::default().colors(), AlertKind::Info.colors());

        // repeated calls on the same (Copy) receiver must be stable
        let k = AlertKind::Danger;
        assert_eq!(k.colors(), k.colors());
        assert_eq!(k.colors(), k.colors());
    }

    #[test]
    fn kind_colors_is_const_evaluable() {
        const INFO: (ColorU, ColorU, ColorU) = AlertKind::Info.colors();
        assert_eq!(
            INFO.0,
            ColorU {
                r: 207,
                g: 244,
                b: 252,
                a: 255
            }
        );
    }

    // ------------------------------------------------------------------
    // AlertKind::class_name  (getter)
    // ------------------------------------------------------------------

    #[test]
    fn class_name_exact_values_and_shape() {
        assert_eq!(AlertKind::Info.class_name(), "__azul-alert-info");
        assert_eq!(AlertKind::Success.class_name(), "__azul-alert-success");
        assert_eq!(AlertKind::Warning.class_name(), "__azul-alert-warning");
        assert_eq!(AlertKind::Danger.class_name(), "__azul-alert-danger");

        for kind in ALL_KINDS {
            let name = kind.class_name();
            assert!(
                name.starts_with("__azul-alert-"),
                "{kind:?} -> {name:?} must keep the widget prefix"
            );
            assert!(
                !name.contains(char::is_whitespace),
                "{name:?} must be a single CSS class token"
            );
            assert!(name.is_ascii(), "{name:?} must stay ASCII");
            // stable across calls, and equal for equal kinds
            assert_eq!(name, kind.class_name());
        }
    }

    #[test]
    fn class_name_is_unique_per_kind() {
        let mut names: Vec<&str> = ALL_KINDS.iter().map(|k| k.class_name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 4, "every kind needs its own class name");
    }

    #[test]
    fn class_name_is_const_evaluable() {
        const DANGER: &str = AlertKind::Danger.class_name();
        assert_eq!(DANGER, "__azul-alert-danger");
    }

    // ------------------------------------------------------------------
    // build_alert_style
    // ------------------------------------------------------------------

    #[test]
    fn build_alert_style_declares_the_same_properties_for_every_kind() {
        let info = property_types(&build_alert_style(AlertKind::Info));
        assert!(!info.is_empty(), "the container style must not be empty");

        for kind in ALL_KINDS {
            let style = build_alert_style(kind);
            assert_eq!(
                property_types(&style),
                info,
                "{kind:?} must declare the same properties, in the same order, as Info"
            );
            // the style is unconditional: nothing is gated behind :hover/@media/...
            for p in style.as_ref() {
                assert!(
                    p.apply_if.as_ref().is_empty(),
                    "{kind:?}: {:?} must be unconditional",
                    p.property
                );
            }
        }
    }

    #[test]
    fn build_alert_style_declares_no_property_twice() {
        // a duplicated property would silently shadow the earlier declaration
        for kind in ALL_KINDS {
            let types = property_types(&build_alert_style(kind));
            for (i, a) in types.iter().enumerate() {
                for b in &types[i + 1..] {
                    assert_ne!(
                        a, b,
                        "{kind:?}: the container style declares the same property twice"
                    );
                }
            }
        }
    }

    #[test]
    fn build_alert_style_colors_track_the_kind_palette() {
        for kind in ALL_KINDS {
            let style = build_alert_style(kind);
            let (bg, border, text) = kind.colors();

            assert_eq!(background_color(&style), Some(bg), "{kind:?}: background");
            assert_eq!(text_color(&style), Some(text), "{kind:?}: text colour");

            let borders = border_colors(&style);
            assert_eq!(
                borders.len(),
                4,
                "{kind:?}: all four edges must be coloured"
            );
            assert!(
                borders.iter().all(|c| *c == border),
                "{kind:?}: every edge must use the kind's border colour, got {borders:?}"
            );
        }
    }

    #[test]
    fn build_alert_style_geometry_is_kind_independent() {
        // Everything that is *not* a colour must be identical for all kinds.
        let expected = [
            CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
            CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
                LayoutFlexDirection::Row,
            )),
            CssPropertyWithConditions::simple(CssProperty::const_align_items(
                LayoutAlignItems::Start,
            )),
            CssPropertyWithConditions::simple(CssProperty::const_padding_top(
                LayoutPaddingTop::const_px(12),
            )),
            CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
                LayoutBorderTopWidth::const_px(1),
            )),
            CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
                StyleBorderTopLeftRadius::const_px(6),
            )),
            CssPropertyWithConditions::simple(CssProperty::const_font_size(
                StyleFontSize::const_px(14),
            )),
        ];

        for kind in ALL_KINDS {
            let style = build_alert_style(kind);
            for want in &expected {
                assert!(
                    style.as_ref().contains(want),
                    "{kind:?}: missing {:?}",
                    want.property
                );
            }
        }
    }

    #[test]
    fn build_alert_style_differs_only_in_the_colours() {
        let info = build_alert_style(AlertKind::Info);
        for kind in [AlertKind::Success, AlertKind::Warning, AlertKind::Danger] {
            let other = build_alert_style(kind);
            let differing: Vec<_> = info
                .as_ref()
                .iter()
                .zip(other.as_ref().iter())
                .filter(|(a, b)| a != b)
                .map(|(a, _)| core::mem::discriminant(&a.property))
                .collect();

            // background + 4 border colours + text colour = 6 kind-dependent props
            assert_eq!(
                differing.len(),
                6,
                "{kind:?}: only bg + 4 border colours + text colour may depend on the kind"
            );
        }
    }

    // ------------------------------------------------------------------
    // Alert::create / with_kind / Default
    // ------------------------------------------------------------------

    #[test]
    fn create_is_an_info_alert_with_no_close_button() {
        let alert = Alert::create(AzString::from("hello"));

        assert_eq!(alert.message.as_str(), "hello");
        assert_eq!(alert.kind, AlertKind::Info);
        assert!(!alert.dismissible, "a fresh alert has no close button");
        assert!(alert.alert_state.inner.visible, "a fresh alert is visible");
        assert!(alert.alert_state.on_dismiss.is_none());
        assert_eq!(resolved_style(&alert), build_alert_style(AlertKind::Info));
    }

    #[test]
    fn create_with_empty_message_equals_default_and_is_value_comparable() {
        assert_eq!(Alert::create(AzString::from("")), Alert::default());
        // equality is structural, not pointer-based
        assert_eq!(
            Alert::create(AzString::from("a")),
            Alert::create(AzString::from("a"))
        );
        assert_ne!(
            Alert::create(AzString::from("a")),
            Alert::create(AzString::from("b"))
        );
        assert_ne!(
            Alert::create(AzString::from("a")),
            Alert::with_kind(AzString::from("a"), AlertKind::Danger)
        );
    }

    #[test]
    fn create_survives_extreme_messages_and_round_trips_them_into_the_dom() {
        let long = "ab".repeat(50_000);
        let cases: Vec<AzString> = alloc::vec![
            AzString::from(""),
            AzString::from(" "),
            AzString::from("a\0b"),             // interior NUL
            AzString::from("line\nbreak\ttab"), // control chars
            AzString::from("👨‍👩‍👧‍👦 e\u{0301}\u{0327} مرحبا שלום 🇩🇪"), // ZWJ + combining + RTL
            AzString::from("\u{feff}\u{202e}rtl-override"), // BOM + bidi override
            AzString::from("×"),                // same glyph as the close button
            AzString::from(long.as_str()),      // 100k chars
        ];

        for message in cases {
            let alert = Alert::create(message.clone());
            assert_eq!(alert.message.as_str(), message.as_str());

            // the message must survive the trip through the DOM as the input rule reads it
            // (the NUL is U+FFFD there, as in every text; nothing else changes)
            let dom = alert.dom();
            let msg_node = &dom.children.as_ref()[0];
            assert_eq!(
                text_of(msg_node),
                Some(&*azul_css::input_chars::normalize_input_text(message.as_str()))
            );
        }
    }

    #[test]
    fn with_kind_stores_both_args_for_every_kind() {
        for kind in ALL_KINDS {
            let alert = Alert::with_kind(AzString::from("m"), kind);

            assert_eq!(alert.kind, kind);
            assert_eq!(alert.message.as_str(), "m");
            assert!(!alert.dismissible);
            assert!(alert.alert_state.on_dismiss.is_none());
            assert!(alert.alert_state.inner.visible);
            assert_eq!(
                resolved_style(&alert),
                build_alert_style(kind),
                "{kind:?}: the container style must match the kind it was built with"
            );
        }
    }

    // ------------------------------------------------------------------
    // set_kind / with_alert_kind
    // ------------------------------------------------------------------

    #[test]
    fn set_kind_recomputes_the_style_and_is_idempotent() {
        let mut alert = Alert::create(AzString::from("m"));

        for kind in ALL_KINDS {
            alert.set_kind(kind);
            assert_eq!(alert.kind, kind);
            assert_eq!(resolved_style(&alert), build_alert_style(kind));

            // applying the same kind twice must not append/duplicate anything
            let before = resolved_style(&alert);
            alert.set_kind(kind);
            assert_eq!(
                resolved_style(&alert),
                before,
                "{kind:?}: set_kind must be idempotent"
            );
        }

        // a full cycle back to the original kind restores the original alert
        let original = Alert::create(AzString::from("m"));
        let mut cycled = original.clone();
        for kind in ALL_KINDS {
            cycled.set_kind(kind);
        }
        cycled.set_kind(AlertKind::Info);
        assert_eq!(cycled, original, "kind cycling must not accumulate state");
    }

    #[test]
    fn set_kind_leaves_message_dismissible_and_callback_alone() {
        let log = RefAny::new(DismissLog { calls: Vec::new() });
        let mut alert = Alert::create(AzString::from("keep me"));
        alert.set_on_dismiss(log, dismiss_cb(dismiss_do_nothing));
        alert.alert_state.inner.visible = false;

        alert.set_kind(AlertKind::Warning);

        assert_eq!(alert.message.as_str(), "keep me");
        assert!(
            alert.dismissible,
            "set_kind must not clear the close button"
        );
        assert!(
            alert.alert_state.on_dismiss.is_some(),
            "set_kind must not drop the callback"
        );
        assert!(
            !alert.alert_state.inner.visible,
            "set_kind must not resurrect a dismissed alert"
        );
    }

    #[test]
    fn with_alert_kind_matches_set_kind_and_last_write_wins() {
        for kind in ALL_KINDS {
            let built = Alert::create(AzString::from("m")).with_alert_kind(kind);
            let mut mutated = Alert::create(AzString::from("m"));
            mutated.set_kind(kind);
            assert_eq!(built, mutated, "{kind:?}: builder and setter must agree");
        }

        let alert = Alert::create(AzString::from("m"))
            .with_alert_kind(AlertKind::Danger)
            .with_alert_kind(AlertKind::Success);
        assert_eq!(alert.kind, AlertKind::Success);
        assert_eq!(
            resolved_style(&alert),
            build_alert_style(AlertKind::Success)
        );
    }

    // ------------------------------------------------------------------
    // set_dismissible / with_dismissible
    // ------------------------------------------------------------------

    #[test]
    fn set_dismissible_last_write_wins_and_touches_nothing_else() {
        let mut alert = Alert::with_kind(AzString::from("m"), AlertKind::Warning);
        let style_before = resolved_style(&alert);

        for flag in [true, true, false, true, false, false] {
            alert.set_dismissible(flag);
            assert_eq!(alert.dismissible, flag);
        }

        assert_eq!(alert.kind, AlertKind::Warning);
        assert_eq!(alert.message.as_str(), "m");
        assert_eq!(
            resolved_style(&alert),
            style_before,
            "toggling must not restyle"
        );
        assert!(
            alert.alert_state.on_dismiss.is_none(),
            "toggling must not invent a callback"
        );
    }

    #[test]
    fn with_dismissible_toggle_sequence_ends_on_the_last_value() {
        assert!(Alert::default().with_dismissible(true).dismissible);
        assert!(!Alert::default().with_dismissible(false).dismissible);
        assert!(
            !Alert::default()
                .with_dismissible(true)
                .with_dismissible(false)
                .dismissible
        );
        assert!(
            Alert::default()
                .with_dismissible(false)
                .with_dismissible(true)
                .dismissible
        );
        // builder == setter
        let mut mutated = Alert::default();
        mutated.set_dismissible(true);
        assert_eq!(Alert::default().with_dismissible(true), mutated);
    }

    // ------------------------------------------------------------------
    // set_on_dismiss / with_on_dismiss
    // ------------------------------------------------------------------

    #[test]
    fn set_on_dismiss_implies_dismissible() {
        let mut alert = Alert::create(AzString::from("m"));
        assert!(!alert.dismissible);

        alert.set_on_dismiss(RefAny::new(1u8), dismiss_cb(dismiss_do_nothing));

        assert!(
            alert.dismissible,
            "a dismiss callback must render a close button"
        );
        assert!(alert.alert_state.on_dismiss.is_some());
        assert!(
            alert.alert_state.inner.visible,
            "wiring a callback must not hide the alert"
        );
    }

    #[test]
    fn set_on_dismiss_replaces_rather_than_appends() {
        let mut alert = Alert::create(AzString::from("m"));

        alert.set_on_dismiss(RefAny::new(1u8), dismiss_cb(dismiss_do_nothing));
        let first = alert
            .alert_state
            .on_dismiss
            .as_ref()
            .expect("first callback")
            .refany
            .get_type_id();
        assert_eq!(first, RefAny::new(1u8).get_type_id());

        // a second call must *replace* the payload + function, not stack another one
        alert.set_on_dismiss(RefAny::new(9i64), dismiss_cb(record_dismiss));
        let second = alert
            .alert_state
            .on_dismiss
            .as_ref()
            .expect("second callback");
        assert_eq!(second.refany.get_type_id(), RefAny::new(9i64).get_type_id());
        assert_eq!(second.callback, dismiss_cb(record_dismiss));
        assert_ne!(second.callback, dismiss_cb(dismiss_do_nothing));
    }

    #[test]
    fn with_on_dismiss_keeps_message_and_kind() {
        let alert = Alert::with_kind(AzString::from("boom"), AlertKind::Danger)
            .with_on_dismiss(RefAny::new(0u8), dismiss_cb(dismiss_do_nothing));

        assert_eq!(alert.message.as_str(), "boom");
        assert_eq!(alert.kind, AlertKind::Danger);
        assert_eq!(resolved_style(&alert), build_alert_style(AlertKind::Danger));
        assert!(alert.dismissible);
        assert!(alert.alert_state.on_dismiss.is_some());
    }

    #[test]
    fn set_dismissible_false_after_set_on_dismiss_silently_drops_the_close_button() {
        // Footgun, pinned as the *current* behaviour: `set_on_dismiss` implies
        // `dismissible = true`, but a later `set_dismissible(false)` wins and the
        // wired-up callback becomes unreachable (no close button is rendered).
        let mut alert = Alert::create(AzString::from("m"));
        alert.set_on_dismiss(RefAny::new(0u8), dismiss_cb(record_dismiss));
        alert.set_dismissible(false);

        assert!(
            alert.alert_state.on_dismiss.is_some(),
            "the callback is still stored"
        );
        let dom = alert.dom();
        assert_eq!(
            dom.children.as_ref().len(),
            1,
            "no close button is rendered, so the callback can never fire"
        );
    }

    // ------------------------------------------------------------------
    // swap_with_default
    // ------------------------------------------------------------------

    #[test]
    fn swap_with_default_returns_the_original_and_resets_self() {
        let mut alert =
            Alert::with_kind(AzString::from("payload"), AlertKind::Danger).with_dismissible(true);
        let snapshot = alert.clone();

        let returned = alert.swap_with_default();

        assert_eq!(returned, snapshot, "the original must come back untouched");
        assert_eq!(
            alert,
            Alert::default(),
            "self must be reset to a default alert"
        );
        assert_eq!(alert.message.as_str(), "");
        assert_eq!(alert.kind, AlertKind::Info);
        assert!(!alert.dismissible);
        assert!(alert.alert_state.on_dismiss.is_none());
        assert!(alert.alert_state.inner.visible);
    }

    #[test]
    fn swap_with_default_is_stable_when_repeated() {
        let mut alert = Alert::default();
        for _ in 0..3 {
            let returned = alert.swap_with_default();
            assert_eq!(returned, Alert::default());
            assert_eq!(alert, Alert::default());
        }
    }

    #[test]
    fn swap_with_default_moves_the_callback_out_of_self() {
        let mut alert = Alert::create(AzString::from("m"))
            .with_on_dismiss(RefAny::new(7u32), dismiss_cb(record_dismiss));

        let returned = alert.swap_with_default();

        assert!(
            returned.alert_state.on_dismiss.is_some(),
            "the callback moves out"
        );
        assert!(
            alert.alert_state.on_dismiss.is_none(),
            "the reset alert must not keep a reference to the old callback"
        );
        assert!(!alert.dismissible);
    }

    // ------------------------------------------------------------------
    // Alert::dom
    // ------------------------------------------------------------------

    #[test]
    fn dom_of_a_plain_alert_is_a_container_with_one_message_child() {
        let alert = Alert::create(AzString::from("hi"));
        let style = resolved_style(&alert);
        let dom = alert.dom();

        assert!(dom.root.has_class("__azul-native-alert"));
        assert!(
            dom.root.get_callbacks().as_ref().is_empty(),
            "a non-dismissible alert must carry no live callback"
        );
        assert_eq!(
            crate::widgets::themes::theme_blocks::checks::live_inline(&dom).len(),
            style.len() + build_alert_dark_twins(AlertKind::Info).len(),
            "every container property - and each colour's dark twin - must reach the node's \
             inline style"
        );

        let children = dom.children.as_ref();
        assert_eq!(children.len(), 1, "no close button without `dismissible`");
        assert!(children[0].root.has_class("__azul-native-alert-message"));
        assert_eq!(text_of(&children[0]), Some("hi"));
        assert!(children[0].root.get_callbacks().as_ref().is_empty());
        assert!(children[0].root.get_tab_index().is_none());
    }

    #[test]
    fn dom_of_a_dismissible_alert_appends_a_focusable_close_button() {
        let dom = Alert::create(AzString::from("hi"))
            .with_dismissible(true)
            .dom();

        let children = dom.children.as_ref();
        assert_eq!(children.len(), 2, "[message, close]");

        let close = &children[1];
        assert!(close.root.has_class("__azul-native-alert-close"));
        assert_eq!(
            text_of(close),
            Some("\u{00D7}"),
            "the close glyph is U+00D7 MULTIPLICATION SIGN"
        );
        assert!(
            matches!(close.root.get_tab_index(), Some(TabIndex::Auto)),
            "the close button must be keyboard-reachable"
        );

        let callbacks = close.root.get_callbacks();
        assert_eq!(callbacks.as_ref().len(), 1, "exactly one dismiss handler");
        let cb = &callbacks.as_ref()[0];
        assert!(matches!(
            &cb.event,
            EventFilter::Hover(HoverEventFilter::Click)
        ));
        assert_eq!(cb.callback.cb, default_on_alert_dismiss as usize);
        assert!(matches!(&cb.callback.ctx, OptionRefAny::None));
    }

    #[test]
    fn dom_hands_the_alert_state_to_the_close_button() {
        let alert = Alert::create(AzString::from("hi"))
            .with_on_dismiss(RefAny::new(0u8), dismiss_cb(record_dismiss));
        let dom = alert.dom();

        let close = &dom.children.as_ref()[1];
        let mut payload = close.root.get_callbacks().as_ref()[0].refany.clone();

        assert!(
            wrapper_visible(&mut payload),
            "the close button must receive a live, visible AlertStateWrapper"
        );
        assert!(
            payload
                .downcast_ref::<AlertStateWrapper>()
                .expect("AlertStateWrapper")
                .on_dismiss
                .is_some(),
            "the user callback must travel with the state"
        );
    }

    /// Flat index of the close button in `dismissible_styled_dom`: the tree is
    /// `0 container / 1 message <p> / 2 message text / 3 close <p> / 4 close text`
    /// in depth-first pre-order, and the callback sits on the `<p>`.
    const CLOSE_NODE: usize = 3;

    #[test]
    fn dom_is_stable_across_kinds_and_only_the_container_style_changes() {
        for kind in ALL_KINDS {
            let dom = Alert::with_kind(AzString::from("m"), kind)
                .with_dismissible(true)
                .dom();
            assert!(dom.root.has_class("__azul-native-alert"));
            let sign = usize::from(kind != AlertKind::Info);
            assert_eq!(dom.children.as_ref().len(), 2 + sign, "[sign of the kind, message, close]");

            // NOTE: `AlertKind::class_name()` is *not* applied to the DOM - the
            // container only ever carries the generic container class.
            assert!(
                !dom.root.has_class(kind.class_name()),
                "current behaviour: the kind class is not emitted"
            );
        }
    }

    #[test]
    fn dom_gives_every_kind_colour_a_dark_twin_and_keeps_the_light_face() {
        for kind in ALL_KINDS {
            let dom = Alert::with_kind(AzString::from("m"), kind).dom();
            let (bg, border, text) = kind.dark_colors();
            let dark = crate::widgets::theme_probe::dark(&dom);
            assert_eq!(
                dark.len(),
                6,
                "{kind:?}: 4 border edges + text + background, got {dark:?}"
            );
            assert!(
                dark.contains(&CssProperty::const_text_color(StyleTextColor {
                    inner: text
                })),
                "{kind:?}: the dark ink"
            );
            assert!(
                dark.contains(&CssProperty::const_border_top_color(
                    StyleBorderTopColor { inner: border }
                )),
                "{kind:?}: the dark border"
            );
            assert!(
                dark.iter().any(|p| matches!(
                    p,
                    CssProperty::BackgroundContent(v)
                        if v.get_property().and_then(|b| b.as_ref().first().cloned())
                            == Some(StyleBackgroundContent::Color(bg))
                )),
                "{kind:?}: the dark surface"
            );
            // Light values never move: the unconditional half IS the kind's style.
            assert_eq!(
                crate::widgets::theme_probe::unconditional(&dom),
                build_alert_style(kind)
                    .as_ref()
                    .iter()
                    .map(|p| p.property.clone())
                    .collect::<Vec<_>>(),
                "{kind:?}: the light face moved"
            );
        }

        // A caller's own style owns every property: nothing is appended to it.
        let own = Alert::create(AzString::from("m"))
            .with_container_style(CssPropertyWithConditionsVec::from_vec(alloc::vec![]))
            .dom();
        assert_eq!(crate::widgets::themes::theme_blocks::checks::live_inline(&own).len(), 0);
    }

    // ------------------------------------------------------------------
    // default_on_alert_dismiss
    // ------------------------------------------------------------------

    #[test]
    fn dismiss_hides_the_container_and_flips_visible() {
        let mut data = RefAny::new(AlertStateWrapper::default());

        // CLOSE_NODE == the close button <p>, its parent (node 0) is the container
        let (update, changes) =
            run_dismiss(Some(dismissible_styled_dom()), CLOSE_NODE, data.clone());

        assert_eq!(update, Update::DoNothing, "no user callback -> DoNothing");
        assert_eq!(
            display_writes(&changes),
            alloc::vec![(0usize, LayoutDisplay::None)],
            "the *container* (not the close button) must be hidden"
        );
        assert!(!wrapper_visible(&mut data), "state must flip to hidden");
    }

    #[test]
    fn dismiss_invokes_the_user_callback_with_the_already_flipped_state() {
        let mut log = RefAny::new(DismissLog { calls: Vec::new() });
        let mut data = RefAny::new(AlertStateWrapper {
            inner: AlertState { visible: true },
            on_dismiss: Some(AlertOnDismiss {
                callback: dismiss_cb(record_dismiss),
                refany: log.clone(),
            })
            .into(),
        });

        let (update, changes) =
            run_dismiss(Some(dismissible_styled_dom()), CLOSE_NODE, data.clone());

        assert_eq!(
            update,
            Update::RefreshDom,
            "the user callback's Update is returned"
        );
        assert_eq!(
            log_calls(&mut log),
            alloc::vec![false],
            "the callback must see `visible == false` (already dismissed)"
        );
        assert!(!wrapper_visible(&mut data));
        assert_eq!(
            display_writes(&changes),
            alloc::vec![(0usize, LayoutDisplay::None)],
            "the container is hidden even after a user callback ran"
        );
    }

    #[test]
    fn dismiss_twice_is_idempotent() {
        let mut log = RefAny::new(DismissLog { calls: Vec::new() });
        let mut data = RefAny::new(AlertStateWrapper {
            inner: AlertState { visible: true },
            on_dismiss: Some(AlertOnDismiss {
                callback: dismiss_cb(record_dismiss),
                refany: log.clone(),
            })
            .into(),
        });

        for _ in 0..2 {
            let (update, changes) =
                run_dismiss(Some(dismissible_styled_dom()), CLOSE_NODE, data.clone());
            assert_eq!(update, Update::RefreshDom);
            assert_eq!(
                display_writes(&changes),
                alloc::vec![(0usize, LayoutDisplay::None)]
            );
        }

        assert!(
            !wrapper_visible(&mut data),
            "a second dismiss must not un-hide"
        );
        assert_eq!(
            log_calls(&mut log),
            alloc::vec![false, false],
            "each click fires the callback exactly once, always with visible == false"
        );
    }

    #[test]
    fn dismiss_on_a_root_hit_node_is_a_noop() {
        // node 0 has no parent -> there is no container to hide
        let mut data = RefAny::new(AlertStateWrapper::default());

        let (update, changes) = run_dismiss(Some(dismissible_styled_dom()), 0, data.clone());

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "nothing may be restyled without a parent"
        );
        assert!(wrapper_visible(&mut data), "state must not flip");
    }

    #[test]
    fn dismiss_with_a_stale_hit_node_is_a_noop() {
        // node 999 does not exist in the 3-node fixture
        let mut data = RefAny::new(AlertStateWrapper::default());

        let (update, changes) = run_dismiss(Some(dismissible_styled_dom()), 999, data.clone());

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(wrapper_visible(&mut data));
    }

    #[test]
    fn dismiss_without_any_layout_result_is_a_noop() {
        let mut data = RefAny::new(AlertStateWrapper::default());

        let (update, changes) = run_dismiss(None, 2, data.clone());

        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert!(wrapper_visible(&mut data), "state must not flip");
    }

    #[test]
    fn dismiss_with_a_foreign_payload_is_a_noop() {
        // the callback-bearing node carries a RefAny of the *wrong* type
        let data = RefAny::new(0xdead_beef_u64);

        let (update, changes) =
            run_dismiss(Some(dismissible_styled_dom()), CLOSE_NODE, data.clone());

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a foreign payload must not hide the container"
        );
    }

    #[test]
    fn dismiss_end_to_end_through_the_real_dom_payload() {
        // Take the *actual* RefAny the widget wired into its close button and
        // drive the *actual* handler the widget registered against it.
        let alert = Alert::create(AzString::from("bye")).with_dismissible(true);
        let dom = alert.dom();
        let close = &dom.children.as_ref()[1];
        let entry = &close.root.get_callbacks().as_ref()[0];
        assert_eq!(entry.callback.cb, default_on_alert_dismiss as usize);
        let mut payload = entry.refany.clone();

        let styled = StyledDom::create_from_dom(dom);
        let (update, changes) = run_dismiss(Some(styled), CLOSE_NODE, payload.clone());

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            display_writes(&changes),
            alloc::vec![(0usize, LayoutDisplay::None)]
        );
        assert!(
            !wrapper_visible(&mut payload),
            "the state living in the DOM must be flipped to hidden"
        );
    }
}

/// The theme option: which look an alert renders in, and what each look is.
#[cfg(test)]
mod theme_tests {
    use azul_css::{
        dynamic_selector::PseudoStateType,
        props::basic::pixel::PixelValue,
    };

    use super::*;
    use crate::widgets::{
        theme_probe,
        themes::{flora, OptionUiTheme, UiTheme},
    };

    const KINDS: [AlertKind; 4] = [
        AlertKind::Info,
        AlertKind::Success,
        AlertKind::Warning,
        AlertKind::Danger,
    ];

    fn alert(kind: AlertKind, theme: UiTheme) -> Dom {
        Alert::with_kind(AzString::from_const_str("Saved"), kind)
            .with_dismissible(true)
            .with_theme(theme)
            .dom()
    }

    fn declarations(node: &Dom) -> Vec<CssPropertyWithConditions> {
        crate::widgets::themes::theme_blocks::checks::live_inline(node).iter()
            .map(|(p, c)| CssPropertyWithConditions {
                property: p.clone(),
                apply_if: c.clone(),
            })
            .collect()
    }

    fn shadow_colour(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::BoxShadowTop(v)
            | CssProperty::BoxShadowRight(v)
            | CssProperty::BoxShadowBottom(v)
            | CssProperty::BoxShadowLeft(v) => v.get_property().map(|s| s.as_ref().color),
            _ => None,
        }
    }

    /// The focus ring's colour, light and dark (a `:focus` shadow or top
    /// border).
    fn focus_ring(node: &Dom) -> (Option<ColorU>, Option<ColorU>) {
        let mut light = None;
        let mut dark = None;
        for d in declarations(node) {
            if !matches!(
                d.pseudo_state_conditions().as_slice(),
                [PseudoStateType::Focus | PseudoStateType::FocusVisible]
            ) {
                continue;
            }
            let colour = shadow_colour(&d.property).or(match &d.property {
                CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
                _ => None,
            });
            if colour.is_none() {
                continue;
            }
            if d.is_dark_twin() {
                dark = colour;
            } else {
                light = colour;
            }
        }
        (light, dark)
    }

    fn last<T>(props: &[CssProperty], f: impl Fn(&CssProperty) -> Option<T>) -> Option<T> {
        props.iter().rev().find_map(f)
    }

    fn bg(p: &CssProperty) -> Option<Vec<StyleBackgroundContent>> {
        match p {
            CssProperty::BackgroundContent(v) => v.get_property().map(|v| v.as_ref().to_vec()),
            _ => None,
        }
    }

    fn ink(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }

    fn top_edge(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }

    fn left_edge(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::BorderLeftColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }

    fn left_width(p: &CssProperty) -> Option<PixelValue> {
        match p {
            CssProperty::BorderLeftWidth(v) => v.get_property().map(|w| w.inner),
            _ => None,
        }
    }

    fn close(dom: &Dom) -> &Dom {
        dom.children
            .as_ref()
            .iter()
            .find(|c| c.root.has_class("__azul-native-alert-close"))
            .expect("a dismissible alert has a close button")
    }

    /// Each kind's flora stone: its tint, its face (the thread by day) and its
    /// glow (the thread at night).
    fn stone(kind: AlertKind) -> (ColorU, ColorU, ColorU) {
        match kind {
            AlertKind::Info => (flora::LIGHT_SOFT, flora::LIGHT_ACC, flora::LIGHT_GLOW),
            AlertKind::Success => (
                ColorU::rgb(0xE1, 0xE6, 0xE1),
                ColorU::rgb(0x44, 0x68, 0x4F),
                ColorU::rgb(0x7F, 0xA9, 0x8C),
            ),
            AlertKind::Warning => (
                ColorU::rgb(0xF1, 0xE6, 0xD6),
                ColorU::rgb(0x8A, 0x5A, 0x1E),
                ColorU::rgb(0xC4, 0x93, 0x5A),
            ),
            AlertKind::Danger => (
                ColorU::rgb(0xEA, 0xE0, 0xDD),
                ColorU::rgb(0x7E, 0x4A, 0x42),
                ColorU::rgb(0xB3, 0x83, 0x7A),
            ),
        }
    }

    #[test]
    fn an_alert_without_a_theme_renders_flat() {
        let plain = Alert::create(AzString::from_const_str("Saved"));
        assert_eq!(plain.theme, OptionUiTheme::None, "no opinion by default");
        assert_eq!(
            declarations(&plain.clone().dom()),
            declarations(&plain.with_theme(UiTheme::Flat).dom())
        );
    }

    #[test]
    fn set_theme_and_with_theme_record_the_same_theme() {
        let mut set = Alert::create(AzString::from_const_str("Saved"));
        set.set_theme(UiTheme::Flora);
        assert_eq!(set.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(
            Alert::create(AzString::from_const_str("Saved")).with_theme(UiTheme::Flora),
            set
        );
    }

    #[test]
    fn a_flat_alerts_close_button_shows_a_focus_ring_by_day_and_night() {
        for kind in KINDS {
            let dom = alert(kind, UiTheme::Flat);
            let (light, dark) = focus_ring(close(&dom));
            assert!(light.is_some(), "{kind:?}: the x takes the keyboard and shows no ring");
            assert!(dark.is_some(), "{kind:?}: the ring has no night twin");
        }
    }

    #[test]
    fn a_flora_alert_is_a_paper_leaf_washed_with_its_kind_and_threaded_in_its_stone() {
        for kind in KINDS {
            let (soft, face, _) = stone(kind);
            let rest = theme_probe::unconditional(&alert(kind, UiTheme::Flora));
            assert_eq!(
                last(&rest, bg),
                Some(vec![StyleBackgroundContent::Color(soft)]),
                "{kind:?}: a pale wash of the stone, never a saturated field"
            );
            assert_eq!(last(&rest, top_edge), Some(flora::LIGHT_BD), "{kind:?}: a hairline");
            assert_eq!(last(&rest, left_edge), Some(face), "{kind:?}: the thread");
            assert_eq!(
                last(&rest, left_width),
                Some(PixelValue::const_px(3)),
                "{kind:?}: the thread is heavier than the hairline"
            );
            assert_eq!(last(&rest, ink), Some(flora::LIGHT_INK), "{kind:?}");
        }
    }

    #[test]
    fn a_flora_alert_at_night_sits_on_the_night_surface_with_a_glowing_thread() {
        for kind in KINDS {
            let (_, _, glow) = stone(kind);
            let dark = theme_probe::dark(&alert(kind, UiTheme::Flora));
            assert_eq!(
                last(&dark, bg),
                Some(vec![StyleBackgroundContent::Color(flora::DARK_SUR)]),
                "{kind:?}: no pastel island at night"
            );
            assert_eq!(last(&dark, top_edge), Some(flora::DARK_BD), "{kind:?}");
            assert_eq!(last(&dark, left_edge), Some(glow), "{kind:?}: the thread glows");
            assert_eq!(last(&dark, ink), Some(flora::DARK_INK), "{kind:?}");
        }
    }

    #[test]
    fn a_flora_alert_lies_on_the_page_with_flora_s_shadow_in_both_modes() {
        let dom = alert(AlertKind::Info, UiTheme::Flora);
        let rest = theme_probe::unconditional(&dom);
        let dark = theme_probe::dark(&dom);
        assert!(last(&rest, shadow_colour).is_some(), "--fl-shadow-1 by day");
        assert!(last(&dark, shadow_colour).is_some(), "and its night value");
    }

    #[test]
    fn a_flora_alerts_close_button_rings_in_flora_s_focus_colour() {
        let dom = alert(AlertKind::Danger, UiTheme::Flora);
        assert_eq!(
            focus_ring(close(&dom)),
            (Some(flora::LIGHT_ACC), Some(flora::DARK_GLOW))
        );
    }

    #[test]
    fn a_flora_alert_keeps_the_close_buttons_behaviour() {
        let dom = alert(AlertKind::Warning, UiTheme::Flora);
        let x = close(&dom);
        assert!(x.root.get_tab_index().is_some());
        assert_eq!(x.root.get_callbacks().as_ref().len(), 1);
        assert!(x
            .root
            .get_accessibility_info()
            .and_then(|a| a.accessibility_name.as_ref().map(crate::engine_words::in_english))
            .is_some_and(|n| n == "Close"));
    }

    #[test]
    fn a_flora_alert_carries_the_flora_theme_marker() {
        let dom = alert(AlertKind::Info, UiTheme::Flora);
        assert!(dom.root.has_class("__azul-native-alert"));
        assert!(dom.root.has_class("__azul-theme-flora"));
    }

    #[test]
    fn a_callers_container_style_wins_over_the_flora_look() {
        let own = Alert::create(AzString::from_const_str("m"))
            .with_container_style(CssPropertyWithConditionsVec::from_vec(alloc::vec![]))
            .with_theme(UiTheme::Flora)
            .dom();
        assert_eq!(crate::widgets::themes::theme_blocks::checks::live_inline(&own).len(), 0);
    }
}

/// Following the app theme (`theme: None`): the DOM carries every widget
/// theme's `@theme(<name>)` block and renders the app theme's; a pinned
/// widget (`with_theme`) ignores the app theme (T2 migration, T1 report
/// section 4).
#[cfg(test)]
mod app_theme_tests {
    use super::*;
    use crate::widgets::themes::{theme_blocks::checks, UiTheme};

    const KINDS: [AlertKind; 4] = [
        AlertKind::Info,
        AlertKind::Success,
        AlertKind::Warning,
        AlertKind::Danger,
    ];

    fn alert(kind: AlertKind) -> Alert {
        Alert::with_kind(azul_css::AzString::from("Something happened"), kind)
            .with_dismissible(true)
    }

    #[test]
    fn an_alert_without_a_theme_follows_the_app_theme() {
        for kind in KINDS {
            checks::assert_follows_the_app_theme(
                &format!("alert {kind:?}"),
                || alert(kind).dom(),
                |t: UiTheme| alert(kind).with_theme(t).dom(),
            );
        }
    }

    /// R5: the banner's row, the message's growth, the close button's
    /// pointer and unselectable glyph are the alert's BASE, declared once
    /// outside every `@theme` block. Every kind, with and without the close
    /// button.
    #[test]
    fn an_alert_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::theme_checks::assert_structure_is_shared;
        for t in checks::BOTH {
            for kind in KINDS {
                for dismissible in [false, true] {
                    let dom = checks::under(t, || {
                        alert(kind).with_dismissible(dismissible).dom()
                    });
                    assert_structure_is_shared(
                        &format!(
                            "alert {kind:?} dismissible={dismissible} built for {}",
                            t.name()
                        ),
                        &dom,
                        &[],
                    );
                }
            }
        }
    }
}
