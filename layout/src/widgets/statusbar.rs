//! Microsoft Office-style status bar widget (the Office-2013-era look look by default).
//!
//! Models the bottom chrome band of an Office document window:
//!
//! ```text
//! StatusBar ─ segments (left)             StatusBarSegment (icon? + label, clickable?)
//!           ─ filler
//!           ─ view switcher               StatusBarViewSwitcher (icon buttons, one active)
//!           ─ zoom cluster                StatusBarZoom (− button, slider, + button, "100%")
//! ```
//!
//! the Office-2013-era look reference (bottom of the window):
//! `PAGE 1 OF 1   0 WORDS   [spellcheck]  ENGLISH (UNITED STATES) …
//!  [read mode] [print layout] [web layout]   − ──────╂────── +  100%`
//!
//! Buttons are not re-implemented: the view-switcher buttons and the zoom
//! −/+ buttons expand to the existing [`super::button::Button`] widget with
//! status-bar part styles injected through `Button`'s public style fields
//! (the same composition rule the ribbon uses). The zoom slider embeds the
//! existing [`super::slider::Slider`] widget, restyled through its public
//! `track_style` / `thumb_style` fields, so dragging it reports values
//! through the regular [`super::slider::SliderOnValueChange`] callback.
//!
//! All visual parts are exposed on [`StatusBarStyle`] (defaults = the Office-2013-era look
//! look, [`StatusBarStyle::office_2013`]); replace any field to re-theme
//! without touching widget code. There is no behavior struct: the status bar
//! has no self-driven chrome interactions - every event is forwarded to the
//! application callbacks.

use azul_core::{
    callbacks::{Update, VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, DomNodeId, DomVec, IdOrClass, IdOrClass::Class, IdOrClassVec},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    refany::RefAny,
};
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions as Cond, CssPropertyWithConditionsVec,
        OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{
            color::ColorU,
            font::{StyleFontFamily, StyleFontFamilyVec},
            *,
        },
        layout::*,
        property::CssProperty as P,
        style::*,
    },
    *,
};
use azul_css::{
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut, system::SystemStyle,
};

use super::{
    button::{Button, ButtonOnClick, ButtonOnClickCallback, OptionButtonOnClick},
    slider::{OptionSliderOnValueChange, Slider, SliderOnValueChange, SliderOnValueChangeCallback},
    themes::{flat, style_kit, OptionUiTheme, UiTheme},
};
use crate::callbacks::CallbackInfo;

// -- Callbacks --

/// Callback signature invoked when a view-switcher button is clicked
/// (receives the view index).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Zero-based index of the clicked status-bar view switcher (for example `0`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type StatusBarOnViewSelectCallbackType = extern "C" fn(RefAny, CallbackInfo, usize) -> Update;
impl_widget_callback!(
    StatusBarOnViewSelect,
    OptionStatusBarOnViewSelect,
    StatusBarOnViewSelectCallback,
    StatusBarOnViewSelectCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        StatusBarOnViewSelectCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: STATUS_BAR_ON_VIEW_SELECT_INVOKER,
    invoker_ty:     AzStatusBarOnViewSelectCallbackInvoker,
    thunk_fn:       az_status_bar_on_view_select_callback_thunk,
    setter_fn:      AzApp_setStatusBarOnViewSelectCallbackInvoker,
    from_handle_fn: AzStatusBarOnViewSelectCallback_createFromHostHandle,
    from_handle_byref_fn: AzStatusBarOnViewSelectCallback_createFromHostHandleByref,
    extra_args:     [ view_index: usize ],
}

// -- Font --

const SYSTEM_UI_STR: AzString = AzString::from_const_str("system:ui");
static SYSTEM_UI_FAMILIES: &[StyleFontFamily] = &[StyleFontFamily::System(SYSTEM_UI_STR)];
const SYSTEM_UI_FAMILY: StyleFontFamilyVec =
    StyleFontFamilyVec::from_const_slice(SYSTEM_UI_FAMILIES);

// -- the Office-2013-era look palette (seeds StatusBarTheme::office_2013) --

static WHITE: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
static TRANSPARENT: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};
/// Office 2013 accent blue (#2B579A): the bar fill.
static W13_BLUE: ColorU = ColorU {
    r: 43,
    g: 87,
    b: 154,
    a: 255,
};
/// Hover fill on bar controls (lighter blue, #3E6DB5).
static W13_BAR_HOVER: ColorU = ColorU {
    r: 62,
    g: 109,
    b: 181,
    a: 255,
};
/// Pressed / active-view fill (darker blue, #1E3E6F).
static W13_BAR_PRESSED: ColorU = ColorU {
    r: 30,
    g: 62,
    b: 111,
    a: 255,
};
/// Zoom slider rail (semi-light blue-gray, #A5BDDE).
static W13_RAIL: ColorU = ColorU {
    r: 165,
    g: 189,
    b: 222,
    a: 255,
};
/// Zoom slider thumb border (#8E9BB3).
static W13_THUMB_BORDER: ColorU = ColorU {
    r: 142,
    g: 155,
    b: 179,
    a: 255,
};

// -- the Office 2010 palette (seeds StatusBarTheme::office_2010) --
//
// Outlook 2010's status bar (Silver): a silver strip under a hairline, dark
// text, the warm yellow hover and orange press of every Office 2010 control.
// Unlike the 2013 accent strip it is page-neutral chrome, so it goes dark
// with the window (Office 2010 Black).

/// The bar (#DDE2E8): the palette value of the strip, which is drawn as a
/// face from [`O10_BAR_TOP`] to [`O10_BAR_BOTTOM`].
static O10_BAR: ColorU = ColorU {
    r: 221,
    g: 226,
    b: 232,
    a: 255,
};
/// The top of the bar's face (#E9EDF1).
static O10_BAR_TOP: ColorU = ColorU {
    r: 233,
    g: 237,
    b: 241,
    a: 255,
};
/// The foot of the bar's face (#CDD3DA).
static O10_BAR_BOTTOM: ColorU = ColorU {
    r: 205,
    g: 211,
    b: 218,
    a: 255,
};
/// The bar's text (#3C4048).
static O10_TEXT: ColorU = ColorU {
    r: 60,
    g: 64,
    b: 72,
    a: 255,
};
/// The zoom rail on the silver bar (#9AA3AF).
static O10_RAIL: ColorU = ColorU {
    r: 154,
    g: 163,
    b: 175,
    a: 255,
};
/// A sync error's glyph on the silver bar (#C42B1C).
static O10_SYNC_ERROR: ColorU = ColorU {
    r: 196,
    g: 43,
    b: 28,
    a: 255,
};
/// A sync error's glyph on the dark bar (#FF8A80).
static O10_SYNC_ERROR_DARK: ColorU = ColorU {
    r: 255,
    g: 138,
    b: 128,
    a: 255,
};

// -- Metrics (the Office-2013-era look, logical px) --

/// Bar height.
const BAR_HEIGHT: isize = 23;
/// Status text size.
const TEXT_PX: isize = 11;
/// A phone's bar and its clickable segments, px: a finger's 48, where the wireframe's 29 px command line comes to at the
/// phone's scale (`PHONE_SCALE`).
const PHONE_BAR_PX: isize = 48;
/// A phone's status text, px: the wireframe's 11 px at the phone's scale.
const PHONE_TEXT_PX: isize = 18;
/// A phone's view-switcher / zoom glyph, px: the wireframe's 15 px at the phone's scale.
const PHONE_ICON_PX: isize = 24;
/// View-switcher / zoom glyph size.
const ICON_PX: isize = 15;
/// Width of one view-switcher button.
const VIEW_BUTTON_W: isize = 29;
/// Width of the zoom −/+ buttons.
const ZOOM_BUTTON_W: isize = 21;
/// Total width of the zoom slider track.
const ZOOM_TRACK_W: isize = 100;
/// Zoom thumb size (office-2013: a small vertical bar).
const ZOOM_THUMB_W: isize = 6;
const ZOOM_THUMB_H: isize = 11;
/// Width reserved for the "100%" label.
const ZOOM_LABEL_W: isize = 42;

// -- Theme --

// -- Sync status --

/// How the account's mailbox (or any synced store) is doing right now - what
/// Outlook's status bar shows at its right edge: "Connected", "Send/Receive
/// error", "Sending/Receiving...", "Working Offline".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum StatusBarSyncKind {
    /// Up to date and connected.
    #[default]
    Connected,
    /// A sync is running.
    Syncing,
    /// The last sync failed; the label says what (a click opens the error).
    Error,
    /// Working offline without synchronization.
    Offline,
}

impl StatusBarSyncKind {
    /// The glyph for this state (a `Dom::create_icon` name).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Connected => "cloud_done",
            Self::Syncing => "sync",
            Self::Error => "error",
            Self::Offline => "cloud_off",
        }
    }
}

/// The sync-status indicator: a glyph for the state beside its label, a
/// click to open the details (the send/receive errors, the offline toggle).
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct StatusBarSync {
    /// What the indicator says ("Connected", "Send/Receive error").
    pub label: AzString,
    /// Opens the details; without it the indicator is inert text.
    pub on_click: OptionButtonOnClick,
    /// The state, which picks the glyph and its colour.
    pub kind: StatusBarSyncKind,
}

impl StatusBarSync {
    /// An indicator saying `label` in state `kind`, with no click.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `kind` - Kind parameter (`StatusBarSyncKind`, passed as `StatusBarSyncKind`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StatusBarSync` instance ready for configuration or use.
    #[must_use]
    pub fn create(label: AzString, kind: StatusBarSyncKind) -> Self {
        Self {
            label,
            on_click: None.into(),
            kind,
        }
    }

    /// The click that opens the details.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarSync::set_on_click` (`ButtonOnClickCallback` callback wrapper).
    pub fn set_on_click<C: Into<ButtonOnClickCallback>>(
        &mut self,
        data: RefAny,
        on_click: C,
    ) {
        self.on_click = Some(ButtonOnClick {
            refany: data,
            callback: on_click.into(),
        })
        .into();
    }

    /// Builder method for `set_on_click`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarSync::with_on_click` (`ButtonOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `StatusBarSync` with `on click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_click<C: Into<ButtonOnClickCallback>>(
        mut self,
        data: RefAny,
        on_click: C,
    ) -> Self {
        self.set_on_click(data, on_click);
        self
    }
}

impl_option!(
    StatusBarSync,
    OptionStatusBarSync,
    copy = false,
    [Debug, Clone, PartialEq]
);

/// The Office bar's glyph for a sync error: a warm red that reads on the
/// accent blue (the white glyphs around it are the bar's text).
static W13_SYNC_ERROR: ColorU = ColorU {
    r: 255,
    g: 180,
    b: 169,
    a: 255,
};

/// Color palette used by `StatusBarStyle::from_theme` to derive status bar styling (defaults to `StatusBarTheme::office_2013`).
///
/// All fields are plain colors for direct FFI construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct StatusBarTheme {
    /// Bar fill (office-2013: accent blue).
    pub bar_bg: ColorU,
    /// Text and glyph color on the bar.
    pub text: ColorU,
    /// Hover fill on clickable bar controls.
    pub hover_bg: ColorU,
    /// Pressed fill on bar controls.
    pub pressed_bg: ColorU,
    /// Fill of the active view-switcher button.
    pub view_active_bg: ColorU,
    /// Zoom slider rail line.
    pub rail: ColorU,
    /// Zoom slider thumb fill.
    pub thumb: ColorU,
    /// Zoom slider thumb border.
    pub thumb_border: ColorU,
    /// The sync indicator's glyph when the last sync failed
    /// (`StatusBarSyncKind::Error`); every other state's glyph is `text`.
    pub sync_error: ColorU,
}

impl StatusBarTheme {
    /// The the Office-2013-era look palette: #2B579A bar, white text, lighter-blue hovers.
    #[must_use]
    pub const fn office_2013() -> Self {
        Self {
            bar_bg: W13_BLUE,
            text: WHITE,
            hover_bg: W13_BAR_HOVER,
            pressed_bg: W13_BAR_PRESSED,
            view_active_bg: W13_BAR_PRESSED,
            rail: W13_RAIL,
            thumb: WHITE,
            thumb_border: W13_THUMB_BORDER,
            sync_error: W13_SYNC_ERROR,
        }
    }

    /// Returns the default Office 2010 silver palette for the flat theme status bar.
    ///
    /// # Returns
    ///
    /// A new `StatusBarTheme` instance initialized via `office_2010` (for example `StatusBarTheme::office_2010(...)`).
    #[must_use]
    pub const fn office_2010() -> Self {
        Self {
            bar_bg: O10_BAR,
            text: O10_TEXT,
            hover_bg: flat::LIGHT_HB,
            pressed_bg: flat::LIGHT_PT,
            view_active_bg: flat::LIGHT_CHECKED_BOTTOM,
            rail: O10_RAIL,
            thumb: WHITE,
            thumb_border: flat::LIGHT_BD3,
            sync_error: O10_SYNC_ERROR,
        }
    }

    /// Whether this is Office 2010's silver bar (its strip colour): drawn as
    /// page-neutral chrome with Office 2010's faces, each colour with its
    /// dark twin. Any other palette is an accent strip in its own colours.
    #[must_use]
    pub(crate) const fn is_office_2010(&self) -> bool {
        self.bar_bg.r == O10_BAR.r
            && self.bar_bg.g == O10_BAR.g
            && self.bar_bg.b == O10_BAR.b
            && self.bar_bg.a == O10_BAR.a
    }

    /// Builds a `StatusBarTheme` palette from `SystemStyle` accent colors, falling back to Office 2013 values where unreported.
    ///
    /// # Arguments
    ///
    /// * `style` - Style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `StatusBarTheme` instance initialized via `from_system` (for example `StatusBarTheme::from_system(...)`).
    #[must_use]
    pub fn from_system(style: SystemStyle) -> Self {
        let d = Self::office_2013();
        let c = &style.colors;
        let selection = c.selection_background.into_option();
        let inactive_selection = c.selection_background_inactive.into_option();
        let on_accent = c.accent_text.into_option();
        let separator = c.separator.into_option();
        Self {
            bar_bg: c.accent.into_option().unwrap_or(d.bar_bg),
            text: on_accent.unwrap_or(d.text),
            hover_bg: selection.unwrap_or(d.hover_bg),
            pressed_bg: inactive_selection.unwrap_or(d.pressed_bg),
            view_active_bg: inactive_selection.unwrap_or(d.view_active_bg),
            rail: separator.unwrap_or(d.rail),
            thumb: on_accent.unwrap_or(d.thumb),
            thumb_border: separator.unwrap_or(d.thumb_border),
            // No platform reports an "error on accent" colour: the Office one.
            sync_error: d.sync_error,
        }
    }
}

impl Default for StatusBarTheme {
    fn default() -> Self {
        Self::office_2010()
    }
}

// -- Theme -> property-list builders --
//
// Every themed status-bar part is built from `StatusBarTheme` colors by the
// functions below; `StatusBarStyle::office_2013()` is just
// `from_theme(StatusBarTheme::office_2013())`, so there is exactly one source
// of truth for each part's property list.

fn bg_vec(c: ColorU) -> StyleBackgroundContentVec {
    StyleBackgroundContentVec::from_vec(vec![StyleBackgroundContent::Color(c)])
}

fn cond_bg(c: ColorU) -> Cond {
    Cond::simple(P::const_background_content(bg_vec(c)))
}

const fn cond_text_color(c: ColorU) -> Cond {
    Cond::simple(P::const_text_color(StyleTextColor { inner: c }))
}

const fn cond_border_box() -> Cond {
    Cond::simple(P::const_box_sizing(LayoutBoxSizing::BorderBox))
}

/// A row, its content centred on the bar's axis, that the bar never grows.
fn push_row(v: &mut Vec<Cond>) {
    v.push(Cond::simple(P::const_display(LayoutDisplay::Flex)));
    v.push(Cond::simple(P::const_flex_direction(
        LayoutFlexDirection::Row,
    )));
    v.push(Cond::simple(P::const_align_items(LayoutAlignItems::Center)));
    v.push(Cond::simple(P::const_flex_grow(LayoutFlexGrow::const_new(
        0,
    ))));
}

/// [`push_row`] at its own width: the bar's controls - the zoom, the view
/// switcher, their buttons - never shrink.
fn push_row_center(v: &mut Vec<Cond>) {
    push_row(v);
    v.push(Cond::simple(P::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })));
}

/// [`push_row`] for a part that says something - a segment, the sync line:
/// where the bar is too narrow for every part, the texts give way (down to
/// nothing, below their longest word) and the controls at the right end keep
/// their size and their place in the bar. Outlook's bar.
fn push_text_row(v: &mut Vec<Cond>) {
    push_row(v);
    v.push(Cond::simple(P::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(1),
    })));
    v.push(Cond::simple(P::const_min_width(LayoutMinWidth::const_px(0))));
}

/// Transparent, hover-highlighted flat button chassis shared by every
/// clickable status-bar control. The explicit TRANSPARENT border overrides
/// the [`Button`] widget's default frame (the bar's controls are flat).
fn push_flat_button(v: &mut Vec<Cond>, t: &StatusBarTheme) {
    v.push(cond_border_box());
    v.push(Cond::simple(P::const_cursor(StyleCursor::Default)));
    v.push(Cond::simple(P::user_select(StyleUserSelect::None)));
    v.push(cond_bg(TRANSPARENT));
    push_box_border(v, TRANSPARENT);
    // Hover and pressed, light AND dark, built by the theme module so the pair
    // cannot be split: the dark half needs a palette this file cannot see, and
    // a rule written here could only ever name the light colour.
    //
    // The dark twins are the SAME colours, on purpose. The bar is an ACCENT
    // strip in either mode (`theme_bar` paints `bar_bg` with no dark variant;
    // `from_system` reads it from the desktop's accent), and both state fills
    // are shades of that accent — #3E6DB5 and #1E3E6F on the #2B579A bar in
    // the Office look. The theme's neutral `DARK_HT` / `DARK_PT` on a blue bar
    // would be worse than today's light-only rule; see
    // `themes::flat::hover_bg_both` for the rule, and `flat::button_states`
    // for the same call on a Primary button.
    //
    // Office 2010's silver bar is page-neutral instead: its controls take the
    // theme's yellow and orange faces in a gold rim, amber by night.
    if t.is_office_2010() {
        v.extend(flat::hover_face_both());
        v.extend(flat::hover_border_both(
            flat::LIGHT_HOVER_BORDER,
            flat::DARK_HOVER_BORDER,
        ));
        v.extend(flat::active_face_both());
        return;
    }
    v.extend(flat::hover_bg_both(t.hover_bg, t.hover_bg));
    v.extend(flat::active_bg_both(t.pressed_bg, t.pressed_bg));
}

/// A text or glyph colour on the bar: the palette's own on the accent strip
/// (no twin - the strip keeps its colour), and on Office 2010's silver bar
/// with the theme's dark ink after it.
fn push_ink(v: &mut Vec<Cond>, t: &StatusBarTheme, light: ColorU, dark: ColorU) {
    if t.is_office_2010() {
        v.extend(super::themes::decl::themed_ink(light, dark));
    } else {
        v.push(cond_text_color(light));
    }
}

/// A fill on the bar, as [`push_ink`].
fn push_fill(v: &mut Vec<Cond>, t: &StatusBarTheme, light: ColorU, dark: ColorU) {
    if t.is_office_2010() {
        v.extend(super::themes::decl::themed_fill(light, dark));
    } else {
        v.push(cond_bg(light));
    }
}

/// 1px solid border on all four sides in the given color.
fn push_box_border(v: &mut Vec<Cond>, c: ColorU) {
    v.push(Cond::simple(P::const_border_top_width(
        LayoutBorderTopWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_left_width(
        LayoutBorderLeftWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_right_width(
        LayoutBorderRightWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_bottom_width(
        LayoutBorderBottomWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_top_style(
        StyleBorderTopStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_left_style(
        StyleBorderLeftStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_right_style(
        StyleBorderRightStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_bottom_style(
        StyleBorderBottomStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_top_color(
        StyleBorderTopColor { inner: c },
    )));
    v.push(Cond::simple(P::const_border_left_color(
        StyleBorderLeftColor { inner: c },
    )));
    v.push(Cond::simple(P::const_border_right_color(
        StyleBorderRightColor { inner: c },
    )));
    v.push(Cond::simple(P::const_border_bottom_color(
        StyleBorderBottomColor { inner: c },
    )));
}

fn theme_bar(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    v.push(cond_border_box());
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    v.push(Cond::simple(P::const_font_family(SYSTEM_UI_FAMILY)));
    v.push(Cond::simple(P::const_font_size(StyleFontSize::const_px(
        TEXT_PX,
    ))));
    if t.is_office_2010() {
        // The silver strip under its hairline (an inset line: no height).
        v.extend(super::themes::decl::themed_layers(
            vec![super::themes::decl::face(O10_BAR_TOP, O10_BAR_BOTTOM)],
            vec![super::themes::decl::face(flat::DARK_STRIP, flat::DARK_SUR)],
        ));
        v.extend(super::themes::decl::themed_ink(t.text, flat::DARK_INK));
        v.extend(super::themes::decl::themed_inset_shadow(
            1,
            0,
            flat::LIGHT_BD,
            flat::DARK_BD,
        ));
    } else {
        v.push(cond_bg(t.bar_bg));
        v.push(cond_text_color(t.text));
    }
    v.push(Cond::simple(P::const_padding_left(
        LayoutPaddingLeft::const_px(6),
    )));
    v.push(Cond::simple(P::const_padding_right(
        LayoutPaddingRight::const_px(4),
    )));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_segment(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_text_row(&mut v);
    push_flat_button(&mut v, t);
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    v.push(Cond::simple(P::const_padding_left(
        LayoutPaddingLeft::const_px(7),
    )));
    v.push(Cond::simple(P::const_padding_right(
        LayoutPaddingRight::const_px(7),
    )));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_segment_icon(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(
        ICON_PX - 1,
    )))];
    push_ink(&mut v, t, t.text, flat::DARK_INK);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// A segment's text: one line, cut off with an ellipsis where its segment
/// gives way ([`push_text_row`]).
fn theme_segment_label(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![
        Cond::simple(P::const_font_size(StyleFontSize::const_px(TEXT_PX))),
        Cond::simple(P::WhiteSpace(StyleWhiteSpace::Nowrap.into())),
        Cond::simple(P::const_overflow_x(LayoutOverflow::Hidden)),
        Cond::simple(P::const_overflow_y(LayoutOverflow::Hidden)),
        Cond::simple(P::TextOverflow(StyleTextOverflow::Ellipsis.into())),
        Cond::simple(P::const_min_width(LayoutMinWidth::const_px(0))),
    ];
    push_ink(&mut v, t, t.text, flat::DARK_INK);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// The sync indicator's glyph when the sync failed: the segment glyph in the
/// palette's error colour.
fn theme_sync_icon_error(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(
        ICON_PX - 1,
    )))];
    push_ink(&mut v, t, t.sync_error, O10_SYNC_ERROR_DARK);
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_filler(_t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![Cond::simple(P::const_flex_grow(
        LayoutFlexGrow::const_new(1),
    ))])
}

fn theme_views(_t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    v.push(Cond::simple(P::const_margin_right(
        LayoutMarginRight::const_px(6),
    )));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_view_button(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    push_flat_button(&mut v, t);
    v.push(Cond::simple(P::const_justify_content(
        LayoutJustifyContent::Center,
    )));
    v.push(Cond::simple(P::const_width(LayoutWidth::const_px(
        VIEW_BUTTON_W,
    ))));
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    CssPropertyWithConditionsVec::from_vec(v)
}

/// APPENDED to the active view-switcher button.
///
/// `active` is deliberately not the LAST word of the name: a name ending in
/// `button_active` ends, textually, in the name of the pressed-state
/// constructor, and `scripts/check_widget_theme_migration.py` counts such
/// calls in this file.
fn theme_active_view_button(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    if t.is_office_2010() {
        // Office 2010's toggled-on yellow in its rim, the states after it so
        // the face does not shadow them.
        let mut v = flat::checked_face_both().to_vec();
        v.extend(super::themes::decl::themed_border_color(
            flat::LIGHT_CHECKED_BORDER,
            flat::DARK_CHECKED_BORDER,
        ));
        v.extend(flat::hover_face_both());
        v.extend(flat::active_face_both());
        return CssPropertyWithConditionsVec::from_vec(v);
    }
    CssPropertyWithConditionsVec::from_vec(vec![cond_bg(t.view_active_bg)])
}

fn theme_view_icon(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(
        ICON_PX,
    )))];
    push_ink(&mut v, t, t.text, flat::DARK_INK);
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_zoom(_t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_zoom_button(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    push_flat_button(&mut v, t);
    v.push(Cond::simple(P::const_justify_content(
        LayoutJustifyContent::Center,
    )));
    v.push(Cond::simple(P::const_width(LayoutWidth::const_px(
        ZOOM_BUTTON_W,
    ))));
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_zoom_icon(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(
        ICON_PX - 2,
    )))];
    push_ink(&mut v, t, t.text, flat::DARK_INK);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// Positioning context for the rail line, the center tick and the slider.
fn theme_zoom_track_host(_t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![
        cond_border_box(),
        Cond::simple(P::const_position(LayoutPosition::Relative)),
        Cond::simple(P::const_display(LayoutDisplay::Flex)),
        Cond::simple(P::const_flex_direction(LayoutFlexDirection::Row)),
        Cond::simple(P::const_align_items(LayoutAlignItems::Center)),
        Cond::simple(P::const_flex_grow(LayoutFlexGrow::const_new(0))),
        Cond::simple(P::const_width(LayoutWidth::const_px(ZOOM_TRACK_W))),
        Cond::simple(P::const_height(LayoutHeight::const_px(BAR_HEIGHT))),
    ])
}

/// The 1px horizontal rail line behind the slider.
fn theme_zoom_rail(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![
        Cond::simple(P::const_position(LayoutPosition::Absolute)),
        Cond::simple(P::const_left(LayoutLeft::const_px(0))),
        Cond::simple(P::const_top(LayoutTop::const_px(BAR_HEIGHT / 2))),
        Cond::simple(P::const_width(LayoutWidth::const_px(ZOOM_TRACK_W))),
        Cond::simple(P::const_height(LayoutHeight::const_px(1))),
    ];
    push_fill(&mut v, t, t.rail, flat::DARK_BD3);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// The small vertical tick marking the 100% center of the rail.
fn theme_zoom_tick(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![
        Cond::simple(P::const_position(LayoutPosition::Absolute)),
        Cond::simple(P::const_left(LayoutLeft::const_px(ZOOM_TRACK_W / 2))),
        Cond::simple(P::const_top(LayoutTop::const_px(BAR_HEIGHT / 2 - 3))),
        Cond::simple(P::const_width(LayoutWidth::const_px(1))),
        Cond::simple(P::const_height(LayoutHeight::const_px(7))),
    ];
    push_fill(&mut v, t, t.rail, flat::DARK_BD3);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// Injected into the embedded [`Slider`]'s `track_style`: a transparent
/// full-height hit area (the visible rail is drawn by the host).
fn theme_slider_track(_t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![
        cond_border_box(),
        Cond::simple(P::const_display(LayoutDisplay::Flex)),
        Cond::simple(P::const_flex_direction(LayoutFlexDirection::Row)),
        Cond::simple(P::const_align_items(LayoutAlignItems::Center)),
        Cond::simple(P::const_flex_grow(LayoutFlexGrow::const_new(0))),
        Cond::simple(P::const_width(LayoutWidth::const_px(ZOOM_TRACK_W))),
        Cond::simple(P::const_height(LayoutHeight::const_px(BAR_HEIGHT))),
        cond_bg(TRANSPARENT),
        Cond::simple(P::const_cursor(StyleCursor::Default)),
    ])
}

/// Injected into the embedded [`Slider`]'s `thumb_style` (position-independent
/// part; `StatusBar::dom` appends the `margin-left` computed from the zoom
/// percent).
fn theme_slider_thumb(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![
        cond_border_box(),
        Cond::simple(P::const_width(LayoutWidth::const_px(ZOOM_THUMB_W))),
        Cond::simple(P::const_height(LayoutHeight::const_px(ZOOM_THUMB_H))),
        Cond::simple(P::const_flex_grow(LayoutFlexGrow::const_new(0))),
    ];
    push_fill(&mut v, t, t.thumb, flat::DARK_RT);
    v.push(Cond::simple(P::const_border_top_width(
        LayoutBorderTopWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_left_width(
        LayoutBorderLeftWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_right_width(
        LayoutBorderRightWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_bottom_width(
        LayoutBorderBottomWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_top_style(
        StyleBorderTopStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_left_style(
        StyleBorderLeftStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_right_style(
        StyleBorderRightStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_bottom_style(
        StyleBorderBottomStyle {
            inner: BorderStyle::Solid,
        },
    )));
    if t.is_office_2010() {
        v.extend(super::themes::decl::themed_border_color(
            t.thumb_border,
            flat::DARK_BD3,
        ));
        return CssPropertyWithConditionsVec::from_vec(v);
    }
    v.push(Cond::simple(P::const_border_top_color(
        StyleBorderTopColor {
            inner: t.thumb_border,
        },
    )));
    v.push(Cond::simple(P::const_border_left_color(
        StyleBorderLeftColor {
            inner: t.thumb_border,
        },
    )));
    v.push(Cond::simple(P::const_border_right_color(
        StyleBorderRightColor {
            inner: t.thumb_border,
        },
    )));
    v.push(Cond::simple(P::const_border_bottom_color(
        StyleBorderBottomColor {
            inner: t.thumb_border,
        },
    )));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_zoom_label(t: &StatusBarTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    push_flat_button(&mut v, t);
    v.push(Cond::simple(P::const_justify_content(
        LayoutJustifyContent::End,
    )));
    v.push(Cond::simple(P::const_width(LayoutWidth::const_px(
        ZOOM_LABEL_W,
    ))));
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    v.push(Cond::simple(P::const_padding_right(
        LayoutPaddingRight::const_px(6),
    )));
    v.push(Cond::simple(P::const_font_size(StyleFontSize::const_px(
        TEXT_PX,
    ))));
    push_ink(&mut v, t, t.text, flat::DARK_INK);
    CssPropertyWithConditionsVec::from_vec(v)
}

// -- Style --

/// Per-part CSS style overrides for `StatusBar`, defaulting to the Office-2013 look (same override pattern as `super::ribbon::RibbonStyle`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct StatusBarStyle {
    /// The palette this style bundle was derived from. Kept for consumers
    /// deriving matching custom parts.
    pub theme: StatusBarTheme,
    /// Style for the outer horizontal bar (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub bar_style: OptionCssPropertyWithConditionsVec,
    /// Style for each left-hand segment such as page count, word count, or language (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub segment_style: OptionCssPropertyWithConditionsVec,
    /// Icon style inside a segment (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub segment_icon_style: OptionCssPropertyWithConditionsVec,
    /// Text label style inside a segment (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub segment_label_style: OptionCssPropertyWithConditionsVec,
    /// Style for the flexible spacer between left segments and right clusters (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub filler_style: OptionCssPropertyWithConditionsVec,
    /// Style for the view-switcher cluster (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub views_style: OptionCssPropertyWithConditionsVec,
    /// Container style injected into each view-switcher `Button` (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub view_button_style: OptionCssPropertyWithConditionsVec,
    /// Extra style appended to the active view-switcher `Button` (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub view_button_active_style: OptionCssPropertyWithConditionsVec,
    /// Icon style injected into the view-switcher `Button`s (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub view_icon_style: OptionCssPropertyWithConditionsVec,
    /// Style for the zoom cluster (`-`, slider, `+`, and percentage label; `None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_style: OptionCssPropertyWithConditionsVec,
    /// Container style injected into the zoom `-` and `+` `Button`s (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_button_style: OptionCssPropertyWithConditionsVec,
    /// Icon style injected into the zoom `-` and `+` `Button`s (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_icon_style: OptionCssPropertyWithConditionsVec,
    /// Style for the positioning host around the rail, center tick, and embedded slider (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_track_host_style: OptionCssPropertyWithConditionsVec,
    /// Style for the 1 px zoom rail line (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_rail_style: OptionCssPropertyWithConditionsVec,
    /// Style for the center (100%) tick mark on the rail (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_tick_style: OptionCssPropertyWithConditionsVec,
    /// Track style injected into the embedded `Slider` (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub slider_track_style: OptionCssPropertyWithConditionsVec,
    /// Thumb style injected into the embedded `Slider` before `dom()` appends `margin-left` (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub slider_thumb_style: OptionCssPropertyWithConditionsVec,
    /// Style for the zoom percentage label such as `"100%"` (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub zoom_label_style: OptionCssPropertyWithConditionsVec,
    /// Glyph style for the sync indicator in the `StatusBarSyncKind::Error` state (`None` uses the theme default; `Some` with an empty list clears all properties).
    pub sync_icon_error_style: OptionCssPropertyWithConditionsVec,
}

impl StatusBarStyle {
    /// The the Office-2013-era look look (#2B579A bar, white text).
    #[must_use]
    pub const fn office_2013() -> Self {
        Self::from_theme(StatusBarTheme::office_2013())
    }

    /// Returns the default Office 2010 flat-theme `StatusBarStyle` (see `StatusBarTheme::office_2010`).
    ///
    /// # Returns
    ///
    /// A new `StatusBarStyle` instance initialized via `office_2010` (for example `StatusBarStyle::office_2010(...)`).
    #[must_use]
    pub const fn office_2010() -> Self {
        Self::from_theme(StatusBarTheme::office_2010())
    }

    /// Every part style, derived from the OS theme - see
    /// `StatusBarTheme::from_system`. Takes the style by value (FFI
    /// constructor convention).
    ///
    /// # Arguments
    ///
    /// * `style` - Style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `StatusBarStyle` instance initialized via `from_system` (for example `StatusBarStyle::from_system(...)`).
    #[must_use]
    pub fn from_system(style: SystemStyle) -> Self {
        Self::from_theme(StatusBarTheme::from_system(style))
    }

    /// Derives every part style from the given palette. Pair with `StatusBarTheme.from_system` to take the desktop's neutrals and then re-assert an app's own brand colors.
    ///
    /// # Arguments
    ///
    /// * `theme` - Theme parameter (`StatusBarTheme`, passed as `StatusBarTheme`).
    ///
    /// # Returns
    ///
    /// A new `StatusBarStyle` instance initialized via `from_theme` (for example `StatusBarStyle::from_theme(...)`).
    #[must_use]
    pub const fn from_theme(theme: StatusBarTheme) -> Self {
        Self {
            theme,
            bar_style: OptionCssPropertyWithConditionsVec::None,
            segment_style: OptionCssPropertyWithConditionsVec::None,
            segment_icon_style: OptionCssPropertyWithConditionsVec::None,
            segment_label_style: OptionCssPropertyWithConditionsVec::None,
            filler_style: OptionCssPropertyWithConditionsVec::None,
            views_style: OptionCssPropertyWithConditionsVec::None,
            view_button_style: OptionCssPropertyWithConditionsVec::None,
            view_button_active_style: OptionCssPropertyWithConditionsVec::None,
            view_icon_style: OptionCssPropertyWithConditionsVec::None,
            zoom_style: OptionCssPropertyWithConditionsVec::None,
            zoom_button_style: OptionCssPropertyWithConditionsVec::None,
            zoom_icon_style: OptionCssPropertyWithConditionsVec::None,
            zoom_track_host_style: OptionCssPropertyWithConditionsVec::None,
            zoom_rail_style: OptionCssPropertyWithConditionsVec::None,
            zoom_tick_style: OptionCssPropertyWithConditionsVec::None,
            slider_track_style: OptionCssPropertyWithConditionsVec::None,
            slider_thumb_style: OptionCssPropertyWithConditionsVec::None,
            zoom_label_style: OptionCssPropertyWithConditionsVec::None,
            sync_icon_error_style: OptionCssPropertyWithConditionsVec::None,
        }
    }

    /// The `bar_style` this bundle renders with: the caller's override if there is one,
    /// else derived from `theme`.
    #[must_use]
    pub fn resolved_bar_style(&self) -> CssPropertyWithConditionsVec {
        self.bar_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_bar(&self.theme))
    }

    /// The `segment_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_segment_style(&self) -> CssPropertyWithConditionsVec {
        self.segment_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_segment(&self.theme))
    }

    /// The `segment_icon_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_segment_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.segment_icon_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_segment_icon(&self.theme))
    }

    /// The `segment_label_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_segment_label_style(&self) -> CssPropertyWithConditionsVec {
        self.segment_label_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_segment_label(&self.theme))
    }

    /// The `filler_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_filler_style(&self) -> CssPropertyWithConditionsVec {
        self.filler_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_filler(&self.theme))
    }

    /// The `views_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_views_style(&self) -> CssPropertyWithConditionsVec {
        self.views_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_views(&self.theme))
    }

    /// The `view_button_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_view_button_style(&self) -> CssPropertyWithConditionsVec {
        self.view_button_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_view_button(&self.theme))
    }

    /// The `view_button_active_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_view_button_active_style(&self) -> CssPropertyWithConditionsVec {
        self.view_button_active_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_active_view_button(&self.theme))
    }

    /// The `view_icon_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_view_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.view_icon_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_view_icon(&self.theme))
    }

    /// The `zoom_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom(&self.theme))
    }

    /// The `zoom_button_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_button_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_button_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom_button(&self.theme))
    }

    /// The `zoom_icon_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_icon_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom_icon(&self.theme))
    }

    /// The `zoom_track_host_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_track_host_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_track_host_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom_track_host(&self.theme))
    }

    /// The `zoom_rail_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_rail_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_rail_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom_rail(&self.theme))
    }

    /// The `zoom_tick_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_tick_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_tick_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom_tick(&self.theme))
    }

    /// The `slider_track_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_slider_track_style(&self) -> CssPropertyWithConditionsVec {
        self.slider_track_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_slider_track(&self.theme))
    }

    /// The `slider_thumb_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_slider_thumb_style(&self) -> CssPropertyWithConditionsVec {
        self.slider_thumb_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_slider_thumb(&self.theme))
    }

    /// The `zoom_label_style` this bundle renders with: the caller's override if there is one,
    /// else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_zoom_label_style(&self) -> CssPropertyWithConditionsVec {
        self.zoom_label_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_zoom_label(&self.theme))
    }

    /// The `sync_icon_error_style` this bundle renders with: the caller's
    /// override if there is one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_sync_icon_error_style(&self) -> CssPropertyWithConditionsVec {
        self.sync_icon_error_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_sync_icon_error(&self.theme))
    }
}

impl Default for StatusBarStyle {
    fn default() -> Self {
        Self::office_2010()
    }
}

// -- Data model --

/// One left-hand status segment (for example `"Page 1 of 1"`, `"0 words"`, or language).
///
/// Leave `icon` empty for a text-only segment; segments with `on_click` render as flat hover-highlighted buttons, otherwise as static text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct StatusBarSegment {
    /// Optional leading icon name, resolved through the registered icon
    /// provider (e.g. the builtin Material Icons pack: "spellcheck").
    pub icon: AzString,
    /// The segment text.
    pub label: AzString,
    /// Optional click handler.
    pub on_click: OptionButtonOnClick,
    /// Optional `Dom::with_marker` identifier enabling live text updates via `StatusBar::update_segment_label` (ignored for interactive segments).
    pub marker: AzString,
}

impl StatusBarSegment {
    /// Creates a text-only, inert segment.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StatusBarSegment` instance ready for configuration or use.
    #[must_use]
    pub fn new(label: AzString) -> Self {
        Self {
            icon: AzString::from_const_str(""),
            label,
            on_click: None.into(),
            marker: AzString::from_const_str(""),
        }
    }

    /// Builder method: sets the leading icon name.
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.icon = icon;
        self
    }

    /// Assigns a unique marker string enabling live updates via `StatusBar::update_segment_label` (builder method for `marker`).
    #[must_use]
    pub fn with_marker(mut self, marker: AzString) -> Self {
        self.marker = marker;
        self
    }

    /// Sets the click callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarSegment::set_on_click` (`ButtonOnClickCallback` callback wrapper).
    pub fn set_on_click<C: Into<ButtonOnClickCallback>>(
        &mut self,
        data: RefAny,
        on_click: C,
    ) {
        self.on_click = Some(ButtonOnClick {
            refany: data,
            callback: on_click.into(),
        })
        .into();
    }

    /// Builder method: sets the click callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarSegment::with_on_click` (`ButtonOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `StatusBarSegment` with `on click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_click<C: Into<ButtonOnClickCallback>>(
        mut self,
        data: RefAny,
        on_click: C,
    ) -> Self {
        self.set_on_click(data, on_click);
        self
    }
}

impl_option!(
    StatusBarSegment,
    OptionStatusBarSegment,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    StatusBarSegment,
    StatusBarSegmentVec,
    StatusBarSegmentVecDestructor,
    StatusBarSegmentVecDestructorType,
    StatusBarSegmentVecSlice,
    OptionStatusBarSegment
);
impl_vec_clone!(
    StatusBarSegment,
    StatusBarSegmentVec,
    StatusBarSegmentVecDestructor
);
impl_vec_debug!(StatusBarSegment, StatusBarSegmentVec);
impl_vec_mut!(StatusBarSegment, StatusBarSegmentVec);

/// One view-switcher button (office-2013: read mode / print layout / web layout).
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct StatusBarView {
    /// Icon name, resolved through the registered icon provider.
    pub icon: AzString,
}

impl StatusBarView {
    /// Creates a view button with the given icon name.
    #[must_use]
    pub const fn new(icon: AzString) -> Self {
        Self { icon }
    }
}

impl_option!(
    StatusBarView,
    OptionStatusBarView,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    StatusBarView,
    StatusBarViewVec,
    StatusBarViewVecDestructor,
    StatusBarViewVecDestructorType,
    StatusBarViewVecSlice,
    OptionStatusBarView
);
impl_vec_clone!(StatusBarView, StatusBarViewVec, StatusBarViewVecDestructor);
impl_vec_debug!(StatusBarView, StatusBarViewVec);
impl_vec_mut!(StatusBarView, StatusBarViewVec);

/// The view-switcher cluster: a row of icon buttons with one active view.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct StatusBarViewSwitcher {
    /// The view buttons, left to right.
    pub views: StatusBarViewVec,
    /// Index of the active view (highlighted).
    pub active_view: usize,
    /// Optional callback fired when a view is clicked (receives the index).
    pub on_select: OptionStatusBarOnViewSelect,
}

impl StatusBarViewSwitcher {
    /// Creates a view switcher with the given views; view 0 is active.
    ///
    /// # Arguments
    ///
    /// * `views` - Views parameter (`StatusBarViewVec`, passed as `StatusBarViewVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StatusBarViewSwitcher` instance ready for configuration or use.
    #[must_use]
    pub fn new(views: StatusBarViewVec) -> Self {
        Self {
            views,
            active_view: 0,
            on_select: None.into(),
        }
    }

    /// The the Office-2013-era look trio: read mode, print layout (active), web layout.
    ///
    /// # Returns
    ///
    /// A new `StatusBarViewSwitcher` instance initialized via `office_2013` (for example `StatusBarViewSwitcher::office_2013(...)`).
    #[must_use]
    pub fn office_2013() -> Self {
        let views = StatusBarViewVec::from_vec(vec![
            StatusBarView::new(AzString::from_const_str("menu_book")),
            StatusBarView::new(AzString::from_const_str("description")),
            StatusBarView::new(AzString::from_const_str("public")),
        ]);
        Self {
            views,
            active_view: 1,
            on_select: None.into(),
        }
    }

    /// Builder method: sets the active view index.
    #[must_use]
    pub const fn with_active_view(mut self, active_view: usize) -> Self {
        self.active_view = active_view;
        self
    }

    /// Sets the view-select callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_select` - Callback of type `StatusBarOnViewSelectCallback` invoked by `StatusBarViewSwitcher::set_on_select` (`StatusBarOnViewSelectCallback` callback wrapper).
    pub fn set_on_select<C: Into<StatusBarOnViewSelectCallback>>(
        &mut self,
        data: RefAny,
        on_select: C,
    ) {
        self.on_select = Some(StatusBarOnViewSelect {
            refany: data,
            callback: on_select.into(),
        })
        .into();
    }

    /// Builder method: sets the view-select callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_select` - Callback of type `StatusBarOnViewSelectCallback` invoked by `StatusBarViewSwitcher::with_on_select` (`StatusBarOnViewSelectCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `StatusBarViewSwitcher` with `on select` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_select<C: Into<StatusBarOnViewSelectCallback>>(
        mut self,
        data: RefAny,
        on_select: C,
    ) -> Self {
        self.set_on_select(data, on_select);
        self
    }
}

impl_option!(
    StatusBarViewSwitcher,
    OptionStatusBarViewSwitcher,
    copy = false,
    [Debug, Clone]
);

/// Zoom control cluster containing `-` button, linear `Slider`, `+` button, and percentage label.
///
/// Maps `value = percent` linearly over `[min, max]` (defaulting to `[10, 190]` so `100%` sits on the center tick); applications can remap linear slider values externally if piecewise scaling is desired.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct StatusBarZoom {
    /// Optional - button callback.
    pub on_zoom_out: OptionButtonOnClick,

    /// Optional + button callback.
    pub on_zoom_in: OptionButtonOnClick,

    /// Optional slider drag/press callback (reports the raw slider value).
    pub on_slider_change: OptionSliderOnValueChange,

    /// Current zoom percent, shown in the label and placing the thumb.
    pub percent: f32,

    /// Slider window minimum (thumb far left).
    pub min: f32,

    /// Slider window maximum (thumb far right).
    pub max: f32,

    /// Renders the "100%" label after the + button.
    pub show_label: bool,
}

impl StatusBarZoom {
    /// 100% zoom over the the Office-2013-era look `[10, 190]` window, label shown.
    ///
    /// # Returns
    ///
    /// A new `StatusBarZoom` instance initialized via `office_2013` (for example `StatusBarZoom::office_2013(...)`).
    #[must_use]
    pub fn office_2013() -> Self {
        Self {
            percent: 100.0,
            min: 10.0,
            max: 190.0,
            on_zoom_out: None.into(),
            on_zoom_in: None.into(),
            on_slider_change: None.into(),
            show_label: true,
        }
    }

    /// A zoom cluster at `percent` over the slider window `[min, max]`
    /// (see `set_range`), label shown, no hooks yet.
    ///
    /// # Arguments
    ///
    /// * `percent` - Percent value as `f32` (for example `1.0`).
    /// * `min` - Min value as `f32` (for example `1.0`).
    /// * `max` - Max value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StatusBarZoom` instance ready for configuration or use.
    #[must_use]
    pub fn create(percent: f32, min: f32, max: f32) -> Self {
        Self::office_2013().with_range(min, max).with_percent(percent)
    }

    /// Builder method: sets the zoom percent.
    #[must_use]
    pub const fn with_percent(mut self, percent: f32) -> Self {
        self.percent = percent;
        self
    }

    /// Sets the zoom percent.
    pub const fn set_percent(&mut self, percent: f32) {
        self.percent = percent;
    }

    /// Sets the zoom slider bounds `[min, max]` (`[10, 190]` in `office_2013`); values outside the range clamp at the thumb ends.
    pub fn set_range(&mut self, min: f32, max: f32) {
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        self.min = min;
        self.max = max;
    }

    /// Builder method: sets the slider's window (see `set_range`).
    #[must_use]
    pub fn with_range(mut self, min: f32, max: f32) -> Self {
        self.set_range(min, max);
        self
    }

    /// Sets the - (zoom out) button's callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarZoom::set_on_zoom_out` (`ButtonOnClickCallback` callback wrapper).
    pub fn set_on_zoom_out<C: Into<ButtonOnClickCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_zoom_out = Some(ButtonOnClick::create(data, callback)).into();
    }

    /// Builder method: sets the - (zoom out) button's callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarZoom::with_on_zoom_out` (`ButtonOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `StatusBarZoom` with `on zoom out` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_zoom_out<C: Into<ButtonOnClickCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_zoom_out(data, callback);
        self
    }

    /// Sets the + button's callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarZoom::set_on_zoom_in` (`ButtonOnClickCallback` callback wrapper).
    pub fn set_on_zoom_in<C: Into<ButtonOnClickCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_zoom_in = Some(ButtonOnClick::create(data, callback)).into();
    }

    /// Builder method: sets the + button's callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ButtonOnClickCallback` invoked by `StatusBarZoom::with_on_zoom_in` (`ButtonOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `StatusBarZoom` with `on zoom in` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_zoom_in<C: Into<ButtonOnClickCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_zoom_in(data, callback);
        self
    }

    /// Sets the slider's callback: it reports the raw slider value, inside
    /// the window `set_range` gave.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `SliderOnValueChangeCallback` invoked by `StatusBarZoom::set_on_slider_change` (`SliderOnValueChangeCallback` callback wrapper).
    pub fn set_on_slider_change<C: Into<SliderOnValueChangeCallback>>(
        &mut self,
        data: RefAny,
        callback: C,
    ) {
        self.on_slider_change = Some(SliderOnValueChange::create(data, callback)).into();
    }

    /// Builder method: sets the slider's callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `SliderOnValueChangeCallback` invoked by `StatusBarZoom::with_on_slider_change` (`SliderOnValueChangeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `StatusBarZoom` with `on slider change` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_slider_change<C: Into<SliderOnValueChangeCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_slider_change(data, callback);
        self
    }

    /// Shows or hides the "100%" label after the + button.
    pub const fn set_show_label(&mut self, show_label: bool) {
        self.show_label = show_label;
    }

    /// Builder method: shows or hides the percent label.
    #[must_use]
    pub const fn with_show_label(mut self, show_label: bool) -> Self {
        self.show_label = show_label;
        self
    }
}

impl Default for StatusBarZoom {
    fn default() -> Self {
        Self::office_2013()
    }
}

impl_option!(
    StatusBarZoom,
    OptionStatusBarZoom,
    copy = false,
    [Debug, Clone, PartialEq]
);

/// Top-level status bar widget: left segments, a filler, then the
/// view switcher and zoom cluster on the right.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct StatusBar {
    /// Left-hand segments, in order.
    pub segments: StatusBarSegmentVec,
    /// Optional view-switcher cluster.
    pub views: OptionStatusBarViewSwitcher,
    /// Optional zoom cluster.
    pub zoom: OptionStatusBarZoom,
    /// All part styles (defaults to the the Office-2013-era look look).
    pub style: StatusBarStyle,
    /// Optional sync-status indicator, right of the filler and left of the
    /// view switcher (Outlook's "Connected" / "Send/Receive error").
    pub sync: OptionStatusBarSync,
    /// Widget theme override, or `None` to follow `AppConfig::with_theme` (`UiTheme::Flat` uses the Office look in `style`; `UiTheme::Flora` applies Flora chrome on the same metrics; explicit `style` overrides win in either theme).
    pub theme: OptionUiTheme,
}

// -- CSS classes --

static CLS_STATUSBAR: &[IdOrClass] = &[Class(AzString::from_const_str("__azul-native-statusbar"))];
static CLS_SEGMENT: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-segment",
))];
static CLS_FILLER: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-filler",
))];
static CLS_VIEWS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-views",
))];
static CLS_ZOOM: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-zoom",
))];
static CLS_ZOOM_TRACK: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-zoom-track",
))];
static CLS_ZOOM_RAIL: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-zoom-rail",
))];
static CLS_ZOOM_TICK: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-zoom-tick",
))];
static CLS_ZOOM_LABEL: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-zoom-label",
))];
static CLS_SYNC: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-statusbar-sync",
))];

// -- Constructors / builders --

impl StatusBar {
    /// Creates a status bar with the given left segments, no view switcher
    /// and no zoom cluster, in the the Office-2013-era look style.
    ///
    /// # Arguments
    ///
    /// * `segments` - Segments parameter (`StatusBarSegmentVec`, passed as `StatusBarSegmentVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StatusBar` instance ready for configuration or use.
    #[must_use]
    pub fn new(segments: StatusBarSegmentVec) -> Self {
        Self {
            segments,
            views: None.into(),
            zoom: None.into(),
            style: StatusBarStyle::office_2010(),
            sync: None.into(),
            theme: OptionUiTheme::None,
        }
    }

    /// Pins the widget theme for the status bar (follows the app theme when unset).
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets the view-switcher cluster.
    pub fn set_views(&mut self, views: StatusBarViewSwitcher) {
        self.views = Some(views).into();
    }

    /// Builder method: sets the view-switcher cluster and returns `self`.
    #[must_use]
    pub fn with_views(mut self, views: StatusBarViewSwitcher) -> Self {
        self.set_views(views);
        self
    }

    /// Sets the zoom cluster.
    pub fn set_zoom(&mut self, zoom: StatusBarZoom) {
        self.zoom = Some(zoom).into();
    }

    /// Builder method: sets the zoom cluster and returns `self`.
    #[must_use]
    pub fn with_zoom(mut self, zoom: StatusBarZoom) -> Self {
        self.set_zoom(zoom);
        self
    }

    /// Sets the sync-status indicator.
    pub fn set_sync(&mut self, sync: StatusBarSync) {
        self.sync = Some(sync).into();
    }

    /// Builder method: sets the sync-status indicator and returns `self`.
    #[must_use]
    pub fn with_sync(mut self, sync: StatusBarSync) -> Self {
        self.set_sync(sync);
        self
    }

    /// Builder method: replaces the style bundle.
    #[must_use]
    pub fn with_style(mut self, style: StatusBarStyle) -> Self {
        self.style = style;
        self
    }

    /// Updates the text of a marked `VirtualView` status bar segment at `node_id` in place without rebuilding the parent DOM (`false` if invalid).
    ///
    /// # Arguments
    ///
    /// * `callback_info` - Callback info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// `true` if `update_segment_label` succeeded or matched, or `false` otherwise.
    pub fn update_segment_label(
        info: &mut CallbackInfo,
        node_id: DomNodeId,
        label: AzString,
    ) -> bool {
        let Some(mut dataset) = info.get_dataset(node_id) else {
            return false;
        };
        {
            // Scoped: the downcast guard must drop before the re-render
            // trigger runs the queue drain path.
            let Some(mut state) = dataset.downcast_mut::<StatusBarLabelLocalDataset>() else {
                return false;
            };
            if state.label == label {
                return true;
            }
            state.label = label;
        }
        let Some(node) = node_id.node.into_crate_internal() else {
            return false;
        };
        info.trigger_virtual_view_rerender(node_id.dom, node);
        true
    }

    /// Renders the status bar into a DOM tree using its configured theme, or emitting both `@theme(...)` blocks when `theme` is `None`.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `StatusBar::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(theme) => self.build_in(theme),
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                Self::flat_look,
                Self::flora_look,
            ),
        })
    }

    /// The bar in the flat look (a `follow_app_theme` builder).
    fn flat_look(self) -> Dom {
        self.build_in(UiTheme::Flat)
    }

    /// The bar in the flora look (a `follow_app_theme` builder).
    fn flora_look(self) -> Dom {
        self.build_in(UiTheme::Flora)
    }

    /// The bar in exactly `theme`'s look: flat is the palette's own parts;
    /// flora fills every part the caller left `None` with flora's paint on
    /// the same geometry (`themes::flora::statusbar_style`). Its buttons and
    /// its zoom slider are built in that look too, and the root carries the
    /// theme marker.
    fn build_in(mut self, theme: UiTheme) -> Dom {
        if theme == UiTheme::Flora {
            self.style = crate::widgets::themes::flora::statusbar_style(self.style);
        }
        // On a phone the bar and what is tapped on it are a finger tall, and the text keeps the wireframe's proportion.
        if crate::widgets::tabs::phone_build() {
            self.style = phone_style(self.style);
        }
        let Self {
            segments,
            views,
            zoom,
            style,
            sync,
            // The look to build is `theme`: the field is the caller's pin,
            // already resolved by `dom`.
            theme: _,
        } = self;
        let mut children: Vec<Dom> = Vec::with_capacity(segments.len() + 4);

        for seg in segments.into_library_owned_vec() {
            children.push(segment_dom(seg, &style, theme));
        }

        children.push(
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_FILLER))
                .with_css_props(style.resolved_filler_style()),
        );

        if let Some(sync) = sync.into_option() {
            children.push(sync_dom(sync, &style, theme));
        }

        if let Some(switcher) = views.into_option() {
            children.push(views_dom(switcher, &style, theme));
        }

        if let Some(zoom) = zoom.into_option() {
            children.push(zoom_dom(zoom, &style, theme));
        }

        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![
                CLS_STATUSBAR[0].clone(),
                style_kit::marker(theme),
            ]))
            .with_css_props(style.resolved_bar_style())
            .with_children(DomVec::from_vec(children))
    }
}

/// `style` as a phone shows it: the bar, its segments and the buttons of the view switcher and the zoom [`PHONE_BAR_PX`] tall, the text
/// [`PHONE_TEXT_PX`], the glyphs [`PHONE_ICON_PX`]. What the caller or the theme set stays; these are laid after it.
fn phone_style(mut style: StatusBarStyle) -> StatusBarStyle {
    let tall = || vec![Cond::simple(P::const_height(LayoutHeight::const_px(PHONE_BAR_PX)))];
    let text = || vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(PHONE_TEXT_PX)))];
    let glyph = || vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(PHONE_ICON_PX)))];
    let stack = |base: CssPropertyWithConditionsVec, extra: Vec<Cond>| {
        OptionCssPropertyWithConditionsVec::Some(merged_style(&base, &CssPropertyWithConditionsVec::from_vec(extra)))
    };
    style.bar_style = stack(style.resolved_bar_style(), tall());
    style.segment_style = stack(style.resolved_segment_style(), tall());
    style.segment_label_style = stack(style.resolved_segment_label_style(), text());
    style.segment_icon_style = stack(style.resolved_segment_icon_style(), glyph());
    style.view_button_style = stack(style.resolved_view_button_style(), tall());
    style.zoom_button_style = stack(style.resolved_zoom_button_style(), tall());
    style.zoom_label_style = stack(style.resolved_zoom_label_style(), text());
    style
}

impl Default for StatusBar {
    fn default() -> Self {
        Self::new(StatusBarSegmentVec::from_vec(Vec::new()))
    }
}

impl From<StatusBar> for Dom {
    fn from(s: StatusBar) -> Self {
        s.dom()
    }
}

// -- DOM builders --

/// Expands widget config to the existing [`Button`] widget with the
/// status-bar part styles injected (the ribbon's composition rule), built in
/// the bar's theme: the button is part of the bar's look.
fn styled_button(
    icon: AzString,
    container_style: CssPropertyWithConditionsVec,
    icon_style: CssPropertyWithConditionsVec,
    on_click: OptionButtonOnClick,
    theme: UiTheme,
) -> Dom {
    let mut b = Button::create(AzString::from_const_str(""));
    b.icon = icon;
    b.container_style = OptionCssPropertyWithConditionsVec::Some(container_style);
    b.icon_style = OptionCssPropertyWithConditionsVec::Some(icon_style);
    b.on_click = on_click;
    b.set_theme(theme);
    b.dom()
}

fn merged_style(
    base: &CssPropertyWithConditionsVec,
    extra: &CssPropertyWithConditionsVec,
) -> CssPropertyWithConditionsVec {
    crate::widgets::themes::theme_blocks::stack_parts(base, extra)
}

/// `icon_style` for an icon in front of a text: the two do not touch.
fn icon_before_text(icon_style: &CssPropertyWithConditionsVec) -> CssPropertyWithConditionsVec {
    let gap = vec![Cond::simple(P::const_margin_right(LayoutMarginRight::const_px(4)))];
    merged_style(icon_style, &CssPropertyWithConditionsVec::from_vec(gap))
}

fn segment_dom(seg: StatusBarSegment, style: &StatusBarStyle, theme: UiTheme) -> Dom {
    let StatusBarSegment {
        icon,
        label,
        on_click,
        marker,
    } = seg;
    if !icon.as_str().is_empty() || on_click.is_some() {
        // Icon and/or clickable: expand to a Button (the bar's chassis), in
        // the bar's theme.
        let mut icon_style = style.resolved_segment_icon_style();
        if !label.as_str().is_empty() {
            icon_style = icon_before_text(&icon_style);
        }
        let mut b = Button::create(label);
        b.icon = icon;
        b.container_style =
            OptionCssPropertyWithConditionsVec::Some(style.resolved_segment_style());
        b.icon_style = OptionCssPropertyWithConditionsVec::Some(icon_style);
        b.label_style =
            OptionCssPropertyWithConditionsVec::Some(style.resolved_segment_label_style());
        b.on_click = on_click;
        b.set_theme(theme);
        return b
            .dom()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_SEGMENT));
    }
    let label_dom = if marker.as_str().is_empty() {
        // Inert text segment. `<p>` so it has the same `div > p > text` shape
        // as the clickable one (Button puts `label_style` on a `<p>` too).
        crate::widgets::widget_p_with_text(label)
            .with_css_props(style.resolved_segment_label_style())
    } else {
        // Live segment: the `<p>` lives inside a `VirtualView` that this
        // module can re-render in place (`StatusBar::update_segment_label`).
        segment_label_view(label, marker, style)
    };
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_SEGMENT))
        .with_css_props(style.resolved_segment_style())
        .with_children(DomVec::from_vec(vec![label_dom]))
}

/// The dataset behind a marked segment's label `VirtualView`. Private to this
/// module, like every widget dataset: the app talks to it through
/// [`StatusBar::update_segment_label`] only.
#[derive(Debug)]
struct StatusBarLabelLocalDataset {
    label: AzString,
    /// `segment_label_style` plus what the label would have INHERITED from
    /// the bar (the font family): the view's DOM is styled as a document of
    /// its own, nothing cascades into it from the host node.
    label_style: CssPropertyWithConditionsVec,
}

/// The `VirtualView` node that stands in for a marked segment's `<p>`.
///
/// Sized by its content: the node has no width or height of its own, so it
/// takes the size the callback reports (`measure_dom_shrink_to_fit` of the
/// `<p>`) - `display: inline-block` so it lays out in the segment's row like
/// the `<p>` did, `overflow: hidden` so a report a hair wider than the box
/// never grows a scrollbar. No padding on the node itself (the segment div
/// keeps `segment_style`), so what the callback reports IS the box and the
/// size converges in one extra pass, not two.
fn segment_label_view(label: AzString, marker: AzString, style: &StatusBarStyle) -> Dom {
    let mut label_style: Vec<Cond> = style.resolved_segment_label_style().as_ref().to_vec();
    if let Some(family) = inherited_font_family(&style.resolved_bar_style()) {
        label_style.push(family);
    }
    let dataset = RefAny::new(StatusBarLabelLocalDataset {
        label,
        label_style: CssPropertyWithConditionsVec::from_vec(label_style),
    });
    Dom::create_virtual_view(
        dataset.clone(),
        VirtualViewCallback::create(statusbar_label_render_virtual_view),
    )
    // The SAME `RefAny` as the view's payload, on the node: `update_segment_label`
    // reaches it through `CallbackInfo::get_dataset` (the progress bar's fast
    // path is built the same way).
    .with_dataset(Some(dataset).into())
    .with_marker(Some(marker).into())
    .with_css("display: inline-block; overflow: hidden;")
}

/// The font family a child of the bar would inherit: the LAST unconditional
/// `font-family` in the bar's style (a later push wins, which is how an app
/// pins its UI font onto the bar - `AzWriter`'s `push_ui_font`).
fn inherited_font_family(bar_style: &CssPropertyWithConditionsVec) -> Option<Cond> {
    bar_style
        .as_ref()
        .iter()
        .rev()
        .find(|c| c.apply_if.as_ref().is_empty() && matches!(c.property, P::FontFamily(_)))
        .cloned()
}

/// The "no constraint" box a label is measured in: wider than any status-bar
/// text, finite so a bug cannot turn into a NaN geometry.
const LABEL_MEASURE_BOUND: f32 = 4096.0;

/// [`segment_label_view`]'s callback: render the label the dataset currently
/// holds, at the size the text asks for.
extern "C" fn statusbar_label_render_virtual_view(
    mut data: RefAny,
    info: VirtualViewCallbackInfo,
) -> VirtualViewReturn {
    let dom = match data.downcast_ref::<StatusBarLabelLocalDataset>() {
        // Foreign payload: render nothing rather than lie about bounds.
        None => return VirtualViewReturn::default(),
        Some(state) => crate::widgets::widget_p_with_text(state.label.clone())
            .with_css_props(state.label_style.clone()),
    };
    // Shrink-to-fit, not the extent: a `<p>` is a block, and measured against
    // a box it stretches to the box's width - the text's own width is the
    // question. The bound is deliberately NOT the view's box: the box is
    // whatever the LAST label needed, and a longer label measured inside it
    // would wrap.
    let measured = info.measure_dom_shrink_to_fit(
        dom.clone(),
        LogicalSize::new(LABEL_MEASURE_BOUND, LABEL_MEASURE_BOUND),
    );
    // A measurement of zero means there was no measure hook (or nothing to
    // draw); reporting it would collapse the view to nothing.
    let size = if measured.width > 0.0 && measured.height > 0.0 {
        measured
    } else {
        info.bounds.get_logical_size()
    };
    let rect = LogicalRect::new(LogicalPosition::zero(), size);
    // A label does not scroll, so all three rects are the same box.
    VirtualViewReturn::with_dom(dom, rect, rect)
}

/// The sync indicator: a segment (a [`Button`] with the state's glyph and the
/// label, named by the label) whose glyph turns the palette's error colour
/// when the sync failed.
fn sync_dom(sync: StatusBarSync, style: &StatusBarStyle, theme: UiTheme) -> Dom {
    let StatusBarSync {
        label,
        on_click,
        kind,
    } = sync;
    let mut b = Button::create(label.clone());
    b.icon = AzString::from_const_str(kind.icon());
    // The name: the label says the state ("Connected"), the glyph does not.
    b.alt = label;
    b.container_style = OptionCssPropertyWithConditionsVec::Some(style.resolved_segment_style());
    let icon_style = if kind == StatusBarSyncKind::Error {
        style.resolved_sync_icon_error_style()
    } else {
        style.resolved_segment_icon_style()
    };
    b.icon_style = OptionCssPropertyWithConditionsVec::Some(if b.label.as_str().is_empty() {
        icon_style
    } else {
        icon_before_text(&icon_style)
    });
    b.label_style = OptionCssPropertyWithConditionsVec::Some(style.resolved_segment_label_style());
    b.on_click = on_click;
    b.set_theme(theme);
    b.dom()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_SYNC))
}

fn views_dom(switcher: StatusBarViewSwitcher, style: &StatusBarStyle, theme: UiTheme) -> Dom {
    let StatusBarViewSwitcher {
        views,
        active_view,
        on_select,
    } = switcher;
    let mut children: Vec<Dom> = Vec::with_capacity(views.len());
    for (idx, view) in views.into_library_owned_vec().into_iter().enumerate() {
        let container = if idx == active_view {
            merged_style(
                &style.resolved_view_button_style(),
                &style.resolved_view_button_active_style(),
            )
        } else {
            style.resolved_view_button_style()
        };
        let on_click: OptionButtonOnClick = match on_select.as_ref() {
            Some(cb) => Some(ButtonOnClick {
                refany: RefAny::new(ViewClickData {
                    view_idx: idx,
                    on_select: cb.clone(),
                }),
                callback: ButtonOnClickCallback {
                    cb: on_status_bar_view_click,
                    ctx: azul_core::refany::OptionRefAny::None,
                },
            })
            .into(),
            None => None.into(),
        };
        children.push(styled_button(
            view.icon,
            container,
            style.resolved_view_icon_style(),
            on_click,
            theme,
        ));
    }
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_VIEWS))
        .with_css_props(style.resolved_views_style())
        .with_children(DomVec::from_vec(children))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // bounded layout numeric
                                                                        // cast
fn zoom_dom(zoom: StatusBarZoom, style: &StatusBarStyle, theme: UiTheme) -> Dom {
    let StatusBarZoom {
        percent,
        min,
        max,
        on_zoom_out,
        on_zoom_in,
        on_slider_change,
        show_label,
    } = zoom;

    let mut children: Vec<Dom> = Vec::with_capacity(4);

    children.push(styled_button(
        AzString::from_const_str("remove"),
        style.resolved_zoom_button_style(),
        style.resolved_zoom_icon_style(),
        on_zoom_out,
        theme,
    ));

    // Rail + tick + embedded Slider, layered inside the positioning host.
    let fraction = if max > min {
        ((percent - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let margin = (fraction * (ZOOM_TRACK_W - ZOOM_THUMB_W) as f32).round() as isize;
    let thumb_style = merged_style(
        &style.resolved_slider_thumb_style(),
        &CssPropertyWithConditionsVec::from_vec(vec![Cond::simple(P::const_margin_left(
            LayoutMarginLeft::const_px(margin),
        ))]),
    );
    // The bar's own slider: the bar names it (a screen reader said "slider"
    // and nothing else).
    let mut slider =
        Slider::create(percent, min, max).with_accessibility_name(AzString::tr("azul-statusbar-zoom"));
    slider.track_style =
        OptionCssPropertyWithConditionsVec::Some(style.resolved_slider_track_style());
    slider.thumb_style = OptionCssPropertyWithConditionsVec::Some(thumb_style);
    slider.slider_state.on_value_change = on_slider_change;
    // The slider is part of the bar's look, so it is built in the bar's theme.
    slider.set_theme(theme);

    children.push(
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_ZOOM_TRACK))
            .with_css_props(style.resolved_zoom_track_host_style())
            .with_children(DomVec::from_vec(vec![
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_ZOOM_RAIL))
                    .with_css_props(style.resolved_zoom_rail_style()),
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_ZOOM_TICK))
                    .with_css_props(style.resolved_zoom_tick_style()),
                slider.dom(),
            ])),
    );

    children.push(styled_button(
        AzString::from_const_str("add"),
        style.resolved_zoom_button_style(),
        style.resolved_zoom_icon_style(),
        on_zoom_in,
        theme,
    ));

    if show_label {
        let label = format!("{}%", percent.round() as i64);
        children.push(
            Dom::create_div()
                .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_ZOOM_LABEL))
                .with_css_props(style.resolved_zoom_label_style())
                .with_children(DomVec::from_vec(vec![crate::widgets::widget_p_with_text(
                    AzString::from(label),
                )])),
        );
    }

    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_ZOOM))
        .with_css_props(style.resolved_zoom_style())
        .with_children(DomVec::from_vec(children))
}

// -- View-click plumbing --

/// Payload of one view-switcher button: the view index plus the user's
/// view-select callback.
struct ViewClickData {
    view_idx: usize,
    on_select: StatusBarOnViewSelect,
}

extern "C" fn on_status_bar_view_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(payload) = data.downcast_ref::<ViewClickData>() else {
        return Update::DoNothing;
    };
    let idx = payload.view_idx;
    let cb = payload.on_select.callback.cb;
    let refany = payload.on_select.refany.clone();
    drop(payload);
    (cb)(refany, info, idx)
}

#[cfg(test)]
mod tests {
    use azul_css::{
        dynamic_selector::{DynamicSelector, DynamicSelectorVec, PseudoStateType, ThemeCondition},
        props::property::{CssProperty, CssPropertyType},
    };

    use super::*;

    fn seg(label: &str) -> StatusBarSegment {
        StatusBarSegment::new(AzString::from(label))
    }

    fn segs(count: usize) -> StatusBarSegmentVec {
        StatusBarSegmentVec::from_vec((0..count).map(|i| seg(&format!("s{i}"))).collect())
    }

    // ------------------------------------------------------------------
    // Constructors and invariants
    // ------------------------------------------------------------------

    #[test]
    fn from_system_with_no_reported_colors_falls_back_to_office_2013() {
        // SystemStyle::default() may pre-fill platform colors; the fallback
        // contract is about a system that reports NO colors at all.
        let mut sys = azul_css::system::SystemStyle::default();
        sys.colors = azul_css::system::SystemColors::default();
        assert_eq!(
            StatusBarTheme::from_system(sys.clone()),
            StatusBarTheme::office_2013()
        );
        assert_eq!(
            StatusBarStyle::from_system(sys),
            StatusBarStyle::office_2013()
        );
    }

    #[test]
    fn from_system_fills_the_bar_with_the_accent_and_writes_in_the_on_accent_colour() {
        let accent = ColorU {
            r: 61,
            g: 174,
            b: 233,
            a: 255,
        };
        let on_accent = ColorU {
            r: 252,
            g: 252,
            b: 252,
            a: 255,
        };
        let mut sys = azul_css::system::SystemStyle::default();
        sys.colors = azul_css::system::SystemColors::default();
        sys.colors.accent = Some(accent).into();
        sys.colors.accent_text = Some(on_accent).into();
        // Deliberately ALSO report a window background: the bar is an
        // accent-filled strip and must not take it.
        sys.colors.window_background = Some(ColorU {
            r: 239,
            g: 240,
            b: 241,
            a: 255,
        })
        .into();

        let t = StatusBarTheme::from_system(sys);
        assert_eq!(t.bar_bg, accent);
        assert_eq!(t.text, on_accent);
        assert_eq!(t.thumb, on_accent, "the thumb sits on the accent fill too");
        assert_eq!(
            t.hover_bg,
            StatusBarTheme::office_2013().hover_bg,
            "an unreported colour falls back to its OWN office value, never to another derived one"
        );
    }

    #[test]
    fn status_bar_new_defaults_to_office_2010_with_no_clusters() {
        for count in [0usize, 1, 3] {
            let s = StatusBar::new(segs(count));
            assert_eq!(s.segments.len(), count);
            assert!(s.views.is_none());
            assert!(s.zoom.is_none());
            assert_eq!(s.style, StatusBarStyle::office_2010());
        }
    }

    #[test]
    fn status_bar_style_default_is_office_2010() {
        assert_eq!(StatusBarStyle::default(), StatusBarStyle::office_2010());
    }

    #[test]
    fn zoom_office_2013_centers_the_default_percent() {
        let z = StatusBarZoom::office_2013();
        // 100% must rest exactly on the center tick of the [10, 190] window.
        let fraction = (z.percent - z.min) / (z.max - z.min);
        assert!((fraction - 0.5).abs() < 1e-6);
        assert!(z.show_label);
    }

    #[test]
    fn view_switcher_office_2013_has_three_views_with_print_layout_active() {
        let v = StatusBarViewSwitcher::office_2013();
        assert_eq!(v.views.len(), 3);
        assert_eq!(v.active_view, 1);
        assert!(v.on_select.is_none());
    }

    // ------------------------------------------------------------------
    // DOM shape
    // ------------------------------------------------------------------

    #[test]
    fn dom_renders_segments_filler_views_and_zoom_in_order() {
        let bar = StatusBar::new(segs(2))
            .with_views(StatusBarViewSwitcher::office_2013())
            .with_zoom(StatusBarZoom::office_2013());
        let dom = bar.dom();
        // 2 segments + filler + views + zoom
        assert_eq!(dom.children.as_ref().len(), 5);
    }

    /// The last unconditional `height` a node declares inline, in px.
    fn height_px(dom: &Dom) -> Option<f32> {
        dom.root
            .style
            .iter_inline_properties()
            .filter_map(|(p, conditions)| match p {
                CssProperty::Height(v) if conditions.as_ref().is_empty() => match v.get_property() {
                    Some(LayoutHeight::Px(px)) => Some(px.number.get()),
                    _ => None,
                },
                _ => None,
            })
            .last()
    }

    #[test]
    fn on_a_phone_the_bar_and_its_segments_are_a_finger_tall_and_elsewhere_they_are_not() {
        let desktop = StatusBar::new(segs(2)).dom();
        assert_eq!(height_px(&desktop), Some(BAR_HEIGHT as f32), "a desktop's bar is its 23 px");
        let phone = {
            let _scope = azul_core::callbacks::WindowSizeScope::enter_for_window(
                azul_core::geom::LogicalSize { width: 411.0, height: 914.0 },
                false,
                true,
            );
            StatusBar::new(segs(2)).dom()
        };
        assert_eq!(height_px(&phone), Some(PHONE_BAR_PX as f32), "a phone's bar is a finger tall");
        for segment in phone.children.as_ref().iter().filter(|c| {
            c.root.get_ids_and_classes().as_ref().iter().any(|id| id.as_class() == Some("__azul-native-statusbar-segment"))
        }) {
            assert_eq!(height_px(segment), Some(PHONE_BAR_PX as f32), "a segment is as tall as the bar");
        }
    }

    #[test]
    fn dom_without_clusters_renders_segments_and_filler_only() {
        let dom = StatusBar::new(segs(3)).dom();
        assert_eq!(dom.children.as_ref().len(), 4);
    }

    #[test]
    fn zoom_cluster_without_label_has_three_children() {
        let mut zoom = StatusBarZoom::office_2013();
        zoom.show_label = false;
        let dom = StatusBar::new(segs(0)).with_zoom(zoom).dom();
        // filler + zoom
        assert_eq!(dom.children.as_ref().len(), 2);
        let zoom_dom = &dom.children.as_ref()[1];
        // − button, track host, + button (no label)
        assert_eq!(zoom_dom.children.as_ref().len(), 3);
    }

    /// The state of the first slider in `dom` (the zoom cluster's).
    fn slider_state(dom: &Dom) -> Option<crate::widgets::slider::SliderState> {
        for cb in dom.root.callbacks.as_ref() {
            let mut data = cb.refany.clone();
            if let Some(w) = data.downcast_ref::<crate::widgets::slider::SliderStateWrapper>() {
                return Some(w.inner);
            };
        }
        dom.children.as_ref().iter().find_map(slider_state)
    }

    /// Seen in the wave-6 look at AzSheets / AzShow: the zoom cluster's
    /// slider was unnamed (an a11y-widget warning every frame; a screen
    /// reader said "slider" and nothing else). It is the bar's own slider,
    /// so the bar names it: "Zoom".
    #[test]
    fn the_zoom_slider_is_named_zoom() {
        let dom = StatusBar::new(segs(0))
            .with_zoom(StatusBarZoom::create(100.0, 10.0, 400.0))
            .dom();
        assert!(super::sync_tests::named(&dom, "Zoom"), "the zoom slider names itself");
    }

    /// AzShow and AzSheets zoom to 400 %, but the cluster's slider window was
    /// fixed at 10..190: the thumb sat pinned at the end and the first drag
    /// snapped the zoom back below 190 % (DEDUP_OFFICE D28). The app gives
    /// the window, and the slider spans it.
    #[test]
    fn the_zoom_slider_spans_the_range_the_app_gives() {
        let zoom = StatusBarZoom::create(300.0, 10.0, 400.0);
        assert_eq!((zoom.percent, zoom.min, zoom.max), (300.0, 10.0, 400.0));
        let dom = StatusBar::new(segs(0)).with_zoom(zoom).dom();
        let state = slider_state(&dom).expect("the zoom cluster holds a slider");
        assert_eq!((state.min, state.max), (10.0, 400.0));
        assert!((state.value - 300.0).abs() < 1e-3, "{state:?}");

        let zoom = StatusBarZoom::office_2013()
            .with_range(10.0, 400.0)
            .with_percent(400.0);
        let dom = StatusBar::new(segs(0)).with_zoom(zoom).dom();
        let state = slider_state(&dom).expect("a slider");
        assert!(
            (state.value - 400.0).abs() < 1e-3,
            "400 % rests at the end of a 10..400 window, not past a 190 one: {state:?}"
        );

        // A reversed range is the same window.
        let zoom = StatusBarZoom::office_2013().with_range(400.0, 10.0);
        assert_eq!((zoom.min, zoom.max), (10.0, 400.0));
    }

    #[test]
    fn zoom_track_host_layers_rail_tick_and_slider() {
        let dom = StatusBar::new(segs(0))
            .with_zoom(StatusBarZoom::office_2013())
            .dom();
        let zoom_dom = &dom.children.as_ref()[1];
        let track_host = &zoom_dom.children.as_ref()[1];
        assert_eq!(track_host.children.as_ref().len(), 3);
    }

    // ------------------------------------------------------------------
    // Interactive states (declared by the theme module, with dark twins)
    // ------------------------------------------------------------------

    /// Every hover / pressed / focus declaration in `decls` has a twin gated
    /// on `Theme(Dark)` for the same property — and there is at least one.
    ///
    /// The states moved OUT of this file into `themes::flat` (phase 2 of the
    /// widget theme migration), which is a move nothing else in this suite
    /// would notice: it compiles either way, and every other assertion here
    /// passes if the theme silently drops them or ships the light half alone.
    fn assert_every_state_rule_has_a_dark_twin<'a>(
        what: &str,
        decls: impl Iterator<Item = (&'a CssProperty, &'a DynamicSelectorVec)>,
    ) {
        let mut light: Vec<(CssPropertyType, PseudoStateType)> = Vec::new();
        let mut dark: Vec<(CssPropertyType, PseudoStateType)> = Vec::new();
        for (p, conds) in decls {
            let conds = conds.as_ref();
            let state = conds.iter().find_map(|c| match c {
                DynamicSelector::PseudoState(
                    s @ (PseudoStateType::Hover
                    | PseudoStateType::Active
                    | PseudoStateType::Focus
                    | PseudoStateType::FocusVisible),
                ) => Some(*s),
                _ => None,
            });
            let Some(state) = state else { continue };
            let is_dark = conds
                .iter()
                .any(|c| matches!(c, DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark)));
            if is_dark {
                dark.push((p.get_type(), state));
            } else {
                light.push((p.get_type(), state));
            }
        }
        assert!(
            !light.is_empty(),
            "{what}: carries no hover/pressed/focus rule at all — the theme forgot to append them"
        );
        for (ty, state) in &light {
            assert!(
                dark.contains(&(*ty, *state)),
                "{what}: `{ty:?}` on {state:?} has no dark twin, so its light-mode value is \
                 painted on a dark surface"
            );
        }
    }

    #[test]
    fn segment_state_fills_have_dark_twins_that_keep_the_bars_own_blue() {
        // An inert text segment is a plain <div> carrying the flat chassis, so
        // the state rules on it are this widget's alone (a clickable segment
        // expands to a Button, which appends its own on top).
        // The 2013 palette's accent strip (Office 2010's silver bar is
        // page-neutral: its states take the theme's faces).
        let dom = StatusBar::new(segs(1))
            .with_style(StatusBarStyle::office_2013())
            .with_theme(UiTheme::Flat)
            .dom();
        let segment = &dom.children.as_ref()[0];
        assert_every_state_rule_has_a_dark_twin(
            "segment",
            segment.root.style.iter_inline_properties(),
        );

        // The first background fill gated on `state`, in the light or the dark
        // half.
        let fill = |state: PseudoStateType, want_dark: bool| -> CssProperty {
            segment
                .root
                .style
                .iter_inline_properties()
                .find(|(p, conds)| {
                    let conds = conds.as_ref();
                    let gated_on_state = conds
                        .iter()
                        .any(|c| matches!(c, DynamicSelector::PseudoState(s) if *s == state));
                    let is_dark = conds
                        .iter()
                        .any(|c| matches!(c, DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark)));
                    matches!(p, CssProperty::BackgroundContent(_))
                        && gated_on_state
                        && is_dark == want_dark
                })
                .map(|(p, _)| p.clone())
                .unwrap_or_else(|| panic!("no {state:?} fill on the segment (dark: {want_dark})"))
        };

        // The light halves are the palette's own values, unchanged by the move.
        let t = StatusBarTheme::office_2013();
        assert_eq!(
            fill(PseudoStateType::Hover, false),
            P::const_background_content(bg_vec(t.hover_bg))
        );
        assert_eq!(
            fill(PseudoStateType::Active, false),
            P::const_background_content(bg_vec(t.pressed_bg))
        );
        // And the dark twins REPEAT them: the bar is an accent strip in either
        // mode, so a hover on it stays a shade of that accent rather than
        // taking the theme's neutral grey.
        for state in [PseudoStateType::Hover, PseudoStateType::Active] {
            assert_eq!(
                fill(state, true),
                fill(state, false),
                "{state:?}: the dark twin must keep the bar's own colour — the bar does not go \
                 grey in dark mode, so neither may its highlights"
            );
        }
    }

    #[test]
    fn view_buttons_get_click_callbacks_only_with_a_select_handler() {
        extern "C" fn on_select(_: RefAny, _: CallbackInfo, _: usize) -> Update {
            Update::DoNothing
        }
        // Without a handler: no callbacks on the buttons.
        let dom = StatusBar::new(segs(0))
            .with_views(StatusBarViewSwitcher::office_2013())
            .dom();
        let views = &dom.children.as_ref()[1];
        for btn in views.children.as_ref() {
            assert!(btn.root.callbacks.as_ref().is_empty());
        }
        // With a handler: every button carries one.
        let mut switcher = StatusBarViewSwitcher::office_2013();
        switcher.set_on_select(
            RefAny::new(()),
            on_select as StatusBarOnViewSelectCallbackType,
        );
        let dom = StatusBar::new(segs(0)).with_views(switcher).dom();
        let views = &dom.children.as_ref()[1];
        for btn in views.children.as_ref() {
            assert_eq!(btn.root.callbacks.as_ref().len(), 1);
        }
    }
}

/// The status bar's flora look (W5a): flora's toolbar strip closed by a
/// hairline along its top, status text in soft ink, controls that are bare
/// paper until the pointer lifts them, the active view pushed in - on exactly
/// the flat bar's metrics.
#[cfg(test)]
mod flora_tests {
    use azul_css::{
        dynamic_selector::{DynamicSelector, PseudoStateType, ThemeCondition},
        props::property::CssPropertyType,
    };

    use super::*;
    use crate::widgets::themes::{flora, theme_checks as tc};

    /// A bar with every part a look paints: an inert and an icon segment,
    /// the view switcher (the middle view active) and the zoom cluster.
    fn fixture() -> StatusBar {
        StatusBar::new(StatusBarSegmentVec::from_vec(vec![
            StatusBarSegment::new(AzString::from("PAGE 1 OF 1")),
            StatusBarSegment::new(AzString::from("ENGLISH"))
                .with_icon(AzString::from("spellcheck")),
        ]))
        .with_views(StatusBarViewSwitcher::office_2013())
        .with_zoom(StatusBarZoom::office_2013())
    }

    fn bar(theme: UiTheme) -> Dom {
        fixture().with_theme(theme).dom()
    }

    fn node<'a>(dom: &'a Dom, class: &str) -> &'a Dom {
        tc::find(dom, class).unwrap_or_else(|| panic!("the status bar renders a {class}"))
    }

    /// `node`'s background in the light or dark mode and `state` (`None`: at
    /// rest), as its layers.
    fn face(node: &Dom, dark: bool, state: Option<PseudoStateType>) -> Vec<StyleBackgroundContent> {
        tc::resolve(node, CssPropertyType::BackgroundContent, dark, state)
            .map(|p| tc::bg_layers(&p))
            .unwrap_or_default()
    }

    fn fill(color: ColorU) -> Vec<StyleBackgroundContent> {
        vec![StyleBackgroundContent::Color(color)]
    }

    #[test]
    fn a_flora_status_bar_is_flora_s_toolbar_strip_under_a_hairline_in_both_modes() {
        let dom = bar(UiTheme::Flora);
        for (dark, strip, ink, rule) in [
            (false, flora::LIGHT_STRIP, flora::LIGHT_SOFT1, flora::LIGHT_BD),
            (true, flora::DARK_STRIP, flora::DARK_SOFT1, flora::DARK_BD),
        ] {
            assert_eq!(face(&dom, dark, None), fill(strip), "the strip (dark: {dark})");
            assert_eq!(tc::text_color(&dom, dark), Some(ink), "status ink (dark: {dark})");
            let hairline = tc::resolve(&dom, CssPropertyType::BoxShadowTop, dark, None)
                .and_then(|p| tc::shadow_color_and_reach(&p))
                .map(|(color, _)| color);
            assert_eq!(hairline, Some(rule), "a hairline closes the strip (dark: {dark})");
        }
    }

    #[test]
    fn a_flora_segment_writes_in_soft_ink_and_is_a_flat_wash_under_the_pointer() {
        let dom = bar(UiTheme::Flora);
        let segment = node(&dom, "__azul-native-statusbar-segment");
        let label = &segment.children.as_ref()[0];
        for (dark, ink, hover, held) in [
            (false, flora::LIGHT_SOFT1, flora::LIGHT_SEP2, flora::LIGHT_SEP),
            (true, flora::DARK_SOFT1, flora::DARK_SEP2, flora::DARK_SEP),
        ] {
            assert_eq!(tc::text_color(label, dark), Some(ink), "segment text (dark: {dark})");
            assert_eq!(face(segment, dark, None), fill(ColorU::TRANSPARENT));
            // a line of words at the foot of the window, never the raised face of a button
            assert_eq!(face(segment, dark, Some(PseudoStateType::Hover)), fill(hover));
            assert_eq!(face(segment, dark, Some(PseudoStateType::Active)), fill(held));
        }
    }

    #[test]
    fn the_active_flora_view_is_a_flat_wash_and_every_view_rings_on_focus() {
        let dom = bar(UiTheme::Flora);
        let views = node(&dom, "__azul-native-statusbar-views").children.as_ref();
        assert_eq!(views.len(), 3);
        for (dark, wash) in [(false, flora::LIGHT_SEP), (true, flora::DARK_SEP)] {
            assert_eq!(face(&views[1], dark, None), fill(wash), "the active view (dark: {dark})");
            for view in [&views[0], &views[2]] {
                assert_eq!(face(view, dark, None), fill(ColorU::TRANSPARENT));
            }
            for view in views {
                assert!(tc::has_focus_ring(view, dark), "a view is ringed (dark: {dark})");
            }
        }
    }

    #[test]
    fn the_flora_zoom_slider_runs_on_a_hairline_rail_under_a_paper_thumb() {
        let dom = bar(UiTheme::Flora);
        let rail = node(&dom, "__azul-native-statusbar-zoom-rail");
        let tick = node(&dom, "__azul-native-statusbar-zoom-tick");
        for (dark, rule) in [(false, flora::LIGHT_BD3), (true, flora::DARK_BD3)] {
            assert_eq!(face(rail, dark, None), fill(rule), "the rail (dark: {dark})");
            assert_eq!(face(tick, dark, None), fill(rule), "the 100% tick (dark: {dark})");
        }
        let thumb = node(&dom, "__azul-native-slider-thumb");
        assert_eq!(
            face(thumb, false, None).first(),
            Some(&flora::RAISED_FACE_LIGHT),
            "the thumb is raised paper"
        );
    }

    #[test]
    fn the_flora_status_bar_keeps_every_theme_invariant() {
        tc::assert_theme_invariants("flora status bar", &bar(UiTheme::Flora));
    }

    /// Flora repaints the bar; it does not re-measure it (the zoom thumb's
    /// travel and the 23px row are the flat bar's numbers).
    #[test]
    fn a_flora_status_bar_keeps_every_metric_of_the_flat_one() {
        let moved = flora::chrome_metric_findings(&bar(UiTheme::Flat), &bar(UiTheme::Flora));
        assert!(moved.is_empty(), "the flora status bar moves:\n  {}", moved.join("\n  "));
    }

    #[test]
    fn a_pinned_status_bar_builds_its_buttons_and_its_slider_in_its_theme() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let marker = match theme {
                UiTheme::Flat => style_kit::FLAT_CLASS,
                UiTheme::Flora => style_kit::FLORA_CLASS,
            };
            let dom = bar(theme);
            assert!(tc::has_class(&dom, marker), "the root carries its theme marker");
            let views = node(&dom, "__azul-native-statusbar-views").children.as_ref();
            for view in views {
                assert!(tc::has_class(view, marker), "a view button is built in the bar's theme");
            }
            // An unpinned button or slider would carry every theme's
            // `@theme(<name>)` block: a pinned bar carries none anywhere.
            let mut blocks = Vec::new();
            for (path, n) in tc::nodes(&dom) {
                for (_, conds) in n.root.style.iter_inline_properties() {
                    let in_block = conds
                        .as_ref()
                        .iter()
                        .any(|c| matches!(c, DynamicSelector::Theme(ThemeCondition::Custom(_))));
                    if in_block {
                        blocks.push(path.clone());
                    }
                }
            }
            assert!(blocks.is_empty(), "{theme:?}: theme blocks at {blocks:?}");
        }
    }

    /// R5: the bar's STRUCTURE (display, flex, box-sizing, position,
    /// overflow, cursor, user-select, white-space) is its base - declared
    /// once, outside every `@theme(<name>)` block, so it holds under flat,
    /// flora and any theme to come. What a theme owns is its paint.
    #[test]
    fn a_status_bar_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::{
            theme_blocks::checks::{under, BOTH},
            theme_checks::assert_structure_is_shared,
        };
        // Every part: an inert, a live (marked) and an icon segment, the
        // view switcher with each view active in turn, the zoom cluster with
        // and without its label.
        let bar = |active_view: usize, show_label: bool| {
            let mut zoom = StatusBarZoom::office_2013();
            zoom.show_label = show_label;
            StatusBar::new(StatusBarSegmentVec::from_vec(vec![
                StatusBarSegment::new(AzString::from("PAGE 1 OF 1")),
                StatusBarSegment::new(AzString::from("0 WORDS"))
                    .with_marker(AzString::from("words")),
                StatusBarSegment::new(AzString::from("ENGLISH"))
                    .with_icon(AzString::from("spellcheck")),
            ]))
            .with_views(StatusBarViewSwitcher::office_2013().with_active_view(active_view))
            .with_zoom(zoom)
        };
        for t in BOTH {
            for active_view in 0..3 {
                for show_label in [true, false] {
                    let dom = under(t, || bar(active_view, show_label).dom());
                    assert_structure_is_shared(
                        &format!(
                            "status bar (view {active_view} active, zoom label: {show_label}), \
                             built for {}",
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

#[cfg(test)]
mod sync_tests {
    //! The sync-status indicator: Outlook's "Connected" / "Send/Receive
    //! error" at the right edge of the bar.
    use std::sync::{Arc, Mutex};

    use azul_core::{
        dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, NodeId, NodeType},
        styled_dom::{NodeHierarchyItemId, StyledDom},
    };

    use super::*;
    use crate::widgets::{
        button::ButtonOnClickCallbackType,
        roving::test_support as rv,
        themes::{theme_blocks::checks, theme_checks},
    };

    fn segs() -> StatusBarSegmentVec {
        StatusBarSegmentVec::from_vec(vec![StatusBarSegment::new(AzString::from(
            "Filter applied",
        ))])
    }

    fn bar(kind: StatusBarSyncKind) -> StatusBar {
        StatusBar::new(segs()).with_sync(StatusBarSync::create(
            AzString::from("Send/Receive error"),
            kind,
        ))
    }

    /// The first icon node of the tree, printed.
    fn glyph(dom: &Dom) -> String {
        theme_checks::nodes(dom)
            .into_iter()
            .find_map(|(_, n)| match n.root.get_node_type() {
                NodeType::Icon(_) => Some(format!("{:?}", n.root.get_node_type())),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The first icon node's style, printed.
    fn glyph_style(dom: &Dom) -> String {
        theme_checks::nodes(dom)
            .into_iter()
            .find_map(|(_, n)| match n.root.get_node_type() {
                NodeType::Icon(_) => Some(format!("{:?}", n.root.get_style())),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Whether any node of the tree is named `name` for assistive technology.
    pub(super) fn named(dom: &Dom, name: &str) -> bool {
        theme_checks::nodes(dom).into_iter().any(|(_, n)| {
            n.root
                .get_accessibility_info()
                .and_then(|i| i.accessibility_name.as_ref().map(|s| crate::engine_words::in_english(s) == name))
                .unwrap_or(false)
        })
    }

    fn id(n: NodeId) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(n)),
        }
    }

    /// The bar's third part (segment, filler, sync) in `styled`.
    fn sync_node(styled: &StyledDom) -> NodeId {
        let hierarchy = styled.node_hierarchy.as_ref();
        let segment = hierarchy[0]
            .first_child_id(NodeId::new(0))
            .expect("the segment");
        let filler = hierarchy[segment.index()]
            .next_sibling_id()
            .expect("the filler");
        hierarchy[filler.index()]
            .next_sibling_id()
            .expect("the sync indicator")
    }

    #[test]
    fn the_sync_indicator_sits_between_the_filler_and_the_views() {
        let dom = bar(StatusBarSyncKind::Connected)
            .with_views(StatusBarViewSwitcher::office_2013())
            .with_zoom(StatusBarZoom::office_2013())
            .dom();
        let parts = dom.children.as_ref();
        assert_eq!(parts.len(), 5, "segment, filler, sync, views, zoom");
        assert!(theme_checks::has_class(
            &parts[1],
            "__azul-native-statusbar-filler"
        ));
        assert!(theme_checks::has_class(
            &parts[2],
            "__azul-native-statusbar-sync"
        ));
        assert!(theme_checks::has_class(
            &parts[3],
            "__azul-native-statusbar-views"
        ));
        assert!(
            named(&parts[2], "Send/Receive error"),
            "the indicator is named by its label"
        );
    }

    #[test]
    fn every_sync_state_has_its_own_glyph_and_the_error_its_own_colour() {
        let kinds = [
            StatusBarSyncKind::Connected,
            StatusBarSyncKind::Syncing,
            StatusBarSyncKind::Error,
            StatusBarSyncKind::Offline,
        ];
        let glyphs: Vec<String> = kinds.iter().map(|k| glyph(&bar(*k).dom())).collect();
        for (i, a) in glyphs.iter().enumerate() {
            assert!(!a.is_empty(), "{:?} shows a glyph", kinds[i]);
            for b in &glyphs[i + 1..] {
                assert_ne!(a, b, "two states share a glyph: {glyphs:?}");
            }
        }
        assert_ne!(
            glyph_style(&bar(StatusBarSyncKind::Error).dom()),
            glyph_style(&bar(StatusBarSyncKind::Connected).dom()),
            "the error glyph is not painted in the bar's text colour"
        );
        assert_eq!(
            glyph_style(&bar(StatusBarSyncKind::Syncing).dom()),
            glyph_style(&bar(StatusBarSyncKind::Connected).dom()),
            "every other state's glyph is the bar's text colour"
        );
    }

    type Log = Arc<Mutex<usize>>;

    extern "C" fn record(mut data: RefAny, _: CallbackInfo) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            *log.lock().expect("log") += 1;
        }
        Update::RefreshDom
    }

    #[test]
    fn a_sync_indicator_reports_its_click_and_is_inert_without_one() {
        let log: Log = Arc::new(Mutex::new(0));
        let sync = StatusBarSync::create(
            AzString::from("Send/Receive error"),
            StatusBarSyncKind::Error,
        )
        .with_on_click(RefAny::new(log.clone()), record as ButtonOnClickCallbackType);
        let styled = StyledDom::create_from_dom(StatusBar::new(segs()).with_sync(sync).dom());
        let (update, _) = rv::fire(
            &styled,
            id(sync_node(&styled)),
            EventFilter::Hover(HoverEventFilter::Click),
        )
        .expect("the indicator takes the click");
        assert_eq!(update, Update::RefreshDom, "the app's verdict is forwarded");
        assert_eq!(*log.lock().expect("log"), 1);

        let inert = StyledDom::create_from_dom(bar(StatusBarSyncKind::Connected).dom());
        assert!(
            rv::fire(
                &inert,
                id(sync_node(&inert)),
                EventFilter::Hover(HoverEventFilter::Click)
            )
            .is_none(),
            "no click hook, no click"
        );
    }

    #[test]
    fn a_bar_with_a_sync_indicator_follows_the_app_theme_and_declares_its_structure_once() {
        checks::assert_follows_the_app_theme(
            "statusbar (sync)",
            || bar(StatusBarSyncKind::Error).dom(),
            |t: UiTheme| bar(StatusBarSyncKind::Error).with_theme(t).dom(),
        );
        for t in checks::BOTH {
            let dom = checks::under(t, || bar(StatusBarSyncKind::Error).dom());
            theme_checks::assert_structure_is_shared(
                &format!("statusbar (sync) built for {}", t.name()),
                &dom,
                &[],
            );
        }
    }
}
